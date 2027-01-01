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
//! What Assist watches while it talks in a call (docs/ai/Assist.md, "Watching a call"): the shared screen while there is one,
//! else the camera of whoever speaks, about a picture a second in all.
//!
//! - The server says whether a host lets it watch, and the legs it may be shown pictures of ([`permit`]): those of people who
//!   did not refuse. No other leg is asked, and a picture of any other is dropped.
//! - Pictures are wanted only while a live conversation is open ([`began`] to [`ended`]).
//! - One page at a time is asked for them (the rtc frame `assistWatch`, `from`), and told when it is not any more (`rest`).
//! - A picture ([`picture`]) goes to the agent's worker and is kept nowhere. Whatever takes it may be the page of the one who is
//!   shown, as now, or later a decoder on this node: it names its leg and what it shows, and is held to the same choice.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::Command;

/// The largest picture taken, a JPEG's bytes: with its base64 it is within the largest frame of a page.
pub(crate) const MOST_BYTES: usize = 90_000;
/// The least time between two pictures. A page sends one a second.
const LEAST: Duration = Duration::from_millis(450);

/// What a leg is watched by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    Screen,
    Camera,
}

impl What {
    fn name(self) -> &'static str {
        match self {
            What::Screen => "screen",
            What::Camera => "camera",
        }
    }
}

/// One call's watching.
#[derive(Debug, Default)]
struct Watch {
    /// The legs that may be watched; `None` while no host lets Assist watch.
    legs: Option<HashSet<String>>,
    /// The agent's leg while it talks with someone.
    agent: Option<String>,
    screen: Option<String>,
    speaker: Option<String>,
    asked: Option<(String, What)>,
    last: Option<Instant>,
}

impl Watch {
    /// Whom to watch now. A share that may not be watched is not made up for by a camera.
    fn chosen(&self) -> Option<(String, What)> {
        let legs = self.legs.as_ref()?;
        self.agent.as_ref()?;
        let (leg, what) = match (&self.screen, &self.speaker) {
            (Some(leg), _) => (leg, What::Screen),
            (None, Some(leg)) => (leg, What::Camera),
            (None, None) => return None,
        };
        legs.contains(leg).then(|| (leg.clone(), what))
    }

    fn is_on(&self) -> bool {
        self.legs.as_ref().is_some_and(|legs| match &self.screen {
            Some(leg) => legs.contains(leg),
            None => !legs.is_empty(),
        })
    }

    /// The frames that make what is asked for what is chosen.
    fn settle(&mut self) -> Vec<Json> {
        let chosen = self.chosen();
        if chosen == self.asked {
            return Vec::new();
        }
        let before = std::mem::replace(&mut self.asked, chosen.clone());
        let rest = before
            .filter(|(leg, _)| chosen.as_ref().is_none_or(|(next, _)| next != leg))
            .map(|(leg, _)| json!({"rtc": "assistWatch", "action": "rest", "leg": leg}));
        let from =
            chosen.map(|(leg, what)| json!({"rtc": "assistWatch", "action": "from", "leg": leg, "what": what.name()}));
        rest.into_iter().chain(from).collect()
    }

    /// Whether a picture of `leg` is taken at `now`: for the agent's leg.
    fn takes(&mut self, leg: &str, what: &str, now: Instant) -> Option<String> {
        let is_asked = self
            .asked
            .as_ref()
            .is_some_and(|(asked, kind)| asked == leg && kind.name() == what);
        if !is_asked || self.last.is_some_and(|last| now.duration_since(last) < LEAST) {
            return None;
        }
        self.last = Some(now);
        self.agent.clone()
    }
}

fn watches() -> &'static Mutex<HashMap<String, Watch>> {
    static WATCHES: OnceLock<Mutex<HashMap<String, Watch>>> = OnceLock::new();
    WATCHES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Changes the watching of `room` and asks the pages accordingly.
fn change(room: &str, change: impl FnOnce(&mut Watch)) {
    let mut table = lock(watches());
    let watch = table.entry(room.to_string()).or_default();
    change(watch);
    // the table stays locked while they are sent, so that two changes ask in their order
    for frame in watch.settle() {
        if let Err(code) = super::command(Command::ToRoom {
            room: room.to_string(),
            frame,
        }) {
            tracing::debug!("call {room}: a page was not asked for pictures: {code}");
        }
    }
}

/// The legs Assist may watch in `room`, `None` when it may not watch there.
pub(crate) fn permit(room: &str, legs: Option<Vec<String>>) {
    change(room, |watch| watch.legs = legs.map(HashSet::from_iter));
}

/// Whether a conversation that opens now in `room` is given pictures: of the shared screen, or with none, of a camera.
pub(crate) fn is_on(room: &str) -> bool {
    lock(watches()).get(room).is_some_and(Watch::is_on)
}

