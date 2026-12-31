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

//! A fake media helper of mr-moqui's own (plans/archive/Media.md §4): the helper's side of [`crate::proto`] over in-memory
//! pipes, started in place of the helper's process through moqui-helper's [`Spawn`], so the server's side is tested with
//! no helper installed and no FFmpeg. It answers as docs/interfaces/Media-Helper.md says a helper does, from what the
//! test set ([`FakeMediaConfig`]): canned probes and thumbnails, progress as a job goes, and the failures the server
//! must survive ([`FakeJob`]): a job that hangs with no progress, a crash, a memory figure over the limit, a version
//! refused. One job at a time, as the helper: a second while one runs is `busy`; `cancel` ends the running one. The
//! asks for the windows the test set of a source in windows ([`FakeMediaConfig::reads`]) and keeps the bytes. The
//! test reads the requests that came ([`FakeMedia::requests`]) and ends the process itself ([`FakeMedia::crash`]).
//! Nothing here is the real helper's: it is written from the protocol alone.

use std::io::{self, BufReader, PipeWriter, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use moqui_helper::process::{HelperChild, HelperProcess, Spawn};

use crate::proto::{
    read_line, write_line, Accepted, Command, Encoded, ErrorCode, FrameInfo, Framed, FromHelper, HelperHello,
    MediaInfo, Peaks, Preset, Probed, Progress, ReadLine, ReadWindow, Request, StreamInfo, StreamKind, Thumbnailed,
    Window, Windowed, EXIT_VERSION, PROTOCOL_VERSION,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a job does after its progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FakeJob {
    /// Answers it.
    Answer,
    /// Says nothing more until cancelled or killed: a job stuck with no progress.
    Hang,
    /// Ends the process with this exit (`None`: by a signal, as a crash in FFmpeg).
    Crash(Option<i32>),
    /// Fails it with this code.
    Fail(ErrorCode),
}

/// How the fake media helper answers.
#[derive(Clone, Debug)]
pub struct FakeMediaConfig {
    /// The protocol version it says it agreed on (2: a helper that reads no windows).
    pub protocol: u32,
    /// Answers the hello with an `error` of code `version` and ends with exit code 2, as a helper whose versions do not
    /// meet ours.
    pub version_error: bool,
    pub ffmpeg: String,
    pub decoders: Vec<String>,
    pub encoders: Vec<String>,
    pub hwaccels: Vec<String>,
    /// What does not hold it, as its hello says.
    pub missing: Vec<String>,
    /// A probe's answer.
    pub info: MediaInfo,
    /// A thumbnail's size.
    pub thumbnail: (u32, u32),
    /// A waveform's peaks, repeated to the count asked for.
    pub peaks: Vec<u8>,
    /// The windows each job asks for of a source in windows, offset and bytes, one after the other, before its progress:
    /// [`FakeMedia::windows`] has what came.
    pub reads: Vec<(u64, u32)>,
    /// The progress events before a job's end, each `step` apart, the fraction rising to 1.
    pub progress: u32,
    pub step: Duration,
    /// The resident memory each progress event says, bytes (over the server's limit to test its kill).
    pub memory_bytes: Option<u64>,
    /// What each job does after its progress.
    pub job: FakeJob,
    /// Writes a small file at each job's output, so a test can store it.
    pub write_outputs: bool,
}

impl Default for FakeMediaConfig {
    /// A helper of this protocol with the royalty-free encoders (D22), a 12-second 1280×720 VP9 and Opus WebM to probe,
    /// two progress events a job, and every job answered.
    fn default() -> FakeMediaConfig {
        let names = |list: &[&str]| list.iter().map(|name| (*name).to_string()).collect::<Vec<_>>();
        FakeMediaConfig {
            protocol: PROTOCOL_VERSION,
            version_error: false,
            ffmpeg: "8.0.1".to_string(),
            decoders: names(&["h264", "hevc", "vp8", "vp9", "av1", "aac", "opus", "mp3", "pcm_s16le"]),
            encoders: names(&[
                "libvpx-vp9",
                "libsvtav1",
                "libopus",
                "libmp3lame",
                "pcm_s16le",
                "libwebp",
                "mjpeg",
            ]),
            hwaccels: Vec::new(),
            missing: Vec::new(),
            info: MediaInfo {
                container: "matroska,webm".to_string(),
                duration_ms: Some(12_000),
                bit_rate: Some(1_200_000),
                streams: vec![
                    StreamInfo {
                        index: 0,
                        kind: StreamKind::Video,
                        codec: "vp9".to_string(),
                        width: Some(1280),
                        height: Some(720),
                        frame_rate: Some(30.0),
                        ..StreamInfo::default()
                    },
                    StreamInfo {
                        index: 1,
                        kind: StreamKind::Audio,
                        codec: "opus".to_string(),
                        sample_rate: Some(48_000),
                        channels: Some(2),
                        ..StreamInfo::default()
                    },
                ],
                ..MediaInfo::default()
            },
            thumbnail: (320, 180),
            peaks: vec![0, 64, 128, 255, 128, 64],
            reads: vec![(0, 64 * 1024)],
            progress: 2,
            step: Duration::from_millis(10),
            memory_bytes: None,
            job: FakeJob::Answer,
            write_outputs: false,
        }
    }
}

/// The running process, as the fake's threads share it.
struct Running {
    out: Mutex<Option<PipeWriter>>,
    /// Its exit, once it ended.
    exit: Mutex<Option<Option<i32>>>,
    job: Mutex<Option<RunningJob>>,
}

/// The running job: its id, its cancel mark, and where the windows it asked for go.
struct RunningJob {
    job: u64,
    cancel: Arc<AtomicBool>,
    windows: Sender<Window>,
}

impl Running {
    /// Ends the process with `exit`: its output closed.
    fn end(&self, exit: Option<i32>) {
        lock(&self.exit).get_or_insert(exit);
        lock(&self.out).take();
    }

    fn write(&self, line: &FromHelper) -> bool {
        let Ok(text) = line.encode() else { return false };
        lock(&self.out)
            .as_mut()
            .is_some_and(|writer| write_line(writer, &text).is_ok())
    }
}

#[derive(Default)]
struct Shared {
    config: FakeMediaConfig,
    running: Option<Arc<Running>>,
    requests: Vec<Request>,
    windows: Vec<Vec<u8>>,
    spawns: u32,
}

/// A fake media helper: each [`Spawn::spawn`] starts a fake process of it. Clones share it.
#[derive(Clone)]
pub struct FakeMedia {
    shared: Arc<Mutex<Shared>>,
}

impl FakeMedia {
    pub fn new(config: FakeMediaConfig) -> FakeMedia {
        FakeMedia {
            shared: Arc::new(Mutex::new(Shared {
                config,
                ..Shared::default()
            })),
        }
    }

    /// Changes how it answers from now on (a job already running keeps its own).
    pub fn configure(&self, change: impl FnOnce(&mut FakeMediaConfig)) {
        change(&mut lock(&self.shared).config);
    }

    /// The requests the running and the ended processes took, the hellos included, in order.
    pub fn requests(&self) -> Vec<Request> {
        lock(&self.shared).requests.clone()
    }

    /// The bytes of the windows its jobs asked for and were given, in order.
    pub fn windows(&self) -> Vec<Vec<u8>> {
        lock(&self.shared).windows.clone()
    }

    /// How many times it was started.
    pub fn spawns(&self) -> u32 {
        lock(&self.shared).spawns
    }

    /// Writes `line` as the running process; false when none runs.
    pub fn emit(&self, line: &FromHelper) -> bool {
        let running = lock(&self.shared).running.clone();
        running.is_some_and(|running| running.write(line))
    }

    /// Ends the running process now with `exit` (`None`: by a signal), as a helper that crashes between jobs.
    pub fn crash(&self, exit: Option<i32>) {
        let running = lock(&self.shared).running.take();
        if let Some(running) = running {
            running.end(exit);
        }
    }
}

struct FakeChild {
    thread: Option<JoinHandle<()>>,
    running: Arc<Running>,
}

impl HelperChild for FakeChild {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            return Some(lock(&self.running.exit).unwrap_or(Some(0)));
        }
        *lock(&self.running.exit)
    }

    /// Its output closed and its job stopped; its input thread ends when the supervisor drops the input.
    fn kill(&mut self) {
        if let Some(running) = lock(&self.running.job).as_ref() {
            running.cancel.store(true, Ordering::SeqCst);
        }
        self.running.end(None);
    }
}

