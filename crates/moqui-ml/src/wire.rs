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

//! The engine's types to and from the helper protocol's (plans/archive/ML-Helper.md §2.1, H-3): `moqui_ml_proto::types`
//! mirrors [`crate::session`]'s field for field, so the protocol crate has no candle; these are the conversions, each
//! way, by value (a request's PCM and a response's embeddings are moved, not copied). The mode, the need, a file's
//! load and device names are the same types on both sides (moqui-ml-meta's). An open's `give_up` closure does not
//! cross: the server sends a `Cancel` of the open's call, and the helper's closure answers it ([`open_bounds`]).

use moqui_ml_proto::message::{Body, LogLevel as WireLogLevel};
use moqui_ml_proto::types as w;

use crate::js::LogLevel;
use crate::session::{
    Chunk, Classification, DownloadPolicy, EmbedKind, EngineConfig, ErrorKind, Event, Fit, FitReport, Isolation,
    LoadedModel, ModelSpec, OnGpu, OpenBounds, Pcm, Refusal, Request, Response, Segment, SessionError, SpeechEvent,
    Transcript, Word,
};
impl From<DownloadPolicy> for w::DownloadPolicy {
    fn from(policy: DownloadPolicy) -> Self {
        match policy {
            DownloadPolicy::Ask => w::DownloadPolicy::Ask,
            DownloadPolicy::Auto => w::DownloadPolicy::Auto,
            DownloadPolicy::Never => w::DownloadPolicy::Never,
        }
    }
}

impl From<w::DownloadPolicy> for DownloadPolicy {
    fn from(policy: w::DownloadPolicy) -> Self {
        match policy {
            w::DownloadPolicy::Ask => DownloadPolicy::Ask,
            w::DownloadPolicy::Auto => DownloadPolicy::Auto,
            w::DownloadPolicy::Never => DownloadPolicy::Never,
        }
    }
}

impl From<Isolation> for w::Isolation {
    fn from(isolation: Isolation) -> Self {
        match isolation {
            Isolation::InProcess => w::Isolation::InProcess,
            Isolation::Worker => w::Isolation::Worker,
        }
    }
}

impl From<w::Isolation> for Isolation {
    fn from(isolation: w::Isolation) -> Self {
        match isolation {
            w::Isolation::InProcess => Isolation::InProcess,
            w::Isolation::Worker => Isolation::Worker,
        }
    }
}

impl From<EngineConfig> for w::EngineConfig {
    fn from(c: EngineConfig) -> Self {
        w::EngineConfig {
            enabled: c.enabled,
            models_location: c.models_location,
            model_roots: c.model_roots,
            download: c.download.into(),
            threads: c.threads,
            max_concurrent: c.max_concurrent,
            max_memory_mb: c.max_memory_mb,
            idle_unload_minutes: c.idle_unload_minutes,
            engine: w::EngineName::Candle,
            device: c.device,
            isolation: c.isolation.into(),
            queue_depth: c.queue_depth,
            caller_queue_share: c.caller_queue_share,
            caller_session_share: c.caller_session_share,
            queue_timeout: c.queue_timeout,
            call_timeout: c.call_timeout,
            load_timeout: c.load_timeout,
            stop_grace: c.stop_grace,
            heap_floor_mb: c.heap_floor_mb,
            map_weights: c.map_weights,
        }
    }
}

impl From<w::EngineConfig> for EngineConfig {
    fn from(c: w::EngineConfig) -> Self {
        EngineConfig {
            enabled: c.enabled,
            models_location: c.models_location,
            // the configure's own
            kernel_cache: None,
            model_roots: c.model_roots,
            download: c.download.into(),
            threads: c.threads,
            max_concurrent: c.max_concurrent,
            max_memory_mb: c.max_memory_mb,
            idle_unload_minutes: c.idle_unload_minutes,
            device: c.device,
            isolation: c.isolation.into(),
            queue_depth: c.queue_depth,
            caller_queue_share: c.caller_queue_share,
            caller_session_share: c.caller_session_share,
            queue_timeout: c.queue_timeout,
            call_timeout: c.call_timeout,
            load_timeout: c.load_timeout,
            stop_grace: c.stop_grace,
            heap_floor_mb: c.heap_floor_mb,
            map_weights: c.map_weights,
        }
    }
}

