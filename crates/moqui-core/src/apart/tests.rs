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

use std::cell::RefCell;
#[cfg(unix)]
use std::io::{BufRead, BufReader};
use std::sync::Arc;

#[cfg(unix)]
use moqui_helper::process::CommandSpawn;
use moqui_helper::process::{HelperChild, HelperProcess};

use super::*;

thread_local! {
    static SPAWN: RefCell<Option<Arc<dyn Spawn>>> = const { RefCell::new(None) };
}

/// What starts the process of a file read on this thread, when a test says.
pub(super) fn spawn() -> Option<Arc<dyn Spawn>> {
    SPAWN.with(|spawn| spawn.borrow().clone())
}

fn with_spawn<T>(spawn: impl Spawn + 'static, body: impl FnOnce() -> T) -> T {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            SPAWN.with(|spawn| *spawn.borrow_mut() = None);
        }
    }
    let _restore = Restore;
    SPAWN.with(|held| *held.borrow_mut() = Some(Arc::new(spawn)));
    body()
}

/// `body` with each file read on another thread of this process, by what a process of its own is given and answers.
pub(crate) fn apart<T>(body: impl FnOnce() -> T) -> T {
    with_spawn(Here, body)
}

/// [`apart`] by a process that is really another, for what each side takes its own of, as a workbook's place.
#[cfg(all(unix, feature = "xlsx"))]
pub(crate) fn apart_again<T>(body: impl FnOnce() -> T) -> T {
    with_spawn(Again, body)
}

struct Gone;

impl HelperChild for Gone {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        Some(Some(0))
    }

    fn kill(&mut self) {}
}

struct Here;

