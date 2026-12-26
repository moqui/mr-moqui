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

use std::io;

use super::*;

struct Gone;

impl HelperChild for Gone {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        Some(Some(0))
    }

    fn kill(&mut self) {}
}

/// The other side on a thread of this process, over pipes.
struct Here<F>(F);

impl<F: Fn(&mut dyn Read, &mut dyn Write) + Clone + Send + Sync + 'static> Spawn for Here<F> {
    fn spawn(&self, _args: &[String]) -> io::Result<HelperProcess> {
        let (mut asked, stdin) = io::pipe()?;
        let (stdout, mut answer) = io::pipe()?;
        let work = self.0.clone();
        std::thread::spawn(move || work(&mut asked, &mut answer));
        Ok(HelperProcess {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: None,
            child: Box::new(Gone),
        })
    }

    fn program(&self) -> String {
        "here".to_string()
    }
}

const BOUNDS: Bounds = Bounds {
    time: Duration::from_secs(10),
    memory: u64::MAX,
};

fn started(spawn: &dyn Spawn, bounds: Bounds, most: u64, request: &'static [u8]) -> Run {
    Run::start(spawn, &[], bounds, most, move |out| out.write_all(request), |_| {}).unwrap()
}

#[test]
fn an_answer_comes_a_frame_at_a_time_and_ends() {
    let echo = Here(|input: &mut dyn Read, output: &mut dyn Write| {
        let mut asked = Vec::new();
        input.read_to_end(&mut asked).unwrap();
        let mut frames = Frames(output);
        for frame in [&asked[..], b"", b"last"] {
            frames.send(frame).unwrap();
        }
    });
    let mut run = started(&echo, BOUNDS, 1_000, b"asked");
    let go = || false;
    assert_eq!(run.next(&go).unwrap(), b"asked");
    assert_eq!(run.next(&go).unwrap(), b"");
    assert_eq!(run.next(&go).unwrap(), b"last");
    assert_eq!(run.next(&go), Err(Over::Ended));
    // longer than it may be: what fits is given, then nothing
    let mut run = started(&echo, BOUNDS, 6, b"asked");
    assert_eq!(run.next(&go).unwrap(), b"asked");
    assert_eq!(run.next(&go).unwrap(), b"");
    assert_eq!(run.next(&go), Err(Over::Ended));
}

#[test]
fn an_answer_cut_short_is_no_answer() {
    let cut = Here(|_: &mut dyn Read, output: &mut dyn Write| {
        output.write_all(&9_u64.to_le_bytes()).unwrap();
        output.write_all(b"half").unwrap();
    });
    assert_eq!(started(&cut, BOUNDS, 1_000, b"").next(&|| false), Err(Over::Ended));
}

/// A process that does not answer.
#[cfg(unix)]
struct Silent;

#[cfg(unix)]
impl Spawn for Silent {
    fn spawn(&self, _args: &[String]) -> io::Result<HelperProcess> {
        CommandSpawn {
            program: "sleep".to_string(),
            env: Vec::new(),
        }
        .spawn(&["60".to_string()])
    }

    fn program(&self) -> String {
        "sleep".to_string()
    }
}

#[cfg(unix)]
#[test]
fn a_process_past_its_bounds_or_not_waited_for_is_ended() {
    let began = Instant::now();
    let short = Bounds {
        time: Duration::from_millis(200),
        ..BOUNDS
    };
    assert_eq!(started(&Silent, short, 10, b"").next(&|| false), Err(Over::TooMuch));
    let small = Bounds { memory: 1, ..BOUNDS };
    let mut run = started(&Silent, small, 10, b"");
    assert_eq!(run.next(&|| false), Err(Over::TooMuch));
    assert!(run.child.try_exit().is_some(), "it still runs");
    assert_eq!(started(&Silent, BOUNDS, 10, b"").next(&|| true), Err(Over::Stopped));
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}
