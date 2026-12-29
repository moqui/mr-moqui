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

//! The fake media helper (`cargo test -p moqui-media --features fake --lib fake`): over its pipes directly, and under
//! moqui-helper's supervisor with a small layer of the test's own that watches progress, as the server's media layer
//! will: a hung job killed, a crash started again, a version refused.

use std::io::{BufReader, Write};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_helper::process::{
    Backoff, Ended, Handshake, HangPolicy, HelperChild, Layer, Link, ProgressWatch, Spawn, Supervisor,
};

use super::*;
use crate::proto::{ClientHello, ErrorReport, JobDirs, Probe, Thumbnail, Transcode, TranscodeParams};

const WAIT: Duration = Duration::from_secs(5);

fn abs(rel: &str) -> String {
    if cfg!(windows) {
        format!("C:\\{}", rel.replace('/', "\\"))
    } else {
        format!("/{rel}")
    }
}

fn dirs() -> JobDirs {
    JobDirs {
        inputs: vec![abs("drive/files")],
        work: abs("tmp/media/1"),
        max_input_bytes: None,
        max_output_bytes: None,
        windowed: None,
    }
}

fn probe() -> Command {
    Command::Probe(Probe {
        dirs: dirs(),
        input: abs("drive/files/clip.webm"),
    })
}

fn transcode() -> Command {
    Command::Transcode(Transcode {
        dirs: dirs(),
        input: abs("drive/files/clip.mov"),
        preset: Preset::WebVideo,
        params: TranscodeParams::default(),
        output: abs("tmp/media/1/out.webm"),
    })
}

/// The fake's pipes, its lines decoded as they come.
struct Client {
    input: Box<dyn Write + Send>,
    lines: Receiver<FromHelper>,
    child: Box<dyn HelperChild>,
}

impl Client {
    fn start(fake: &FakeMedia) -> Client {
        let process = fake.spawn(&[]).unwrap();
        let (sender, lines) = channel();
        let stdout = process.stdout;
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Ok(ReadLine::Line(line)) = read_line(&mut reader) {
                if sender.send(FromHelper::decode(&line).unwrap()).is_err() {
                    return;
                }
            }
        });
        Client {
            input: process.stdin,
            lines,
            child: process.child,
        }
    }

    fn send(&mut self, job: u64, command: Command) {
        write_line(&mut self.input, &Request::new(job, command).encode().unwrap()).unwrap();
    }

    fn next(&self) -> FromHelper {
        self.lines.recv_timeout(WAIT).expect("a line from the fake")
    }

    fn hello(&mut self) -> HelperHello {
        self.send(1, Command::Hello(ClientHello::new("mr-moqui", "test")));
        match self.next() {
            FromHelper::Hello(hello) => hello,
            other => panic!("not a hello: {other:?}"),
        }
    }
}

