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

//! The link's queue delivery (plans/archive/Edge-Node.md §5.2): while a link is up, one task per direction takes the head of
//! each conversation key in order (`moqui_core::edge::queue`) and sends it, on an edge node down to the local node
//! (`LocalLink.Deliver`), on a local node up to the edge node (`Link.Deliver`). The receiver applies it with its
//! receipt and answers applied, duplicate, failed or paused; no answer (the link dropped) is not counted as an attempt.
//! An item with content sends it first, in chunks (`LocalLink.PutContent`, `Link.PutContent`), and its delivery names
//! where the receiver kept it. Each item's failure is logged with its id and the loop goes on (AGENTS.md); a panic in a
//! round is caught. Also the receiving side's handlers of content and a delivery, the queue's metrics and its
//! retention pass.

use std::future::Future;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use futures_util::FutureExt as _;
use moqui_core::context::{Error as CoreError, ExecutionContextFactory};
use moqui_core::edge::queue::{self, Applied, Outcome, QueueItem, Step};
use moqui_core::telemetry::Telemetry;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use tokio::sync::Notify;

use super::proto;

/// How long a delivery waits for the receiver's answer.
pub(crate) const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest the delivery sleeps with nothing due, in case a wake was missed.
const IDLE_POLL: Duration = Duration::from_secs(2);
/// How often the retention pass runs, and the metrics' snapshot of the queue is read again.
const MAINTENANCE: Duration = Duration::from_secs(15);
/// How many maintenance rounds go between retention passes.
const CLEAN_EVERY: u32 = 40;
/// The bytes of one `PutContent` chunk, well under the link's message limit.
const CHUNK: usize = 1024 * 1024;
/// The slowest uplink a delivery with content allows for (bytes a second): the answer timeout grows by the time its
/// content takes at this rate, so a large body on a slow link is not cut off and sent again forever.
const SLOWEST_UPLINK: u64 = 32 * 1024;

/// How long a delivery with `content_size` bytes of content may take: [`ANSWER_TIMEOUT`] for the answer, and the
/// content's time at [`SLOWEST_UPLINK`].
fn delivery_timeout(content_size: usize) -> Duration {
    ANSWER_TIMEOUT + Duration::from_secs(content_size as u64 / SLOWEST_UPLINK)
}

pub(crate) fn to_proto(item: &QueueItem) -> proto::QueueItem {
    proto::QueueItem {
        queue_item_id: item.queue_item_id.clone(),
        kind: item.kind.clone(),
        conversation_key: item.conversation_key.clone(),
        idempotency_key: item.idempotency_key.clone(),
        payload: item.payload.clone(),
        content_location: item.content_location.clone(),
        attempts: item.attempts,
    }
}

pub(crate) fn from_proto(item: proto::QueueItem) -> QueueItem {
    QueueItem {
        queue_item_id: item.queue_item_id,
        kind: item.kind,
        conversation_key: item.conversation_key,
        idempotency_key: item.idempotency_key,
        payload: item.payload,
        content_location: item.content_location,
        attempts: item.attempts,
        // the sender's own count of uncounted waits; the receiver does not use it
        waits: 0,
    }
}

pub(crate) fn reply(applied: &Applied) -> proto::DeliverReply {
    use proto::deliver_reply::Outcome as Wire;
    let (outcome, error) = match applied {
        Applied::Applied => (Wire::Applied, String::new()),
        Applied::Duplicate => (Wire::Duplicate, String::new()),
        Applied::Failed(error) => (Wire::Failed, error.clone()),
        Applied::Paused => (Wire::Paused, String::new()),
        Applied::Unavailable(error) => (Wire::Unavailable, error.clone()),
        Applied::NotHandled(error) => (Wire::NotHandled, error.clone()),
    };
    proto::DeliverReply {
        outcome: outcome as i32,
        error,
    }
}

