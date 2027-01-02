//! Ephemeral drawing over one screen share. Geometry is measured in fractions
//! of the captured picture so zooming or letterboxing cannot change its position.
use serde_json::{json, Value as Json};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_POINTS: usize = 512;
const MAX_STROKES: usize = 128;
/// The places one leg's pinned strokes take at most, so that others still find room: a pinned stroke does not fade. Those
/// who may clear the drawings, the hosts and the presenter, have no such share.
const MAX_PINNED_OF_LEG: usize = MAX_STROKES / 2;
const FADE: Duration = Duration::from_secs(5);
const LASER: Duration = Duration::from_millis(600);

#[derive(Default)]
pub(super) struct Ink {
    strokes: VecDeque<Stroke>,
}

/// A stroke on the share: when it came, its frame, and the leg that pinned it, if one did.
struct Stroke {
    at: Instant,
    frame: Json,
    pinned_by: Option<String>,
}

impl Stroke {
    fn is(&self, id: &str) -> bool {
        self.frame["stroke"]["id"] == id
    }
}

fn id(value: &Json) -> Option<&str> {
    value.as_str().filter(|s| {
        !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

/// Whether `leg` may draw on the stage's share, or ask for its snapshot: the presenter always, and the others as the
/// stage's ink mode lets them (hosts, or everyone).
pub(super) fn may_draw(stage: &Json, host: bool, leg: &str) -> bool {
    let mode = stage["inkMode"].as_str().unwrap_or("off");
    stage["callLegId"] == leg || mode == "everyone" || (mode == "hosts" && host)
}

impl Ink {
    fn prune(&mut self, now: Instant) {
        self.strokes.retain(|Stroke { at, frame, .. }| {
            let stroke = &frame["stroke"];
            stroke["pinned"] == true
                || now.saturating_duration_since(*at) < if stroke["kind"] == "laser" { LASER } else { FADE }
        });
    }

    pub(super) fn visible(&mut self, now: Instant) -> Vec<Json> {
        self.prune(now);
        self.strokes
            .iter()
            .map(|Stroke { at, frame, .. }| {
                let mut frame = frame.clone();
                frame["ageMs"] = json!(now.saturating_duration_since(*at).as_millis() as u64);
                frame
            })
            .collect()
    }

    /// Whether `leg` may pin the stroke `id`, with those it pinned already.
    fn may_pin(&self, leg: &str, id: &str) -> bool {
        let others = self.strokes.iter().filter(|stroke| !stroke.is(id));
        others.filter(|stroke| stroke.pinned_by.as_deref() == Some(leg)).count() < MAX_PINNED_OF_LEG
    }

    /// accept only the dimensions and styles drawn by the application; never
    /// relay a client's markup, sender, or call address.
    pub(super) fn apply(
        &mut self,
        now: Instant,
        stage: &Json,
        host: bool,
        leg: &str,
        frame: &Json,
    ) -> Result<Json, &'static str> {
        self.prune(now);
        let owner = stage["callLegId"] == leg;
        let action = frame["action"].as_str().unwrap_or("");
        if stage["kind"] != "screen" {
            return Err("stageRequired");
        }
        if action == "clear" {
            if !host && !owner {
                return Err("notAllowed");
            }
            self.strokes.clear();
            return Ok(json!({"rtc":"ink","action":"clear","from":leg}));
        }
        if !may_draw(stage, host, leg) {
            return Err("notAllowed");
        }
        if action == "pin" {
            let target = id(&frame["strokeId"]).ok_or("badRequest")?;
            let has_room = host || owner || self.may_pin(leg, target);
            let prior = self
                .strokes
                .iter_mut()
                .find(|prior| prior.is(target))
                .ok_or("strokeExpired")?;
            if prior.frame["stroke"]["kind"] == "laser" {
                return Err("badRequest");
            }
            if prior.pinned_by.is_none() {
                if !has_room {
                    return Err("tooManyStrokes");
                }
                prior.frame["stroke"]["pinned"] = json!(true);
                prior.pinned_by = Some(leg.to_string());
            }
            return Ok(json!({"rtc":"ink","action":"pin","strokeId":target,"from":leg}));
        }
        if action != "stroke" {
            return Err("badRequest");
        }
        let s = &frame["stroke"];
        let stroke_id = id(&s["id"]).ok_or("badRequest")?;
        let kind = s["kind"]
            .as_str()
            .filter(|k| matches!(*k, "laser" | "path"))
            .ok_or("badRequest")?;
        let tool = s["tool"]
            .as_str()
            .filter(|t| matches!(*t, "draw" | "line" | "rectangle" | "ellipse"))
            .ok_or("badRequest")?;
        let color = s["color"]
            .as_str()
            .filter(|c| c.len() == 7 && c.starts_with('#') && c.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))
            .ok_or("badRequest")?;
        let width = s["width"]
            .as_f64()
            .filter(|n| *n > 0. && *n <= 0.1)
            .ok_or("badRequest")?;
        let points = s["points"]
            .as_array()
            .filter(|p| !p.is_empty() && p.len() <= MAX_POINTS)
            .ok_or("badRequest")?;
        if !points.iter().all(|p| {
            p.as_array().is_some_and(|pair| {
                pair.len() == 2
                    && pair
                        .iter()
                        .all(|v| v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)))
            })
        }) {
            return Err("badRequest");
        }
        let pinned = kind != "laser" && s["pinned"] == true;
        let event = json!({"rtc":"ink","action":"stroke","from":leg,"stroke":{
            "id":stroke_id,"kind":kind,"tool":tool,"color":color,"width":width,"points":points,"pinned":pinned}});
        let prior = self.strokes.iter().position(|prior| prior.is(stroke_id));
        if prior.is_some_and(|index| self.strokes[index].frame["from"] != leg) {
            return Err("notAllowed");
        }
        if pinned && !host && !owner && !self.may_pin(leg, stroke_id) {
            return Err("tooManyStrokes");
        }
        if let Some(index) = prior {
            self.strokes.remove(index);
        }
        if self.strokes.len() >= MAX_STROKES {
            return Err("tooManyStrokes");
        }
        self.strokes.push_back(Stroke {
            at: now,
            frame: event.clone(),
            pinned_by: pinned.then(|| leg.to_string()),
        });
        Ok(event)
    }
}

