# ML helper integration checks

> Archived 2026-12-25: the checks are done. The guides are [Ml-Helper](../../docs/interfaces/Ml-Helper.md) and
> [Built-In-Models](../../docs/ai/Built-In-Models.md); what is left is in [ML-Helper-Initial](../ML-Helper-Initial.md).

Use the [setup guide](../../docs/ai/Built-In-Models.md#choosing-a-helper) to select a server and
the [pairing guide](../../docs/interfaces/Ml-Helper.md#pairing-with-a-managing-server) for handover
and recovery. [Deployment](../../docs/Run-Deploy.md#provisioning-an-ml-helper) describes container
settings. [Glimmer validation](Glimmer-Validation.md) records hardware, model quality, latency
and cache measurements.

## Implementation and review

Three agents shared implementation and independent reviews with the coordinator. For each batch
another agent checked the changes. The table includes fixes made during review.

| Batch | What was exercised or changed after review |
|---|---|
| 1. Administration | Start without models, pair, reject the bootstrap key, keep inference credentials separate and reject incompatible versions. Confine transfer destinations and restrict mirror sources. |
| 2. Glimmer reference | Compare token IDs and winning logits on short and window-crossing prompts. |
| 3. Store | Recheck the catalog hash before publishing shared files. Keep resumed writes off shared links. Test corruption, removal and read-only sources. Snapshot the directory and ownership together. |
| 4. Registration | Interrupt pairing before and after the helper replaces its keys. Reopen the seal and retry. Check recovery binding, permission and audit behavior. Retire only the affected model copy. |
| 5. Chat | Check reasoning channels, ATEM calls, streaming and final-answer schemas. Keep the independent llama.cpp profile. |
| 6. Screens | Apply the same context to placement comparisons, include size and measured speed, and give Glimmer Try up to 4,096 output tokens. Check authorization on the POST that changes locality. |
| 7. Routing | Route a gateway call across two loopback servers after a 503. Check usage, affinity, capacity, locality and the prohibition on replay after a stream starts. |
| 8. DFlash2 | Check rollback at a window wrap, parked prompts, prefix reuse and concurrent decoding. |
| 9. Provisioning | Exercise private bootstrap files, environment permissions, GPU requests, recovery and replacement. See host checks below. |
| 10. INT4 | Compare global KV precision, estimated and observed memory, draft acceptance and timing on the same GPUs. |
| 11. Backends | Check CPU, split CUDA and Vulkan. Metal remains unverified. |
| 12. Images | Test the optional projector, invalid or missing files, text fallback, spatial order and two live image tasks. Video remains an investigation. |
| 13. Integration | Run Rust and framework tests, screen specs and live model probes. Update the operating guides and source plans. |

## Host checks

A paired helper served a real Qwen4 IQ3_S chat through the pool from a read-only directory.
The call returned HTTP 200, stopped normally and answered Paris. Automated provider tests cover
manual inference endpoints. A local child still uses the server's existing settings. Managed
servers keep their settings remotely. This avoids migrating local rows or rewriting manual
endpoints. A newly paired helper is ineligible for Local Only until explicitly designated.

On local Docker and Podman, the CPU helper served 1,024-dimensional Qwen3 embeddings over TLS.
The tests replaced the image by digest, kept the model and control volumes, then rolled back.
The helper ran under the default seccomp policy with its own confinement. Docker also ran
embeddings through AMD Vulkan. Podman exposed the AMD render device. These host checks and
the instance service tests cover separate parts of provisioning.

The CUDA image built locally. Docker could not select an NVIDIA device driver and Podman
could not resolve `nvidia.com/gpu=all`. Repeat the container checks on a host configured with
the NVIDIA Container Toolkit and CDI. Native CUDA measurements do not verify container access.
No registry images were published and no shared host was changed.

## Regression checks

The first framework run exposed the following issues.

- Three speech download tests failed twice in isolation. The STT and TTS fixtures had the same
  SHA-256, so file reuse avoided the simulated network. Distinct fixtures preserve the retry,
  removal and metered-network checks. All 16 enabled speech tests and 33 store tests passed.
- The entity simulation list lacked `LlmHelper` and `LlmModelServer`. Both are configuration,
  like `LlmLocalModel`. The service fence inventory now includes the database-only recovery
  deposit, and the comparison inventory identifies the public catalog checksum.
- Four bindings to the empty factory model produced `UNRESOLVED_BINDING` warnings. Readiness
  skips the untouched placeholder and still reports missing models and database overrides. The existing
  host integration test keeps its original expectations.
- The database view logging assertion failed in the suite and passed twice in isolation.
  The basic-comms component took 21.3 seconds against a 13-second budget with a 1.5× limit.
  No budgets were changed.
  Both isolated runs passed all 165 features (12.7 and 15.3 seconds of feature time).
- The second framework run hit a PostgreSQL deadlock in XMPP federation. It passed twice alone.
  An immediate unload also failed with `the model is still in use`. A loop over the same lifecycle
  test reproduced the race on removal in 14 of 20 runs. A whole HTTP response now waits for the
  call thread to release the model. Unload waits for the worker to acknowledge sessions already
  returned within the existing stop grace. All six serve-mode tests and 50 consecutive lifecycle
  runs passed after that change.

The focused Rust checks cover the store, speech client, simulation and comparison rules,
Glimmer, chat, API, helper, gateway, local engine, instances, Docker and host integration.
`./moq test tools --spec MlHelpers,LlmBuiltInModels,LlmGatewayKey,HostedInstances` passed
all 18 features. The larger real-model checks use opt-in tests and local evaluations.

The feature matrix's TUI check first failed to bind the embedded PostgreSQL socket inside the
sandbox (`Operation not permitted`). With local sockets it reported a stale Gallery landing
snapshot. Removing `STRT_FOOTER_ITEM` in `43f4c2b4c` had reduced the number of screen theme
resources to 34. The regenerated snapshot changes the two affected cards and chart rows.
It passed twice in isolation and again in `scripts/check-packages.sh`. All package feature
sets passed, including the CUDA and Vulkan helper builds. Both `cargo lint` and `cargo lint-min`
passed. The host type declarations were regenerated and compared with their golden.

The first sequential `./moq test-framework` run passed all ten phases. A further run on the
final helper build failed the host integration binary on two intermittent tests. XMPP federation
encountered the same deadlock, and the Dev Aide landing card reported `No specs ran on exactly
what lands`. Both passed twice alone. The entire host integration binary passed with six test
workers (318 passed, 56 ignored). The failures were outside the model and helper tests.

The final framework command exited 1 on that Rust phase. The other phases passed, including
912 shell checks and 2,684 component, demo, browser-client and proof features with 11 skipped.
The basic-comms server features took 14.1 seconds, above the 13-second budget and below its
failure threshold. The final rerun of the **entire** Rust phase passed (10,817 passed, 0 failed,
170 ignored), including both intermittent tests and the helper lifecycle. To repeat with the
same profile and reduced concurrency, run

```sh
MOQUI_SHARED_RUNTIME=off CARGO_PROFILE_TEST_OPT_LEVEL=1 CARGO_PROFILE_TEST_DEBUG=line-tables-only \
  RUST_TEST_THREADS=6 cargo test --workspace --no-fail-fast
```

The separate live llama.cpp comparison [exited 1 on its existing resolved-dates baseline](Glimmer-Validation.md#assist).
No acceptance suite ran.

## Implementation commits

| Commit | Contents |
|---|---|
| `0891a4198` | File ownership, verified reuse and independent network fixtures |
| `c3642d8fc` | Glimmer, DFlash2, placement, caches, images and catalog |
| `f35434c9b` | Managed service, separate keys, confined transfers and response handoff |
| `98329ff28` | Pairing, discovery, model administration, locality, pools and gateway |
| `46507c9e4` | Docker and Podman provisioning and recovery |
| `14ffbd92a` | Gallery snapshot correction for an earlier change to the seed data |
