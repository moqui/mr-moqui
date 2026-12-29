# Review packet: stored secrets

What an outside reviewer of MR Moqui's stored-secret protection reads, in order, and how to run its tests. The design is
[Sealed-Secrets](../../plans/archive/Sealed-Secrets.md) (S10 asks for this review); the claims and their limits are
[Threat model: stored secrets](Attack-Surface-Data.md#threat-model-stored-secrets); each claim's test is a row of
[Proof-Tests, Stored secrets and Sealed start](Proof-Tests.md#stored-secrets).

## What to read

1. **The threat model**: the assets, the attackers, the controls that hold and the known gaps
   ([Attack-Surface-Data](Attack-Surface-Data.md#threat-model-stored-secrets)), with the secret inventory beside it.
2. **The seal** (`crates/moqui-core/src/seal/`): the root key and its keeper (`mod.rs`), `seal.json` (`file.rs`), the
   bootstrap secrets and the `SecretValue` data key (`bootstrap.rs`), the `SecretValue` rows (`secrets.rs`), recovery
   shares (`recovery.rs`), `rekey` and `rotate-root` (`rotate.rs`) and the move of the rows to a new root key's keys
   (`settle.rs`), the recovery bundle (`export.rs`), and the unseal methods (`methods/`: `passphrase`, `shamir`, `tpm`, `kms`, `transit`, `dev`). The operator socket and its peer
   check are `crates/moqui-host/src/operator/`.
3. **The primitives** (`crates/moqui-vault/src/`): AES-256-GCM with length-prefixed associated data (`aead.rs`), HKDF
   and Argon2id (`kdf.rs`), key types that zero on drop (`keys.rs`). The seal uses these; the vaults use them too
   ([Vaults](Vaults.md)).
4. **Field encryption** (`crates/moqui-entity/src/entity/crypto.rs`, `field_rw.rs`, `rewrap.rs`; the keyring in
   `crates/moqui-core/src/seal/keyring.rs`): the `v2` format (AES-256-GCM with the entity, field and primary key as
   associated data, a key for each field by HKDF), the blind index of a field found by value, the rewrap that moves
   Moqui Java values to `v2` and marks an entity v2 only, and the Java formats still read until then.
5. **Constant-time compares and the sign-in gate** (`crates/moqui-core/src/user/login.rs`, `System.secretEquals` in
   `script/host/globals.rs`): what Sealed-Secrets §3.6 asks and S7 builds.

## What to look for

- A key or a secret that reaches disk, a log, a cache or a script in the clear; a copy in memory that is not zeroed.
- A ciphertext that another row, field or generation opens (associated data), or a nonce that can repeat under one key.
- A path from the database, the conf or the environment to a weaker unseal method or to a key (the method is fixed at
  init in `seal.json`).
- A compare of a secret, MAC or digest that is not constant time.

## How to run the tests

```bash
cargo test -p moqui-vault
```

```bash
cargo test -p moqui-core --lib seal
```

```bash
cargo test -p moqui-entity crypto
```

```bash
cargo test -p moqui-host --lib a_secret_is_compared_in_constant_time
```

The full list, with the framework specs, is [Proof-Tests, Stored secrets](Proof-Tests.md#stored-secrets) and
[Sealed start](Proof-Tests.md#sealed-start). A real reboot with the TPM method is the acceptance test `SealedStart`
(`./moq accept framework --spec SealedStart`, on a Linux host with a TPM).

Report findings as [SECURITY.md](../../SECURITY.md) says.
