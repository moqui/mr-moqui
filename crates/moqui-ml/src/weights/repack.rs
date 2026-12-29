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

//! What the CPU's repack takes: candle multiplies a quantized matrix from tiles it builds at the first multiply and keeps
//! beside the blocks (`candle_core::quantized::repack`), as large as the blocks (Q8_0; arm64's all) or up to 1.5 times
//! them (x86's Q4_K 1.33, Q6_K 1.52). The blocks are not read again after that, so a mapped file's pages of them may go.
//! Read from the files' headers and this CPU's kernels, so only the engine that runs the model can say it.

use std::fs::File;
use std::path::Path;

use candle_core::quantized::repack::repacked_size;
use candle_core::quantized::GgmlDType;

/// The matrices of a model's files that the CPU repacks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Repacked {
    /// Their tiles.
    pub tiles: u64,
    /// Their own blocks in a GGUF, which a load maps where it can.
    pub blocks: u64,
}

impl Repacked {
    fn add(&mut self, dtype: GgmlDType, rows: u64, cols: u64, blocks: u64) {
        let (Ok(n), Ok(k)) = (usize::try_from(rows), usize::try_from(cols)) else {
            return;
        };
        self.tile(repacked_size(dtype, n, k) as u64, blocks);
    }

    /// The output head, which multiplies one row at a time (a prompt's last): x86 does that from Q6_K's blocks.
    fn add_head(&mut self, dtype: GgmlDType, rows: u64, cols: u64, blocks: u64) {
        if !(cfg!(target_arch = "x86_64") && dtype == GgmlDType::Q6K) {
            self.add(dtype, rows, cols, blocks);
        }
    }

    fn tile(&mut self, tiles: u64, blocks: u64) {
        if tiles > 0 {
            self.tiles = self.tiles.saturating_add(tiles);
            self.blocks = self.blocks.saturating_add(blocks);
        }
    }
}

/// The matrices the CPU repacks of the GGUF `files` of one model, by their tensor tables: every quantized matrix but the
/// token tables, which are read by row. With `tied`, a `token_embd.weight` with no `output.weight` beside it is the
/// output head too, and is multiplied. The experts of a mixture (three dimensions) are multiplied from their blocks. A file
/// whose header does not read counts none.
pub(crate) fn of_ggufs<'a>(files: impl Iterator<Item = &'a Path>, tied: bool) -> Repacked {
    let mut all = Repacked::default();
    let mut table = None;
    let mut head = false;
    for file in files {
        let mut found = Repacked::default();
        let mut own_table = None;
        let mut own_head = false;
        let Ok(size) = file.metadata().map(|m| m.len()) else {
            continue;
        };
        let read = moqui_ml_meta::store::gguf::visit_tensors(file, |tensor| {
            own_head |= tensor.name == "output.weight";
            let &[cols, rows] = tensor.dims else {
                return Some(());
            };
            // ggml's numbers, for the types some CPU repacks
            let dtype = match tensor.kind {
                2 => GgmlDType::Q4_0,
                8 => GgmlDType::Q8_0,
                12 => GgmlDType::Q4K,
                13 => GgmlDType::Q5K,
                14 => GgmlDType::Q6K,
                _ => return Some(()),
            };
            if tensor.bytes > size {
                // a crafted table
                return None;
            }
            if tensor.name == "token_embd.weight" {
                own_table = Some((dtype, rows, cols, tensor.bytes));
            } else if tensor.name == "output.weight" {
                found.add_head(dtype, rows, cols, tensor.bytes);
            } else if !tensor.name.ends_with("token_embd.weight") {
                found.add(dtype, rows, cols, tensor.bytes);
            }
            Some(())
        });
        if read.is_some() && found.blocks <= size {
            all.tiles = all.tiles.saturating_add(found.tiles);
            all.blocks = all.blocks.saturating_add(found.blocks);
            table = table.or(own_table);
            head |= own_head;
        }
    }
    if let Some((dtype, rows, cols, blocks)) = table.filter(|_| tied && !head) {
        all.add_head(dtype, rows, cols, blocks);
    }
    all
}

/// The tiles of the safetensors file at `path` (or an index's shards) loaded with `quantize`: of its float matrices, held at q8_0 (moqui-ml-meta's `store/need.rs`), but the token tables. `only` counts the tensors under it.
/// A file whose header does not read counts none.
pub(crate) fn of_quantized(path: &Path, only: Option<&str>) -> u64 {
    let mut all = Repacked::default();
    let Ok(files) = super::safetensors::shard_files(&[path.to_path_buf()], None) else {
        return 0;
    };
    for path in files {
        let Ok(header) = File::open(&path)
            .map_err(|e| super::Error::io(&path, e))
            .and_then(|mut file| super::safetensors::read_header(&path, &mut file))
        else {
            continue;
        };
        for (name, dtype, shape) in header.tensors() {
            let &[rows, cols] = shape else {
                continue;
            };
            let counted = only.is_none_or(|only| name.starts_with(only)) && !moqui_ml_meta::store::need::is_table(name);
            if counted && dtype.is_float() && cols.is_multiple_of(32) {
                all.add(GgmlDType::Q8_0, rows as u64, cols as u64, 0);
            }
        }
    }
    all.tiles
}

#[cfg(test)]
#[path = "repack_tests.rs"]
mod tests;
