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

//! A key/value cache (plans/archive/Machine-Learning.md §2.1.1; §2.1.2, `KVCache`): keys and values appended along the
//! sequence dim each step, up to a maximum, into buffers that grow by doubling, so a step copies only its own rows.
//! What [`KVCache::append`] gives back are views of the buffers, and no row a view shows is ever written again: an
//! append writes only past every earlier view, the first append after [`KVCache::truncate`] copies the kept rows into
//! new buffers, and a clone is a deep copy with buffers of its own.
//!
//! The new buffers after a truncate are no longer than the old ones, and no more than twice what is kept and appended
//! when that is shorter ([`capacity_after`]): a chat whose every turn truncates (a template that renders an earlier
//! turn other than it was generated) keeps its buffers near the conversation's length, never doubling toward the
//! maximum turn after turn. [`KVCache::truncate_in_place`] is for a caller that holds no view past the positions kept
//! (a chat's cache between turns): the next append writes into the same buffers, with no copy.

use crate::tensor::{self, DType, Tensor};

use crate::error::{Error, OpContext, Result};

const OP: &str = "KVCache.append";

/// The first buffer's length, when the maximum allows it.
const FIRST: usize = 256;

#[derive(Debug)]
pub struct KVCache {
    dim: usize,
    max_len: usize,
    len: usize,
    k: Option<Tensor>,
    v: Option<Tensor>,
    /// Set by a truncate: rows past `len` may be in an earlier view, so the next append starts new buffers.
    fresh_buffers: bool,
}

impl Clone for KVCache {
    /// A deep copy: the clone's appends write into buffers of its own.
    fn clone(&self) -> Self {
        let deep = |t: &Option<Tensor>| t.as_ref().and_then(|t| t.copy().ok());
        KVCache {
            k: deep(&self.k),
            v: deep(&self.v),
            ..*self
        }
    }
}

impl KVCache {
    /// A cache along `dim` (2 for `(b, heads, seq, head_dim)`) holding at most `max_len` positions.
    pub fn new(dim: usize, max_len: usize) -> Self {
        KVCache {
            dim,
            max_len,
            len: 0,
            k: None,
            v: None,
            fresh_buffers: false,
        }
    }

    /// Appends `k` and `v` (equal lengths along the dim) and gives the keys and values of every position so far. Keys
    /// and values that do not match the positions held (their other dims, their device) are refused with the cache
    /// unchanged; an append that fails past those checks empties the cache, which never then serves a lost buffer's
    /// positions as zeros.
    pub fn append(&mut self, k: &Tensor, v: &Tensor) -> Result<(Tensor, Tensor)> {
        let operands = [("key", k), ("value", v)];
        let add = k.dim(self.dim).op(OP, &operands)?;
        if v.dim(self.dim).op(OP, &operands)? != add {
            return Err(Error::op(OP, &operands, "key and value have different lengths"));
        }
        let needed = self.len + add;
        if needed > self.max_len {
            return Err(Error::op(
                OP,
                &operands,
                format!("{needed} positions are over the maximum of {}", self.max_len),
            ));
        }
        let dim = self.dim;
        let fits = |buf: &Option<Tensor>, t: &Tensor| {
            buf.as_ref().is_none_or(|b| {
                b.rank() == t.rank()
                    && b.device().same_device(&t.device())
                    && b.dims()
                        .iter()
                        .zip(t.dims())
                        .enumerate()
                        .all(|(i, (x, y))| i == dim || x == y)
            })
        };
        if self.len > 0 && !(fits(&self.k, k) && fits(&self.v, v)) {
            return Err(Error::op(
                OP,
                &operands,
                "the keys or values do not match the positions held (their other dims or their device)",
            ));
        }
        let at = Slot {
            dim,
            at: self.len,
            needed,
            max_len: self.max_len,
            fresh: self.fresh_buffers,
        };
        // the buffers are taken for the write (Burn writes in place into a buffer it holds alone): on a failure here
        // one may be gone, so the cache is emptied rather than left with fewer positions than it says
        let both = grow_and_set(&mut self.k, k, &at).and_then(|k_all| Ok((k_all, grow_and_set(&mut self.v, v, &at)?)));
        match both {
            Ok(all) => {
                self.len = needed;
                self.fresh_buffers = false;
                Ok(all)
            }
            Err(e) => {
                self.reset();
                Err(Error::op(OP, &operands, e))
            }
        }
    }

