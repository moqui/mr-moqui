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

//! The engram: Qwen4's n-gram embedding table (`per_layer_token_embd.weight`, about 160 million rows of 128 values,
//! 11.5 GB at IQ4_NL), read a row at a time from its file and never loaded whole.
//!
//! Each token reads 16 rows ([`super::ngram`]), so a step reads a few kilobytes. The rows are read with positioned reads
//! of the file, through a RAM cache of rows when one is set ([`RowCache`]). Large Vulkan gathers can expand the
//! stored rows on the device to save host transfers. Other gathers dequantize on the host. Basalt reads them the same way
//! (O_DIRECT, with its own row cache). llama.cpp maps the file.

use std::borrow::Cow;
use std::fs::File;
use std::path::{Path, PathBuf};

use candle_core::quantized::gguf_file::Content;
use candle_core::quantized::{GgmlDType, QStorage, QTensor};

use super::row_cache::{copy_repeats, first_of_each, CacheStats, RowCache};
use crate::error::{Error, Result};
use crate::tensor::{Device, Tensor};

/// The table's tensor in a Qwen4 GGUF.
pub const ENGRAM_TENSOR: &str = "per_layer_token_embd.weight";

/// A table of rows in a file: where its data starts, the rows' block type and width.
#[derive(Debug)]
pub struct EngramTable {
    path: PathBuf,
    file: File,
    /// The byte offset of row 0 in the file.
    data_offset: u64,
    dtype: GgmlDType,
    /// Values per row (128).
    row_elems: usize,
    rows: u64,
    /// The rows read lately, when a cache is set.
    cache: Option<RowCache>,
    /// The threads that read several rows at once.
    readers: std::sync::OnceLock<rayon::ThreadPool>,
}