pub(crate) fn applied(reply: &proto::DeliverReply) -> Applied {
    use proto::deliver_reply::Outcome as Wire;
    match Wire::try_from(reply.outcome) {
        Ok(Wire::Applied) => Applied::Applied,
        Ok(Wire::Duplicate) => Applied::Duplicate,
        Ok(Wire::Paused) => Applied::Paused,
        Ok(Wire::Failed) => Applied::Failed(reply.error.clone()),
        Ok(Wire::Unavailable) => Applied::Unavailable(reply.error.clone()),
        Ok(Wire::NotHandled) => Applied::NotHandled(reply.error.clone()),
        // a newer receiver's answer this node does not know: not counted, tried again later
        _ => Applied::NotHandled(format!("the receiver answered outcome {}", reply.outcome)),
    }
}

/// The metadata key of a refusal for now because the receiver's pairing is paused at a cap (SEC-CLU-02,
/// `moqui_core::edge::caps`): the sender keeps the item and tries again, uncounted.
const PAUSED_KEY: &str = "moqui-edge-paused";

/// A `Replicate` or `PutContent` refusal while the pairing is paused at a cap, or would pass one: `unavailable`, which
/// a sender tries again, marked so a delivery takes it as the receiver's pause ([`delivery_error`]).
pub(crate) fn paused_status(why: &str) -> tonic::Status {
    let mut status = tonic::Status::unavailable(format!("the pairing is paused: {why}"));
    status
        .metadata_mut()
        .insert(PAUSED_KEY, tonic::metadata::MetadataValue::from_static("1"));
    status
}

/// A Deliver or PutContent call's gRPC error: a request the receiver refused for itself (too large, malformed) is a
/// counted refusal; a receiver paused at a cap ([`paused_status`]) is paused, tried again uncounted; a receiver without
/// the call (an older version) does not handle it yet; anything else (the link, a timeout) is no answer.
pub(crate) fn delivery_error(status: &tonic::Status) -> Result<Applied, String> {
    if status.metadata().contains_key(PAUSED_KEY) {
        tracing::warn!("Edge queue: the receiver is paused at a cap: {}", status.message());
        return Ok(Applied::Paused);
    }
    match status.code() {
        tonic::Code::ResourceExhausted | tonic::Code::InvalidArgument | tonic::Code::OutOfRange => Ok(Applied::Failed(
            format!("the receiver refused it: {}", status.message()),
        )),
        tonic::Code::Unimplemented => Ok(Applied::NotHandled(format!(
            "the receiver does not take it: {}",
            status.message()
        ))),
        _ => Err(format!("Deliver: {}", status.message())),
    }
}

/// An item's content as the chunks of a `PutContent` call on link generation `generation`.
pub(crate) fn content_chunks(
    generation: u64,
    queue_item_id: &str,
    content: &[u8],
) -> impl futures_util::Stream<Item = proto::ContentChunk> + Send + 'static {
    let total_size = content.len() as u64;
    let mut chunks: Vec<proto::ContentChunk> = content
        .chunks(CHUNK)
        .map(|data| proto::ContentChunk {
            generation,
            queue_item_id: queue_item_id.to_string(),
            data: data.to_vec(),
            total_size: 0,
        })
        .collect();
    match chunks.first_mut() {
        Some(first) => first.total_size = total_size,
        // empty content is still content: one empty chunk names the item
        None => chunks.push(proto::ContentChunk {
            generation,
            queue_item_id: queue_item_id.to_string(),
            data: Vec::new(),
            total_size: 0,
        }),
    }
    futures_util::stream::iter(chunks)
}

/// A permit for one content call of pairing `node`, of at most `calls` at once (`edge@content-calls`, at least 1), held
/// for the call; past them a call is refused for now and the sender tries it again (SEC-CLU-83).
pub(super) fn content_permit(node: &str, calls: usize) -> Result<tokio::sync::OwnedSemaphorePermit, tonic::Status> {
    static CALLS: Mutex<std::collections::BTreeMap<String, Arc<tokio::sync::Semaphore>>> =
        Mutex::new(std::collections::BTreeMap::new());
    let semaphore = {
        let mut map = lock(&CALLS);
        // a semaphore no call holds is dropped, so the map holds the pairings with calls now
        map.retain(|_, semaphore| Arc::strong_count(semaphore) > 1);
        Arc::clone(
            map.entry(node.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(calls.max(1)))),
        )
    };
    // unavailable, not exhausted: the sender's item waits uncounted ([`delivery_error`]), so a cluster of more members
    // than calls never fails an item for it
    semaphore.try_acquire_owned().map_err(|_| {
        tonic::Status::unavailable(format!(
            "this pairing has {} content calls open already (edge@content-calls); try again",
            calls.max(1)
        ))
    })
}

