# moqui-vault

The vault crypto ([Vaults](../../docs/security/Vaults.md), plans/archive/Vault-Instances.md §3.2): keys, sealed
items, personal and vault keys, leases, recovery and one-time codes, with no I/O and no framework dependency. The
module overview is the doc comment of `src/lib.rs`.

- **Who builds it:** the server (`moqui-vault-server`, the `moqui vault` command), the apps (`moqui-client`, natively),
  and the browser module, a wasm build `scripts/vault-wasm.sh` makes on demand (feature `wasm`; no `getrandom`, no
  `wasm-bindgen`, so a new dependency must build for `wasm32-unknown-unknown` without them).
- **Features:** `std` (randomness from the OS), `json` (`ops::Session`, the module's JSON calls), `wasm`,
  `test-vectors`, and `fill`: the rules of which items may be filled where (`src/fill/`,
  [Autofill-Tools §3.4](../../plans/archive/Autofill-Tools.md#34-the-fill-core-and-its-rules)), for the apps only.
- **The Public Suffix List** in `data/` is MPL-2.0 and kept unmodified; `scripts/psl-update.sh` refreshes it
  (`--check` compares versions).
- **Tests:** `cargo test -p moqui-vault` (add `--features json` for the JSON shapes). The known-answer vectors are
  `testdata/vectors.json`, rewritten with `MOQUI_REGENERATE_VECTORS=1`.