/// The engine's settings of a configure, with its kernel cache.
pub fn engine_config(configure: &moqui_ml_proto::message::Configure) -> EngineConfig {
    EngineConfig {
        kernel_cache: configure.kernel_cache.clone(),
        ..configure.engine.clone().into()
    }
}

impl From<ModelSpec> for w::ModelSpec {
    fn from(s: ModelSpec) -> Self {
        w::ModelSpec {
            id: s.id,
            mode: s.mode,
            script: s.script,
            script_sha256: s.script_sha256,
            settings: s.settings,
            dir: s.dir,
            files: s.files,
            file_sha256: s.file_sha256,
            file_loads: s.file_loads,
            need: s.need,
            dtype: s.dtype,
            device: s.device,
            lib_roots: s.lib_roots,
        }
    }
}

impl From<w::ModelSpec> for ModelSpec {
    fn from(s: w::ModelSpec) -> Self {
        ModelSpec {
            id: s.id,
            mode: s.mode,
            script: s.script,
            script_sha256: s.script_sha256,
            settings: s.settings,
            dir: s.dir,
            files: s.files,
            file_sha256: s.file_sha256,
            file_loads: s.file_loads,
            need: s.need,
            dtype: s.dtype,
            device: s.device,
            lib_roots: s.lib_roots,
        }
    }
}

impl From<&OpenBounds<'_>> for w::OpenBounds {
    fn from(bounds: &OpenBounds<'_>) -> Self {
        w::OpenBounds {
            wait: bounds.wait,
            affinity: bounds.affinity.map(str::to_string),
            checked: bounds.checked.to_vec(),
        }
    }
}

/// The bounds of an open that crossed, with the helper's `give_up` (true once the open's call is cancelled).
pub fn open_bounds<'a>(bounds: &'a w::OpenBounds, give_up: Option<&'a (dyn Fn() -> bool + Sync)>) -> OpenBounds<'a> {
    OpenBounds {
        wait: bounds.wait,
        give_up,
        affinity: bounds.affinity.as_deref(),
        checked: &bounds.checked,
    }
}

impl From<Pcm> for w::Pcm {
    fn from(pcm: Pcm) -> Self {
        match pcm {
            Pcm::F32(samples) => w::Pcm::F32(samples),
            Pcm::I16(samples) => w::Pcm::I16(samples),
        }
    }
}

impl From<w::Pcm> for Pcm {
    fn from(pcm: w::Pcm) -> Self {
        match pcm {
            w::Pcm::F32(samples) => Pcm::F32(samples),
            w::Pcm::I16(samples) => Pcm::I16(samples),
        }
    }
}

impl From<EmbedKind> for w::EmbedKind {
    fn from(kind: EmbedKind) -> Self {
        match kind {
            EmbedKind::Query => w::EmbedKind::Query,
            EmbedKind::Document => w::EmbedKind::Document,
        }
    }
}

impl From<w::EmbedKind> for EmbedKind {
    fn from(kind: w::EmbedKind) -> Self {
        match kind {
            w::EmbedKind::Query => EmbedKind::Query,
            w::EmbedKind::Document => EmbedKind::Document,
        }
    }
}

impl From<Request> for w::Request {
    fn from(request: Request) -> Self {
        match request {
            Request::Embed { texts, kind } => w::Request::Embed {
                texts,
                kind: kind.into(),
            },
            Request::Classify { text, labels, schema } => w::Request::Classify { text, labels, schema },
            Request::Labels => w::Request::Labels,
            Request::Transcribe {
                pcm,
                language,
                timestamps,
            } => w::Request::Transcribe {
                pcm: pcm.into(),
                language,
                timestamps,
            },
            Request::OpenStream { options } => w::Request::OpenStream { options },
            Request::Push { pcm } => w::Request::Push { pcm: pcm.into() },
            Request::Hear { pcm, notes } => w::Request::Hear { pcm: pcm.into(), notes },
            Request::See { picture } => w::Request::See { picture },
            Request::Finish => w::Request::Finish,
            Request::Voices => w::Request::Voices,
            Request::Speak { text, voice, rate } => w::Request::Speak { text, voice, rate },
            Request::Info => w::Request::Info,
            Request::Generate {
                messages,
                options,
                images,
            } => w::Request::Generate {
                messages,
                options,
                images,
            },
            Request::GenerateVideo { prompt, options } => w::Request::GenerateVideo { prompt, options },
            Request::GenerateImage {
                prompt,
                options,
                images,
            } => w::Request::GenerateImage {
                prompt,
                options,
                images,
            },
        }
    }
}

