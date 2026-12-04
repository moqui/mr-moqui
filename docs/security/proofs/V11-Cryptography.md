# V11 Cryptography

The framework's status for each OWASP ASVS 5.0.0 requirement of chapter V11 at levels 1 and 2. The topic is in our words;
the requirement's own text is in [ASVS 5.0.0](https://github.com/OWASP/ASVS/tree/v5.0.0/5.0/en). How to read this
table, and what a status claims, is in the [index](README.md).

## V11.1 Cryptographic Inventory and Documentation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-11.1.1 | 2 | Written key management policy and key lifecycle | Gap | no written lifecycle policy; the keyring's purposes are versioned and `moqui operator rotate` adds a version, a signing key's previous one verifying for its purpose's lifetime (`plans/archive/Sealed-Secrets.md` §3.11, S2; `a_rotated_session_key_keeps_every_session_cookie_until_an_emergency`); keys outside the keyring are rotated by hand ([Run-Deploy, Sealed start](../../Run-Deploy.md)) | - |
| v5.0.0-11.1.2 | 2 | Maintained inventory of keys, algorithms and certificates | Gap | partial: the secret inventory in `docs/security/Attack-Surface-Data.md` and System › Security › Keys, which lists each keyring purpose's versions, ages and write counts and the other generated keys (`tools/screen/System/Security/Keys.xml`); no kept inventory of algorithms, certificates or permitted uses | - |

## V11.2 Secure Cryptography Implementation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-11.2.1 | 2 | Crypto from validated libraries, no home-made primitives | Framework | rustls, rcgen, DKIM and edge keys on `aws-lc-rs` (`moqui-host/src/tls.rs` `server_config`); RustCrypto `aes`, `cbc`, `pbkdf2`, `sha2`, `hmac`; `argon2`; `getrandom`; `hpke` with RustCrypto `ml-kem` and `x-wing` for the hybrid MLKEM768-X25519 key exchange of the vault's wraps and of age's post-quantum recipient (workspace `Cargo.toml`; `x-wing` and `ml-kem` say of themselves that they have had no independent audit, and the hybrid keeps X25519 beside them); no own primitive seen; aws-lc-rs without its FIPS feature; `rsa` 0.10, constant time on `crypto-bigint` (RUSTSEC-2023-0071 fixed there), signs with blinding (`moqui-lib/src/signer.rs`) | `tls_tests.rs` `cryptography_comes_from_the_validated_libraries_and_none_is_home_made` (in-process) |
| v5.0.0-11.2.2 | 2 | Algorithms and keys swappable, data re-encryptable | Gap | a stored field names its format and key version (`v2:<keyId>:…`, `crypto.rs` `seal_v2`), `moqui operator rotate field` adds a field key version and `rewrap#EncryptedFields` moves every row and audit copy to it (`a_rotated_field_key_writes_under_the_new_version_and_reads_the_old`, `a_blind_index_finds_rows_under_the_previous_and_current_field_key`, `rewrap_tests.rs`); the signing keys have versions with a key id (`a_rotated_session_key_keeps_every_session_cookie_until_an_emergency`); the argon2 cost is the conf's (`user-facade/password/@argon2-memory-kib`, `@argon2-passes`) and a stored hash under it, as a legacy one, is made again at the next sign-in (`an_argon2_hash_under_the_confs_cost_is_made_again_at_the_next_sign_in`); not met: one AEAD only (AES-256-GCM) | - |
| v5.0.0-11.2.3 | 2 | Every primitive gives at least 128-bit security | Gap | DES (56-bit) still decrypts through `decrypt-alt` (`known_gap_des_ciphertext_still_decrypts_through_the_alternates`); DKIM key made RSA-2048, about 112-bit (`moqui-mail/src/auth.rs` `generate`; seen, not in register); TLS suites, AES-128, P-256 and Ed25519 elsewhere | - |

