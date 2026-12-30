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

//! What a commit says of the records it wrote, and what a tab is told of them.

use std::sync::Arc;

use super::tabs::TabKey;

/// Who wrote, as the thread's context had it at a frame's first write. No values: a tab reads the screen again under its
/// own user's authorization.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Origin {
    pub user: Option<Arc<str>>,
    /// The tab whose request it was.
    pub tab: Option<Arc<str>>,
    /// The co-edited document whose own save it was: those who edit it have it already.
    pub document: Option<Arc<str>>,
    /// The agent run that made it.
    pub run: Option<Arc<str>>,
    /// The id of the login key its user signed in with, or `app:` and that of their app password: an agent outside is known
    /// by its own.
    pub login_key: Option<Arc<str>>,
}

/// One write, or the writes of one frame to one record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    pub origin: Origin,
    /// The names of the fields written; empty for a created or deleted record, or when they are not known.
    pub fields: Vec<Arc<str>>,
}

impl Change {
    /// Whether the tab `tab` may go on without reading its page again for this: it made the change itself, or a document that
    /// is edited together was saved, which who has it open sees already.
    pub(super) fn is_seen_by(&self, tab: Option<&TabKey>) -> bool {
        let own =
            |tab: &TabKey| self.origin.tab.as_ref() == Some(&tab.tab) && self.origin.user.as_ref() == Some(&tab.user);
        self.origin.document.is_some() || tab.is_some_and(own)
    }
}

/// A record a screen is about: who else has it as one is told, and who changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    /// The entity's full name.
    pub entity: Arc<str>,
    /// The record's id: its key value, or for a key of several fields what the screen gave.
    pub id: Arc<str>,
    pub key: u64,
    /// Whether its viewers may be shown.
    pub viewers: bool,
    /// Whether the page had it to show: a find with the user's own authorization gave it, or the screen's script said so.
    pub read: bool,
}

/// A change of a record a screen is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusChange {
    pub entity: Arc<str>,
    pub id: Arc<str>,
    pub change: Arc<Change>,
}

/// The changes of one tab's focus records kept for one message; past it the tab only knows that there were more.
const FOCUS_CHANGES: usize = 8;

/// What happened to one part of a screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeNews {
    pub scope: Arc<str>,
    pub load: u64,
    /// Something it read was changed by another tab, a job or a user elsewhere.
    pub changed: bool,
    /// Something it read was changed by a request of the tab itself.
    pub own: bool,
    /// Its watches are gone, by a limit or as its user's rights are others: it is told of nothing more until it is read again.
    pub lapsed: bool,
    /// The documents whose own saves changed something it read.
    pub documents: Vec<Arc<str>>,
    pub focus: Vec<FocusChange>,
}

impl ScopeNews {
    pub(super) fn of(scope: &Arc<str>, load: u64) -> Self {
        Self {
            scope: Arc::clone(scope),
            load,
            ..Self::default()
        }
    }

    /// That its watches are gone, and nothing else: what its user may hear of it nobody can say any more.
    pub(super) fn lapse(scope: &Arc<str>, load: u64) -> Self {
        let mut news = Self::of(scope, load);
        news.lapsed = true;
        news
    }

    /// Add what `other` says of the same part.
    pub(super) fn join(&mut self, other: Self) {
        self.changed |= other.changed;
        self.own |= other.own;
        self.lapsed |= other.lapsed;
        for document in other.documents {
            if !self.documents.contains(&document) {
                self.documents.push(document);
            }
        }
        let room = FOCUS_CHANGES.saturating_sub(self.focus.len());
        self.focus.extend(other.focus.into_iter().take(room));
    }

    /// Add `change`, of the record `focus` when it is one the screen is about, for the tab `tab` of `user`.
    pub(super) fn add(&mut self, user: &str, tab: &str, change: &Arc<Change>, focus: Option<&Focus>) {
        let origin = &change.origin;
        if origin.tab.as_deref() == Some(tab) && origin.user.as_deref() == Some(user) {
            self.own = true;
            return;
        }
        if let Some(document) = &origin.document {
            if !self.documents.contains(document) {
                self.documents.push(Arc::clone(document));
            }
        } else {
            self.changed = true;
        }
        let Some(focus) = focus else {
            return;
        };
        let known = self
            .focus
            .iter()
            .any(|held| held.id == focus.id && held.entity == focus.entity && Arc::ptr_eq(&held.change, change));
        if !known && self.focus.len() < FOCUS_CHANGES {
            self.focus.push(FocusChange {
                entity: Arc::clone(&focus.entity),
                id: Arc::clone(&focus.id),
                change: Arc::clone(change),
            });
        }
    }
}

/// What a tab with an open socket is to be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabNews {
    pub user: Arc<str>,
    pub tab: Arc<str>,
    pub socket: u64,
    /// Counts the tab's messages, so one that was lost is noticed ([`super::Live::heard`]).
    pub number: u64,
    pub scopes: Vec<ScopeNews>,
}
