/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! The process-wide weight cache (plans/archive/Machine-Learning.md §2.1.2, Weights; §2.1.4, "Weights are shared"). A
//! load is keyed by its files' canonical paths and identities (size, modified time and a SHA-256 of the header) with
//! the dtype it resolves to, the device, the quantization it makes and the prefix it keeps to. [`Verify::Sha256`] is a
//! check on top, not another identity: the whole file's hash (remembered by path, size and modified time, so a hit does
//! not read the file again) is recorded on the load, and a load whose recorded hash differs is read again. The cache
//! holds each load weakly: every session that loaded the same files shares one copy, and the copy is freed when the
//! last one lets go. A tensor taken from a load does not hold it, so a session's runtime holds every load its script
//! made until it is dropped (`Ml::hold` in src/js): the copy lives while any session of it is loaded, busy or idle
//! (`ml@idle-unload-minutes`), whatever the script kept, and goes with the last.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use super::{gguf, has_ext, read_files, safetensors, LoadOptions, Loaded};
use crate::device::device_key;
use crate::error::{Error, Result};

/// How a file's identity is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Verify {
    /// Size, modified time and a SHA-256 of the header: quick, and enough to see a file replaced.
    #[default]
    Header,
    /// The header's identity, and the whole file's SHA-256 checked against the one recorded on the load (and recorded
    /// when there is none). The hash of a file is computed once per path, size and modified time.
    Sha256,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FileId {
    path: PathBuf,
    size: u64,
    modified_ns: u128,
    hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    files: Vec<FileId>,
    dtype: &'static str,
    device: String,
    /// A quantizing load holds its linear weights only quantized, so it is not shared with a dense one.
    quantize: Option<&'static str>,
    only: Option<String>,
    /// A mapped load is not shared with a copied one (engines of one process may differ: `ml@map-weights`).
    map_weights: bool,
}

type Slot = Arc<Mutex<Weak<Loaded>>>;

fn cache() -> &'static Mutex<HashMap<Key, Slot>> {
    static CACHE: OnceLock<Mutex<HashMap<Key, Slot>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The load of `files` that another holder still has, or a new one, read once even when several sessions ask at once.
pub(super) fn load_shared(files: &[PathBuf], options: &LoadOptions) -> Result<Arc<Loaded>> {
    let mut canonical = Vec::with_capacity(files.len());
    for file in files {
        let path = file.canonicalize().map_err(|e| Error::io(file, e))?;
        super::check_root(&path, options.root.as_deref())?;
        canonical.push(path);
    }
    let key = key(&canonical, options)?;
    let hashes = match options.verify {
        Verify::Sha256 => Some(key.files.iter().map(sha256_memo).collect::<Result<Vec<String>>>()?),
        Verify::Header => None,
    };
    let slot = {
        let mut map = cache().lock().unwrap_or_else(PoisonError::into_inner);
        // Entries whose load was freed and that no loader is filling go, so the map does not grow.
        map.retain(|_, slot| Arc::strong_count(slot) > 1 || slot.try_lock().map_or(true, |w| w.strong_count() > 0));
        Arc::clone(map.entry(key).or_default())
    };
    let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(loaded) = held.upgrade() {
        let Some(hashes) = hashes else {
            return Ok(loaded);
        };
        match loaded.sha256.get() {
            // The bytes changed under the same size, time and header: read the files again.
            Some(recorded) if *recorded != hashes => {}
            Some(_) => return Ok(loaded),
            None => {
                let _ = loaded.sha256.set(hashes);
                return Ok(loaded);
            }
        }
        let fresh = Arc::new(read(&canonical, options)?);
        let _ = fresh.sha256.set(hashes);
        *held = Arc::downgrade(&fresh);
        return Ok(fresh);
    }
    let loaded = Arc::new(read(&canonical, options)?);
    if let Some(hashes) = hashes {
        let _ = loaded.sha256.set(hashes);
    }
    *held = Arc::downgrade(&loaded);
    Ok(loaded)
}

/// Reads the files of a miss, counting the read for the tests.
fn read(canonical: &[PathBuf], options: &LoadOptions) -> Result<Loaded> {
    #[cfg(test)]
    if let Some(first) = canonical.first() {
        *reads_map().entry(first.clone()).or_default() += 1;
    }
    read_files(canonical, options)
}

