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

//! Streaming sample rate conversion between the codecs' rates and the mixer's (plans/archive/Comms-Framework.md §5.2): 8 kHz
//! G.711 and 16 kHz G.722 to and from 48 kHz, and any other pair of rates (plans/archive/Machine-Learning.md §2.1.1: a
//! speech model's 16 kHz in and 24 kHz out, a 44.1 kHz upload). A polyphase FIR: a Kaiser-windowed sinc low-pass at the
//! lower rate's band edge, run as `up` phases and kept every `down`th output, each phase scaled to unity gain at DC. In
//! house rather than `rubato`, whose general (and asynchronous) resamplers bring seven crates for what fixed ratios
//! need.
//!
//! The filter spans at least [`ZERO_CROSSINGS`] zero crossings of the sinc, and never fewer than 288 taps at the
//! up-sampled rate: for the codecs' ratios that is 288 taps at the higher rate (6 ms; a 3 ms delay), about 70 dB down in
//! the stop band, passing 3.3 kHz at 8 kHz and 7 kHz at 16 kHz. Each output costs one phase: 288 multiplies from 48 to
//! 16 or 8 kHz, 96 from 16 to 48 kHz, 48 from 8 to 48 kHz; 48 from 44.1 to 48 kHz and 133 from 44.1 to 16 kHz.
//! [`resample`] converts a whole clip with the filter's delay taken out.

/// The prototype filter's least length at the up-sampled rate.
const TAPS: usize = 288;
/// The least span of the prototype, in sample periods of the lower rate (about the sinc's zero crossings there): what
/// keeps a ratio of large integers (44.1 to 48 kHz is 147 to 160) from a filter of a tap or two a phase.
pub const ZERO_CROSSINGS: usize = 48;
/// The largest integer of a ratio run as it is, which bounds the filter to [`ZERO_CROSSINGS`] times it. The usual rates are
/// far under it (11.025 to 48 kHz is 147 to 640); a ratio past it is run as the nearest one within it, whose tempo is at
/// most a quarter of a thousandth off.
const MAX_RATIO: u32 = 2048;
/// The Kaiser window's beta: about 70 dB of stop band.
const KAISER_BETA: f64 = 7.0;
/// The cutoff, as a share of the lower rate's Nyquist frequency: the band edge sits in the transition band.
const CUTOFF: f64 = 0.92;

/// A resampler from one rate to another, keeping its history between calls.
pub struct Resampler {
    up: usize,
    down: usize,
    /// `phases[p][i]` is tap `p + i * up` of the prototype, each phase scaled to sum to 1.
    phases: Vec<Vec<f32>>,
    /// The last inputs, as many as one phase has taps, in a ring stored twice.
    history: Vec<f32>,
    /// The ring index of the newest input.
    newest: usize,
    /// The next output's position at the up-sampled rate, counted from the newest input in `history`.
    position: usize,
    /// The filter's delay, in output samples.
    delay: usize,
}

