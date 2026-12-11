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
//! of the file (the page cache keeps the hot ones), dequantized on the host by candle's block types and moved to the
//! device asked for. Basalt reads them the same way (O_DIRECT, with its own row cache); llama.cpp maps the file.

use std::borrow::Cow;
use std::fs::File;
use std::path::{Path, PathBuf};

use candle_core::quantized::gguf_file::Content;
use candle_core::quantized::{GgmlDType, QStorage, QTensor};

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
        Self::from_parts(
            path,
            file,
            content.tensor_data_offset + info.offset,
            info.ggml_dtype,
            *row_elems,
            *rows as u64,
        )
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
        })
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
        for (&id, buf) in ids.iter().zip(bytes.chunks_exact_mut(row_bytes)) {
            if id >= self.rows {
                return Err(Error::Invalid {
                    op: "engram.gather".to_string(),
                    message: format!("row {id} of a table of {} rows", self.rows),
                });
            }
            read_exact_at(&self.file, buf, self.data_offset + id * row_bytes as u64).map_err(|source| Error::Io {
                path: self.path.clone(),
                source,
            })?;
        }
        let fail = |e: candle_core::Error| Error::format(&self.path, e);
        let storage = QStorage::from_data(Cow::Owned(bytes), &candle_core::Device::Cpu, self.dtype).map_err(fail)?;
        let q = QTensor::new(storage, (ids.len(), self.row_elems)).map_err(fail)?;
        let rows = Tensor::from_candle(q.dequantize(&candle_core::Device::Cpu).map_err(fail)?)
            .map_err(|e| Error::format(&self.path, e))?;
        rows.to_device(device).map_err(|e| Error::format(&self.path, e))
    }
}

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
