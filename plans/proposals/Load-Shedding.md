# Targeted Adaptive Load Shedding

Status: implemented 2026-12-10; closes the "adaptive shedding by queue latency" item of
[Web-Protection.md](Web-Protection.md) and extends the same engine to the OTLP telemetry receiver and exporter.

Reference: [Load shedding: how we protect ingestion from one customer](https://www.honeybadger.io/blog/load-shedding/)
(Honeybadger, Dec 2026).

## Motivation

Static per-client rate limits and global queue caps do not isolate one surging sender from steady clients:

1. **OTLP receiver (`crates/moqui-host/src/monitor/receiver.rs`, `grpc.rs`):** a single `IngestKey` sending oversized
   payloads stays below `requests-per-minute` (600) while saturating CPU on decompression/decoding or filling the shared
   8-permit concurrency semaphore and telemetry queue, causing 503s for every other source. Refusals carried no
   `Retry-After` and no refusal metrics, and `moqui-core`'s own `OtlpExporter` dropped batches on `429`/`503`.
2. **HTTP edge & request pool (`crates/moqui-host/src/guard.rs`, `http/serve.rs`, `http/admission.rs`):** a single
   client sending expensive requests well under the static 50 req/s GCRA limit saturates CPU or fills the request pool
   queue, failing steady clients with `request_queue_full` / `request_queue_expired` 503s.

## Design (`crates/moqui-host/src/shed.rs`)

One shared, per-node, in-memory `LoadShedder<K>` (zero database I/O on the hot path, zero new crate dependencies):

- **Pressure sampling (1s ticker in `http.rs`):**
  - CPU utilization via Linux cgroup v2 (`/sys/fs/cgroup/cpu.stat` + `cpu.max` quota) with `/proc/stat` fallback,
    smoothed with an EWMA (`cpu-alpha="0.35"`, ~5s response to sustained load).
  - Secondary saturation: request-pool queue-wait EWMA (ms) at the HTTP edge (`queue-wait-trip-ms="2000"`,
    `queue-wait-release-ms="500"`), and the larger of `Telemetry::queue_load()` and `concurrent-requests` permit
    saturation at the OTLP receiver (`shed-queue-trip="0.80"`, `shed-queue-release="0.50"`).
- **Hysteresis and step-widening:**
  - Trips when smoothed CPU >= `0.85` (or secondary >= trip): sheds top `1` actor.
  - Widens exponentially (`+1`, `+2`, `+4`, ...) every `step-seconds` (`7s`) while still above trip.
  - Holds the current shed set without adding new actors in the deadband (`release <= pressure < trip`).
  - Releases everyone immediately once all enabled signals drop below `release` (`0.65`).
- **Target selection ("shed whoever grew", fallback to biggest):**
  - Tracks `(requests, bytes)` per actor across rolling 60s buckets (`current` vs `previous`).
  - Ranks actors with positive raw growth by `max(req_growth / total_cur_reqs, byte_growth / total_cur_bytes)` so both
    request floods and oversized-payload floods are caught without punishing tiny tenants or steady high-volume clients.
  - All of a new actor's traffic counts as growth (since 2026-12-23), so on a cold start every actor grew; falls back to the
    biggest current senders when fewer actors grew than `target_count`.
  - Freezes the `previous` baseline of actively shed actors across minute rotations and keeps counting their shed
    attempts so a multi-minute surge stays targeted until load drops or capacity scales.
- **Modes (`off` | `shadow` | `enforce`, default `off`):**
  - `shadow` decides, increments `*_shed_shadow`, and tags HTTP SERVER spans with `moqui.shed.limited=true`,
    `moqui.shed.enforced=false`, `moqui.cpu.ewma`, and `moqui.request.queue_wait_ms_ewma` without refusing.
  - `enforce` returns HTTP `503 Service Unavailable` with `Retry-After` and `X-Moqui-Overload: load-shed` (gRPC
    `UNAVAILABLE` with `retry-after` and `x-moqui-overload` metadata), never triggering `Guard` bans.
- **OTLP fast-path & client backoff:**
  - Receiver keeps a short-TTL (30s) `sha256(token) -> keyId` hint map used *only* to fast-shed an already-shed key
    before acquiring a `concurrent-requests` permit, authenticating in Postgres, or reading/decompressing the body
    (admission always authenticates normally, preserving immediate revocation).
  - `OtlpExporter` (`crates/moqui-core/src/telemetry/otlp.rs`) honors `Retry-After` on `429`/`503` (bounded retries
    and wait cap) rather than dropping the batch immediately; `400`/`401`/`403`/`413` still fail immediately.

## Visibility & Autoscaling

Exposed on `/metrics` (text and Prometheus) and as OTel observable gauges:

- Edge: `edge_shed`, `edge_shed_shadow`, `edge_shed_bytes`, `edge_shed_active_actors`, `cpu_ewma`,
  `request_queue_wait_ms_ewma`. The two EWMAs are sampled only while a shedder is on (`shadow` or `enforce`): with
  both off, the 1s ticker reads nothing, so `cpu_ewma` is not a CPU gauge of an idle server.
- Receiver: `receiver_shed`, `receiver_shed_shadow`, `receiver_shed_bytes`, `receiver_shed_active_actors`,
  `receiver_refused_busy`, `receiver_refused_rate`, `receiver_refused_queue_full`.

Because effective shedding keeps 5xx and latency low, autoscalers should scale out on
`rate(moqui_edge_shed[30s]) > 0` or `rate(moqui_receiver_shed[30s]) > 0` (and/or `moqui_edge_shed_bytes`) and suppress
scale-in while `moqui_edge_shed_active_actors > 0` or `moqui_receiver_shed_active_actors > 0`.

## Limits

- **CPU off Linux.** The CPU reading is Linux only (cgroup v2, then `/proc/stat`). On Windows and macOS only the
  secondary signal trips a shedder: request-pool queue wait at the edge, telemetry queue or permit occupancy at the
  receiver.
- **One lock per shedder.** In `shadow` and `enforce` every request that reaches the check takes the shedder's
  `Mutex<Inner>` to count its actor. The critical section is a map update, but under a flood it is one lock for all
  workers. Shard it (as `Guard` shards its clients) if a load test shows contention.
- **Client addressing.** The edge sheds by client address (`Guard::key`, with `client-ipv6-prefix`). Behind a proxy
  without `trusted-proxies`, every client is the proxy, so the boot warns when the mode is on and web protection is
  off. A large NAT is one actor and can be the biggest sender on a cold start.
