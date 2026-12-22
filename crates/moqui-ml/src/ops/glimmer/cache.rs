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

//! Glimmer's rolling and full caches (plans/Remaining-Work.md GL1). A layer holds a contiguous suffix, including
//! room to check a whole draft before the previous window is discarded. The sequence alone owns the absolute cursor.
//! Rejecting a suffix only moves that cursor, even on the step when the cache slid.

use candle_core::quantized::{GgmlDType, QTensor};
use candle_core::{DType, Device, Result, Tensor};

/// One buffer for all the full layers and sequences of a pass on a device. Attention consumes its
/// input synchronously in stream order, so the next layer can overwrite it. Never attach it to a
/// context or a parked prefix.
pub(super) struct Scratch {
    capacity: usize,
    out: Option<Tensor>,
}

impl Scratch {
    pub(super) fn new(capacity: usize) -> Self {
        Self { capacity, out: None }
    }
}

pub(super) struct Cache {
    pub(super) kv: Tensor,
    start: usize,
    capacity: usize,
    window: Option<usize>,
    // Full layers only. Whole confirmed chunks use asymmetric INT4 (min and scale per 32). The open chunk
    // stays at the device's native precision until it can no longer be rewound.
    pages: Option<Vec<QTensor>>,
}

impl Cache {
    pub(super) fn new(
        device: &Device,
        heads: usize,
        d: usize,
        context: usize,
        window: Option<usize>,
        chunk: usize,
    ) -> Result<Self> {
        let capacity = window.map_or(context, |w| context.min(w + chunk.max(16)));
        let dtype = if device.is_cpu() { DType::F32 } else { DType::F16 };
        Self::allocate(device, heads, d, capacity, window, dtype)
    }

    pub(super) fn fp8(device: &Device, heads: usize, d: usize, context: usize) -> Result<Self> {
        if device.is_cpu() {
            candle_core::bail!("Glimmer FP8 cache requires a GPU")
        }
        Self::allocate(device, heads, d, context, None, DType::F8E4M3)
    }

    fn allocate(
        device: &Device,
        heads: usize,
        d: usize,
        capacity: usize,
        window: Option<usize>,
        dtype: DType,
    ) -> Result<Self> {
        let kv = Tensor::zeros((2, heads, capacity, d), dtype, device)?;
        Ok(Self {
            kv,
            start: 0,
            capacity,
            window,
            pages: None,
        })
    }

    pub(super) fn compact(device: &Device, heads: usize, d: usize, chunk: usize) -> Result<Self> {
        let mut c = Self::new(device, heads, d, chunk.max(16), None, chunk)?;
        c.pages = Some(Vec::new());
        Ok(c)
    }

    pub(super) fn bytes(&self) -> usize {
        self.kv.elem_count() * self.kv.dtype().size_in_bytes()
            + self
                .pages
                .iter()
                .flatten()
                .map(QTensor::storage_size_in_bytes)
                .sum::<usize>()
    }

    fn live_rows(&self, n: usize, snapshot: bool) -> Result<Tensor> {
        let live = self.kv.narrow(2, 0, n)?;
        if snapshot && live.device().is_cpu() && live.is_contiguous() {
            return live.copy();
        }
        if self.kv.dtype() != DType::F8E4M3 || !self.kv.device().is_cuda() || live.is_contiguous() {
            return live.contiguous();
        }
        // Strided FP8 copies require sm_89. Copy each head's contiguous prefix instead
        // so older CUDA devices with the fused FP8 kernels can park and resume too.
        let (a, h, _, d) = self.kv.dims4()?;
        let heads = self.kv.flatten(0, 1)?;
        let parts = (0..a * h)
            .map(|i| heads.get(i)?.narrow(0, 0, n))
            .collect::<Result<Vec<_>>>()?;
        Tensor::stack(&parts, 0)?.reshape((a, h, n, d))
    }

