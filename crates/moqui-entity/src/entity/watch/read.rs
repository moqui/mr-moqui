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

//! The records a render reads. While a collector runs on the thread, each find notes the records it gave; what the
//! framework reads for itself (entity filters, authorization, a render within the render) is left out with [`pause`].

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use super::super::facade::EntityFacade;
use super::super::value::FieldMap;
use super::forms::Form;
use super::index::ByKey;
use super::news::Focus;
use super::ring::Mark;
use super::{Interest, Watches};

struct Reading {
    watches: Arc<Watches>,
    /// Whose page is made: what is read as another user, that one was not given.
    user: Option<String>,
    mark: Mark,
    /// Each record's entity, and whether the user was given it: by a find with their own authorization, or by the screen's script.
    records: ByKey<(u32, bool)>,
    focus: Vec<Focus>,
    forms: Vec<Form>,
    replica: bool,
    /// The most records noted, and the most of one find.
    most: usize,
    find_rows: usize,
    /// Writes are noted from before the first read on.
    _interest: Interest,
}

thread_local! {
    static READING: RefCell<Option<Reading>> = const { RefCell::new(None) };
    static ON: Cell<bool> = const { Cell::new(false) };
    /// See [`primary_only`].
    static PRIMARY: Cell<bool> = const { Cell::new(false) };
}

/// What a render read, to register as its watches ([`super::Watches::register`]).
#[derive(Debug)]
pub struct Seen {
    pub(super) records: Vec<(u64, u32)>,
    pub(super) focus: Vec<Focus>,
    pub(super) forms: Vec<Arc<Form>>,
    pub(super) mark: Mark,
    pub(super) replica: bool,
}

impl Seen {
    /// The records read, each once.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Each record's key and its entity's number.
    #[must_use]
    pub fn records(&self) -> &[(u64, u32)] {
        &self.records
    }

    #[must_use]
    pub fn focus(&self) -> &[Focus] {
        &self.focus
    }

    #[must_use]
    pub fn forms(&self) -> &[Arc<Form>] {
        &self.forms
    }

    #[must_use]
    pub fn with_forms(mut self, forms: Vec<Arc<Form>>) -> Self {
        self.forms = forms;
        self
    }
}

/// A collector on this thread, until it is finished or dropped.
#[must_use = "what is read is noted only while the reader lives"]
pub struct Reader {
    /// The collector it took the place of.
    before: Option<Reading>,
    was_on: bool,
    /// The collector is this thread's.
    _thread: std::marker::PhantomData<*const ()>,
}

/// Note what the finds of `facade` on this thread read from now on. None when the conf turns watching off.
pub fn start(facade: &EntityFacade) -> Option<Reader> {
    let watches = facade.watches();
    let settings = watches.settings();
    if !settings.enabled {
        return None;
    }
    let interest = watches.take_interest();
    let reading = Reading {
        watches: Arc::clone(watches),
        user: (crate::hooks::get().user_id)(),
        mark: watches.mark(),
        records: ByKey::default(),
        focus: Vec::new(),
        forms: Vec::new(),
        replica: false,
        most: settings.max_tab_records,
        find_rows: settings.max_find_rows,
        _interest: interest,
    };
    let before = READING.with(|slot| slot.borrow_mut().replace(reading));
    let was_on = ON.with(|on| on.replace(true));
    Some(Reader {
        before,
        was_on,
        _thread: std::marker::PhantomData,
    })
}

impl Reader {
    /// End the collector and answer what it noted.
    #[must_use]
    pub fn finish(self) -> Seen {
        let reading = READING.with(|slot| slot.borrow_mut().take());
        match reading {
            Some(mut reading) => Seen {
                focus: {
                    for focus in &mut reading.focus {
                        focus.read |= reading.records.get(&focus.key).is_some_and(|(_, own)| *own);
                    }
                    reading.focus
                },
                records: reading
                    .records
                    .into_iter()
                    .map(|(key, (entity, _))| (key, entity))
                    .collect(),
                // one whose fields nobody named is edited by its own user alone
                forms: reading
                    .forms
                    .into_iter()
                    .filter(|form| !form.fields.is_empty())
                    .map(Arc::new)
                    .collect(),
                mark: reading.mark,
                replica: reading.replica,
            },
            // cleared with the thread's other state: nothing is known, so nothing is watched
            None => Seen {
                records: Vec::new(),
                focus: Vec::new(),
                forms: Vec::new(),
                mark: Mark { number: 0, at: 0 },
                replica: false,
            },
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let before = self.before.take();
        READING.with(|slot| *slot.borrow_mut() = before);
        ON.with(|on| on.set(self.was_on));
    }
}

/// Reads on this thread are not noted while it lives.
#[must_use = "reads are left out only while the guard lives"]
pub struct Paused {
    was_on: bool,
    _thread: std::marker::PhantomData<*const ()>,
}

pub fn pause() -> Paused {
    Paused {
        was_on: ON.with(|on| on.replace(false)),
        _thread: std::marker::PhantomData,
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        ON.with(|on| on.set(self.was_on));
    }
}

/// Whether what is read on this thread is noted.
#[inline]
#[must_use]
pub fn on() -> bool {
    ON.with(Cell::get)
}

/// The rows of one find to note; 0 when none are.
pub(crate) fn find_rows() -> usize {
    if !on() {
        return 0;
    }
    READING.with(|slot| slot.borrow().as_ref().map_or(0, |reading| reading.find_rows))
}

/// Whether a find made now is held to the authorization of the user whose page is made: it is not disabled, and the find is
/// not made as another user or as none (`runAsLogin`, `runAsSystem`, `internalLoginUser`).
pub(crate) fn own() -> bool {
    let hooks = crate::hooks::get();
    if (hooks.authz_disabled)() {
        return false;
    }
    let user = (hooks.user_id)();
    READING.with(|slot| slot.borrow().as_ref().is_some_and(|reading| reading.user == user))
}

/// Note the records of `keys`, all of the entity with the number `entity`; `own`, when the user's own authorization gave them.
pub(crate) fn records(entity: u32, own: bool, keys: impl Iterator<Item = u64>) {
    READING.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(reading) = slot.as_mut() else {
            return;
        };
        for key in keys {
            if reading.records.len() >= reading.most {
                return;
            }
            reading.records.entry(key).or_insert((entity, false)).1 |= own;
        }
    });
}