/// What bounds one content call: the pairing's calls at once, the longest gap between its chunks and the longest the
/// whole call may take.
#[derive(Clone, Copy, Debug)]
pub(super) struct ContentLimits {
    pub(super) calls: usize,
    pub(super) idle: Duration,
    pub(super) whole: Duration,
}

/// The most memory a call reserves before its chunks come; past it the content grows as it is sent.
const FIRST_RESERVE: usize = 1024 * 1024;

/// The next chunk of a content call, none at its end; a call whose next chunk does not come within `idle` ends.
async fn next_chunk<S>(stream: &mut S, idle: Duration) -> Result<Option<proto::ContentChunk>, tonic::Status>
where
    S: futures_util::Stream<Item = Result<proto::ContentChunk, tonic::Status>> + Unpin,
{
    use futures_util::StreamExt as _;
    match tokio::time::timeout(idle, stream.next()).await {
        Ok(next) => next.transpose(),
        Err(_) => Err(tonic::Status::deadline_exceeded(format!(
            "no content came for {} seconds (edge@forward-idle-seconds)",
            idle.as_secs()
        ))),
    }
}

/// Read one content call of pairing `node` from `stream`, in this order: a permit of the pairing's
/// ([`content_permit`]), the first chunk and its item id, `admit` asked of the size it names, then the chunks, none of
/// another item, none past that size, each within `limits.idle` of the last and all within `limits.whole`. The item id
/// and the content.
pub(super) async fn read_content<S>(
    node: &str,
    stream: &mut S,
    limits: ContentLimits,
    generation: impl Fn(u64) -> Result<(), tonic::Status>,
    admit: impl AsyncFnOnce(u64) -> Result<(), tonic::Status>,
) -> Result<(String, Vec<u8>), tonic::Status>
where
    S: futures_util::Stream<Item = Result<proto::ContentChunk, tonic::Status>> + Unpin,
{
    let _permit = content_permit(node, limits.calls)?;
    let read = async {
        let Some(first) = next_chunk(stream, limits.idle).await? else {
            return Err(tonic::Status::invalid_argument("no content was sent"));
        };
        generation(first.generation)?;
        queue::received_location(node, &first.queue_item_id)
            .map_err(|err| tonic::Status::invalid_argument(err.message().to_string()))?;
        let total = usize::try_from(first.total_size).unwrap_or(usize::MAX);
        if total > queue::MAX_CONTENT_BYTES {
            return Err(tonic::Status::resource_exhausted(format!(
                "an item's content is at most {} bytes, and this one is {total}",
                queue::MAX_CONTENT_BYTES
            )));
        }
        // a paused pairing's content is not read at all, nor content that would pass its cap
        admit(u64::try_from(total).unwrap_or(u64::MAX)).await?;
        let id = first.queue_item_id.clone();
        let mut content = Vec::with_capacity(total.min(FIRST_RESERVE));
        let mut chunk = Some(first);
        while let Some(part) = chunk {
            if part.queue_item_id != id {
                return Err(tonic::Status::invalid_argument(
                    "the chunks of one call are of one item",
                ));
            }
            generation(part.generation)?;
            if content.len() + part.data.len() > total {
                return Err(tonic::Status::invalid_argument(format!(
                    "an item's content is the {total} bytes its first chunk named, not more"
                )));
            }
            content.extend_from_slice(&part.data);
            chunk = next_chunk(stream, limits.idle).await?;
        }
        Ok((id, content))
    };
    tokio::time::timeout(limits.whole, read).await.map_err(|_| {
        tonic::Status::deadline_exceeded(format!(
            "the content took over {} seconds (edge@content-call-seconds)",
            limits.whole.as_secs()
        ))
    })?
}

