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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_tui::Window;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

use super::{spawn, Account, Attached, Joining, Kind, Out, Program, Spec, HIGH_WATER};
use crate::term::registry::Registry;
use crate::term::Ended;

/// A program the test drives: what it writes is the session's output, what the session writes to it is read back.
struct Fake {
    program: DuplexStream,
    sizes: Arc<Mutex<Vec<(u16, u16)>>>,
    redraws: Arc<Mutex<usize>>,
    windows: Arc<Mutex<Vec<Window>>>,
    /// Dropped, the program has ended.
    _done: tokio::sync::oneshot::Sender<()>,
}

fn session(kind: Kind, replay: usize, detached_for: Duration) -> (Arc<Registry>, Arc<super::Session>, Fake) {
    let registry = Arc::new(Registry::new(detached_for));
    let (ours, program) = tokio::io::duplex(1 << 20);
    let (output, input) = tokio::io::split(ours);
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let redraws = Arc::new(Mutex::new(0));
    let windows = Arc::new(Mutex::new(Vec::new()));
    let seen_windows = Arc::clone(&windows);
    let (seen_sizes, seen_redraws) = (Arc::clone(&sizes), Arc::clone(&redraws));
    let (done, ended) = tokio::sync::oneshot::channel::<()>();
    let program_value = Program {
        output: Box::pin(output),
        input: Box::pin(input),
        resize: Box::new(move |cols, rows| seen_sizes.lock().unwrap().push((cols, rows))),
        redraw: (kind == Kind::Apps)
            .then(|| -> Box<dyn FnMut() + Send> { Box::new(move || *seen_redraws.lock().unwrap() += 1) }),
        window: Some(Box::new(move |window| seen_windows.lock().unwrap().push(window))),
        hang_up: None,
        kill: None,
        ended: Box::pin(async move {
            let _ = ended.await;
            Ended { status: 0, note: None }
        }),
    };
    let spec = Spec {
        id: "s1".to_string(),
        user: account("dev"),
        kind,
        profile: String::new(),
        title: "test".to_string(),
        cwd: String::new(),
        cols: 80,
        rows: 24,
        detached_for,
        replay,
        slot: None,
        on_end: None,
        held: false,
        agent: false,
        attend: None,
        origin: crate::term::Origin::default(),
        adopted: false,
        count_from: 0,
        prelude: Vec::new(),
    };
    let session = spawn(&registry, spec, program_value);
    (
        registry,
        session,
        Fake {
            program,
            sizes,
            redraws,
            windows,
            _done: done,
        },
    )
}

/// The next messages until the bytes hold `marker`: the text messages, and the bytes.
async fn read_until(attached: &mut Attached, marker: &str) -> (Vec<String>, Vec<u8>) {
    let mut texts = Vec::new();
    let mut bytes = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !String::from_utf8_lossy(&bytes).contains(marker) {
        match tokio::time::timeout_at(deadline, attached.out.recv()).await {
            Ok(Some(Out::Bytes(more))) => bytes.extend(more),
            Ok(Some(Out::Text(text))) => texts.push(text),
            Ok(Some(Out::Close(reason))) => panic!("closed: {reason}"),
            Ok(Some(Out::Watch(_))) => {}
            Ok(None) | Err(_) => panic!("no {marker:?} in {:?}", String::from_utf8_lossy(&bytes)),
        }
    }
    (texts, bytes)
}

