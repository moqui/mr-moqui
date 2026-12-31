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
use crate::ops::qwen4::test_util::{close, seq, tensor};
use crate::ops::qwen4::vision::EncodedImage;

fn held(start: usize, grid: (usize, usize), hash: u8) -> HeldImage {
    HeldImage {
        start,
        layout: Layout::Grid(grid.0, grid.1),
        hash: [hash; 32],
    }
}

fn images(list: &[HeldImage]) -> Images {
    let mut images = Images::default();
    for image in list {
        images.push(image.clone()).unwrap();
    }
    images
}

#[test]
fn an_image_takes_its_rows_and_columns_and_text_goes_on_past_the_longer() {
    // 4 of text, an image of 2 by 3 at place 4, one of text, an image of 3 by 1 at 11, then text
    let images = images(&[held(4, (2, 3), 1), held(11, (3, 1), 2)]);
    let want = [
        [0, 0, 0],
        [1, 1, 1],
        [2, 2, 2],
        [3, 3, 3],
        [4, 4, 4],
        [4, 4, 5],
        [4, 4, 6],
        [4, 5, 4],
        [4, 5, 5],
        [4, 5, 6],
        [7, 7, 7],
        [8, 8, 8],
        [8, 9, 8],
        [8, 10, 8],
        [11, 11, 11],
        [12, 12, 12],
    ];
    let got: Vec<[usize; 3]> = (0..want.len()).map(|p| images.at(p)).collect();
    assert_eq!(got, want);
    assert_eq!(images.text_run(0, 4), Some(0));
    assert_eq!(images.text_run(10, 1), Some(7));
    assert_eq!(images.text_run(14, 100), Some(11));
    assert_eq!(images.text_run(3, 2), None);
    assert_eq!(images.text_run(9, 2), None);
}

#[test]
fn a_sequence_is_split_only_inside_an_image() {
    let mut images = images(&[held(4, (2, 3), 1)]);
    let splits: Vec<usize> = (0..15).filter(|&len| images.splits(len)).collect();
    assert_eq!(splits, [5, 6, 7, 8, 9]);
    assert!(images.push(held(9, (1, 1), 2)).is_err(), "inside the last one");
    images.truncate(4);
    assert_eq!(images, Images::default());
}

#[test]
fn a_common_prefix_ends_before_an_image_or_after_it() {
    let text = |n: u32| (0..n).collect::<Vec<u32>>();
    // text, an image of 2 by 2, text: the same tokens whatever the image
    let tokens = [text(3), vec![99; 4], text(3)].concat();
    let one = [held(3, (2, 2), 1)];
    let other = [held(3, (2, 2), 2)];
    assert_eq!(common_prefix(&tokens, &one, &tokens, &one), 10);
    assert_eq!(common_prefix(&tokens, &one, &tokens, &other), 3, "another image");
    assert_eq!(
        common_prefix(&tokens, &[held(3, (4, 1), 1)], &tokens, &one),
        3,
        "another grid"
    );
    assert_eq!(
        common_prefix(&tokens, &one, &tokens, &[]),
        3,
        "tokens that are no image's"
    );
    // one stopped inside its image shares less than its own tokens
    assert_eq!(common_prefix(&tokens[..5], &one, &tokens, &one), 3);
    // up to the image, or past it and no further
    assert_eq!(common_prefix(&tokens[..3], &[], &tokens, &one), 3);
    assert_eq!(common_prefix(&tokens[..7], &one, &tokens, &one), 7);
    // a second image that differs
    let two = [tokens.clone(), vec![99; 4]].concat();
    let (a, b) = (
        [one[0].clone(), held(10, (2, 2), 5)],
        [one[0].clone(), held(10, (2, 2), 6)],
    );
    assert_eq!(common_prefix(&two, &a, &two, &b), 10);
    // texts that part before the images do
    let mut parted = tokens.clone();
    parted[1] = 50;
    assert_eq!(common_prefix(&parted, &other, &tokens, &one), 1);
}

#[test]
fn the_sections_are_interleaved() {
    let rope = Rope::new(64, 10_000_000.0, [11, 11, 10]);
    let parts: Vec<usize> = (0..32).map(|i| rope.part(i)).collect();
    let want: Vec<usize> = (0..32).map(|i| i % 3).collect();
    assert_eq!(parts, want, "11, 11 and 10 of 32 pairs take turns to the end");
    let rope = Rope::new(16, 10_000.0, [6, 1, 1]);
    assert_eq!(
        (0..8).map(|i| rope.part(i)).collect::<Vec<_>>(),
        [0, 1, 2, 0, 0, 0, 0, 0]
    );
}