/// Whether pairing `node` may send `size` more bytes of content now: not paused, and within its caps
/// (`moqui_core::edge::caps::admit_content`); refused for now ([`paused_status`]) when not.
async fn admit(factory: &Weak<ExecutionContextFactory>, node: &str, size: u64) -> Result<(), tonic::Status> {
    let asking = node.to_string();
    let admitted = on_pool(factory, move |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
        let settings = moqui_core::edge::settings(factory);
        moqui_core::edge::caps::admit_content(factory, &facade, &settings, &asking, size)
    })
    .await
    .map_err(|err| {
        tracing::error!("Edge link of {node}: its caps were not read: {err}");
        tonic::Status::unavailable("the content could not be taken now")
    })?;
    match admitted {
        moqui_core::edge::caps::Admit::Take => Ok(()),
        moqui_core::edge::caps::Admit::Paused(why) => Err(paused_status(&why)),
    }
}

/// Take the content of an item local node `node`'s link sends before its delivery, and keep it on this node: the
/// location the delivery names. `generation` checks each chunk's link generation (the local node's own, on the down
/// connection). A chunk of another item, content over [`queue::MAX_CONTENT_BYTES`] or an id that cannot name a file
/// is refused for itself (a counted refusal on the sender). While the pairing is paused, or when the content kept for
/// it would pass its queue cap, it is refused for now ([`paused_status`], `moqui_core::edge::caps::admit_content`).
///
/// What one call holds in memory is bounded before it is read (SEC-CLU-83): a pairing has at most
/// `edge@content-calls` content calls at once ([`content_permit`]), the first chunk's `total_size` is asked of the cap
/// before anything is reserved, a call sends no more than it named, and a call whose next chunk does not come within
/// `edge@forward-idle-seconds` ends.
pub(crate) async fn receive_content(
    factory: &Weak<ExecutionContextFactory>,
    node: &str,
    mut stream: tonic::Streaming<proto::ContentChunk>,
    generation: impl Fn(u64) -> Result<(), tonic::Status>,
) -> Result<proto::PutContentReply, tonic::Status> {
    let settings = factory
        .upgrade()
        .map(|factory| moqui_core::edge::settings(&factory))
        .ok_or_else(|| tonic::Status::unavailable("the server is stopping"))?;
    let limits = ContentLimits {
        calls: settings.content_calls,
        idle: settings.forward_idle,
        whole: settings.content_call_time,
    };
    let (id, content) = read_content(node, &mut stream, limits, generation, async |size| {
        admit(factory, node, size).await
    })
    .await?;
    let keeping = node.to_string();
    let item = id.clone();
    let kept = on_pool(factory, move |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
        let settings = moqui_core::edge::settings(factory);
        let size = u64::try_from(content.len()).unwrap_or(u64::MAX);
        match moqui_core::edge::caps::admit_content(factory, &facade, &settings, &keeping, size)? {
            moqui_core::edge::caps::Admit::Take => {}
            moqui_core::edge::caps::Admit::Paused(why) => return Ok(Err(why)),
        }
        queue::store_received(factory, &facade, &keeping, &item, &content).map(Ok)
    })
    .await
    .map_err(|err| {
        tracing::error!("Edge queue item {id} of {node}: its content was not kept: {err}");
        tonic::Status::unavailable("the content could not be kept now")
    })?
    .map_err(|why| paused_status(&why))?;
    Ok(proto::PutContentReply { content_location: kept })
}

/// Apply a delivered item on this node's request pool, for local node `node`.
pub(crate) async fn receive(factory: &Weak<ExecutionContextFactory>, node: &str, item: QueueItem) -> Applied {
    let node = node.to_string();
    let applied = crate::worker::on_pool(factory, move |factory| Ok(queue::apply(factory, &node, &item))).await;
    // a full pool, a stopping server or a panic: not the item's fault, so not counted
    applied.unwrap_or_else(|err| Applied::Unavailable(err.message().to_string()))
}

/// The wake of this node's deliveries, registered with its entity facade once.
struct Wake(Arc<Notify>);

fn wake_of(factory: &ExecutionContextFactory) -> Arc<Notify> {
    let wake = factory.extension(|factory| {
        let notify = Arc::new(Notify::new());
        if let Some(facade) = factory.entity() {
            let weak = Arc::downgrade(&notify);
            queue::on_wake(
                &facade,
                Arc::new(move || {
                    if let Some(notify) = weak.upgrade() {
                        notify.notify_waiters();
                    }
                }),
            );
        }
        Wake(notify)
    });
    Arc::clone(&wake.0)
}

