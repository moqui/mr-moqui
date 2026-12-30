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

//! `org.moqui.resource.ResourceServices`: the content blobs of `crate::resource::blob`. No Java counterpart. A failure is
//! an error in the message facade, as a Java service's is.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use crate::context::ExecutionContext;
use crate::entity::EntityFacade;
use crate::resource::blob::{BlobGc, BlobStore, IsElsewhere};

/// The transaction manager of the `content` group, which streamed database downloads read from: the group of the
/// content blob entities, or `None` when it cannot be found.
pub(crate) fn content_transactions(facade: &EntityFacade) -> Option<crate::transaction::TransactionManager> {
    facade.transactions_for("moqui.resource.ContentBlobChunk").ok()
}

/// Who answers for the content of blobs that rows say is on the disk (`moqui.resource.GitLfsObject`): set on the factory
/// by the crate that keeps it there. With nobody to answer such blobs stay.
#[derive(Default)]
struct OnDisk(std::sync::OnceLock<Box<IsElsewhere>>);

/// Have `is_there` asked before `gc#ContentBlobs` deletes a blob whose content is on the disk by its rows: it reads the
/// files, and says whether each is whole. The first one set stays.
pub fn set_blobs_on_disk(factory: &crate::context::ExecutionContextFactory, is_there: Box<IsElsewhere>) {
    let _ = factory.extension(|_| OnDisk::default()).0.set(is_there);
}

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, gc_content_blobs)?;
    rust_service!(map, migrate_db_resource_blobs)?;
    Ok(())
}

/// `migrate#DbResourceBlobs`: move `dbresource` files over the blob threshold into content blobs. Out: `movedCount`,
/// `sizedCount`.
fn migrate_db_resource_blobs(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let minutes = parameters
        .get("timeoutMinutes")
        .map(to_plain_string)
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(60)
        .max(1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(minutes * 60);
    match facade.migrate_db_resource_blobs(deadline) {
        Ok((moved, sized)) => Ok([
            ("movedCount".to_string(), number(moved)),
            ("sizedCount".to_string(), number(sized)),
        ]
        .into_iter()
        .collect()),
        Err(err) => {
            let text = err.message().to_string();
            ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
            Ok(BTreeMap::new())
        }
    }
}

fn number(value: u64) -> Value {
    Value::I64(i64::try_from(value).unwrap_or(i64::MAX))
}

/// `gc#ContentBlobs`: delete the blobs no row refers to, not written or referenced in the last `resource-facade` `blob-gc-prune-days`
/// days, and the chunks of abandoned uploads. Out: `deletedCount`, `deletedBytes`, `abandonedCount`.
fn gc_content_blobs(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let dry_run = parameters
        .get("dryRun")
        .filter(|value| !is_empty(value))
        .is_some_and(|value| matches!(to_plain_string(value).as_str(), "true" | "Y" | "y"));
    let days = crate::resource::setting("blob-gc-prune-days")
        .parse::<i64>()
        .unwrap_or(14)
        .max(1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0);
    let on_disk = ExecutionContext::with_current(|ec| ec.factory().extension_if_present::<OnDisk>()).flatten();
    let is_there = on_disk.as_ref().and_then(|on_disk| on_disk.0.get()).map(AsRef::as_ref);
    match BlobStore::new(facade.clone()).collect_with(now - days * 24 * 60 * 60 * 1000, dry_run, is_there) {
        Ok(BlobGc { blobs, bytes, uploads }) => {
            tracing::info!("gc#ContentBlobs: deleted {blobs} blobs ({bytes} bytes), {uploads} abandoned uploads");
            Ok([
                ("deletedCount".to_string(), number(blobs)),
                ("deletedBytes".to_string(), number(bytes)),
                ("abandonedCount".to_string(), number(uploads)),
            ]
            .into_iter()
            .collect())
        }
        Err(err) => {
            let text = err.message().to_string();
            ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
            Ok(BTreeMap::new())
        }
    }
}
