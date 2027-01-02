# Crypto inventory

Every file of this repository that uses cryptography, by what it calls, and what for. What each key and algorithm is allowed to do is
the [Key policy](Key-Policy.md); this page is how a use that is not in it is found. A test reads the code and compares
(`crates/moqui-release/src/crypto_inventory_tests.rs`): a new file that encrypts, signs, hashes or takes random bytes, or a new kind
of call in a listed one, fails until it is here, and so does a row of what is gone.

The kinds of call: `encrypt` and decrypt, or a key made for it; `agree` on a key; `sign`, or check a signature; `mac`, a keyed hash made or
checked; `derive`, a key from a key or a hash from a password; `certificate`, one made, or a TLS end set up; `hash`; `random`. Rust, the scripts
and XML actions of the framework's components and the Android code are read; tests, build output and what others wrote (the
vendored patches, the browser's libraries) are not. An application's repository is its own to read.

To add a use: read it against the [algorithms](Key-Policy.md#algorithms), run `UPDATE_GOLDEN=1 cargo test -p moqui-release
crypto_inventory`, write what the new row is for, and add a new key or algorithm to the key policy.

## What protects something

| File | Calls | What for |
| --- | --- | --- |
| `crates/moqui-channels/src/jmp_client.rs` | certificate | The TLS client of an XMPP account on another server |
| `crates/moqui-channels/src/providers/sinch.rs` | mac, hash | Checks the HMAC-SHA256 of Sinch's webhooks |
| `crates/moqui-channels/src/providers/telnyx.rs` | sign, hash | Checks the Ed25519 signature of Telnyx's webhooks |
| `crates/moqui-channels/src/providers/twilio.rs` | mac, hash | Checks the HMAC-SHA1 of Twilio's webhooks, as Twilio defines it |
| `crates/moqui-client/src/mesh/line.rs` | mac, hash | The proof on a line an app sends through a mesh radio (HMAC-SHA256) |
| `crates/moqui-client/src/pins.rs` | certificate | The TLS of the app's requests and sockets to its server, by the OS's trust store and the keys a build may pin |
| `crates/moqui-core/src/cluster/mod.rs` | certificate, hash | The certificate the members of a cluster share (ECDSA P-256) |
| `crates/moqui-core/src/google_auth.rs` | sign | Signs a Google service account's token (RSA, SHA-256) |
| `crates/moqui-core/src/listeners/members.rs` | mac, hash | The MAC of a listener change told to the other members |
| `crates/moqui-core/src/notify/push_crypto.rs` | encrypt, agree, sign, derive, hash, random | Web Push: encrypts each message for one browser (ECDH P-256, HKDF, AES-128-GCM) and signs the VAPID token (ES256) |
| `crates/moqui-core/src/pass_authority.rs` | mac, hash | The PASS authority's session handles (HMAC-SHA256) |
| `crates/moqui-core/src/script/host/archive.rs` | mac, hash | `ec.resource.hmac` and the digests scripts ask for; SHA-1 for a format that needs it |
| `crates/moqui-core/src/script/host/files.rs` | mac, hash, random | Grants of a script (`makeGrant`), HMAC-SHA256 |
| `crates/moqui-core/src/seal/bootstrap.rs` | encrypt, derive, random | Seals the bootstrap secrets of `seal.json` (AES-256-GCM under a key from the root key) |
| `crates/moqui-core/src/seal/file.rs` | mac, derive, hash | The MAC of `seal.json`, its key from the root key |
| `crates/moqui-core/src/seal/keyring.rs` | encrypt, derive, random | Wraps the keyring's keys, and seals small values under them (AES-256-GCM) |
| `crates/moqui-core/src/seal/methods/passphrase.rs` | encrypt, derive, random | Wraps the root key under a passphrase (Argon2id, AES-256-GCM) |
| `crates/moqui-core/src/seal/methods/shamir.rs` | encrypt, random | Wraps the root key under a key split into shares |
| `crates/moqui-core/src/seal/mod.rs` | derive, hash, random | Makes the root key, and derives keys from it |
| `crates/moqui-core/src/seal/recovery.rs` | encrypt, hash, random | The recovery key, its shares and the salted hash of each |
| `crates/moqui-core/src/seal/secrets.rs` | encrypt, hash, random | Seals the `SecretValue` rows (AES-256-GCM), and makes generated secrets |
| `crates/moqui-core/src/seal/settle.rs` | encrypt | Opens what a key from before a new root key sealed, until every row is under the new ones (AES-256-GCM) |
| `crates/moqui-core/src/service/call_media.rs` | mac, hash | TURN credentials (HMAC-SHA1, as TURN defines them) |
| `crates/moqui-core/src/service/chat_bridge_edge.rs` | mac, hash | The MAC of a webhook an edge node hands on |
| `crates/moqui-core/src/service/chat_bridge_web.rs` | mac, hash, random | The addresses a network fetches a message's files at (HMAC-SHA256) |
| `crates/moqui-core/src/service/chat_keys.rs` | mac, hash | The key a browser's chat store is sealed under (HMAC-SHA256 of the user and device) |
| `crates/moqui-core/src/service/chat_push.rs` | mac, hash, random | The collapse key of a chat push and of an FCM push (HMAC-SHA256) |
| `crates/moqui-core/src/service/derived/store.rs` | mac, hash | The names of kept pictures and read books in their store, which nobody can work out from the file (HMAC-SHA256, 160 bits kept) |
| `crates/moqui-core/src/service/mesh_admin.rs` | mac, hash, random | Confirms an administrator's command over a mesh (HMAC-SHA256) |
| `crates/moqui-core/src/service/queued_authz.rs` | mac, hash | The MAC of a queued service call's grant |
| `crates/moqui-core/src/service/system_sync/message.rs` | mac, hash | The HMAC of messages between systems, made and checked |
| `crates/moqui-core/src/user/password.rs` | mac, derive, hash, random | Password hashes: Argon2id; the digests and PBKDF2 of Moqui Java and SCRAM read |
| `crates/moqui-core/src/user/session.rs` | mac, hash, random | The signature of the session cookie (HMAC-SHA256) |
| `crates/moqui-core/src/web/mod.rs` | mac, hash | The signature of cookies and view keys (HMAC-SHA256) |
| `crates/moqui-desktop/src/backup_key.rs` | encrypt | The age key pair that opens this desktop's own backups |
| `crates/moqui-drivers/src/embedded.rs` | encrypt | Seals a backup of the embedded database to its age recipients |
| `crates/moqui-drivers/src/pg_tls.rs` | certificate | TLS to PostgreSQL, with the certificate of this side when set |
| `crates/moqui-entity/src/entity/crypto.rs` | encrypt, mac, derive, hash, random | Encrypted fields (AES-256-GCM) and their blind index (HMAC-SHA256); the formats of Moqui Java, read in a migration alone |
| `crates/moqui-entity/src/entity/watch/forms.rs` | mac | The key of a form edited together and the mark that stands for a user at a record (SipHash-1-3, 64 bits), which the page is sent |
| `crates/moqui-entity/src/entity/watch/column.rs` | mac | The hash of a field's value that a list of an open page goes by, for the other members of a cluster and for a page read from a replica (SipHash-1-3 under the key of `key.rs`) |
| `crates/moqui-entity/src/entity/watch/grounds.rs` | mac | The names of the finds that entity filters are made of, by which equal ones are held once, in memory (the same) |
| `crates/moqui-entity/src/entity/watch/key.rs` | mac, hash, random | The key that Entity Watch hashes the records on open pages with (SipHash-1-3): made from the session cookie key as the server starts (HMAC-SHA256 with a label, then SHA-256 with another), so that the members of a cluster name a record alike; random in a process that starts no server |
| `crates/moqui-entity/src/entity/watch/lists.rs` | mac | The names of the lists of open pages and of their filters, so (the same) |
| `crates/moqui-entity/src/entity/watch/sealed.rs` | encrypt, derive, random | The key of a row that another member of the cluster may have to ask the database for: sealed with AES-256-GCM, bound to the entity's name, under a key of its message (HKDF-SHA256 with random bytes) from one derived from the session cookie key |
| `crates/moqui-git/src/ci/attest.rs` | mac, hash | The attestation of a deployment (HMAC-SHA256) |
| `crates/moqui-git/src/server/lfs.rs` | mac, hash, random | The tokens of Git LFS actions (HMAC-SHA256) |
| `crates/moqui-git/src/service/hosting.rs` | mac, hash | The signature of the webhooks a repository sends (HMAC-SHA256) |
| `crates/moqui-host/src/acme/challenge.rs` | certificate | The self-signed certificate that answers an ACME challenge |
| `crates/moqui-host/src/acme/check.rs` | certificate | The TLS client that checks a name before it is set up |
| `crates/moqui-host/src/acme/order.rs` | certificate, hash | A certificate's key and request (ECDSA P-256), and the ACME account's key |
| `crates/moqui-host/src/cluster_edge/mod.rs` | certificate, hash | Mutual TLS between the members of a cluster |
| `crates/moqui-host/src/dev_issuer.rs` | certificate, hash | The development certificate authority |
| `crates/moqui-host/src/edge_link/accept.rs` | certificate | The edge node's TLS of the link |
| `crates/moqui-host/src/edge_link/member_key.rs` | sign, hash, random | A member's own key on the edge link (Ed25519), made and checked |
| `crates/moqui-host/src/edge_link/pair.rs` | certificate | The local node's TLS of the edge link |
| `crates/moqui-host/src/edge_link/probe.rs` | certificate, hash | The TLS client of the edge wizard's check |
| `crates/moqui-host/src/edge_link/store.rs` | certificate | Reads a paired node's certificate key |
| `crates/moqui-host/src/lan/mod.rs` | certificate | The certificate the apps pin on the local network |
| `crates/moqui-host/src/link/identity.rs` | certificate, hash | A link's certificate, made from its Ed25519 key |
| `crates/moqui-host/src/manage_link/accept.rs` | encrypt, certificate, random | The manager's end of its link: TLS, and what it seals to an instance |
| `crates/moqui-host/src/manage_link/bundle.rs` | encrypt, random | The bootstrap bundle, sealed to a new instance's key (HPKE, X-Wing) |
| `crates/moqui-host/src/manage_link/commands.rs` | sign, hash | Checks what the manager signed (Ed25519) |
| `crates/moqui-host/src/manage_link/dial.rs` | encrypt, certificate, random | The instance's end of the manager link: TLS, and opening what is sealed to it |
| `crates/moqui-host/src/manage_link/key.rs` | encrypt, sign, derive, random | The instance's link key: its Ed25519 and hybrid keys from one seed |
| `crates/moqui-host/src/manage_link/shares.rs` | sign, random | Checks the holders' signatures, and makes their shares |
| `crates/moqui-host/src/manage_link/unseal.rs` | encrypt, random | The transit method: the root key sealed to the manager's key |
| `crates/moqui-host/src/media/variant.rs` | mac | The address of a media file's variant (HMAC-SHA256) |
| `crates/moqui-host/src/pass_authority/client.rs` | certificate | The TLS client of a PASS node to its authority |
| `crates/moqui-host/src/rtc/turn_probe.rs` | certificate | The TLS client of the TURN check |
| `crates/moqui-host/src/ssh/algorithms.rs` | hash | The names of the SSH key types the host offers: RSA signatures over SHA-512 or SHA-256 |
| `crates/moqui-host/src/ssh/cluster.rs` | sign, hash, random | The keys of the SSH transport between members (Ed25519, from the cluster's key) |
| `crates/moqui-host/src/sso.rs` | sign | The keys of a sign-in provider's tokens, and Apple's client secret (ES256) |
| `crates/moqui-host/src/term/token.rs` | mac, hash | The token of a program inside a terminal session (HMAC-SHA256) |
| `crates/moqui-host/src/test_client/mod.rs` | mac | `moqui test-client` only: a spec's own signature |
| `crates/moqui-host/src/test_client/raw.rs` | certificate | `moqui test-client` only: the TLS client of a raw request |
| `crates/moqui-host/src/tls.rs` | certificate, hash | The certificates and TLS of the listeners |
| `crates/moqui-host/src/tui_remote.rs` | certificate | The TLS client of the terminal client |
| `crates/moqui-host/src/vault_cmd/managed.rs` | encrypt, sign, random | A holder's steps of a managed instance's recovery: opens and signs a share |
| `crates/moqui-instance/src/database.rs` | mac, hash, random | The SCRAM verifier of a managed database's role |
| `crates/moqui-instance/src/kinds.rs` | certificate | The certificates of a managed database and helper (ECDSA P-256) |
| `crates/moqui-instance/src/link.rs` | encrypt, hash | The manager's rules of its link: seals the bundle |
| `crates/moqui-instance/src/shares.rs` | encrypt, sign, hash | The manager's part of a recovery: checks signatures, passes sealed shares on |
| `crates/moqui-instance/src/transit.rs` | encrypt, sign, random | The manager's transit key: opens and seals an instance's root key |
| `crates/moqui-lib/src/age.rs` | encrypt, mac, derive, hash, random | The age file format of sealed backups (X25519 or X-Wing, HKDF, ChaCha20-Poly1305) |
| `crates/moqui-lib/src/dev_ca.rs` | certificate | Trust in the development certificate authority |
| `crates/moqui-lib/src/lan.rs` | certificate | The TLS verifier of the local network path, by the pinned key |
| `crates/moqui-lib/src/signer.rs` | sign, hash, random | RSA signatures with a PEM key |
| `crates/moqui-lib/src/sigv4.rs` | mac, hash | Signs requests to S3 and AWS KMS (Signature Version 4) |
| `crates/moqui-llm/src/agent_watch/endpoint.rs` | hash | The name an agent's connection has in the list an administrator chooses a wake endpoint's from, in place of its id, which may hold the hash of a key (SHA-256, 64 bits kept) |
| `crates/moqui-llm/src/agent_watch/target.rs` | hash | What a watched page, sheet, record or screen was, to tell that it is another (SHA-256 with the watch's id, 64 bits kept) |
| `crates/moqui-llm/src/mcp/oauth/proof.rs` | sign, hash | The proofs of an MCP client's key (ES256 and Ed25519, checked alone; SHA-256 for a key's thumbprint and the token a proof names) |
| `crates/moqui-llm/src/mcp/state.rs` | mac, hash, random | The MCP server's state of a write that waits (HMAC-SHA256) |
| `crates/moqui-mail/src/auth.rs` | sign, hash | DKIM: signs outgoing mail (RSA or Ed25519, SHA-256), checks incoming |
| `crates/moqui-mail/src/fake_servers.rs` | sign, random | Tests only: a fake sign-in provider's key |
| `crates/moqui-mail/src/inbound.rs` | certificate | The TLS client of IMAP and POP3 |
| `crates/moqui-mail/src/oauth.rs` | sign, hash, random | Checks the ID token of a mail account's sign-in, and its PKCE |
| `crates/moqui-ml-helper/src/api/tls.rs` | certificate | The TLS of the ML helper's own listener |
| `crates/moqui-mobile/gen/android/app/src/main/java/org/moqui/mobile/KeyVault.kt` | encrypt | The phone's keystore key that seals the app's keys (AES-GCM) |
| `crates/moqui-mobile/gen/android/app/src/main/java/org/moqui/mobile/LocationQueue.kt` | encrypt, hash, random | Seals the positions that wait on the phone (AES-GCM) |
| `crates/moqui-mobile/src/calls.rs` | mac, hash, random | The MAC of an incoming call's push |
| `crates/moqui-mobile/src/push.rs` | encrypt, agree, derive, hash, random | Opens the pushes encrypted to the phone (ECDH P-256, HKDF, AES-128-GCM) |
| `crates/moqui-report/src/cases.rs` | mac, hash | The digest that stands for a person in the `cases` dataset, which only counts the people of a group (HMAC-SHA256, 128 bits kept) |
| `crates/moqui-report/src/recovery/execute.rs` | mac, hash | Signs a recovery action's request to its adapter (HMAC-SHA256) |
| `crates/moqui-rtc/src/turn/mod.rs` | mac, hash | Checks TURN credentials (HMAC-SHA1, as TURN defines them) |
| `crates/moqui-sip/src/digest.rs` | mac, hash, random | SIP digest: SHA-512/256, SHA-256, and MD5 for what knows nothing else |
| `crates/moqui-sip/src/lib.rs` | certificate | The TLS of SIP |
| `crates/moqui-sip/src/ua.rs` | certificate, hash | The TLS client of a trunk, and its digest answer |
| `crates/moqui-vault-server/src/common.rs` | encrypt | Reads the vaults' sealed records |
| `crates/moqui-vault-server/src/deposit.rs` | encrypt, sign, random | The deposit key of a vault: seals an item to it, checks its signature |
| `crates/moqui-vault-server/src/lease/key.rs` | sign, derive | The server's lease key (Ed25519) |
| `crates/moqui-vault-server/src/lease/mod.rs` | encrypt, random | Opens the items of a lease, in memory |
| `crates/moqui-vault-server/src/personal.rs` | derive | Holds a personal key's derivation to its floor |
| `crates/moqui-vault/src/aead.rs` | encrypt | The vault's AES-256-GCM, which the seal and the encrypted fields use too |
| `crates/moqui-vault/src/delivery.rs` | encrypt, hash | A value sealed to one person's key |
| `crates/moqui-vault/src/hpke.rs` | encrypt, derive, random | Wraps to a public key: HPKE with X25519MLKEM768 (X-Wing) |
| `crates/moqui-vault/src/kdf.rs` | encrypt, derive, hash | Argon2id and HKDF-SHA256 |
| `crates/moqui-vault/src/lease.rs` | encrypt, hash | The statement and the wraps of a lease |
| `crates/moqui-vault/src/machine.rs` | encrypt, derive | The seal of an environment's machine access |
| `crates/moqui-vault/src/managed.rs` | encrypt, hash | The bundle, transit and shares of a managed instance |
| `crates/moqui-vault/src/ops.rs` | encrypt | The browser module's calls |
| `crates/moqui-vault/src/ops_json.rs` | encrypt, derive | The JSON shapes of the module's records |
| `crates/moqui-vault/src/otp.rs` | mac, hash | The codes of authenticator apps (HMAC-SHA1, SHA-256 or SHA-512) |
| `crates/moqui-vault/src/passkey.rs` | encrypt, sign, hash | The passkeys a vault holds (ES256) |
| `crates/moqui-vault/src/personal.rs` | encrypt, derive | A person's key pairs, sealed under the vault password |
| `crates/moqui-vault/src/recovery.rs` | encrypt, derive, hash | The organization's recovery key |
| `crates/moqui-vault/src/sign.rs` | sign | Ed25519 signatures over statements |
| `crates/moqui-vault/src/stream.rs` | encrypt, derive, hash | A large file sealed in chunks (AES-256-GCM under a key of its own, by HKDF-SHA256, from a header that each encryptor makes for its one pass) |
| `crates/moqui-vault/src/vault.rs` | encrypt, derive, hash | The keys of a vault and of its items |
| `crates/moqui-vault/src/vectors.rs` | encrypt, derive | Tests only: the known-answer vectors |
| `crates/moqui-xmpp/src/client.rs` | mac, derive, hash | SCRAM as a client of another XMPP server |
| `crates/moqui-xmpp/src/fast.rs` | mac, hash, random | The tokens a client signs in with again (HMAC-SHA256) |
| `crates/moqui-xmpp/src/s2s/cert.rs` | certificate | The TLS between XMPP servers |
| `crates/moqui-xmpp/src/s2s/dialback.rs` | mac, hash | Dialback keys (HMAC-SHA256) |
| `crates/moqui-xmpp/src/scram.rs` | mac, derive, hash, random | SCRAM-SHA-256 of XMPP clients |
| `runtime/components/base/framework/service/org/moqui/call/Voicemail.js` | derive | Checks a mailbox's PIN (Argon2id) |
| `runtime/components/base/framework/service/org/moqui/chat/ChatKeyServices.xml` | encrypt | Names the browser's Olm machine in a description; the server opens nothing |
| `runtime/components/base/framework/service/org/moqui/chat/XmppFederation.js` | mac, hash | The token of an XMPP download address |
| `runtime/components/base/framework/service/org/moqui/impl/FactorRecovery.js` | derive, hash, random | The one-time code of a second factor's recovery, stored as a hash |
| `runtime/components/base/framework/service/org/moqui/impl/SignInCode.js` | derive, random | The sign-in code of a user with no mailbox, stored as a password hash |
| `runtime/components/base/framework/service/org/moqui/impl/UserServices.xml` | derive, hash, random | Password hashes and one-time codes, by `ec.user` |
| `runtime/components/base/framework/service/org/moqui/public/Account.js` | derive, hash, random | The codes and passwords of the public account pages, by `ec.user` |
| `runtime/components/base/framework/service/org/moqui/resource/FileServices.xml` | sign, derive, hash, random | The password of a shared link, and the grant it gives |
| `runtime/components/base/webroot/screen/webroot/js/MoquiLib.js` | encrypt, random | Seals drafts, unsent messages and changes that wait for a network in the browser (AES-256-GCM) |
| `runtime/components/base/webroot/screen/webroot/js/WebrootBookReader.js` | random | The key of a note in a book, by which one that is sent twice is one (96 random bits) |
| `runtime/components/base/webroot/screen/webroot/js/WebrootCrypto.js` | encrypt, derive, hash, random | End to end encrypted chat: the browser's Olm machine, its store and files |
| `runtime/components/base/webroot/screen/webroot/js/WebrootMediaMarks.js` | random | The key of a bookmark or note that a page makes, by which one that is sent twice is one (96 random bits) |
| `runtime/components/base/webroot/screen/webroot/js/WebrootMediaProgress.js` | random | The key by which the places of one person's browsers are told apart, made for the account and gone with a sign-out (128 random bits) |
| `runtime/components/base/webroot/screen/webroot/js/WebrootPageQueue.js` | random | The key of a change that waits in a page, by which one that is sent twice is done once (96 random bits) |
| `runtime/components/base/webroot/screen/webroot/js/WebrootSFrame.js` | encrypt, sign, derive | End to end encrypted calls (SFrame: AES-128-GCM, HKDF) |

## Digests and random values

Files that only hash (a content address, a digest that tells two texts apart, a token stored as its hash) or take random bytes (ids,
tokens, nonces), by directory.

- `crates/moqui-calc/src`: `room.rs` hash; `scope.rs` hash
- `crates/moqui-channels/src/bluebubbles`: `mod.rs` hash
- `crates/moqui-channels/src/groupme`: `mod.rs` hash
- `crates/moqui-channels/src/mesh`: `inbound.rs` hash
- `crates/moqui-channels/src/providers/twilio`: `group.rs` hash
- `crates/moqui-client/src`: `account.rs` hash; `sso.rs` hash, random
- `crates/moqui-client/src/carddav`: `plan.rs` hash, random
- `crates/moqui-client/src/packages`: `download.rs` hash
- `crates/moqui-client/src/store`: `attach.rs` random; `outbox.rs` random
- `crates/moqui-client/src/vault`: `host.rs` random; `mod.rs` random
- `crates/moqui-code/src`: `environment.rs` random; `run_dataset.rs` hash
- `crates/moqui-collab/src`: `board.rs` hash; `lib.rs` hash
- `crates/moqui-collab/src/form`: `long.rs` hash
- `crates/moqui-core/src/cluster`: `lock.rs` random
- `crates/moqui-core/src/resource`: `locks.rs` hash
- `crates/moqui-core/src/resource/disk`: `objects.rs` hash
- `crates/moqui-core/src/resource/malware`: `mod.rs` hash; `services.rs` hash
- `crates/moqui-core/src/screen`: `static_files.rs` hash
- `crates/moqui-core/src/screen/statics`: `report.rs` random
- `crates/moqui-core/src/script/host`: `globals.rs` hash; `sqlite.rs` random; `web.rs` hash
- `crates/moqui-core/src/script/theme`: `compose.rs` random
- `crates/moqui-core/src/seal`: `origin.rs` hash
- `crates/moqui-core/src/seal/methods`: `kms.rs` hash
- `crates/moqui-core/src/search/postgres`: `mod.rs` random
- `crates/moqui-core/src/service`: `chat_bridge.rs` hash; `chat_bridge_relay.rs` hash; `chat_link.rs` hash; `images.rs` random; `object_store.rs` hash, random; `replay_store.rs` hash; `semaphore.rs` hash; `sip_credential.rs` hash, random; `speech.rs` hash; `sso_app.rs` hash; `user_keys.rs` hash, random; `web_push.rs` hash
- `crates/moqui-core/src/service/book`: `package.rs` hash
- `crates/moqui-core/src/service/derived`: `pictures.rs` hash
- `crates/moqui-core/src/telemetry`: `ingest.rs` hash; `maintenance.rs` hash; `mod.rs` hash, random; `volume.rs` random
- `crates/moqui-core/src/user`: `factor.rs` random; `login.rs` random; `screen.rs` hash; `totp.rs` hash
- `crates/moqui-core/src/user/filter`: `maps.rs` hash
- `crates/moqui-core/src/web`: `multipart.rs` hash
- `crates/moqui-dav/src/dav`: `locks.rs` random; `mod.rs` hash
- `crates/moqui-desktop/acceptance`: `tools-walk.mjs` hash
- `crates/moqui-desktop/acceptance/site`: `passkey.html` random
- `crates/moqui-devkit/src/deploy`: `conf_edit.rs` hash
- `crates/moqui-devkit/src/entity_lint`: `rules.rs` hash
- `crates/moqui-devkit/src/index`: `mod.rs` hash
- `crates/moqui-devkit/src/testkit`: `results.rs` hash
- `crates/moqui-entity/src/entity`: `field_rw.rs` random; `sequence.rs` random
- `crates/moqui-entity/src/entity/value`: `grant_period.rs` hash
- `crates/moqui-entity/src/resource`: `blob.rs` hash, random
- `crates/moqui-entity/src/transaction`: `manager.rs` random
- `crates/moqui-git/src`: `archive.rs` hash, random; `db.rs` hash; `lease.rs` random; `merge.rs` hash; `ops.rs` hash; `reach.rs` hash
- `crates/moqui-git/src/ci`: `token.rs` hash, random
- `crates/moqui-git/src/ci/driver`: `mod.rs` hash
- `crates/moqui-git/src/ci/runner`: `mod.rs` hash, random
- `crates/moqui-git/src/gc`: `local.rs` hash
- `crates/moqui-git/src/server`: `pack_in.rs` hash; `pack_out.rs` hash; `push.rs` hash; `receive.rs` hash; `upload.rs` hash
- `crates/moqui-host/src`: `embedded_checksum.rs` hash; `http.rs` hash; `install.rs` hash; `models_cmd.rs` hash
- `crates/moqui-host/src/command`: `shell.rs` hash
- `crates/moqui-host/src/edge_link`: `balance.rs` hash; `web.rs` hash
- `crates/moqui-host/src/media`: `mod.rs` hash, random
- `crates/moqui-host/src/monitor`: `receiver.rs` hash
- `crates/moqui-host/src/operator`: `commands.rs` hash
- `crates/moqui-host/src/sip`: `jingle_media.rs` random
- `crates/moqui-host/src/ssh`: `client.rs` hash; `intake.rs` hash; `server.rs` hash
- `crates/moqui-host/src/test_client`: `browser.rs` hash; `prelude.js` hash
- `crates/moqui-host/src/test_client/load`: `pace.rs` random
- `crates/moqui-host/src/vault_cmd`: `client.rs` random; `mod.rs` random
- `crates/moqui-instance/src`: `common.rs` random; `deploy.rs` random; `monitor.rs` hash, random; `plan.rs` hash; `provision.rs` hash, random; `services.rs` hash; `ssh.rs` random
- `crates/moqui-instance/src/rotate`: `mod.rs` random
- `crates/moqui-lib/src`: `json.rs` hash; `private_fs.rs` random; `s3.rs` hash; `tls_pin.rs` hash
- `crates/moqui-lib/src/docker`: `podman.rs` random
- `crates/moqui-llm/src`: `remote_member.rs` hash, random; `usage.rs` hash
- `crates/moqui-llm/src/a2a`: `client.rs` random; `push.rs` random
- `crates/moqui-llm/src/approval`: `mod.rs` random; `ticket.rs` random
- `crates/moqui-llm/src/approval/auto`: `results.rs` hash
- `crates/moqui-llm/src/assist`: `canvas.rs` random
- `crates/moqui-llm/src/constitution`: `services.rs` hash
- `crates/moqui-llm/src/gateway`: `mod.rs` hash
- `crates/moqui-llm/src/helpers`: `mod.rs` hash; `pool.rs` hash
- `crates/moqui-llm/src/local`: `admin.rs` hash; `admin_engine.rs` hash; `models.rs` hash
- `crates/moqui-llm/src/mcp/oauth`: `clients.rs` hash; `consent.rs` hash
- `crates/moqui-llm/src/provider`: `chat_completions.rs` hash; `classify.rs` random
- `crates/moqui-llm/src/tools`: `plan.rs` hash
- `crates/moqui-llm/src/ui`: `write.rs` random
- `crates/moqui-mail/src`: `discover.rs` random; `edge_mail.rs` hash; `implementation.rs` random; `scan.rs` hash
- `crates/moqui-mesh/src/fake`: `radio.rs` hash
- `crates/moqui-mesh/src/meshcore`: `client.rs` hash
- `crates/moqui-ml-api/src`: `chat.rs` hash
- `crates/moqui-ml-helper/src/api`: `keys.rs` hash
- `crates/moqui-ml-helper/src/standalone`: `mod.rs` hash; `pull.rs` hash; `scripts.rs` hash
- `crates/moqui-ml-meta/src/store`: `checked.rs` hash; `hand.rs` hash; `mod.rs` hash; `shared.rs` hash
- `crates/moqui-ml/src/js`: `files.rs` hash; `library.rs` hash; `weights.rs` hash
- `crates/moqui-ml/src/ops/qwen4/vision`: `held.rs` hash; `prepare.rs` hash
- `crates/moqui-ml/src/session`: `engine.rs` hash; `worker.rs` hash
- `crates/moqui-ml/src/weights`: `cache.rs` hash; `mod.rs` hash
- `crates/moqui-mobile/gen/android/app/src/main/java/org/moqui/mobile`: `ChatRules.kt` hash; `ContactsRules.kt` hash; `CredentialActivity.kt` random; `Measure.kt` random; `MoquiAutofillService.kt` hash, random; `PageStorage.kt` random
- `crates/moqui-mobile/src`: `native.rs` random; `share.rs` random; `speech.rs` hash
- `crates/moqui-release/src`: `licenses.rs` hash; `test_report.rs` hash; `torrent.rs` hash
- `crates/moqui-report/src`: `annotations.rs` hash; `browser.rs` hash; `dataset_scope.rs` hash; `delivery.rs` hash; `monitor.rs` hash, random
- `crates/moqui-sip/src`: `media.rs` random; `registrar.rs` random; `sdp.rs` random; `srtp.rs` hash, random
- `crates/moqui-tools/src`: `maps_extract.rs` hash; `sql.rs` hash
- `crates/moqui-tools/src/etl/snapshot`: `shared.rs` hash
- `crates/moqui-tools/src/geo`: `fetch.rs` hash
- `crates/moqui-vault-server/src`: `device_memory.rs` random; `machine.rs` random
- `crates/moqui-vault/src`: `fingerprint.rs` hash; `keyversion.rs` hash; `rng.rs` hash, random; `shamir.rs` hash
- `crates/moqui-xmpp/src/s2s`: `mod.rs` random; `resolve.rs` random
- `crates/moqui-xmpp/src/session`: `auth.rs` random; `xml.rs` random
- `crates/tauri-plugin-sim-dialer/android/src/main/java/org/moqui/simdialer`: `SimInCallService.kt` random
- `crates/tauri-plugin-sim-sms/android/src/main/java/org/moqui/simsms`: `SimNotifications.kt` random
- `crates/tauri-plugin-sim-sms/src`: `entry.rs` random; `keys.rs` hash; `share.rs` random; `state.rs` random
- `runtime/components/base/basic-comms/service/org/moqui/comms`: `BoardFile.js` random; `ChatScreenServices.xml` hash
- `runtime/components/base/framework/ml/lib`: `minicpm_live.js` hash; `minicpm_o.js` hash
- `runtime/components/base/framework/service/org/moqui`: `OperationReceipt.js` hash
- `runtime/components/base/framework/service/org/moqui/admin`: `Access.js` hash; `ConfigurationConnections.js` hash; `ConfigurationProviders.js` hash; `DataTransferBatch.js` random; `DataTransferExports.js` random; `DataTransferLib.js` hash
- `runtime/components/base/framework/service/org/moqui/call`: `CallRecordings.js` hash; `Calls.js` hash, random; `MeetingBoardAccess.js` hash
- `runtime/components/base/framework/service/org/moqui/chat`: `ChatBlocks.js` hash; `ChatInvites.js` hash, random; `ChatKeys.js` random; `ChatServices.xml` hash; `ChatSticker.js` hash; `IMessage.js` random; `Mesh.js` hash, random; `Sim.js` hash; `XmppServices.xml` hash, random
- `runtime/components/base/framework/service/org/moqui/impl`: `AccountNotice.js` hash
- `runtime/components/base/framework/service/org/moqui/llm`: `ModelGateway.js` hash
- `runtime/components/base/framework/service/org/moqui/maps`: `LocationShares.js` hash, random; `MapGeocoders.js` hash; `MapOgc.js` hash; `MapOverlays.js` hash; `MapPackages.js` hash, random; `MapProviders.js` hash; `MapSources.js` hash
- `runtime/components/base/framework/service/org/moqui/resource`: `DocumentSources.js` random; `TreeImport.js` random; `Uploads.js` random; `WikiImport.js` random; `WikiServices.xml` hash
- `runtime/components/base/framework/service/org/moqui/ui`: `UnitPolicy.js` hash
- `runtime/components/base/framework/template/screen`: `ScreenTui.js` random
- `runtime/components/base/tools/screen/Maps`: `Browse.qvue` hash
- `runtime/components/base/tools/screen/System/Data`: `Backups.xml` random
- `runtime/components/base/tools/screen/System/Llm/Models`: `BuiltIn.xml` hash
- `runtime/components/base/tools/screen/System/Operations`: `Health.xml` random
- `runtime/components/base/tools/screen/System/Vaults`: `Lease.xml` hash; `TakeIn.xml` hash
- `runtime/components/base/tools/screen/Tools/Data`: `Load.xml` random
- `runtime/components/base/tools/template`: `CalcGrid.js` hash
- `runtime/components/base/webroot/build`: `add-library.mjs` hash, random; `component-libs.mjs` hash; `js-kit.mjs` hash; `library-changes.mjs` hash, random
- `runtime/components/base/webroot/build/whiteboard`: `build.mjs` hash
- `runtime/components/base/webroot/screen/webroot/js`: `WebrootAssistCanvas.js` random; `WebrootCall.js` random; `WebrootCallKeys.js` random; `WebrootInk.js` random; `WebrootLayouts.js` random; `WebrootRum.js` random; `WebrootVue.qvt.js` random; `WebrootWatch.js` random; `moqui-html.js` random
- `runtime/components/base/webroot/screen/webroot/js/vault`: `VaultWorker.js` random
- `runtime/components/dev/dev-aide/service/org/moqui/devaide`: `Boards.js` hash
- `runtime/components/dev/dev-aide/src`: `buffers.rs` hash; `changeset.rs` hash; `coedit.rs` hash; `data_load.rs` hash; `dbform.rs` hash; `eca_specs.rs` hash; `local_run.rs` hash; `replace.rs` hash; `repo.rs` hash; `screens.rs` hash; `services.rs` hash; `types.rs` hash; `workspace.rs` hash
- `runtime/components/dev/dev-aide/src/agent`: `container_files.rs` hash; `plan_files.rs` hash; `propose.rs` hash
- `runtime/components/dev/dev-aide/src/container_run`: `base.rs` hash; `tree.rs` hash
- `runtime/components/dev/dev-aide/src/hosting`: `connect.rs` hash
- `runtime/components/dev/example/service/example`: `GalleryBook.js` random
