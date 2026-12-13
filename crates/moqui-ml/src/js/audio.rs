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

//! `ec.ml.audio` (plans/archive/Machine-Learning.md §2.1.2, Audio): `decode(bytes, {rate})` (WAV or Ogg Opus, through
//! moqui-audio) to a float32 signal in `[-1, 1)`, `resample`, torchaudio's `mel_spectrogram` and `mel_filterbank`,
//! PyTorch's `stft` (a `{real, imag}` pair: candle has no complex dtype, rule 7) and `istft`, and Whisper's log-mel
//! features (`whisper_log_mel`, Qwen3-ASR's front end).

use std::rc::Rc;

use crate::tensor::{DType, Device, Tensor};
use quickjs_oxide::engine::api::core::{Context, InitValue, JsResult, ObjectRef, Scope, Value};

use super::convert::{arg_num, arg_tensor, get_bool, get_num, get_string, get_tensor, opts_at, typed_to_tensor};
use super::tensor::{reserve_elems, wrap};
use super::{func, key, Fail, Ml, Res};
use crate::audio::{self, MelFilterOptions, MelNorm, MelScale, MelSpectrogramOptions, PadMode, StftOptions};

/// The longest signal `decode` gives, in seconds, unless `max_seconds` says.
const MAX_SECONDS: usize = 600;

/// The sample rates `decode` and `resample` give.
const RATES: std::ops::RangeInclusive<u32> = 1000..=192_000;

fn check_rate(op: &str, rate: f64) -> Res<u32> {
    if rate.fract() != 0.0 || !(f64::from(*RATES.start())..=f64::from(*RATES.end())).contains(&rate) {
        return Err(Fail::Range(format!(
            "{op}: a rate of {rate} is not a whole number from 1000 to 192000"
        )));
    }
    Ok(rate as u32)
}

fn usize_opt(s: &mut Scope<'_>, o: Option<&ObjectRef>, name: &str) -> Res<Option<usize>> {
    Ok(get_num(s, o, name)?.map(|v| v.max(0.0) as usize))
}

