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

//! The forms several people may fill in together: for each tab, which form of which record it shows and the fields its
//! user's own render let them edit. A form lasts as its part's watches do, so it ends with the tab, the session and the
//! time of a watch, and a page that is read again says anew what may be edited.

use std::hash::Hasher;
use std::sync::Arc;

use moqui_lib::sync::lock;
use siphasher::sip::SipHasher13;

use super::index::ByKey;
use super::key::HashKey;
use super::news::Focus;
use super::tabs::Tabs;
use super::{now, TabKey, Watches};

/// The newly shown forms kept until they are asked for; past it their tabs hear of an open draft only when it changes.
const NEW_FORMS: usize = 1_024;

/// A form as one render drew it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    /// Of the form's place, its name and its record, so one for all who have it open.
    pub key: u64,
    /// The record's key ([`super::plan::record_key`]).
    pub record: u64,
    pub entity: Arc<str>,
    pub id: Arc<str>,
    /// The fields the user may edit, each with how its value is written: two renders that write it differently do not
    /// share it.
    pub fields: Vec<(Arc<str>, Arc<str>)>,
}

impl Form {
    /// How the value of `field` is written, when the user may edit it.
    #[must_use]
    pub fn kind(&self, field: &str) -> Option<&str> {
        let found = self.fields.iter().find(|(name, _)| &**name == field);
        found.map(|(_, kind)| &**kind)
    }
}

/// A form a tab shows now.
#[derive(Debug, Clone)]
pub struct Shown {
    pub form: Arc<Form>,
    /// The record whose people the tab is told of, where its user is known by a mark: the form's own, else, for a form of
    /// something that belongs to what the screen is about, that.
    pub about: u64,
    /// How long ago it was drawn, in milliseconds.
    pub age: u64,
    /// The loads of the parts it is in whose record nobody else changed since: what such a part shows is what that has.
    pub current: Vec<u64>,
    /// Those of them whose record the tab itself changed since.
    pub passed: Vec<u64>,
}

impl Shown {
    /// Whether what the tab shows as of its load `load`, when it says which, may be older than the record.
    #[must_use]
    pub fn is_old(&self, load: Option<u64>) -> bool {
        load.map_or_else(|| self.current.is_empty(), |load| !self.current.contains(&load))
    }

    /// Whether the record has what the tab read as of its load `load`: nobody changed that since, nor did the tab itself, whose
    /// word of what it read may come after its save.
    #[must_use]
    pub fn is_as_read(&self, load: u64) -> bool {
        self.current.contains(&load) && !self.passed.contains(&load)
    }
}

/// The forms by their keys, and those that came since they were last asked for.
#[derive(Default)]
pub(super) struct Forms {
    /// The sets with each form.
    by_key: ByKey<Vec<u32>>,
    new: Vec<(TabKey, Arc<Form>)>,
}

impl Forms {
    pub(super) fn bytes(&self) -> usize {
        self.by_key.capacity() * 33 + self.new.capacity() * std::mem::size_of::<(TabKey, Arc<Form>)>()
    }

    pub(super) fn any_new(&self) -> bool {
        !self.new.is_empty()
    }
}

impl Tabs {
    pub(super) fn add_forms(&mut self, set: u32) {
        let Some(made) = self.sets.get(set) else {
            return;
        };
        let Some(tab) = self.tabs.get(made.tab) else {
            return;
        };
        for form in &made.forms {
            self.forms.by_key.entry(form.key).or_default().push(set);
            if self.forms.new.len() < NEW_FORMS {
                self.forms.new.push((tab.key.clone(), Arc::clone(form)));
            }
        }
    }

    pub(super) fn remove_forms(&mut self, set: u32, forms: &[Arc<Form>]) {
        for form in forms {
            if let Some(sets) = self.forms.by_key.get_mut(&form.key) {
                sets.retain(|held| *held != set);
                if sets.is_empty() {
                    self.forms.by_key.remove(&form.key);
                }
            }
        }
    }

    /// The form `key` as the tab at `place` shows it now: none when a part of its page says who has the record open is
    /// not to be shown.
    fn form_at(&self, place: u32, key: u64) -> Option<Shown> {
        let sets = || self.tabs.get(place).into_iter().flat_map(|tab| tab.sets.iter());
        let sets = || sets().filter_map(|set| self.sets.get(*set));
        let with_form = || sets().filter_map(|set| Some((set.forms.iter().find(|form| form.key == key)?, set)));
        let (form, made) = with_form()
            .map(|(form, set)| (form, set.made))
            .max_by_key(|(_, made)| *made)?;
        let current = || with_form().filter(|(_, set)| !set.old).map(|(_, set)| set);
        let passed = current().filter(|set| set.passed).map(|set| set.load);
        let hidden = sets().any(|set| set.focus.iter().any(|focus| focus.key == form.record && !focus.viewers));
        (!hidden).then(|| Shown {
            form: Arc::clone(form),
            about: self
                .people_at(place, form.record)
                .map_or(form.record, |focus| focus.key),
            age: now().saturating_sub(made),
            current: current().map(|set| set.load).collect(),
            passed: passed.collect(),
        })
    }

