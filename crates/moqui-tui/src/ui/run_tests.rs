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

use super::*;
use crate::link::{FakeLink, LinkError, Pushes};

/// The client ends when its terminal is gone, though its loop reads it on and on; what ends by itself is what it came to.
#[test]
fn the_client_ends_with_its_terminal() {
    let (_open, never) = mpsc::channel::<()>();
    let began = Instant::now();
    let gone = until_gone(move || never.recv().is_ok(), || began.elapsed() > TERMINAL_CHECK * 2);
    assert_eq!(gone, None);
    assert_eq!(until_gone(|| 7, || false), Some(7));
    // the loop may see to it itself
    let ends = || std::thread::sleep(TERMINAL_CHECK + LAST_WORDS / 2);
    assert_eq!(until_gone(ends, || true), Some(()));
}

/// The first screen is asked for as a part of a tab that is watched, though the server has not answered on the channel yet.
#[test]
fn the_first_screen_is_watched() {
    struct Channel;
    impl Pushes for Channel {
        fn takes_frames(&self) -> bool {
            true
        }
    }
    struct Link(FakeLink);
    impl ScreenLink for Link {
        fn level(
            &self,
            path: &str,
            parameters: &std::collections::BTreeMap<String, String>,
        ) -> Result<crate::model::ScreenModel, LinkError> {
            self.0.level(path, parameters)
        }
        fn transition(
            &self,
            url: &str,
            method: &str,
            fields: &std::collections::BTreeMap<String, String>,
        ) -> Result<crate::link::TransitionOutcome, LinkError> {
            self.0.transition(url, method, fields)
        }
        fn options(
            &self,
            url: &str,
            parameters: &std::collections::BTreeMap<String, String>,
        ) -> Result<Vec<crate::model::Choice>, LinkError> {
            self.0.options(url, parameters)
        }
        fn subscribe(&self, _sink: PushSink) -> Option<Subscription> {
            Some(Box::new(Channel))
        }
    }
    let link = Arc::new(Link(FakeLink::from_json(&[]).unwrap()));
    let mut view = AppView::with_session(Session::start("/apps/Task"), Arc::clone(&link));
    let channel = open_channel(&mut view, &*link, Arc::new(|_| {}));
    assert!(channel.is_some());
    let requests = view.session_mut().take_requests();
    let level = requests
        .iter()
        .find(|request| request.purpose == crate::state::Purpose::Level);
    let header = &level.unwrap().tab.as_ref().unwrap().header;
    assert_eq!(header.split(';').nth(2), Some("t1"), "{header}");
}

/// SEC-CLI-84: a download with no name of its own takes its extension from the `Content-Type` only when that is a few
/// ASCII letters and digits, so a server's `\..\` (a separator on Windows) or any other character never reaches the
/// path; the server's own name keeps its safe characters as before.
#[test]
fn a_download_name_is_one_segment_whatever_the_content_type() {
    assert_eq!(download_name("", "text/csv; charset=utf-8"), "export.csv");
    assert_eq!(download_name("..", "application/pdf"), "export.pdf");
    let startup = r"x/\..\..\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\a.cmd";
    assert_eq!(download_name("", startup), "export.bin");
    assert_eq!(download_name("_._", r"a/..\b"), "export.bin");
    assert_eq!(
        download_name("", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        "export.bin"
    );
    assert_eq!(download_name("", "nothing"), "export.bin");
    assert_eq!(download_name(r"..\..\a.cmd", "text/plain"), ".._.._a.cmd");
    assert_eq!(download_name("Orders 2026.xlsx", ""), "Orders_2026.xlsx");
}