fn attributes(direction: &str, kind: &str) -> moqui_core::entity::document::Document {
    let mut attributes = moqui_core::entity::document::Document::default();
    attributes.insert("moqui.edgelink.direction".to_string(), Value::string(direction));
    attributes.insert("moqui.edgelink.kind".to_string(), Value::string(kind));
    attributes
}

async fn on_pool<T, F>(factory: &Weak<ExecutionContextFactory>, job: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&ExecutionContextFactory) -> Result<T, moqui_lib::error::Error> + Send + 'static,
{
    crate::worker::on_pool_without_authz(factory, move |factory| job(factory).map_err(CoreError::from))
        .await
        .map_err(|err| err.message().to_string())
}

/// What every lease of one sender's deliveries starts with: its owner without the link's generation (the text after
/// the last `/`), so a delivery on a new link lets go of the leases its earlier links left and of no other member's
/// (plans/archive/Edge-Node2.md §4.4).
pub(crate) fn owner_prefix(owner: &str) -> String {
    match owner.rfind('/') {
        Some(at) => owner[..=at].to_string(),
        None => format!("{owner}/"),
    }
}

/// Deliver `node`'s items going `direction` through `send` until the task is dropped (its link ended). `owner` names
/// this delivery in the items' leases: this sender's id, then the link's generation after a last `/`.
pub(crate) async fn deliver<S, F>(
    factory: Weak<ExecutionContextFactory>,
    node: String,
    direction: &'static str,
    owner: String,
    telemetry: Option<Arc<Telemetry>>,
    mut send: S,
) where
    S: FnMut(QueueItem, Option<Vec<u8>>) -> F + Send,
    F: Future<Output = Result<Applied, String>> + Send,
{
    let Some(wake) = factory.upgrade().map(|factory| wake_of(&factory)) else {
        return;
    };
    let releasing = node.clone();
    let prefix = owner_prefix(&owner);
    let released = on_pool(&factory, move |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
        queue::release_leases(&facade, &releasing, direction, &prefix)
    })
    .await;
    if let Err(err) = released {
        tracing::error!("Edge queue delivery to {node} ({direction}): the old leases were not released: {err}");
    }
    loop {
        let notified = wake.notified();
        // a panic in a round is caught and logged, and the next round goes on (docs/dev/Practices-Rust.md §8)
        let round = round(&factory, &node, direction, &owner, telemetry.as_deref(), &mut send);
        let pause = match std::panic::AssertUnwindSafe(round).catch_unwind().await {
            Ok(Ok(Some(wait))) => wait,
            Ok(Ok(None)) => continue,
            Ok(Err(err)) => {
                tracing::error!("Edge queue delivery to {node} ({direction}): {err}");
                IDLE_POLL
            }
            Err(_) => {
                tracing::error!("Edge queue delivery to {node} ({direction}) panicked; the next round goes on");
                IDLE_POLL
            }
        };
        tokio::select! {
            () = notified => {}
            () = tokio::time::sleep(pause) => {}
        }
    }
}

