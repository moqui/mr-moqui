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

//! Entity-auto status checks and localized refusals (Data-Model-Review F9).

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::entity::{EntityFacade, EntityValue};

/// `EntityAutoServiceRunner.checkStatus`: when an update passes `statusId` for an entity with that field, the results
/// get `oldStatusId` and `statusChanged`, and a changed status needs a `StatusFlowTransition` from the old to the new. A
/// status that a flow has is not cleared from a request ([`super::from_request`]). In a transaction the row is locked by
/// the read, until the caller's update: of two changes at once the second is checked against the status the first left.
/// Out: whether the user finds the row; `None` when there is no status to check.
pub(super) fn check_status(
    facade: &EntityFacade,
    noun: &str,
    record: &EntityValue,
    pk_names: &[String],
    parameters: &BTreeMap<String, Value>,
    out: &mut BTreeMap<String, Value>,
    from_request: bool,
) -> Result<Option<bool>, LibError> {
    let Some(new_status) = parameters.get("statusId") else {
        return Ok(None);
    };
    let (has_status, flow_field) = facade.with_entity(noun, |entity, _, _| {
        Ok((entity.has_field("statusId"), entity.status_flow_field.clone()))
    })?;
    if !has_status {
        return Ok(None);
    }
    // the lock the update itself takes: a child row's insert does not wait for it
    let mut find = facade
        .find(noun)?
        .use_cache(false)
        .for_no_key_update(facade.transactions_for(noun)?.in_transaction());
    for name in pk_names {
        find = find.eq(name, record.get(name).cloned().unwrap_or(Value::Null));
    }
    let Some(existing) = find.one()? else {
        return Ok(Some(false));
    };
    let old_status = existing.get("statusId").cloned().unwrap_or(Value::Null);
    out.insert("oldStatusId".to_string(), old_status.clone());
    let same = moqui_lib::object::to_plain_string(&old_status) == moqui_lib::object::to_plain_string(new_status);
    out.insert("statusChanged".to_string(), Value::Bool(!same));
    let (old_id, new_id) = (
        moqui_lib::object::to_plain_string(&old_status),
        moqui_lib::object::to_plain_string(new_status),
    );
    if same || old_id.is_empty() || old_status.is_null() {
        return Ok(Some(true));
    }
    if new_id.is_empty() || new_status.is_null() {
        if from_request && in_a_flow(facade, &old_id)? {
            return Err(refused(localize_or(
                "The status can be changed to another one, not cleared",
            )));
        }
        return Ok(Some(true));
    }
    let mut transitions = facade
        .find("moqui.basic.StatusFlowTransition")?
        .eq("statusId", Value::string(old_id.clone()))
        .eq("toStatusId", Value::string(new_id.clone()));
    if let Some(field) = flow_field {
        // A proposed change to the flow must not authorize its own transition.
        let flow = existing
            .get(&field)
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .unwrap_or("Default");
        transitions = transitions.eq("statusFlowId", Value::string(flow));
    }
    let transitions = transitions.list()?;
    let mut valid = 0;
    for transition in transitions.values() {
        let permission = transition
            .get("userPermissionId")
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default();
        if permission.is_empty() || crate::user::has_permission(&permission)? {
            valid += 1;
        }
    }
    if valid == 0 {
        let name_of = |id: &str| -> Result<Value, LibError> {
            let item = facade
                .find("moqui.basic.StatusItem")?
                .eq("statusId", Value::string(id.to_string()))
                .use_cache(true)
                .one()?;
            Ok(item
                .and_then(|item| item.get("description").cloned())
                .unwrap_or(Value::Null))
        };
        let values = [
            (
                "fullEntityName",
                Value::string(localize_or(&format!("{noun}##EntityName"))),
            ),
            ("lookedUpStatusId", Value::string(old_id.clone())),
            ("parameterStatusId", Value::string(new_id.clone())),
            ("lookedUpStatusName", name_of(&old_id)?),
            ("parameterStatusName", name_of(&new_id)?),
        ];
        return Err(refused(status_transition_message(&values)));
    }
    Ok(Some(true))
}

/// A refusal of the request, not a failure: a web answer with it is a 400 (MD5-5).
fn refused(message: String) -> LibError {
    crate::context::Error::of_kind(crate::context::ErrorKind::Conflict, message).into()
}

/// Whether a status flow moves from or to `status_id`.
fn in_a_flow(facade: &EntityFacade, status_id: &str) -> Result<bool, LibError> {
    for field in ["statusId", "toStatusId"] {
        let moves = facade
            .find("moqui.basic.StatusFlowTransition")?
            .eq(field, Value::string(status_id));
        if moves.count()? > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `text` in the session locale, or as it is.
fn localize_or(text: &str) -> String {
    crate::l10n::localize(text).unwrap_or_else(|_| text.to_string())
}

/// Java's `StatusFlowTransitionNotFoundTemplate` expanded with `values`. Without its localized message (the seed
/// data's `CommonL10nData.xml` is not loaded) the default locale's text is used.
pub(super) fn status_transition_message(values: &[(&str, Value)]) -> String {
    const TEMPLATE: &str = "StatusFlowTransitionNotFoundTemplate";
    const DEFAULT: &str =
        "Status change not allowed from ${lookedUpStatusName || lookedUpStatusId} to ${parameterStatusName || parameterStatusId}";
    let localized = localize_or(TEMPLATE);
    let template = if localized == TEMPLATE {
        DEFAULT
    } else {
        localized.as_str()
    };
    let _frame = crate::script::ContextFrame::push();
    for (name, value) in values {
        let _ = crate::script::set_context_name(name, value.clone());
    }
    crate::script::expand(template).unwrap_or_else(|_| template.to_string())
}
