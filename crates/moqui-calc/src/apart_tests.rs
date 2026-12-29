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

#[cfg(unix)]
use moqui_helper::process::CommandSpawn;
use moqui_helper::process::{HelperChild, HelperProcess};
use serde_json::json;

use super::*;
use crate::room::Opening;

fn request(value: &str) -> Request {
    let mut room = Room::build(Opening {
        user_id: "ana".to_string(),
        kept_from_agents: false,
        shared: None,
        profile_id: None,
        definition_id: None,
        version: None,
        title: "Goods".to_string(),
        data_sheets: Vec::new(),
        charts: vec![json!({"id": "c", "title": "T", "type": "bar", "series": [{"name": "n", "values": "Goods!A1"}]})],
        base: crate::fill::new_model("Goods").unwrap(),
        rows: Vec::new(),
    })
    .unwrap();
    let start = [json!({"op": "paste", "ref": "Goods!A1", "rows": [["4"], ["=8/A1"]]})];
    room.edit("ana", &start, true).unwrap();
    Request {
        copied: room.copied(),
        editor: "assist:ana".to_string(),
        ops: vec![json!({"op": "input", "ref": "Goods!A1", "value": value})],
        since: Vec::new(),
        ranges: vec!["Goods!A1:A2".to_string()],
    }
}

struct Ended;

impl HelperChild for Ended {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        Some(Some(0))
    }

    fn kill(&mut self) {}
}

/// The other side on a thread of this process, over pipes.
struct Here;

impl Spawn for Here {
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess> {
        assert_eq!(args, [MODE]);
        let (mut asked, stdin) = io::pipe()?;
        let (stdout, mut answer) = io::pipe()?;
        std::thread::spawn(move || answer_one(&mut asked, &mut answer));
        Ok(HelperProcess {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: None,
            child: Box::new(Ended),
        })
    }

    fn program(&self) -> String {
        "here".to_string()
    }
}

#[test]
fn an_edit_tried_apart_answers_as_one_tried_here() {
    for value in ["2", "0", "=1+"] {
        let (here, apart) = (
            request(value).answer().unwrap(),
            run_with(&Here, BOUNDS, request(value)).unwrap(),
        );
        assert_eq!(here, apart);
    }
    let told = run_with(&Here, BOUNDS, request("0")).unwrap();
    assert_eq!(told["broken"], json!(["Goods!A2 #DIV/0!"]));
    assert_eq!(told["rangesBefore"][0]["contents"], json!([["4"], ["=8/A1"]]));
    assert_eq!(told["charts"][0]["title"], "T");
    let mut unknown = request("2");
    unknown.ops[0]["ref"] = json!("Nowhere!A1");
    let refused = run_with(&Here, BOUNDS, unknown).unwrap_err();
    assert!(refused.message().contains("Nowhere"), "{refused:?}");
    // a row of the log comes along: the cell was changed after it was read
    let mut late = request("2");
    late.since = vec![LogRow {
        seq: 2,
        user_id: "otto".to_string(),
        kind: crate::log::EDIT.to_string(),
        ops: vec![json!({"op": "input", "sheet": 0, "row": 1, "column": 1, "value": "5"})],
        target: None,
        undone: None,
    }];
    let refused = run_with(&Here, BOUNDS, late).unwrap_err();
    assert!(refused.message().starts_with("Goods!A1 was changed"), "{refused:?}");
}

#[test]
fn where_no_process_can_be_started_an_edit_is_refused() {
    let refused = run(request("2")).unwrap_err();
    assert_eq!(refused.message(), NONE_HERE);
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
fn a_process_that_takes_too_long_or_too_much_is_ended() {
    let started = Instant::now();
    let short = Bounds {
        time: Duration::from_millis(200),
        ..BOUNDS
    };
    assert_eq!(run_with(&Silent, short, request("2")).unwrap_err().message(), TOO_MUCH);
    let small = Bounds { memory: 1, ..BOUNDS };
    assert_eq!(run_with(&Silent, small, request("2")).unwrap_err().message(), TOO_MUCH);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

/// An edit after which the document is more than a document stores is refused when it is tried, not when it is saved.
#[test]
fn an_edit_that_could_not_be_saved_is_refused() {
    let mut large = request("2");
    // texts that do not compress
    let mut dice = 88_172_645_463_325_252_u64;
    let mut text = || -> String {
        (0..4_000)
            .map(|_| {
                dice ^= dice << 13;
                dice ^= dice >> 7;
                dice ^= dice << 17;
                char::from_u32(0x4e00 + (dice % 20_000) as u32).unwrap()
            })
            .collect()
    };
    let rows: Vec<Json> = (0..1_000).map(|_| json!([text()])).collect();
    large.ops = vec![json!({"op": "paste", "ref": "Goods!B1", "rows": rows})];
    let refused = large.answer().unwrap_err();
    assert!(refused.message().contains("a document stores at most"), "{refused:?}");
}

/// The process that tries an edit: this binary again, whose test below answers as `moqui calc-try` does.
#[cfg(unix)]
struct Again;

#[cfg(unix)]
impl Spawn for Again {
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess> {
        assert_eq!(args, [MODE]);
        let program = std::env::current_exe()?.to_string_lossy().into_owned();
        let args = ["apart::tests::answers", "--exact", "--ignored", "--nocapture"];
        let mut started = CommandSpawn {
            program,
            env: Vec::new(),
        }
        .spawn(&args.map(str::to_string))?;
        started.stdout = Box::new(AfterMark {
            from: io::BufReader::new(started.stdout),
            found: false,
        });
        Ok(started)
    }

    fn program(&self) -> String {
        "this again".to_string()
    }
}

/// What a test binary writes before it runs a test is left out.
#[cfg(unix)]
struct AfterMark<R> {
    from: io::BufReader<R>,
    found: bool,
}

#[cfg(unix)]
impl<R: Read> Read for AfterMark<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        use std::io::BufRead;
        while !self.found {
            let mut line = String::new();
            if self.from.read_line(&mut line)? == 0 {
                return Ok(0);
            }
            self.found = line.ends_with("ANSWER\n");
        }
        self.from.read(into)
    }
}