    /// The record whose people the tab at `place` is told of, for its forms of `record`: that one itself, else what the
    /// screen is about.
    fn people_at(&self, place: u32, record: u64) -> Option<&Focus> {
        let sets = self.tabs.get(place).into_iter().flat_map(|tab| tab.sets.iter());
        let focuses = sets
            .filter_map(|set| self.sets.get(*set))
            .flat_map(|set| set.focus.iter());
        let people = focuses.filter(|focus| focus.viewers);
        people.min_by_key(|focus| (focus.key != record, focus.key))
    }

    /// The record the screen of the tab at `place` is about that a change of `record` is one of: that one itself, in
    /// whichever part of the page names it, else for the record of a form filled in together the one its people are at.
    pub(super) fn focus_of(&self, place: u32, record: u64) -> Option<&Focus> {
        let sets = || self.tabs.get(place).into_iter().flat_map(|tab| tab.sets.iter());
        let sets = || sets().filter_map(|set| self.sets.get(*set));
        let own = sets()
            .flat_map(|set| set.focus.iter())
            .find(|focus| focus.key == record);
        own.or_else(|| {
            let in_form = sets().any(|set| set.forms.iter().any(|form| form.record == record));
            in_form.then(|| self.people_at(place, record)).flatten()
        })
    }
}

fn hash(key: HashKey, what: &str, parts: &[&[u8]]) -> u64 {
    let mut hasher = SipHasher13::new_with_key(key.bytes());
    for part in std::iter::once(what.as_bytes()).chain(parts.iter().copied()) {
        hasher.write_usize(part.len());
        hasher.write(part);
    }
    hasher.finish()
}

impl Watches {
    /// The key of the form `name` of the screen at `location` about the record of `record`. None where nothing can be
    /// watched, for want of a hash key.
    #[must_use]
    pub fn form_key(&self, location: &str, name: &str, record: u64) -> Option<u64> {
        let record = record.to_le_bytes();
        let parts: [&[u8]; 3] = [location.as_bytes(), name.as_bytes(), &record];
        Some(hash(self.hash_key()?, "form", &parts))
    }

    /// What stands for `user` at the record of `record`, for those who may not be told who it is: the same on every
    /// member of the cluster, and another at each record.
    #[must_use]
    pub fn mark_of(&self, user: &str, record: u64) -> Option<u64> {
        let record = record.to_le_bytes();
        Some(hash(self.hash_key()?, "mark", &[user.as_bytes(), &record]))
    }

    /// The form `key` as the tab shows it on the socket `socket`.
    #[must_use]
    pub fn form_of(&self, tab: &TabKey, socket: u64, key: u64) -> Option<Shown> {
        let tabs = lock(&self.tabs);
        let place = tabs.find(tab)?;
        tabs.tabs.get(place).filter(|tab| tab.socket == Some(socket))?;
        tabs.form_at(place, key)
    }

    /// The tabs here that show the form `key`, each with its socket.
    #[must_use]
    pub fn tabs_with_form(&self, key: u64) -> Vec<(TabKey, u64)> {
        let tabs = lock(&self.tabs);
        let sets = tabs.forms.by_key.get(&key).into_iter().flatten();
        let mut places: Vec<u32> = sets.filter_map(|set| Some(tabs.sets.get(*set)?.tab)).collect();
        places.sort_unstable();
        places.dedup();
        places
            .into_iter()
            .filter(|place| tabs.form_at(*place, key).is_some())
            .filter_map(|place| {
                let tab = tabs.tabs.get(place)?;
                Some((tab.key.clone(), tab.socket?))
            })
            .collect()
    }

    /// The forms of the record of `record` that the tab shows.
    #[must_use]
    pub fn forms_at(&self, tab: &TabKey, record: u64) -> Vec<u64> {
        let tabs = lock(&self.tabs);
        let Some(place) = tabs.find(tab) else {
            return Vec::new();
        };
        let sets = tabs.tabs.get(place).into_iter().flat_map(|tab| tab.sets.iter());
        let forms = sets
            .filter_map(|set| tabs.sets.get(*set))
            .flat_map(|set| set.forms.iter());
        let mut keys: Vec<u64> = forms
            .filter(|form| form.record == record)
            .map(|form| form.key)
            .collect();
        keys.sort_unstable();
        keys.dedup();
        keys.retain(|key| tabs.form_at(place, *key).is_some());
        keys
    }

    /// The forms tabs began to show since this was last asked.
    #[must_use]
    pub fn take_new_forms(&self) -> Vec<(TabKey, Arc<Form>)> {
        std::mem::take(&mut lock(&self.tabs).forms.new)
    }
}