/// One round: every due head once. `None` when something was delivered (look again at once), else how long to wait.
async fn round<S, F>(
    factory: &Weak<ExecutionContextFactory>,
    node: &str,
    direction: &'static str,
    owner: &str,
    telemetry: Option<&Telemetry>,
    send: &mut S,
) -> Result<Option<Duration>, String>
where
    S: FnMut(QueueItem, Option<Vec<u8>>) -> F,
    F: Future<Output = Result<Applied, String>>,
{
    let lookup = node.to_string();
    let (heads, settings, paused) = on_pool(factory, move |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
        let settings = moqui_core::edge::settings(factory);
        if queue::paused(&facade) {
            return Ok((queue::Heads::default(), settings, true));
        }
        let heads = queue::due_heads(&facade, &lookup, direction, moqui_core::user::now_millis())?;
        Ok((heads, settings, false))
    })
    .await?;
    if paused {
        return Ok(Some(IDLE_POLL));
    }
    let mut delivered = false;
    let mut retried = false;
    for item in heads.due {
        let id = item.queue_item_id.clone();
        let kind = item.kind.clone();
        let claim = item.clone();
        let holder = owner.to_string();
        let claimed = on_pool(factory, move |factory| {
            let facade = factory
                .entity()
                .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
            queue::claim(&facade, &claim, &holder, moqui_core::user::now_millis())
        })
        .await;
        let item = match claimed {
            Ok(Some(item)) => item,
            Ok(None) => continue,
            Err(err) => {
                tracing::error!("Edge queue item {id} ({kind}) could not be claimed: {err}");
                continue;
            }
        };
        let reading = item.clone();
        let content = on_pool(factory, move |factory| {
            let facade = factory
                .entity()
                .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
            queue::read_content(factory, &facade, &reading)
        })
        .await;
        let outcome = match content {
            // the item's own content is missing or unreadable: its fault, so counted
            Err(err) => Outcome::Answered(Applied::Failed(err)),
            Ok(content) => match tokio::time::timeout(
                delivery_timeout(content.as_ref().map_or(0, Vec::len)),
                send(item.clone(), content),
            )
            .await
            {
                Ok(Ok(applied)) => Outcome::Answered(applied),
                Ok(Err(error)) => Outcome::Lost(error),
                Err(_) => Outcome::Lost("the receiver did not answer in time".to_string()),
            },
        };
        let finishing = (item, outcome, Arc::clone(&settings));
        let step = on_pool(factory, move |factory| {
            let facade = factory
                .entity()
                .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
            let (item, outcome, settings) = finishing;
            queue::finish(&facade, &settings, &item, &outcome, moqui_core::user::now_millis())
        })
        .await;
        match step {
            Ok(Step::Delivered) => {
                delivered = true;
                if let Some(telemetry) = telemetry {
                    telemetry.add_counter("moqui.edgelink.queue.delivered", 1, attributes(direction, &kind));
                }
            }
            Ok(Step::Failed) => {
                if let Some(telemetry) = telemetry {
                    telemetry.add_counter("moqui.edgelink.queue.failed", 1, attributes(direction, &kind));
                }
            }
            Ok(Step::Retry) => {
                retried = true;
                if let Some(telemetry) = telemetry {
                    telemetry.add_counter("moqui.edgelink.queue.retried", 1, attributes(direction, &kind));
                }
            }
            Err(err) => tracing::error!("Edge queue item {id} ({kind}): its answer was not recorded: {err}"),
        }
    }
    if delivered {
        return Ok(None);
    }
    // an item that waits for its retry now was not in the round's heads: look again when the first retry is due
    let now = moqui_core::user::now_millis();
    let retry = retried.then_some(settings.retry_first);
    let next = heads
        .next_due
        .map(|at| Duration::from_millis(u64::try_from((at - now).max(1)).unwrap_or(1)));
    let wait = [retry, next].into_iter().flatten().min().unwrap_or(IDLE_POLL);
    Ok(Some(wait.min(IDLE_POLL)))
}

/// Whether a server's maintenance task runs.
#[derive(Default)]
struct Maintained(std::sync::atomic::AtomicBool);

/// The queue's depth and oldest item by direction and kind, as the metrics last read them.
#[derive(Default)]
struct Snapshot(Mutex<Vec<queue::KindStats>>);

