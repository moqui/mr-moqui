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

use super::*;
use crate::ops::qwen4::positions::{HeldImage, Images, Layout, Rope};
use crate::ops::qwen4::test_util::{seq, tensor};

const D_MODEL: usize = 6;
const HEADS: usize = 2;
const DIM: usize = 8;
const ROT: usize = 4;
const BLOCK: usize = 4;
/// Two blocks a token.
const TOP_K: usize = 8;

struct Weights {
    q: Vec<f32>,
    k: Vec<f32>,
    q_norm: Vec<f32>,
    k_norm: Vec<f32>,
}

fn weights() -> Weights {
    Weights {
        q: seq(HEADS * DIM * D_MODEL, 41),
        k: seq(DIM * D_MODEL, 42),
        q_norm: seq(DIM, 43),
        k_norm: seq(DIM, 44),
    }
}

fn inv_freq() -> Vec<f32> {
    (0..ROT / 2)
        .map(|i| (1.0 / 10_000f64.powf((2 * i) as f64 / ROT as f64)) as f32)
        .collect()
}

fn indexer(w: &Weights) -> Indexer {
    Indexer {
        q: Linear::dense(tensor(&w.q, &[HEADS * DIM, D_MODEL]), None),
        k: Linear::dense(tensor(&w.k, &[DIM, D_MODEL]), None),
        q_norm: tensor(&w.q_norm, &[DIM]),
        k_norm: tensor(&w.k_norm, &[DIM]),
        heads: HEADS,
        dim: DIM,
        rope_dims: ROT,
        inv_freq: tensor(&inv_freq(), &[ROT / 2]),
        block: BLOCK,
        top_k: TOP_K,
        eps: 1e-6,
    }
}

/// Text's rotations.
fn text(rope: &Rope) -> Turns<'_> {
    Turns::new(rope, &Images::default())
}

fn rope() -> Rope {
    Rope::new(ROT, 10_000.0, [1, 1, 0])
}

fn matvec(w: &[f32], x: &[f32], out: usize) -> Vec<f32> {
    let n = x.len();
    (0..out).map(|o| (0..n).map(|i| w[o * n + i] * x[i]).sum()).collect()
}

/// The first pair of `x` turned by the time of `pos`, the second by the row.
fn norm_rope(x: &[f32], w: &[f32], pos: [usize; 3]) -> Vec<f32> {
    let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32 + 1e-6).sqrt();
    let mut y: Vec<f32> = x.iter().zip(w).map(|(v, w)| v / rms * w).collect();
    let half = ROT / 2;
    for (i, f) in inv_freq().iter().enumerate() {
        let (s, c) = (pos[i] as f32 * f).sin_cos();
        let (a, b) = (y[i], y[i + half]);
        y[i] = a * c - b * s;
        y[i + half] = a * s + b * c;
    }
    y
}

/// Each token's places, sorted, by the formulas of the module doc.
fn reference(w: &Weights, x: &[f32], t: usize, images: &Images) -> Vec<Vec<u32>> {
    let raw: Vec<Vec<f32>> = (0..t)
        .map(|i| matvec(&w.k, &x[i * D_MODEL..(i + 1) * D_MODEL], DIM))
        .collect();
    let blocks: Vec<Vec<f32>> = (0..t / BLOCK)
        .map(|b| {
            let mean: Vec<f32> = (0..DIM)
                .map(|j| (0..BLOCK).map(|m| raw[b * BLOCK + m][j]).sum::<f32>() / BLOCK as f32)
                .collect();
            norm_rope(&mean, &w.k_norm, images.at(b * BLOCK))
        })
        .collect();
    (0..t)
        .map(|p| {
            let q = matvec(&w.q, &x[p * D_MODEL..(p + 1) * D_MODEL], HEADS * DIM);
            let heads: Vec<Vec<f32>> = (0..HEADS)
                .map(|h| norm_rope(&q[h * DIM..(h + 1) * DIM], &w.q_norm, images.at(p)))
                .collect();
            let visible = (p + 1) / BLOCK;
            let score = |b: usize| -> f32 {
                heads
                    .iter()
                    .map(|q| q.iter().zip(&blocks[b]).map(|(a, k)| a * k).sum::<f32>().max(0.0))
                    .sum::<f32>()
                    / (DIM as f32).sqrt()
            };
            let mut order: Vec<usize> = (0..visible).collect();
            order.sort_by(|&a, &b| score(b).total_cmp(&score(a)));
            order.truncate(TOP_K / BLOCK);
            let mut out: Vec<u32> = order
                .iter()
                .flat_map(|&b| (b * BLOCK..(b + 1) * BLOCK).map(|j| j as u32))
                .chain((visible * BLOCK..=p).map(|j| j as u32))
                .collect();
            out.sort();
            out
        })
        .collect()
}

