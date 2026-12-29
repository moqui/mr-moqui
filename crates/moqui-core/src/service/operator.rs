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

//! The services of the `moqui operator` commands (moqui-host `operator`), which root and the operator group run on the
//! server. Such a service has nobody signed in and authorization off, as a job or a queued call has, so it asks for the
//! operator's mark (`ec.user.operatorUid()`), which only [`call_as_operator`] sets.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::object::Value;

use crate::context::{Error, ExecutionContextFactory};

/// Run `name` for the command of the system user `uid`: in a context of its own, with nobody signed in, authorization off
/// and the operator's mark. What the service queues runs in another context, without it.
///
/// # Errors
///
/// Returns the errors of the call and of the service, with their text.
pub fn call_as_operator(
    factory: &Arc<ExecutionContextFactory>,
    uid: u32,
    name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, Error> {
    let context = factory.new_context();
    context.set_operator(uid);
    let _entered = context.enter();
    let _authz = context.disable_authz();
    super::call::sync_checked(name, parameters, &super::call::CallOptions::default())
}