#[test]
fn geometry_permissions_and_lifetime_apply_before_broadcast() {
    let now = Instant::now();
    let mut ink = Ink::default();
    let stage = json!({"kind":"screen","callLegId":"owner","inkMode":"hosts"});
    let mut request = json!({"action":"stroke","from":"owner","stroke":{"id":"one","kind":"path","color":"#112233","width":0.006,"points":[[0.2,0.3]],"tool":"draw"}});
    assert_eq!(ink.apply(now, &stage, false, "viewer", &request), Err("notAllowed"));
    // the presenter draws on their own share whatever the mode
    let off = json!({"kind":"screen","callLegId":"owner","inkMode":"off"});
    let mut own = request.clone();
    own["stroke"]["id"] = json!("own");
    assert_eq!(ink.apply(now, &off, false, "owner", &own).unwrap()["from"], "owner");
    assert!(!may_draw(&off, true, "host") && may_draw(&stage, true, "host") && !may_draw(&stage, false, "viewer"));
    request["stroke"]["points"] = json!([[3, 0]]);
    assert_eq!(ink.apply(now, &stage, true, "host", &request), Err("badRequest"));
    request["stroke"]["points"] = json!([[0.5, 0.2]]);
    assert_eq!(ink.apply(now, &stage, true, "host", &request).unwrap()["from"], "host");
    assert!(ink.visible(now + FADE).is_empty());
    request["stroke"]["pinned"] = json!(true);
    ink.apply(now, &stage, true, "host", &request).unwrap();
    assert_eq!(ink.visible(now + FADE).len(), 1);
    ink.apply(now, &stage, false, "owner", &json!({"action":"clear"}))
        .unwrap();
    assert!(ink.visible(now).is_empty());
}

#[test]
fn one_leg_pins_its_share_and_others_still_draw() {
    let now = Instant::now();
    let mut ink = Ink::default();
    let stage = json!({"kind":"screen","callLegId":"owner","inkMode":"everyone"});
    let stroke = |id: &str, pinned: bool| json!({"action":"stroke","stroke":{"id":id,"kind":"path","color":"#112233","width":0.006,"points":[[0.2,0.3]],"tool":"draw","pinned":pinned}});
    let pin = |id: &str| json!({"action":"pin","strokeId":id});
    for n in 1..MAX_PINNED_OF_LEG {
        ink.apply(now, &stage, false, "a", &stroke(&format!("a{n}"), true))
            .unwrap();
    }
    // the last of its share, by a pin; one that goes on being drawn, or pinned again, is no other
    ink.apply(now, &stage, false, "a", &stroke("last", false)).unwrap();
    ink.apply(now, &stage, false, "a", &pin("last")).unwrap();
    ink.apply(now, &stage, false, "a", &pin("last")).unwrap();
    ink.apply(now, &stage, false, "a", &stroke("last", true)).unwrap();
    assert_eq!(
        ink.apply(now, &stage, false, "a", &stroke("more", true)),
        Err("tooManyStrokes")
    );
    // a stroke that fades still goes, and others pin
    ink.apply(now, &stage, false, "a", &stroke("fades", false)).unwrap();
    assert_eq!(ink.apply(now, &stage, false, "a", &pin("fades")), Err("tooManyStrokes"));
    ink.apply(now, &stage, false, "b", &stroke("b1", true)).unwrap();
    ink.apply(now, &stage, false, "b", &pin("fades")).unwrap();
}
