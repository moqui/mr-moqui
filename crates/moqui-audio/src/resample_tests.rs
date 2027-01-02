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

//! The resampler (plans/archive/Comms-Framework.md §5.2): the voice band kept through a round trip, aliases stopped, and
//! a whole clip resampled at the speech models' rates (plans/archive/Machine-Learning.md §2.1.1).

use super::{resample, Resampler, MAX_RATIO};
use crate::test_util::{best_correlation, tone};
use crate::{level_dbov, FRAME};

#[test]
fn resampling_keeps_the_voice_band_and_stops_aliases() {
    for low in [8_000u32, 16_000] {
        let ratio = (48_000 / low) as usize;
        let pcm = tone(1_000.0, 10_000.0, 48_000, 48_000);
        let mut down = Resampler::new(48_000, low);
        let mut up = Resampler::new(low, 48_000);
        let (mut narrow, mut back) = (Vec::new(), Vec::new());
        for frame in pcm.as_chunks::<FRAME>().0 {
            let before = narrow.len();
            down.process(frame, &mut narrow);
            assert_eq!(narrow.len() - before, FRAME / ratio, "20 ms in, 20 ms out");
        }
        for frame in narrow.chunks_exact(FRAME / ratio) {
            up.process(frame, &mut back);
        }
        assert_eq!(back.len(), pcm.len());
        let (corr, lag) = best_correlation(&pcm[4_800..], &back[4_800..], 600);
        assert!(corr > 0.999, "{low} Hz round trip: correlation {corr:.5} at lag {lag}");
        let level = level_dbov(&back[4_800..]) - level_dbov(&pcm[4_800..]);
        assert!(level.abs() < 0.2, "{low} Hz round trip moved the level {level:.2} dB");

        // a tone above the narrow band's Nyquist frequency is stopped, not folded back
        let above = tone(f64::from(low) * 0.75, 10_000.0, 48_000, 48_000);
        let mut down = Resampler::new(48_000, low);
        let mut folded = Vec::new();
        down.process(&above, &mut folded);
        let attenuation = level_dbov(&folded[1_000..]) - level_dbov(&above);
        assert!(attenuation < -50.0, "{low} Hz: an alias only {attenuation:.1} dB down");
    }
}

#[test]
fn a_whole_clip_is_resampled_and_the_same_rate_is_a_copy() {
    let pcm = tone(440.0, 8_000.0, 24_000, 24_000);
    assert_eq!(resample(&pcm, 24_000, 24_000), pcm);
    let up = resample(&pcm, 24_000, 48_000);
    assert_eq!(up.len(), 48_000, "a second at 24 kHz is a second at 48 kHz");
    let back = resample(&up, 48_000, 16_000);
    assert_eq!(back.len(), 16_000);
    let expected = tone(440.0, 8_000.0, 16_000, 16_000);
    let (corr, lag) = best_correlation(&expected[1_600..], &back[1_600..], 200);
    assert!(corr > 0.999, "24 to 48 to 16 kHz: correlation {corr:.5} at lag {lag}");
}

/// Each phase sums to 1, so a constant comes out as itself whichever phase an output falls on, at the codecs' ratios
/// and at ratios of large integers (44.1 to 48 kHz is 147 to 160).
#[test]
fn every_phase_has_unity_gain_at_dc() {
    for (from, to) in [
        (48_000, 16_000),
        (16_000, 48_000),
        (8_000, 48_000),
        (24_000, 48_000),
        (48_000, 32_000),
        (44_100, 48_000),
        (22_050, 48_000),
        (44_100, 16_000),
        (48_000, 44_100),
    ] {
        let resampler = Resampler::new(from, to);
        for (p, phase) in resampler.phases.iter().enumerate() {
            let sum: f32 = phase.iter().sum();
            assert!((sum - 1.0).abs() < 1e-4, "{from} to {to} Hz: phase {p} sums to {sum}");
        }
        let out = resample(&[10_000; 8_000], from, to);
        let edge = resampler.delay() + 4;
        assert!(
            out[edge..out.len() - edge].iter().all(|s| (s - 10_000).abs() <= 1),
            "{from} to {to} Hz: a constant does not stay constant"
        );
    }
}