/// Register the queue's gauges (`moqui.edgelink.queue.depth`, `.oldest_seconds`) and, on a local node, replication's
/// (`moqui.edgelink.replication.waiting`, `.lag_seconds`), and run the maintenance task until `shutdown`: the gauges'
/// snapshot every 15 s and the retention pass every 10 minutes. Once per server; later calls do nothing.
pub(crate) fn maintain(factory: &Arc<ExecutionContextFactory>, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    // once per server: an edge node at start, a local node when it pairs (at start or later)
    let started = factory.extension(|_| Maintained::default());
    if started.0.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let telemetry = moqui_core::telemetry::for_factory(factory);
    let snapshot = Arc::new(Snapshot::default());
    let depth = Arc::downgrade(&snapshot);
    telemetry.observe_gauge_series("moqui.edgelink.queue.depth", move || {
        let Some(snapshot) = depth.upgrade() else {
            return Vec::new();
        };
        let stats = lock(&snapshot.0);
        stats
            .iter()
            .map(|kind| (attributes(&kind.direction, &kind.kind), kind.pending as f64))
            .collect()
    });
    let oldest = Arc::downgrade(&snapshot);
    telemetry.observe_gauge_series("moqui.edgelink.queue.oldest_seconds", move || {
        let Some(snapshot) = oldest.upgrade() else {
            return Vec::new();
        };
        let now = moqui_core::user::now_millis();
        let stats = lock(&snapshot.0);
        stats
            .iter()
            .filter_map(|kind| {
                let oldest = kind.oldest_pending?;
                Some((
                    attributes(&kind.direction, &kind.kind),
                    (now - oldest).max(0) as f64 / 1000.0,
                ))
            })
            .collect()
    });
    let weak = Arc::downgrade(factory);
    let replication = weak.clone();
    let set_series = move |value: fn(&moqui_core::edge::replica::SetStatus, i64) -> f64| {
        let replication = replication.clone();
        move || {
            let Some(replica) = replication
                .upgrade()
                .and_then(|factory| factory.entity())
                .and_then(|facade| moqui_core::edge::replica::replica(&facade))
            else {
                return Vec::new();
            };
            let now = moqui_core::user::now_millis();
            replica
                .status()
                .iter()
                .map(|set| {
                    let mut attributes = moqui_core::entity::document::Document::default();
                    attributes.insert("moqui.edgelink.set".to_string(), Value::string(&set.name));
                    (attributes, value(set, now))
                })
                .collect()
        }
    };
    telemetry.observe_gauge_series(
        "moqui.edgelink.replication.waiting",
        set_series(|set, _| set.waiting as f64),
    );
    telemetry.observe_gauge_series(
        "moqui.edgelink.replication.lag_seconds",
        set_series(|set, now| {
            set.waiting_since
                .map_or(0.0, |since| (now - since).max(0) as f64 / 1000.0)
        }),
    );
    tokio::spawn(async move {
        let mut rounds: u32 = 0;
        loop {
            let clean = rounds.is_multiple_of(CLEAN_EVERY);
            rounds = rounds.wrapping_add(1);
            let read = on_pool(&weak, move |factory| {
                let facade = factory
                    .entity()
                    .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
                if clean {
                    let settings = moqui_core::edge::settings(factory);
                    match queue::clean(factory, &facade, &settings, moqui_core::user::now_millis()) {
                        Ok(cleaned) if cleaned != queue::Cleaned::default() => {
                            tracing::info!("Edge queue retention: {cleaned:?}");
                        }
                        Ok(_) => {}
                        Err(err) => tracing::error!("Edge queue retention pass failed: {err}"),
                    }
                    // the chat files an edge node serves for its local nodes (MMS, E6) that ran out
                    if settings.takes_links() {
                        let removed = moqui_core::service::chat_bridge::sweep_edge_media(
                            factory,
                            &facade,
                            moqui_core::user::now_millis(),
                        );
                        if removed > 0 {
                            tracing::info!("Edge chat files that ran out removed: {removed}");
                        }
                    }
                    // replica copies held back for a claim of the server's own (an all-in-one node, E12) or another
                    // pairing's (E16): one whose claim is gone is applied now
                    if settings.takes_links() {
                        match moqui_core::edge::replica::conflicts::recheck_conflicts(factory, &facade, None) {
                            Ok(applied) if applied > 0 => {
                                tracing::info!("Edge replica conflicts rechecked: {applied} applied");
                            }
                            Ok(_) => {}
                            Err(err) => tracing::error!("Edge replica conflicts recheck failed: {err}"),
                        }
                    }
                }
                queue::stats(&facade, None)
            })
            .await;
            match read {
                Ok(stats) => *lock(&snapshot.0) = stats,
                Err(err) => tracing::debug!("Edge queue metrics not read: {err}"),
            }
            tokio::select! {
                () = tokio::time::sleep(MAINTENANCE) => {}
                _ = shutdown.wait_for(|stopped| *stopped) => return,
            }
            if weak.strong_count() == 0 {
                return;
            }
        }
    });
}
