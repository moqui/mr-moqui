# Monitoring, dashboards and reports

Moqui records its own work as OpenTelemetry spans, metrics and logs, takes in OTLP from other systems, and keeps all of
it in SearchFacade indexes on Postgres or OpenSearch. Monitor, a section of the System app, reads those indexes. The
Dashboards app is a general reporting tool over the same indexes and over business DataDocuments: datasets, report
queries, panels, dashboards, alerts and scheduled reports. The design and the build record are in
[plans/archive/Monitoring.md](../../plans/archive/Monitoring.md), archived Nov 12, 2026 with everything but server-JS
profiling built.

The code: `crates/moqui-core/src/telemetry/` (the SDK wiring, sampling, the bounded worker, OTLP in and out, rollups
and retention), `crates/moqui-report/src/` (datasets, queries, frames, transformations, definitions, alerts,
annotations, the scheduled reports in `schedule.rs` and the ingest keys in `monitor.rs`),
`crates/moqui-core/src/search/telemetry.rs` (the index mappings), and the host side in `crates/moqui-host/src/http.rs`
(request spans) and `crates/moqui-host/src/monitor/` (the OTLP receiver: `receiver.rs` over HTTP, `grpc.rs` over gRPC). Screens:
`runtime/components/base/tools/screen/System/Monitor/` and `Dashboards/`; widgets in
`webroot/screen/webroot/js/WebrootReport.js` with TUI twins in `crates/moqui-tui/src/components/report.rs`.

## What is recorded

- **Request spans.** Every HTTP request gets a SERVER root span, whatever the sampling: route, status, user, visitor,
  visit, client address (`hidden` with `logging@client-address` `false`), redacted query, sizes and time to first byte (for a screen sent as it renders, the moment its head went: [Screen output](../ui/Screen-Output.md)). The Visit screens and the Monitor Traces screen
  read these. Each request is its own trace; a qvt page sends its own trace id as `X-Moqui-Page-Trace` and the root
  records it as `moqui.page.trace_id`.
- **Artifact spans.** A span per screen, transition, service, REST path, LLM call and (off by default) entity frame,
  with `moqui.artifact.type`, `.name`, `.action` and `.sub_type`. A frame that runs well above its artifact's average
  (2.6 standard deviations, after 50 runs) is marked `moqui.artifact.slow`.
- **SQL spans.** A CLIENT span per statement inside a trace, with `db.system.name` and the parameterized
  `db.query.text`. Statements outside any trace (scheduler polls, data loads) get no span.
