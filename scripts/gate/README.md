# scripts/gate

The app gate: `./moq gate <component>`. The guide is [docs/tools/Gate.md](../../docs/tools/Gate.md).

- `standard.json`: the rules and limits, the same for every app.
- `gate.mjs`: the runner, for Node 22.13 or later with no packages. `rules.mjs`: the parts of it that need no server.
- `component/app-gate`: the specs the runner starts in a gate runtime (`GatePrepare`, `GateRun`, and the client
  specs `GateWalk` and `GateLoad`). They read their request from the gate runtime's `tmp/gate/`; run them only
  through `./moq gate`.
- `gate.test.mjs`: the tests of `rules.mjs`. Run `node --test scripts/gate/gate.test.mjs`; `./moq verify-js` runs them.