impl From<w::Request> for Request {
    fn from(request: w::Request) -> Self {
        match request {
            w::Request::Embed { texts, kind } => Request::Embed {
                texts,
                kind: kind.into(),
            },
            w::Request::Classify { text, labels, schema } => Request::Classify { text, labels, schema },
            w::Request::Labels => Request::Labels,
            w::Request::Transcribe {
                pcm,
                language,
                timestamps,
            } => Request::Transcribe {
                pcm: pcm.into(),
                language,
                timestamps,
            },
            w::Request::OpenStream { options } => Request::OpenStream { options },
            w::Request::Push { pcm } => Request::Push { pcm: pcm.into() },
            w::Request::Hear { pcm, notes } => Request::Hear { pcm: pcm.into(), notes },
            w::Request::See { picture } => Request::See { picture },
            w::Request::Finish => Request::Finish,
            w::Request::Voices => Request::Voices,
            w::Request::Speak { text, voice, rate } => Request::Speak { text, voice, rate },
            w::Request::Info => Request::Info,
            w::Request::Generate {
                messages,
                options,
                images,
            } => Request::Generate {
                messages,
                options,
                images,
            },
            w::Request::GenerateVideo { prompt, options } => Request::GenerateVideo { prompt, options },
            w::Request::GenerateImage {
                prompt,
                options,
                images,
            } => Request::GenerateImage {
                prompt,
                options,
                images,
            },
        }
    }
}

impl From<Chunk> for w::Chunk {
    fn from(chunk: Chunk) -> Self {
        match chunk {
            Chunk::Frame { pcm, timings } => w::Chunk::Frame { pcm, timings },
            Chunk::Token { token } => w::Chunk::Token { token },
            Chunk::Step { step } => w::Chunk::Step { step },
            Chunk::Pictures {
                pixels,
                frames,
                width,
                height,
            } => w::Chunk::Pictures {
                pixels,
                frames,
                width,
                height,
            },
        }
    }
}

impl From<w::Chunk> for Chunk {
    fn from(chunk: w::Chunk) -> Self {
        match chunk {
            w::Chunk::Frame { pcm, timings } => Chunk::Frame { pcm, timings },
            w::Chunk::Token { token } => Chunk::Token { token },
            w::Chunk::Step { step } => Chunk::Step { step },
            w::Chunk::Pictures {
                pixels,
                frames,
                width,
                height,
            } => Chunk::Pictures {
                pixels,
                frames,
                width,
                height,
            },
        }
    }
}

impl From<Transcript> for w::Transcript {
    fn from(t: Transcript) -> Self {
        w::Transcript {
            language: t.language,
            segments: t.segments.into_iter().map(w::Segment::from).collect(),
            text: t.text,
        }
    }
}

impl From<w::Transcript> for Transcript {
    fn from(t: w::Transcript) -> Self {
        Transcript {
            language: t.language,
            segments: t.segments.into_iter().map(Segment::from).collect(),
            text: t.text,
        }
    }
}

impl From<Segment> for w::Segment {
    fn from(s: Segment) -> Self {
        w::Segment {
            start: s.start,
            end: s.end,
            text: s.text,
            words: s.words.into_iter().map(w::Word::from).collect(),
        }
    }
}

impl From<w::Segment> for Segment {
    fn from(s: w::Segment) -> Self {
        Segment {
            start: s.start,
            end: s.end,
            text: s.text,
            words: s.words.into_iter().map(Word::from).collect(),
        }
    }
}

impl From<Word> for w::Word {
    fn from(word: Word) -> Self {
        w::Word {
            start: word.start,
            end: word.end,
            text: word.text,
        }
    }
}

impl From<w::Word> for Word {
    fn from(word: w::Word) -> Self {
        Word {
            start: word.start,
            end: word.end,
            text: word.text,
        }
    }
}

impl From<SpeechEvent> for w::SpeechEvent {
    fn from(e: SpeechEvent) -> Self {
        w::SpeechEvent {
            speech: e.speech,
            start: e.start,
            end: e.end,
        }
    }
}

impl From<w::SpeechEvent> for SpeechEvent {
    fn from(e: w::SpeechEvent) -> Self {
        SpeechEvent {
            speech: e.speech,
            start: e.start,
            end: e.end,
        }
    }
}