/// The leg whose screen is on the stage of `room`.
pub(crate) fn screen(room: &str, leg: Option<&str>) {
    change(room, |watch| watch.screen = leg.map(str::to_string));
}

/// Who speaks in `room` now. The agent's own voice leaves it at the one before.
pub(crate) fn speaker(room: &str, leg: &str) {
    change(room, |watch| {
        if watch.agent.as_deref() != Some(leg) {
            watch.speaker = Some(leg.to_string());
        }
    });
}

/// The agent of leg `agent` talks with `person` from now on, who speaks.
pub(crate) fn began(room: &str, agent: &str, person: &str) {
    change(room, |watch| {
        watch.agent = Some(agent.to_string());
        watch.speaker = Some(person.to_string());
    });
}

/// Agent `agent` talks with nobody any more.
pub(crate) fn ended(room: &str, agent: &str) {
    change(room, |watch| {
        if watch.agent.as_deref() == Some(agent) {
            watch.agent = None;
        }
    });
}

/// The call is over.
pub(crate) fn closed(room: &str) {
    lock(watches()).remove(room);
}

/// A picture of `leg`, `what` it shows and its JPEG: whether it was wanted and went to the agent.
pub(crate) fn picture(room: &str, leg: &str, what: &str, jpeg: Vec<u8>) -> bool {
    if jpeg.len() > MOST_BYTES || !jpeg.starts_with(&[0xff, 0xd8, 0xff]) {
        return false;
    }
    let agent = lock(watches())
        .get_mut(room)
        .and_then(|watch| watch.takes(leg, what, Instant::now()));
    agent.is_some_and(|agent| super::agent::see(room, &agent, jpeg).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch(legs: &[&str]) -> Watch {
        Watch {
            legs: Some(legs.iter().map(ToString::to_string).collect()),
            agent: Some("agent".to_string()),
            speaker: Some("ann".to_string()),
            ..Watch::default()
        }
    }

    fn told(watch: &mut Watch) -> Vec<String> {
        let frames = watch.settle();
        let word = |frame: &Json, name: &str| frame[name].as_str().unwrap_or_default().to_string();
        let line = |frame| {
            format!(
                "{} {} {}",
                word(frame, "action"),
                word(frame, "leg"),
                word(frame, "what")
            )
        };
        frames.iter().map(|frame| line(frame).trim().to_string()).collect()
    }

    #[test]
    fn the_shared_screen_is_watched_and_else_who_speaks() {
        let mut watch = watch(&["ann", "bob"]);
        assert_eq!(told(&mut watch), ["from ann camera"]);
        assert!(told(&mut watch).is_empty(), "asked once");
        watch.speaker = Some("bob".to_string());
        assert_eq!(told(&mut watch), ["rest ann", "from bob camera"]);
        watch.screen = Some("bob".to_string());
        assert_eq!(told(&mut watch), ["from bob screen"]);
        watch.screen = None;
        watch.agent = None;
        assert_eq!(told(&mut watch), ["rest bob"], "nobody talks with it");
    }

    #[test]
    fn one_who_refused_is_not_asked_and_a_picture_of_theirs_is_not_taken() {
        let mut watch = watch(&["bob"]);
        assert!(told(&mut watch).is_empty(), "ann refused");
        assert!(watch.is_on() && !Watch::default().is_on());
        let now = Instant::now();
        assert_eq!(watch.takes("ann", "camera", now), None);
        watch.speaker = Some("bob".to_string());
        told(&mut watch);
        // her screen is not made up for by a camera
        watch.screen = Some("ann".to_string());
        assert!(!watch.is_on(), "so the voice is not told that it is shown the screen");
        assert_eq!(told(&mut watch), ["rest bob"]);
        assert_eq!(watch.takes("bob", "camera", now), None, "no longer asked");
        watch.screen = None;
        watch.legs = None;
        assert!(told(&mut watch).is_empty(), "no host lets it");
    }

    #[test]
    fn pictures_come_no_faster_than_they_are_asked_for() {
        let mut watch = watch(&["ann"]);
        told(&mut watch);
        let now = Instant::now();
        assert_eq!(watch.takes("ann", "camera", now).as_deref(), Some("agent"));
        assert_eq!(watch.takes("ann", "camera", now + Duration::from_millis(100)), None);
        assert_eq!(
            watch.takes("ann", "screen", now + Duration::from_secs(1)),
            None,
            "not what was asked"
        );
        assert!(watch.takes("ann", "camera", now + Duration::from_secs(1)).is_some());
        assert!(!picture("no such call", "ann", "camera", vec![0xff, 0xd8, 0xff]));
        assert!(!picture("no such call", "ann", "camera", b"GIF89a".to_vec()));
    }
}