impl Spawn for FakeMedia {
    fn spawn(&self, _args: &[String]) -> io::Result<HelperProcess> {
        let (stdin_read, stdin_write) = io::pipe()?;
        let (out_read, out_write) = io::pipe()?;
        let (err_read, mut err_write) = io::pipe()?;
        let running = Arc::new(Running {
            out: Mutex::new(Some(out_write)),
            exit: Mutex::new(None),
            job: Mutex::new(None),
        });
        {
            let mut shared = lock(&self.shared);
            shared.spawns += 1;
            shared.running = Some(Arc::clone(&running));
        }
        let fake = self.clone();
        let process = Arc::clone(&running);
        let thread = std::thread::Builder::new()
            .name("moqui-media-fake-helper".to_string())
            .spawn(move || {
                let _ = writeln!(err_write, "fake media helper started");
                let mut input = BufReader::new(stdin_read);
                let mut hello = false;
                while let Ok(ReadLine::Line(line)) = read_line(&mut input) {
                    let request = match Request::decode(&line) {
                        Ok(request) => request,
                        Err(error) => {
                            process.write(&FromHelper::error(
                                error.request_id(),
                                ErrorCode::BadRequest,
                                error.to_string(),
                            ));
                            continue;
                        }
                    };
                    lock(&fake.shared).requests.push(request.clone());
                    if !fake.answer(&process, request, &mut hello) {
                        break;
                    }
                }
                let _ = writeln!(err_write, "fake media helper ended");
                process.end(Some(0));
            })?;
        Ok(HelperProcess {
            stdin: Box::new(stdin_write),
            stdout: Box::new(out_read),
            stderr: Some(Box::new(err_read)),
            child: Box::new(FakeChild {
                thread: Some(thread),
                running,
            }),
        })
    }

