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
//! What the service of a place answers for one person (`org.moqui.comms.ProviderInterfaces.socket#Room`): whether they may be
//! in it, how the others see them, where they may stand and what they see from there.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use moqui_lib::object::{to_plain_string, Value, ValueMap};
use serde_json::{json, Value as Json};

use super::{plain, FAR, WORDS};

/// The parts of an answer, more of which make it no answer.
pub(super) const ZONES: usize = 100;
const BOXES: usize = 100;
const RULES: usize = 50;
/// The letters of a zone's sound.
const SOUND: usize = 100;
/// The bytes of how somebody looks.
const FIGURE: usize = 1024;

/// How the others see somebody: what the service says of them, passed through, and whether they are away or busy.
#[derive(Debug, PartialEq)]
pub(super) struct Look {
    pub(super) figure: Json,
    pub(super) status: String,
    /// Their account is one from outside: everybody is told so, and never who they are but by [`Look::public_name`].
    pub(super) outside: bool,
    /// What everybody is told that one from outside is called, [`plain`]; empty for nothing, and for anybody else.
    pub(super) public_name: String,
}

/// How one sees those in a zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sees {
    Full,
    Veiled,
    Nothing,
}

#[derive(Debug, PartialEq)]
pub(super) struct Zone {
    pub(super) id: Arc<str>,
    boxes: Vec<[f64; 4]>,
    sees: Sees,
    /// Those in it may be told of them, who see nothing of it.
    seen: bool,
    pub(super) enters: bool,
    /// The zones with the same one are one space, whose people may hear each other.
    sound: Option<Arc<str>>,
}

/// What a word may do.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Rule {
    /// It is told to those who see the zone veiled too, with nobody named.
    pub(super) crosses: bool,
    pub(super) text: bool,
    /// The least time between two of one person.
    pub(super) every: Option<Duration>,
    /// It may not be said to one person.
    pub(super) undirected: bool,
}

#[derive(Debug, PartialEq)]
pub(super) struct Rights {
    pub(super) shown: bool,
    /// They are told of the others also when not shown themself (`sees`: `all`).
    pub(super) sees_unshown: bool,
    pub(super) look: Arc<Look>,
    bounds: [f64; 4],
    zones: Vec<Zone>,
    says: HashMap<String, Rule>,
    /// `says` is all they may say and all they are told, none of [`WORDS`] besides.
    says_only: bool,
    pub(super) user_ids: bool,
    /// They know everybody in this place already, as those in one call do: they are told who each is (`memberIds`).
    pub(super) member_ids: bool,
    /// Their account is one from outside: they are not told whether the others are away, busy or in a call, as the chat tells them
    /// of nobody, nor the name of one they may not write to, nor anybody's user id to write to.
    pub(super) outside: bool,
}

fn is_true(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Bool(true)))
}

fn text(map: &ValueMap, name: &str) -> String {
    map.get(name).map(to_plain_string).unwrap_or_default()
}

/// `[x0, z0, x1, z1]` in metres, the lesser first whichever was given so.
fn area(value: &Value) -> Option<[f64; 4]> {
    let Value::List(list) = value else { return None };
    let numbers: Vec<f64> = list
        .iter()
        .filter_map(|one| to_plain_string(one).parse::<f64>().ok())
        .filter(|number| number.abs() < FAR)
        .collect();
    let [x0, z0, x1, z1] = <[f64; 4]>::try_from(numbers).ok()?;
    (list.len() == 4).then(|| [x0.min(x1), z0.min(z1), x0.max(x1), z0.max(z1)])
}

fn holds(area: &[f64; 4], x: f64, z: f64) -> bool {
    (area[0]..=area[2]).contains(&x) && (area[1]..=area[3]).contains(&z)
}

impl Zone {
    fn of(value: &Value) -> Option<Self> {
        let Value::Map(map) = value else { return None };
        let Some(Value::List(boxes)) = map.get("boxes") else {
            return None;
        };
        let boxes: Vec<[f64; 4]> = boxes.iter().map(area).collect::<Option<_>>()?;
        let id = text(map, "id");
        (!id.is_empty() && id.len() <= 100 && boxes.len() <= BOXES).then(|| Self {
            id: Arc::from(id),
            boxes,
            sees: match text(map, "sees").as_str() {
                "full" => Sees::Full,
                "veiled" => Sees::Veiled,
                _ => Sees::Nothing,
            },
            seen: is_true(map.get("seen")),
            enters: is_true(map.get("enters")),
            sound: match map.get("sound") {
                Some(Value::String(sound)) if (1..=SOUND).contains(&sound.chars().count()) => Some(Arc::from(&**sound)),
                _ => None,
            },
        })
    }
}

