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

//! What one component defines, by the artifact index: its rows' ids by kind. The index says which component each
//! entity, field, relationship, index, service, screen and ECA rule comes from, so a field an `extend-entity` adds is
//! the extending component's, and the facades give the rest.

use std::collections::{BTreeMap, BTreeSet};

use crate::index::MemoryIndex;

/// The ids of one component's index rows, by kind, and each ECA rule's summary.
#[derive(Clone, Debug, Default)]
pub struct Owned {
    ids: BTreeMap<String, BTreeSet<String>>,
    /// `seca`, `eeca`: the key after `#` in the id, and the row's summary (what the rule is on).
    pub ecas: BTreeMap<String, BTreeMap<String, String>>,
}

impl Owned {
    /// The rows of `component` in `index`.
    #[must_use]
    pub fn of(index: &MemoryIndex, component: &str) -> Self {
        let mut owned = Self::default();
        for row in index.artifacts.iter().filter(|row| row.component == component) {
            match row.kind.as_str() {
                "seca" | "eeca" => {
                    let key = row.id.split_once('#').map_or(row.id.as_str(), |(_, key)| key);
                    owned
                        .ecas
                        .entry(row.kind.clone())
                        .or_default()
                        .insert(key.to_string(), row.summary.clone());
                }
                kind => {
                    let kind = if kind == "view-entity" { "entity" } else { kind };
                    owned.ids.entry(kind.to_string()).or_default().insert(row.id.clone());
                }
            }
        }
        owned
    }

    /// The names after `<kind>:` of the rows of `kind`, sorted.
    pub fn names<'a>(&'a self, kind: &str) -> impl Iterator<Item = &'a str> + 'a {
        let prefix_len = kind.len() + 1;
        self.ids
            .get(kind)
            .into_iter()
            .flatten()
            .filter_map(move |id| id.get(prefix_len..))
    }

    /// Whether the component has the row `id` of `kind`.
    #[must_use]
    pub fn has(&self, kind: &str, id: &str) -> bool {
        self.ids.get(kind).is_some_and(|ids| ids.contains(id))
    }
}
