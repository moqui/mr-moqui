# The app gate

`./moq gate <component>` checks an application at a commit against a fixed standard before it ships. It runs on a
copy of production-scale data, on a server of its own, and writes one result row per check with its value, its limit
and PASS or FAIL. It exits 1 when a row fails.

- The rules: [scripts/gate/standard.json](../../scripts/gate/standard.json). They are the same for every app.
- The runner: [scripts/gate/gate.py](../../scripts/gate/gate.py) (Python 3 standard library). Its unit tests are
  `scripts/gate/test_gate.py`; `./moq test-framework` runs them.
- The specs it runs: the `app-gate` component in [scripts/gate/component](../../scripts/gate/component/app-gate).
- The app's values: the component's `test/perf/` directory (below).

## Run it

```sh
./moq gate mr-example --data ~/gate-data/cluster                 # HEAD of the component's repository
./moq gate mr-example --commit origin/master --base v1.4          # a commit, with server errors compared to a base
./moq gate mr-example --only data,jobs                            # some steps: data, jobs, walk, load, asks
./moq gate mr-example --write-ratchet                             # write the measured values as the ratchet
```

| Option | Use |
|---|---|
| `--commit sha` | The commit to gate. The runner takes the component's files at that commit with `git archive`. |
| `--base sha` | The base commit. A server error fingerprint that the base also logs is not new. Without a base, every fingerprint counts as new. |
| `--data dir` | The gate data: a stopped embedded PostgreSQL cluster (`data/` and `pgpass`). Or set `MOQUI_GATE_DATA`. |
| `--runs N` | Walk runs per profile (3). The row value is the median. |
| `--profiles` | `mobile,desktop` by default. |
| `--load-seconds N` | The load length (300 in standard.json). |
| `--allow-outbound` | Let the gate server call other hosts. Off by default: the data copy can hold live account tokens. |
| `--out dir` | The result directory. The default is `runtime/tmp/gate/<component>-<time>`. |
| `--keep` | Keep the gate runtimes and all files. By default only the results stay. |
| `--chromium path` | The Chromium for the walk and the load. |

## What a run does

1. Make a gate runtime: links to the conf files, `base` and `install`; the component at the commit and its
   `depends-on` components in `addon`; the `app-gate` component; a reflink copy of the gate data in `db/embedded`.
   The scheduler is off, mail is captured, telemetry is off, and outbound HTTP goes to a closed proxy.
2. `GatePrepare`: set a random password on the gate user, remove its second factor, mark the components kept in the
   database as not to be written out (the gate runs the component at the commit only), remove the `session` keyring
   rows (they are sealed under the source server's seal; the gate server makes a new key), count the rows of the
   production-volume entities and look up the ids the screen paths need.
3. Each ServiceJob of the component's `data/*.xml`, once: its service, called synchronously with the job's
   parameters, in a `moqui test` process of its own with `MOQUI_SCRIPT_STATS_FILE`. The rows are the outcome, the
   time against the cron interval and the script heap peak.
4. Each service of `gate.json`, 20 calls in a process of its own: p95 and heap peak. Jobs and services run as the
   scheduler runs a job: signed in as the job user or the gate user, with authorization off. The walk checks access.
5. Start the server and walk each screen on each profile, a new page per screen and run: TTFB, FCP, LCP, CLS, TBT,
   horizontal overflow, image sizes, JavaScript errors and failed responses. Then each action: the time from the
   click to the `until` condition, and INP.
6. Load: the 20 most used app requests of the walk at 2.5 × the production peak (`load.peakRequestsPerSecond`).
7. Server log: lines with "out of memory", and the ERROR fingerprints that the base does not log.
8. Asks: each walked screen has a ledger in `test/perf/asks/<screen>.md` and each row has a quote and a source.
9. Write `gate-result.json` and `evidence.json`, print the rows, and delete the gate runtimes unless `--keep`.

## The app's files: test/perf/

| File | Holds |
|---|---|
| `gate.json` | The gate user (or `MOQUI_GATE_USER`), the screens (path, `ready`: a CSS selector, ready once any element it matches is shown), the actions (`click`, `until`: a JavaScript expression, `limitMs`, `before` steps whose `wait` is a CSS selector as `ready` is), the services, the production row counts, the excluded jobs with reasons, the production peak rate. |
| `ratchet.json` | The best value and the spread of each ratchet row. `--write-ratchet` writes it. A row with a ratchet rule and no ratchet entry fails `ratchet.coverage`. |
| `asks/<screen>.md` | The asks ledger of a screen: what the users asked for, each row with an exact quote and its source. |

A minimal `gate.json`:

```json
{
  "user": "gate.user",
  "jobUser": "gate.user",
  "counts": [{"id": "orders", "entity": "mantle.order.OrderHeader", "production": 50000}],
  "lookups": {"orderId": {"entity": "mantle.order.OrderHeader", "field": "orderId", "orderBy": "-entryDate"}},
  "screens": [{"id": "order", "path": "/apps/example/Order?orderId={orderId}", "ready": "#order-detail"}],
  "actions": [{"id": "order.ship", "screen": "order", "click": "#ship", "until": ".shipped", "limitMs": 1000}],
  "services": [{"name": "example.OrderServices.get#OrderSummary", "parameters": {"orderId": "100"}}],
  "jobs": {"exclude": {"example_sync": "calls the carrier's live API"}},
  "load": {"peakRequestsPerSecond": 4}
}
```

## Rules

- A value over its limit fails. A missing value (a screen that did not load, a job that did not run) fails.
- A ratchet row also fails over ratchet + noise, where noise = max(2 × spread, 5 % of the ratchet value). The heap
  noise is 10 %.
- An excluded job fails as "not run". The exclusion and its reason stay visible in the result.
- Image ratio: decoded pixels ÷ (displayed CSS pixels × DPR²). The evidence also gives the literal reading,
  area × DPR.

## Storage

The gate keeps results only: `gate-result.json`, `evidence.json`, the error fingerprints, the walk and load JSON, and
the screenshots of failed rows. It stores no raw traces.