impl From<Response> for w::Response {
    fn from(response: Response) -> Self {
        match response {
            Response::Embeddings(vectors) => w::Response::Embeddings { vectors },
            Response::Classification(Classification { label, scores }) => {
                w::Response::Classification(w::Classification { label, scores })
            }
            Response::Labels(labels) => w::Response::Labels(labels),
            Response::Transcript(t) => w::Response::Transcript(t.into()),
            Response::StreamOpened => w::Response::StreamOpened,
            Response::Heard { said, pcm } => w::Response::Heard { said, pcm },
            Response::Speech(events) => w::Response::Speech(events.into_iter().map(w::SpeechEvent::from).collect()),
            Response::Voices(voices) => w::Response::Voices(voices),
            Response::Spoken { frames, stopped } => w::Response::Spoken { frames, stopped },
            Response::Info(info) => w::Response::Info(info),
            Response::Generated {
                tokens,
                stopped,
                result,
            } => w::Response::Generated {
                tokens,
                stopped,
                result,
            },
            Response::Video { stopped, result } => w::Response::Video { stopped, result },
            Response::Image {
                pixels,
                width,
                height,
                stopped,
                result,
            } => w::Response::Image {
                pixels,
                width,
                height,
                stopped,
                result,
            },
        }
    }
}

impl From<w::Response> for Response {
    fn from(response: w::Response) -> Self {
        match response {
            w::Response::Embeddings { vectors } => Response::Embeddings(vectors),
            w::Response::Classification(w::Classification { label, scores }) => {
                Response::Classification(Classification { label, scores })
            }
            w::Response::Labels(labels) => Response::Labels(labels),
            w::Response::Transcript(t) => Response::Transcript(t.into()),
            w::Response::StreamOpened => Response::StreamOpened,
            w::Response::Heard { said, pcm } => Response::Heard { said, pcm },
            w::Response::Speech(events) => Response::Speech(events.into_iter().map(SpeechEvent::from).collect()),
            w::Response::Voices(voices) => Response::Voices(voices),
            w::Response::Spoken { frames, stopped } => Response::Spoken { frames, stopped },
            w::Response::Info(info) => Response::Info(info),
            w::Response::Generated {
                tokens,
                stopped,
                result,
            } => Response::Generated {
                tokens,
                stopped,
                result,
            },
            w::Response::Video { stopped, result } => Response::Video { stopped, result },
            w::Response::Image {
                pixels,
                width,
                height,
                stopped,
                result,
            } => Response::Image {
                pixels,
                width,
                height,
                stopped,
                result,
            },
        }
    }
}

impl From<Refusal> for w::Refusal {
    fn from(r: Refusal) -> Self {
        w::Refusal {
            need: r.need,
            need_now: r.need_now,
            available: r.available,
            limit: r.limit,
            held: r.held,
            gpu: r.gpu.map(|gpu| {
                Box::new(w::OnGpu {
                    device: gpu.device,
                    available: gpu.available,
                })
            }),
        }
    }
}

impl From<w::Refusal> for Refusal {
    fn from(r: w::Refusal) -> Self {
        Refusal {
            need: r.need,
            need_now: r.need_now,
            available: r.available,
            limit: r.limit,
            held: r.held,
            gpu: r.gpu.map(|gpu| {
                Box::new(OnGpu {
                    device: gpu.device,
                    available: gpu.available,
                })
            }),
        }
    }
}

impl From<FitReport> for w::FitReport {
    fn from(r: FitReport) -> Self {
        w::FitReport {
            fit: r.fit.into(),
            device: r.device,
            need: r.need,
            free: r.free,
            total: r.total,
            note: r.note,
            plan: r.plan,
        }
    }
}

impl From<ErrorKind> for w::ErrorKind {
    fn from(kind: ErrorKind) -> Self {
        match kind {
            ErrorKind::Config(m) => w::ErrorKind::Config(m),
            ErrorKind::Busy(m) => w::ErrorKind::Busy(m),
            ErrorKind::Admission(refusal) => w::ErrorKind::Admission(refusal.into()),
            ErrorKind::Load(m) => w::ErrorKind::Load(m),
            ErrorKind::Script(m) => w::ErrorKind::Script(m),
            ErrorKind::Interrupted(m) => w::ErrorKind::Interrupted(m),
            ErrorKind::Panic(m) => w::ErrorKind::Panic(m),
            ErrorKind::Contract(m) => w::ErrorKind::Contract(m),
            ErrorKind::Closed(m) => w::ErrorKind::Closed(m),
        }
    }
}