impl Resampler {
    /// A resampler from `from` Hz to `to` Hz. Any rates work; a ratio in small integers keeps the filter small, and one of
    /// integers past [`MAX_RATIO`] is run as the nearest within it.
    pub fn new(from: u32, to: u32) -> Self {
        let g = gcd(from, to).max(1);
        let (up, down) = near_ratio((to / g).max(1), (from / g).max(1));
        let (up, down) = (up as usize, down as usize);
        let per_phase = TAPS.max(ZERO_CROSSINGS * up.max(down)).div_ceil(up);
        let n = per_phase * up;
        // the cutoff, in cycles per sample at the up-sampled rate
        let fc = CUTOFF * 0.5 / up.max(down) as f64;
        // the centre on a tap, so the delay is a whole number of up-sampled periods (and, with the first output's position
        // below, of outputs); with an even length the first tap has no partner and is left out, keeping it symmetric
        let centre = n / 2;
        let mid = centre as f64;
        let i0_beta = bessel_i0(KAISER_BETA);
        let prototype: Vec<f64> = (0..n)
            .map(|k| {
                if k + n < 2 * centre + 1 {
                    return 0.0;
                }
                let t = k as f64 - mid;
                let sinc = if t == 0.0 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t)
                };
                let r = t / mid;
                let window = bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / i0_beta;
                sinc * window
            })
            .collect();
        // unity gain at DC for each phase, so a constant stays constant whichever phase an output falls on
        let phases = (0..up)
            .map(|p| {
                let taps: Vec<f64> = (0..per_phase).map(|i| prototype[p + i * up]).collect();
                let sum: f64 = taps.iter().sum();
                let gain = if sum.abs() > 1e-12 { 1.0 / sum } else { 0.0 };
                taps.iter().map(|tap| (tap * gain) as f32).collect()
            })
            .collect();
        Resampler {
            up,
            down,
            phases,
            history: vec![0.0; 2 * per_phase],
            newest: 0,
            // the first output falls a whole number of outputs after the centre: 0 for the codecs' ratios
            position: centre % down,
            delay: centre / down,
        }
    }

    /// The filter's delay in output samples: an input sample comes out this many outputs later, on an output.
    pub fn delay(&self) -> usize {
        self.delay
    }

    /// The output samples `input` makes, appended to `out`. A 20 ms frame in gives a 20 ms frame out.
    pub fn process(&mut self, input: &[i16], out: &mut Vec<i16>) {
        let per_phase = self.history.len() / 2;
        for sample in input {
            // a ring stored twice, so the window of the last `per_phase` inputs is one slice, oldest first
            self.newest = (self.newest + 1) % per_phase;
            let value = f32::from(*sample);
            self.history[self.newest] = value;
            self.history[self.newest + per_phase] = value;
            let window = &self.history[self.newest + 1..self.newest + 1 + per_phase];
            // the outputs whose newest input this sample is: positions 0..up after it
            while self.position < self.up {
                let acc: f32 = self.phases[self.position]
                    .iter()
                    .zip(window.iter().rev())
                    .map(|(tap, x)| tap * x)
                    .sum();
                out.push(acc.round().clamp(-32_768.0, 32_767.0) as i16);
                self.position += self.down;
            }
            self.position -= self.up;
        }
    }
}

/// A whole clip from `from` Hz to `to` Hz, with a fresh [`Resampler`]; the samples as they are when the rates match.
/// The filter's delay ([`Resampler::delay`]) is taken out: the clip is flushed with silence and the first outputs
/// dropped, so the output lines up with the input and is as long as a streaming resampler would make it.
pub fn resample(pcm: &[i16], from: u32, to: u32) -> Vec<i16> {
    if from == to {
        return pcm.to_vec();
    }
    let mut resampler = Resampler::new(from, to);
    let delay = resampler.delay();
    let mut out = Vec::with_capacity(pcm.len() * to as usize / from.max(1) as usize + delay + 2);
    resampler.process(pcm, &mut out);
    let wanted = out.len();
    let flush = (delay * from as usize).div_ceil(to.max(1) as usize) + 1;
    resampler.process(&vec![0; flush], &mut out);
    out.drain(..delay.min(out.len()));
    out.truncate(wanted);
    out
}

/// The ratio `up` to `down`, or past [`MAX_RATIO`] the nearest one of integers up to it.
fn near_ratio(up: u32, down: u32) -> (u32, u32) {
    let (large, small) = (up.max(down), up.min(down));
    if large <= MAX_RATIO {
        return (up, down);
    }
    let (l, s) = (u64::from(large), u64::from(small));
    // of each denominator the nearest numerator; how far off it is, in units of 1 / (l * over)
    let near = |over: u64| {
        let part = ((s * over + l / 2) / l).max(1);
        (part, over, (s * over).abs_diff(part * l))
    };
    let (part, over, _) =
        (2..=u64::from(MAX_RATIO)).map(near).fold(
            near(1),
            |best, next| {
                if next.2 * best.1 < best.2 * next.1 {
                    next
                } else {
                    best
                }
            },
        );
    let (part, over) = (part as u32, over as u32);
    if up > down {
        (over, part)
    } else {
        (part, over)
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// The modified Bessel function of the first kind, order 0, by its series.
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half = x / 2.0;
    for k in 1..50 {
        term *= (half / k as f64) * (half / k as f64);
        sum += term;
        if term < sum * 1e-12 {
            break;
        }
    }
    sum
}

#[cfg(test)]
#[path = "resample_tests.rs"]
mod tests;
