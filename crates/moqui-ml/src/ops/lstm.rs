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

//! An LSTM with `torch.nn.LSTM`'s weights and meaning (plans/archive/Machine-Learning.md §2.1.1, a fused block): stacked layers,
//! one or two directions, `batch_first`, an initial state. The input projection of every step is one matrix multiply per
//! layer and direction; the steps loop here, natively, never in the script. Gates are PyTorch's order (input, forget,
//! cell, output). `proj_size` is not supported.

use crate::tensor::{self, Tensor, D};

use crate::error::{Error, OpContext, Result};

const OP: &str = "LSTM";

/// One layer's weights in one direction: `weight_ih (4h, in)`, `weight_hh (4h, h)` and the two biases summed.
#[derive(Debug, Clone)]
pub struct LstmCell {
    pub weight_ih: Tensor,
    pub weight_hh: Tensor,
    pub bias: Option<Tensor>,
}

/// A stacked LSTM: `layers[l][d]` for layer `l` and direction `d` (0 forward, 1 reverse).
#[derive(Debug, Clone)]
pub struct Lstm {
    pub layers: Vec<Vec<LstmCell>>,
    pub hidden: usize,
    pub batch_first: bool,
}

/// What [`Lstm::forward`] gives: every step's output of the last layer, and the last hidden and cell state of every
/// layer and direction, `(layers * directions, batch, hidden)`.
pub struct LstmOutput {
    pub output: Tensor,
    pub h: Tensor,
    pub c: Tensor,
}

impl Lstm {
    pub fn directions(&self) -> usize {
        self.layers.first().map_or(1, Vec::len)
    }

    /// `lstm(x, (h0, c0))`: `x` is `(seq, batch, in)` (`(batch, seq, in)` with `batch_first`) or `(seq, in)` unbatched.
    pub fn forward(&self, x: &Tensor, state: Option<(&Tensor, &Tensor)>) -> Result<LstmOutput> {
        let mut operands = vec![("input", x)];
        if let Some((h, c)) = state {
            operands.push(("h0", h));
            operands.push(("c0", c));
        }
        let fail = |m: String| Error::op(OP, &operands, m);
        let unbatched = x.rank() == 2;
        let x = if unbatched {
            x.unsqueeze(1).op(OP, &operands)?
        } else if self.batch_first {
            x.transpose(0, 1).op(OP, &operands)?
        } else {
            x.clone()
        };
        let (seq, batch, _) = x.dims3().op(OP, &operands)?;
        let dirs = self.directions();
        let n_states = self.layers.len() * dirs;
        let initial = |t: &Tensor| -> Result<Tensor> {
            let t = if unbatched {
                t.unsqueeze(1).op(OP, &operands)?
            } else {
                t.clone()
            };
            if t.dims() != [n_states, batch, self.hidden] {
                return Err(fail(format!(
                    "an initial state must be ({n_states}, {batch}, {}), not {:?}",
                    self.hidden,
                    t.dims()
                )));
            }
            Ok(t)
        };
        let (h0, c0) = match state {
            Some((h, c)) => (Some(initial(h)?), Some(initial(c)?)),
            None => (None, None),
        };
        let mut input = x;
        let mut h_last = Vec::with_capacity(n_states);
        let mut c_last = Vec::with_capacity(n_states);
        for (l, cells) in self.layers.iter().enumerate() {
            let mut outs = Vec::with_capacity(dirs);
            for (d, cell) in cells.iter().enumerate() {
                let s = l * dirs + d;
                let pick = |t: &Option<Tensor>| -> Result<Option<Tensor>> {
                    t.as_ref().map(|t| t.get(s)).transpose().op(OP, &operands)
                };
                let (out, h, c) = run_direction(cell, &input, self.hidden, d == 1, pick(&h0)?, pick(&c0)?)
                    .map_err(|e| fail(format!("layer {l}{}: {e}", if d == 1 { " reverse" } else { "" })))?;
                outs.push(out);
                h_last.push(h);
                c_last.push(c);
            }
            input = if outs.len() == 1 {
                outs.remove(0)
            } else {
                Tensor::cat(&outs, D::Minus1).op(OP, &operands)?
            };
        }
        let mut output = input;
        let mut h = Tensor::stack(&h_last, 0).op(OP, &operands)?;
        let mut c = Tensor::stack(&c_last, 0).op(OP, &operands)?;
        if unbatched {
            output = output.squeeze(1).op(OP, &operands)?;
            h = h.squeeze(1).op(OP, &operands)?;
            c = c.squeeze(1).op(OP, &operands)?;
        } else if self.batch_first {
            output = output.transpose(0, 1).op(OP, &operands)?;
        }
        let _ = seq;
        Ok(LstmOutput { output, h, c })
    }
}

/// One direction of one layer over `x (seq, batch, in)`: the outputs `(seq, batch, h)` and the last `h` and `c`.
fn run_direction(
    cell: &LstmCell,
    x: &Tensor,
    hidden: usize,
    reverse: bool,
    h0: Option<Tensor>,
    c0: Option<Tensor>,
) -> tensor::Result<(Tensor, Tensor, Tensor)> {
    let (seq, batch, input) = x.dims3()?;
    let mut xw = x.reshape((seq * batch, input))?.matmul(&cell.weight_ih.t()?)?;
    if let Some(b) = &cell.bias {
        xw = xw.broadcast_add(b)?;
    }
    let xw = xw.reshape((seq, batch, 4 * hidden))?;
    let w_hh = cell.weight_hh.t()?.contiguous()?;
    let mut h = match h0 {
        Some(h) => h,
        None => Tensor::zeros((batch, hidden), x.dtype(), &x.device())?,
    };
    let mut c = match c0 {
        Some(c) => c,
        None => Tensor::zeros((batch, hidden), x.dtype(), &x.device())?,
    };
    let mut outs: Vec<Tensor> = Vec::with_capacity(seq);
    let steps: Vec<usize> = if reverse {
        (0..seq).rev().collect()
    } else {
        (0..seq).collect()
    };
    for t in steps {
        let gates = xw.get(t)?.add(&h.matmul(&w_hh)?)?;
        let chunks = gates.chunk(4, 1)?;
        let i = tensor::nn::sigmoid(&chunks[0])?;
        let f = tensor::nn::sigmoid(&chunks[1])?;
        let g = chunks[2].tanh()?;
        let o = tensor::nn::sigmoid(&chunks[3])?;
        c = f.mul(&c)?.add(&i.mul(&g)?)?;
        h = o.mul(&c.tanh()?)?;
        outs.push(h.clone());
    }
    if reverse {
        outs.reverse();
    }
    Ok((Tensor::stack(&outs, 0)?, h, c))
}

#[cfg(test)]
#[path = "lstm_tests.rs"]
mod tests;