#[test]
fn a_probe_and_a_thumbnail_are_answered_after_their_progress() {
    let fake = FakeMedia::new(FakeMediaConfig::default());
    let mut client = Client::start(&fake);
    // nothing before the hello
    client.send(2, probe());
    assert!(matches!(
        client.next(),
        FromHelper::Error(ErrorReport {
            job: Some(2),
            code: ErrorCode::BadRequest,
            ..
        })
    ));
    let hello = client.hello();
    assert_eq!(hello.agreed(), Some(PROTOCOL_VERSION));
    assert!(hello.encodes("libvpx-vp9") && !hello.encodes("libx264"));
    assert!(hello.presets.contains(&"web-video".to_string()));
    client.send(2, probe());
    let mut fractions = Vec::new();
    let info = loop {
        match client.next() {
            FromHelper::Progress(progress) => {
                assert_eq!(progress.job, 2);
                fractions.push(progress.fraction.unwrap());
            }
            FromHelper::Probed(probed) => {
                assert_eq!(probed.job, 2);
                break probed.info;
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(fractions, vec![0.5, 1.0]);
    assert_eq!(info, FakeMediaConfig::default().info);
    client.send(
        3,
        Command::Thumbnail(Thumbnail {
            dirs: dirs(),
            input: abs("drive/files/clip.webm"),
            at: crate::proto::FrameAt::TimeMs(4000),
            max_width: 160,
            max_height: 160,
            format: crate::proto::ImageFormat::Jpeg,
            output: abs("tmp/media/1/poster.jpg"),
        }),
    );
    let thumbnailed = loop {
        if let FromHelper::Thumbnailed(thumbnailed) = client.next() {
            break thumbnailed;
        }
    };
    assert_eq!(
        (
            thumbnailed.job,
            thumbnailed.width,
            thumbnailed.height,
            thumbnailed.at_ms
        ),
        (3, 160, 160, 4000)
    );
    // a line it cannot read is answered bad_request to its job
    write_line(&mut client.input, r#"{"type":"probe","job":9,"input":"relative"}"#).unwrap();
    assert!(matches!(
        client.next(),
        FromHelper::Error(ErrorReport {
            job: Some(9),
            code: ErrorCode::BadRequest,
            ..
        })
    ));
    client.send(10, Command::Shutdown);
    assert_eq!(client.next(), FromHelper::Accepted(Accepted { job: 10 }));
    assert_eq!(fake.requests().len(), 5);
}

#[test]
fn a_second_job_is_busy_and_cancel_ends_the_running_one() {
    let fake = FakeMedia::new(FakeMediaConfig {
        job: FakeJob::Hang,
        progress: 1,
        ..FakeMediaConfig::default()
    });
    let mut client = Client::start(&fake);
    client.hello();
    client.send(4, transcode());
    assert!(matches!(client.next(), FromHelper::Progress(Progress { job: 4, .. })));
    client.send(5, probe());
    assert!(matches!(
        client.next(),
        FromHelper::Error(ErrorReport {
            job: Some(5),
            code: ErrorCode::Busy,
            ..
        })
    ));
    // it hangs: nothing more until cancelled
    assert!(client.lines.recv_timeout(Duration::from_millis(200)).is_err());
    client.send(4, Command::Cancel);
    assert!(matches!(
        client.next(),
        FromHelper::Error(ErrorReport {
            job: Some(4),
            code: ErrorCode::Cancelled,
            ..
        })
    ));
    // and the next job runs
    fake.configure(|config| config.job = FakeJob::Fail(ErrorCode::BadInput));
    client.send(6, probe());
    let failed = loop {
        if let FromHelper::Error(error) = client.next() {
            break error;
        }
    };
    assert_eq!((failed.job, failed.code), (Some(6), ErrorCode::BadInput));
}

#[test]
fn a_memory_figure_over_the_limit_is_reported_with_the_progress() {
    let limit: u64 = 2 << 30;
    let fake = FakeMedia::new(FakeMediaConfig {
        memory_bytes: Some(limit * 4),
        ..FakeMediaConfig::default()
    });
    let mut client = Client::start(&fake);
    client.hello();
    client.send(2, probe());
    let FromHelper::Progress(progress) = client.next() else {
        panic!("progress first")
    };
    assert!(progress.memory_bytes.is_some_and(|bytes| bytes > limit));
}

#[test]
fn a_helper_of_another_version_says_so_and_ends_with_exit_2() {
    let fake = FakeMedia::new(FakeMediaConfig {
        version_error: true,
        ..FakeMediaConfig::default()
    });
    let mut client = Client::start(&fake);
    client.send(1, Command::Hello(ClientHello::new("mr-moqui", "test")));
    assert!(matches!(
        client.next(),
        FromHelper::Error(ErrorReport {
            code: ErrorCode::Version,
            ..
        })
    ));
    let until = Instant::now() + WAIT;
    loop {
        if let Some(exit) = client.child.try_exit() {
            assert_eq!(exit, Some(crate::proto::EXIT_VERSION));
            break;
        }
        assert!(Instant::now() < until, "it ended");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn outputs_are_written_when_asked_and_a_crash_ends_the_process() {
    let work = std::env::temp_dir().join(format!("moqui-media-fake-{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    let work_dir = work.to_string_lossy().into_owned();
    let output = work.join("out.webm").to_string_lossy().into_owned();
    let fake = FakeMedia::new(FakeMediaConfig {
        write_outputs: true,
        ..FakeMediaConfig::default()
    });
    let mut client = Client::start(&fake);
    client.hello();
    client.send(
        4,
        Command::Transcode(Transcode {
            dirs: JobDirs {
                inputs: vec![],
                work: work_dir.clone(),
                max_input_bytes: None,
                max_output_bytes: None,
                windowed: None,
            },
            input: work.join("in.mov").to_string_lossy().into_owned(),
            preset: Preset::WebVideo,
            params: TranscodeParams::default(),
            output: output.clone(),
        }),
    );
    let encoded = loop {
        if let FromHelper::Encoded(encoded) = client.next() {
            break encoded;
        }
    };
    assert!(encoded.bytes > 0);
    assert_eq!(std::fs::metadata(&output).unwrap().len(), encoded.bytes);
    // a job refused busy writes nothing
    fake.configure(|config| config.job = FakeJob::Hang);
    let job = |output: &std::path::Path| {
        Command::Transcode(Transcode {
            dirs: JobDirs {
                inputs: vec![],
                work: work_dir.clone(),
                max_input_bytes: None,
                max_output_bytes: None,
                windowed: None,
            },
            input: work.join("in.mov").to_string_lossy().into_owned(),
            preset: Preset::WebVideo,
            params: TranscodeParams::default(),
            output: output.to_string_lossy().into_owned(),
        })
    };
    client.send(6, job(&work.join("running.webm")));
    assert!(matches!(client.next(), FromHelper::Progress(Progress { job: 6, .. })));
    let refused = work.join("refused.webm");
    client.send(7, job(&refused));
    assert!(matches!(
        client.next(),
        FromHelper::Error(ErrorReport {
            job: Some(7),
            code: ErrorCode::Busy,
            ..
        })
    ));
    client.send(6, Command::Cancel);
    assert!(matches!(
        client.next(),
        FromHelper::Error(ErrorReport {
            job: Some(6),
            code: ErrorCode::Cancelled,
            ..
        })
    ));
    assert!(!refused.exists(), "a busy job wrote its output");
    std::fs::remove_dir_all(&work).unwrap();
    // a crash in a job: the output ends, by a signal
    fake.configure(|config| config.job = FakeJob::Crash(None));
    client.send(5, probe());
    assert!(matches!(client.next(), FromHelper::Progress(_)));
    assert!(matches!(client.next(), FromHelper::Progress(_)));
    assert!(client.lines.recv_timeout(WAIT).is_err(), "its output ended");
    assert_eq!(client.child.try_exit(), Some(None));
}

// ---- under the supervisor ----

/// The test's layer: the media protocol's hello, the lines kept, a job's progress watched as the server's will be.
struct MediaLayer {
    link: Arc<Link>,
    watch: ProgressWatch,
    lines: Mutex<Vec<FromHelper>>,
    ended: Mutex<Vec<Ended>>,
}

impl MediaLayer {
    fn submit(&self, job: u64, command: Command) {
        self.watch.job_started(job);
        self.link.send(Request::new(job, command).encode().unwrap()).unwrap();
    }
}

impl Layer for MediaLayer {
    fn args(&self) -> Result<Vec<String>, String> {
        Ok(vec!["media".to_string()])
    }

    fn started(&self) {
        self.lines.lock().unwrap().clear();
        self.watch.reset();
    }

    fn line(&self, line: &str) {
        let Ok(line) = FromHelper::decode(line) else { return };
        if let (FromHelper::Progress(_), Some(job)) = (&line, line.job()) {
            self.watch.heard(job);
        } else if let (true, Some(job)) = (line.is_final(), line.job()) {
            self.watch.job_ended(job);
        }
        self.lines.lock().unwrap().push(line);
        self.link.nudge();
    }

    fn handshake(&self) -> Handshake {
        let hello = Request::new(1, Command::Hello(ClientHello::new("mr-moqui", "test")));
        if self.link.send(hello.encode().unwrap()).is_err() {
            return Handshake::NoAnswer;
        }
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            let first = self.lines.lock().unwrap().first().cloned();
            match first {
                Some(FromHelper::Hello(hello)) if hello.agreed().is_some() => return Handshake::Ready,
                Some(FromHelper::Hello(hello)) => {
                    return Handshake::Refused(format!(
                        "the helper speaks another protocol version: {}",
                        hello.protocol
                    ))
                }
                Some(FromHelper::Error(error)) if error.code == ErrorCode::Version => {
                    return Handshake::Refused("the helper speaks another protocol version".to_string())
                }
                Some(_) => return Handshake::NoAnswer,
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        Handshake::NoAnswer
    }

    fn hung(&self) -> Option<String> {
        self.watch.hung()
    }

    fn lost(&self) {
        self.watch.reset();
    }

    fn ended(&self, ended: &Ended) {
        self.ended.lock().unwrap().push(ended.clone());
    }
}

fn supervised(config: FakeMediaConfig) -> (FakeMedia, Arc<MediaLayer>, Supervisor) {
    let fake = FakeMedia::new(config);
    let link = Link::new("Media helper (test)");
    let layer = Arc::new(MediaLayer {
        link: Arc::clone(&link),
        watch: ProgressWatch::new(Duration::from_millis(250)),
        lines: Mutex::new(Vec::new()),
        ended: Mutex::new(Vec::new()),
    });
    let supervisor = Supervisor::start(
        link,
        Arc::clone(&layer) as Arc<dyn Layer>,
        Arc::new(fake.clone()),
        Backoff::new(Duration::from_millis(20), Duration::from_millis(100)),
        "moqui-media-test",
    );
    (fake, layer, supervisor)
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn hello_answered(layer: &MediaLayer) -> bool {
    layer
        .lines
        .lock()
        .unwrap()
        .iter()
        .any(|line| matches!(line, FromHelper::Hello(_)))
}

#[test]
fn a_job_with_no_progress_is_taken_as_hung_and_the_helper_started_again() {
    let (fake, layer, supervisor) = supervised(FakeMediaConfig {
        job: FakeJob::Hang,
        progress: 3,
        step: Duration::from_millis(100),
        ..FakeMediaConfig::default()
    });
    wait_for("the hello answered", || hello_answered(&layer));
    layer.submit(4, transcode());
    // its progress holds the watchdog off (100 ms apart, under its 250), then it hangs
    wait_for("its progress came", || {
        layer
            .lines
            .lock()
            .unwrap()
            .iter()
            .filter(|line| matches!(line, FromHelper::Progress(_)))
            .count()
            == 3
    });
    assert!(
        layer.ended.lock().unwrap().is_empty(),
        "not hung while it made progress"
    );
    wait_for("killed as hung", || !layer.ended.lock().unwrap().is_empty());
    let end = layer.ended.lock().unwrap()[0].clone();
    assert!(
        matches!(&end, Ended::Killed(why) if why.starts_with("the helper stopped making progress")),
        "{end:?}"
    );
    wait_for("started again", || fake.spawns() == 2 && hello_answered(&layer));
    assert_eq!(layer.watch.running(), None);
    supervisor.close();
}

#[test]
fn a_crash_in_a_job_is_the_helper_ended_and_started_again() {
    let (fake, layer, supervisor) = supervised(FakeMediaConfig {
        job: FakeJob::Crash(None),
        ..FakeMediaConfig::default()
    });
    wait_for("the hello answered", || hello_answered(&layer));
    layer.submit(2, probe());
    wait_for("its end said", || !layer.ended.lock().unwrap().is_empty());
    assert_eq!(layer.ended.lock().unwrap()[0], Ended::Exited(None));
    assert_eq!(Ended::Exited(None).reason(), "the helper ended");
    wait_for("started again", || fake.spawns() == 2);
    supervisor.close();
}

#[test]
fn a_helper_of_another_version_is_refused_at_its_hello() {
    let (fake, layer, supervisor) = supervised(FakeMediaConfig {
        version_error: true,
        ..FakeMediaConfig::default()
    });
    wait_for("refused", || !layer.ended.lock().unwrap().is_empty());
    let end = layer.ended.lock().unwrap()[0].clone();
    assert!(
        matches!(&end, Ended::Refused(reason) if reason.contains("another protocol version")),
        "{end:?}"
    );
    // a helper that says another version agreed is refused the same way
    supervisor.close();
    let (_fake, layer, supervisor) = supervised(FakeMediaConfig {
        protocol: PROTOCOL_VERSION + 1,
        ..FakeMediaConfig::default()
    });
    wait_for("refused", || !layer.ended.lock().unwrap().is_empty());
    assert!(matches!(&layer.ended.lock().unwrap()[0], Ended::Refused(_)));
    supervisor.close();
    assert!(fake
        .requests()
        .iter()
        .all(|request| matches!(request.command, Command::Hello(_))));
}

/// A job of a source in windows asks for the bytes at its offsets and takes them from the window file; one the server
/// has no bytes for ends the job.
#[test]
fn a_source_in_windows_is_asked_for_and_read_from_the_window_file() {
    let dir = std::env::temp_dir().join(format!("moqui-media-fake-windows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("window");
    std::fs::write(&file, b"").unwrap();
    let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
    let input = text(&dir.join("input.webm"));
    let job = Command::Probe(Probe {
        dirs: JobDirs {
            inputs: vec![text(&dir)],
            work: abs("tmp/media/1"),
            windowed: Some(Windowed {
                input: input.clone(),
                bytes: 10,
                file: text(&file),
            }),
            ..JobDirs::default()
        },
        input,
    });
    let fake = FakeMedia::new(FakeMediaConfig {
        reads: vec![(0, 4), (8, 4)],
        progress: 0,
        ..FakeMediaConfig::default()
    });
    let mut client = Client::start(&fake);
    assert!(client.hello().reads_windows());
    let source = b"0123456789";
    client.send(2, job.clone());
    loop {
        match client.next() {
            FromHelper::Read(read) => {
                let from = read.offset as usize;
                let window = &source[from..source.len().min(from + read.bytes as usize)];
                std::fs::write(&file, window).unwrap();
                let bytes = Some(window.len() as u32);
                client.send(2, Command::Window(Window { read: read.read, bytes }));
            }
            FromHelper::Probed(probed) => break assert_eq!(probed.job, 2),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(fake.windows(), [b"0123".to_vec(), b"89".to_vec()]);
    client.send(3, job);
    let FromHelper::Read(read) = client.next() else {
        panic!("no window asked for")
    };
    let none = Window {
        read: read.read,
        bytes: None,
    };
    client.send(3, Command::Window(none));
    assert!(matches!(
        client.next(),
        FromHelper::Error(ErrorReport {
            job: Some(3),
            code: ErrorCode::Internal,
            ..
        })
    ));
    let _ = std::fs::remove_dir_all(&dir);
}