    /// The bytes an append of `add` positions of keys and values shaped as `like` (one of them, any length along the
    /// dim) in `dtype` allocates: the new buffers when it passes the buffers' capacity (or follows a truncate), else
    /// none. The old buffers are freed once the new ones are filled.
    pub fn append_bytes(&self, like: &[usize], add: usize, dtype: DType) -> usize {
        let capacity = self.k.as_ref().and_then(|b| b.dim(self.dim).ok()).unwrap_or(0);
        let needed = self.len + add;
        let same = self.k.as_ref().is_some_and(|b| b.dtype() == dtype);
        if !self.fresh_buffers && same && capacity >= needed {
            return 0;
        }
        let new_capacity = capacity_after(capacity, needed, self.max_len, self.fresh_buffers);
        let rest: usize = like
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.dim)
            .map(|(_, d)| *d)
            .product();
        2usize
            .saturating_mul(new_capacity)
            .saturating_mul(rest)
            .saturating_mul(dtype.size_in_bytes())
    }

    /// The positions the buffers hold room for (0 before the first append).
    pub fn capacity(&self) -> usize {
        self.k.as_ref().and_then(|b| b.dim(self.dim).ok()).unwrap_or(0)
    }

    /// The bytes of the key and value buffers (their whole capacity, not only the positions held).
    pub fn bytes(&self) -> usize {
        let of = |t: &Option<Tensor>| {
            t.as_ref()
                .map_or(0, |t| t.elem_count().saturating_mul(t.dtype().size_in_bytes()))
        };
        of(&self.k).saturating_add(of(&self.v))
    }

    /// The keys so far, `None` when empty.
    pub fn k(&self) -> Result<Option<Tensor>> {
        self.view(self.k.as_ref())
    }

    /// The values so far, `None` when empty.
    pub fn v(&self) -> Result<Option<Tensor>> {
        self.view(self.v.as_ref())
    }

    fn view(&self, t: Option<&Tensor>) -> Result<Option<Tensor>> {
        match t {
            Some(t) if self.len > 0 => Ok(Some(t.narrow(self.dim, 0, self.len).op("KVCache", &[("buffer", t)])?)),
            _ => Ok(None),
        }
    }

    /// The dim keys and values are appended along.
    pub fn dim(&self) -> usize {
        self.dim
    }

    /// The positions held.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn max_len(&self) -> usize {
        self.max_len
    }

    /// Keeps the first `len` positions (a chat's cache kept up to the turn it shares with the next request).
    pub fn truncate(&mut self, len: usize) {
        if len < self.len {
            self.len = len;
            self.fresh_buffers = true;
        }
    }

    /// Keeps the first `len` positions and appends after them into the same buffers, with no copy: for a caller that
    /// holds no view of the positions past `len` (the next append writes over them, and a view still holding them on
    /// candle would see the new rows).
    pub fn truncate_in_place(&mut self, len: usize) {
        if len < self.len {
            self.len = len;
        }
    }

    /// Empties the cache and frees its buffers.
    pub fn reset(&mut self) {
        self.len = 0;
        self.k = None;
        self.v = None;
        self.fresh_buffers = false;
    }
}

/// Where an append writes: along `dim` at `at`, to hold `needed` of at most `max_len`; `fresh` for new buffers.
struct Slot {
    dim: usize,
    at: usize,
    needed: usize,
    max_len: usize,
    fresh: bool,
}

/// The length of new buffers for `needed` positions of at most `max_len`, the old ones `capacity` long: twice the old
/// ones when they are outgrown; after a truncate (`fresh`) the old length again, or twice `needed` when that is less,
/// never doubled; at least [`FIRST`] (or `max_len`) and `needed`.
fn capacity_after(capacity: usize, needed: usize, max_len: usize, fresh: bool) -> usize {
    let grown = if fresh {
        capacity.min(needed.saturating_mul(2))
    } else {
        capacity.saturating_mul(2)
    };
    grown.max(FIRST.min(max_len)).min(max_len).max(needed)
}

/// Writes `src` at `slot.at` in `buf`, first making a new buffer (see [`capacity_after`], with the kept rows)
/// when `buf` is too short, of another dtype, or `slot.fresh`; gives the view of the first `slot.needed`. The buffer is
/// taken out of `buf` for the write and put back, so on Burn it is the write's only holder and written in place.
fn grow_and_set(buf: &mut Option<Tensor>, src: &Tensor, slot: &Slot) -> tensor::Result<Tensor> {
    let Slot {
        dim,
        at,
        needed,
        max_len,
        fresh,
    } = *slot;
    let b = match buf.take() {
        Some(b) if !fresh && b.dim(dim)? >= needed && b.dtype() == src.dtype() => b,
        old => {
            let capacity = old.as_ref().map_or(0, |b| b.dim(dim).unwrap_or(0));
            let new_capacity = capacity_after(capacity, needed, max_len, fresh);
            let mut shape = src.dims().to_vec();
            shape[dim] = new_capacity;
            let mut new = Tensor::zeros(shape, src.dtype(), &src.device())?;
            if let Some(old) = old.filter(|_| at > 0) {
                new = new.slice_assign(&old.narrow(dim, 0, at)?.to_dtype(src.dtype())?.contiguous()?, dim, 0)?;
            }
            new
        }
    };
    let b = b.slice_assign(&src.contiguous()?, dim, at)?;
    let view = b.narrow(dim, 0, needed)?;
    *buf = Some(b);
    Ok(view)
}

#[cfg(test)]
#[path = "kv_cache_tests.rs"]
mod tests;