/// A selection's rows as sorted position lists, every position up to the token's where there is none.
fn rows(sel: Option<Tensor>, t: usize, len0: usize) -> Vec<Vec<u32>> {
    match sel {
        Some(sel) => {
            let n = sel.dim(1).unwrap();
            let v = sel.flatten_all().unwrap().to_vec1::<u32>().unwrap();
            (0..t)
                .map(|i| {
                    let mut r: Vec<u32> = v[i * n..(i + 1) * n]
                        .iter()
                        .cloned()
                        .filter(|&j| j != u32::MAX)
                        .collect();
                    r.sort();
                    r
                })
                .collect()
        }
        None => (0..t).map(|i| (0..=(len0 + i) as u32).collect()).collect(),
    }
}

#[test]
fn a_token_sees_its_best_blocks_and_its_tail_whole_or_in_pieces() {
    let w = weights();
    let ix = indexer(&w);
    let rope = rope();
    let turns = text(&rope);
    let t = 13;
    let x = seq(t * D_MODEL, 45);
    let want = reference(&w, &x, t, &Images::default());
    // Up to two blocks seen (positions 0 to 10; at 11 the third is complete) a token sees all of its positions.
    for (p, r) in want.iter().enumerate().take(11) {
        assert_eq!(r, &(0..=p as u32).collect::<Vec<_>>(), "position {p}");
    }
    assert_eq!(want[11].len(), 8, "position 11 picks two blocks: {:?}", want[11]);
    assert_eq!(want[12].len(), 9, "position 12 two blocks and its tail: {:?}", want[12]);

    let mut state = ix.state(16, &Device::Cpu).unwrap();
    let (sel, _) = ix.select(&tensor(&x, &[t, D_MODEL]), &mut state, &turns).unwrap();
    assert_eq!(rows(sel, t, 0), want);

    let mut state = ix.state(16, &Device::Cpu).unwrap();
    let mut got = Vec::new();
    for (start, len) in [(0, 5), (5, 1), (6, 4), (10, 3)] {
        let xi = tensor(&x[start * D_MODEL..(start + len) * D_MODEL], &[len, D_MODEL]);
        let (sel, _) = ix.select(&xi, &mut state, &turns).unwrap();
        got.extend(rows(sel, len, start));
    }
    assert_eq!(got, want);
}

#[test]
fn a_call_steps_back_to_after_any_of_its_tokens() {
    let w = weights();
    let ix = indexer(&w);
    let rope = rope();
    let turns = text(&rope);
    let t = 13;
    let x = seq(t * D_MODEL, 45);
    let want = reference(&w, &x, t, &Images::default());
    let part = |start: usize, len: usize| tensor(&x[start * D_MODEL..(start + len) * D_MODEL], &[len, D_MODEL]);
    // Six tokens, then five (completing a block and starting the next), stepped back to after 1 to 5 of them.
    for keep in 1..=5 {
        let mut state = ix.state(16, &Device::Cpu).unwrap();
        ix.select(&part(0, 6), &mut state, &turns).unwrap();
        let before = state.clone();
        let (_, read) = ix.select(&part(6, 5), &mut state, &turns).unwrap();
        let mut state = before.after(&read, 6, keep, BLOCK).unwrap();
        let rest = t - 6 - keep;
        let (sel, _) = ix.select(&part(6 + keep, rest), &mut state, &turns).unwrap();
        assert_eq!(rows(sel, rest, 6 + keep), want[6 + keep..], "keep {keep}");
    }
}

/// An image of 3 by 5 from the middle of a block to the middle of another: the queries turn by their own positions and
/// a block's key by its first token's, in whatever pieces they come.
#[test]
fn an_image_turns_the_queries_and_the_block_keys() {
    let w = weights();
    let ix = indexer(&w);
    let mut images = Images::default();
    images
        .push(HeldImage {
            start: 6,
            layout: Layout::Grid(3, 5),
            hash: [1; 32],
        })
        .unwrap();
    let t = 34;
    let x = seq(t * D_MODEL, 46);
    let want = reference(&w, &x, t, &images);
    assert_ne!(
        want,
        reference(&w, &x, t, &Images::default()),
        "its positions change what is picked"
    );
    let rope = rope();
    let turns = Turns::new(&rope, &images);
    for pieces in [vec![t], vec![3, 5, 1, 8, 4, 1, 1, 11], vec![1; t]] {
        let mut state = ix.state(40, &Device::Cpu).unwrap();
        let (mut start, mut got) = (0, Vec::new());
        for len in pieces {
            let xi = tensor(&x[start * D_MODEL..(start + len) * D_MODEL], &[len, D_MODEL]);
            let (sel, _) = ix.select(&xi, &mut state, &turns).unwrap();
            got.extend(rows(sel, len, start));
            start += len;
        }
        assert_eq!(got, want);
    }
}

/// However long the context, a chunk's scores stay within 8 MiB, which CUDA's pool holds in the parts it has.
#[test]
fn a_chunks_scores_stay_small() {
    for seen in [513, 8_000, 32_768] {
        let tokens = tokens_at_once(4, seen, 512);
        assert!((1..=512).contains(&tokens));
        assert!(tokens * 4 * seen * 4 <= 8 << 20, "{tokens} tokens of {seen} blocks");
    }
    assert_eq!(tokens_at_once(4, 600, 32), 32, "a short piece whole");
}
