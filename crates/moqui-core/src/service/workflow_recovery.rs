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

//! Recovery of workflows that already have an authoritative run row. The framework scheduler
//! admits one sweep at a time. The registered executors claim their own rows and fence stale workers.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use moqui_lib::sync::lock;

use super::pool::{JobWork, ServicePools, Shared, WorkCleanup};
use crate::context::ExecutionContextFactory;

type Source = Arc<dyn Fn(&Arc<ExecutionContextFactory>) + Send + Sync>;

#[derive(Default)]
pub(super) struct Recovery {
    sources: BTreeMap<&'static str, Source>,
    outstanding: bool,
    /// After a full pool, get first choice of a job slot on the next regular tick.
    pub(super) deferred: bool,
}

impl ServicePools {
    /// Register a workflow executor's recovery pass once per factory. The callback gets a job worker
    /// and a fresh execution context. Use the supplied factory to avoid keeping the pool alive.
    /// No callback runs inline or on the scheduler thread. An idle pool has no scheduler.
    pub fn add_workflow_recovery(
        &self,
        name: &'static str,
        recover: impl Fn(&Arc<ExecutionContextFactory>) + Send + Sync + 'static,
    ) {
        if let Some(shared) = &self.shared {
            lock(&shared.recovery)
                .sources
                .entry(name)
                .or_insert_with(|| Arc::new(recover));
        }
    }
}

pub(super) fn submit(shared: &Shared) {
    let mut state = lock(&shared.recovery);
    if state.sources.is_empty() || state.outstanding {
        return;
    }
    let Some(slot) = shared.reserve_job_slot() else {
        state.deferred = true;
        return;
    };
    state.outstanding = slot.submit(JobWork::Recovery);
    state.deferred = !state.outstanding;
}

pub(super) fn run(shared: &Shared) {
    if let Some(factory) = shared.factory() {
        let sources = lock(&shared.recovery).sources.clone();
        for (name, recover) in sources {
            let _cleanup = WorkCleanup::new(Some(Arc::clone(&factory)));
            if catch_unwind(AssertUnwindSafe(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                recover(&factory);
            }))
            .is_err()
            {
                tracing::error!(source = name, "workflow recovery panicked");
            }
        }
    }
    lock(&shared.recovery).outstanding = false;
}
