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

//! Contexts of the tiny model (tests/common/qwen4.rs): the drafting block's own rows, which no answer shows, and the
//! bits of text.

use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use crate::ops::qwen4::positions::Images;
use crate::ops::qwen4::vision::EncodedImage;
use crate::ops::qwen4::Placement;
use crate::tensor::Device;

#[allow(dead_code)]
#[path = "../../../tests/common/qwen4.rs"]
mod tiny;

struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The tiny model with its block; `sections` false for a file that names none.
fn model(name: &str, sections: bool) -> (Files, Qwen4) {
    let dir = std::env::temp_dir().join(format!("moqui-ml-context-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    tiny::write_body(&dir, sections);
    let placement = Placement {
        mtp: true,
        ..Placement::cpu()
    };
    let model = Qwen4::load_on(&dir.join(tiny::FILES[0]), Some(&dir.join(tiny::FILES[1])), &placement).unwrap();
    (Files(dir), model)
}

fn image(model: &Qwen4, seed: u8, grid: (usize, usize)) -> Arc<EncodedImage> {
    let n = grid.0 * grid.1 * model.d;
    let values: Vec<f32> = (0..n).map(|i| ((i * 7 + 13 * seed as usize) as f32).sin()).collect();
    let embeds = Tensor::from_vec(values, (grid.0 * grid.1, model.d), &Device::Cpu).unwrap();
    Arc::new(EncodedImage::new([seed; 32], grid, embeds).unwrap())
}

/// The block's cache at the places it has read.
fn block(c: &Context) -> Vec<f32> {
    let attn = &c.mtp.as_ref().unwrap().attn;
    let cache = attn.cache.narrow(2, 0, attn.len).unwrap().contiguous().unwrap();
    cache.flatten_all().unwrap().to_vec1::<f32>().unwrap()
}

/// The block reads an image's own rows at its own positions: what it holds of a prompt is what it makes of the main
/// model's residuals with them, which another image's rows, none, or the positions of text change.
#[test]
fn the_drafting_block_reads_an_image_where_it_is() {
    let (_files, model) = model("block", true);
    let token = model.image_token.unwrap();
    let prompt: Vec<u32> = [vec![97, 98], vec![token; 12], vec![99, 100, 101]].concat();
    let spans = |seed| {
        vec![ImageSpan {
            start: 2,
            image: image(&model, seed, (3, 4)),
        }]
    };
    let ours = spans(1);
    let mut c = model.context(64, 1).unwrap();
    c.prefill_images(&model, &prompt, &ours).unwrap();
    let got = block(&c);

    // The second token already has an unread pair. The image still starts
    // at absolute position two when its remaining prompt joins that pair.
    let mut pending = model.context(64, 1).unwrap();
    pending.prefill(&model, &prompt[..1]).unwrap();
    pending.accept(&model, prompt[1]).unwrap();
    pending
        .prefill_images(
            &model,
            &prompt[2..],
            &[ImageSpan {
                start: 0,
                image: ours[0].image.clone(),
            }],
        )
        .unwrap();

    // the same residuals, the block alone
    let mut state = model.state(64).unwrap();
    let (h, _) = model.forward_hidden(&prompt, &ours, &mut state).unwrap();
    let first = Tensor::zeros((1, model.hc, model.d), DType::F32, &Device::Cpu).unwrap();
    let before = Tensor::cat(&[first, h.narrow(0, 0, prompt.len() - 1).unwrap()], 0).unwrap();
    let mut reader = model.context(64, 1).unwrap();
    let mut alone = |images: &[ImageSpan], held: &Images| {
        let mut state = model.mtp_state(64).unwrap();
        model
            .mtp_forward_many(&mut [MtpSeq {
                h: before.clone(),
                tokens: prompt.clone(),
                images,
                held,
                state: &mut state,
            }])
            .unwrap();
        reader.mtp = Some(state);
        block(&reader)
    };
    let apart = |a: &[f32], b: &[f32]| {
        assert_eq!(a.len(), b.len());
        a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    };
    let held = state.images.clone();
    let expected = alone(&ours, &held);
    assert!(apart(&got, &expected) < 1e-4);
    assert!(apart(&block(&pending), &expected) < 1e-4);
    for (what, other) in [
        ("another image's rows", alone(&spans(2), &held)),
        ("no rows of an image", alone(&[], &held)),
        ("the positions of text", alone(&ours, &Images::default())),
    ] {
        assert!(apart(&got, &other) > 1e-2, "{what}: {}", apart(&got, &other));
    }
}

/// However many tokens were decided with no drafts, the pending one can be dropped: the block has not read its pair.
#[test]
fn a_dropped_pending_token_leaves_the_block_where_the_context_is() {
    let (_files, model) = model("pending", true);
    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    let mut c = model.context(256, 1).unwrap();
    c.prefill(&model, &[97, 98, 99]).unwrap();
    let mut read = 0;
    for _ in 0..2 * PAIRS_HELD + 2 {
        c.step(&model, &greedy, 0).unwrap();
        let mut dropped = c.snapshot().unwrap();
        dropped.drop_pending();
        read = dropped.mtp.as_ref().unwrap().attn.len;
        assert_eq!(read + dropped.pend_t.len(), dropped.tokens.len());
    }
    assert!(read > PAIRS_HELD, "the block read some on the way: {read}");
}

/// A context beside another's prompt keeps the residuals of its own tokens, not the step's rows that they were among.
#[test]
fn a_context_keeps_no_more_than_its_own_rows_of_a_step() {
    let (_files, mut model) = model("rows", true);
    model.prefill_chunk = 64;
    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    let row = model.hc * model.d;
    let held = |t: &Tensor| {
        let t = t.as_candle().unwrap();
        let (storage, _) = t.storage_and_layout();
        match &*storage {
            candle_core::Storage::Cpu(candle_core::CpuStorage::F32(v)) => v.len() / row,
            _ => panic!("another storage"),
        }
    };
    for drafts in [0, 2] {
        let (mut replying, mut prompting) = (model.context(512, 1).unwrap(), model.context(512, 2).unwrap());
        replying.prefill(&model, &[97; 50]).unwrap();
        assert_eq!(held(replying.last_h.as_ref().unwrap()), 1, "after its prompt");
        replying.step(&model, &greedy, 0).unwrap();
        prompting.queue(&[98; 300]).unwrap();
        while prompting.queued() > 0 {
            Context::step_many(
                &model,
                &mut [(&mut replying, &greedy, drafts), (&mut prompting, &greedy, 0)],
            )
            .unwrap();
            let kept = replying.pend_h.iter().chain(&replying.last_h).map(held).max().unwrap();
            assert!(kept <= 1 + drafts, "{kept} rows held, drafting {drafts}");
        }
        assert_eq!(
            held(prompting.last_h.as_ref().unwrap()),
            1,
            "after a prompt beside another"
        );
    }
}

/// A step that leaves the choice to the caller runs its pending token with the others', and its next step is the one the same
/// token alone would give; what a step keeps of its drafts ends at the token it goes until.
#[test]
fn a_step_leaves_a_choice_to_the_caller() {
    let (_files, model) = model("choice", true);
    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    let started = |ids: &[u32]| {
        let mut c = model.context(128, 1).unwrap();
        c.prefill(&model, ids).unwrap();
        c.accept(&model, 99).unwrap();
        c
    };
    let (mut alone, mut ours, mut other) = (started(&[97, 98]), started(&[97, 98]), started(&[101, 102, 103]));
    for token in [100, 104, 105] {
        let logits = Take {
            logits: true,
            drafts: 2,
            ..Take::default()
        };
        let got = Context::step_many(
            &model,
            &mut [(&mut ours, &greedy, logits), (&mut other, &greedy, Take::from(1))],
        );
        let got = got.unwrap();
        assert!(got[0].is_empty() && !got[1].is_empty());
        assert_eq!(ours.pending(), None);
        let (a, b) = (alone.logits(&model).unwrap(), ours.logits(&model).unwrap());
        let off = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
        assert!(off < 1e-4, "{off} off");
        alone.accept(&model, token).unwrap();
        ours.accept(&model, token).unwrap();
    }
    assert_eq!(alone.tokens(), ours.tokens());

    assert_eq!(cut(&[5, 6, 7], 3, 8, Some(6)), (1, 6));
    assert_eq!(
        cut(&[5, 6, 7], 1, 9, Some(6)),
        (1, 9),
        "a draft that was not kept ends nothing"
    );
    assert_eq!(cut(&[5, 6], 2, 7, Some(7)), (2, 7));
    assert_eq!(cut(&[5, 6], 2, 7, None), (2, 7));
}

/// Text takes the same bits whether the model's file knows of images or not, through pieces, a batch, drafts and a
/// park, and a file that does not refuses an image.
#[test]
fn text_has_the_same_bits_where_the_model_takes_images() {
    let (_with, sees) = model("sees", true);
    let (_without, blind) = model("blind", false);
    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    let run = |model: &Qwen4| {
        let mut bits: Vec<u32> = Vec::new();
        let (mut a, mut b) = (model.context(256, 1).unwrap(), model.context(256, 2).unwrap());
        let prompt: Vec<u32> = (0..90).map(|i| 97 + i * 7 % 26).collect();
        a.prefill(model, &prompt[..50]).unwrap();
        b.queue(&prompt[30..]).unwrap();
        for _ in 0..12 {
            let mut steps = [(&mut a, &greedy, 2), (&mut b, &greedy, 0)];
            bits.extend(Context::step_many(model, &mut steps).unwrap().concat());
        }
        let slot = model.context(256, 3).unwrap();
        let mut a = a.park(model, None).unwrap().resume(model, &slot).unwrap();
        a.prefill(model, &prompt[50..]).unwrap();
        for c in [&mut a, &mut b] {
            bits.extend(c.logits(model).unwrap().iter().map(|v| v.to_bits()));
            bits.extend(block(c).iter().map(|v| v.to_bits()));
        }
        bits
    };
    assert!(run(&sees) == run(&blind), "text's bits are not the same");

    let images = [ImageSpan {
        start: 0,
        image: image(&blind, 1, (1, 2)),
    }];
    let mut c = blind.context(64, 1).unwrap();
    let refused = c.queue_images(&[sees.image_token.unwrap(); 2], &images).unwrap_err();
    assert!(refused.to_string().contains("reads text only"), "{refused}");
}

/// Exercise both sides of the n-gram injection without requiring two GPUs. Running
/// one chunk per call keeps the same FP16 boundary but prevents any overlap.
#[test]
fn pipelined_chunks_keep_their_states_across_a_text_prefix_and_a_partial_tail() {
    let (_files, mut model) = model("pipeline", true);
    model.prefill_chunk = 8;
    let prompt: Vec<u32> = (32..69).collect();
    assert!(model.pipeline_split(prompt.len()).is_none());
    for split in 1..=2 {
        let run = |width| {
            let mut state = model.state(64).unwrap();
            model.forward(&[81, 72], &mut state).unwrap();
            let mut logits = None;
            for piece in prompt.chunks(width) {
                logits = Some(model.pipeline(piece, &mut state, split).unwrap());
            }
            assert_eq!(state.len, 2 + prompt.len());
            let head = logits.unwrap().flatten_all().unwrap().to_vec1::<f32>().unwrap();
            (head, model.forward(&[75], &mut state).unwrap())
        };
        assert_eq!(run(prompt.len()), run(model.prefill_chunk));
    }
}

#[test]
fn pipeline_feeds_every_draft_pair_once_and_releases_a_failed_context() {
    let (_files, mut model) = model("draft-pipeline", true);
    model.prefill_chunk = 8;
    let prompt: Vec<u32> = (32..69).collect();
    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    let run = |width| {
        let mut c = model.context(96, 7).unwrap();
        c.prefill(&model, &[81, 72]).unwrap();
        for _ in 0..3 {
            c.step(&model, &greedy, 0).unwrap();
        }
        assert_eq!(c.pend_t.len(), 3);
        let mut left = prompt.as_slice();
        while !left.is_empty() {
            let n = left.len().min(width - usize::from(c.pending().is_some()));
            c.queue(&left[..n]).unwrap();
            left = &left[n..];
            while c.queued() > 0 {
                c.pipeline_group(&model, 1).unwrap();
            }
        }
        assert_eq!(c.tokens().len(), 42);
        assert_eq!(c.mtp.as_ref().unwrap().attn.len, c.tokens().len());
        assert!(c.pend_t.is_empty() && c.pend_h.is_empty());
        let cache = block(&c);
        let next = c.step(&model, &greedy, 2).unwrap();
        let checked = c.step(&model, &greedy, 2).unwrap();
        (cache, next, checked, c.stats().accepted)
    };
    // The pending token occupies the first chunk's first position.
    assert_eq!(run(prompt.len() + 1), run(8));

    let mut broken = model.context(96, 1).unwrap();
    broken.queue(&prompt).unwrap();
    broken.mtp = Some(model.mtp_state(8).unwrap());
    assert!(broken.pipeline_group(&model, 1).is_err());
    assert_eq!(broken.max_len(), 0);
    assert!(broken.mtp.is_none() && broken.state.mixers.is_empty());
}

#[test]
fn a_failed_prefill_cannot_rewind_or_continue_either_stage() {
    let (_files, mut model) = model("failed-pipeline", true);
    model.prefill_chunk = 4;
    for invalid in [false, true] {
        // Either fill the suffix's attention cache first, or fail the
        // producer's next embedding lookup after the first handoff.
        let mut state = model.state(if invalid { 32 } else { 5 }).unwrap();
        let _ = model.forward_checked(&[60, 61], &mut state).unwrap();
        let mut prompt = vec![42; 16];
        if invalid {
            prompt[4] = u32::MAX;
        }
        assert!(model.pipeline(&prompt, &mut state, 1).is_err());
        assert!(model.rollback(&mut state, 1).is_err());
        assert!(model.forward(&[62], &mut state).is_err());
    }
}

/// A context's hidden state is what the output head makes the next token's logits of, whichever way its last token ran,
/// with a block that drafts and without.
#[test]
fn the_hidden_state_is_the_last_token_runs() {
    let (_files, mut with) = model("hidden", true);
    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    for block in [true, false] {
        if !block {
            with.mtp = None;
        }
        for chunk in [0, 5] {
            with.prefill_chunk = chunk;
            let mut c = with.context(128, 0).unwrap();
            assert!(c.hidden(&with).is_err(), "nothing has run");
            let of = |c: &mut Context| {
                let logits = c.logits(&with).unwrap();
                let hidden = c.hidden(&with).unwrap();
                assert_eq!(hidden.dims(), [1, with.d]);
                let again = row(&with.output.forward(&hidden).unwrap(), 0).unwrap();
                let off = again.iter().zip(&logits).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
                assert!(off < 1e-4, "{off} off, block {block}, pieces of {chunk}");
            };
            c.prefill(&with, &[5, 9, 11, 7, 30, 41, 12, 8]).unwrap();
            of(&mut c);
            c.accept(&with, 17).unwrap();
            of(&mut c);
            c.step(&with, &greedy, 0).unwrap();
            c.step(&with, &greedy, 2).unwrap();
            of(&mut c);
        }
    }
}