/// A sine through a ratio of large integers keeps its level and shape, and lines up with the input.
#[test]
fn a_sine_at_44_1_khz_resamples_to_48_and_16_khz() {
    for (to, hz) in [
        (48_000u32, 1_000.0),
        (48_000, 15_000.0),
        (16_000, 1_000.0),
        (16_000, 6_000.0),
    ] {
        let pcm = tone(hz, 10_000.0, 44_100, 44_100);
        let out = resample(&pcm, 44_100, to);
        let ideal = tone(hz, 10_000.0, to, to as usize);
        assert!(out.len().abs_diff(ideal.len()) <= 1, "{to} Hz: {} samples", out.len());
        let edge = to as usize / 20;
        let (body, wanted) = (&out[edge..out.len() - edge], &ideal[edge..out.len() - edge]);
        let (corr, lag) = best_correlation(wanted, body, 3);
        assert!(corr > 0.999, "{hz} Hz to {to} Hz: correlation {corr:.5} at lag {lag}");
        assert_eq!(lag, 0, "{hz} Hz to {to} Hz: the delay is taken out");
        let level = level_dbov(body) - level_dbov(wanted);
        assert!(level.abs() < 0.5, "{hz} Hz to {to} Hz: the level moved {level:.2} dB");
    }
}

/// The other rates a speech model or an upload brings, to 48 kHz and back.
#[test]
fn twenty_four_and_thirty_two_khz_round_trip_through_48() {
    for low in [24_000u32, 32_000] {
        let pcm = tone(1_000.0, 10_000.0, low, low as usize);
        let back = resample(&resample(&pcm, low, 48_000), 48_000, low);
        assert_eq!(back.len(), pcm.len());
        let edge = low as usize / 20;
        let (corr, lag) = best_correlation(&pcm[edge..pcm.len() - edge], &back[edge..pcm.len() - edge], 3);
        assert!(
            corr > 0.9999 && lag == 0,
            "{low} Hz: correlation {corr:.5} at lag {lag}"
        );
        let level = level_dbov(&back[edge..]) - level_dbov(&pcm[edge..]);
        assert!(level.abs() < 0.2, "{low} Hz round trip moved the level {level:.2} dB");
    }
}

/// A usual pair of rates runs at its own ratio; one of large integers runs at a near ratio within the filter's size, its
/// tone at its pitch and its clip at its length.
#[test]
fn an_unusual_rate_runs_at_a_near_ratio_within_the_filters_size() {
    for (from, to, ratio) in [
        (48_000, 16_000, (1, 3)),
        (11_025, 48_000, (640, 147)),
        (44_100, 16_000, (160, 441)),
    ] {
        let resampler = Resampler::new(from, to);
        assert_eq!((resampler.up, resampler.down), ratio, "{from} to {to} Hz");
    }
    for (from, to) in [
        (44_099u32, 48_000u32),
        (47_999, 16_000),
        (16_000, 22_051),
        (8_001, 48_000),
    ] {
        let resampler = Resampler::new(from, to);
        let (up, down) = (resampler.up, resampler.down);
        assert!(up.max(down) <= MAX_RATIO as usize, "{from} to {to} Hz: {up} to {down}");
        let off = (up as f64 / down as f64) / (f64::from(to) / f64::from(from)) - 1.0;
        assert!(off.abs() < 2.5e-4, "{from} to {to} Hz: {off} off");

        let pcm = tone(1_000.0, 10_000.0, from, from as usize / 5);
        let out = resample(&pcm, from, to);
        let ideal = tone(1_000.0, 10_000.0, to, to as usize / 5);
        assert!(
            out.len().abs_diff(ideal.len()) <= 3,
            "{from} to {to} Hz: {} samples",
            out.len()
        );
        let edge = to as usize / 20;
        let (corr, _) = best_correlation(&ideal[edge..ideal.len() - edge], &out[edge..ideal.len() - edge], 3);
        assert!(corr > 0.99, "{from} to {to} Hz: correlation {corr:.5}");
    }
}