impl Spawn for Here {
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess> {
        assert_eq!(args, [MODE]);
        let (mut asked, stdin) = io::pipe()?;
        let (stdout, mut answer) = io::pipe()?;
        std::thread::spawn(move || answer_one(&mut asked, &mut answer, false));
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

/// This test binary again, whose test below answers as `moqui parse` does.
#[cfg(unix)]
struct Again;

#[cfg(unix)]
impl Spawn for Again {
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess> {
        assert_eq!(args, [MODE]);
        let args = ["apart::tests::answers", "--exact", "--ignored", "--nocapture"];
        let mut started = CommandSpawn {
            program: std::env::current_exe()?.to_string_lossy().into_owned(),
            env: Vec::new(),
        }
        .spawn(&args.map(str::to_string))?;
        // what a test binary writes before it runs a test is left out
        let mut stdout = BufReader::new(started.stdout);
        let mut line = String::new();
        while !line.ends_with("ANSWER\n") {
            line.clear();
            if stdout.read_line(&mut line)? == 0 {
                break;
            }
        }
        started.stdout = Box::new(stdout);
        Ok(started)
    }

    fn program(&self) -> String {
        "this again".to_string()
    }
}

#[cfg(unix)]
#[test]
#[ignore = "run by Again"]
fn answers() {
    register("escape", escape);
    register("crash", |_, _, _| std::process::abort());
    register("prints", |_, _, out| {
        println!("a library's word on a cell");
        answer(out, &json!("first"))?;
        println!("and another");
        out.send(b"then")
    });
    println!("ANSWER");
    std::process::exit(serve());
}

/// What a parser that a file took over could reach: a file of the server, another in the place it may write, and a socket.
#[cfg(unix)]
fn escape(args: &Json, _file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    let path = |name: &str| PathBuf::from(args[name].as_str().unwrap_or_default());
    let found = json!({
        "env": std::env::var_os("APART_SECRET").is_some(),
        "reads": std::fs::read(path("secret")).is_ok(),
        "writes": std::fs::write(path("secret").with_extension("new"), "x").is_ok(),
        "writesOwn": std::fs::write(path("own").join("x"), "x").is_ok(),
        "connects": std::net::UdpSocket::bind("127.0.0.1:0").is_ok(),
        "starts": std::process::Command::new("/bin/echo").output().is_ok(),
    });
    answer(out, &found)
}

#[cfg(unix)]
#[test]
fn a_process_reads_a_file_and_reaches_nothing_else() {
    let dir = std::env::temp_dir().join(format!("apart-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("own")).unwrap();
    std::fs::write(dir.join("secret.txt"), "secret").unwrap();
    let own = dir.join("own");
    let args = json!({"secret": dir.join("secret.txt"), "own": own});
    let ten = Duration::from_secs(10);
    let found = with_spawn(Again, || {
        read("escape", &args, b"", ten, Some(own.clone()))
            .unwrap()
            .answer()
            .unwrap()
    });
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(found["env"], false);
    assert_eq!(found["writesOwn"], true, "{found}");
    // Landlock and seccomp, where this kernel has them
    #[cfg(target_os = "linux")]
    for reached in ["reads", "writes", "connects", "starts"] {
        assert_eq!(found[reached], false, "{reached}: {found}");
    }
}

/// The spreadsheet engine prints a cell's formula it cannot type, which is no part of the answer.
#[cfg(unix)]
#[test]
fn what_a_parser_prints_is_not_in_its_answer() {
    with_spawn(Again, || {
        let mut reading = read("prints", &json!({}), b"", Duration::from_secs(10), None).unwrap();
        assert_eq!(reading.answer().unwrap(), "first");
        assert_eq!(reading.bytes().unwrap(), b"then");
    });
}

#[cfg(unix)]
#[test]
fn a_file_that_ends_its_reader_costs_only_itself() {
    let ten = Duration::from_secs(10);
    with_spawn(Again, || {
        let crashed = read("crash", &json!({}), b"x", ten, None)
            .unwrap()
            .answer()
            .unwrap_err();
        assert_eq!(crashed.message(), Failed::Over(Over::Ended).to_string());
    });
    // and a real reading in a process of its own
    with_spawn(Again, || {
        let read = crate::document::extracted_text("a.rtf", "", br"{\rtf1 Hello there}", 100);
        assert_eq!(read.as_deref().map(str::trim), Ok("Hello there"));
    });
}

#[test]
fn a_file_whose_reader_does_not_start_is_not_read() {
    struct None;
    impl Spawn for None {
        fn spawn(&self, _args: &[String]) -> io::Result<HelperProcess> {
            Err(io::Error::from(io::ErrorKind::NotFound))
        }
        fn program(&self) -> String {
            "none".to_string()
        }
    }
    with_spawn(None, || {
        let read = crate::document::extracted_text("a.rtf", "", br"{\rtf1 Hello}", 100);
        assert_eq!(read, Err("unavailable"));
        // plain text needs no process
        assert_eq!(
            crate::document::extracted_text("a.txt", "", b"Hello", 100).as_deref(),
            Ok("Hello")
        );
    });
}

#[test]
fn the_rows_of_a_sheet_come_back_as_they_were() {
    use moqui_lib::object::Value;
    let rows = vec![
        vec![
            Value::Null,
            Value::Bool(true),
            Value::I64(i64::MIN),
            Value::F64(0.1 + 0.2),
            Value::string("ä\n"),
            Value::Timestamp(jiff::Timestamp::from_nanosecond(-1_234_567_890_123).unwrap()),
        ],
        Vec::new(),
    ];
    let bytes = values::bytes(&rows).unwrap();
    assert_eq!(format!("{:?}", values::rows(&bytes).unwrap()), format!("{rows:?}"));
    // cut anywhere, longer, or with a length no bytes are there for: refused, never a panic or a large allocation
    for end in 0..bytes.len() {
        assert!(values::rows(&bytes[..end]).is_err(), "{end}");
    }
    assert!(values::rows(&[bytes.clone(), vec![0]].concat()).is_err());
    assert!(values::rows(&u64::MAX.to_le_bytes()).is_err());
    assert!(values::bytes(&[vec![Value::List(Vec::new())]]).is_err());
}