#[cfg(unix)]
#[test]
#[ignore = "run by Again"]
fn answers() {
    println!("ANSWER");
    std::process::exit(serve());
}

/// A workbook with rows from the database, and an edit of it that types `formula` beside them.
#[cfg(unix)]
fn beside_rows(formula: &str) -> Request {
    use crate::fill::{CellData, SheetRows};
    let room = Room::build(Opening {
        user_id: "ana".to_string(),
        kept_from_agents: false,
        shared: None,
        profile_id: None,
        definition_id: None,
        version: None,
        title: "Orders".to_string(),
        data_sheets: vec![crate::room::DataSheet {
            name: "Orders".to_string(),
            spec: json!({"name": "Orders"}),
        }],
        charts: Vec::new(),
        base: crate::fill::new_model("Orders").unwrap(),
        rows: vec![SheetRows {
            name: "Orders".to_string(),
            columns: vec!["region".to_string()],
            rows: vec![vec![CellData::Text("West".to_string())]],
            truncated: false,
        }],
    })
    .unwrap();
    Request {
        copied: room.copied(),
        editor: "assist:ana".to_string(),
        ops: vec![
            json!({"op": "addSheet"}),
            json!({"op": "renameSheet", "sheet": 1, "name": "Sums"}),
            json!({"op": "input", "ref": "Sums!A1", "value": formula}),
        ],
        since: Vec::new(),
        ranges: vec!["Sums!A1".to_string()],
    }
}

/// A save calculates the workbook with its rows emptied. A formula that is quick beside the rows and has no end without them
/// would hold everyone then, so the process that tries the edit does not get through.
#[cfg(unix)]
#[test]
fn what_a_save_would_calculate_is_tried_too() {
    let without_rows = |formula: &str| format!("=IF(COUNTA(Orders!A2:A9)>0,1,{formula})");
    let endless = "SUM(MAP(SEQUENCE(1000000),LAMBDA(x,SUM(SEQUENCE(1000000)*x))))";
    let tried = |formula: &str, seconds: u64| {
        let bounds = Bounds {
            time: Duration::from_secs(seconds),
            ..BOUNDS
        };
        run_with(&Again, bounds, beside_rows(formula))
    };
    let told = tried(&without_rows("2"), 6).unwrap();
    assert_eq!(told["ranges"][0]["texts"], json!([["1"]]));
    let started = Instant::now();
    assert_eq!(tried(&without_rows(endless), 3).unwrap_err().message(), TOO_MUCH);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    // the engine ends this one, as an error in its cell, so it can be saved
    let lambda = "LET(f,LAMBDA(g,n,g(g,n+1)),f(f,0))";
    let told = tried(&without_rows(lambda), 6).unwrap();
    assert_eq!(told["ranges"][0]["texts"], json!([["1"]]));
    let told = tried(&format!("={lambda}"), 6).unwrap();
    assert_eq!(told["broken"], json!(["Sums!A1 #NUM!"]));
}

/// The other half of the next test: a process that held itself as the one that tries an edit does.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "run by a_process_holds_itself_to_its_bounds"]
fn held() {
    hold_to(Bounds {
        time: Duration::from_secs(1),
        memory: 256 * 1024 * 1024,
    });
    println!("ADJ {}", std::fs::read_to_string("/proc/self/oom_score_adj").unwrap());
    println!("LIMITS {}", std::fs::read_to_string("/proc/self/limits").unwrap());
    if std::env::var("CALC_TRY_HELD").as_deref() == Ok("memory") {
        println!("HELD {}", vec![1_u8; 512 * 1024 * 1024].len());
    }
    let mut n = 0_u64;
    loop {
        n = std::hint::black_box(n.wrapping_add(1));
    }
}

/// Nobody has to end it: the kernel does, past its time or its memory, also when the server that asked is gone.
#[cfg(target_os = "linux")]
#[test]
fn a_process_holds_itself_to_its_bounds() {
    use std::os::unix::process::ExitStatusExt;
    let started = Instant::now();
    for (what, signal) in [("time", 9), ("memory", 6)] {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["apart::tests::held", "--exact", "--ignored", "--nocapture"])
            .env("CALC_TRY_HELD", what)
            .output()
            .unwrap();
        let told = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.signal(), Some(signal), "{what}: {told}");
        assert!(told.contains("ADJ 1000"), "{told}");
        assert!(!told.contains("HELD"), "{told}");
    }
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}

/// The server that asked, as the next test has it: it starts one that has no end, says which, and is gone.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "run by a_process_ends_when_the_server_that_asked_is_gone"]
fn asks_and_is_gone() {
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["apart::tests::held", "--exact", "--ignored", "--nocapture"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    println!("PID {}", child.id());
    std::process::exit(0);
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_ends_when_the_server_that_asked_is_gone() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["apart::tests::asks_and_is_gone", "--exact", "--ignored", "--nocapture"])
        .output()
        .unwrap();
    let told = String::from_utf8_lossy(&out.stdout).into_owned();
    let pid = told.split("PID ").nth(1).unwrap().lines().next().unwrap().to_string();
    let runs = || {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        stat.rsplit(") ")
            .next()
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('Z'))
    };
    assert!(runs(), "it goes on when who asked is gone");
    let started = Instant::now();
    while runs() {
        assert!(started.elapsed() < Duration::from_secs(10), "{pid} still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}
