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

//! `torch.einsum` (plans/archive/Machine-Learning.md §2.1.2), which candle lacks: an equation in Einstein notation over
//! one or more operands, with `...` for broadcast dims and an implicit output (the labels used once, in order) when
//! there is no
//! `->`. Operands are contracted left to right; each pair becomes one batched matrix multiply (batch, kept and summed
//! labels permuted into place), a label no later operand or the output needs being summed out first. A label repeated
//! within one operand (a diagonal, `ii->i`) is not supported.

use std::collections::BTreeMap;

use crate::tensor::{self, Tensor};

use crate::error::{Error, OpContext, Result};

const OP: &str = "einsum";

/// The labels of the ellipsis dims: past every letter, numbered from the right.
fn ellipsis_label(j: usize) -> char {
    char::from_u32(0x100 + j as u32).unwrap_or('?')
}

/// One operand's labels, the ellipsis expanded to its rank.
fn labels_of(spec: &str, rank: usize, operand: usize) -> std::result::Result<(Vec<char>, usize), String> {
    let letters: usize = spec.replace("...", "").chars().count();
    let has_ellipsis = spec.contains("...");
    if !has_ellipsis && letters != rank {
        return Err(format!(
            "operand {operand} has {rank} dims but '{spec}' names {letters}"
        ));
    }
    if letters > rank {
        return Err(format!(
            "operand {operand} has {rank} dims but '{spec}' names {letters}"
        ));
    }
    let ellipsis = rank - letters;
    let mut out = Vec::with_capacity(rank);
    let (before, after) = spec.split_once("...").unwrap_or((spec, ""));
    for c in before.chars() {
        check_letter(c)?;
        out.push(c);
    }
    if has_ellipsis {
        for j in (0..ellipsis).rev() {
            out.push(ellipsis_label(j));
        }
    }
    for c in after.chars() {
        check_letter(c)?;
        out.push(c);
    }
    Ok((out, ellipsis))
}

fn check_letter(c: char) -> std::result::Result<(), String> {
    if c.is_ascii_alphabetic() {
        Ok(())
    } else {
        Err(format!("'{c}' is not a label: use letters and '...'"))
    }
}

/// `torch.einsum(equation, *operands)`.
pub fn einsum(equation: &str, operands: &[Tensor]) -> Result<Tensor> {
    let named: Vec<(String, &Tensor)> = operands
        .iter()
        .enumerate()
        .map(|(i, t)| (format!("operand{i}"), t))
        .collect();
    let described: Vec<(&str, &Tensor)> = named.iter().map(|(n, t)| (n.as_str(), *t)).collect();
    let fail = |m: String| Error::op(&format!("{OP} '{equation}'"), &described, m);
    let eq: String = equation.chars().filter(|c| !c.is_whitespace()).collect();
    let (lhs, rhs) = match eq.split_once("->") {
        Some((l, r)) => (l.to_string(), Some(r.to_string())),
        None => (eq.clone(), None),
    };
    let specs: Vec<&str> = lhs.split(',').collect();
    if specs.len() != operands.len() {
        return Err(fail(format!(
            "{} operands for {} in the equation",
            operands.len(),
            specs.len()
        )));
    }
    let mut labels = Vec::with_capacity(operands.len());
    let mut max_ellipsis = 0;
    for (i, (spec, t)) in specs.iter().zip(operands).enumerate() {
        let (l, e) = labels_of(spec, t.rank(), i).map_err(&fail)?;
        for (k, c) in l.iter().enumerate() {
            if l[..k].contains(c) {
                return Err(fail(format!(
                    "label '{c}' repeats in operand {i}: diagonals are not supported"
                )));
            }
        }
        max_ellipsis = max_ellipsis.max(e);
        labels.push(l);
    }
    // the size of each label; 1 broadcasts
    let mut sizes: BTreeMap<char, usize> = BTreeMap::new();
    for (l, t) in labels.iter().zip(operands) {
        for (c, &d) in l.iter().zip(t.dims()) {
            let s = sizes.entry(*c).or_insert(d);
            if *s == 1 {
                *s = d;
            } else if d != 1 && d != *s {
                return Err(fail(format!(
                    "label '{}' is {} in one operand and {d} in another",
                    show(*c),
                    *s
                )));
            }
        }
    }
    let output: Vec<char> = match &rhs {
        Some(r) => {
            let mut out = Vec::new();
            let (before, after) = r.split_once("...").unwrap_or((r.as_str(), ""));
            for c in before.chars() {
                check_letter(c).map_err(&fail)?;
                out.push(c);
            }
            if r.contains("...") {
                for j in (0..max_ellipsis).rev() {
                    out.push(ellipsis_label(j));
                }
            }
            for c in after.chars() {
                check_letter(c).map_err(&fail)?;
                out.push(c);
            }
            for c in &out {
                if !sizes.contains_key(c) {
                    return Err(fail(format!("output label '{}' is in no operand", show(*c))));
                }
            }
            out
        }
        None => {
            let mut out: Vec<char> = (0..max_ellipsis).rev().map(ellipsis_label).collect();
            let mut once: Vec<char> = sizes
                .keys()
                .copied()
                .filter(|c| c.is_ascii_alphabetic())
                .filter(|c| {
                    labels
                        .iter()
                        .map(|l| l.iter().filter(|x| *x == c).count())
                        .sum::<usize>()
                        == 1
                })
                .collect();
            once.sort_unstable();
            out.extend(once);
            out
        }
    };

    let mut current = (operands[0].clone(), labels[0].clone());
    for i in 1..operands.len() {
        let mut needed: Vec<char> = output.clone();
        for l in &labels[i + 1..] {
            needed.extend(l.iter().copied());
        }
        let next = (operands[i].clone(), labels[i].clone());
        let keep_a: Vec<char> = needed.iter().chain(next.1.iter()).copied().collect();
        let keep_b: Vec<char> = needed.iter().chain(current.1.iter()).copied().collect();
        let a = sum_out(current, &keep_a, &fail)?;
        let b = sum_out(next, &keep_b, &fail)?;
        current = contract(a, b, &needed, &sizes, &fail)?;
    }
    let (t, l) = sum_out(current, &output, &fail)?;
    let perm: Vec<usize> = output
        .iter()
        .map(|c| l.iter().position(|x| x == c).unwrap_or(0))
        .collect();
    if perm.iter().enumerate().all(|(i, &p)| i == p) {
        return Ok(t);
    }
    t.permute(perm).op(OP, &described)
}