- **Job spans.** A root span per ServiceJobRun; the run keeps its trace id, so the job run screen links to the trace.
- **Metrics.** `http.server.request.duration`, `moqui.artifact.duration` (by type, name and action),
  `db.client.operation.duration`, `moqui.job.runs` (by outcome), `moqui.script.heap_peak` (bytes, a histogram from 1
  MiB to 1 GiB by `moqui.job.name`, a queued call as `ASYNC_QUEUE`: the script heap each ServiceJob run reached, against
  the cap of [Engine limits](../dev/JS-Service-Scripts.md#engine-limits)) and process gauges, written once a minute as
  one document per active series, then rolled up to hours and days. An alert rule on the `max` of
  `moqui.script.heap_peak` near the cap (64 MiB unless `resource-facade@script-heap-cap-mib` sets another) finds a job before it fails
  with `out of memory`.
- **Resource gauges.** Each minute, from the resource readings ([Run-Deploy](../Run-Deploy.md#resource-watch)):
  `system.cpu.load_average.1m` and `.5m`, `moqui.system.cpu.load.utilization` (the 5-minute load over the processors),
  `process.cpu.utilization`, `process.memory.usage`, `moqui.process.memory.utilization` (of the memory limit in
  force), `system.linux.memory.available`, `process.thread.count`, `process.unix.file_descriptor.count`,
  `system.filesystem.utilization` and `moqui.system.filesystem.available` (one series per filesystem, by
  `system.filesystem.mountpoint`), `moqui.service.pool.active` and `.queued`, and `moqui.request.pool.busy` beside
  `moqui.request.queue.depth` and the `moqui.db.pool.*` gauges, and of [Entity Watch](../logic/Entity-Watch.md)
  `moqui.entity.watch.tabs`, `.records` (the watches held), `.lists` (the different lists among them), `.memory` (their bytes) and
  `.lists.left_out` (the lists past a [limit](../logic/Entity-Watch.md#limits-of-lists) since the start, a series for each by
  `moqui.entity.watch.limit`). A utilization is a share from 0 to 1. The shipped
  `system-home` dashboard and the `system-db-pool` library panel (folder System) chart them.
- **Mesh radios** ([Chat-Mesh, Health](../interfaces/Chat-Mesh.md#health)), a series for each radio a node holds
  (attribute `moqui.mesh.radio`, its `meshRadioId`; at most 16 series a gauge, the radios past the first 15 by id as one
  series `(other)`, summed, or their lowest or highest as the gauge reads): `moqui.mesh.radio.connected` (1, or 0 when
  down), `moqui.mesh.radio.battery_volts` (while connected), `moqui.mesh.radio.last_frame_seconds`,
  `moqui.mesh.radio.airtime_used_ratio` (the share of its airtime budget spent in its window, from 0 to 1),
  `moqui.mesh.radio.queue_depth` and `moqui.mesh.radio.queue_oldest_seconds` (the deliveries waiting on it and the
  oldest of them, as the last minute's refresh found them), `moqui.mesh.radio.unacknowledged` (direct sends waiting for
  their acknowledgement, at most 8) and `moqui.mesh.radio.heard` (the radios it heard in the last hour, from its
  contacts read every 10 minutes; which ones are on the Mesh radios section). Each radio's own figures are also its
  readiness check in System › Operations › Health (provider `chat.meshRadios`, group Transport, for
  `ADMIN_CONNECTION_VIEW`: `MeshRadioServices check#RadioReadiness`, read from the radios' rows, so a node that stopped
  shows too) and the Mesh radios section of System › Chat Bridges. A radio's check fails `RADIO_DOWN` once it has not
  been connected for 2 minutes (unplugged, not answering, no node holding it; counted from when it first lost its link,
  `downSinceDate`, so a radio that keeps dropping is not connecting again each time) and `RADIO_SILENT` when its row has
  not moved for 3 (its node may have stopped); it warns `RADIO_CONNECTING` in the first 2 minutes, `LOW_BATTERY` under
  3.4 V, `QUEUE_FULL` at its queue cap, `QUEUE_BEHIND` with a delivery waiting an hour and `AIRTIME_SHORT` when its
  budget held a message back in the last 10 minutes, `RADIO_UNSTABLE` connected but losing its link again and again for
  5; it is ready again once its node writes it connected and, after a drop, it has stayed so for 2 minutes.
- **Business operations.** A service call that owns its transaction (the outermost, or a `force-new` one) is an
  operation, named by the service, by its `operation` attribute, or by a `telemetry/operations` rule. Each run counts
  as `moqui.operation.runs`, and its time as `moqui.operation.duration`, by `moqui.operation.name` and `outcome`, taken
  from the transaction's commit and rollback hooks: `commit`, `rollback`, `retry` (rolled back, and a scheduled
  ServiceJob or a SystemMessage send or consume under its retry limit will run it again) or `pending` (queued for a
  worker, counted once when queued). A call that joins its caller's transaction counts nothing of its own, and a
  `transaction="ignore"` service is never an operation. The service's span carries `moqui.operation.name`,
  `.outcome` and `.ref`, the correlation reference `parameter:value` from `operation-ref` (an id, never document
  contents, and never a metric label). The framework's own `org.moqui.*` services are left out by the default conf.
- **Logs.** Every INFO and higher log line, with the trace and span ids of the frame that wrote it.
- **Errors.** Each error span or exception is fingerprinted (type, normalized message, top frames) into `otel_errors`,
  counted once per failing request.
- **Browser (RUM).** With `<telemetry><browser enabled="true">`, a signed-in qvt page (`js/WebrootRum.js`, loaded by
  `qapps.xml` only then) sends a `documentLoad` span with its web vitals (`browser.web_vital.ttfb`, `.fcp`, `.lcp`,
  `.cls`, `.inp`) and a child span per resource slower than a second, a `navigation` span per in-app page change, a
  CLIENT span per request to the site (which sends a `traceparent`, so the server's request span is its child and one
  navigation is one trace), and its JavaScript errors (window, promise and Vue) as ERROR logs. Each tab session is in
  or out by `sample-ratio` (errors by `error-sample-ratio`). The page posts OTLP/JSON to `/rum/traces` and `/rum/logs`
  every 10 seconds and when it is hidden, with the session's CSRF token; anonymous pages send nothing. The server
  replaces the page's resource with its own (`service.name` is `service-name`, by default the server's with
  `-browser`; `user.id` and `moqui.visit.id` from the session; `source.id` `browser`), drops record attributes that
  name a user, visit, source or service, and keeps only CLIENT and INTERNAL spans, at most 512 records a post, within
  `body-limit` (256 KiB) and `requests-per-minute` (120) per user and visit. Only URL paths are sent, never queries. On a
  [private path](#private-paths) the page sends nothing.
- **Session replay.** With `replay-enabled="true"` as well, a `replay-sample-ratio` (0.1) of tab sessions records an
  rrweb replay (`libs/rrweb`, loaded only then): every input and all text masked in the browser, except text under
  `replay-unmask-selector`; `[data-moqui-block]`, canvas, video, iframes and `replay-block-selector` recorded as empty
  boxes; no console or network capture. Chunks go to `/rum/replay` until `replay-max-minutes` (30) or
  `replay-max-bytes` (5 MiB), which the server holds each replay to; it keeps them gzipped in `browser_replays` for
  `replay-retention-days` (7). `replay-user-bytes-per-hour` (50 MiB) holds the event bytes one user's replays send in
  an hour on each server, whatever replay ids the page picks. A replay is read and listed as the session of its first
  chunk sent it; a chunk another session sends under its id is left out. A replay stops for the rest of the page load as
  the page comes to a [private path](#private-paths). Replays are never a report dataset: Monitor › Replays reads them through services that
  need `MONITOR_REPLAY` (ADMIN has it), and each one opened is logged.
  Replay JSON requests have their own `replay-body-limit` (1 MiB by default); an explicitly configured `body-limit`
  remains the replay cap unless `replay-body-limit` overrides it. Trace/log defaults stay at 256 KiB, and the webapp's
  request-body cap still applies before the replay service. The replay limit includes the UTF-8 JSON envelope;
  `replay-max-bytes` separately limits cumulative event-array bytes. The recorder sends complete events in order,
  with one request in flight and one bounded pending chunk. An event that cannot fit, a full pending buffer or a
  rejected post stops capture with a concise console diagnostic; it never truncates a snapshot or logs its contents.

The indexes are `otel_spans`, `otel_logs`, `otel_metrics`, `otel_errors`, `monitor_annotations` and
`browser_replays`.

### Client events

Browsers, apps and other clients send what users do as OTel log records with an `EventName` (stored as the
`event_name` keyword of `otel_logs`; a record without the field gives it in its `otel.event.name` attribute). An
attempt at a task is a span named `moqui.attempt` (`moqui.attempt.task`, `.outcome` and `.reason` are keywords of
`otel_spans`). The conf element `<telemetry><client>` sets what a client may send. It is read on each batch.

**Levels.** `level` is the instance's ceiling. Each level adds to the one below it.

| Level | Collects |
|---|---|
| `off` (default) | Nothing. Every client event and attempt is refused. |
| `crash` | `app.crash`, `device.anr` |
| `error` | Errors, failed and timed-out attempts, `app.jank` |
| `interaction` | Attempts, form, search, frustration, undo and demand events |

A user chooses their own level, up to the ceiling, under **Reports of errors and use** (`get#ClientTelemetryChoice`,
`set#ClientTelemetryLevel`). The account menu opens it, `/qapps/ReportsOfUse` (`webroot/screen/webroot/apps/ReportsOfUse.xml`), for
everyone who is signed in, whatever apps they have, and a preferences page of an app may include its form, as the one of BOSS and HOME does.
The setting is not there while the server collects nothing or with `user-may-lower="false"`. With `telemetry/browser` on and the
ceiling `off`, the choice is the tracing or nothing. The setting says what the tracing sends beside each level but `off`, and
that some visits are recorded when `replay-enabled` is on. It is kept as the preference `telemetry.client.level`, which only the person sets
(`own-preference` of the conf); one given to a user group holds for its members who chose nothing. A choice stays as it
was made when the ceiling is raised later. The account of a child ([guarded](../ai/Guarded-Accounts.md)) is measured as
anyone's, and has the same setting.

`off` also ends browser tracing (`telemetry/browser`: page loads, requests, navigation, script errors, replay) for that
person, in the page and at the server. The server's own spans and logs of their requests go on.

`get#BrowserSettings` answers the session's level as `level`, and the [private paths](#private-paths) as `privatePaths`. A page or an
app reads them there and cannot raise the level. The
server holds a browser's records to that level, and an ingest key's to the ceiling. It reads the preference through the entity
cache, not from the database for each batch: a cached value has no time limit and is dropped when the preference is
written, at once on this server and on the others of a cluster by the cache's own messages. The server takes nothing of a user
from the moment they turned it off. A page that is open stops with its next batch, whose answer has the level that holds now (a
batch goes every 10 seconds while there is something to send), and the other tabs of that browser with it. A higher level holds
from the next page load.

**Registry.** Each `<event name level attributes enums max-per-minute>` declares one event. The framework declares
its own in `MoquiDefaultConf.xml`. A component declares its events in its `MoquiConf.xml`, in its own namespace.

```xml
<telemetry><client level="interaction">
    <event name="moqui.user_action.frustration" level="interaction"
           attributes="moqui.frustration.type,moqui.ui.control,moqui.screen.path"
           enums="moqui.frustration.type=rage|dead|error" max-per-minute="60"/>
</client></telemetry>
```

**What is refused.** On `/rum/logs`, `/rum/traces`, `/v1/logs` and `/v1/traces`:

| Rule | Result | Counted on `/metrics` |
|---|---|---|
| The event is not declared (a browser's event, or an ingest key's event in the namespace of a declared one) | Record refused | `client_events_refused{reason="undeclared"}` |
| The event's level is above the sender's level | Record refused | `reason="level"` |
| More than `max-per-minute` from one sender | Record refused | `reason="rate"` |
| The record carries a deleted token, its own or on its resource | Record refused | `reason="deleted"` |
| Anything but a declared event or an attempt, with an ingest key for client events only | Record refused; an annotation or a recovery report is answered with 403 | `reason="undeclared"` |
| A deletion request whose records could not all be deleted: a statement timed out, an index failed, or there is no search | Request refused, so that the app asks again; later records with its token are refused all the same | `reason="failed"` |
| The record names a [private path](#private-paths), or is a browser's attempt or `moqui.form.abandon` without its page (`moqui.screen.path`) | Record refused | `reason="private"` |
| More than 4 deletion requests a minute from one session, or 60 with one ingest key | Request refused | `reason="rate"` |
| A declared event with a body, an attempt with events or an `exception.*` attribute | The body, events and attributes dropped, the record kept | `client_attributes_dropped` |
| An attribute that the event does not declare | Attribute dropped | `client_attributes_dropped` |
| An enum value that is not in the list | Attribute dropped | `client_attributes_dropped` |
| A text value that looks like an e-mail address, a phone number, a card number (Luhn), an IBAN, an IPv4 or IPv6 address, or a run of 9 or more digits, or that is longer than `max-string` (64) | Attribute dropped | `client_attributes_dropped` |

An attempt span keeps only `moqui.attempt.task`, `.outcome`, `.reason`, `.steps`, `.backtracks`, `.revision`,
`moqui.input.count`, `.keys`, `.pointer`, `moqui.wait.ms` and `moqui.active.ms` (`session.id` too with
`session-id="true"`). A browser sends the page of an attempt and of an abandoned form (`moqui.screen.path`) for the server to
judge by; it is not stored with them. The Prometheus form has the names with `moqui_` and `_total`. The attributes that name a part of an app
(`moqui.ui.control`, `moqui.attempt.task`, `moqui.form.name`, `moqui.form.field`) keep a value only when it is shaped as a
name: letters, digits and `_ $ # . : / -`, from a letter or `_`, with fewer than 5 digits.

**What names the sender.** The server writes `user.id` and the visit on a browser's records, as on its spans, and
its own version as their `service.version`: a page's word for these is left out. An ingest key's records keep the resource
attributes they are sent with; the key says which source they are of. A key built into an app can be read by whoever has the
app, so take its records as any client's word: give each app a key of its own, marked **Client events only** (Monitor ›
Sources, `IngestKey.clientOnly`). The server then takes the declared events and attempts with it, and no other log record,
span, metric, annotation or report. Any other key works as before.

**Deletion.** A user who turns collection off has what was sent before deleted, in two ways:

- **By the user.** `set#ClientTelemetryLevel` with `off` deletes, before it answers, what every browser the user was signed in
  with sent: their client events and attempts, browser tracing and session replays, and the server's client events of
  their work. If that fails or takes too long, the setting is off all the same and the page says to save it again.
- **By a token.** A client sends a random `moqui.deletion.id` (16 to 64 letters, digits and dashes) with its records, on each or on
  their resource. One `moqui.telemetry.deletion_request` event with that token, at any level, has the server delete the
  logs and spans with it from the last 7 days and refuse later ones for 7 days (`client_deletion_requests` counts the
  requests). A record still in the export queue when the request comes is stored after it. A page keeps its token in the browser's
  `localStorage`, one for each user who signs in there; the Android shell keeps one for each account. Each sends the request
  when it learns that the user chose `off`, a page by the answer to its next batch, and collects with a new token if it is turned
  on again.

The Android shell's records name no user, so only their token deletes them: that happens when the app next comes to the front
and sees the choice, and again until the server took it. A level that an administrator lowers, or a preference of a
user group, stops the records and deletes none. What is made of the records stays and names no user: the errors' groups
(90 days, with a sample of the error), the hourly totals (90 days) and the daily ones made of them (`day-retention-days`, 730), and
the monitor's baselines and regressions. The server's own spans and logs of the user's requests stay for their retention.

**Rollups.** `rollup_TelemetryMetrics_hourly` writes hour metrics that outlive the events: `moqui.client.events` by
`service.name`, `service.version` and `event_name`, and `moqui.attempt.count`, `moqui.attempt.cost_ms` (a histogram of
the attempt's time) and `moqui.attempt.inputs` (of `moqui.input.count`) by service, version, task, outcome and reason. Each
has `moqui.people` in its `attributes`: the distinct users its records are of, counted then because the records are gone
later. A record with no user counts as nobody. A day has the highest number of its hours, so the least it can be. No shipped
dataset leaves out small groups of these totals.

**What each emitter sends.** No emitter reads a field's value, a key or a label. A control is named by its form and
field names, or by a link's last path step where that is a screen's name under `/apps` or `/qapps` (any
other link has no name). In a page, nothing is counted in a password or one-time code field, and a vault's pages do not load the script.

| Emitter | Level | Sends |
|---|---|---|
| Web page (`WebrootRum.js`) | `error` | The page's JavaScript errors (`exception.type`, `.message`, `.stacktrace`), and failed and timed-out attempts |
| | `interaction` | A `moqui.attempt` span from the first input in a form, or a click on a link or button, to the settled answer: no request open and no change to the page for 300 ms. A click that changes nothing and asks nothing is no attempt. It also ends on `pagehide`, Back or `attempt-timeout-seconds`. The span counts inputs (`input` and `change`), keys (`keydown`, count only), presses (`pointerdown`), requests (steps) and the wait for them. Requests of the attempt carry its `traceparent`, so the server's spans join its trace. Also `browser.user_action.click`, `moqui.user_action.frustration` and `moqui.form.abandon` (a form with input left by a route change, Back or `pagehide` with no submit) |
| Server, kept in its own search and not sent to `otlp-endpoint` | `interaction` | `moqui.form.validation` for each validation error when its frame ends: the form (or service), the field and the rule (`required`, `type`, `html`, a check's element name such as `text-length`, or `custom`), never the message. `moqui.search` for each search of a signed-in user's work outside the telemetry indexes: the index, the bucket of the result count (`0`, `1`, `2-10`, `11-100`, `>100`) and `moqui.search.partial` (the count is of bounded candidates), never the query; the bucket and `partial` are also on the span. `moqui.export` for each form-list rendered as a csv or xlsx document, with the format and the screen path |
| Android shell (`Measure.kt`) | `crash` | `app.crash` (`exception.type` is kept) and `device.anr` (opentelemetry-android) |
| | `error` | `app.jank` (slow frames) |
| | `interaction` | Rage taps (4 in 1 s within 50 dp) and dead taps (no draw past the press, window change or request in 3 s) on native views. Text fields, sliders, lists, the WebView (its page measures itself) and `FLAG_SECURE` windows are not measured. `Measure` can send attempts and `moqui.undo` too; no native screen does yet |

A page's level is `clientTelemetry.level` of its config (`optedOut` there: the user chose `off` themselves). With the level below `error` and RUM off, `qapps.xml` does
not load `WebrootRum.js`, so the page creates nothing and sends nothing. With RUM off and the level `error` or above
the server takes the page's errors, events and attempts, within the body and rate limits of `<telemetry><browser>`, and
no other span and no replay. The server writes its events only for a
signed-in user, at that user's level.

**Errors.** A client's errors are grouped into `otel_errors` as the server's are, by type, message and stack, with the
client's source: a page's JavaScript errors, `app.crash` by its `exception.type`, and `device.anr` by its event name
(it has no exception type). Monitor › Errors shows them with the server's.

**Datasets and the dashboard.** Four shipped datasets read the client records, each an alias of a telemetry index with a
row filter and the instance's `small-group` as its `minGroupCount` ([Small groups](#small-groups)). The Monitor dashboard `monitor-experience` (Client
experience) shows them: completion and the median time of ok attempts per task, completion by release, the attempts that
did not end ok by outcome and reason, frustration hotspots, and searches with no result by scope. It has no panel of crashes: the
Android shell's name no user, so their groups are nobody's and left out. See those in Monitor › Errors and in the regressions.
`experience-reliability` is for an app of your own that sends `user.id` with an ingest key.
SYSTEM_APP holds their artifacts (`org.moqui.report.dataset.experience-.*`). The files are in
`runtime/components/base/tools/report/`.

| Dataset | Reads | Groups by |
|---|---|---|
| `experience-attempts` | `otel_spans`, `name` `moqui.attempt` | task, outcome, reason, service, version |
| `experience-frustration` | `otel_logs`, `moqui.user_action.frustration` | `moqui.screen.path`, `moqui.ui.control`, `moqui.frustration.type` |
| `experience-search` | `otel_logs`, `moqui.search` | `moqui.search.scope`, `moqui.search.results` |
| `experience-reliability` | `otel_logs`, `app.crash`, `device.anr`, `app.jank` | version, event, `exception.type` |

### Private paths

A part of the site where nobody's browser is to report anything is named in the conf. The framework names none; a component
adds its own in its `MoquiConf.xml`, and each is beside the others:

```xml
<telemetry>
    <private-path path="/apps/village"/>
</telemetry>
```

It means that path and all below it, by whole segments: `/apps/villages` is another place. A path under `/apps` is meant
under `/qapps` and the other render mounts too, with a render extension (`village.qvt`) or without. The conf is read on each batch
and for each page.

- **On a private page** `WebrootRum.js` records no event, attempt, task, error, navigation, request or page load, and sends
  no `traceparent`. As the page comes to one, an open attempt, a form with input and a click that waits for its answer are
  forgotten, and the navigation that leads there ends without a record. A session replay stops, for the rest of that page
  load, and none starts on such a page. A page of another address with a private page behind it calls
  `moqui.rum.endReplay()` before it shows anything of that, which ends the replay in the same way.
- **On any other page** a request to a private path, a slow resource from one, a click on a link to one and an error whose
  message or stack names one are left out, as a private page can lie behind another.
- **The server** drops the same of what a browser sends, as a page's word is not enough: each span and log record with a private path
  in any text, the other spans of its trace in the same post, and a replay chunk whose address, or one its events give the
  page, is private. A client event or an attempt from an ingest key that names one is refused too. An attempt or an abandoned
  form that a browser sends without its page is refused, as nobody can tell where it was. All are counted as
  `client_events_refused{reason="private"}`. The server's own client events (`moqui.form.validation`, `moqui.search`, `moqui.export`) are
  not written in a request for a private path.
- **A visit** has the first address it asked for (`initialRequest`) and the page that led there (`initialReferrer`). Of
  one that is private it has the path alone, without its query and fragment, as these can name a room or a meeting. Each of the
  two is judged by its own path.
- **What stays:** the server's traces, logs and visits have the requests for these pages as they have every request, with the
  account and the time. A trace has the names of a query's parameters, and their values only with `query-values` `all`. For an id
  in a path that they should not hold, use a `token-path`
  ([Revision-Management](../data/Revision-Management.md#token-routes-and-the-public-shell)). Traces go after their
  retention days; visits are kept until days are set for the job `purge_Visit_daily` (0 at first, which keeps all), and
  then also as long as another record, such as a sign-in, refers to them.

## Turning it on and sampling

Telemetry is on by default in builds with the `telemetry` feature (`lite` and `enterprise` have it). The default conf,
with an `artifact` override and the receiver limits written out:

```xml
<telemetry enabled="true" sample-ratio="0" interval-seconds="60"
        root-sample-ratio="0.01" visit-root-sample-ratio="0.1" kept-trace-interval-seconds="3600"
        kept-traces-per-hour="4" kept-trace-spans="32" slow-statement-ms="10"
        span-retention-days="7" log-retention-days="7" error-retention-days="90"
        minute-retention-days="7" hour-retention-days="90" day-retention-days="730" annotation-retention-days="730">
    <artifact type="AT_ENTITY" spans="true" metrics="true"/>
    <artifact type="AT_SERVICE" sample-ratio="0.25"/>
    <metric name="http.server.request.duration" attributes="http.route,http.request.method,http.response.status_code"/>
    <receiver enabled="true" body-limit="4194304" requests-per-minute="600" concurrent-requests="8"/>
</telemetry>
```

- **`moqui_conf__telemetry__enabled=false`** turns it all off.
- **`sample-ratio`** (`telemetry@sample-ratio`, default `0`) is the share of traces whose child spans are all kept.
  At `0` (roots mode) request and job roots are kept (as the volume rules below sample them), and the child spans of a
  trace are kept only when the trace has an error or a slow root (over `slow-root-ms`, default 1000) or slow frame;
  the rest are dropped. At `1` every span is kept. The decision
  is made from the trace id and a key derived from the session cookie key, so the members of a cluster with the same ratio
  agree, and a caller does not choose it: neither the id nor the sampled flag of an incoming `traceparent` turns more
  tracing on. A service with another cookie key decides for itself.
- **Cost.** With telemetry on, a small service call costs about half as much again as with it off (about 10 → 14 µs
  after the review pass), and at full sampling a burst of requests can fill the queue on a Postgres store; larger
  screens dilute the fixed cost. Roots mode dropped nothing in the same burst. Raise the ratio for a development server, or for a while when you need full
  traces.
- **`artifact`** turns spans and metrics on or off per artifact type. Entity frames are off by default and screen
  content gets metrics only. `AT_TRANSACTION` is each transaction begun (not one joined): a span inside a trace,
  with its outcome, cache mode (`off`, `hold`, `read-through`), waited round trips and the transaction cache's counts
  (`moqui.tx_cache.held`, `memory_reads`, `db_reads`, `early_flushes`, `batch_statements`, `batch_round_trips`;
  [Services](../logic/Services.md#transaction-cache)), and the `moqui.transaction.duration` metric by `outcome` and
  `moqui.transaction.cache`; the dev conf (`runtime/conf/MoquiDevConf.xml`) adds content spans and entity metrics.
  Its `sample-ratio` (0 to 1) overrides the global ratio for that type's frame spans (and `AT_LLM` provider spans);
  roots and the tail rule are unchanged. A SQL span keeps its frame's decision, so a frame sampled by its type's ratio
  keeps its statements; other child spans follow the global ratio.
- **`metric`** sets the attributes kept on one instrument, replacing the global allow-list for it; `attributes=""`
  keeps none. Instruments without one keep the global list.
- **`operations`** chooses the business operations: `record="default"` (every call that owns its transaction),
  `"declared"` (only services with `operation`, or that a rule matches) or `"none"`, and `max-names` (500; later names
  are recorded as `other`). Each `<operation service="regex" name="..." ref="..." record="false"/>` rule applies to
  the services whose full names match; the first match wins, and a component's rule replaces the framework's of the
  same pattern. A service declares its own with `operation="order.place" operation-ref="orderId"`.
- **New fields.** A telemetry index whose mapping only gained fields gets their columns (Postgres) or properties
  (OpenSearch) added in place when the server starts; rows written before have them empty. Any other change to a
  telemetry mapping is refused, so history is never dropped.
- **Capacity:** `queue-records` (8192), `queue-bytes` (33554432), `tail-traces` (1024) and `tail-trace-spans` (512)
  on `<telemetry>`. A sixteenth of the queue is kept for request and job roots. `tail-trace-spans` is the spans one
  trace holds while its root decides, on the thread under an open root and in the export's buffer. Spans end children
  first, so a full buffer holds leaves when a long run's parents (its service frame, its transactions) end. Full, a
  span that is the parent of a held span, or one that failed or was slow, takes the place of a held leaf (a span no
  held span names as its parent), ordinary leaves before failed or slow ones, oldest first; any other span is dropped
  and counted. So a long trace keeps its frames' parents, with no orphan spans, and one that ends in a failure keeps
  it. A kept root records the spans of its trace dropped there, and the children the
  full export queue refused with it, as `moqui.trace.dropped_spans`, and Trace Detail then shows "At least N spans of
  this trace were dropped when it was recorded". The count is a lower bound: a span of a new trace past
  `tail-traces`, a buffer expired after 120 seconds, a span that ended after its root was decided and a span the queue
  refused before the export are counted only in the dropped counter. A bad value warns and keeps the default.
- **Volume.** The tail rule alone keeps every span of each failed or slow trace, and a root for every request and job
  run. A job that fails or is slow on each pass so stores hundreds of statement spans a run. These rules bound it
  (`telemetry/volume.rs`); `MoquiDevConf.xml` turns them off for development:
  - **`root-sample-ratio`** (default `0.01`): the share of fast, successful request and job roots stored, and of slow
    roots past their full trace, decided from the trace id. A failed root is always stored. Request counts read from
    spans are then a sample; the metrics (`http.server.request.duration`, `moqui.job.runs`) count every one.
  - **`visit-root-sample-ratio`** (default `0.1`): the same for a request root of a visit, which Visit List counts and
    Visit Detail lists: below `1` their counts and lists are a sample. Set `1` to store every one. A request that
    joins a caller's trace (an incoming `traceparent`) is stored, as it links the trace across services: each one of a
    signed-in user, and up to 120 a minute of others, past which their ratio decides.
  - **`kept-trace-interval-seconds`** (default `3600`): a failed or slow trace keeps its child spans only when no trace
    of the same root (kind, name and route with digits ignored, and failed or slow) did within the interval. A later
    one keeps its root and its failed and slow spans with their parents. **`kept-traces-per-hour`** (default `4`)
    bounds the traces kept whole in an hour across roots.
  - **`kept-trace-spans`** (default `32`): the most child spans a kept, unsampled trace stores: its failed spans
    first, then its slowest, each with its parents.
  - **`slow-statement-ms`** (default `10`): a kept trace that was not head-sampled leaves out its statement spans that
    succeeded faster than this. A head-sampled trace keeps every span.
  - A kept root counts what these rules left out of its trace as `moqui.trace.omitted_spans`. `0` turns the interval
    and statement rules off, and a ratio of `1` stores every root.
- **Retention** is per index and per metric granularity, in days; the `clean_TelemetryData_daily` job applies it and
  `rollup_TelemetryMetrics_hourly` rolls minutes into hours and days. A period's rollup has at most 100,000 series: what
  the others recorded is left out, and the log says how many and which sources sent the most. A period with more than
  2,000,000 rows gets no rollup, which the log says, and the periods after it go on. An unpartitioned table's rows are deleted in
  batches of `retention-batch-rows` (5000), each its own transaction, for at most `retention-max-minutes` (30) an index
  a run; the next run goes on. One statement over a large table outran the statement timeout and deleted nothing.
- **Day partitions** (Postgres search backend): `<search-facade><postgres partition-telemetry="true"
  partition-days-ahead="3"/>` makes new `otel_spans`, `otel_logs`, `otel_metrics` and `monitor_annotations` tables
  partitioned by UTC day (`<table>_p<yyyymmdd>`, with a `<table>_default` for rows of a day with no partition);
  `otel_metrics` is split by granularity first (`otel_metrics_minute`, `_hour`, `_day`), since each keeps for its own
  time. `otel_errors` is not split. Partitions are made from yesterday to the days ahead when a table is first used
  and by the retention job, which drops the days wholly past retention and then deletes the rows left. A table made
  before the option was on stays as it is, with a warning, until Monitor › Sources › Move telemetry tables into day
  partitions (`org.moqui.monitor.TelemetryServices.partition#TelemetryTables`) copies its rows into a partitioned table
  and keeps the old one as `<table>_unpartitioned` to drop.
- **`interval-seconds`** is for tests; the metric documents are minute documents.
- A screen with `track-artifact-hit="false"` records no artifact spans or metrics for itself and anything under it.
  Its request span is still written.
- `server-stats/artifact-stats` from older confs still applies, with a deprecation warning: `persist-hit` turns the
  type's spans on or off and `persist-bin` its metric. An explicit `telemetry/artifact` wins.

## OTLP in and out

**In.** `POST /v1/traces`, `/v1/logs` and `/v1/metrics` take OTLP/HTTP as `application/x-protobuf` or
`application/json`, gzip allowed, and answer as OTLP does, with partial success. In a build with the `grpc` feature
(every package), `<telemetry><receiver grpc-enabled="true">` enables OTLP/gRPC over HTTP/2.
In dev, set `OTEL_EXPORTER_OTLP_ENDPOINT=https://localhost:8443`,
`OTEL_EXPORTER_OTLP_PROTOCOL=grpc` and `OTEL_EXPORTER_OTLP_CERTIFICATE` to the absolute
path of `runtime/cert/dev-ca/ca.crt`. Other configurations can use the dedicated webroot
`grpc-listen-port` (4317 by default, while `grpc-listen-enabled` is true) on `grpc-listen-bind`, shared with PASS when
enabled.
The dedicated port uses TLS when the HTTPS listener has certificates, otherwise h2c.

- Each sender needs an ingest key: Monitor › Sources › Create key, which shows the token once. Send it as
  `Authorization: Bearer <token>` or an `api_key` header (gRPC metadata of the same names). A key names its source, which is recorded on everything it
  sends, and belongs to a user who must keep the `MONITOR_INGEST` permission. Keys expire (90 days by default) and
  can be revoked. They cannot sign in. Give a key that is built into an app **Client events only** ([Client events](#client-events)).
- Limits per `telemetry/receiver`: body size (4 MiB), requests per minute per key (600) and concurrent requests (8).
  Optional per-key adaptive load shedding (`shed-mode="off|shadow|enforce"`, `shed-cpu-trip`, `shed-cpu-release`,
  `shed-queue-trip`, `shed-queue-release`, `shed-step-seconds`, `shed-retry-after`) protects CPU and the telemetry
  queue by turning away surging keys with 503 (`UNAVAILABLE` on gRPC), `Retry-After`, and `X-Moqui-Overload: load-shed`
  before reading bodies or holding concurrency permits (`plans/proposals/Load-Shedding.md`). Receiver refusal and shed
  counters (`receiver_shed`, `receiver_shed_shadow`, `receiver_shed_bytes`, `receiver_shed_active_actors`,
  `receiver_refused_busy`, `receiver_refused_rate`, `receiver_refused_queue_full`) appear on `/metrics`.
  A server with no store for telemetry (search is not installed, or did not start) answers 503 with the reason, and
  logs a warning once, rather than taking records it would never write. Redaction runs before indexing, with one rule
  for sensitive names (`context/identity.rs`) for parameters, URL queries and attributes.
- Cumulative metrics (Prometheus style) become deltas through a bounded cache of the last point per series; a lower
  value or a new start time is a reset. Exponential histograms become deltas the same way, and are merged (scaled down
  to common buckets) for the hour and day rollups.
- External data lands in the same indexes, told apart by `service.name` and `service.instance.id`, so every screen
  works on it unchanged.

**Out.** `otlp-endpoint` (for example `http://collector:4318`) also sends everything to an OpenTelemetry Collector or
any OTLP/HTTP backend. `otlp-protocol` is `http/protobuf` (the default) or `http/json`, and `otlp-compression` is
`gzip` (the default, sent as `Content-Encoding: gzip`) or `none`. Each request groups its records by resource and
scope, and batches of one signal waiting in the queue are merged into one request of up to 2,048 records.
`otlp-headers` is a comma-separated `name=value` list; header values are never logged. The remote export runs on its
own thread with a bounded queue (8,192 records, 64 batches; 2 s connect and 5 s request timeouts), so a slow or down
collector drops and counts records (`remote_dropped`) and never holds up local storage. Local storage and the remote
export fail separately and are counted separately.

**Scrape.** `/metrics` answers Prometheus text (format 0.0.4) for `?format=prometheus` or a Prometheus `Accept`
header, and the plain `name value` lines otherwise. The text comes from a cumulative reader of this server's own
instruments, plus the pool, statement, guard and telemetry loss totals, and a `target_info` series with the resource.
After them come the metrics received over OTLP and from scrape targets: sums and histograms added up since start
(a monotonic sum is a `_total` counter), gauges at their last value, each labelled by its attributes and
`service_name`, `service_instance_id` and `source`. At most 5,000 received series are kept, of about 32 MB in all (33 KB
one). When they are full, a new series takes the place of one the same sender has not sent for an hour, or, from a sender
(an ingest key, a scrape target) with fewer than another, of the one updated longest ago of the sender with the most: so
each sender can have its share, and one alone can use them all. A series there is no room for, or a
family named like one of this server's own (so scraping this server's own `/metrics` adds nothing), is left out and
counted in `moqui_telemetry_received_series_dropped_total`. Points the queue refuses are not added, as their sender sends
them again. The last point of each cumulative series, from which the next one's delta is made, is kept under the same
rule: at most 20,000, of about 128 MB in all (134 KB one); one not sent for an hour is dropped. A received exponential histogram is merged at scale 0 and
written as a classic histogram, since the text format has no native ones: an `le` at the top of each populated bucket,
a power of two (`2^(i+1)` for positive bucket `i`, `-2^i` for negative bucket `i`, the zero threshold, `0`, for the
zeros), so the set only grows while the producer's scale is 0 or finer; past 160 populated buckets the series is
downscaled until it has at most 160 bounds. Each count is cumulative and counts only buckets wholly at or below its
bound, so the negative buckets and the zero count are in every bound above them and no bound counts a larger value; an
observation of exactly `-2^i`, which shares its bucket with values above it, is counted from the next bound up. A bound
below 1e-4 or from 1e21 is written with an exponent (`5e-324`, `1e+300`). `+Inf` equals `_count`. `_sum` is written
while every point of the series carried a sum (OTLP's sum is optional): once one did not, the total is unknown and
`_sum` is left out rather than written short. A point that does not parse, overflows, or changes a series between
classic and exponential is counted in the same dropped total. It has the same
address gate as `/health`, and a public site never takes either path.

**Pull.** Monitor › Checks holds two kinds of pulled telemetry, run by ServiceJobs each minute; each target or check
runs when its own `intervalSeconds` (60 by default) has passed, and a failure is recorded on its row and logged without
holding up the others.
- **Scrape targets** (`moqui.monitor.ScrapeTarget`, `scrape#Targets`, job `scrape_TelemetryTargets_minute`): a
  Prometheus-text or OpenMetrics endpoint, read with an optional bearer token (stored encrypted; sent over https, or to
  this machine itself) into `otel_metrics`
  with `source.id` `scrape:<targetId>`, `service.name` from the target (its `host:port` when empty) and
  `service.instance.id` `host:port`. Samples become OTLP points and pass through the receiver's decoder: counters and
  histograms are cumulative, so a series' first scrape is its baseline (not counted as loss) and later scrapes are
  deltas; a counter that goes down is a reset. A summary becomes a gauge per quantile plus `_sum` and `_count` counters.
  Each scrape also writes `up` (1 or 0), `scrape_duration_seconds` and `scrape_samples_scraped`. The body is capped at
  8 MiB and 10,000 points; NaN values and histograms whose buckets do not add up are skipped.
- **Synthetic checks** (`moqui.monitor.SyntheticCheck`, `run#Checks`, job `run_SyntheticChecks_minute`): an HTTP GET,
  HEAD or POST with an expected status (200 by default) and optional body text. Each run is the root of its own trace,
  `check <name>` with `moqui.synthetic.check`, `synthetic.check.id` and `synthetic.check.name`, kept and head-sampled
  whatever the sample ratio, with the request as its CLIENT child carrying `traceparent`, so a Moqui or other traced
  target joins the trace. A wrong status, missing body text or a transport error marks it ERROR. (When a check calls a
  page of this same server, that page's request span, unless sampled, decides the trace first and the CLIENT child is
  left out; the check span and the page's span are still kept.)
- The shipped `monitor-checks` dashboard shows runs and mean duration per check, failures, runs by status over time,
  and scrape targets' `up`. Targets and checks are set by a `SYSTEM_APP` user (`store#ScrapeTarget`,
  `store#SyntheticCheck`). They reach loopback and private addresses only with Private network Yes
  (`allowPrivateNetwork` Y; on an instance that is not production also when it is empty), which only a holder of
  `MONITOR_PRIVATE_NETWORK` sets or keeps while changing the URL; a link-local or cloud metadata address is never
  reached.

## Deploy markers and annotations

Annotations are change markers that time series panels draw as lines and bands: deploys, config changes, releases,
alert state changes and notes.

- CI posts JSON to `POST /v1/annotations` with an ingest key: `time` (default now), optional `timeEnd`, `source`
  (`deploy`, `config`, `release` or `user`), `text`, `tags`, and optionally `serviceName`, `instanceId`, `version`,
  `revision`, `dashboardId` and `panelId`. A `release` of this server's own service is refused: the server records its
  own releases at start. An `instanceId` that is an instance this server manages is taken only with that instance's own
  key, as its telemetry is. Received telemetry that names this server's own `service.name` is stored as
  `<name> (received)`, another service, so a sender cannot move the local service's regressions or releases.
- A signed-in user or a script with a login key can post the same to `/rest/s1/moqui/monitor/annotations`.
- Dashboards › Annotations lists them and adds notes by hand.

### Business events

A domain's event (a price list published, a promotion's dates, a fiscal period closed) is an annotation of source `business`,
which a dashboard over business data draws like any other marker.

- **Writing.** `ReportServices.create#Annotation` with `source: "business"`, `text` (a name of at most 255 bytes, never an
  amount), `time` (and `timeEnd` for a band), `organizationPartyId`, `event` (the event's type), and optionally `recordType` and
  `recordId` (the record behind it) or `link` (a path on this server). It needs the artifact
  `org.moqui.report.annotation.business` (create), `ADMIN`'s; `MONITOR_INGEST` and the ingest keys do not write one. The owner
  of an event writes it from its own service after its commit, with authorization off (mr-mantle's
  `mantle.party.BusinessEventServices.record#BusinessEvent`, registered on commit by the publication, promotion and period close
  services, reads the marker from the stored record). With an `eventKey` and the same `time` the event keeps one marker.
- **Reading.** A domain registers a source: a `ReportAnnotationSource` enumeration whose `enumCode` is a dataset over the
  annotations (`indexName: "monitor_annotations"`) with the domain's row filter (mr-mantle's `mantle-business-events`, scoped to
  the viewer's organizations by `get#OrganizationRowFilter`). A dashboard with a panel over a business dataset reads each
  registered source as the viewer and adds its `business` markers to every panel: the dataset's own artifact and row filter
  decide, a source the viewer may not read adds nothing, and only `business` markers are taken from a source whatever its
  dataset says. A marker carries `event`, `organizationPartyId`, `recordType`, `recordId` and `link`; an app resolves the record
  to a screen by the viewer's own permissions. Technical dashboards show none, and the technical marker list leaves them out.
- The regression spec is `framework/test/ReportAnnotations.spec.js`.

## Monitor

Monitor is a section of the System app: `/apps/system/Monitor/<Screen>`, second in System's menu, opening on Overview.
It is mostly dashboards shipped from `tools/report/` and Explore presets. It has no grant of its own: a holder of
`SYSTEM_APP` uses it, and so reads the telemetry (traces with their users, logs, errors); the permissions named below
(`MONITOR_INCIDENT`, `MONITOR_REPLAY`, `MONITOR_SETTINGS` and the others) each gate one thing inside it. "Monitor › X"
is the short name of its screens.

The System home shows the shipped `system-home` dashboard as its Activity strip. To show another there, set
`screen-facade@system-home-dashboard` to that dashboard's definition id (a conf property, so System › Configuration or the
environment): it gets the home's period and, as its `instance` variable, this server. A reader who may not read it sees
the shipped one.

| Screen | What it shows |
| --- | --- |
| Overview | Request rate and duration, job runs, top error groups and telemetry loss |
| Operations | Business operations: runs ended, commits, rollbacks, retries and pending per operation, with average and p50/p95/p99 duration; outcomes over time, rollbacks and retries by operation, and duration percentiles. An operation narrows the dashboard to it |
| Services | Services, endpoints and instances (with version) as tables that narrow the dashboard when clicked; request rate, 5xx errors and duration percentiles over time; the busiest artifacts, linking to Artifacts |
| Traces | Requests (SERVER root spans) by default, or all spans, searched by service, span name (`*` wildcard), status, duration range, user and a query; TraceDetail draws the waterfall, span attributes, a flame graph of self time by span path, and the trace's logs, with a notice when the trace passes the display limit or its root counts dropped spans (`moqui.trace.dropped_spans`, under Capacity) |
| Logs | Explore over `otel_logs`: query, filters, paging both ways, context lines, a live tail, the trace link per line, CSV, and log patterns |
| Errors | Failed requests and jobs over time, error groups by fingerprint, then samples, the stack and their traces and logs |
| Compare | Two ranges or versions side by side: requests, 5xx errors and duration percentiles per `service.version`, and the documents |
| AI | Traces with LLM calls: calls, input and output tokens, models, providers, the slowest call and errors per trace, named by the agent, gateway or assist frame that made them; filters by provider, model, frame name and errors; links to TraceDetail (whose waterfall shows each call's model and tokens), the AI dashboard and System › LLM › Usage for cost |
| Metrics | A metric picker (statistic, including p50/p95/p99 from the buckets, and group by an attribute) over Explore on `otel_metrics` |
| Artifacts | Hits, total, min, max, average, p50/p95/p99, std dev, slow hits and last active minute per artifact, by type, sub type and name, plus the same stats over time |
| Sources | Ingest keys (a new key's token shows once, in a message; the log masks it), the latest data from each source, exporter status and loss counters |
| Checks | Synthetic checks and Prometheus scrape targets: add, edit, enable, run now, last result, and links to each check's runs and last trace, a target's metrics and the checks dashboard |
| Browser | Page loads and p75 largest contentful paint over time; slowest pages with p75 load, LCP, INP and CLS; in-app navigations; the browser's requests (p95 by path); JavaScript errors by page and type |
| Releases | With `MONITOR_INCIDENT`: each service's versions from its release markers, newest first, with the instances reporting each now, its open regressions and a link to Compare with the version before; ReleaseDetail lists the regressions (baseline and candidate values, change, confidence, severity, data quality, where) and the error groups first seen since the release |
| Incidents | With `MONITOR_INCIDENT`: open incidents (or all, or of a status or service), New incident; IncidentDetail shows severity, status, onset and the cause's status, the ranked causes with what supports and contradicts each (Confirm, Reject), one timeline (releases and changes, regressions, new errors, failing traces, missing telemetry, alerts, decisions, actions, verifications and notes, with links to traces and error groups), the recovery panel (the next safe action, its blast radius, why automation stopped, Approve and Refuse; actions with Mark done, Mark failed, Cancel and Revert) and the regressions |
| Media | The media helpers ([Media-Helper](../interfaces/Media-Helper.md#the-servers-side)), from `MediaServices.get#MediaStatus`: whether one answers (or why not: not installed, one without the `media` subcommand, `media@enabled` off, a build without media), the helper's and FFmpeg's versions, its decoders, encoders, presets and hardware video, the workers ready, the jobs running and waiting, done and failed, the last failures (when, why, the rule broken; never a path), the helper's log tail, and the `media` settings. Read only; the readiness check `media.helper` links here |
| Live location | How many location shares ([Maps, Live location](Maps.md#live-location)) are on now, how many of them have a guest link or a chat link (a share with both is in both counts), and how many end within the hour, from `LocationServices.get#LiveShareCounts`. Counts only: no share's owner, label, audience, link or position is read here, and no row opens a share. Read only |
| Recovery | The emergency stop, the recovery policies and adapters (changed with `MONITOR_RECOVER_ADMIN`), and the newest actions |
| Settings | Logging and telemetry settings with their on-disk values, changed for a while with `MONITOR_SETTINGS` ([below](#changing-settings-for-a-while)) |
| Replays | With `MONITOR_REPLAY`: session replays by user and visit, newest first; ReplayDetail plays one (rrweb's Replayer, with play, pause and seek; the terminal client lists its page and traces) and links the traces its page touched. The Visit screen links a visit's replays |

The Monitor screens built on Dashboards screens run the Explore and Dashboard transitions themselves, so trace, user,
export, inspect and tail links work for a holder of `SYSTEM_APP` without `DASHBOARDS_APP`; Log context and Compare are
mounted under Monitor for the same reason.

### Monitor's screens in other places

Some of what Monitor has also shows where its reader already is. Monitor's screen or dashboard stays the owner; none
of these copies it.

| From Monitor | Also in | How |
| --- | --- | --- |
| Settings | System › Configuration › Logging and telemetry (`/apps/system/Conf/Logging`) | The same screen mounted a second time; changing still needs `MONITOR_SETTINGS` |
| AI | System › LLM and Agents › Traces (`/apps/system/Llm/Traces`) | The same screen mounted a second time |
| The AI dashboard (`monitor-ai`) | LLM and Agents › Overview | Its `calls` and `tokens` panels over seven days, embedded |
| Artifacts (`monitor-artifacts`) | Tools › Service, a service's detail; Tools › Schema, an entity, while the entity artifact type's metrics are on | Its `activity` panel narrowed to that artifact (its hits over seven days), embedded, with a link to Monitor › Artifacts narrowed the same way |
| The database pool gauges | Tools › Database › Overview | The `system-db-pool` library panel over the last hour, embedded |
| Metrics, incidents, errors, checks, sources | The System home | The `system-home` dashboard embedded as the Activity strip, and the counts of Needs attention, each linking to its Monitor screen |
| Traces | System › Security, a user's detail | A link, Requests by this user |

The three embeds in Tools show only to a reader of the `otel_metrics` dataset (granted with System), since a user may
hold Tools without System; the screen checks before it embeds ([Embedding](#the-dashboards-app)). The System app's
Visit screens list a visit's requests from the request spans, and a job run links to its trace and its logs.

## Agent evals

System › LLM and Agents › Evals (`/apps/system/Llm/Evals`) tests an agent against fixed cases and scores what it does.
The entities are in `framework/entity/AgentEvalEntities.xml`, the services in `org.moqui.agent.AgentEvalServices`
(`AgentEval.js`), and the seed data (types, the built-in scorers, the jobs and the permissions) in
`framework/data/AgentEvalData.xml`.

- **Scorers** (`AgentScorer`) give an output a score from 0 to 1 and a reason, with a pass threshold. A *service*
  scorer is a service with `input`, `output`, `groundTruth`, `runId`, `metadata` and `config` in and `score` and
  `reason` out; Matches expected, Contains (the expected output's lines are phrases) and Called tool (its lines are
  tool names, checked against `AgentToolCall`) are built in. A *judge* scorer asks a model to grade by its rubric,
  with the model bound to the `eval-judge` feature (System › LLM) or `config.model`. A *human* scorer is scored by a
  person.
- **Datasets** (`AgentDataset`, `AgentDatasetItem`) are cases: an input, an expected output and metadata. Each change
  raises the dataset's version and keeps the old items, so an experiment's version stays as it ran. Runs › Save as a
  dataset item turns a real run into a case.
- **Experiments** (`AgentExperiment`, `AgentExperimentResult`) run each item, once per trial, through an agent (an
  `AgentRun` on the job surface as the user who starts it, through `start#AgentRun`: the agent must serve `job`
  and the user needs `AgentUse` and `AgentAdmin`) or a service (`input` and `metadata` in, `output` out). An item may be
  another user's message (a saved run, whose user the item's metadata names), so an agent run's writes are refused, not
  approved by the agent's tool policy, unless the starter sets `policyWrites` (Policy writes) to Y. A service target, and a
  scorer of another service, runs with authorization on as a person: the user who presses Start or Check now (which
  needs `MONITOR_EVAL_RUN`), and in the job the experiment's starter, signed in for it. The job
  `advance_AgentExperiments_frequent` (each minute) reads the runs that ended, scores them with the scorers attached
  to the dataset, and ends the experiment with its mean score and pass rate. At most 200 items × trials. Compare
  shows two experiments of a dataset item by item, worst change first.
- **Live scoring**: a scorer attached to an agent with a sampling rate scores that share of its completed runs
  (chosen by a hash of the run ID), from `score_AgentLiveRuns_frequent` each five minutes. Attaching one (`attach#Scorer`)
  needs `AgentAudit`, as does attaching a scorer of another service to a dataset; the attach keeps who made it, and a
  scorer of another service runs as them.
- **Scores** (`AgentScore`) say where they came from: an experiment, a live sample, a run scored from Runs, or a
  person's review. A scorer that fails stores a score row with its error, and the other scorers and items go on.

Scores are database rows, not telemetry: they are not on the OTel spans, and an experiment's runs are not linked to
their traces.

## The Dashboards app

Dashboards (menu index 96, `DASHBOARDS_APP`) holds the general tool.

- **Datasets** are what a query may read: a DataDocument (with its time field), an index-wide `index:NAME` dataset
  over every document type of an index, or a telemetry index. A dataset definition can add field defaults (unit,
  decimals, entity lookups, status and enumeration labels) and row filters. A lookup reads its label table (a
  product's name, a status or unit description) without an entity grant of its own: it only labels ids already in the
  authorized frame. So its `keyField` is the entity's single primary-key field and its `conditions` are plain
  equalities, it never reads a restricted entity or a view over one, and it never keys, shows or conditions on a
  password or encrypted field, nor on an account's identity field (`username`, `emailAddress` and the rest): `save#Definition` refuses another lookup, and a query leaves the field's values
  unlabelled, with one warning per dataset field (plans/archive/Security-Review.md SEC-TLS-82). `unitField` names the column an amount's unit comes from (mr-mantle's amounts use
  `currencyUomId`, with `USD` as the fallback `unit`): one currency in the frame is the field's unit, several give each
  row its own, and an aggregation without the column asks the same documents for their currencies, so a sum in one
  currency shows it and a sum across currencies shows a plain number.
- **A dataset's scope for a reader.** `get#DatasetScope` (`datasetId`) answers `scope`, a fingerprint of the rows of
  the dataset the caller reads: the SHA-256 of the documents their groups read and the row filter the dataset's policy
  builds for them (its `rowFilter`, its `contextFilters`, its `rowFilterService`'s answer), written canonically, so two
  callers with the same scope read the same rows (`crates/moqui-report/src/dataset_scope.rs`). Nothing of the filter is
  answered; a dataset a service makes answers `serviceDataset` and no scope, and one the caller may not read is
  refused as a query is. CalcGrid takes it into the scope of a data sheet over a dataset, which decides who shares a
  document's room ([CalcGrid and access profiles](Database.md#calcgrid-and-access-profiles)).
- **A dataset's parameters.** A service dataset (one whose `serviceName` answers a query with frames) is given the
  values a panel query names in `parameters`. Its body declares them in `parameters`, a list of at most 16, each
  `{name, label, kind, optional, choices}`: `kind` is `text` (the default) or `number`, `optional` true lets it be left
  out, and `choices` names a service the viewer calls for them, `{service, parameters, list, value, label}` (the
  service's parameters, the out-parameter that holds the list, and each item's value and label fields). `list#Datasets`
  answers each dataset's declaration (with `parameterChoices` true, each one's choices too, each choices service
  called once a listing for its parameters) and `get#Dataset` answers it with the choices; the definition editor asks for them, and both panel
  editors, the browser's and the terminal's, show a field for each parameter of the query's dataset, a select where it
  has choices, and take an emptied one out of the query (the terminal's adds the required ones to fill in when it adds
  `parameters`). Choices are read as the viewer, at most 500, by the viewer's own grant of the choices service (a
  screen's inherited grant does not call it); one that fails or that the viewer may not call gives none (the field is
  a text field). A declaration is presentation only: the service checks every value it is given. A saved dataset names
  only a choices service a shipped dataset names there with the same parameters, as its `serviceName`
  (`crates/moqui-report/src/parameters.rs`). The shipped `calcgrid` declares the document (its choices the CalcGrid
  documents the viewer reads, `list#Definitions`), the range or a chart of the document, and the access profile (optional, from
  `get#CalcProfiles`) ([CalcGrid and access profiles](Database.md#calcgrid-and-access-profiles)). A dataset without
  `parameters` is read and edited as before.
- **The dataset screens** (Datasets, with the hidden DatasetDetail, DatasetFields and DatasetView) are the
  [business datasets](#business-datasets)' list and stewardship: the datasets the viewer reads, and a steward's waiting
  for review, each with its state, source, scope, index and last build; a new dataset over a registered feed's document;
  one dataset for its steward (identity and scope, admission checks, Admit, Rebuild index, Retire, the definitions that
  use it); its document's fields and conditions; and its rows as the viewer reads them, with their export as CSV or
  JSON. Below the business list, where no app mounts the screen, Datasets shows Tools' other datasets: the telemetry
  indexes, the DataDocument indexes and the saved datasets that are not business ones, each opened in Explore, a saved
  one in the definition editor, with the fields of the one chosen. Their presentation is `tools/template/ReportDatasets.js`,
  which reads no entity: every read and write is a `ReportServices` operation called as the viewer.
- **Explore** queries one dataset: a query string (the Lucene subset), filter pills (pin, negate, disable, label),
  a field sidebar with top values, a count over time, the document table, Split to compare two ranges or filters,
  saved searches, and "add to dashboard". Each record shows the dataset's time field in the viewer's zone (UTC in an
  export). A service dataset, which answers a report query with frames, is not offered there; with only such datasets
  Explore links to Analysis.
- **Log patterns.** On a dataset with a `body` field (Monitor › Logs), "Show log patterns" groups the newest 1,000
  matching lines by template, after Drain: numbers, ids, hex and quoted text become `<*>`, lines of the same length and
  first word are compared word by word, and a line joins the closest template when at least half its words agree. Each
  pattern shows its count, share, most common level, latest time and newest line, and clicking it narrows the search to
  the pattern's constant words. Search highlights show in the row as marked text. The same grouping is the `patterns` transformation (`field`, `limit`, `buckets`) on a
  documents-mode panel query, which adds `first`, `last`, a `sparkline` of counts over time and the narrowing `query`.
  It reads at most 5,000 lines and keeps 200 patterns; the rest join an `(other)` pattern.
- **Dashboards** are panels and a layout. Panels run report queries (aggregations by role: metric, x-axis, split
  series, split rows), then transformations, then a visualization: time series, line, area, bar, stat, gauge, bar
  gauge, table, pie and donut, heatmap, state timeline, text and the trace waterfall. A bar panel with `horizontal`
  true (the editor's Bars across) draws its bars across, the categories down the side, as a CalcGrid bar chart's
  panel does ([CalcGrid and access profiles](Database.md#calcgrid-and-access-profiles)); the terminal draws bars as
  it always does. Variables sync to the URL as `var-NAME`, along
  with the time range (`now-6h`, `now/d`, `now-1M/M`, `now/fy`; `<report week-start fiscal-start-month
  fiscal-start-day/>` in the conf sets the week and fiscal year). Keys: `t-` zooms out, `t←`/`t→` shift the range,
  `e` edits, `v` views a panel, `i` inspects, `d k` toggles kiosk mode, and Esc leaves kiosk mode, then the single-panel
  view (in the TUI it closes the inspector first). Playlists rotate dashboards in kiosk mode for a wall display
  ([Playlists and the wall display](#playlists-and-the-wall-display)); a
  playlist of one dashboard loads it again at each turn, and `m-report-playlist` with `kiosk` (the `WallDisplay` page, which a shared device opens under BOSS Insights) offers no link out, retries a
  failed load at the next turn instead of pausing, and reloads the page (at most once a minute) when a load is refused
  (401, 403), so the server's plain refusal page replaces it, or when the playlist changed under it ([Shared devices](../security/Shared-Devices.md)).
  The time picker has quick ranges, the viewer's recent ranges and an absolute range. Each panel's menu has view,
  edit, share (a link with the time made absolute), explore, inspect, drill ([Drill](#drill)), duplicate, remove and
  new alert rule. `change#DashboardPanels` adds, copies, removes and places the panels of a dashboard of one's own: the
  panel's menu, Analysis and CalcGrid use it, and [Assist's tools](../ai/Assist.md#dashboards). A dashboard's owner shares it with a group from its Share dialog ([Sharing](#sharing)). The
  editor suggests visualizations from the query's or the data's columns. Tables can have footer calculations
  (computed from every row, not the ones shown) and sparkline cells; text panels take `${name}` variables and
  `${__from}`/`${__thru}`, escaped as text, and a data link takes `${__from}`/`${__thru}` too, so a drill-down (such as
  the Services dashboard's) keeps the range; a heatmap draws latency from histogram buckets (the Services dashboard has
  one). The TUI draws the same charts with block characters, formats currency, and has kiosk mode (↑/↓ go a panel at a
  time, PgUp/PgDn scroll) and auto refresh; `p` opens its time picker of quick ranges, `m` the selected panel's menu
  (Remove asks for a second Enter), and its editor lists the suggested visualizations first, with why. Its tables
  title a column by the field's `displayName` and right-align numbers; a panel's annotations are one folded line
  (`▸ 2 annotations`), which `a` on a single panel opens, each its time to the minute and its text; a panel that could
  not be computed says so in a line, its reason left to the inspector (`i`). Titles of
  dashboards, panels, rows, tabs and variables, and the widgets' own text, show in the viewer's language when the
  catalog has them (mr-l10n).
- **Repeats.** A panel, or a row or tab item, with `repeat: {variable, direction: "h"|"v", maxPerRow}` is copied once
  for each selected value of the variable (for All, each of its options), with the variable pinned to that value in
  the copy's queries, title and text. Repeats are expanded on the server, so the browser, the TUI and the print
  document get the same panels. The first copy keeps the panel's id, and the others are `<id>~<n>` (`<id>~<row>-<n>`
  inside a repeated row). The single-panel view and exports work on any copy, and edit, duplicate and remove act on
  the panel being repeated. A horizontal repeat in a grid places `maxPerRow` copies (4 by default) on each row and
  moves the items below it down. One repeat makes at most 24 copies and a dashboard has at most 100 panels; past
  either limit a notice says what was left out.
- **Funnel, node graph, flame graph and geomap.**
  - A funnel takes a category and a number, or a single row of numbers. Each step shows its share of the first step
    and of the one before.
  - A node graph takes `source`, `target` and `count` rows (and `errors` and `duration` when present). It draws
    layered nodes, with the edges that close a cycle drawn back.
  - A flame graph takes `path` rows (`a;b;c`) and a value. Click a frame to zoom into it.
  - A geomap draws points from latitude and longitude fields, sized by a value. Without those fields, it shades
    countries from a country field: a Moqui `geoId` (ISO alpha-3), alpha-2 or a numeric code. The outline is Natural
    Earth's 110m countries (`libs/naturalearth`, inlined into the print document). The TUI plots braille points over
    a land mask. For a viewer whose own grants open the Maps app, a country or a point opens Maps' Browse there
    (`appLinks.maps`; [Maps, From a dashboard](Maps.md#from-a-dashboard)), with a plain extent or point; in the TUI,
    `M` on a table row in table mode.
  - Two query modes over spans feed the first two:
    - `mode: "serviceMap"` gives the calls between services: a span whose parent is in another service, a CLIENT span
      to a database (`db:<system>`), and a CLIENT span to a `server.address` that no span answered.
    - `mode: "flame"` gives the self time of each span-name path.

    Both read at most the newest 10000 spans of the range, as the viewer, with the query string, filters and
    variables applied. Monitor ships a Service map dashboard, and Trace detail shows the trace's flame graph.
- **CalcGrid** (Dashboards › CalcGrid) is spreadsheets over the relational database, beside these tools over the
  search indexes: a document's data sheets are filled from entities, views and search datasets as the person who
  opens it, under an access profile whose grant carries entity filters
  ([CalcGrid and access profiles](Database.md#calcgrid-and-access-profiles)).
- **Git sync** (Dashboards › Git sync, `REPORT_GIT_SYNC_ADMIN`) keeps a definition folder (`body.folder`) in a
  directory of a git repository, `git://<repositoryId>/<path>/<id>.json`, one file per definition in the shipped
  format.
  - Saving a definition in the folder writes its file once the save commits.
  - A push or fetch to the repository's branch saves the files that changed, by their ids (the
    `FrameworkPullDefinitionGitSyncs` gitECA). The sync's own writes are not pulled back, and a file that already
    matches is skipped, so nothing loops.
  - Push now and Pull now are on the screen, along with the last push, the last pull and the last error.
  - Both run as the sync's user, so its git and definition rights apply: a definition another user owns is not saved.
  - A file that fails is named, and the rest still sync.
  - Deletes: each definition a sync wrote or read is tracked (`DefinitionGitFile`). A pull deletes a tracked definition
    whose file was removed (as the sync's user, so only one it owns and nothing still references); an untracked one is
    only listed, and a directory with no definition files deletes nothing. Deleting a tracked definition removes its
    file once the delete commits, and Push now removes any left behind.
- **Embedding.** `<report-embed definition-id="" panel-id="" from="now-7d" thru="now" variables="[map expression]"/>`
  places a saved dashboard, one of its panels or a library panel on any screen. It renders as the viewer, so a
  visitor who is not signed in (such as on a public site) gets nothing, and a definition the viewer may not read logs
  a warning and renders nothing. A definition the viewer may read over a dataset the viewer may not is drawn, each such
  panel saying "Not available: viewer may not read dataset …" (in the terminal "Not available: this panel could not be
  computed", the reason in the inspector): a screen that embeds for readers who may lack the
  dataset checks first (`list#Datasets` leaves out what the user may not read) and leaves the embed out, as Tools'
  service and entity detail do.
- **Reusing the dashboard list.** `Dashboards/Home.xml`'s links run through its own transitions (`dashboard`, `star`,
  `edit`, `new`, `explore`), so a screen that includes it takes them in with `transition-include`, as
  `Dashboards/Panels.xml` and BOSS Insights › Dashboards do. With no mount a dashboard then opens in that screen's
  sibling `Dashboard` screen, and editing and Explore open the Dashboards app; under a mount each goes where the
  mount's `reportLinks` send it ([below](#mounting-the-report-screens): in BOSS, Insights › Dashboard, its editors and
  Report builder › Explore), and a link the mount does not offer is not shown.
- **Definitions.** Dashboards, library panels, datasets, saved searches, alert rules and report schedules are JSON in
  `moqui.report.ReportDefinition`, with versions (diff and restore) and references (the "used in" lists, export and
  import). Components ship them as `report/*.json`, one file each with `id`, `type`, `title` and `body`; shipped ones
  are read-only until saved as a copy. A shipped alert rule is a template: it runs only once copied, which gives it an
  owner. The owner can delete a saved definition (`delete#Definition`; Delete on the Definition, Alerts and shared item
  screens) with its versions and an alert rule's state; a shipped one cannot be deleted, nor one that other definitions
  still reference (the error names them). Deletes are logged to `moqui.report.audit`. A definition is its owner's, and
  is read by one group beside them when it is shared ([Sharing](#sharing)).
- **Alerts.** A rule is a report query, a reduce to one value per series, and a condition (above, below, within or
  outside, with an optional recovery threshold). The `evaluate_ReportAlerts_minute` job runs each rule at its own
  interval, as its owner. States: Normal, Pending, Firing, Recovering, No Data and Error; missing or failed data never
  counts as healthy. A series missing for `pruneAfterMissing` evaluations in a row (10 by default) is removed, with a
  resolved notification if it was not Normal; a rule tracks at most 500 series. Contacts are the `ReportAlert`
  notification topic (or another), email through an `EmailTemplate`, and webhooks (which need `REPORT_CONTACT_ADMIN`;
  credentials come from server properties, never from the rule, and a webhook that sends any goes over https). A
  webhook with credential headers and an http address is refused at each send, as at a save, and tried again at the
  next: Monitor › Logs (and the server's log) has an ERROR line, `alert delivery failed`, that names the rule, the
  contact and the reason. Correct it where the contact is, in Dashboards › Alerts on the rule or the shared contact
  point (take it out and add it with an https address, or with no headers); for an address from a server property,
  change the property. Group wait and repeat are set per contact point.
  Contact points, silences and mute timings are set in the rule or shared as their own definitions (Dashboards ›
  Alerts), which rules name in `contactPointRefs`, `silenceRefs` and `muteTimingRefs`. A shared silence with matchers
  also mutes every rule whose owner may read it (the owner's own, or one shared with their group) and whose series
  labels match, referenced or not; one with no matchers mutes only rules that reference it. A delivery is sent at
  least once: the group's send is claimed (`AlertNotification.leaseExpireDate`, the claim's wall clock time plus the send bound, whatever the effective time) before it
  goes out and recorded as sent after, each committed on its own, so a retry after a failed state write does not send
  the same state again. A failed send gives its claim back for retry. A claim younger than five minutes is another
  evaluator sending: the group is not sent beside it, and the rule's state write leaves its row to that sender; an
  older one was left by an evaluator that stopped mid-send, and the group is sent
  again, so a stop at the wrong moment can send one twice but never loses one. A rule's query and deliveries
  run outside its lock, with rules evaluated on `alert-workers` threads (`<report>`, default 4). Relative ranges use
  the evaluator's effective time. State changes are written as annotations. mr-mantle ships a "Daily sales below
  floor" rule template.
- **Reports.** A report schedule is a `ScreenScheduled` with its report facts (definition, owner, delivery mode, cap,
  pause reason, revision) in the extension `moqui.report.ReportSchedule`: one or more dashboards, each with its own range and
  variables, rendered by the server's Chromium to PDF (`orientation` portrait or landscape, `layout` grid or rows,
  `appendix` for table data, `paper` letter or a4), a PNG inline in the email with a link to the live dashboard, CSV
  or xlsx: one CSV, or one sheet, per table panel (a dashboard with no table panel exports each panel with data), and
  a preview of several CSVs downloads as a zip. A CalcGrid document is scheduled the same way, as its workbook in Excel
  only (`render#CalcDocument`: the saved version with its data read as the owner, every formula calculated), with no
  picture inline. An empty report is skipped. Saving to a server location needs `REPORT_SAVE_LOCATION`. Dashboards › Reports previews and downloads a dashboard or report, opens the composer of a
  multi-dashboard report, links the playlists, and schedules a report in owner mode (`create#Schedule`: to one address
  line, a group or a server location, as its owner); the schedules themselves are on the delivery screens.
- **Analysis** builds an aggregate over a dataset from typed choices and saves it as a library panel
  ([Analysis](#analysis)). **Playlists** lists, makes and shares the dashboard playlists; one plays in the app
  (`Playlist`) or full screen and unattended (`WallDisplay`).
- **The delivery screens** (Scheduled reports, `Schedules`, with the hidden `ScheduledReportDetail` and `ReportDelivery`)
  are the viewer's side of [report delivery](#report-delivery). Schedules lists Mine (the schedules that go to the viewer
  alone, the owner-mode ones and the screen schedules they set up for themselves), Shared administration (the group
  schedules they own, for one who may deliver to others) and Received (the reports delivered to them, each with their
  own report rendered again), and makes a schedule: a dashboard or report the viewer reads, a timing and a format, for
  themselves or for people and groups, each checked by the engine. ScheduledReportDetail is one schedule for its owner:
  its timing and output, its recipients beside each one's result of the engine's check, the viewer's own preview, its
  runs, and Resume, Send now and Pause (an owner-mode schedule is paused, resumed and sent there, and its timing and
  output changed, its recipients, template and location kept as they were made).
  ReportDelivery is one run: what ran and each recipient's outcome for its owner (who retries the failed and
  reconciles the uncertain) and for the administrator (with its owner by name), a recipient's own delivery alone, and
  the same statuses as CSV. What a viewer is offered follows their own grant of each operation, so nothing is asked that
  would only be refused. Their presentation is `tools/template/ReportDelivery.js`, which reads no entity: every read and
  write is a `ReportServices` operation called as the viewer.
- **The alert screens** (Alerts, with the hidden `AlertRule` and `AlertShared`). Alerts is one list: All (every rule
  the viewer reads), Mine, Firing (those firing now, by `find#FiringAlerts`), Received (the rules that told them, with
  their own delivery) and Templates (the shipped
  rules, each copied to the viewer over a dataset they read), each rule with its kind (an operational rule tells
  contact points, a [business rule](#business-alerts) an audience), its condition, whom it tells and the most severe
  state of its series; pause, activate (which runs the rule's reading as its owner first) and delete, one rule or
  several; and below, the state of each series and the shared contact points, silences and mute timings. AlertRule is
  one rule, for anyone who reads it: the basis every rule has (its name, the query, the measure and its reduction, the
  condition and its timing), then whom it tells by its kind: an operational rule's contact points, or a business
  rule's audience (the owner alone, or people and groups, each with the result of the engine's check, in the app and
  at the account's address, and the group it is shared with) and each recipient's last delivery; either kind's
  silences, mute timings and shared items; and the state of each series as the viewer may read it. A rule's kind and
  state are the engine's (`get#AlertState`): no screen reads an alert instance. AlertShared is a shared contact point,
  silence or mute timing. Their presentation is `tools/template/ReportAlerts.js`, which reads no entity.

### Mounting the report screens

An app shows the Dashboards screens under its own root (BOSS Insights does: impl-insights P2,
[plans/archive/Admin-Screens-Down.md](../../plans/archive/Admin-Screens-Down.md) Track I), each in one of two ways:

- **By location**: a `subscreens-item` of the app names the Tools screen file. Every transition of the screen is then
  on the app's route, so this is for a screen with nothing that only an instance administrator may do, that no grant of
  the app names, and to which the app adds nothing.
- **Included**: a screen of the app's own includes the Tools screen (`include-screen share-scope="true"`) and takes in
  the transitions it wants (`transition-include`); a transition it does not take in does not exist on its route. The
  app's screen can then carry a grant of its own, set what depends on the request in its `always-actions`, and put its
  own parts around the Tools screen.

| Tools screen | How an app shows it | In BOSS Insights |
|---|---|---|
| Home (the list) | Included, with `definitionType` set; `dashboard`, `star`, `edit`, `new` and `explore` taken in | Dashboards |
| Dashboard | Included; `edit`, `setVariable`, `exportPanel`, `inspectPanel`, `duplicatePanel`, `removePanel` and `share` taken in; the app's screen sets `reportFixedVariables` | Dashboard, with the organization in scope and the measures' meaning around it; the Share dialog is the Tools screen's |
| Definition | Included, once for each editor; `save`, `copy`, `restore`, `delete`, `export`, `reference` and `dashboard` taken in (never `import`, unless the app mounts it); the app's screen sets `reportDefinitionTypes` and carries the authors' grant | DashboardEditor, PanelDetail |
| Panels | By location | Library panels |
| Explore | By location | Report builder › Explore |
| Split | By location | Report builder › Compare, hidden from the menu |
| Playlists | A screen of the app's own around its sections (`PlaylistsHeader`, the `Playlists` list, extended), with the page from `ReportPlaylists.js` `list()`; `createPlaylist`, `play`, `edit` and `sharePlaylist` taken in | Wall display (`Playlists`): the wall displays' share links, the devices showing each playlist and Register as display around the list |
| Playlist | Included; `data` taken in | the same screen, with a playlist chosen |
| WallDisplay | Included at the app's own location, with `data` taken in: a shared device's route group and its display account's grant name that location and that transition alone | WallDisplay, hidden from the menu |
| Drill | A screen of the app's own around its sections (`DrillUnavailable`, `DrillBreakdownRefused`, `DrillPanelBuckets`, `DrillBreakdownRows`, `DrillSourceRows`, the `Breakdown` form extended), with the page from the app's service over `ReportDrill.js` `view(request, options)`; it has no transition | Drill, hidden from the menu: the organization in scope, the cost filter, the measure's meaning and each record's Insights screen |
| Analysis | A screen of the app's own around its sections (`AnalysisSource`, `AnalysisRefused`, `AnalysisResult`), with the page and `saveAnalysis` from the app's services over `ReportAnalysis.js` (`fieldsOf`, `choicesOf`, `queryOf`, `resultOf`); Tools' `saveAnalysis` is not taken in | Report builder › Analysis, the author's and the steward's: the admitted datasets, the organization's calendar, Insights' reason codes |
| Datasets | Included; `createDataset` taken in (never `explore` and `definition`, the links of Tools' other datasets, which are not shown under a mount) | Report builder › Datasets, the author's and the steward's |
| DatasetDetail | Included; `storeDataset`, `admitDataset`, `retireDataset` and `rebuildIndex` taken in (never `definition`, the dataset in Tools' definition editor) | Report builder › DatasetDetail, the steward's |
| DatasetFields | Included; `storeFields` and `storeConditions` taken in | Report builder › DatasetFields, the steward's |
| DatasetView | Included; `exportDocuments` taken in | Report builder › DatasetView, the author's and the steward's |
| Schedules, ScheduledReportDetail, ReportDelivery | By location, the three under one parent whose `always-actions` add the recipient cap to the policy (`policyWith`, below) | Scheduled reports › Schedules (the default), ScheduledReportDetail and ReportDelivery, every Insights user's to open |
| Alerts | Included; `copyAlert`, `pauseAlerts` and `deleteAlert` taken in (never `evaluate` and `deleteShared`, Tools' own, unless the app's rules have contact points) | Business alerts › Rules (the default), every Insights user's to open |
| AlertRule | Included; `recipientChoices`, `storeAlert`, `storeAudience`, `pauseAlert`, `testAlert`, `copyAlert` and `deleteAlert` taken in (never `addContact`, `addSilence`, `addMute`, `removeItem`, `addRef`, `removeRef` and `evaluate`, unless the app's rules have contact points); under the same parent as the list, whose `always-actions` add the recipient cap | Business alerts › AlertDetail |
| AlertShared | Not shown by an app whose rules tell an audience | (none: `alertShared` is null) |

The dataset screens link each other as siblings (`../DatasetDetail`, `../DatasetView`, `../DatasetFields`,
`../Datasets`), so an app shows the four under one parent with these names; they open a dataset in Explore by the
mount's `explore` link, as a link of their own and not a transition, so an app takes in nothing for it. The delivery
screens link each other as siblings too (`../Schedules`, `../ScheduledReportDetail`, `../ReportDelivery`); every
transition of theirs is on the app's route, and each reads the mount's policy, never the request (below). The alert
screens link each other by the mount's `alerts`, `alertRule` and `alertShared` links, as links of their own and not
transitions, so an app's two screens need not be named as Tools' are (Insights: `Rules` and `AlertDetail`). The
playlist screens link by `playlists`, `playlist` and `wallDisplay`, and Drill and Analysis by `drill`, `analysis`,
`dashboard` and `panel`, the same way. A screen of the app's own around a Tools screen's sections (`section-include`,
`form-list extends`) sets what those sections read under the same names (`playlistView`, `drill`, `analysisView`),
from the Tools module or from its own service, and adds its own parts: a record's row links the screen the app gives
it (`recordUrl`), a list gains the app's columns. The other
Dashboards screens (Reports, Annotations, Git sync, Log context) are not shown by an app: Reports, Tools' own desk
with the owner-mode schedule form, is linked from Schedules only where there is no mount. The screens run under the app's authorization;
using them needs no `DASHBOARDS_APP` or `REPORT_DATASETS_ADMIN`, only the ReportServices operations a capability uses
and each dataset's own artifact.

The app's root sets, in its `always-actions` so that the transitions read them too:

| Context | What it does |
|---|---|
| `reportLinks` | Where each report link goes, as screen URLs: `dashboards` (the list), `dashboard`, `definition` (the editor), `panel` (the library panel editor), `explore`, `split`, `playlists` (the list of playlists), `playlist` (where one plays in the app), `wallDisplay` (the page one plays on full screen), `analysis`, `alertRule`, `logContext`, `import` (where definition import returns), `share` and `drill` (the drill screen, which each panel's menu offers as Drill, in the browser and the terminal: it opens the screen with `definitionId`, `panelId`, `from`, `thru` and `variablesJson`). Without a mount the screens keep Tools' own (`//apps/dashboards/...`; the list opens a dashboard in its sibling `Dashboard`); under a mount a key the map leaves out or sets to null is not offered: no editor hides New, Edit, the panel menu's Edit and `e`, and Explore's Save; no `split` or `logContext` hides Explore's Compare and Surrounding entries; no `import` hides import; no `drill` hides the panel menu's Drill, no `wallDisplay` Play full screen, no `analysis` Drill's Open as analysis; a `share` (the screen the app shares in; Tools names none, and shares on Dashboard and Playlists beside the editor's group field) hides the editor's group field and the editor's save keeps the saved group, whatever group is posted. `alertRule` is where a rule opens, for anyone who reads it (the alerts a user receives link it), so a mount names it for every user; a panel's New alert rule is offered there only where the policy lets the viewer set one (`features.alert`). `alerts` (the alert list) and `alertShared` (a shared contact point, silence or mute timing) are where the alert screens link each other. `schedules` is the list of scheduled reports, which CalcGrid's Schedule opens for a saved document with `definitionId` (it preselects the document), to a viewer who may schedule for themselves; with none CalcGrid offers no Schedule |
| `reportPolicy` | What the app's policy is for the report screens it shows (the table below). Data only: a screen shown under a mount still asks its service, and the service decides. An area of the app adds to it for the screens below it by setting it again in its own `always-actions`, from `ReportMount.js`'s `policyWith(fields)` (the root's map with the area's fields): a field that costs a read the root should not make on every request, as the recipient cap of the area that delivers |
| `reportFixedVariables` | Dashboard variables the app fixes, such as the organization in scope: a viewer's `var-` parameter, carried value or panel export and inspect variables never replace one, and it is shown as a constant (set by the Dashboard screen's own `always-actions` when it depends on the request) |
| `reportHiddenComponents` | Components whose shipped definitions the dashboard list leaves out, and the schedule list does not offer or take for a new schedule (Insights: `tools`, the telemetry dashboards) |
| `reportDefinitionTypes` | Set by an editor's screen in its `always-actions`: the definition types it offers, and the only ones its save and copy take |

`reportPolicy`'s fields, each with what Tools' own screens do, which is also what a mount gets for a field it leaves
out, but for the features: a mount offers one only when its map says so.

| Field | What it is | With no mount | Read by |
|---|---|---|---|
| `features.alert` | Whether the viewer may set an alert rule here: new, copy, change, pause, activate and delete. Every such transition of the alert screens refuses without it, and none is offered | true | Alerts, AlertRule, AlertShared (every transition that writes); Dashboard (a panel's New alert rule) |
| `features.share` | Whether the viewer may share a dashboard or a playlist of their own here. The share transitions refuse without it, and no sharing is offered ([Sharing](#sharing)) | true | Dashboard (`share`), Playlists (`sharePlaylist`), Analysis (`saveAnalysis`, for a group named) |
| `range` | `{from, thru}`: the range a screen opens on when the request names none; the wall display's range, whatever its request names | `now-7d` to `now` | Dashboard (and its panel export and inspect), Explore (and its tail), DatasetView (and its export), Playlist (and its `data`), WallDisplay (and its `data`, always), Drill, Analysis (and `saveAnalysis`) |
| `datasetIdPrefix` | What the id of a dataset created here starts with, before the form's short name. The engine creates a dataset only under an id whose own update artifact the creator holds, so the prefix names what the app's stewards are granted and gives no right | none | Datasets (`createDataset`) |
| `datasetScopeLabel`, `datasetScopeHelp` | The words of the dataset forms' scope field; the `rowFilterParameters` entry it is sent in is the scope policy's own, from its registration ([Business datasets](#business-datasets)) | "Scope field", "The field that carries each row's scope; the policy's own when left empty" | Datasets, DatasetDetail |
| `recipientPermissionId` | The permission a person holds to be proposed and accepted as a recipient: the schedule and alert screens ask `find#ReportRecipients` with it for the choices and again, in the transition, for the people a save names, and refuse the save when one is not among its holders | the engine's own rule (an active internal account) | Schedules (`createSchedule`, `recipientChoices`), ScheduledReportDetail (`storeAudience`, `recipientChoices`), AlertRule (`storeAudience`, `recipientChoices`) |
| `reportEmailTemplateId` | The `EmailTemplate` every save of a report schedule here is sent with to `store#Schedule` | the engine's (`DASHBOARD_REPORT`, or the one the schedule has) | Schedules (`createSchedule`), ScheduledReportDetail (`storeSchedule`, `storeAudience`) |
| `alertAudience` | `{topic, emailTemplateId, detailLink}`: the fixed parts of an alert rule told to an audience of users and groups. A mount that names it tells every rule set there to an audience: each save writes the three from the policy (the template where email is a channel) and drops any contact point; a rule there watches a panel's saved query, never one typed; only business rules are listed and opened; and contact points, silences, mute timings, shared items and Evaluate now are not shown | null: a rule's kind is the engine's, an operational rule has contact points and a business rule the audience it is given, on the engine's own topic | Alerts, AlertRule (every save, copy and activation) |
| `shareGroups` | `[{value, label}]`: groups a definition is offered to be shared with beside the viewer's own, by the app's words for them (its wall displays). Being here gives no right: such a group is offered, and taken by `save#Definition`, only for a viewer whose own grant holds its share artifact ([Sharing](#sharing)) | none | Dashboard (`share`), Playlists (`sharePlaylist`) |
| `recipientCap` | The most recipients a group delivery is saved and checked with, sent with every save to `store#Schedule`, which refuses a larger audience and holds the cap under the instance ceiling; and written into the audience of an alert rule at every save, which `save#Definition` checks the same way. Added by the area that delivers (`policyWith`), not by the root | the engine's (50, under the ceiling) | Schedules (`createSchedule`), ScheduledReportDetail (`storeSchedule`, `storeAudience`, and the audience shown), Alerts and AlertRule (every save of a rule told to an audience, and the audience shown) |
| `calendar` | `{timeZone, weekOffset}`: the zone a time grain's buckets are cut in and a week bucket's offset (the engine's `time_zone` and `offset`), in the query Analysis builds, runs and saves. The root's is that of the scope it knows; a screen of the app's own with a scope choice of its own passes its own (Insights' Analysis: the chosen organization's) | the viewer's zone, the instance's week | Analysis (the result and `saveAnalysis`) |
| `calcProfile` | The access profile CalcGrid reads under here ([CalcGrid and access profiles](Database.md#calcgrid-and-access-profiles)). Naming one gives no right: the engine checks that the viewer holds it | none: the viewer chooses among the profiles they hold, and with no mount the Tools app's own access | CalcGrid |
| `calcDocuments` | Whether CalcGrid keeps documents here. A mount's `false` leaves opening files and Save to Files: the transitions that list, open, save, share, delete or put a document on a dashboard refuse, and none is offered | true, also for a mount that leaves it out | CalcGrid, Assist's sheet tools |

`tools/template/ReportMount.js` is the one reader of the two maps: `state()` gives `{mounted, links, policy}` in a
screen's actions, every link key present (null when not offered) and every policy field with its default, and
`url(key)` is a transition's response, the mount's screen or Tools' own. `policyWith(fields)` is the root's policy with
an area's fields added, for the area to set as `reportPolicy`; with no mount it is null, so an area adds to a mount and
never makes one. A screen never reads `reportLinks` or `reportPolicy` from the context itself. A value that is not a map
is a mount with nothing in it: no link is offered and no feature.

**The policy is not authority, and a request cannot stand in for it.** The roots set or null the maps in
`always-actions`, which run before every transition too, so what a screen or a transition reads through the module is
the mount's, whatever a request sends. Where a field says what a save may hold, the transition that saves reads it
there and never takes it from its parameters, and that transition is the only way to the operation for the app's
users: a service is reached from outside the server only through a screen's transition, a REST resource that names it
(`tools/service/moqui.rest.xml` names the query, document and dataset reads and the annotation write, no schedule
operation) or an agent tool row that opts it in (none does); an app's users hold no grant on Tools' own routes; and an
app that adds a screen, a resource or a tool over one of these operations owes the same reading of its policy. So for the delivery screens: the recipients a schedule names are accepted by
`find#ReportRecipients` under the mount's permission in `createSchedule` and `storeAudience`, before `store#Schedule`,
which then checks each one's scope; the template and the recipient cap are put on the request by the same
transitions and by `storeSchedule`, a posted `emailTemplateId` or `recipientCap` being no parameter of theirs; and a
definition of a hidden component is refused by `createSchedule`. For the alert screens: every transition that sets a
rule (`storeAlert`, `storeAudience`, `pauseAlert` and `pauseAlerts`, `copyAlert`, `deleteAlert`, `testAlert`, and
Tools' own) first asks the policy's `features.alert`, so a user whose grant opens the engine's `save#Definition` for
another purpose (in BOSS, a dataset steward) sets no alert through the app; under a mount that names `alertAudience`
the same transitions write the audience's topic, template and link and the recipient cap into the rule at every save
and take no query, contact point, topic, link or cap from the request; and the people and groups an audience names,
and the group a rule is shared with, are accepted by `find#ReportRecipients` under the mount's permission in
`storeAudience`, before `save#Definition`, which then checks each one's scope for an active rule. For sharing:
Dashboard's `share` and Playlists' `sharePlaylist` first ask the policy's `features.share`, so a user whose grant
opens the engine's `save#Definition` for another purpose (in BOSS, a steward or a distributor) shares nothing through
the app; the group posted must be one the transition offers (the viewer's own, or one of the policy's `shareGroups`
that the viewer may name), and `save#Definition` then asks the same of the group itself, whatever the policy lists:
a group the saver belongs to, or one whose share artifact their own grant holds. For the wall display: the range of
its page and of its `data` is the policy's, and `from` and `thru` are no parameters that are read. For Analysis: the
calendar of a time grain's buckets is written into the query by the screen's own actions and by `saveAnalysis`, and no
parameter names it. What does not depend
on the mount is the engine's own, checked whatever calls it: the owner, the group a definition is shared with, the
group delivery artifact for anyone but oneself, each recipient's scope fingerprint at the save, at a resume and before
each message, and the cap under the instance ceiling.

Dashboard sends the links to the browser and the terminal as the dashboard's `appLinks`, server paths beside
`screenUrl` (`definition`, `panel`, `explore`, `alertRule`, `dashboard`, and `drill` where there is a drill screen), and
Explore's count over time carries its own `explore`; the panel menu, the `e` key, Explore from a panel, a filter outside
a dashboard and the duplicate and remove posts use them, and a dashboard without them uses Tools' screens. Under a mount
the editor's dataset choices are the datasets the author may read (`list#Datasets`, each dataset's artifact), a new
panel starts on the first of them, and Explore and Split open on one of them. A viewer who reads no dataset, and asks
for none, is told so by Explore and Split, which then query nothing (under Tools too), where they would open on a
telemetry dataset and show its refusal. A panel the viewer may not read (a dataset refused, a failed query) says "Not
available" with the reason, never "No data". Saving a definition still checks every dataset it references as the
author, so a copy of a dashboard over a dataset the author may not read is refused until the dataset is granted.

Request parameters are names in a screen's context, so these names are set only by screens: Tools' Dashboards and
Monitor roots set all five to null, and a mount sets each in `always-actions`, its root's or those of the screen that
reads it.

The mount's root grant is inherited by the screens it mounts (impl-admin F34): deny, on the screens of an area only some
groups use, the root's groups and grant the others there, and take in only the transitions the area needs. An
inheritable `AUTHZT_ALWAYS` on a screen passes every deny below it, including the engine operations' own, so grant such
an area with `inheritAuthz="N"` on the screen and on its transitions by name (`AT_XML_SCREEN_TRANS`, `<screen>/<transition>`,
as BOSS Insights' editors): a transition not named is refused, and each engine operation is checked by its own grant. A
grant names the app's own screen, never a Tools location, which would open the screen in the Dashboards app too. The
regression spec is `tools/test/ReportMounts.spec.js`, over the test mount `tools/test/screen/ReportMount.xml`: the
links, the policy and its defaults under the mount, with no mount and with a forged request parameter, and, read from
the screens' sources, that both Tools roots null the five names and that no screen reads the two maps but through the
module. The dataset screens under a mount (the id prefix, the scope field's parameter and words, the transitions an app
does not take in) are held by the app's own spec through its route (mr-boss `test/Insights/InsightsDatasets.spec.js`),
and with no mount by the cargo tests that render them (`tools_screens.rs`, `monitor_tui.rs`). The delivery screens are
held the same way: under a mount by mr-boss `test/Insights/InsightsDelivery.spec.js` (the recipients kept to the
permission's holders, the template and the cap of every save whatever is posted, a hidden component's dashboard and
Tools' owner-mode form refused or absent on the app's route and taken on Tools' own), with no mount by the cargo tests,
and the operations they read and write by `framework/test/ReportAudience.spec.js`. The alert screens likewise: under a
mount by mr-boss `test/Insights/InsightsAlerts.spec.js` (a save refused to a user without the alert feature who holds
the engine's save, and taken for one with it; the topic, link and cap of every save whatever is posted; an audience
kept to the permission's holders, the viewer's own groups and the cap; Tools' contact point, silence, mute timing,
shared item and evaluation transitions absent on the app's route and taken on Tools' own), with no mount by the cargo
tests, and the engine's rules by `framework/test/BusinessAlerts.spec.js`. Sharing, the playlists, the wall display,
Drill and Analysis likewise: the share feature and the groups a share takes by `tools/test/ReportMounts.spec.js`
(under the test mount) and by mr-boss `test/Insights/InsightsDashboards.spec.js` and `InsightsWallDisplay.spec.js`
(a distributor's share refused and an author's taken; the wall displays' group taken from the author alone; the
device's route, which opens the app's wall display and nothing of Tools'), Insights' drill and analysis around the
Tools sections by `InsightsRecords.spec.js`, the screens with no mount by the cargo tests, and the group rule of
`save#Definition` and `find#ShareGroups` by `framework/test/ReportAudience.spec.js`.

### Business datasets

A dataset definition whose body says `"signal": "business"` (over a DataDocument, `documentType`) is a business dataset, kept
by `crates/moqui-report/src/business.rs` (BOSS impl-insights P3, INS-03):

- **Admission.** It is read only once admitted (a `moqui.report.BusinessDataset` row with `admittedDate` and no `retiredDate`),
  except by its steward, who holds the dataset's update artifact (`org.moqui.report.dataset.<id>`, action update; `ADMIN` holds
  all through `REPORT_DATASETS_ADMIN`). Until then a reader's query is refused "dataset … is not admitted", so a panel over it says
  "Not available", never "No data". `store#BusinessDataset` with `admit` admits it only when three checks pass: its document is in
  a registered DataFeed (a `DataFeedDocument` row), the document's index is built (and not older than its last field or condition
  change), and its `rowFilterService` is a registered scope policy. An admitted dataset whose definition no longer binds a
  registered policy is read only by its steward again, and so is one whose body names an `indexName` or a `serviceName` (a
  business dataset reads its one document). `find#BusinessDatasets` reports each dataset's state
  (admitted, review, retired, unavailable) and checks live; `validate#BusinessDataset` gives one dataset's checks to its steward.
- **Scope policies** are services registered as `ReportScopePolicy` enumerations (`enumCode` the service): the framework's
  `ReportUserGroups` (`get#UserGroupRowFilter`, rows whose field is one of the viewer's groups) and Mantle's `MantleOrganization`
  (`mantle.party.PartyServices.get#OrganizationRowFilter`, the viewer's organizations). A `rowFilterService` is called with
  `userId`, the dataset's id and the dataset's `rowFilterParameters` (such as `{"organizationField": "vendorPartyId"}`), so one
  policy serves every dataset by naming its field; a registered policy runs without a grant of its own (it is the engine's,
  reviewed code), any other with the viewer's. Its filter is added before documents, suggestions, value counts, aggregations,
  panel exports and playlists alike, so a dashboard's variables or a query's `ignoreVariables` cannot widen it. A
  registration also names the policy's scope parameter, the `rowFilterParameters` entry in which a dataset names the field
  that carries a row's scope, as the enumeration's `optionValue` (`groupField` for `ReportUserGroups`): the engine answers it
  as each dataset's `scopeParameter`, and the dataset forms send their one scope field under it, whichever policy is
  chosen. A policy that registers none is asked for no field.
- **Stewardship.** `create#BusinessDataset` (a dataset over a registered feed's document that a group of the creator's
  reads, with a registered policy, owned by the steward, waiting for review; its creator holds the dataset-save artifact `org.moqui.report.dataset` and the update artifact
  of the dataset named, so a steward granted the datasets of a name pattern creates only under it, whatever id a caller
  sends; a saved dataset's body changed any other way, by `save#Definition`, a copy, a restore, an import or
  a git pull, returns it to review, and deleting the definition deletes its admission), `store#BusinessDataset` (title, time field, policy and parameters of a saved dataset, which return
  it to review; a shipped dataset's definition is its component's; steward; admit; retire; `expectedVersion`),
  `store#BusinessDatasetFields` (plain field paths only, no expression, secret or encrypted entity field; unique names; removing or renaming a field
  any definition over the dataset names is refused with those definitions' names) and `store#BusinessDatasetConditions` (a field of
  the document and an operator of the list, never a post-query expression). A field or condition is revised or removed only
  by the dataset that added it, never one made with the document or in Tools; a dataset whose definition is saved with
  another document, or deleted, has added nothing any more. Both change the document every dataset over it reads, so they need the
  steward to steward each other dataset over it too. `index#BusinessDataset` rebuilds the dataset's
  document of its feed only (`index#DataFeedDocuments` with the document), for its steward, recording the time and count. A
  create and a change of fields or conditions need the steward's groups to read the document (`DataDocumentUserGroup`). An
  application grants its readers each dataset's artifact (view) and its documents' `DataDocumentUserGroup` rows; admission does
  not grant.
- **The document is read through its dataset.** A dataset that is not a business one (a DataDocument by its id, an `index:`
  alias, a definition without the signal) over a document some business dataset reads is opened only to a holder of that
  dataset's update artifact who also holds the update artifact of the document by its own id
  (`org.moqui.report.dataset.<document>`; `ADMIN`), so a view grant on such an artifact, by pattern or by mistake, reaches no
  unfiltered rows, and neither does a steward's own dataset: a steward granted the datasets they name by a pattern reads a
  business document through a business dataset and its registered policy only ([Dataset aliases](#dataset-aliases)).
- **What the screens read** beside these is two operations in `framework/service/org/moqui/report/ReportReads.js`, so that
  a screen an app shows under its own root reads no entity. `get#BusinessDataset` answers one dataset as
  `find#BusinessDatasets` does, to a caller who reads or stewards it (any other dataset, and one that does not exist, is
  "not available"), and to its steward also its document's `fields` and `conditions` and the definitions over it that the
  caller reads (`uses`; `usesAvailable` false when they could not be listed); a reader gets the dataset alone.
  `get#BusinessDatasetOptions` answers what a dataset form offers: the registered `policies` with their `scopeParameter`
  and the `operators` and `functions` a steward may use, to any signed-in caller, and `canCreate` (the dataset-save
  artifact by the caller's own grant) with, only then, the `documents` of registered feeds (never a telemetry index). It
  takes nothing from the request. Both are granted with the other `ReportServices` operations (`DASHBOARDS_APP`'s
  pattern); an app grants them to the groups that list datasets.
- The regression spec is `framework/test/BusinessDatasets.spec.js`.

### Dataset aliases

A dataset definition may read a source that has a dataset artifact of its own, under a filter the definition chooses: a
telemetry index (`"indexName": "otel_logs"`, or the index named as its `documentType`), or a business dataset's document
without the business signal. The alias's own artifact says nothing of the source, and an application may grant it by a name
pattern to whoever saves datasets, so the engine asks for the source's own artifact (`crates/moqui-report/src/alias.rs`), when
the definition is saved (`save#Definition`, a copy, a restore, an import, a git pull) and each time it is read:

- **A telemetry index** (`org.moqui.report.dataset.otel_logs`, view; `SYSTEM_APP` and `REPORT_DATASETS_ADMIN` hold them).
  The saver must hold it. A reader reads the alias when they hold it themselves, or when the definition's owner does: the
  owner is asked at each read, in a context of their own, so an alias an administrator saves and shares is a narrowed view
  for readers who do not hold the index (a registered annotation source's dataset, for one), and it stops answering when its
  owner loses the grant, when the owner's account is closed (disabled for good or past its end date, as their session and
  schedules stop), or when the definition is handed to an owner without the grant. `transfer#DefinitionOwner` hands an alias
  on only while the owner it leaves holds the index, so one that has stopped answering is not opened again by the grant of
  whoever takes it; left behind, it answers a holder of the index only. A definition a component ships
  (`report/*.json`) is that component's reviewed code and is read by its own artifact, as mr-mantle's
  `mantle-business-events` is. An alias still needs a row filter in its definition, and a dataset has no field list: a
  reader of the alias reads each matching line whole.
- **A business dataset's document** (`org.moqui.report.dataset.<document>`, update): the saver and every reader, shipped
  or saved, beside the alias's own update artifact (above). No owner's holding opens it to others: a business document is
  read by others through an admitted dataset. A definition that says `signal: "business"` with no registered scope policy as
  its `rowFilterService` is held to this too, saved and read: the signal alone does not let its steward read the document
  unfiltered before admission.

A row written past the save (an entity write, an older row) is held to the same rule when read. The rule's unit tests are
`alias_tests.rs`; the refusals, saved and stored, are a feature of `framework/test/BusinessDatasets.spec.js`.

### Semantic guards

What a business dataset's `fieldDefaults` declare about a measure decides which aggregations of it mean something; the engine
refuses the others with a coded reason, for every caller (a panel, Explore, `run#Query`, an alert, a schedule, a drill). A
dataset that is not a business one is read as before.

| Declared on a field | Refused | Until |
|---|---|---|
| `unitField` (an amount's currency, a quantity's unit) | `UNIT_MIXED`: a sum, average, least or greatest over records of several units (it was shown without a unit) | the query groups by the unit field (a terms aggregation of it above the amount, not beside it), or is filtered to one unit; a count of the field is in no unit; a measure the owner converts to one unit has a fixed `unit` and no `unitField`. Rows grouped by the unit are not added again: `subtotals`, a footer total (`totals`), or a `reduce`, `groupBy` or `pivot` step that adds across the unit is `UNIT_MIXED` too |
| `ratio: {numerator, denominator}` (a stored rate) | `RATIO_AGGREGATE`: a sum or an average of it | the group's rate is computed from the summed numerator and denominator (a calculate step) |
| `nonAdditive: [dimension, ...]` (a balance or snapshot) | `NONADDITIVE`: a sum across one of the dimensions | each is a group of the query, or pinned to one value by a filter |

A document query returns a page: when more records match than were read, the result carries a `bounded_result` notice with
`returned` and `total` (`sourceCount` stays the engine's own count of what matches), and a total, a `reduce`, a `groupBy` or a
`pivot` of those rows is refused (`BOUNDED_RESULT`).

A dataset whose definition says `rows: "restricted"` gives its readers aggregates only: its records (`query#Documents`, a
query of mode `documents`, a top-hits aggregation, a drill's records) need the artifact `org.moqui.report.rows.<id>` (view),
and are refused with `ROWS_RESTRICTED` otherwise. The rules are in `crates/moqui-report/src/semantics.rs`; the regression spec
is `framework/test/ReportDrill.spec.js`.

### Small groups

A dataset definition with `minGroupCount` (a whole number of people, or `telemetry/client@small-group` for that
setting's) shows groups of the records of at least that many people only (PR-8). The people are the distinct values of its
`minGroupField` (`user.id` when it names none); a record with no value there is of nobody and does not fill a group. It is read in `resolve_dataset` (`crates/moqui-report/src/lib.rs`) and holds for every caller of a query:

- A bucket of a terms, date, histogram, range or filters aggregation, or a filter aggregation's one group, of fewer
  people is returned with its key, `doc_count` null and `suppressed: true`; nothing under it is returned. The result
  has a `small_groups_suppressed` notice with the number of groups.
- When the records of fewer people match the whole query, it returns no frame, only the notice.
- A terms aggregation by the user, the visit, the session or the deletion token is refused: its keys would say who.
- Its records are not listed: a `documents` query, `query#Documents`, a top-hits aggregation, a graph and a drill's
  records are refused.

The shipped experience datasets take `telemetry/client@small-group` (5), and `cases` sets 5, by its `actorKey`. What the
Android shell and other senders with an ingest key send without a `user.id` counts as nobody's, so a group of only their records is
always left out there; read these in Explore, or by the regressions. The number of people is the search store's distinct count, which
OpenSearch gives exactly for numbers this small. It hides one answer's small groups and not what two answers tell
together: whoever may ask the dataset freely can compare a total with and without a filter. So who may query these
datasets (`SYSTEM_APP`) is what keeps them, and the small groups keep a dashboard from showing one person's day by accident.

### Cases

The `cases` business dataset (`tools/report/cases.json`) is the event log of cases, for process mining, with no table of its
own: each `statusId` change of a case entity, from its `moqui.entity.EntityAuditLog` rows. Its document is
`MoquiCaseEvents` (index `moqui_cases`) in the `MoquiCases` feed, both in `ReportSetupData.xml`. The feed's receive
service, `receive#CaseEvents` (`crates/moqui-report/src/cases.rs`), is the dataset's indexer: `index#BusinessDataset` of
`cases` rebuilds the document, and each batch is completed before it is indexed.

```xml
<telemetry><cases enabled="false">
    <case entity="mantle.order.OrderHeader" key="orderId"/>
</cases></telemetry>
```

It is off by default: with `enabled` false nothing is indexed, so the index is not built and the dataset cannot be
admitted. A component adds its case entities in its `MoquiConf.xml`; each needs `enable-audit-log` on its `statusId`.
Changes of other entities are dropped.

| Field | From |
|---|---|
| `caseType`, `caseId` | `changedEntityName`, `pkPrimaryValue` |
| `fromStatusId`, `toStatusId`, `endDate` | `oldValueText`, `newValueText`, `changedDate` |
| `activity` | `fromStatusId→toStatusId` (`→Open` for a first status) |
| `startDate`, `waitMs` | the case's change before, and the time since it |
| `allowed` | a `StatusFlowTransition` from the old status to the new one has it; a first status is allowed |
| `loop` | the case was in `toStatusId` before |
| `actorRole` | the primary user group of `changedByUserId`: of the user's memberships in force, the earliest, by group id between equals, not `ALL_USERS`. The user id is never indexed |
| `actorKey` | a digest of `changedByUserId` with a key of the server, to count the people of a group with; empty for a change of nobody. After a rotation of the server's keys index the dataset again |

Its readers are the business dataset's: it is read once admitted, or by its steward. The shipped definition scopes rows by
`ReportUserGroups` on `actorRole`, so a reader sees the changes made by the groups they are in. An application that wants
another scope ships its own business dataset over the document with its own policy. Groups of the changes of fewer than 5
people are suppressed. The rule tests are `cases_tests.rs`; the host test is `tests/it/report_cases.rs`.

### Drill

`ReportServices.get#Drill` goes from a value of a saved panel to a breakdown and the records behind it. The request names a
definition the viewer reads (`definitionId`: a dashboard with `panelId`, or a library panel), one of the panel's queries
(`queryReference`, its index, 0 by default), the `range` (or `from`, `thru`), the dashboard's `variables`, the buckets chosen
(`selectedBuckets`: `field` and `value` as the panel showed them), an optional `breakdownDimension` and a page. It never takes a
query, a dataset, an entity or a service.

- The engine reads the definition as the viewer and runs the panel as its dashboard does: variables fill the saved variables
  only, and each dataset's artifact, admission and row filter apply again.
- Each chosen bucket's predicate is taken from the panel's own result, where the engine recorded it, so an "Other" bucket is
  everything but the buckets shown and a missing bucket the records without the field. A bucket that is not in the result is
  refused.
- The answer is the saved query narrowed by those predicates: `selected`, `panelFrames` (the panel's result, whose buckets may
  be chosen), `dimensions` (the dataset's aggregatable fields), `breakdown` (the saved measures by one of them, or `refused` with
  a guard's reason), and `rows` with `columns` (the query's time, groups and measured fields), `total` and `bounded` (a page is
  a sample). A page holds at most 100 records and the pages reach the first 10,000; past that the viewer chooses a bucket or
  a shorter range.
- A viewer who reads the dataset's aggregates and not its records gets `rowsAvailable` false with `rowsReason` and no record
  (nothing is fetched). A panel the viewer cannot read, or whose value is not an aggregate of a dataset, answers `available`
  false with its reason.

Dashboards › Drill (`tools/screen/Dashboards/Drill.xml`, hidden from the menu, with no transition) is its page, opened
from each panel's menu: the panel's buckets to choose from, a breakdown by one more of the dataset's dimensions (or
why the guards refuse it), and a page of the records with the query's own columns, a sample when more match; back to
the dashboard, and on to Analysis over the same dataset. `tools/template/ReportDrill.js` `view(request, options)` asks
the engine as the viewer and presents its answer; under a mount the default range and the fixed variables are the
mount's (`reportPolicy.range`, `reportFixedVariables`). An app with business parts of its own shows the screen's
sections in a screen of its own and calls `view` from its service with its parts as `options`, each decided by the
service and never by a request: `fixedVariables` (its scope), `range`, `permitted` (which fields a viewer may see as
a column or a dimension), `row` (what it adds to a record's row: `recordUrl` and `recordParameters`, the app's screen
for the record) and `carry` (further parameters its links keep). A mount that names no `drill` link offers none. The
code is `crates/moqui-report/src/drill.rs`; the regression spec is `framework/test/ReportDrill.spec.js`.

### Analysis

Dashboards › Analysis (`tools/screen/Dashboards/Analysis.xml`, `tools/template/ReportAnalysis.js`) builds an aggregate
over a dataset the viewer reads from typed choices: the dataset (`list#Datasets`), how a measure is aggregated (count,
sum, average, least, greatest, distinct values) and of which number field, up to two groups, a time grain (day to
year), one equality filter and the range. No query language is added: the choices become the engine's own query, each
field checked against the dataset's fields (`get#Dataset`, with what the dataset's definition declares of each: its
unit field, a ratio, the dimensions it is not added across), and `run#Query` runs it as the viewer. The result shows
each bucket with its measures and units, the engine's count of the records behind them (never the number of rows
shown) and its notices; what the [semantic guards](#semantic-guards) refuse is shown as its reason ("Not a meaningful
result"), and nothing is computed around it. Save analysis (`saveAnalysis`) runs the choices again and saves them as
a library panel the viewer owns (`save#Definition`: an ordinary panel, which the definition editor then refines),
private or shared with a group offered to them ([Sharing](#sharing)), and optionally placed by reference on a dashboard
of their own; it is offered to a viewer whose own grant opens the save where there is a panel editor. Under a mount
the default range and the calendar of a time grain's buckets are the mount's (`reportPolicy.range`, `calendar`), read
by the screen and by the transition, never from a request. An app with business parts of its own (which datasets are
offered, who may build one, a scope choice with its own calendar, reason codes) shows the screen's sections in a
screen of its own, with the page and the save from its own services built on the module's `fieldsOf`, `choicesOf`,
`queryOf(choices, source, bucketParameters, deny)` and `resultOf`.

### Sharing

A definition has one owner and at most one group (`userGroupId`): the group reads the definition, and nothing else.
Each of its members still reads a dataset by their own grant and row filter, so a share never gives data.

- **The group rule is `save#Definition`'s**, whatever saves (a screen, a copy, a restore, an import, a pull): the group
  is one the saver belongs to by a membership of their own (never the implicit `ALL_USERS`), or one whose share
  artifact, `org.moqui.report.share.<userGroupId>` (update), the saver's own authorization records hold, with nothing
  inherited from the screen or service that asks. Any other group is refused (`SHARE_GROUP_UNAVAILABLE`). A group the
  definition already has is kept by a later save without being asked again, so an owner who left a group still saves
  their definition. `ADMIN` holds `org.moqui.report.share.*` (`REPORT_SHARE_ADMIN`); an app grants the artifact of a
  group no person is in to those who share with it (BOSS Insights: its wall displays' group, to its authors).
- **`find#ShareGroups`** answers the groups the caller may share with, by name: their own (`own` true), and of the
  `groupIds` named those they may share with by the artifact; a group named that is neither, or does not exist, is in
  `refusedGroupIds`. It grants nothing.
- **On the screens** (`tools/template/ReportShare.js`): Dashboard's Share dialog (`share`) and Playlists' Share a
  playlist (`sharePlaylist`) are offered to the owner of a saved dashboard or playlist: one of the groups
  `find#ShareGroups` answers (their own, and the mount's `reportPolicy.shareGroups` they may name, by the mount's
  words), or none to make it private again. The transitions hold the mount's `features.share` first and refuse a
  group they do not offer; the engine's save then checks the owner, the version the dialog read and the group. With no
  mount a viewer shares with a group of their own there, and the definition editor has its group field too, where
  `ADMIN` names any group; under a mount that names a `share` link the editor keeps a definition's group as it is.
  Analysis' save shares its new panel the same way.

### Playlists and the wall display

A playlist is a report definition of kind `playlist`: one to fifty dashboards in an order, each shown for five to 3600
seconds. Three screens (`tools/template/ReportPlaylists.js`):

- **Playlists** (in the menu) lists the playlists the viewer reads, each with its dashboards, its seconds and the group
  it is shared with; makes one (`createPlaylist`: dashboards the viewer reads, saved as their own; it is ordered in the
  definition editor), for a viewer whose own grant opens the save where there is an editor (the transition refuses
  where the mount gives none, `reportLinks.definition` null: the engine's save alone would not hold it, since an app
  may grant the save to users who author nothing); and shares one
  ([Sharing](#sharing)). A playlist opens in Playlist or, by Play full screen, on WallDisplay in a window of its own.
- **Playlist** plays one in the app, for whoever sits at it: the dashboards in turn in kiosk mode over the request's
  range (the mount's when it names none), each also opened on its own. Its `data` transition answers the dashboard at
  an index of the stored playlist, rendered as the viewer.
- **WallDisplay** plays one unattended, on a page of its own and not the app shell: standalone, its html is a bare
  document (no navigation, menu, account or instance header) that loads the client's files and mounts the screen's
  qvt render as an island, `m-report-playlist` in kiosk mode. What an unattended browser may not choose is not taken
  from its request: the range is `reportPolicy.range` (Tools' seven days with no mount), never `from` and `thru`; only
  a dashboard of the stored playlist is rendered, by its index; a panel's failure is shown as "not available" with
  its text in the log, with no query inspection; any failure answers one fixed sentence; the screen has no transition
  but `data`, and nothing writes. Everything runs as the viewer: a dashboard they may not read is left out and logged
  by name.

A wall display on a [shared device](../security/Shared-Devices.md) is an app's: the app includes WallDisplay in a
screen at its own location with `data` taken in, and the device's route group and its display account's grant name
that location and that transition alone, so the Tools file opens nothing for a device and nothing else of the app
does either; the framework puts the registered playlist over whatever the browser asks for; and the app's root sets
the range for a device's request. The display account reads a playlist and its dashboards when they are shared with
a group it is in, which no person is in: its owner shares them there by the group's share artifact
(BOSS Insights: `BOSS_INSIGHTS_DISPLAY`, the mount's `shareGroups`, the route group `INSIGHTS_PLAYLISTS` over
`Insights/WallDisplay`).

### Report delivery

A schedule renders as its owner. A **business schedule** sends that result to another user only when it is what that user
would see, and to each recipient in a message of their own. A schedule is a business one when `store#Schedule` saved it (its
`deliveryMode` is `personal` or `group`) or when its definition reads a business dataset or any other dataset whose rows
depend on the viewer (one with a `rowFilterService` or `contextFilters`, such as a business events dataset over the
annotations), whatever wrote its row: one made by `create#Schedule`, or by an entity write, is held to the same check at each
run. A technical schedule (telemetry and other datasets that give every reader the same rows) is delivered as before, in
owner mode, to one address line.

- **The scope fingerprint.** A user's fingerprint for a definition is a hash of what they read of the definition and of
  everything it references (each dashboard and library panel, read or not), the documents of each dataset they may read, each
  dataset's resolved row filter (`rowFilter`, `contextFilters` and the `rowFilterService`'s answer, in a form that does not
  depend on the order of its values) and, for a dataset whose records are restricted, whether they hold them. What a
  dashboard reads without naming it counts too: the telemetry dataset of a query that names none, the change markers
  (`monitor_annotations`) and, over a business dataset, each registered source of business events. It is computed in
  a context of its own signed in as that user, so a screen's inheritable grant or a disabled authorization never enters it.
  Two users are owner-equivalent when their fingerprints are equal. A policy that names the viewer's own groups
  (`ReportUserGroups`) gives users of different groups different filters, so different fingerprints; a policy that answers the
  organizations a user works in gives every user of those organizations the same one. A definition over a service source is
  not comparable (the service decides its scope in its own code), so it goes to its owner alone. A CalcGrid document
  reads its data sheets through the entity facade, or a dataset's through its query as the reader: its part of the
  fingerprint is the user's CalcGrid scope (`get#CalcScope`: their current access, time zone, and each data sheet's
  source, columns and the entity filters' condition with its values, or a dataset's sheet's row-filter fingerprint
  from `get#DatasetScope`, [CalcGrid](Database.md#calcgrid-and-access-profiles)), and its schedules are always
  business ones. Without CalcGrid in the build it is not comparable.
- **`check#ReportAudience`** answers, for a definition the viewer would own a schedule of, each proposed recipient's result:
  the named users and the members in date of the named groups, each `eligible` or not with a `reasonCode` and a `reason` in
  words: `not-shared` (the definition, or a dashboard or panel it uses, is not theirs to read: its owner shares it),
  `scope-differs`, `not-comparable`, `denied-source` (the owner does not read a source), `inactive`, `external`,
  `no-address`. A reason never says what the other user holds. Recipients other than the viewer need the artifact
  `org.moqui.report.delivery.group` (`REPORT_DELIVERY_ADMIN`, `ADMIN`'s; an app grants it to its distributors).
- **`store#Schedule`** creates or changes a business schedule its viewer owns, delivered by email only (no save location). The
  server sets the mode: `personal` when the owner is the only recipient, `group` otherwise, with its recipients in
  `moqui.report.ReportScheduleRecipient` (each a `userId` or a `userGroupId`). An active group schedule is saved only when every recipient passes
  (`RECIPIENT_REFUSED`, naming each with its reason code; a group's member without an address or an active account is not a
  refusal, they are skipped at each run) and the audience is within the cap (`RECIPIENT_CAP`). The cap is `recipientCap`, 50
  without one, held under the instance preference `report.groupRecipientCeiling` (Admin's, 200 by default). A change needs
  the revision read (`expectedRevision`, `STALE_REVISION`). `pause#Schedule` resumes a group schedule only when its recipients
  pass again. An owner-mode schedule (made by `create#Schedule`, with no `deliveryMode`) changed with no recipient list is
  changed in its timing and output alone (cron, render mode, skipping when empty, subject and dates, at the revision read):
  its definition, recipients, template and location are kept and it stays in owner mode. Sent recipient lists make it a
  business schedule.
- **A run** opens a `moqui.report.ReportOccurrence` (a cron occurrence keyed by the schedule and the cron instant, or a Send
  now), pins the owner, the schedule's revision and the definition's version, and for each recipient, just before their
  message: checks the lease, the owner and the schedule again, computes the recipient's fingerprint again, and sends one
  message to their one address, or records why not. Each recipient has a `moqui.report.ReportRecipientDelivery` row: `sent`
  with its message id, `skipped` with a safe reason (`scope-differs`, `inactive`, `no-address`, `over-cap`,
  `owner-unauthorized`, `delivery-blocked`, `schedule-changed`, `removed-audience`), `failed` (`transport-failure`,
  `source-failure`, or `not-sent`: the message was refused before it reached any transport, such as no From address, no
  mail server or host, a body or attachment that could not be made, or no recipient in the server's allowed domains,
  which send#EmailTemplate answers as deliveryOutcome `not-sent`) or `uncertain` (the transport does not know whether
  the message was accepted, or the mail call failed with no answer: errors it added alone never make a delivery failed).
  One recipient's failure does not stop the others. An occurrence that runs again (a run that ended before its
  schedule's last run time was kept) sends to nobody whose delivery is `sent` or `uncertain`. One render serves every
  recipient of a locale (`renderCount`): they share the definition's version and the fingerprint. A data export's
  message carries its files; a PDF's or a picture's also the dashboard inline.
- **No row keeps a report.** An occurrence and its deliveries are evidence: who, when, which revision and version, what state
  and which reason code. `find#ReportOccurrences` lists the viewer's own schedules' occurrences as status and counters; with
  `received` the deliveries to the viewer; with `administrative`, for a holder of `ADMIN_TRANSFER_VIEW`, every owner's, without
  titles. `get#ReportOccurrence` answers each recipient's outcome to the schedule's owner (and to that administrator), and to
  a recipient their own delivery alone. `get#RecipientReport` renders a delivered report again as its recipient, and only
  while their fingerprint is still the one the delivery was sent under (`scope-changed` otherwise); another user's delivery
  id is refused as one that does not exist.
- **Retry.** `retry#ReportRecipients` sends again to the failed deliveries named, for the schedule's owner, at the
  occurrence's revision read, with each recipient checked again; a sent delivery is never replayed, and a schedule or
  definition changed since the occurrence is refused (`DEFINITION_CHANGED`: send a new occurrence). An uncertain delivery is
  never retried blind: `reconcile#ReportRecipient` records what a person found (sent, or failed and so retryable).
- **Ownership.** A business schedule whose owner is disabled or gone pauses (`pausedReason` `owner-disabled`) at its next
  run. `find#OwnedSchedules`, `pause#OwnedSchedules` and `transfer#DefinitionOwner` carry the owned-resource contract of
  `org.moqui.admin.IdentityServices` for an account's lifecycle: the user's own, or another user's for a holder of
  `REPORT_OWNER_CHANGE` (`ADMIN`'s). A transfer hands one schedule, with its definition and the dashboards, reports, panels,
  datasets, CalcGrids and searches it references which the leaving owner owns (an alert rule stays its owner's until
  `transfer#AlertRuleOwner`, which pauses it), to an active internal user who may store a schedule, reads every source and, for a group
  schedule, may deliver to a group (`NEW_OWNER_REFUSED` otherwise). The schedule stays paused (`transfer-pending`) until the
  new owner resumes it, which checks the recipients against the new owner's fingerprint; nothing is sent meanwhile, by Send
  now or a retry either. The caller of these gains no report data.
- **Screen schedules** (a `ScreenScheduled` with a `screenPath` and no `ReportSchedule`) render as their user. One that
  names a `userGroupId` is sent to the group only when its screen path is registered as a `ReportLegacyAdapter` enumeration
  (`enumCode` the path), then one message a member, and only to members the saved find is shared with; without a
  registration the group is not sent to and the user's own delivery continues.
- **What the screens read and write** beside these (`framework/service/org/moqui/report/ReportReads.js` and
  `ReportWrites.js`), so that the [delivery screens](#the-dashboards-app), which an app shows under its own root, touch no
  entity:
  - `find#ReportRecipients` answers who may be proposed and accepted as a recipient, to a caller who may deliver to
    others (`canDeliver`: the group delivery artifact by the caller's own grant): a page of the active internal accounts
    by name (`users`: `userId`, `username`, `name`; `term` searches the full name and the username, ignoring case), the
    caller's own groups (`groups`, never `ALL_USERS`: a delivery goes to a group its owner belongs to) and, of the
    `userIds` and `groupIds` named, which may be recipients (`selectedUsers`) and which may not (`refusedUserIds`,
    `refusedGroupIds`). With `permissionId` only the holders of that permission are proposed and accepted, which is how
    an app keeps its reports to its own readers (`reportPolicy.recipientPermissionId`). The caller is always accepted;
    a caller who may not deliver to others is answered no account and no group and every other name refused. Being
    accepted grants nothing: the engine checks each recipient's scope.
  - `find#ScreenSchedules` answers the screen schedules the caller set up for themselves (the caller as `userId`, no
    report definition), each with its saved find's description and whether the group it names is sent to
    (`groupAdmitted`); `store#ScreenSchedule` changes such a schedule's timing, format, skipping when empty, active
    interval, subject (plain text: one that holds an expression is refused, since the subject is expanded when the
    schedule runs) and pause, and never its screen, find, user, group, template or location. Another user's schedule,
    a report schedule and one that does not exist are refused alike (`SCHEDULE_UNAVAILABLE`).
  - `get#ReportOccurrence` answers the run's owner by name too (`ownerName`), with the whole run: to its owner and to
    the administrator.

  They are granted with the other `ReportServices` operations (`DASHBOARDS_APP`'s pattern); an app grants the three
  new ones to the groups that schedule (BOSS: `BOSS_INS_REPORT_OWN`).

The code is `crates/moqui-report/src/delivery.rs` (and `schedule.rs` for the run); the regression spec is
`framework/test/ReportAudience.spec.js`, which also holds what the three screen operations answer and refuse.

### Business alerts

An alert rule is evaluated once, as its owner. A **business rule** tells that one state and its values to another user only
when it is what that user would have read: when their scope fingerprint for the rule equals the owner's, the check of
[Report delivery](#report-delivery). A rule is a business one when its body names an `audience`, or when its query reads a
business dataset or any other dataset whose rows depend on the viewer (a `rowFilterService`, `contextFilters`), whatever
wrote its row. A technical rule (telemetry and other datasets that give every reader the same rows, with no audience) is
evaluated and delivered to its contact points as before.

- **The audience in place of contact points.** A business rule is saved through `save#Definition` with
  `audience`: `recipientUserIds`, `recipientGroupIds`, `channels` (`notification`, the default, a private in-app
  notification on `topic`, `ReportAlert` without one; and `email`, the recipient's own account address through
  `emailTemplateId`, else the framework's `REPORT_ALERT`, written into the audience at save), `recipientCap`, and the
  grouping and timing a contact point has (`groupBy`, `groupWaitSeconds`, `repeatSeconds`). Nobody named is the owner
  alone; the owner is told only when named or alone. A contact point, a shared
  contact reference, a webhook or any other audience field (an address, a URL) refuses the save
  (`BUSINESS_CONTACT_REFUSED`, `BUSINESS_AUDIENCE_REFUSED`). The server sets `audience.deliveryMode`: `personal` when the
  owner is the only recipient, `group` otherwise. A rule may also name `detailLink`, a plain path on this server its
  notifications link to with `?definitionId=` (an app's own rule screen), in place of Tools' AlertRule
  (`/apps/dashboards/AlertRule?definitionId=`), where the notifications of a rule that names none open.
- **The default alert email.** `REPORT_ALERT` (`framework/data/ReportEmailData.xml`,
  `framework/screen/ReportAlertEmail.xml`) is the rule's title, the state of each series told with the recipient's own
  value, and a link to the rule. Like `DASHBOARD_REPORT` it ships with no from address, and the `SYSTEM` mail server it
  names has no SMTP host on a fresh instance: an administrator sets both before any is sent (Health's report mail check
  warns of the server, which both templates name). With no mount the alert screens offer email for any audience; under a
  mount that names `alertAudience`, only where it names its template.
- **At save.** An active business rule is saved only when every recipient passes the check as it stands for the rule
  (`RECIPIENT_REFUSED`, naming each with its reason code; a missing address refuses only where `email` is a channel) and
  the audience is within the cap (`RECIPIENT_CAP`, the cap and ceiling of report delivery); recipients other than the owner
  need `org.moqui.report.delivery.group`. `check#ReportAudience` answers the same for an alert rule the viewer reads. As
  for a schedule, a recipient must read the rule itself (`not-shared` otherwise: share it with a group they are in). A
  paused rule may be saved with a recipient to be mended.
- **Inactive until its owner activates it.** `copy#Definition` and `import#Definitions` of a business rule drop its contact
  points and save it paused (`pausedReason` `not-validated`), and so does a git sync's pull of a rule that is not already
  active here. Its owner activates it by saving it with `paused` false, which is the save above.
- **At each notification** every recipient is checked again and told separately, one notification or message a recipient;
  one whose scope changed is skipped with `scope-differs` (and the other codes of report delivery), one past the cap with
  `over-cap`, every in-app one with `topic` when the audience's topic is no longer registered for alerts
  (`NotificationTopic.reportAlertTopic` Y, as `ReportAlert` is; an app registers its own alert topic so in its data), and
  one whose message fails is recorded and tried again at the next evaluation, while a recipient already told
  that state is not told it again until the repeat interval. Each recipient's last outcome for a notification group on a
  channel is a `moqui.report.AlertRecipientDelivery` row: the outcome, a safe reason code and, for one it was sent to, the
  state's name; never a value or a series label, and no state for one skipped. A business rule's notification row keeps no
  payload. The in-app notification goes to that one user: a subscription to every message of the topic
  (`NotificationTopicUser.allNotifications`) receives none of them (`NotificationMessage::direct_only`).
- **No Data, Error and stale are never Normal.** As for every rule, an empty result is `NoData` and a failed or incomplete
  query is `Error`; for a business rule so is a source whose index is older than its fields (the admission check `index`).
  A series removed after going missing (`pruneAfterMissing`) is told as Normal to a technical rule's contacts; a business
  rule's recipients are told nothing more of it (its last word is No data) and it leaves the rule's state.
  A business rule's state changes write no marker on the shared time series (`monitor_annotations`) and open no incident.
- **Reads.** `get#AlertState` answers a rule the viewer reads with each series' labels, state, times and last value
  (`AlertInstance.lastValue`): for a business rule to its owner, and to a recipient of its audience whose fingerprint equals
  the owner's now; anyone else gets `available` false with a reason code. Any other rule's state is answered to a reader of
  the rule who also reads its sources. It also answers what a screen needs to show any rule it reads: whether it is a
  business rule (`business`), a shipped template (`template`), paused, and its owner by name (`ownerName`; none for a
  shipped rule), so the [alert screens](#the-dashboards-app) read no alert instance and no account. `find#FiringAlerts` answers the rules
  that fire now whose state is the viewer's to know by the same rule: never a paused one or a template. `find#AlertDeliveries` lists the last outcome of each recipient of the rules the viewer
  owns, with `received` the deliveries to the viewer, and with `administrative`, for a holder of `ADMIN_TRANSFER_VIEW`, every
  owner's business rules as counters (sent, skipped, failed, paused, last evaluated) with no title, series, recipient or
  value.
- **Ownership.** A business rule whose owner cannot sign in pauses (`owner-disabled`) at its next evaluation and tells
  nobody. `find#OwnedAlertRules`, `pause#OwnedAlertRules` and `transfer#AlertRuleOwner` carry the owned-resource contract, as
  the schedule services do, for the user themselves or a holder of `REPORT_OWNER_CHANGE`. A transfer hands one rule, with the
  shared contact points, silences and mute timings it names that the leaving owner owns (a copy of one that another of their
  rules names too), to an active internal user who may save
  definitions, reads its sources and, for a group audience, may deliver to a group (`NEW_OWNER_REFUSED`); it stays paused
  (`transfer-pending`) until the new owner saves it active, which checks the audience against the new owner's fingerprint.
  A transfer removes the rule's series states and sent-notification records, which were the leaving owner's readings: the
  new owner's first evaluation starts from nothing.

The code is `crates/moqui-report/src/alert_delivery.rs` (with `alert.rs` for the evaluation); the regression spec is
`framework/test/BusinessAlerts.spec.js`.

## Regressions and incidents

The `detect_Regressions_5min` job (`detect#Regressions`) compares each service version that served requests in the
last `window-minutes` with a baseline:
- **The version before**, over `lookback-hours` before the release marker, while the release is under `watch-hours`
  old. These stats are kept (`moqui.monitor.MonitorBaseline`), so the comparison does not drift as raw telemetry
  ages out.
- **The same version** `historical-offset-hours` earlier, after the watch period, or for the first version.

It compares three metrics:
- the error rate (5xx over requests), by a one-sided two-proportion test with Wilson intervals
- p95 request latency, from the merged duration buckets; the p95 must reach a higher bucket, at `latency-ratio` or
  more, with a chi-square test over the buckets
- the operations' rollback rate (rollbacks and retries over runs)

Verdicts:
- A rise counts when its p-value is under `alpha` and it is at least `rate-delta` (one point by default). It is
  critical from `critical-rate` or `critical-ratio`.
- Fewer than `min-samples` on a side gives no verdict.
- A window with fewer than `min-coverage` of its minutes reported, or telemetry the candidate dropped, marks the
  verdict degraded. Neither is ever read as healthy.
- Each instance of the version is compared too: a rise on every instance is version-wide, on some while others are
  healthy an instance fault, and on one instance alone unknown.

A regression stays open while it lasts and is resolved only by good data. One at `incident-severity` (major) opens an
incident, or joins the service's open one. Each service has one open incident at a time.

The incident's timeline is filled with:
- the regression
- the release, deploy and config markers within the lookback before the onset
- error groups first seen near the onset
- sample failing requests of the version
- a missing-telemetry row when the data was degraded

Its causes are ranked by how close each came before the onset, how its scope fits the affected and healthy instances
(instances still on the old version that also regressed contradict the release), and how much of the deviation it
explains. A cause is a hypothesis until an operator confirms it. When every regression of the incident has resolved,
the incident is Monitoring, and after `resolve-minutes` (30) Resolved; a regression back in that time reopens it.

An alert rule with the label `incident="true"` opens an incident, or joins the open one, when a series starts firing.
Each incident view and change is logged on the `moqui.monitor.audit` target.

```xml
<telemetry><regressions window-minutes="60" watch-hours="24" lookback-hours="24" min-samples="200"
        alpha="0.01" rate-delta="0.01" latency-ratio="1.5" incident-severity="major" resolve-minutes="30"/></telemetry>
```

The defaults are written in `MoquiDefaultConf.xml`.

### Client regressions

While client events are collected (`telemetry/client@level` not `off`; else nothing is searched for), the same pass compares
each client version that sent attempts or client events ([Client events](#client-events)) in the last `client-window-hours` (`crates/moqui-report/src/regression/client.rs`).
A client metric is kept per **subject**, the signature key a regression is of. `MonitorRegression.subject` and
`MonitorBaseline.subject` hold it; a server metric has none. Baselines and regressions are kept by service, metric and
subject.

| Metric | Subject | Value | Test | Regression when |
|---|---|---|---|---|
| `completion` | `service:task` | ok attempts over attempts | two-proportion, on the attempts not ok | it falls by `completion-drop` (5 points) or more |
| `cost_p50` | `service:task` | the median time of ok attempts | Mann-Whitney over time buckets | it rises by `cost-ratio` (1.2) or more |
| `crash_rate` | `service:app.crash` | `app.crash` and `device.anr` per active sender-day | conditional binomial of two Poisson rates | `crash-ratio` (2) times or more, from `crash-min-senders` (3) senders |
| `frustration_rate` | `service:moqui.user_action.frustration` | frustration events per active sender-day | as `crash_rate` | `frustration-ratio` (2) times or more, from `frustration-min-senders` (5) senders |
| `zero_result_rate` | `service:moqui.search/scope` | the share of `moqui.search` with `results` 0 | two-proportion | `zero-result-ratio` (2) times or more |

- **Samples.** Each metric has its `min-samples`: attempts (`completion-min-samples` 50), ok attempts
  (`cost-min-samples` 50), active sender-days (`crash-min-samples`, `frustration-min-samples` 20) and searches
  (`zero-result-min-samples` 20). Fewer on a side gives no verdict. The p-value is under `alpha` in every case.
- **Senders.** A sender is a record's `user.id`, else its `moqui.deletion.id`, else its `service.instance.id`, so a person
  with two browsers is one. An active sender-day is a sender with records on a day.
- **Baseline.** A client version's release is its release marker, else the time its records were first seen in the last
  week. While the version is under `client-watch-hours` (168) old, the baseline is the version before, read over the
  `client-window-hours` (24) before the release and kept as one `MonitorBaseline` per subject. After that it is the same
  version one window earlier.
- **Degraded.** A client sends when it is used. A candidate is degraded when its records cover less than `min-coverage`
  of the share of hours that the baseline's records cover.
- **Resolved only by good data**, as for a server metric.
- **Incidents.** A client regression at `incident-severity` opens an incident with `source` `client`, or joins the
  service's open client incident. Client and server incidents of one service are apart: neither joins the other. The
  timeline has the regression with its subject, sample attempts that did not end ok, and the version's new error groups
  (a client's crashes). Its causes are the release and those error groups.
- At the `error` level a client sends only its failed attempts, so completion is read only at `interaction`.

```xml
<telemetry><regressions client-window-hours="24" client-watch-hours="168" completion-min-samples="50"
        completion-drop="0.05" crash-min-samples="20" crash-min-senders="3" crash-ratio="2" cost-min-samples="50"
        cost-ratio="1.2" frustration-min-samples="20" frustration-min-senders="5" frustration-ratio="2"
        zero-result-min-samples="20" zero-result-ratio="2"/></telemetry>
```

The rule tests are `regression/client_tests.rs`; the host test is `tests/it/monitor_client_regressions.rs`.

## Recovery

The `run_Recovery_minute` job (`run#Recovery`) applies the first enabled `RecoveryPolicy`, by order, whose service
pattern and least severity fit each open incident.

A policy's ladder of steps is tried least disruptive first:
- `observe`
- `escalate`
- `pause-alert-rule`
- `pause-job`
- `disable-artifact` (a deny for `ALL_USERS` on an artifact group)
- `isolate-instance`, `pause-rollout` and `promote`
- `restart`
- `rollback` to the version before

A step is refused, with its reason recorded, when:
- the regressions' confidence is under `minConfidence` (0.99)
- the evidence is degraded, for the disruptive steps
- the step does not fit the locality: isolating needs an instance fault on fewer than half the instances, and a
  rollback needs a version-wide regression
- a rollback's versions have different entity schemas (each release marker records `moqui.schema.hash`) or unknown
  ones
- another action is active in the service's scope
- another action finished inside `cooldownMinutes`, or the step would reverse one
- the scope has had `maxActionsPerDay` actions today
- the step was already tried for this incident
- the emergency stop is on

The first step allowed is the decision. If none is allowed, the decision is to escalate (or to observe, after a
recent escalation), with the refusals as why automation stopped.

What happens to a decision depends on the policy's mode:
- **Advisory** (the default) records it.
- **Approval** waits for Approve on the incident, which needs `MONITOR_RECOVER`.
- **Automatic** runs it only with `<telemetry><recovery allow-automatic="true">`, and a rollback only when the release
  is the first-ranked cause with a score of 0.5 or more.

Escalation, which changes nothing, always runs. An approval is bound to the decision: if the incident changed, it is
superseded by a new decision.

An action is saved before it runs, with an idempotency key, while it holds the scope's lease. Each adapter type runs it
differently:
- **in-process** pauses a ServiceJob or alert rule, denies an artifact group, or drains an instance (`/health`
  answers 503 with `draining` so a load balancer stops sending it requests, while it still serves those that reach
  it). Each can be reverted.
- **webhook** posts a signed JSON request (action, target, idempotency key, and in the first attempt a callback
  token) to a deployment controller. It is tried again, with the same key, up to five times. The controller answers
  at once, reports on `POST /v1/recovery` with an ingest key and the token, or is polled at `statusUrl` (https, or http
  with `allowInternal` `Y`).
- **manual** waits for an operator to mark the action done or failed.
- **instance** carries out restart, isolate-instance, pause-rollout, promote and rollback on an instance this server
  manages, through its own actions ([below](#managed-instances)).

An action past its deadline is timed out and escalated.

`verifyMinutes` after the action took effect, the service since then is compared with each regression's baseline,
the operations' rollback rate is held to `maxRollbackRate`, and a rollback must show its instances on the target
version:
- Verified moves the incident to Monitoring.
- Failed escalates, so the next step can be decided.
- Too little data is Inconclusive until twice the verify time, then escalated, and never Verified.

The shipped `DEFAULT` policy is advisory and only escalates major and critical incidents to the ADMIN group (its
`contactJson` takes a contact point as alert rules do). No action reverses committed business transactions. The
public demo ends `MONITOR_RECOVER` and `MONITOR_RECOVER_ADMIN`.

## Managed instances

A server that manages instances (System › Instances, [Run-Deploy](../Run-Deploy.md#managed-instances)) is their
Monitor too (plans/archive/Vault-Instances.md §4.8).

**Identity.** A provision gives a new MR Moqui instance its Monitor identity as settings, never secrets:
- `instance@id` is its `AppInstance` id, so its `service.instance.id` is too;
- `telemetry@service-name` is `moqui-<environment>`, so an environment's instances are one service in Services and
  Releases, apart from the manager's own (whose name a sender's record would otherwise take as `moqui (received)`);
- `telemetry@deployment-environment` is its environment's id, sent as the resource attribute `deployment.environment`;
- `telemetry@otlp-endpoint` is the manager's Monitor: `manage@monitor-url`, else the origin of `manage@link-url`. It
  must be https (http only to the loopback) and on the link's host unless `manage@monitor-other-host` is true; else a
  provision gives none and logs why, since the instance's ingest key would go there;
- `telemetry@service-version` is set by a deploy (empty, the binary's version).

Its ingest key is made in Monitor's format and deposited as the vault item `AppInstance:<id>:ingestKey`. The container
gets it as the file `/run/secrets/moqui-ingest-key`, which `telemetry@otlp-headers-file` names: a file of a bare key is
sent as `Authorization: Bearer`, and one of a `name=value` list as it is. Once every instance of the provision is up,
the key is registered as an ingest key of source `instance:<id>`, owned by the user who provisioned, who must hold
`MONITOR_INGEST` (else the provision's report says so, and the instance sends nothing until a key is given). An earlier
key of the instance is revoked. Monitor's Services, Releases and regressions then line up with the fleet.

**Only the instance's own key names it.** Monitor's receiver refuses a record whose `service.instance.id` (on the
record or its resource) is a managed instance's unless it came under that instance's key (source `instance:<id>`),
since incidents and the `instance` recovery adapter act on that id; and it refuses any sender's metric named
`moqui.instance.*`, which only the manager records. Each refused record is counted in the partial-success answer.

**Scrape targets.** A kind with a `scrapeUrlTemplate` gets a scrape target per instance, `<id>-scrape`, whose metrics
carry the instance's id (`ScrapeTarget.serviceInstanceId`). The shipped kinds name exporters on the environment's
network: Postgres `postgres_exporter` (`<name>-exporter:9187`), MySQL `mysqld_exporter` (`:9104`), and OpenSearch's stats
through `elasticsearch_exporter` (`:9114`). The provision does not make the exporter containers; run one beside each
instance, or change the target. A target reaches the private network only when the provisioning user holds
`MONITOR_PRIVATE_NETWORK` (on an instance that is not production, also when it is empty). Removing an instance revokes
its key and removes its target.

**The fleet screen** (System › Instances › Fleet, `get#InstanceFleet`, `INSTANCE_ADMIN`) lists each environment's
instances from the rows; nothing reaches a host as it renders. Each row shows:
- kind and version (the image digest's short form, with a hash of the component commits);
- health: the host's check (running, and not unhealthy) and how fresh the telemetry is (the ingest key last seen, or
  the scrape target last read, within 10 minutes): `failing`, `stale`, `ok` or `unknown`;
- seal and link state, and the cluster with its live members as the link reports them;
- the last deploy, open incidents (`MonitorIncident.instanceId`), and the items bound to it (`AppInstance:<id>:...`)
  past their rotation age ([Run-Deploy, Rotation](../Run-Deploy.md#rotation));
- whether the environment's rolling deploys are paused.

Each instance links to Monitor › Services narrowed to it (`var-instance`) and to Releases of the versions it reports.

**Alert rules.** The manager records gauges and counters of its instances, each with `moqui.instance.id` and
`moqui.instance.environment`:

| Metric | What it is |
| --- | --- |
| `moqui.instance.sealed_seconds` | How long its link has said it is sealed |
| `moqui.instance.link_down_seconds` | How long the link of an instance that paired has been down |
| `moqui.instance.check_failing` | 1 while it should run and its host says it does not, or its check fails |
| `moqui.instance.items_past_rotation` | Items of the environment's vault past their rotation age ([Run-Deploy, Rotation](../Run-Deploy.md#rotation)) |
| `moqui.instance.unseals` | Each unseal, with `moqui.instance.new_address` true from an address it never unsealed from |
| `moqui.instance.deploys_failed` | Each failed deploy, upgrade or rollback |
| `moqui.instance.machine_access` | Each action that opened items under machine access and is not a deploy |

Each member of the manager's cluster reads the gauges from the rows, again at most every 30 seconds and at the next
collection after a link change it saw (many reconnects read them once), so a member that does not hold an instance's
link reports it too. An instance that paired is down while its link says down or unknown, or when it never linked 10
minutes after pairing. A manager alone in its cluster marks the links its rows say are up as unknown when it starts,
until each instance links again. The shipped rule templates in the Instances folder of Dashboards › Alerts read them:
- sealed longer than 15 minutes;
- the link down for 5 minutes;
- an unseal;
- an unseal from a new address;
- a failing check for 2 minutes;
- a failed deploy;
- items past their rotation age;
- machine access used outside a deploy.

As every shipped rule, each is a template: save a copy to run it. The sealed, link-down, check and deploy rules carry
`incident="true"`, so a copy opens an incident for the instance, which recovery then works on.

**The `instance` recovery adapter.** A `RecoveryAdapter` of type `instance` runs a step through the manager's own
actions, by calling `org.moqui.dev.InstanceServices.run#InstanceRecovery`, not a webhook to an outside controller:
- **restart** and **rollback** are instance actions, as the instance page asks them; a rollback is the deploy path's;
- **isolate-instance** drains the instance over its manager link;
- **pause-rollout** stops the environment's rolling deploys at the next member, and **promote** lets them go on.

The manager is given the recovery action's id alone, and reads the rest from Monitor's rows: the action must be
active, and its decision Approved and of the same incident, action, target and adapter.
- **The instance.** The step's target when it is an `AppInstance` (an environment for pause-rollout and promote), else
  the incident's instance. An incident that names several (a version-wide regression) is refused: the policy's step
  names one.
- **Approved by a person.** That user must hold `INSTANCE_ADMIN` and be in the environment's approver group when it
  names one, as on the instance's page; `MONITOR_RECOVER` alone does not act on an instance.
- **Automatic.** The environment must allow automatic recovery (*Automatic recovery*, `automaticRecovery`, off by
  default) and have machine access, for every action (`automaticRecoveryOff`, `machineAccessRequired`).

A step that opens vault items waits for its lease: the action is Running with the lease named, and Open lease on the
incident goes to the lease dialog. Approve (`MONITOR_RECOVER`) starts the action, and when it waits for a lease an
approver of the lease's vault goes on in the same click to the lease dialog, which approves it in the browser through the
vault worker. Anyone else is told who approves it. The action ends as the manager's `InstanceAction` ends, and is not
reverted from Monitor. Cancelling it, or its deadline passing, ends the manager's waiting action and its lease too
(`cancel#InstanceRecovery`), so nothing runs when the lease would have opened.

## Changing settings for a while

Monitor › Settings changes a fixed set of logging and telemetry settings on a running server, without editing the
conf or restarting, for a while: to see full traces or DEBUG lines of one module while looking into a problem.

- **In memory only.** Each change is for 15 minutes, 1 hour, 4 hours or 24 hours, needs a reason, and expires on its
  own; Extend sets a new expiry, at most 24 hours from now. A restart forgets every change. Revert to on-disk ends one,
  Revert all every one.
- **On disk stays visible.** Each row shows its on-disk value and where it comes from: `conf` (a component's
  MoquiConf, the runtime conf, `runtime/.env` or an environment name sets it), `default` (the shipped value: only
  MoquiDefaultConf sets it, or no conf does), `env logging@level`, or `as started` (the console). To keep a change, change it there and deploy (on production a git
  commit and the normal test and deploy).
- **Every running instance.** A change is published on the `runtime-settings` cluster topic and applied by every
  member; each expires it at the same absolute time. An instance that starts later has the on-disk values only.
- **What can change:**
  - Logging: the global level (up to DEBUG), the console level, and target rules: a module path (`moqui_core::service`)
    or dotted target (`moqui.monitor.audit`) and the targets below it at a level up to TRACE. rsipstack stays at WARN.
    DEBUG and TRACE lines go to the console and the log files, never to `otel_logs`, so they are not in Monitor › Logs.
  - Traces: `sample-ratio` and `slow-root-ms`.
  - Artifact types: `spans`, `metrics` and `sample-ratio` of each `telemetry/artifact` type.
  - Metrics: the `attributes` of each instrument.
  - Operations: `record` and `max-names`; a change resolves each service's operation again.
  - Browser: `enabled`, `sample-ratio`, `error-sample-ratio`, `replay-enabled` and `replay-sample-ratio` of
    `telemetry/browser`; a tab picks a change up on its next page load.
  - Receiver: `enabled`, `requests-per-minute` and `body-limit` of `telemetry/receiver`.
- **Not here:** `telemetry enabled` (the worker starts only when it is on at startup), the queue capacity and
  `concurrent-requests` (fixed at start), retention and the OTLP exporter.
- **Audit.** Each set, extend, revert and expiry is a WARN line on the `moqui.monitor.audit` target with the user, the
  key, the on-disk and new values, the expiry and the reason. The instance where it was made also writes a `config`
  annotation tagged `runtime-override` and the key: a set is a band to its expiry, an extend or an early revert a
  point. Incidents list them as changes, and dashboards draw them.

The same screen is System › Configuration › Logging and telemetry. Seeing it needs System access (`SYSTEM_APP`);
changing needs `MONITOR_SETTINGS`, which ADMIN holds and the public demo ends. The services are
`org.moqui.monitor.MonitorServices.list#RuntimeSettings`, `set#RuntimeSetting`, `revert#RuntimeSetting` and
`revert#AllRuntimeSettings`; the code is `crates/moqui-core/src/live_settings/` and
`crates/moqui-report/src/settings.rs`.

## Security

- Every query runs as the viewer. A dataset is authorized as the artifact `org.moqui.report.dataset.<id>`
  (`SYSTEM_APP` holds the `otel_*` ones; `REPORT_DATASETS_ADMIN` holds all), plus `DataDocumentUserGroup` for a
  DataDocument. A saved panel never widens access.
- A business dataset is read only once admitted, and its row filter is a registered scope policy
  ([Business datasets](#business-datasets)).
- A dataset that reads a telemetry index or a business dataset's document needs that source's own artifact, of its saver
  and of its reader or owner, whatever grants the dataset's own name ([Dataset aliases](#dataset-aliases)). So the update
  grant on `org.moqui.report.dataset` (saving dataset definitions) with a pattern over the saver's own dataset names is
  not a way to the logs or past a business dataset's row filter.
- Row filters (`rowFilter`, `contextFilters` from the signed-in identity, or a `rowFilterService`) are added by the
  server before documents, ranking, totals, aggregations and exports; a client never supplies them. A saved dataset names
  as its `serviceName` only a service a component's shipped dataset names there (CalcGrid's `get#CalcFrame`), and as its
  `rowFilterService` also a registered scope policy, since each reader calls them as themselves: a new service source
  or row filter is shipped in a component's `report/` directory. Existing entity
  filters are not translated automatically: write the dataset filters an organization needs, and grant business roles
  only the datasets they should read.
- Alerts and scheduled reports run as their owner, whose access is checked at each run; recipients do not set what
  the report may read. A schedule over business data goes only to recipients whose scope equals the owner's, one message
  each ([Report delivery](#report-delivery)), and so does an alert over business data, which takes no contact point,
  address or webhook ([Business alerts](#business-alerts)).
- Queries have row, bucket and time limits, and a timeout. Exports and scheduled deliveries are logged to the
  `moqui.report.audit` target, so they show in Monitor Logs.
- Regressions and incidents need `MONITOR_INCIDENT`; approving, refusing, completing, cancelling and reverting
  recovery actions `MONITOR_RECOVER`; policies, adapters and the emergency stop `MONITOR_RECOVER_ADMIN`. ADMIN holds
  all three. Changing runtime settings needs `MONITOR_SETTINGS`; letting a check or scrape target reach the private
  network, `MONITOR_PRIVATE_NETWORK`. A recovery webhook adapter reads only `recovery_` properties, or the ones the
  conf property `telemetry/recovery@properties` lists, and sends no property the conf marks secret unless it is listed. Editing eval datasets and scorers and scoring runs
  needs `MONITOR_EVAL`; starting and cancelling experiments, which start agent runs that cost money,
  `MONITOR_EVAL_RUN`. Their views and changes are logged on the `moqui.monitor.audit` target.

## Capacity and loss

Telemetry never blocks or fails business work. Records go to a bounded queue (8,192 records and 32 MiB by default,
with 512 and 2 MiB of that kept for request and job roots) and are written by one worker thread, never inside a business transaction.
When the queue is full or the store is down, records are dropped and counted: `/metrics` and Monitor › Sources show
queued, exported, dropped and failed counts for the local store and the remote exporter; `failed` is the records a store
refused or could not take (part of `dropped`), and `/metrics` shows it as `telemetry_export_failures_total`. Missing
telemetry shows as missing, never as healthy. On OpenSearch, telemetry writes don't wait for a refresh, so new spans can
take the index refresh interval to appear.

## Upgrading

- Deploy the Rust build together with the framework and tools component changes. The Mantle sales dashboard and its
  grants are in mr-mantle; the BOSS Insights dashboards route is in mr-boss.
- A new database loads `TelemetryData.xml`, `ReportSetupData.xml` and `ReportEmailData.xml` from the conf's `load-data`
  list (the retention, rollup and alert jobs, the `ReportAlert` topic and the report email template). Before the review
  pass they were not on that list, so a database created then lacks them: load them as below.
- The entity check creates the `moqui.report` and `moqui.monitor` tables. `AlertRuleLock` and `ScreenScheduledLock`
  store a `leaseToken` and a `leaseExpireDate` measured by the database clock. `ScreenScheduled` gains the pause
  switch, and `moqui.report.ReportSchedule` holds a report schedule's definition, owner and pause reason. On an existing database, review any records
  you customized with the same ids, then load only the new seed files:

  ```sh
  moqui load location=runtime/components/base/framework/data/TelemetryData.xml
  moqui load location=runtime/components/base/framework/data/ReportSetupData.xml
  moqui load location=runtime/components/base/framework/data/ReportEmailData.xml
  moqui load location=runtime/components/base/tools/data/MonitoringSecurityData.xml
  # Only when mr-mantle is installed:
  moqui load location=runtime/components/addon/mr-mantle/data/15-seed-initial/SalesDocumentsAndReports.xml
  ```

  Then set the report email template's SMTP server.
- **Monitor in System.** Monitor's routes are `/apps/system/Monitor/<Screen>` (`/apps/monitor` is gone, with no
  alias), Evals is `/apps/system/Llm/Evals`, and the `MONITOR_APP` artifact group is no longer shipped: its datasets,
  services and entities are members of `SYSTEM_APP`. On an existing database load
  `runtime/components/base/tools/data/ToolsSecurityData.xml` for those members. The database keeps its `MONITOR_APP`
  rows, which name a screen that is gone: they still grant the telemetry datasets and Monitor's services, and no
  longer any screen. A user group that was granted only `MONITOR_APP` needs `SYSTEM_APP` to open Monitor, which also
  opens the rest of System to it. The `MONITOR_*` permissions are unchanged. The old routes answer 404.
- **Business datasets** (Insights P3): the entity check creates `moqui.report.BusinessDataset`; load `ReportSetupData.xml` again
  for the `ReportScopePolicy` type and mr-mantle's `15-seed-initial/SalesDocumentsAndReports.xml` for its policy. From then on a dataset with `signal`
  business is read only once admitted or by a holder of its update artifact (`ADMIN` holds them all), so a non-`ADMIN` reader of
  one sees it as not admitted until a steward admits it ([Business datasets](#business-datasets)).
- **Business events, drill and the semantic guards** (Insights P6): load `ReportSetupData.xml` (the `ReportAnnotationSource`
  type), `MonitoringSecurityData.xml` (`REPORT_BUSINESS_ADMIN`: the business annotation artifact and the restricted records
  artifacts, `ADMIN`'s) and mr-mantle's `15-seed-initial/SalesDocumentsAndReports.xml` (its source) again. The annotations index gains four
  fields (`organizationPartyId`, `event`, `recordType`, `recordId`), added to an existing table in place. From then on a panel
  over a business dataset that sums an amount across several currencies without grouping by the currency says so
  (`UNIT_MIXED`) instead of showing a number without a unit: group it by its unit field or filter it to one.
- **Report delivery** (Insights P7): the entity check creates `moqui.report.ReportScheduleRecipient`, `ReportOccurrence` and
  `ReportRecipientDelivery` and `ReportSchedule` with `deliveryMode`, `recipientCap`, `pausedReason` and `versionNumber`.
  Load `ReportSetupData.xml` (the occurrence and delivery states, `REPORT_OWNER_CHANGE`, the `ReportLegacyAdapter` type) and
  `MonitoringSecurityData.xml` (`REPORT_DELIVERY_ADMIN`) again. From then on an existing report schedule whose definition
  reads a business dataset sends each recipient their own message, and only to recipients whose scope equals its owner's;
  and a screen schedule that names a user group stops sending to the group until its screen path is registered as a
  `ReportLegacyAdapter` (its user's own delivery continues).
- **Business alerts** (Insights P8): the entity check creates `moqui.report.AlertRecipientDelivery` and adds `lastValue` to
  `AlertInstance`; no seed data changes. From then on a saved alert rule whose query reads a business dataset, or another
  whose rows depend on the viewer, tells its owner alone in the app until it is saved with an audience: the contact points
  its row holds (a notification to a group, an email address, a webhook) are no longer delivered to, a save that still
  names one is refused, and its state changes no longer write a marker on the time series or open an incident. Rules
  over telemetry are as they were.
- **Retired:** the ArtifactHit and ArtifactHitBin entities and their report view, the System Artifact Summary,
  Artifact Bins, Log Viewer and DataDocument Search screens, the hit REST resources, and the shipping of logs to
  `moqui_logs` and `moqui_http_log`. Startup pauses the old `clean_ArtifactData_daily`,
  `clean_ElasticSearchLogMessages_daily` and `clean_ElasticSearchHttpLogMessages_daily` jobs (keeping their past
  runs). Visit and Visitor records stay.
- **Old data** is not migrated or dropped. After a backup, and only once you no longer need the old rows, Postgres
  installations may drop the tables with `DROP TABLE IF EXISTS artifact_hit;` and
  `DROP TABLE IF EXISTS artifact_hit_bin;` (adjust schema and names). Startup never runs these.
- **Telemetry mappings** are checked at start. A mapping that only gained fields gets them added in place, as
  `moqui.operation.*` and `exception.fingerprint` were on `otel_spans` and `moqui.operation.name` on `otel_metrics`
  (rows written before have them empty); a server of an older build then refuses the grown table until it is
  upgraded too. Any other change is refused rather than rebuilt over existing data: back up and migrate, or point at a
  fresh prefixed store, before upgrading across one.
- **Regressions, incidents and recovery** add the `detect_Regressions_5min` and `run_Recovery_minute` jobs to
  `TelemetryData.xml`, the `MONITOR_INCIDENT`, `MONITOR_RECOVER` and `MONITOR_RECOVER_ADMIN` permissions to
  `MonitoringSecurityData.xml`, and the shipped recovery policy and adapters in `RecoverySetupData.xml`
  (`seed-initial`, so the changes an administrator makes are kept). On an existing database, load those three files.
- **Alert notifications.** The `ReportAlert` topic ships with `receiveNotifications="Y"`; a database that loaded it
  before the review pass has `N`, which delivers to nobody who has not opted in. Reload `ReportSetupData.xml` or edit
  the topic.
- **Site confs.** `server-stats/@stats-skip-condition` and `artifact-stats` are deprecated and only warn at start. The
  confs in `runtime/conf` no longer set them; a site conf copied from an older one should drop them too, or move
  `artifact-stats` to `telemetry/artifact` as `MoquiDevConf.xml` now does.
- **Defaults changed** in the review pass: the sample ratio is now `0` (set `moqui_conf__telemetry__sample_ratio=1` to keep every
  span), and the browser no longer carries the page's `traceparent`, so a session's requests are separate traces
  (find them together by `moqui.visit.id` or `moqui.page.trace_id`).

## Not built

The open items are in [Remaining-Work](../../plans/Remaining-Work.md#monitoring); overhead at production scale and a live collector are in [Testing-Needed](../../plans/Testing-Needed.md#monitoring).
Server-JS profiling, tenant isolation of the evidence and public links are in
[Future-Plans](../../plans/Future-Plans.md#monitoring).
