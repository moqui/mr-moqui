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

//! A `.torrent` beside each file of a release (`./moq release-archives --sign`), its homes (docs/release-homes) as web
//! seeds, so it downloads with no peer at all and anyone who keeps the file can help to serve it. One torrent a file: a
//! torrent of several needs padding between them, which common clients do not handle (plans/Distribution.md).
//!
//! It is a hybrid (BEP 52): the pieces' SHA-1 of BitTorrent v1, which every client reads, and the SHA-256 tree of v2. It
//! has no tracker (clients that look for peers use the DHT) and no date, so the same file and homes make the same bytes. The
//! signed SHA256SUMS lists the torrent and the file, and is what vouches for both.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha1::Sha1;
use sha2::{Digest, Sha256};

/// The leaves of a file's v2 hash tree: the SHA-256 of each 16 KiB.
const BLOCK: usize = 16 * 1024;
/// The least piece length, and the most pieces before it doubles: the 1 GB source archive has 1975 of 512 KiB, in a torrent
/// of 103 KB.
const LEAST_PIECE: u64 = 256 * 1024;
const MOST_PIECES: u64 = 2048;

type Hash = [u8; 32];

/// Writes `<file>.torrent` beside each file, with the file at each of `web_seeds` (the address of its directory), and
/// says what it wrote, a line a file.
///
/// # Errors
///
/// No web seed or one that is not https, a file that does not read or is empty, a name with other characters than a
/// release's files have, or a torrent that does not write.
pub fn run(web_seeds: &[String], files: &[String]) -> Result<String, String> {
    if web_seeds.is_empty() || files.is_empty() {
        return Err("torrent needs --web-seed, once for each address, and the files".to_string());
    }
    if let Some(seed) = web_seeds.iter().find(|seed| !seed.starts_with("https://")) {
        return Err(format!("the web seed {seed} is not https"));
    }
    let mut said = String::new();
    for file in files {
        let torrent = of_file(Path::new(file), web_seeds)?;
        let mut out = PathBuf::from(file).into_os_string();
        out.push(".torrent");
        let out = PathBuf::from(out);
        std::fs::write(&out, &torrent.bytes).map_err(|e| format!("{}: {e}", out.display()))?;
        said += &format!(
            "Wrote {} (btih {}, btmh {})\n",
            out.display(),
            torrent.v1_hash,
            torrent.v2_hash
        );
    }
    Ok(said)
}

/// A torrent's bytes, and the hashes a client shows for it: v1's and v2's of its `info`.
struct Torrent {
    bytes: Vec<u8>,
    v1_hash: String,
    v2_hash: String,
}

fn of_file(path: &Path, web_seeds: &[String]) -> Result<Torrent, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    // it goes into the web seeds' URLs as it is
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(format!(
            "{}: a release's file is named with letters, digits, '.', '_' and '-'",
            path.display()
        ));
    }
    let input = std::fs::File::open(path).map_err(failed)?;
    let size = input.metadata().map_err(failed)?.len();
    if size == 0 {
        return Err(format!("{}: is empty", path.display()));
    }
    let piece = piece_length(size);
    let hashes = Hashes::read(input, piece).map_err(failed)?;
    if hashes.size != size {
        return Err(format!("{}: changed while it was read", path.display()));
    }
    Ok(torrent(name, piece, &hashes, web_seeds))
}

/// The smallest power of two from [`LEAST_PIECE`] that cuts the file into at most [`MOST_PIECES`].
fn piece_length(size: u64) -> u64 {
    let mut piece = LEAST_PIECE;
    while size.div_ceil(piece) > MOST_PIECES {
        piece *= 2;
    }
    piece
}

/// What one reading of a file gives both versions.
struct Hashes {
    size: u64,
    /// v1: each piece's SHA-1, one after the other.
    v1: Vec<u8>,
    /// v2: each piece's root in the file's tree, one after the other; none for a file of one piece.
    v2_layer: Vec<u8>,
    v2_root: Hash,
}