impl EngramTable {
    /// The table in a GGUF file: the shard that holds [`ENGRAM_TENSOR`].
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_tensor(path, ENGRAM_TENSOR)
    }

    /// Any two-dim tensor of a GGUF file read as a table of rows (the token embedding is one too).
    pub fn open_tensor(path: &Path, name: &str) -> Result<Self> {
        let io = |source| Error::Io {
            path: path.to_path_buf(),
            source,
        };
        let mut file = File::open(path).map_err(io)?;
        let content = Content::read(&mut file).map_err(|e| Error::format(path, e))?;
        Self::from_content(path, file, &content, name)
    }

    /// The tensor `name` of the GGUF open as `file`, whose header `content` is, read as a table of rows: the body's
    /// token embedding from the file the rest of the model was read from.
    pub fn from_content(path: &Path, file: File, content: &Content, name: &str) -> Result<Self> {
        let Some(info) = content.tensor_infos.get(name) else {
            return Err(Error::NotFound {
                what: "tensor",
                name: format!("{name} in {}", path.display()),
            });
        };
        // candle gives the shape outermost first, as PyTorch would: (rows, row width).
        let [rows, row_elems] = info.shape.dims() else {
            return Err(Error::format(
                path,
                format!("{name} has shape {:?}, not two dims", info.shape),
            ));
        };
        // checked: the offset is the file's (candle's reader refuses one past the file's end, upstream #3583)
        let Some(data_offset) = content.tensor_data_offset.checked_add(info.offset) else {
            return Err(Error::format(
                path,
                format!("{name}'s offset {} overflows", info.offset),
            ));
        };
        Self::from_parts(path, file, data_offset, info.ggml_dtype, *row_elems, *rows as u64)
    }

    /// A table whose rows start at `data_offset` in `file`.
    pub fn from_parts(
        path: &Path,
        file: File,
        data_offset: u64,
        dtype: GgmlDType,
        row_elems: usize,
        rows: u64,
    ) -> Result<Self> {
        if !row_elems.is_multiple_of(dtype.block_size()) {
            return Err(Error::format(
                path,
                format!("a row of {row_elems} values is not whole blocks of {dtype:?}"),
            ));
        }
        Ok(EngramTable {
            path: path.to_path_buf(),
            file,
            data_offset,
            dtype,
            row_elems,
            rows,
            cache: None,
            readers: std::sync::OnceLock::new(),
        })
    }

    /// The table with a RAM cache of about `capacity` bytes in front of its file (none for 0).
    pub fn with_cache(mut self, capacity: usize) -> Self {
        self.cache = RowCache::new(capacity, self.row_bytes());
        self
    }

    /// The cache's hits and misses, when it has one.
    pub fn cache_stats(&self) -> Option<CacheStats> {
        self.cache.as_ref().map(RowCache::stats)
    }

    /// Values per row.
    pub fn row_elems(&self) -> usize {
        self.row_elems
    }

    /// The rows in the table.
    pub fn rows(&self) -> u64 {
        self.rows
    }

    /// The block type of the rows.
    pub fn dtype(&self) -> GgmlDType {
        self.dtype
    }

    fn row_bytes(&self) -> usize {
        self.row_elems / self.dtype.block_size() * self.dtype.type_size()
    }

    /// The rows `ids`, in order, dequantized to f32 as a `(ids.len(), row_elems)` tensor on `device`.
    pub fn gather(&self, ids: &[u64], device: &Device) -> Result<Tensor> {
        let row_bytes = self.row_bytes();
        let mut bytes = vec![0u8; ids.len() * row_bytes];
        if let Some(&id) = ids.iter().find(|&&id| id >= self.rows) {
            return Err(Error::Invalid {
                op: "engram.gather".to_string(),
                message: format!("row {id} of a table of {} rows", self.rows),
            });
        }
        let missing = match &self.cache {
            Some(cache) => cache.lookup(ids, &mut bytes),
            None => (0..ids.len()).collect(),
        };
        let (unique, repeats) = first_of_each(ids, &missing);
        // The token table has wide rows and no cache. On long prompts upload repeated rows only once.
        // Restore the original order on the GPU, including every repeated position for image patches.
        let packed = matches!(self.dtype, GgmlDType::BF16 | GgmlDType::F16 | GgmlDType::Q8_0);
        let on = device
            .as_candle()
            .filter(|gpu| gpu.is_vulkan() && packed && ids.len() >= 32)
            .unwrap_or(&candle_core::Device::Cpu);
        if on.is_vulkan()
            && self.cache.is_none()
            && self.row_elems >= 1024
            && repeats.len() >= ids.len() / 8
            && u32::try_from(ids.len()).is_ok()
        {
            let mut index = vec![0u32; ids.len()];
            let mut compact = Vec::with_capacity(unique.len());
            for (row, &i) in unique.iter().enumerate() {
                index[i] = row as u32;
                compact.push(ids[i]);
            }
            for (i, first) in repeats {
                index[i] = index[first];
            }
            bytes.truncate(compact.len() * row_bytes);
            self.read_rows(&compact, &(0..compact.len()).collect::<Vec<_>>(), &mut bytes)?;
            let rows = self.expand(bytes, compact.len(), on)?;
            let index = Tensor::from_vec(index, ids.len(), device).map_err(|e| Error::format(&self.path, e))?;
            return rows.index_select(&index, 0).map_err(|e| Error::format(&self.path, e));
        }
        self.read_rows(ids, &unique, &mut bytes)?;
        copy_repeats(&mut bytes, row_bytes, &repeats);
        if let Some(cache) = &self.cache {
            cache.insert(ids, &bytes, &unique);
        }
        self.expand(bytes, ids.len(), on)?
            .to_device(device)
            .map_err(|e| Error::format(&self.path, e))
    }

    fn expand(&self, bytes: Vec<u8>, count: usize, on: &candle_core::Device) -> Result<Tensor> {
        let fail = |e: candle_core::Error| Error::format(&self.path, e);
        let storage = QStorage::from_data(Cow::Owned(bytes), on, self.dtype).map_err(fail)?;
        let q = QTensor::new(storage, (count, self.row_elems)).map_err(fail)?;
        Tensor::from_candle(q.dequantize(on).map_err(fail)?).map_err(|e| Error::format(&self.path, e))
    }

    /// Reads the rows at `positions` of `ids` into their places in `out`, several at once: a row the page cache does
    /// not hold is a random read of the disk (about 50 us on NVMe), and one token's 16 of them one after another cost
    /// as much as a layer.
    fn read_rows(&self, ids: &[u64], positions: &[usize], out: &mut [u8]) -> Result<()> {
        let row_bytes = self.row_bytes();
        let read = |id: u64, buf: &mut [u8]| {
            read_exact_at(&self.file, buf, self.data_offset + id * row_bytes as u64).map_err(|source| Error::Io {
                path: self.path.clone(),
                source,
            })
        };
        let mut slots: Vec<(u64, &mut [u8])> = Vec::with_capacity(positions.len());
        let mut wanted = positions.iter().peekable();
        for (i, buf) in out.chunks_exact_mut(row_bytes).enumerate() {
            if wanted.peek() == Some(&&i) {
                wanted.next();
                slots.push((ids[i], buf));
            }
        }
        if slots.len() < 2 {
            return slots.into_iter().try_for_each(|(id, buf)| read(id, buf));
        }
        use rayon::prelude::*;
        self.readers()?
            .install(|| slots.par_iter_mut().try_for_each(|(id, buf)| read(*id, buf)))
    }

    /// The table's own pool of reader threads (made at the first read of several rows), apart from the compute pool so
    /// that reads waiting on the disk never hold back a matmul's threads.
    pub(crate) fn readers(&self) -> Result<&rayon::ThreadPool> {
        if let Some(pool) = self.readers.get() {
            return Ok(pool);
        }
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(READERS)
            .thread_name(|i| format!("engram-read-{i}"))
            .build()
            .map_err(|e| Error::format(&self.path, format!("the engram's reader threads: {e}")))?;
        Ok(self.readers.get_or_init(|| pool))
    }
}

/// The most threads reading rows at once.
const READERS: usize = 16;

#[cfg(unix)]
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        match std::os::windows::fs::FileExt::seek_read(file, buf, offset) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "engram_tests.rs"]
mod tests;
