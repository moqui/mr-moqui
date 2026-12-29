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

//! Answers from published articles for accounts from outside (`org.moqui.agent.OutsideServices`, docs/ai/Outside-Answers.md).

use std::collections::BTreeMap;

use moqui_core::context::ErrorKind;
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, ask_question)
}

/// `ask#Question`: nothing is answered yet.
fn ask_question(_parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let user_id = moqui_core::user::current_user_id()?.unwrap_or_default();
    if !moqui_core::user::outside_answer_allowed(&user_id) {
        return Err(crate::refused(
            ErrorKind::Unauthorized,
            "This account may not ask questions here",
        ));
    }
    Ok(BTreeMap::from([("state".to_string(), Value::string("unavailable"))]))
}