fn show(c: char) -> String {
    if c.is_ascii_alphabetic() {
        c.to_string()
    } else {
        "...".to_string()
    }
}

/// Sums out the labels of `operand` that are not in `keep`.
fn sum_out(operand: (Tensor, Vec<char>), keep: &[char], fail: &dyn Fn(String) -> Error) -> Result<(Tensor, Vec<char>)> {
    let (mut t, mut l) = operand;
    for k in (0..l.len()).rev() {
        if !keep.contains(&l[k]) {
            t = t.sum(k).map_err(|e| fail(e.to_string()))?;
            l.remove(k);
        }
    }
    Ok((t, l))
}

/// One pair as a batched matrix multiply: `a` permuted to (batch, kept, summed), `b` to (batch, summed, kept).
fn contract(
    a: (Tensor, Vec<char>),
    b: (Tensor, Vec<char>),
    needed: &[char],
    sizes: &BTreeMap<char, usize>,
    fail: &dyn Fn(String) -> Error,
) -> Result<(Tensor, Vec<char>)> {
    let e = |err: tensor::Error| fail(err.to_string());
    let (ta, la) = a;
    let (tb, lb) = b;
    let batch: Vec<char> = la
        .iter()
        .copied()
        .filter(|c| lb.contains(c) && needed.contains(c))
        .collect();
    let summed: Vec<char> = la
        .iter()
        .copied()
        .filter(|c| lb.contains(c) && !needed.contains(c))
        .collect();
    let a_only: Vec<char> = la.iter().copied().filter(|c| !lb.contains(c)).collect();
    let b_only: Vec<char> = lb.iter().copied().filter(|c| !la.contains(c)).collect();
    let size = |c: &char| sizes.get(c).copied().unwrap_or(1);
    let product = |cs: &[char]| cs.iter().map(size).product::<usize>();
    let arrange = |t: Tensor, l: &[char], order: &[&[char]]| -> Result<Tensor> {
        let full: Vec<usize> = l.iter().map(size).collect();
        let t = if t.dims() != full.as_slice() {
            t.broadcast_as(full).map_err(e)?
        } else {
            t
        };
        let perm: Vec<usize> = order
            .iter()
            .flat_map(|cs| cs.iter())
            .map(|c| l.iter().position(|x| x == c).unwrap_or(0))
            .collect();
        t.permute(perm).and_then(|t| t.contiguous()).map_err(e)
    };
    let (bp, m, k, n) = (product(&batch), product(&a_only), product(&summed), product(&b_only));
    let ta = arrange(ta, &la, &[&batch, &a_only, &summed])?
        .reshape((bp, m, k))
        .map_err(e)?;
    let tb = arrange(tb, &lb, &[&batch, &summed, &b_only])?
        .reshape((bp, k, n))
        .map_err(e)?;
    let out = ta.matmul(&tb).map_err(e)?;
    let labels: Vec<char> = batch.iter().chain(&a_only).chain(&b_only).copied().collect();
    let dims: Vec<usize> = labels.iter().map(size).collect();
    Ok((out.reshape(dims).map_err(e)?, labels))
}

#[cfg(test)]
#[path = "einsum_tests.rs"]
mod tests;