#[tokio::test]
async fn a_client_that_comes_back_inside_the_ring_gets_nothing_twice() {
    let (_registry, session, mut fake) = session(Kind::Command, 4096, Duration::from_secs(60));
    fake.program.write_all(b"before\n").await.unwrap();
    let mut first = session.attach(None, 100, 30).await.unwrap();
    let (texts, bytes) = read_until(&mut first, "before").await;
    assert!(texts[0].contains(r#""reset":true"#), "{texts:?}");
    assert!(String::from_utf8_lossy(&bytes).ends_with("before\n"));
    fake.program.write_all(b"more\n").await.unwrap();
    read_until(&mut first, "more").await;
    session.detach(first.client).await;
    fake.program.write_all(b"while away\n").await.unwrap();
    // drawn: "before\n" and "more\n", 12 bytes
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut back = session.attach(Some(12), 100, 30).await.unwrap();
    let (texts, bytes) = read_until(&mut back, "while away").await;
    assert!(
        texts[0].contains(r#""reset":false"#) && texts[0].contains(r#""from":12"#),
        "{texts:?}"
    );
    assert_eq!(bytes, b"while away\n");
    // the client's input reaches the program
    assert!(session.write(&session.user_id, b"ls\r".to_vec()).await);
    let mut typed = [0u8; 3];
    fake.program.read_exact(&mut typed).await.unwrap();
    assert_eq!(&typed, b"ls\r");
    assert_eq!(fake.sizes.lock().unwrap().last(), Some(&(100, 30)));
}

#[tokio::test]
async fn a_second_attach_takes_the_session_and_an_apps_session_draws_again() {
    let (_registry, session, fake) = session(Kind::Apps, 0, Duration::from_secs(60));
    let mut first = session.attach(None, 80, 24).await.unwrap();
    let mut second = session.attach(None, 90, 30).await.unwrap();
    let mut closed = None;
    while let Some(out) = first.out.recv().await {
        if let Out::Close(reason) = out {
            closed = Some(reason);
            break;
        }
    }
    assert_eq!(closed.as_deref(), Some("opened elsewhere"));
    assert!(matches!(second.out.recv().await, Some(Out::Text(text)) if text.contains(r#""type":"attached""#)));
    assert_eq!(
        *fake.redraws.lock().unwrap(),
        2,
        "each attach asks an apps session to draw again"
    );
    assert!(session.info().attached);
}

/// A session, and the `apps` in it, knows whether its user can see it: with no window they are not at the record it shows.
#[tokio::test]
async fn a_session_is_told_whether_its_user_sees_it() {
    let (_registry, session, fake) = session(Kind::Command, 1 << 16, Duration::from_secs(60));
    // what it was told until it was told `last`
    let told = |last: Window| {
        let told = Arc::clone(&fake.windows);
        async move {
            for _ in 0..500 {
                if told.lock().unwrap().last() == Some(&last) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            std::mem::take(&mut *told.lock().unwrap())
        }
    };
    let first = session.attach(None, 80, 24).await.unwrap();
    session.view(first.client, false).await;
    assert!(told(Window::Hidden).await.ends_with(&[Window::Shown, Window::Hidden]));
    session.view(first.client, true).await;
    session.detach(first.client).await;
    assert_eq!(told(Window::Gone).await, [Window::Shown, Window::Gone]);
    // someone the session is shared with who only watches is not its user
    session.share(&account("bob"), false);
    let _bob = session.attach_as(None, 80, 24, joining("bob", true)).await.unwrap();
    let _again = session.attach(None, 80, 24).await.unwrap();
    assert_eq!(told(Window::Shown).await, [Window::Shown]);
}

#[tokio::test]
async fn a_client_far_behind_stops_the_output_until_it_acknowledges() {
    let (_registry, session, mut fake) = session(Kind::Command, 4 << 20, Duration::from_secs(60));
    let mut client = session.attach(None, 80, 24).await.unwrap();
    let writer = tokio::spawn(async move {
        let chunk = vec![b'x'; 64 * 1024];
        for _ in 0..32 {
            fake.program.write_all(&chunk).await.unwrap();
        }
        fake
    });
    let mut received = 0_u64;
    let quiet = Duration::from_millis(300);
    while let Ok(Some(out)) = tokio::time::timeout(quiet, client.out.recv()).await {
        if let Out::Bytes(bytes) = out {
            received += bytes.len() as u64;
        }
    }
    assert!(
        received > HIGH_WATER && received < 2 * HIGH_WATER,
        "paused near the high water: {received}"
    );
    session.ack(client.client, received).await;
    while received < 32 * 64 * 1024 {
        match tokio::time::timeout(Duration::from_secs(5), client.out.recv()).await {
            Ok(Some(Out::Bytes(bytes))) => {
                received += bytes.len() as u64;
                session.ack(client.client, received).await;
            }
            Ok(Some(_)) => {}
            other => panic!("the output stopped at {received}: {:?}", other.map(|out| out.is_some())),
        }
    }
    drop(writer.await.unwrap());
}

#[tokio::test]
async fn a_session_with_no_window_for_its_time_ends_and_leaves_the_registry() {
    let (registry, session, mut fake) = session(Kind::Apps, 0, Duration::from_millis(100));
    assert!(registry.find("s1", "dev").is_some());
    assert!(registry.find("s1", "other").is_none(), "another user's id is not there");
    // the program sees its input close, as a socket closing would end it
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), fake.program.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    drop(fake);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while registry.find("s1", "dev").is_some() {
        assert!(tokio::time::Instant::now() < deadline, "still listed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(session.info().ended.unwrap().1.contains("with no window"));
}

#[cfg(feature = "devtools")]
#[tokio::test]
async fn the_screen_reads_as_text_after_output_a_resize_and_the_alternate_screen() {
    use crate::term::screen::Scope;
    let (_registry, session, mut fake) = session(Kind::Command, 4096, Duration::from_secs(60));
    fake.program.write_all(b"one\r\ntwo\r\n$ ").await.unwrap();
    // made on this first read, from what a new window would be sent
    let mut read = None;
    for _ in 0..50 {
        read = session.screen(Scope::Last(3), false).await;
        if read
            .as_ref()
            .is_some_and(|read| read.lines.last().is_some_and(|line| line == "$"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let read = read.unwrap();
    assert_eq!(read.lines, ["one", "two", "$"]);
    assert_eq!((read.cols, read.rows), (80, 24));
    assert!(!read.rebuilt, "the whole output, at one size");
    // fed from then on, and following the window's size
    let client = session.attach(None, 100, 30).await.unwrap();
    fake.program.write_all(b"\x1b[?1049h\x1b[Hfull").await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let read = session.screen(Scope::Visible, false).await.unwrap();
    assert_eq!((read.cols, read.rows), (100, 30));
    assert!(read.alternate);
    assert_eq!(read.lines[0], "full");
    session.detach(client.client).await;
    // an apps session keeps no ring, and no screen
    let (_registry, apps, _fake) = self::session(Kind::Apps, 0, Duration::from_secs(60));
    assert!(apps.screen(Scope::Visible, false).await.is_none());
}

/// An account whose username is not its id, which decides.
fn account(id: &str) -> Account {
    Account {
        id: id.to_string(),
        name: format!("{id}-name"),
        scope: None,
    }
}

fn joining(user_id: &str, observe: bool) -> Joining {
    Joining {
        observe,
        user: account(user_id),
        max_history: None,
    }
}

/// The next close of `attached`, passing over what comes before it.
async fn closed(attached: &mut Attached) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(deadline, attached.out.recv()).await {
            Ok(Some(Out::Close(reason))) => return reason,
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => panic!("never closed"),
        }
    }
}

#[tokio::test]
async fn viewers_watch_beside_the_writer_and_a_second_writer_makes_the_first_a_viewer() {
    let (_registry, session, mut fake) = session(Kind::Command, 1 << 20, Duration::from_secs(60));
    let mut writer = session.attach(None, 100, 30).await.unwrap();
    session.share(&account("bob"), false);
    let mut viewer = session.attach_as(None, 40, 10, joining("bob", true)).await.unwrap();
    assert!(viewer.viewer && !writer.viewer);
    fake.program.write_all(b"for both\n").await.unwrap();
    read_until(&mut writer, "for both").await;
    let (texts, _) = read_until(&mut viewer, "for both").await;
    assert!(
        texts[0].contains(r#""viewer":true"#) && texts[0].contains(r#""cols":100"#),
        "{texts:?}"
    );
    assert_eq!(session.info().viewers, ["bob-name"]);
    // a viewer's size is not the session's
    session.resize(viewer.client, 50, 20).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(fake.sizes.lock().unwrap().last(), Some(&(100, 30)));
    // the owner's second window types; the first watches on, told so, and still gets the output
    let mut second = session.attach(None, 90, 25).await.unwrap();
    let mut told = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !told {
        match tokio::time::timeout_at(deadline, writer.out.recv()).await {
            Ok(Some(Out::Watch(super::TAKEN))) => told = true,
            Ok(Some(Out::Close(reason))) => panic!("closed: {reason}"),
            Ok(Some(_)) => {}
            _ => panic!("not told"),
        }
    }
    fake.program.write_all(b"after\n").await.unwrap();
    read_until(&mut writer, "after").await;
    read_until(&mut second, "after").await;
    assert_eq!(session.info().viewers.len(), 2);
    assert!(session.info().attached);
}

#[tokio::test]
async fn a_viewer_far_behind_is_let_go_and_a_revoked_share_closes_its_windows() {
    let (_registry, session, mut fake) = session(Kind::Command, 4 << 20, Duration::from_secs(60));
    session.share(&account("bob"), false);
    let mut slow = session.attach_as(None, 80, 24, joining("bob", true)).await.unwrap();
    // it never acknowledges: past the high water it is let go, and the program is never held up for it
    let chunk = vec![b'x'; 64 * 1024];
    for _ in 0..12 {
        fake.program.write_all(&chunk).await.unwrap();
    }
    assert_eq!(closed(&mut slow).await, "behind");
    // one that joins now gets the whole replay, which is not held against it
    let mut late = session.attach_as(None, 80, 24, joining("bob", true)).await.unwrap();
    read_until(&mut late, "xxxx").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    fake.program.write_all(b"\nstill here\n").await.unwrap();
    read_until(&mut late, "still here").await;
    drop(late);
    let mut watching = session.attach_as(None, 80, 24, joining("bob", true)).await.unwrap();
    assert!(session.unshare("bob"));
    assert_eq!(closed(&mut watching).await, "the share was revoked");
    assert_eq!(session.share_of("bob"), None);
}

/// Shared again to watch only, the user's window that types watches from then on and its owner's types; what it still
/// sends is not the program's input. Shared to type again, the user types by joining again.
#[cfg(feature = "devtools")]
#[tokio::test]
async fn a_share_made_one_to_watch_holds_for_the_open_window() {
    let (_registry, session, mut fake) = session(Kind::Command, 1 << 20, Duration::from_secs(60));
    session.share(&account("bob"), true);
    let mut bobs = session.attach_as(None, 80, 24, joining("bob", false)).await.unwrap();
    assert!(!bobs.viewer);
    assert!(session.write("bob", b"one\r".to_vec()).await);
    assert_eq!(typed_to(&mut fake).await, "one\r");
    session.share(&account("bob"), false);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(deadline, bobs.out.recv()).await {
            Ok(Some(Out::Watch(why))) => break assert_eq!(why, super::LOWERED),
            Ok(Some(_)) => {}
            _ => panic!("not told"),
        }
    }
    assert!(session.write("bob", b"two\r".to_vec()).await);
    assert!(session.write(&session.user_id, b"three\r".to_vec()).await);
    assert_eq!(typed_to(&mut fake).await, "three\r");
    fake.program.write_all(b"still shown\n").await.unwrap();
    read_until(&mut bobs, "still shown").await;
    // a window that asks to type on a share to watch watches, and one with no share has no session
    assert!(
        session
            .attach_as(None, 80, 24, joining("bob", false))
            .await
            .unwrap()
            .viewer
    );
    assert!(session.attach_as(None, 80, 24, joining("carol", true)).await.is_none());
    session.share(&account("bob"), true);
    assert!(
        !session
            .attach_as(None, 80, 24, joining("bob", false))
            .await
            .unwrap()
            .viewer
    );
}

/// A session, its shares and a ticket are an account's, by its id: a username given to another account brings none.
#[tokio::test]
async fn a_session_and_its_shares_are_an_accounts_whatever_its_username() {
    let (registry, session, _fake) = session(Kind::Command, 4096, Duration::from_secs(60));
    session.share(&account("bob"), true);
    let renamed = |id: &str, name: &str| Joining {
        observe: false,
        user: Account {
            id: id.to_string(),
            name: name.to_string(),
            scope: None,
        },
        max_history: None,
    };
    for (id, of, may_type) in [
        ("dev", 1, true),
        ("bob", 0, true),
        ("dev-name", 0, false),
        ("bob-name", 0, false),
    ] {
        assert_eq!(registry.find("s1", id).is_some(), of == 1, "{id}");
        assert_eq!(registry.list(id).len(), of, "{id}");
        assert_eq!(registry.find_for("s1", id).is_some(), may_type, "{id}");
        assert_eq!(session.may_type(id), may_type, "{id}");
    }
    assert_eq!(registry.shared_with("bob").len(), 1);
    assert!(registry.shared_with("bob-name").is_empty());
    // the owner under another username is its owner; another account under the owner's is nobody to it
    assert!(session
        .attach_as(None, 80, 24, renamed("dev", "dev-new"))
        .await
        .is_some());
    assert!(session
        .attach_as(None, 80, 24, renamed("new", "dev-name"))
        .await
        .is_none());
    let ticket = registry.ticket("dev").unwrap();
    assert!(registry.ticket_holds(&ticket, "dev", 60_000));
    assert!(!registry.ticket_holds(&ticket, "dev-name", 60_000));
    // a session whose user is not known is nobody's
    assert!(!session.is_of("") && registry.list("").is_empty());
}

#[tokio::test]
async fn another_users_viewer_keeps_no_session_alive() {
    let (registry, session, mut fake) = session(Kind::Command, 4096, Duration::from_millis(150));
    session.share(&account("bob"), false);
    let _viewer = session.attach_as(None, 80, 24, joining("bob", true)).await.unwrap();
    // the detach timeout closes the program's input, as with no window at all
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), fake.program.read_to_end(&mut rest))
        .await
        .expect("the input closed with only another user watching")
        .unwrap();
    drop(fake);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while session.info().ended.is_none() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "still running with only another user watching"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = registry;
    // an apps session has nothing to watch
    let (_registry, apps, _fake) = self::session(Kind::Apps, 0, Duration::from_secs(60));
    assert!(apps.attach_as(None, 80, 24, joining("dev", true)).await.is_none());
}

/// What the program is sent, up to its Enter.
#[cfg(feature = "devtools")]
async fn typed_to(fake: &mut Fake) -> String {
    let mut typed = Vec::new();
    while !typed.contains(&b'\r') {
        let mut buf = [0u8; 64];
        let read = tokio::time::timeout(Duration::from_secs(5), fake.program.read(&mut buf))
            .await
            .expect("the input reached the program")
            .unwrap();
        typed.extend_from_slice(&buf[..read]);
    }
    String::from_utf8(typed).unwrap()
}

/// `output` written, once the session has taken it.
#[cfg(feature = "devtools")]
async fn writes(session: &super::Session, fake: &mut Fake, output: &str) {
    let count = session.marks(|marks| marks.count()) + output.len() as u64;
    fake.program.write_all(output.as_bytes()).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while session.marks(|marks| marks.count()) < count {
        assert!(tokio::time::Instant::now() < deadline, "{output:?} was not read");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// One look of `watch`.
#[cfg(feature = "devtools")]
async fn looks(
    session: &super::Session,
    watch: &mut crate::term::drive::Watch,
    until: &crate::term::drive::Until,
) -> Option<&'static str> {
    let seen = watch.reading(session, until).read(session).await;
    watch.matched(session, until, seen)
}

/// An agent sends a quick command, then waits for the prompt: the command has ended and the shell prompted again before
/// the wait begins, so the wait counts the marks after the input, not only those after it began.
#[cfg(feature = "devtools")]
#[tokio::test]
async fn a_prompt_wait_counts_the_prompt_of_a_command_that_ended_before_it() {
    use crate::term::drive::{Until, Watch};
    let (_registry, session, mut fake) = session(Kind::Command, 4096, Duration::from_secs(60));
    let until = Until::parse(Vec::new(), "", true, None, false).unwrap();
    writes(&session, &mut fake, "\x1b]133;A\x07$ ").await;
    // at the prompt with no input since: a wait waits for the next one
    assert_eq!(looks(&session, &mut Watch::begin(&session, None), &until).await, None);
    session
        .send_keys("true".to_string(), vec!["Enter".to_string()])
        .await
        .unwrap();
    typed_to(&mut fake).await;
    writes(&session, &mut fake, "\x1b]133;C\x07\x1b]133;D;0\x07\x1b]133;A\x07$ ").await;
    // the wait begins now, after the command's prompt
    assert_eq!(
        looks(&session, &mut Watch::begin(&session, None), &until).await,
        Some("prompt")
    );
}

/// Two commands with the same end marker: the second's wait is not ended by the first's, still on the screen, nor by
/// the echo of its own line, and a later slice of the wait sees what came between.
#[cfg(feature = "devtools")]
#[tokio::test]
async fn a_pattern_wait_matches_only_what_came_after_the_last_send() {
    use crate::term::drive::{Until, Watch};
    let (_registry, session, mut fake) = session(Kind::Command, 4096, Duration::from_secs(60));
    let until = Until::parse(Vec::new(), "== EXIT", false, None, false).unwrap();
    writes(&session, &mut fake, "\x1b]133;A\x07$ ").await;
    let prompted = Until::parse(Vec::new(), "\\$\\s*$", false, None, false).unwrap();
    // nothing was sent yet: what is on the screen counts
    assert_eq!(
        looks(&session, &mut Watch::begin(&session, None), &prompted).await,
        Some("pattern")
    );
    let line = "make; echo == EXIT 0";
    for round in 0..2 {
        session
            .send_keys(line.to_string(), vec!["Enter".to_string()])
            .await
            .unwrap();
        assert_eq!(typed_to(&mut fake).await, format!("{line}\r"));
        let mut watch = Watch::begin(&session, None);
        assert_eq!(
            looks(&session, &mut watch, &until).await,
            None,
            "round {round}: the marker before it"
        );
        writes(&session, &mut fake, &format!("{line}\r\n")).await;
        assert_eq!(
            looks(&session, &mut watch, &until).await,
            None,
            "round {round}: its echo"
        );
        writes(&session, &mut fake, "\x1b]133;C\x07built\r\n").await;
        assert_eq!(looks(&session, &mut watch, &until).await, None);
        // a caller that waits in slices goes on from where it began
        let mut next = Watch::begin(&session, Some(watch.from()));
        writes(&session, &mut fake, "== EXIT 0\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ").await;
        assert_eq!(looks(&session, &mut watch, &until).await, Some("pattern"));
        assert_eq!(looks(&session, &mut next, &until).await, Some("pattern"));
    }
}

/// A wait for a status just after a send does not end on the one the command before left.
#[cfg(feature = "devtools")]
#[tokio::test]
async fn a_status_wait_takes_only_a_status_said_after_the_last_send() {
    use crate::term::drive::{Until, Watch};
    let (_registry, session, mut fake) = session(Kind::Command, 4096, Duration::from_secs(60));
    let done = Until::parse(vec!["done".to_string()], "", false, None, false).unwrap();
    let ran = "\x1b]133;C\x07\x1b]133;D;0\x07\x1b]133;A\x07$ ";
    writes(&session, &mut fake, ran).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    // nothing was sent: the status it has is the answer
    while looks(&session, &mut Watch::begin(&session, None), &done).await != Some("status") {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    session
        .send_keys("make".to_string(), vec!["Enter".to_string()])
        .await
        .unwrap();
    let mut watch = Watch::begin(&session, None);
    assert_eq!(looks(&session, &mut watch, &done).await, None, "the last command's");
    // another program's input takes nothing from this wait's
    session
        .send_keys(String::new(), vec!["Enter".to_string()])
        .await
        .unwrap();
    let echo = Until::parse(Vec::new(), "make", false, None, false).unwrap();
    let mut next = Watch::begin(&session, Some(watch.from()));
    writes(&session, &mut fake, "make\r\n").await;
    assert_eq!(looks(&session, &mut next, &echo).await, None, "its line's echo");
    writes(&session, &mut fake, ran).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while looks(&session, &mut watch, &done).await != Some("status") {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A server that started again knows of no send: a wait given its count looks only at what came after it, and not at the
/// echo of the line typed there.
#[cfg(feature = "devtools")]
#[tokio::test]
async fn a_wait_given_its_count_looks_from_there_though_the_send_is_not_known() {
    use crate::term::drive::{Until, Watch};
    let (_registry, session, mut fake) = session(Kind::Command, 4096, Duration::from_secs(60));
    let until = Until::parse(Vec::new(), "== EXIT", false, None, false).unwrap();
    writes(&session, &mut fake, "== EXIT 1\r\n\x1b]133;A\x07$ ").await;
    let from = session.marks(|marks| marks.count());
    writes(&session, &mut fake, "make; echo == EXIT\r\n\x1b]133;C\x07building\r\n").await;
    let mut watch = Watch::begin(&session, Some(from));
    assert_eq!(looks(&session, &mut watch, &until).await, None);
    writes(&session, &mut fake, "== EXIT 0\r\n").await;
    assert_eq!(looks(&session, &mut watch, &until).await, Some("pattern"));
}

/// A run's line is typed only at the prompt, and what it wrote is read from its marks.
#[cfg(feature = "devtools")]
#[tokio::test]
async fn a_line_for_the_prompt_is_not_typed_into_a_running_command() {
    let (_registry, session, mut fake) = session(Kind::Command, 4096, Duration::from_secs(60));
    assert!(session.send_line("ls".to_string()).await.is_err(), "no prompt yet");
    writes(&session, &mut fake, "\x1b]133;A\x07$ ").await;
    let from = session.send_line("ls".to_string()).await.unwrap();
    assert!(
        session.send_line("pwd".to_string()).await.is_err(),
        "its end is not seen yet"
    );
    assert_eq!(typed_to(&mut fake).await, "ls\r");
    writes(&session, &mut fake, "ls\r\n\x1b]133;C\x07a b\r\n").await;
    assert!(
        session.send_line("pwd".to_string()).await.is_err(),
        "a command is running"
    );
    writes(&session, &mut fake, "\x1b]133;D;0\x07\x1b]133;A\x07$ ").await;
    let (start, end) = session.marks(|marks| {
        (
            marks.first('C', from).unwrap().count,
            marks.first('D', from).unwrap().count,
        )
    });
    let span = session.span(start, Some(end)).await.unwrap();
    assert_eq!(span.bytes, b"a b\r\n\x1b]133;D;0\x07");
    assert!(session.send_line("pwd".to_string()).await.is_ok());
}