## V11.3 Encryption Algorithms

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-11.3.1 | 1 | No ECB or weak padding schemes | Gap | a field is written as AES-256-GCM with a random nonce and no padding (`crypto.rs` `seal_v2`; `equal_plaintexts_give_different_stored_values`, `values_with_a_shared_prefix_share_no_ciphertext`); not met: a value in a Moqui Java format (CBC with a constant or stored IV, PKCS#7, no MAC) is still read in an entity the rewrap has not marked v2 only (`crypto.rs` `decode_stored`; `decrypt_java_des_hex_and_custom_iv`); no ECB and no RSA PKCS#1 v1.5 encryption seen | - |
| v5.0.0-11.3.2 | 1 | Authenticated ciphers and modes for stored data | Gap | every write of an encrypted field is AES-256-GCM with the entity, field and primary key as associated data (`crypto.rs` `seal_v2`); not met: the Java formats (AES-128-CBC PBE, DES-CBC) are decrypt-only but still read until the rewrap marks an entity v2 only (`an_old_format_value_in_an_entity_marked_v2_only_is_refused`; `known_gap_des_ciphertext_still_decrypts_through_the_alternates`) | - |
| v5.0.0-11.3.3 | 2 | Ciphertext tampering detected by AEAD or MAC | Gap | a changed, cut or moved `v2` value does not open (`a_changed_cut_or_moved_value_does_not_open`, `a_ciphertext_swapped_into_another_row_does_not_open`); not met: in an entity not yet marked v2 only, a database writer can put a Java-format value, which has no MAC, in place of a `v2` one (`crypto.rs` `decode_stored`; `an_old_format_value_in_an_entity_marked_v2_only_is_refused` shows the mark) | - |

## V11.4 Hashing and Hash-based Functions

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-11.4.1 | 1 | Approved hash functions only, never MD5 | Gap | MD5 in PBEWithMD5AndDES decrypt (`crypto.rs` `pbes1_md5_des`; `known_gap_des_ciphertext_still_decrypts_through_the_alternates`); MD5 SIP digest for legacy phones (`service/sip_credential.rs`) | - |
| v5.0.0-11.4.2 | 2 | Passwords stored with a slow password hash | Framework | argon2id at the conf's cost, m=64 MiB, t=3, p=1 as shipped and never under m=19 MiB, t=2 (`moqui-core/src/user/password.rs` `hash_password`, `user/policy.rs` `argon2_cost`); a legacy SHA hash, or an argon2 one under the cost, becomes argon2id at it at the next sign-in | `hash_password_is_an_argon2id_phc_string`, `a_new_hash_is_at_the_confs_cost_and_a_cheaper_stored_one_is_under_it` (`password.rs`), `a_legacy_hash_verifies_and_the_stored_value_becomes_an_argon2_string`, `an_argon2_hash_under_the_confs_cost_is_made_again_at_the_next_sign_in` (`user/login_tests.rs`) |
| v5.0.0-11.4.3 | 2 | Signature and integrity hashes collision resistant, long enough | Framework | QZ Tray signatures are SHA512withRSA (`web/mod.rs` `qz_signer`, `QZ_SIGNATURE`; the page asks QZ Tray for SHA-512, `MoquiQzComponent.js`), not the SHA-1 of Java's `SimpleSigner` default; HMAC-SHA256 session MAC (`user/session.rs` `sign_session`), SHA-256 certificate pins (`tls_pin.rs`) | `sha512_with_rsa_matches_openssl` (`moqui-lib/src/signer.rs`) |
| v5.0.0-11.4.4 | 2 | Keys from passwords use a stretching KDF | Framework | a passphrase that unseals the root key is stretched by Argon2id at 256 MiB, 3 passes (`seal/methods/passphrase.rs`), and a production instance refuses a cheaper cost; a vault passphrase is Argon2id too (`moqui-vault/src/kdf.rs`); on a sealed server the field keys are random keyring keys, not derived from a password (`the_field_key_is_256_bits_from_hkdf_with_a_key_for_each_field`); a Moqui Java value under the 10-iteration PBKDF2 pass is decrypt-only (11.3.2) | `a_production_instance_refuses_a_passphrase_seal_under_the_server_cost` (`crates/moqui-core/src/seal/tests.rs`), `argon2id_at_the_floor_depends_on_the_salt` (`crates/moqui-vault/src/kdf_tests.rs`) (in-process) |

## V11.5 Random Values

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-11.5.1 | 2 | Unguessable values from a CSPRNG, 128 bits or more | Gap | `getrandom` throughout, no UUID tokens: session id and token 160 bits (`session.rs` `random_hex`), login key 240 (`user/login.rs`), generated secrets 256 (`context/conf_env.rs` `generate_secrets`); not met: `reset#Password` makes a 12-character reset password, 72 bits (`UserServices.xml` `randomString(12)`; seen, not in register) | - |

## V11.6 Public Key Cryptography

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-11.6.1 | 2 | Approved key generation and signature algorithms | Framework | keys: ECDSA P-256 by `rcgen` (`cluster/mod.rs`, `tls.rs`, `acme/order.rs`), Ed25519 (`edge_link/member_key.rs`, SSH host key), RSA-2048 DKIM by aws-lc-rs; QZ Tray signature SHA512withRSA (`web/mod.rs` `qz_signer`) | `sha512_with_rsa_matches_openssl` (`moqui-lib/src/signer.rs`) |