impl Rights {
    /// The answer, none when it refuses. `is_outside`: its user's account is one from outside, which the service is not asked.
    ///
    /// # Errors
    ///
    /// What is wrong with an answer that says neither yes nor no in the form it is to have.
    pub(super) fn of(answer: &BTreeMap<String, Value>, is_outside: bool) -> Result<Option<Self>, String> {
        if !is_true(answer.get("admitted")) {
            return Ok(None);
        }
        let bounds = answer
            .get("bounds")
            .and_then(area)
            .ok_or("its bounds are not four numbers")?;
        let zones = match answer.get("zones") {
            Some(Value::List(zones)) if zones.len() <= ZONES => zones.iter().map(Zone::of).collect::<Option<Vec<_>>>(),
            _ => None,
        };
        let zones = zones.ok_or("its zones are not a list of {id, boxes, sees, enters}")?;
        let figure = match answer.get("figure") {
            Some(figure @ Value::Map(_)) => moqui_lib::json::to_json(figure),
            _ => json!({}),
        };
        if figure.to_string().len() > FIGURE {
            return Err(format!("its figure is longer than {FIGURE} bytes"));
        }
        let status = answer.get("status").map(to_plain_string).unwrap_or_default();
        let says = match answer.get("says") {
            Some(Value::Map(says)) if says.len() <= RULES => {
                says.iter().map(|(what, rule)| (what.clone(), Rule::of(rule))).collect()
            }
            Some(Value::Null) | None => HashMap::new(),
            Some(_) => return Err("its says is not a small map".to_string()),
        };
        let public_name = match answer.get("publicName") {
            Some(Value::String(name)) if is_outside => plain(name),
            _ => String::new(),
        };
        Ok(Some(Self {
            shown: is_true(answer.get("shown")),
            sees_unshown: answer.get("sees").map(to_plain_string).as_deref() == Some("all"),
            look: Arc::new(Look {
                figure,
                status: Some(status)
                    .filter(|status| matches!(status.as_str(), "away" | "busy" | "call"))
                    .unwrap_or_else(|| "available".to_string()),
                outside: is_outside,
                public_name,
            }),
            bounds,
            zones,
            says,
            says_only: is_true(answer.get("saysOnly")),
            user_ids: is_true(answer.get("userIds")) && !is_outside,
            member_ids: is_true(answer.get("memberIds")),
            outside: is_outside,
        }))
    }

    /// Whether a place in metres is within the bounds.
    pub(super) fn holds(&self, x: f64, z: f64) -> bool {
        holds(&self.bounds, x, z)
    }

    /// The zone a place is in: the first that has it, none outside the bounds.
    pub(super) fn zone_at(&self, x: f64, z: f64) -> Option<&Zone> {
        let mut zones = self.zones.iter().filter(|_| self.holds(x, z));
        zones.find(|zone| zone.boxes.iter().any(|area| holds(area, x, z)))
    }

    /// How they see those in the zone; nothing of one the answer does not name.
    pub(super) fn sees(&self, zone: &str) -> Sees {
        let zone = self.zones.iter().find(|one| *one.id == *zone);
        zone.map_or(Sees::Nothing, |zone| zone.sees)
    }

    /// The sound of a zone, where it counts for them: one they may enter and see in full.
    #[cfg_attr(not(feature = "rtc"), allow(dead_code))]
    pub(super) fn sound(&self, zone: &str) -> Option<Arc<str>> {
        let zone = self.zones.iter().find(|one| *one.id == *zone)?;
        zone.sound.clone().filter(|_| zone.enters && zone.sees == Sees::Full)
    }

    /// What a word may do that they say; none for one they may not say.
    pub(super) fn rule(&self, what: &str) -> Option<Rule> {
        let given = self.says.get(what).cloned();
        given.or_else(|| (!self.says_only && WORDS.contains(&what)).then(Rule::default))
    }

    /// Whether they are told a word of the others at all, and its text.
    pub(super) fn hears(&self, what: &str) -> (bool, bool) {
        if !self.says_only {
            return (true, true);
        }
        self.says.get(what).map_or((false, false), |rule| (true, rule.text))
    }

    /// The zones whose people may be told of them: those they see in full or veiled, and those that are `seen`.
    pub(super) fn seen(&self) -> Arc<[Arc<str>]> {
        let zones = self.zones.iter().filter(|zone| zone.sees != Sees::Nothing || zone.seen);
        zones.map(|zone| Arc::clone(&zone.id)).collect()
    }

    /// The ids of the zones they see so.
    pub(super) fn zones(&self, sees: Sees) -> Vec<&str> {
        let zones = self.zones.iter().filter(|zone| zone.sees == sees);
        zones.map(|zone| &*zone.id).collect()
    }
}

impl Rule {
    fn of(rule: &Value) -> Self {
        let Value::Map(rule) = rule else {
            return Self::default();
        };
        let seconds = rule.get("seconds").map(to_plain_string);
        let seconds = seconds.and_then(|seconds| seconds.parse::<f64>().ok());
        Self {
            crosses: is_true(rule.get("crosses")),
            text: is_true(rule.get("text")),
            undirected: matches!(rule.get("to"), Some(Value::Bool(false))),
            every: seconds
                .filter(|seconds| *seconds > 0.0)
                .map(|seconds| Duration::from_secs_f64(seconds.min(3600.0))),
        }
    }
}