impl Hashes {
    fn read(mut input: impl Read, piece: u64) -> std::io::Result<Hashes> {
        let blocks = usize::try_from(piece).map_err(std::io::Error::other)? / BLOCK;
        let (mut size, mut v1, mut roots) = (0, Vec::new(), Vec::new());
        let mut buffer = vec![0; BLOCK];
        // the last piece's leaves are kept as they are, for a file that has no other
        let mut last = Vec::new();
        loop {
            let mut leaves: Vec<Hash> = Vec::with_capacity(blocks);
            let mut sha1 = Sha1::new();
            while leaves.len() < blocks {
                let read = fill(&mut input, &mut buffer)?;
                if read == 0 {
                    break;
                }
                sha1.update(&buffer[..read]);
                leaves.push(Sha256::digest(&buffer[..read]).into());
                size += read as u64;
            }
            if leaves.is_empty() {
                break;
            }
            v1.extend_from_slice(&sha1.finalize());
            roots.push(root(leaves.clone(), blocks, [0; 32]));
            last = leaves;
        }
        let v2_root = if roots.len() == 1 {
            let width = last.len().next_power_of_two();
            root(last, width, [0; 32])
        } else {
            // past the file's end the tree goes on with pieces of zero leaves, not with zero hashes in the pieces' place
            let width = roots.len().next_power_of_two();
            root(roots.clone(), width, root(Vec::new(), blocks, [0; 32]))
        };
        let v2_layer = if roots.len() == 1 { Vec::new() } else { roots.concat() };
        Ok(Hashes {
            size,
            v1,
            v2_layer,
            v2_root,
        })
    }
}

/// Reads until `buffer` is full or the input ends.
fn fill(input: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match input.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// The root of the binary SHA-256 tree over `hashes`, filled up with `pad` to `width`, a power of two.
fn root(mut hashes: Vec<Hash>, width: usize, pad: Hash) -> Hash {
    hashes.resize(width, pad);
    while hashes.len() > 1 {
        hashes = hashes
            .chunks(2)
            .map(|pair| Sha256::digest(pair.concat()).into())
            .collect();
    }
    hashes[0]
}

fn torrent(name: &str, piece: u64, hashes: &Hashes, web_seeds: &[String]) -> Torrent {
    let file = dict([
        ("length", Value::Int(hashes.size)),
        ("pieces root", bytes(hashes.v2_root)),
    ]);
    let info = dict([
        ("file tree", dict([(name, dict([("", file)]))])),
        ("length", Value::Int(hashes.size)),
        ("meta version", Value::Int(2)),
        ("name", bytes(name)),
        ("piece length", Value::Int(piece)),
        ("pieces", bytes(&hashes.v1)),
    ]);
    let info_bytes = info.encoded();
    let layers = if hashes.v2_layer.is_empty() {
        BTreeMap::new()
    } else {
        BTreeMap::from([(hashes.v2_root.to_vec(), bytes(&hashes.v2_layer))])
    };
    // a client asks for a URL that does not end in a slash as it is, so each names the file
    let seeds = web_seeds
        .iter()
        .map(|seed| bytes(format!("{}/{name}", seed.trim_end_matches('/'))))
        .collect();
    let whole = dict([
        ("info", info),
        ("piece layers", Value::Dict(layers)),
        ("url-list", Value::List(seeds)),
    ]);
    Torrent {
        bytes: whole.encoded(),
        v1_hash: hex(&Sha1::digest(&info_bytes)),
        v2_hash: hex(&Sha256::digest(&info_bytes)),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A value of bencode, the form of a torrent; a dictionary's keys are in the order of their bytes, as it wants them.
enum Value {
    Int(u64),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Dict(BTreeMap<Vec<u8>, Value>),
}

fn bytes(value: impl AsRef<[u8]>) -> Value {
    Value::Bytes(value.as_ref().to_vec())
}

fn dict<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Dict(
        entries
            .into_iter()
            .map(|(key, value)| (key.as_bytes().to_vec(), value))
            .collect(),
    )
}

impl Value {
    fn encoded(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode(&mut out);
        out
    }

    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Value::Int(number) => out.extend_from_slice(format!("i{number}e").as_bytes()),
            Value::Bytes(value) => encode_bytes(value, out),
            Value::List(values) => {
                out.push(b'l');
                values.iter().for_each(|value| value.encode(out));
                out.push(b'e');
            }
            Value::Dict(entries) => {
                out.push(b'd');
                for (key, value) in entries {
                    encode_bytes(key, out);
                    value.encode(out);
                }
                out.push(b'e');
            }
        }
    }
}

fn encode_bytes(value: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(format!("{}:", value.len()).as_bytes());
    out.extend_from_slice(value);
}

#[cfg(test)]
#[path = "torrent_tests.rs"]
mod tests;