    fn program(&self) -> String {
        "fake-media-helper".to_string()
    }
}

impl FakeMedia {
    /// Answers one request; false to end.
    fn answer(&self, running: &Arc<Running>, request: Request, hello: &mut bool) -> bool {
        let config = lock(&self.shared).config.clone();
        let job = request.job;
        if !*hello && !matches!(request.command, Command::Hello(_)) {
            return running.write(&FromHelper::error(Some(job), ErrorCode::BadRequest, "hello first"));
        }
        let windowed = request.command.dirs().and_then(|dirs| dirs.windowed.clone());
        let result = match request.command {
            Command::Hello(client) => {
                if config.version_error {
                    running.write(&FromHelper::error(
                        Some(job),
                        ErrorCode::Version,
                        "no version both speak",
                    ));
                    running.end(Some(EXIT_VERSION));
                    return false;
                }
                *hello = true;
                let mut presets: Vec<String> = Preset::BUILT_IN.iter().map(Preset::name).collect();
                presets.extend(
                    client
                        .presets
                        .iter()
                        .map(|preset| Preset::Admin(preset.name.clone()).name()),
                );
                return running.write(&FromHelper::Hello(HelperHello {
                    job,
                    protocol: config.protocol,
                    helper: "fake-media-helper".to_string(),
                    helper_version: "0.0.1".to_string(),
                    ffmpeg: config.ffmpeg.clone(),
                    decoders: config.decoders.clone(),
                    encoders: config.encoders.clone(),
                    hwaccels: config
                        .hwaccels
                        .iter()
                        .filter(|name| client.hwaccel.contains(name))
                        .cloned()
                        .collect(),
                    presets,
                    missing: config.missing.clone(),
                }));
            }
            Command::Cancel => {
                if let Some(running) = lock(&running.job).as_ref().filter(|running| running.job == job) {
                    running.cancel.store(true, Ordering::SeqCst);
                }
                return true;
            }
            Command::Window(window) => {
                if let Some(running) = lock(&running.job).as_ref().filter(|running| running.job == job) {
                    let _ = running.windows.send(window);
                }
                return true;
            }
            Command::Shutdown => {
                running.write(&FromHelper::Accepted(Accepted { job }));
                return false;
            }
            Command::Unknown { .. } => {
                return running.write(&FromHelper::error(Some(job), ErrorCode::Unsupported, "not offered"));
            }
            Command::Probe(_) => FromHelper::Probed(Probed {
                job,
                info: config.info.clone(),
            }),
            Command::Thumbnail(body) => {
                let (width, height) = config.thumbnail;
                FromHelper::Thumbnailed(Thumbnailed {
                    job,
                    bytes: 0,
                    output: body.output,
                    width: width.min(body.max_width),
                    height: height.min(body.max_height),
                    at_ms: match body.at {
                        crate::proto::FrameAt::TimeMs(at) => at,
                        crate::proto::FrameAt::BestOfMs(_) => 0,
                    },
                })
            }
            Command::Frames(body) => {
                let total = config.info.duration_ms.unwrap_or(10_000);
                let start = body.start_ms.unwrap_or(0);
                let share = body.end_ms.unwrap_or(total).saturating_sub(start) / u64::from(body.count.max(1));
                let middles = (0..u64::from(body.count)).map(|n| start + n * share + share / 2);
                let (width, height) = config.thumbnail;
                let frames = body.times_ms.iter().copied().chain(middles).map(|at_ms| FrameInfo {
                    at_ms,
                    width: width.min(body.max_width),
                    height: height.min(body.max_height),
                    bytes: fake_picture(at_ms).len() as u64,
                });
                FromHelper::Framed(Framed {
                    job,
                    output: body.output,
                    frames: frames.collect(),
                    duration_ms: config.info.duration_ms,
                })
            }
            Command::Transcode(body) => {
                if let Preset::Admin(name) = &body.preset {
                    return running.write(&FromHelper::error(
                        Some(job),
                        ErrorCode::Unsupported,
                        format!("no preset admin:{name}"),
                    ));
                }
                encoded(&config, job, body.output)
            }
            Command::Compose(body) => encoded(&config, job, body.output),
            Command::Pcm(body) => encoded(&config, job, body.output),
            Command::Strip(body) => encoded(&config, job, body.output),
            Command::Subtitles(body) => encoded(&config, job, body.output),
            Command::Waveform(body) => FromHelper::Peaks(Peaks {
                job,
                peaks: config
                    .peaks
                    .iter()
                    .copied()
                    .cycle()
                    .take(if config.peaks.is_empty() {
                        0
                    } else {
                        body.peaks as usize
                    })
                    .collect(),
                duration_ms: config.info.duration_ms,
            }),
        };
        self.start_job(running, &config, job, windowed, result);
        true
    }