/// Finds on this thread read no replica while it lives: for a read that is to show a change it was just told of.
#[must_use = "replicas are left out only while the guard lives"]
pub struct Primary {
    before: bool,
    _thread: std::marker::PhantomData<*const ()>,
}

pub fn primary_only() -> Primary {
    Primary {
        before: PRIMARY.with(|on| on.replace(true)),
        _thread: std::marker::PhantomData,
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        PRIMARY.with(|on| on.set(self.before));
    }
}

/// Whether [`primary_only`] holds on this thread.
pub(crate) fn reads_primary() -> bool {
    PRIMARY.with(Cell::get)
}

/// The rows of a find came from a replica, which may be behind.
pub(crate) fn from_replica() {
    if on() {
        READING.with(|slot| {
            if let Some(reading) = slot.borrow_mut().as_mut() {
                reading.replica = true;
            }
        });
    }
}

/// How a screen is about a record.
#[derive(Debug, Clone, Copy)]
pub struct About {
    /// Those who have it open may be shown.
    pub viewers: bool,
    /// The screen's script says that the user sees the record; else a find of the page is what shows it ([`Focus::read`]).
    pub read: bool,
}

/// Note the record of `entity_name` with the key values in `values`, whether or not a find read it; with `about`, as one
/// the screen is about. Without, and where that says so ([`About::read`]), the screen's script says that the user sees it. False
/// when nothing is noted on this thread, or the entity's records are not watched.
pub fn record(facade: &EntityFacade, entity_name: &str, values: &FieldMap, about: Option<About>) -> bool {
    if !on() {
        return false;
    }
    let Ok(Some(plan)) = super::super::cache::watch_plan(facade, entity_name) else {
        return false;
    };
    let Some(key) = plan.maker.key(values) else {
        return false;
    };
    let id = plan.maker.id_text(values);
    READING.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(reading) = slot.as_mut() else {
            return false;
        };
        // the records a screen is about are watched however many it read
        let given = about.is_none_or(|about| about.read);
        reading.records.entry(key).or_insert((plan.entity, false)).1 |= given;
        let Some(About { viewers, read }) = about else {
            return true;
        };
        let viewers = viewers && plan.full;
        match reading.focus.iter_mut().find(|focus| focus.key == key) {
            // one part of the screen that hides the viewers hides them for the whole
            Some(focus) => {
                focus.viewers = focus.viewers && viewers;
                focus.read |= read;
            }
            None => reading.focus.push(Focus {
                entity: reading.watches.name(plan.entity),
                id: Arc::from(id.as_str()),
                key,
                viewers,
                read,
            }),
        }
        true
    })
}

/// Whether the user of this render was given the record of `key`: by a find with their own authorization, or by the word of the
/// screen's script ([`record`]).
#[must_use]
pub fn was_given(key: u64) -> bool {
    READING.with(|slot| {
        let slot = slot.borrow();
        let records = slot.as_ref().map(|reading| &reading.records);
        records.is_some_and(|records| records.get(&key).is_some_and(|(_, given)| *given))
    })
}

/// The most forms of one part of a page that are edited together.
const MAX_FORMS: usize = 40;
/// The fields of one form.
const MAX_FIELDS: usize = 200;

/// Note that the screen draws the form `form`, its fields still to be named ([`form_fields`]). False when nothing is
/// noted on this thread.
pub fn form(form: Form) -> bool {
    with_reading(|reading| {
        let room = reading.forms.len() < MAX_FORMS && !reading.forms.iter().any(|held| held.key == form.key);
        if room {
            reading.forms.push(form);
        }
        room
    })
}

/// The fields of the form `key` the user may edit, as `fields` answers them for the form's entity.
pub fn form_fields(key: u64, fields: impl FnOnce(&str) -> Vec<(Arc<str>, Arc<str>)>) {
    // not looked up while the collector is held: a look-up may read
    let entity = READING.with(|slot| {
        let reading = slot.borrow();
        let forms = &reading.as_ref()?.forms;
        forms
            .iter()
            .find(|form| form.key == key)
            .map(|form| Arc::clone(&form.entity))
    });
    let Some(mut fields) = entity.map(|entity| fields(&entity)) else {
        return;
    };
    fields.truncate(MAX_FIELDS);
    with_reading(|reading| {
        if let Some(form) = reading.forms.iter_mut().find(|form| form.key == key) {
            form.fields = fields;
        }
        true
    });
}

fn with_reading(body: impl FnOnce(&mut Reading) -> bool) -> bool {
    on() && READING.with(|slot| slot.borrow_mut().as_mut().is_some_and(body))
}
