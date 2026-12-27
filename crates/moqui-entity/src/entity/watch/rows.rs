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

//! What of a find's rows is noted while a collector runs ([`super::read`]): the rows themselves, or for a view the records
//! of its members whose whole key a row has.

use std::collections::HashSet;
use std::sync::Arc;

use moqui_db::model::EntityDefinition;
use moqui_lib::error::Error;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::super::value::FieldMap;
use super::plan::Plan;
use super::read;

/// A member of a view whose records are watched, and where a row has its key.
pub(crate) struct MemberPlan {
    entity_alias: String,
    /// A member of a member view: noted when a find reads its key, and never the reason to read it.
    nested: bool,
    plan: Arc<Plan>,
    /// Each key field of the member and the view's field that has it.
    fields: Vec<(String, String)>,
}

/// The members of `view` whose records are watched.
pub(crate) fn member_plans(facade: &EntityFacade, view: &EntityDefinition) -> Result<Arc<[MemberPlan]>, Error> {
    let keys = facade.with_model(|model| model.member_keys(view));
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        if let Some(plan) = cache::watch_plan(facade, &key.entity_name)? {
            out.push(MemberPlan {
                entity_alias: key.entity_alias,
                nested: key.nested,
                plan,
                fields: key.fields,
            });
        }
    }
    Ok(out.into())
}

#[derive(Clone)]
enum Of {
    Rows(Arc<Plan>),
    Members(Arc<[MemberPlan]>),
}

/// What one find notes of its rows.
#[derive(Clone)]
pub(crate) struct RowWatch {
    of: Of,
    /// The members the find reads; none when it reads every one.
    members: Option<HashSet<String>>,
    /// The rows still to note.
    left: usize,
    /// The find is held to the user's authorization, which is not disabled.
    own: bool,
}

impl RowWatch {
    /// For a find of `entity_name`; none when nothing is noted on this thread or of the entity.
    pub(crate) fn of(facade: &EntityFacade, entity_name: &str) -> Option<Self> {
        if !read::on() {
            return None;
        }
        // an entity that is not there fails the find itself, with its message
        let of = match cache::watch_plan(facade, entity_name).ok()? {
            Some(plan) => Of::Rows(plan),
            None => Of::Members(cache::view_plans(facade, entity_name).ok()?),
        };
        Self::with(of)
    }

    /// For a view built for one read.
    pub(crate) fn of_view(facade: &EntityFacade, view: &EntityDefinition) -> Option<Self> {
        if !read::on() {
            return None;
        }
        Self::with(Of::Members(member_plans(facade, view).ok()?))
    }

    fn with(of: Of) -> Option<Self> {
        if matches!(&of, Of::Members(members) if members.is_empty()) {
            return None;
        }
        Some(Self {
            of,
            members: None,
            left: read::find_rows(),
            own: !(crate::hooks::get().authz_disabled)(),
        })
    }

    /// The fields to read beside `selected` (the find's own, not empty) for the keys of its records, which the find drops
    /// again. `read` gives the members of the view the find joins: a field of another one would join that too and may
    /// change the rows. With `add` false (a distinct or grouped find, whose rows another column would change) none.
    pub(crate) fn more_fields(
        &mut self,
        entity: &EntityDefinition,
        selected: &[String],
        add: bool,
        read: impl FnOnce() -> Result<HashSet<String>, Error>,
    ) -> Result<Vec<String>, Error> {
        let mut more: Vec<String> = Vec::new();
        let members = match &self.of {
            Of::Rows(_) => {
                if add {
                    let keys = entity.pk_field_names().into_iter();
                    more.extend(
                        keys.filter(|name| !selected.iter().any(|held| held == name))
                            .map(str::to_string),
                    );
                }
                return Ok(more);
            }
            Of::Members(members) => members,
        };
        let joined = read()?;
        if add {
            for member in members.iter().filter(|member| !member.nested) {
                if !joined.contains(&member.entity_alias) {
                    continue;
                }
                let missing: Vec<&String> = member
                    .fields
                    .iter()
                    .map(|(_, field)| field)
                    .filter(|field| !selected.contains(field) && !more.contains(field))
                    .collect();
                let fits = missing.iter().all(|field| {
                    entity
                        .aliases
                        .iter()
                        .find(|alias| alias.name == **field)
                        .is_some_and(|alias| alias.entity_aliases_used().into_iter().all(|of| joined.contains(of)))
                });
                if fits {
                    more.extend(missing.into_iter().cloned());
                }
            }
        }
        self.members = Some(joined);
        Ok(more)
    }

    /// Note the records of a row, read with the fields of [`Self::more_fields`].
    pub(crate) fn note(&mut self, row: &FieldMap) {
        if self.left == 0 || !read::on() {
            return;
        }
        self.left -= 1;
        match &self.of {
            Of::Rows(plan) => read::records(plan.entity, self.own, plan.maker.key(row).into_iter()),
            Of::Members(members) => {
                for member in members.iter() {
                    if self
                        .members
                        .as_ref()
                        .is_some_and(|read| !read.contains(&member.entity_alias))
                    {
                        continue;
                    }
                    let key = member.plan.maker.key_by(|name| {
                        let (_, field) = member.fields.iter().find(|(key, _)| key == name)?;
                        row.get(field.as_str())
                    });
                    read::records(member.plan.entity, self.own, key.into_iter());
                }
            }
        }
    }
}

/// Note the records of whole rows of `entity_name` a cache or a transaction's held rows answered.
pub(crate) fn note_rows<'a>(facade: &EntityFacade, entity_name: &str, rows: impl Iterator<Item = &'a FieldMap>) {
    let Some(mut watch) = RowWatch::of(facade, entity_name) else {
        return;
    };
    for row in rows {
        if watch.left == 0 {
            return;
        }
        watch.note(row);
    }
}