    /// A parked prefix must not alias mutable rows on the CPU either. The active request can
    /// overwrite those rows on window rollover while the prefix is still in use.
    pub(super) fn snapshot(&self, position: usize) -> Result<Self> {
        let n = position.saturating_sub(self.start);
        let kv = self.live_rows(n, true)?.to_device(&Device::Cpu)?;
        let pages = self
            .pages
            .as_ref()
            .map(|pages| {
                pages
                    .iter()
                    .map(|page| Self::copy_page(page, &Device::Cpu))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        Ok(Self {
            kv,
            pages,
            start: self.start,
            capacity: self.capacity,
            window: self.window,
        })
    }

    fn copy_page(page: &QTensor, dev: &Device) -> Result<QTensor> {
        candle_core::quantized::ggml_file::qtensor_from_ggml(
            page.dtype(),
            &page.data()?,
            page.shape().dims().to_vec(),
            dev,
        )
    }

    /// Copy only the live rows, leaving out the capacity reserved for possible future turns.
    pub(super) fn park(&mut self, position: usize) -> Result<()> {
        let len = position.saturating_sub(self.start);
        self.kv = self.live_rows(len, false)?;
        self.transfer(&Device::Cpu)
    }

    pub(super) fn move_to(&mut self, dev: &Device) -> Result<()> {
        self.transfer(dev)?;
        let (two, h, n, d) = self.kv.dims4()?;
        if n != self.capacity {
            let full = Tensor::zeros((two, h, self.capacity, d), self.kv.dtype(), dev)?;
            if n > 0 {
                full.slice_set(&self.kv, 2, 0)?;
            }
            self.kv = full;
        }
        Ok(())
    }

    fn transfer(&mut self, dev: &Device) -> Result<()> {
        if dev.same_device(self.kv.device()) {
            return Ok(());
        }
        if let Some(pages) = &mut self.pages {
            for page in pages {
                *page = Self::copy_page(page, dev)?;
            }
        }
        self.kv = self.kv.to_device(dev)?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn page_count(&self) -> usize {
        self.pages.as_ref().map_or(0, Vec::len)
    }

    #[cfg(test)]
    pub(super) fn attention(&self, end: usize) -> Result<Tensor> {
        self.attention_in(end, &mut Scratch::new(end))
    }

    /// The fused kernel reads only the first `end` positions even in a batch with longer sequences.
    pub(super) fn attention_in(&self, end: usize, scratch: &mut Scratch) -> Result<Tensor> {
        let Some(pages) = &self.pages else {
            return Ok(self.kv.clone());
        };
        if pages.is_empty() {
            return Ok(self.kv.clone());
        }
        if scratch.out.is_none() {
            let (a, h, _, d) = self.kv.dims4()?;
            scratch.out = Some(Tensor::zeros(
                (a, h, scratch.capacity, d),
                self.kv.dtype(),
                self.kv.device(),
            )?);
        }
        let out = scratch.out.as_ref().unwrap();
        let mut offset = 0;
        for page in pages {
            let chunk = if out.dtype() == DType::F16 {
                page.dequantize_f16(out.device())?
            } else {
                page.dequantize(out.device())?
            };
            out.slice_set(&chunk, 2, offset)?;
            offset += chunk.dim(2)?;
        }
        out.slice_set(&self.kv.narrow(2, 0, end - offset)?.contiguous()?, 2, offset)?;
        Ok(out.clone())
    }

    /// The CUDA Q4_1 quantizer runs on the CPU. Send the active tail in native precision instead of
    /// widening it before the transfer. Combine sealed chunks once, in compressed form, to bound the
    /// number of dequantize and copy launches on every later pass. The last short chunks can be of
    /// different lengths (for instance after a partially rejected block).
    fn seal(pages: &mut Vec<QTensor>, live: &Tensor, capacity: usize) -> Result<()> {
        let dev = live.device();
        let host = live.contiguous()?.to_device(&Device::Cpu)?;
        let page = QTensor::quantize(&host, GgmlDType::Q4_1)?;
        let (a, h, mut n, d) = live.dims4()?;
        let target = (16 * capacity).min(8192);
        let mut first = pages.len();
        for older in pages.iter().rev() {
            let rows = older.shape().dims()[2];
            if rows >= target {
                break;
            }
            n += rows;
            first -= 1;
        }
        if n < target || first == pages.len() {
            pages.push(if dev.is_cpu() {
                page
            } else {
                Self::copy_page(&page, dev)?
            });
            return Ok(());
        }
        // Q4_1 blocks never cross a head row. Concatenate positions inside each key and value
        // head independently, preserving their exact bytes (including the original half scales).
        let row = d / GgmlDType::Q4_1.block_size() * GgmlDType::Q4_1.type_size();
        let stride = n * row;
        let mut joined = vec![0u8; a * h * stride];
        let mut at = 0;
        for part in pages[first..].iter().chain(std::iter::once(&page)) {
            let bytes = part.data()?;
            let width = part.shape().dims()[2] * row;
            for (dst, src) in joined.chunks_exact_mut(stride).zip(bytes.chunks_exact(width)) {
                dst[at..at + width].copy_from_slice(src);
            }
            at += width;
        }
        let merged =
            candle_core::quantized::ggml_file::qtensor_from_ggml(GgmlDType::Q4_1, &joined, vec![a, h, n, d], dev)?;
        pages.truncate(first);
        pages.push(merged);
        Ok(())
    }

    /// The offset of the new keys, relative to the start of this cache. Keep the previous window intact until
    /// we know how many tokens of this step will become part of the sequence.
    pub(super) fn prepare(&mut self, position: usize, rows: usize) -> Result<usize> {
        let cap = self.kv.dim(2)?;
        let Some(past) = position.checked_sub(self.start) else {
            candle_core::bail!("Glimmer cache no longer holds position {position}")
        };
        if let Some(pages) = &mut self.pages {
            if past + rows <= cap {
                return Ok(past);
            }
            Self::seal(pages, &self.kv.narrow(2, 0, past)?, cap)?;
            self.start = position;
            return Ok(0);
        }
        let retain = self.window.map_or(position, |w| position.min(w));
        if past < retain || past > cap || retain + rows > cap {
            candle_core::bail!(
                "Glimmer cache cannot append {rows} after {position} in {}..{}",
                self.start,
                self.start + cap
            )
        }
        if past + rows <= cap {
            return Ok(past);
        }
        let kept = self.kv.narrow(2, past - retain, retain)?.contiguous()?;
        self.kv.slice_set(&kept, 2, 0)?;
        self.start = position - retain;
        Ok(retain)
    }

    pub(super) fn write(&mut self, position: usize, k: &Tensor, v: &Tensor) -> Result<usize> {
        let at = self.prepare(position, k.dim(0)?)?;
        candle_nn::fused::kv_write(&self.kv, k, v, at)?;
        Ok(if self.pages.is_some() { position } else { at })
    }

    /// The positions of the window per query. The first chunk crossing the window may include shorter rows.
    pub(super) fn selection(&self, at: usize, rows: usize) -> Result<Option<Tensor>> {
        let Some(w) = self.window.filter(|&w| at + rows > w) else {
            return Ok(None);
        };
        // Full sliding windows overlap by w - 1 positions. Vulkan reads the
        // unfolded rows directly, so upload only w + rows - 1 indices.
        if self.kv.device().is_vulkan() && at + 1 >= w && rows > 1 {
            let first = (at + 1 - w) as u32;
            let indices = Tensor::arange(first, (at + rows) as u32, self.kv.device())?;
            return indices.unfold(0, w, 1).map(Some);
        }
        // Once all the rows have a complete window, send only the row and column offsets to
        // CUDA. For a 512-token chunk this avoids uploading a 4 MiB table on each GPU.
        if self.kv.device().is_cuda() && at + 1 >= w && rows >= 16 {
            let first = (at + 1 - w) as u32;
            let dev = self.kv.device();
            let starts = Tensor::arange(first, first + rows as u32, dev)?.unsqueeze(1)?;
            return starts.broadcast_add(&Tensor::arange(0u32, w as u32, dev)?).map(Some);
        }
        let mut positions = Vec::with_capacity(w * rows);
        for end in at + 1..=at + rows {
            positions.extend((end.saturating_sub(w)..end).map(|p| p as u32));
            positions.resize(positions.len() + w.saturating_sub(end), u32::MAX);
        }
        Tensor::from_vec(positions, (rows, w), self.kv.device()).map(Some)
    }
}
