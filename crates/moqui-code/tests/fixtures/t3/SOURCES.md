# T3 Code replay fixtures

Copied as data from T3 Code (https://github.com/pingdotgg/t3code) at commit 81493efb71e8e8244f95d3e9f71d8369654ab151,
path `apps/server/src/orchestration-v2/testkit/fixtures/`, under the MIT License in
`runtime/components/base/agent-code/NOTICE`. The files are not changed. `expected.json` in each folder is MR Moqui's
transcription of the scenario's T3 assertions (plans 11-PoC section 5.5).

| File | SHA-256 of the original |
|---|---|
| `simple/codex_transcript.ndjson` | `b49033c4b454cc377f541d53b200f2060fa322ad968e30fdca3d2bda6a060959` |
| `simple/claude_transcript.ndjson` | `9f91d2512a6042df4dba74b132cc99f31ded5f4d010ad3529269fb6ee2fd6a11` |
| `multi_turn/codex_transcript.ndjson` | `28d448e0d48902421b97287873fb763e6ea7c1ee030b9e535ad80b50662f98e0` |
| `multi_turn/claude_transcript.ndjson` | `19c7756bd7c76f96ef62c2d2b1fdfb63bb8f28e9be6ca51c709f8220188e31d0` |
| `queued_turn/codex_transcript.ndjson` | `ee0741c0276d98709f11ba242118c1f5ff61f51b93e60d4430e275d8418f6554` |
| `queued_turn/claude_transcript.ndjson` | `6129d454f3964a6d8175df4e7b46cf82fc67dbaa09a8412347d90c8d86077ccc` |
| `message_steering/codex_transcript.ndjson` | `892c8e552e6492b53f460167780c68a26e8eedeb9ac0c7239661249f053e3798` |
| `message_steering/claude_transcript.ndjson` | `82335bd2e5783b10db90ee15afb74ed5aabbe9746d97878e53a1d5866b390fd6` |
| `turn_interrupt/codex_transcript.ndjson` | `df22432b079fe5cc6ecaac5949d560a0b399c1afda40ef1703d07ca77ae49f68` |
| `turn_interrupt/claude_transcript.ndjson` | `ec1add44e9f24280ab8b94c1468399ff2ce2dfc6e880ee46a021a128fac379de` |
| `turn_interrupt_mid_tool/codex_transcript.ndjson` | `7278d56107529fe7fecb4010162f5551f6304dc078d033bde44b5411cfa94b68` |
| `turn_interrupt_mid_tool/claude_transcript.ndjson` | `8a2bbaa646cf05fa2a804d4dd875933825af6fda047b98e20024de43c057a065` |
| `tool_call_read_only_on_request/codex_transcript.ndjson` | `2af4913f2091759de4c15101d998717b1eaa16bae166eacc589383cd26abe55d` |
| `tool_call_read_only_on_request/claude_transcript.ndjson` | `4656125ba1ebfc3c54ab7bc6eb6eaa2f66fbf098a9a236c6dacb572903c748dc` |
| `thread_rollback/codex_transcript.ndjson` | `5bed7909cee41510e90da426c7e7e956546237d0627a233fe4ada44231db8683` |
| `thread_rollback/claude_transcript.ndjson` | `adeea7eb17c2bef726fb6556a0fad7c280c14c01122c9dee9da3c775321eec00` |