    /// Runs a job in a thread of its own, so `cancel` is read while it runs; a second job while one runs is `busy`.
    fn start_job(
        &self,
        running: &Arc<Running>,
        config: &FakeMediaConfig,
        job: u64,
        windowed: Option<Windowed>,
        result: FromHelper,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (windows, answers) = channel();
        {
            let mut current = lock(&running.job);
            if current.is_some() {
                drop(current);
                running.write(&FromHelper::error(Some(job), ErrorCode::Busy, "a job runs"));
                return;
            }
            *current = Some(RunningJob {
                job,
                cancel: Arc::clone(&cancel),
                windows,
            });
        }
        let (fake, running, config) = (self.clone(), Arc::clone(running), config.clone());
        let _ = std::thread::Builder::new()
            .name("moqui-media-fake-job".to_string())
            .spawn(move || {
                let cancelled = || cancel.load(Ordering::SeqCst);
                let total = config.info.duration_ms.unwrap_or(10_000);
                let source_read = windowed
                    .is_none_or(|windowed| fake.read_windows(&running, &config, job, &windowed, &answers, &cancel));
                for step in 1..=config.progress {
                    std::thread::sleep(config.step);
                    if cancelled() || !source_read {
                        break;
                    }
                    let fraction = step as f32 / config.progress as f32;
                    running.write(&FromHelper::Progress(Progress {
                        job,
                        fraction: Some(fraction),
                        processed_ms: (total as f64 * f64::from(fraction)) as u64,
                        memory_bytes: config.memory_bytes,
                    }));
                }
                let end = if cancelled() {
                    Some(FromHelper::error(Some(job), ErrorCode::Cancelled, "cancelled"))
                } else if !source_read {
                    Some(FromHelper::error(
                        Some(job),
                        ErrorCode::Internal,
                        "the source could not be read",
                    ))
                } else {
                    match &config.job {
                        FakeJob::Answer => Some(with_output(&config, result)),
                        FakeJob::Fail(code) => Some(FromHelper::error(Some(job), code.clone(), "the fake failed it")),
                        FakeJob::Crash(exit) => {
                            running.end(*exit);
                            None
                        }
                        FakeJob::Hang => {
                            while !cancelled() {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            Some(FromHelper::error(Some(job), ErrorCode::Cancelled, "cancelled"))
                        }
                    }
                };
                lock(&running.job).take();
                if let Some(end) = end {
                    running.write(&end);
                }
            });
    }
}

impl FakeMedia {
    /// Asks for each of the config's windows of a job's source and keeps the bytes; false when one could not be had.
    fn read_windows(
        &self,
        running: &Running,
        config: &FakeMediaConfig,
        job: u64,
        windowed: &Windowed,
        answers: &Receiver<Window>,
        cancel: &AtomicBool,
    ) -> bool {
        for (read, (offset, bytes)) in (1u64..).zip(config.reads.iter().copied()) {
            running.write(&FromHelper::Read(ReadWindow {
                job,
                read,
                offset,
                bytes,
            }));
            let window = loop {
                match answers.recv_timeout(Duration::from_millis(10)) {
                    Ok(window) if window.read == read => break window,
                    Ok(_) => {}
                    Err(RecvTimeoutError::Timeout) if !cancel.load(Ordering::SeqCst) => {}
                    Err(_) => return false,
                }
            };
            let Some(bytes) = window.bytes else { return false };
            let mut content = Vec::new();
            let read = std::fs::File::open(&windowed.file)
                .and_then(|file| file.take(u64::from(bytes)).read_to_end(&mut content));
            if read.is_err() || content.len() != bytes as usize {
                return false;
            }
            lock(&self.shared).windows.push(content);
        }
        true
    }
}

/// A job's answer with its output written, when the test asks for one: only once the job ran, never for one refused
/// `busy`.
fn with_output(config: &FakeMediaConfig, result: FromHelper) -> FromHelper {
    const CONTENT: &[u8] = b"fake media output";
    let write = |output: &str| {
        if config.write_outputs && std::fs::write(output, CONTENT).is_ok() {
            CONTENT.len() as u64
        } else {
            0
        }
    };
    match result {
        FromHelper::Thumbnailed(mut body) => {
            body.bytes = write(&body.output);
            FromHelper::Thumbnailed(body)
        }
        FromHelper::Framed(body) => {
            if config.write_outputs {
                let pictures: Vec<u8> = body.frames.iter().flat_map(|frame| fake_picture(frame.at_ms)).collect();
                let _ = std::fs::write(&body.output, pictures);
            }
            FromHelper::Framed(body)
        }
        FromHelper::Encoded(mut body) => {
            body.bytes = write(&body.output);
            FromHelper::Encoded(body)
        }
        other => other,
    }
}

/// What stands for the frame at `at_ms` in the output of a `frames` job: a JPEG's first bytes and the time.
pub fn fake_picture(at_ms: u64) -> Vec<u8> {
    [&[0xff, 0xd8, 0xff][..], at_ms.to_string().as_bytes()].concat()
}

fn encoded(config: &FakeMediaConfig, job: u64, output: String) -> FromHelper {
    let video = config
        .info
        .streams
        .iter()
        .find(|stream| stream.kind == StreamKind::Video);
    FromHelper::Encoded(Encoded {
        job,
        bytes: 0,
        output,
        duration_ms: config.info.duration_ms,
        width: video.and_then(|stream| stream.width),
        height: video.and_then(|stream| stream.height),
        container: "webm".to_string(),
        video_codec: video.map(|_| "vp9".to_string()),
        audio_codec: Some("opus".to_string()),
    })
}

#[cfg(test)]
mod tests;
