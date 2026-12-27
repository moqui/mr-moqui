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

//! The `ec.entity` functions of Entity Watch (docs/logic/Entity-Watch.md): what a screen's script tells of the records it
//! shows and changes in ways the entity facade does not see, and who has a record open.
//!
//! ```text
//! ec.entity.watchRecord(entityName, pk, {focus, viewers}) -> whether it is watched. The part of the tab's page being
//!     made now shows the record. `focus`: it is what the screen is about, so those who have it open see each other,
//!     unless `viewers` is false. It is the script's word that the user may see the record, so a form of it may be filled in
//!     with others.
//! ec.entity.noteChanged(entityName, pk, fieldNames) -> the record was changed by code with its own SQL
//! ec.entity.getWatchers(entityName, pk) -> [{userId, tabId, visible, editing, read, mark}] of the tabs whose screen is about it;
//!     tabId is null for a user at another member of the cluster; read says that the page had the record to show, by a find of
//!     its user's or by watchRecord, and did not only name it in its <context>
//! ec.entity.getLastChange(entityName, pk) -> {userId, millisAgo} of the last change those tabs were told of; null when
//!     there was none, or no user made it
//! ec.entity.clearWatches({userId, sessionId, tabId, scope}) -> how many tabs were dropped
//! ```

use moqui_lib::object::{to_plain_string, Value, ValueMap};

use super::entities::lib;
use super::vectors::key_of;
use super::{entity_facade, method, Call, HostError, Method, Ret};
use crate::entity::{EntityFacade, FieldMap};
use crate::watch::{note_changed, read, record_key, shows_people, TabKey};

pub(super) static WATCH_RECORD: Method =
    method!("ec.entity", "watchRecord", [Text, Value, OptValue], None, watch_record);
pub(super) static NOTE_CHANGED: Method =
    method!("ec.entity", "noteChanged", [Text, Value, OptValue], None, note_change);
pub(super) static GET_WATCHERS: Method = method!("ec.entity", "getWatchers", [Text, Value], None, get_watchers);
pub(super) static GET_LAST_CHANGE: Method = method!("ec.entity", "getLastChange", [Text, Value], None, get_last_change);
pub(super) static CLEAR_WATCHES: Method = method!("ec.entity", "clearWatches", [Value], None, clear_watches);

/// The key values of the record a call names second.
fn record(facade: &EntityFacade, entity: &str, call: &Call<'_>) -> Result<FieldMap, HostError> {
    let key = key_of(facade, entity, &call.value_or_null(1))?;
    Ok(key.into_iter().map(|(name, value)| (name.into(), value)).collect())
}

fn watch_record(call: &mut Call<'_>) -> Result<Ret, HostError> {
    // nothing is noted: a job, or a page whose tab does not watch
    if !read::on() {
        return Ok(Ret::from(false));
    }
    let entity = call.text_or_empty(0);
    let facade = entity_facade()?;
    let key = record(&facade, &entity, call)?;
    let options = options(call, 2)?;
    let is = |name: &str| options.get(name).map(|value| matches!(value, Value::Bool(true)));
    let focus = is("focus").unwrap_or(false).then(|| read::About {
        viewers: is("viewers").unwrap_or(true) && shows_people(),
        read: true,
    });
    Ok(Ret::from(read::record(&facade, &entity, &key, focus)))
}

fn note_change(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let entity = call.text_or_empty(0);
    let facade = entity_facade()?;
    let key = record(&facade, &entity, call)?;
    let fields = match call.value(2) {
        None | Some(Value::Null) => None,
        Some(Value::List(names)) => Some(names.iter().map(to_plain_string).collect::<Vec<_>>()),
        Some(name) => Some(vec![to_plain_string(name)]),
    };
    note_changed(&facade, &entity, &key, fields.as_deref()).map_err(lib)?;
    Ok(Ret::Undefined)
}

fn get_watchers(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let entity = call.text_or_empty(0);
    let facade = entity_facade()?;
    let key = record(&facade, &entity, call)?;
    let record = record_key(&facade, &entity, &key).map_err(lib)?;
    let watchers = record.map_or_else(Vec::new, |key| facade.watches().watchers_of(key));
    let mark = |user: &str| record.and_then(|record| facade.watches().mark_of(user, record));
    let rows = watchers.into_iter().filter(|watcher| watcher.shown).map(|watcher| {
        let mut row = ValueMap::default();
        row.insert("userId".to_string(), Value::string(&*watcher.key.user));
        let tab = Some(&*watcher.key.tab).filter(|tab| !tab.is_empty());
        row.insert("tabId".to_string(), tab.map_or(Value::Null, Value::string));
        row.insert("visible".to_string(), Value::Bool(watcher.visible));
        row.insert("editing".to_string(), Value::Bool(watcher.editing));
        row.insert("read".to_string(), Value::Bool(watcher.read));
        let mark = mark(&watcher.key.user).map(crate::watch::form_text);
        row.insert("mark".to_string(), mark.map_or(Value::Null, Value::string));
        Value::Map(row)
    });
    Ok(Ret::Value(Value::List(rows.collect())))
}

fn get_last_change(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let entity = call.text_or_empty(0);
    let facade = entity_facade()?;
    let key = record(&facade, &entity, call)?;
    let last = record_key(&facade, &entity, &key)
        .map_err(lib)?
        .and_then(|key| facade.watches().last_change(key));
    Ok(Ret::Value(last.map_or(Value::Null, |(user, ago)| {
        let mut row = ValueMap::default();
        row.insert("userId".to_string(), Value::string(&*user));
        row.insert(
            "millisAgo".to_string(),
            Value::I64(i64::try_from(ago).unwrap_or(i64::MAX)),
        );
        Value::Map(row)
    })))
}

fn clear_watches(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let options = options(call, 0)?;
    let text = |name: &str| options.get(name).map(to_plain_string).filter(|text| !text.is_empty());
    let facade = entity_facade()?;
    let watches = facade.watches();
    let (user, tab) = (text("userId"), text("tabId"));
    let gone = match (text("sessionId"), user, tab) {
        (Some(session), _, _) => watches.clear_session(&session),
        (None, Some(user), Some(tab)) => {
            let key = TabKey {
                user: user.into(),
                tab: tab.into(),
            };
            match text("scope") {
                Some(scope) => watches.clear_scope(&key, &scope),
                None => watches.clear_tab(&key),
            }
            1
        }
        (None, Some(user), None) => watches.clear_user(&user),
        (None, None, _) => return Err(HostError::message("clearWatches needs a sessionId or a userId")),
    };
    Ok(Ret::from(i32::try_from(gone).unwrap_or(i32::MAX)))
}

/// The options map at `place` of a call, empty when none was passed.
fn options(call: &Call<'_>, place: usize) -> Result<ValueMap, HostError> {
    match call.value(place) {
        None | Some(Value::Null) => Ok(ValueMap::default()),
        Some(Value::Map(map)) => Ok(map.clone()),
        Some(_) => Err(HostError::message("expected a map of options")),
    }
}