#[cfg(test)]
fn reads_map() -> std::sync::MutexGuard<'static, HashMap<PathBuf, usize>> {
    static READS: OnceLock<Mutex<HashMap<PathBuf, usize>>> = OnceLock::new();
    READS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// How many times the cache has read a load whose first file is `file` (for the tests: a hit reads nothing).
#[cfg(test)]
pub(crate) fn reads(file: &Path) -> usize {
    let path = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    reads_map().get(&path).copied().unwrap_or(0)
}

/// How many loads the cache has alive now (for tests and the engine's memory report).
pub fn cached_count() -> usize {
    let map = cache().lock().unwrap_or_else(PoisonError::into_inner);
    map.values()
        .filter(|slot| slot.try_lock().map_or(true, |w| w.strong_count() > 0))
        .count()
}

/// Whether the cache holds a live load of `files` as `options` ask (for the tests).
#[cfg(test)]
pub(crate) fn is_cached(files: &[PathBuf], options: &LoadOptions) -> bool {
    let canonical: Vec<PathBuf> = files.iter().filter_map(|f| f.canonicalize().ok()).collect();
    let Ok(key) = key(&canonical, options) else {
        return false;
    };
    let map = cache().lock().unwrap_or_else(PoisonError::into_inner);
    map.get(&key)
        .is_some_and(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).strong_count() > 0)
}

fn key(files: &[PathBuf], options: &LoadOptions) -> Result<Key> {
    let mut ids = Vec::new();
    for file in files {
        ids.push(identity(file)?);
        if has_ext(file, "json") {
            for shard in safetensors::index_shards(file, options.root.as_deref())? {
                ids.push(identity(&shard)?);
            }
        }
    }
    // The dtype the load resolves to: none asked is f32 on the CPU, the same load as f32 asked.
    let dtype = match options.dtype {
        Some(d) => d.as_str(),
        None if options.device.is_cpu() => crate::tensor::DType::F32.as_str(),
        None => "file",
    };
    Ok(Key {
        files: ids,
        dtype,
        device: device_key(&options.device),
        quantize: options.quantize.map(super::Quantize::as_str),
        only: options.only.clone(),
        map_weights: options.map_weights,
    })
}

fn identity(path: &Path) -> Result<FileId> {
    let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
    let meta = file.metadata().map_err(|e| Error::io(path, e))?;
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let bytes = if has_ext(path, "gguf") {
        gguf::header_bytes(path, &mut file)?
    } else if has_ext(path, "safetensors") {
        safetensors::read_header(path, &mut file)?.bytes
    } else {
        let mut all = Vec::new();
        file.read_to_end(&mut all).map_err(|e| Error::io(path, e))?;
        all
    };
    let hash = hex(&Sha256::digest(&bytes));
    Ok(FileId {
        path: path.to_path_buf(),
        size: meta.len(),
        modified_ns,
        hash,
    })
}

/// The SHA-256 of the whole file at `path`, read once for each path, size and modified time.
pub(crate) fn file_sha256(path: &Path) -> Result<[u8; 32]> {
    let hex = sha256_memo(&identity(path)?)?;
    let byte = |i: usize| {
        hex.get(2 * i..2 * i + 2)
            .and_then(|two| u8::from_str_radix(two, 16).ok())
    };
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = byte(i).ok_or_else(|| Error::format(path, "its SHA-256 is not 64 hex digits"))?;
    }
    Ok(out)
}

/// The SHA-256 of a whole file, computed once for each path, size and modified time.
fn sha256_memo(id: &FileId) -> Result<String> {
    type Memo = HashMap<(PathBuf, u64, u128), String>;
    static MEMO: OnceLock<Mutex<Memo>> = OnceLock::new();
    let memo = MEMO.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (id.path.clone(), id.size, id.modified_ns);
    if let Some(hash) = memo.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return Ok(hash.clone());
    }
    let mut file = File::open(&id.path).map_err(|e| Error::io(&id.path, e))?;
    let hash = sha256_file(&id.path, &mut file)?;
    memo.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, hash.clone());
    Ok(hash)
}

/// The SHA-256 of a whole file, as lowercase hex.
fn sha256_file(path: &Path, file: &mut File) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(|e| Error::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}
