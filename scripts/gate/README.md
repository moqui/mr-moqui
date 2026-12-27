# scripts/gate

The app gate: `./moq gate <component>`. The guide is [docs/tools/Gate.md](../../docs/tools/Gate.md).

- `standard.json`: the rules and limits, the same for every app.
- `gate.py`: the runner (Python 3 standard library).
- `component/app-gate`: the specs the runner starts in a gate runtime (`GatePrepare`, `GateRun`, and the client
  specs `GateWalk` and `GateLoad`). They read their request from the gate runtime's `tmp/gate/`; run them only
  through `./moq gate`.
- `test_gate.py`: unit tests of the runner. Run `python3 -m unittest discover -s scripts/gate -p 'test_*.py'`;
  `./moq test-framework` runs them.