/// The angles given against the rotation at a position, which text takes, and a block's from its first token.
#[test]
fn an_image_tokens_heads_turn_by_their_parts() {
    let (heads, d, rot) = (2, 8, 8);
    let rope = Rope::new(rot, 100.0, [2, 1, 1]);
    let images = images(&[held(2, (2, 3), 1)]);
    let turns = Turns::new(&rope, &images);
    let device = Device::Cpu;
    assert!(matches!(turns.tokens(0, 2, &device).unwrap(), Turn::From(0)));
    assert!(matches!(turns.tokens(8, 3, &device).unwrap(), Turn::From(5)));
    assert!(matches!(turns.blocks(0, 1, 4, &device).unwrap(), Turn::From(0)));
    let Turn::By(cos, sin) = turns.tokens(1, 8, &device).unwrap() else {
        panic!("an image's tokens turn each by its own angles");
    };
    let Turn::By(block_cos, _) = turns.blocks(1, 2, 4, &device).unwrap() else {
        panic!("the blocks from inside an image on");
    };
    // places 4 and 8: the image's third token, at (2, 2, 4), and the text's first after it
    let (all, blocks) = (cos.to_vec2::<f32>().unwrap(), block_cos.to_vec2::<f32>().unwrap());
    assert_eq!(blocks, [all[3].clone(), all[7].clone()]);

    let x = seq(8 * heads * d, 7);
    let norm = seq(d, 8);
    let c = |t: &Tensor| t.as_candle().unwrap().clone();
    let (xt, nt) = (c(&tensor(&x, &[8, heads * d])), c(&tensor(&norm, &[d])));
    let (fused, _) =
        crate::ops::qwen4::qk_norm_turn(&xt, &xt, &nt, &nt, &c(&cos), &c(&sin), heads, heads, 1e-6).unwrap();
    let plain = crate::ops::qwen4::norm_turn_plain(&xt, &nt, &c(&cos), &c(&sin), heads, 1e-6).unwrap();
    let mut want = Vec::new();
    for (row, x) in x.chunks_exact(d).enumerate() {
        let position = images.at(1 + row / heads);
        let rms = (x.iter().map(|v| v * v).sum::<f32>() / d as f32 + 1e-6).sqrt();
        let mut y: Vec<f32> = x.iter().zip(&norm).map(|(v, w)| v / rms * w).collect();
        for i in 0..rot / 2 {
            let angle = position[[0, 1, 2, 0][i]] as f32 * 100f32.powf(-(i as f32) / 4.0);
            let (a, b) = (y[i], y[i + rot / 2]);
            y[i] = a * angle.cos() - b * angle.sin();
            y[i + rot / 2] = a * angle.sin() + b * angle.cos();
        }
        want.extend(y);
    }
    close(&fused.flatten_all().unwrap().to_vec1().unwrap(), &want, 1e-5);
    close(&plain.flatten_all().unwrap().to_vec1().unwrap(), &want, 1e-5);
}

/// Tokens with positions of their own, `embedded` of them image tokens, that take `advance` positions.
fn placed(start: usize, positions: &[[i32; 3]], advance: usize, embedded: Vec<Range<usize>>) -> HeldImage {
    let placed = Placed::new(positions.to_vec(), advance, embedded).unwrap();
    HeldImage {
        start,
        layout: Layout::Placed(Arc::new(placed)),
        hash: [7; 32],
    }
}

/// A picture between its marks, the first mark a step back from it, and a sound after it that goes on as text.
#[test]
fn placed_tokens_have_the_positions_given_and_text_goes_on_past_what_they_take() {
    let marks = [[0, -1, -1], [0, 0, 0], [0, 0, 1], [0, 1, 0], [0, 1, 1], [0, 2, 2]];
    let sound = [[0, 0, 0], [1, 1, 1], [2, 2, 2]];
    let images = images(&[
        placed(2, &marks, 3, std::iter::once(1..5).collect()),
        placed(9, &sound, 3, std::iter::once(0..3).collect()),
    ]);
    let want = [
        [0, 0, 0],
        [1, 1, 1],
        [2, 1, 1],
        [2, 2, 2],
        [2, 2, 3],
        [2, 3, 2],
        [2, 3, 3],
        [2, 4, 4],
        [5, 5, 5],
        [6, 6, 6],
        [7, 7, 7],
        [8, 8, 8],
        [9, 9, 9],
    ];
    let got: Vec<[usize; 3]> = (0..want.len()).map(|p| images.at(p)).collect();
    assert_eq!(got, want);
    let refused = |positions: usize, advance, runs| Placed::new(vec![[0; 3]; positions], advance, runs).is_err();
    let run = |r: Range<usize>| vec![r];
    assert!(refused(0, 0, run(0..1)), "no tokens");
    assert!(refused(2, 3, run(0..1)), "more positions than tokens");
    assert!(refused(2, 2, run(1..3)), "a run past the tokens");
    assert!(refused(2, 2, run(1..1)), "an empty run");
    assert!(refused(4, 4, vec![2..3, 0..1]), "runs out of order");
    assert!(refused(2, 2, Vec::new()), "no embedding");
}

/// The embeddings go over the image tokens alone, whatever piece of the sequence runs.
#[test]
fn placed_embeddings_go_over_their_runs_in_any_piece() {
    let layout = Placed::new(vec![[0; 3]; 7], 7, vec![1..3, 4..6]).unwrap();
    let embeds = tensor(&[1., 2., 3., 4., 5., 6., 7., 8.], &[4, 2]);
    let image = EncodedImage::laid_out([1; 32], Layout::Placed(Arc::new(layout)), embeds).unwrap();
    let spans = [ImageSpan {
        start: 2,
        image: Arc::new(image),
    }];
    let want: Vec<f32> = [0, 0, 0, 1, 3, 0, 5, 7, 0, 0]
        .iter()
        .flat_map(|&v| if v == 0 { [0., 0.] } else { [v as f32, v as f32 + 1.] })
        .collect();
    for piece in [1, 2, 3, 10] {
        let rows = Tensor::zeros((10, 2), DType::F32, &Device::Cpu).unwrap();
        for place in (0..10).step_by(piece) {
            write_embeds(&rows, place, place, piece.min(10 - place), &spans).unwrap();
        }
        let got = rows.flatten_all().unwrap().to_vec1::<f32>().unwrap();
        assert_eq!(got, want, "pieces of {piece}");
    }
}