fn stft_options(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<StftOptions> {
    let n_fft = usize_opt(s, o, "n_fft")?.ok_or_else(|| Fail::Type("stft: give {n_fft}".to_string()))?;
    let mut opts = StftOptions::new(n_fft);
    opts.hop_length = usize_opt(s, o, "hop_length")?;
    opts.win_length = usize_opt(s, o, "win_length")?;
    opts.window = match get_tensor(s, o, "window")? {
        Some(w) => Some(
            w.to_dtype(DType::F32)
                .and_then(|w| w.flatten_all())
                .and_then(|w| w.to_device(&w.device().host()))
                .and_then(|w| w.to_vec1())
                .map_err(op_err!("stft window", &[("window", &w)]))?,
        ),
        None => None,
    };
    opts.center = get_bool(s, o, "center", true)?;
    if let Some(mode) = get_string(s, o, "pad_mode")? {
        opts.pad_mode = PadMode::parse(&mode)?;
    }
    opts.normalized = get_bool(s, o, "normalized", false)?;
    Ok(opts)
}

fn mel_norm(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<MelNorm> {
    Ok(match get_string(s, o, "norm")? {
        Some(n) => MelNorm::parse(&n)?,
        None => MelNorm::None,
    })
}

fn mel_scale(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<MelScale> {
    Ok(match get_string(s, o, "mel_scale")? {
        Some(n) => MelScale::parse(&n)?,
        None => MelScale::Htk,
    })
}

/// A float32 signal as 16-bit PCM, for moqui-audio's resampler.
fn to_pcm(t: &Tensor) -> Res<Vec<i16>> {
    let v: Vec<f32> = t
        .to_dtype(DType::F32)
        .and_then(|x| x.flatten_all())
        .and_then(|x| x.to_device(&x.device().host()))
        .and_then(|x| x.to_vec1())
        .map_err(op_err!("resample", &[("input", t)]))?;
    Ok(v.iter().map(|&x| moqui_audio::to_i16(x)).collect())
}

fn from_pcm(pcm: &[i16], device: &Device) -> Res<Tensor> {
    let v: Vec<f32> = pcm.iter().map(|&x| f32::from(x) / 32768.0).collect();
    let n = v.len();
    Tensor::from_vec(v, n, &device.host())
        .and_then(|t| t.to_device(device))
        .map_err(|e| Fail::Ml(crate::Error::op("audio", &[], e)))
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    func(context, ml, target, "decode", 2, |s, ml| {
        let bytes_v = s.arg(0);
        let Value::Object(o) = &bytes_v else {
            return Err(Fail::Type(
                "audio.decode: argument 1 must be a Uint8Array or an ArrayBuffer".to_string(),
            ));
        };
        let opts = opts_at(s, 1)?;
        let rate = check_rate("audio.decode", get_num(s, opts.as_ref(), "rate")?.unwrap_or(16_000.0))?;
        let max = usize_opt(s, opts.as_ref(), "max_seconds")?.unwrap_or(MAX_SECONDS);
        // the 16-bit samples and the float32 tensor made of them, at the longest
        reserve_elems(s, "audio.decode", &[rate as usize, max], 6)?;
        let bytes = typed_to_tensor(s, o, None, Some(DType::U8), &Device::Cpu)?
            .ok_or_else(|| Fail::Type("audio.decode: argument 1 must be a Uint8Array or an ArrayBuffer".to_string()))?;
        let bytes: Vec<u8> = bytes.to_vec1().map_err(|e| Fail::Error(format!("audio.decode: {e}")))?;
        let pcm =
            moqui_audio::decode::decode(&bytes, rate, max).map_err(|e| Fail::Error(format!("audio.decode: {e}")))?;
        let t = from_pcm(&pcm, &ml.env.device)?;
        wrap(s, ml, t)
    })?;
    func(context, ml, target, "resample", 3, |s, ml| {
        let x = arg_tensor(s, 0, "audio.resample")?;
        let from = check_rate("audio.resample", arg_num(s, 1, "audio.resample")?)?;
        let to = check_rate("audio.resample", arg_num(s, 2, "audio.resample")?)?;
        let out = (x.elem_count() as u128 * u128::from(to)).div_ceil(u128::from(from)) as usize;
        reserve_elems(s, "audio.resample", &[out], 8)?;
        if x.rank() > 1 {
            return Err(Fail::Ml(crate::Error::op(
                "resample",
                &[("input", &x)],
                "the signal must be (samples,)",
            )));
        }
        let out = moqui_audio::resample::resample(&to_pcm(&x)?, from, to);
        let t = from_pcm(&out, &x.device())?;
        wrap(s, ml, t)
    })?;
    func(context, ml, target, "mel_filterbank", 1, |s, ml| {
        let o = opts_at(s, 0)?;
        let o = o.as_ref();
        let n_freqs =
            usize_opt(s, o, "n_freqs")?.ok_or_else(|| Fail::Type("mel_filterbank: give {n_freqs}".to_string()))?;
        let opts = MelFilterOptions {
            n_freqs,
            f_min: get_num(s, o, "f_min")?.unwrap_or(0.0),
            f_max: get_num(s, o, "f_max")?,
            n_mels: usize_opt(s, o, "n_mels")?.unwrap_or(128),
            sample_rate: get_num(s, o, "sample_rate")?.unwrap_or(16_000.0) as u32,
            norm: mel_norm(s, o)?,
            mel_scale: mel_scale(s, o)?,
        };
        let t = audio::mel_filterbank(&opts, &ml.env.device)?;
        wrap(s, ml, t)
    })?;
    func(context, ml, target, "mel_spectrogram", 2, |s, ml| {
        let x = arg_tensor(s, 0, "audio.mel_spectrogram")?;
        let o = opts_at(s, 1)?;
        let o = o.as_ref();
        let d = MelSpectrogramOptions::default();
        let opts = MelSpectrogramOptions {
            sample_rate: get_num(s, o, "sample_rate")?.map_or(d.sample_rate, |v| v as u32),
            n_fft: usize_opt(s, o, "n_fft")?.unwrap_or(d.n_fft),
            win_length: usize_opt(s, o, "win_length")?,
            hop_length: usize_opt(s, o, "hop_length")?,
            f_min: get_num(s, o, "f_min")?.unwrap_or(d.f_min),
            f_max: get_num(s, o, "f_max")?,
            n_mels: usize_opt(s, o, "n_mels")?.unwrap_or(d.n_mels),
            power: get_num(s, o, "power")?.unwrap_or(d.power),
            center: get_bool(s, o, "center", d.center)?,
            pad_mode: match get_string(s, o, "pad_mode")? {
                Some(m) => PadMode::parse(&m)?,
                None => d.pad_mode,
            },
            norm: mel_norm(s, o)?,
            mel_scale: mel_scale(s, o)?,
        };
        let t = audio::mel_spectrogram(&x, &opts)?;
        wrap(s, ml, t)
    })?;
    func(context, ml, target, "whisper_log_mel", 2, |s, ml| {
        let x = arg_tensor(s, 0, "audio.whisper_log_mel")?;
        let o = opts_at(s, 1)?;
        let o = o.as_ref();
        let d = audio::WhisperFeatureOptions::default();
        let opts = audio::WhisperFeatureOptions {
            sample_rate: get_num(s, o, "sample_rate")?.map_or(d.sample_rate, |v| v as u32),
            n_fft: usize_opt(s, o, "n_fft")?.unwrap_or(d.n_fft),
            hop_length: usize_opt(s, o, "hop_length")?.unwrap_or(d.hop_length),
            n_mels: usize_opt(s, o, "n_mels")?.unwrap_or(d.n_mels),
        };
        let t = audio::whisper_log_mel(&x, &opts)?;
        wrap(s, ml, t)
    })?;
    func(context, ml, target, "stft", 2, |s, ml| {
        let x = arg_tensor(s, 0, "audio.stft")?;
        let o = opts_at(s, 1)?;
        let opts = stft_options(s, o.as_ref())?;
        let (re, im) = audio::stft(&x, &opts)?;
        let real = wrap(s, ml, re)?;
        let imag = wrap(s, ml, im)?;
        let entries = [
            (key("real"), InitValue::Value(real)),
            (key("imag"), InitValue::Value(imag)),
        ];
        Ok(Value::Object(s.new_object_from(&entries)?))
    })?;
    func(context, ml, target, "istft", 3, |s, ml| {
        let re = arg_tensor(s, 0, "audio.istft")?;
        let im = arg_tensor(s, 1, "audio.istft")?;
        let o = opts_at(s, 2)?;
        let opts = stft_options(s, o.as_ref())?;
        let length = usize_opt(s, o.as_ref(), "length")?;
        let t = audio::istft(&re, &im, &opts, length)?;
        wrap(s, ml, t)
    })?;
    Ok(())
}