impl From<w::ErrorKind> for ErrorKind {
    fn from(kind: w::ErrorKind) -> Self {
        match kind {
            w::ErrorKind::Config(m) => ErrorKind::Config(m),
            w::ErrorKind::Busy(m) => ErrorKind::Busy(m),
            w::ErrorKind::Admission(refusal) => ErrorKind::Admission(refusal.into()),
            w::ErrorKind::Load(m) => ErrorKind::Load(m),
            w::ErrorKind::Script(m) => ErrorKind::Script(m),
            w::ErrorKind::Interrupted(m) => ErrorKind::Interrupted(m),
            w::ErrorKind::Panic(m) => ErrorKind::Panic(m),
            w::ErrorKind::Contract(m) => ErrorKind::Contract(m),
            w::ErrorKind::Closed(m) => ErrorKind::Closed(m),
        }
    }
}

impl From<SessionError> for w::SessionError {
    fn from(e: SessionError) -> Self {
        w::SessionError {
            model: e.model,
            mode: e.mode,
            kind: e.kind.into(),
        }
    }
}

impl From<w::SessionError> for SessionError {
    fn from(e: w::SessionError) -> Self {
        SessionError {
            model: e.model,
            mode: e.mode,
            kind: e.kind.into(),
        }
    }
}

impl From<Fit> for w::Fit {
    fn from(fit: Fit) -> Self {
        match fit {
            Fit::Fits => w::Fit::Fits,
            Fit::Tight => w::Fit::Tight,
            Fit::TooLarge => w::Fit::TooLarge,
        }
    }
}

impl From<w::Fit> for Fit {
    fn from(fit: w::Fit) -> Self {
        match fit {
            w::Fit::Fits => Fit::Fits,
            w::Fit::Tight => Fit::Tight,
            w::Fit::TooLarge => Fit::TooLarge,
        }
    }
}

impl From<LoadedModel> for w::LoadedModel {
    fn from(m: LoadedModel) -> Self {
        w::LoadedModel {
            id: m.id,
            mode: m.mode,
            busy: m.busy,
            idle: m.idle,
            bytes: m.bytes,
            gpus: m.gpus,
            aside: m.aside,
        }
    }
}

impl From<w::LoadedModel> for LoadedModel {
    fn from(m: w::LoadedModel) -> Self {
        LoadedModel {
            id: m.id,
            mode: m.mode,
            busy: m.busy,
            idle: m.idle,
            bytes: m.bytes,
            gpus: m.gpus,
            aside: m.aside,
        }
    }
}

impl From<LogLevel> for WireLogLevel {
    fn from(level: LogLevel) -> Self {
        match level {
            LogLevel::Trace => WireLogLevel::Trace,
            LogLevel::Debug => WireLogLevel::Debug,
            LogLevel::Info => WireLogLevel::Info,
            LogLevel::Warn => WireLogLevel::Warn,
            LogLevel::Error => WireLogLevel::Error,
        }
    }
}

impl From<WireLogLevel> for LogLevel {
    fn from(level: WireLogLevel) -> Self {
        match level {
            WireLogLevel::Trace => LogLevel::Trace,
            WireLogLevel::Debug => LogLevel::Debug,
            WireLogLevel::Info => LogLevel::Info,
            WireLogLevel::Warn => LogLevel::Warn,
            WireLogLevel::Error => LogLevel::Error,
        }
    }
}

/// What a call's event says as a message body: a chunk, the response, or the failure.
pub fn event_body(event: Event) -> Body {
    match event {
        Event::Chunk(chunk) => Body::Chunk(chunk.into()),
        Event::Done(Ok(response)) => Body::Done(response.into()),
        Event::Done(Err(error)) => Body::Failed(error.into()),
    }
}

/// The call's event a message body says, when it is one (a chunk, a response, a failure).
pub fn body_event(body: Body) -> Option<Event> {
    match body {
        Body::Chunk(chunk) => Some(Event::Chunk(chunk.into())),
        Body::Done(response) => Some(Event::Done(Ok(response.into()))),
        Body::Failed(error) => Some(Event::Done(Err(error.into()))),
        _ => None,
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
