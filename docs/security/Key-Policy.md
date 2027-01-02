# Key policy

How the server makes, keeps, uses, replaces and ends each kind of key, and the inventory of its keys, algorithms and
certificates with what each may and may not be used for. Where each secret is kept, by setting, is the
[secret inventory](Attack-Surface-Data.md#secret-inventory); how the seal works is
[Sealed start](../Run-Deploy.md#sealed-start); what to do after a breach is [Incident response](Incident-Response.md). The
credentials of people, links and machines are in [Credentials](Credentials.md).

The phases are those of NIST SP 800-57 part 1: a key is made, is active, only opens or verifies what it made before,
and is then useless or destroyed. What the server does in each phase is below, and what it leaves to the deployer is
named in [the last section](#what-the-deployer-decides).

## Rules for every key

- **Made by the server**, from the operating system's random source or AWS-LC's, at its first use (`getrandom`, `OsRng`,
  `aws_lc_rs::rand`). No key is in the source: the conf ships `CHANGEME` or nothing, and a production start refuses a
  secret an operator left ending in `CHANGEME` (`context/start_refusals.rs`; `crypt-pass-old`, which only decrypts, is
  the exception).
- **Kept sealed.** A key is in `runtime/db/seal.json`, in a `SecretValue` or `SecretKeyring` row or in an encrypted
  field, each AES-256-GCM under a key that leads to the root key, or it is in memory only. The root key itself is wrapped by the unseal
  method and is in memory only while the server is unsealed. The key files that remain are named under
  [Certificates](#certificates) and in the table (`manage_link_key`).
- **Read by the server's own code**, by its handle (`ExecutionContextFactory::secret`). A script's `getConfValue` and
  `System.getProperty` answer nothing for one, and System › Security › Keys shows names, versions and ages. Host root,
  and code that runs inside the server, can read all of them while it is unsealed ([Attackers](Attack-Surface-Data.md#attackers)).
- **One key, one use.** A purpose of the keyring has its own key, and a second use of one key goes through a label of
  its own (HKDF or HMAC). These keys have more than one use today:
  - `server-grant`: a script's grants, the queued service calls (`service/queued_authz.rs`) and the cursors of the
    document tools (`document/page.rs`), each under its own label;
  - `push/web@vapid-key`: signs Web Push tokens, and its bytes key the collapse keys of chat pushes and of pushes by FCM (`service/chat_push.rs`);
  - `edge@link-key`: the edge link's certificate, and the certificate the apps pin on the local network (`crates/moqui-host/src/lan`);
  - `cluster-member@tls-key`: the cluster's TLS, and by SHA-256 with a label the login and proof keys of the SSH
    transport (`crates/moqui-host/src/ssh/cluster.rs`);
  - the manager link's seed: its TLS identity and signatures (Ed25519), and by HKDF the key its bootstrap bundle is
    sealed to (`crates/moqui-host/src/manage_link/key.rs`).
- **Held by one server**, or by the members of one cluster, which are one party: they share the `SecretValue` and `SecretKeyring`
  rows through their database, the cluster's TLS key among them, and each holds the root key in its own `seal.json`.
  A shared secret has two holders: a client of the PASS authority and the authority, a provider and this server. The
  exceptions have more: the TURN secret, which every media node and an outside coturn hold, and `edge/node@key`, which
  the members of a local cluster share (each also proves a key of its own, `edge_link/member_key.rs`). A key never
  crosses from an inner server to an edge or PASS node ([Zones](../Run-Deploy.md#sealed-start)).
- **Never logged.** Conf values that are secrets are masked in the boot log, System › Conf and a reload's report, and
  a rotation's audit row has the version and no value.

## Phases of a keyring key

The keyring holds a versioned key for each purpose (`crates/moqui-core/src/seal/keyring.rs`, `PURPOSES`).

| Phase | State in `SecretKeyring` | What the key does |
| --- | --- | --- |
| Made | `pending`, on a cluster with other live members | Every member loads it; nothing is written or signed under it yet |
| In use | `active` | New values are sealed or signed under it; it opens or verifies them |
| Replaced, encryption key | `decrypt-only` | Only opens. For `field` the rewrap job moves every row to the new version; a `vault-machine` item is sealed again at its next use, a radio's kept key within a minute |
| Replaced, signing key | `decrypt-only` with an end time | Only verifies, for the purpose's lifetime below, then nothing |
| Refused | `decrypt-only`, below the purpose's floor in `seal.json` | After an emergency rotation a signing key verifies nothing, and no later rotation brings it back |
| Destroyed | The row is deleted | By the operator: `moqui operator retire KEY_ID` (`field.1`), refused while a value of the database is under the version, while a signing key still verifies, and within a day of the rotation. The key is then in no place of the server. A backup made before still holds it, wrapped, and its values: destroying old backups is the deployer's. After `moqui operator rotate-root` the rows of later backups are wrapped under a new key, out of the reach of whoever did not open them before |

| Purpose | Kind | Protects, and nothing else | A replaced version verifies for |
| --- | --- | --- | --- |
| `field` | encryption, and by its own labels the blind index and the decrypt log's HMAC | Values of `encrypt="true"` entity fields, in the row and in the audit log | opens until nothing uses it |
| `vault-machine` | encryption | The keys of the vault items an environment holds machine access to | opens until nothing uses it |
| `mesh-radio-key` | encryption | The private keys of the server's mesh radios, kept for a replacement | opens until nothing uses it |
| `session` | signing | Session cookies | 30 days |
| `pass-handle` | signing | The PASS authority's session handles | 30 days |
| `email-view` | signing | The view keys of sent mail | 365 days |
| `server-grant` | signing | Script grants, queued calls, document cursors | 7 days |
| `bounce-tag` | signing | The tags of VERP bounce addresses | 30 days |
| `mcp-state` | signing | The MCP server's state of a write that waits for approval | 1 day |
| `lfs-token` | signing | Git LFS action tokens | 2 hours |
| `channels-media` | signing | The addresses a chat bridge's network fetches files at | 7 days |
| `xmpp-upload` | signing | The XMPP download addresses of chat files | 1 day |

**Rotation.** `moqui operator rotate PURPOSE` or `all`, or Rotate on System › Security › Keys, which needs the sealed
`KEY_ROTATE` permission and a recent sign-in. A purpose past `seal@key-rotation-days` (365) is warned of there, and so is an
encryption key at a quarter of the nonce limit. With `seal@rotate-due-keys` on (`false` as shipped) the daily job
`rotate_DueKeys_daily` rotates each purpose past either in the same way, on one member of a cluster, where a new version
waits until every member has it; each is an audit row and a security event, and the administrators are told
(`crates/moqui-core/src/service/key_age.rs`). A rotation that had stopped once its version was written, so that the version before
was still active, is finished by the next run. A version it replaces is never destroyed by it.

**Emergency.** `moqui operator rotate PURPOSE --emergency`: the versions before stop verifying at once, on every member;
one of `session` or `all` ends every session and the SSH connections signed in by a password, one of `xmpp-upload` revokes its addresses, and the command lists the
outside credentials to change. It says when some sessions were not ended (as Keys does); end those with
`moqui operator end-links`, which with no option also ends every link, invitation and code that was handed out
([Ending access](Credentials.md#ending-access)). An encryption key is never dropped by it, since the data still needs it.

## The other keys

Made at first use and kept as the [secret inventory](Attack-Surface-Data.md#secret-inventory) says, unless the row says
more. "By hand" is `moqui operator secret put NAME`, or `secret rm` and a restart for the server to make a new one.

| Key | Algorithm | Used for, and nothing else | Replaced | What a replacement breaks |
| --- | --- | --- | --- | --- |
| The root key (`seal.json`) | 256 random bits | Wraps the bootstrap secrets, the `SecretValue` data key and the keyring key; keys the file's MAC | `moqui operator rotate-root`, with the recovery shares; `rekey` changes only its wrap, but off the `dev` seal it makes a new one | Nothing; export the recovery bundle again, and keep the one before as long as a database backup of its time |
| `SecretValue` data key, keyring key | AES-256-GCM | Seal the `SecretValue` rows; wrap the keyring's keys | With the root key: the rows move to the new ones, on a cluster once every live member has them, and the ones before are dropped | Nothing |
| Recovery shares | Shamir shares of a 256-bit key | Open the seal; authorize `rekey` and `rotate-root` | Not replaced by either command; made once at `init`, or at a `rekey` off the `dev` seal | - |
| `entity-facade@crypt-pass`, `@crypt-pass-old` | A pass | Field encryption on a server with no seal; with one, the `field` purpose does it | By hand, with `--force`; the one replaced becomes `crypt-pass-old`, which only opens | Nothing, once the rewrap has run |
| `entity-facade/datasource@password`, the embedded database's superuser with it | A secret | Signing in to the database | At the database, then by hand | The server until both match |
| `webapp-list/webapp[webroot]/session-config@cookie-key` | HMAC-SHA256 | Session cookies and the other signatures above, on a server with no keyring; with or without one, by labels of their own, the key of Entity Watch's names, the one that the keys of rows which it seals for the other members come from, that of the names of kept pictures and read books, and that of the names which stand for a disk file's size and time in an address | By hand | Sessions, on that server; on a cluster with a seal, Entity Watch between the members until each has restarted (with none, a member with the new key is refused while one with the old runs); addresses of files on a disk that open pages have, until the page is loaded again; kept pictures, which are made again |
| `ssh-server@host-key`, `@host-key-next` | Ed25519 | The SSH server's identity, for git, SFTP and the terminal | In two steps: `moqui operator ssh-host-key next`, then `switch` | Clients that did not take the coming key warn |
| `terminal@token-key` | HMAC-SHA256 | The token of a program inside a terminal session | By hand | Tokens of sessions that run |
| `mail-delivery/dkim@key`, `@key-next` | RSA-3072 for one made here, SHA-256; one set by hand as it is | Signing outgoing mail | In two steps: `roll#DkimKey` `next`, publish the record, `switch` | Nothing once DNS answers |
| `acme@account-key` | ECDSA P-256 from its SHA-256 | The ACME account | By hand | The next order opens a new account |
| `cluster-member@tls-key`, `@tls-cert` | ECDSA P-256 | Mutual TLS between members, pinned | By hand, on every member | Members with another pair |
| `edge@link-key`; `edge/node@key`, `edge/front-node@key`; `edge-member-key` | Ed25519; ECDSA P-256; Ed25519 | The two ends of an edge link and a member's proof on it, pinned | Pair again; `forget#EdgeMember` for a member's own | The link until it is paired. An app reaches the server on the local network again once it has learned the new key over the public name |
| `runtime/db/manage_link_key` (a file, mode 0600; a TPM credential with `manage@key-store="systemd-creds"`) | Ed25519, and X25519 with ML-KEM-768 | The link to a manager, which has to work while the server is sealed | Remove it and pair again | The link until it is paired |
| `media-server/turn-server@auth-secret` | HMAC-SHA1, as TURN's REST credentials are defined | TURN credentials | By hand | Credentials handed out before |
| `chat@store-key-secret` | HMAC-SHA256 | The key a browser's chat store is sealed under | By hand | Devices can no longer open their stores |
| `channels@media-key`, `git-server@lfs-token-key`, `@lfs-token-key-previous`, `xmpp-server/upload@secret` | HMAC-SHA256 | What the keyring's purposes of those names do, on a server with no keyring; `-previous` verifies after a replacement | By hand | Addresses and tokens already given out |
| `xmpp-server@scram-decoy-key` | HMAC-SHA256 | The salt answered for an account that does not exist | By hand | Nothing |
| `xmpp-server@dialback-secret` | HMAC-SHA256 | Dialback keys between XMPP servers | By hand | Dialbacks that run |
| `push/web@vapid-key` | ECDSA P-256 | Web Push tokens, and the collapse keys | By hand | Browsers subscribe again at their next visit |
| `vault@lease-key` | Ed25519 | Signing the leases of operational vaults | By hand | Approvers check its fingerprint again |
| DTLS key of a call leg | ECDSA P-256, self-signed | One leg's DTLS handshake, whose fingerprint the signaling carries | Made for each leg, in memory; gone with it | - |
| SRTP keys | AES-128 or AES-256-GCM, or AES-128-CM with HMAC-SHA1-80 | One leg's media: from its DTLS handshake; for a phone or trunk leg made for the call and sent in the SDP, which TLS carries unless the trunk's provider profile allows UDP or TCP signaling (`Voice.js` `profileAllowsInsecure`) | With each call | - |
| Second factor seeds (`UserAuthcFactor.factorOption`) | HMAC-SHA1, as authenticator apps have it | One person's codes | The person adds a factor and removes the old one; a lost one is [recovered](Factor-Recovery.md) | That person's app |
| Vault keys and chat device keys | [Vaults](Vaults.md), [Chat-Keys](../interfaces/Chat-Keys.md) | A person's own items and messages; the server holds no key that opens them | By the person's client | - |
| `component-deploy@attestation-secret`, `@attestation-secret-previous` | HMAC-SHA256 | Signed deploys | Both ends by hand; the previous one is taken meanwhile | Nothing |
| `pass-authority/client@secret` and `pass@client-secret` | A bearer secret; the authority may keep its SHA-256 | A PASS node's calls to the authority | Both ends by hand | That node until both match |

**Issued elsewhere**, and changed at the provider first, then here with `moqui operator secret put` or where it is set: `user-facade/login@initial-admin-secret` (used once),
`search-facade/cluster@password`, `llm-facade/endpoint@api-key`, `llm-facade/mcp@request-state-key`, `calls/agent@token`,
`calls/presenter@token`, `database-backup@alert-webhook`,
`resource-facade/object-store@access-key` and `resource-facade/object-store@secret-key`, `push/fcm@service-account` (signs with RSA, SHA-256),
`email-client/oauth-provider@client-secret`, the encrypted fields for mail, git, gateways and trunks
([Encrypted fields](Attack-Surface-Data.md#encrypted-fields)), and the age identity of a sealed backup, which never comes to the server.
**A managed instance's credentials** are vault items the manager rotates at their age
([Rotation](../Run-Deploy.md#rotation)). **The release key** (the SSH key that signs `SHA256SUMS`) is with whoever
makes the release, on no server ([Release archives](../Build-Test.md#release-archives)); the project's APK has only a
development key ([Signed-Builds](../Signed-Builds.md#what-the-project-signs)).

## When each is replaced

How long each class should be in use at most, and what says that it is past that. MR Moqui is a volunteer-driven open source
project: these are what the contributors recommend, from what a longer use would give someone who has the key and what a
replacement costs. They are goals, not commitments, and a deployer whose contracts or risks ask for another time sets it.
One period is `seal@key-rotation-days` (365).

| Class | Which | Replace after | What warns, or does it |
| --- | --- | --- | --- |
| Keyring | Every purpose above | One period; an encryption key earlier, at a quarter of the nonce limit | System › Security › Keys, the check "Age of keys and secrets" in System › Operations › Health, and `seal@rotate-due-keys`, which does both once a day and finishes a rotation that had stopped |
| Signing keys outside it | `cookie-key`, `token-key`, `media-key`, `lfs-token-key`, `upload@secret`, `scram-decoy-key`, `dialback-secret` | One period | The check in Health |
| Shared with another party | The database's passwords, `turn-server@auth-secret`, `pass@client-secret`, `attestation-secret`; the ones issued elsewhere, or the provider's own end when that is sooner | One period, and when a person who knew it leaves | The check in Health for one in the server's store. The provider for its own |
| DKIM | `dkim@key` | One period, in its two steps | The check in Health |
| Identities another end pins or learned | `ssh-server@host-key`, `acme@account-key`, `cluster-member@tls-key`, `edge@link-key`, `edge/node@key`, `edge/front-node@key`, `web@vapid-key`, `vault@lease-key`; `edge-member-key` and `manage_link_key` | Three periods | The check in Health, but for the last two |
| The root key and the recovery shares | `seal.json` | Three periods, and when a holder of a share leaves | Nothing |
| Kept as long as what they protect | `chat@store-key-secret`, the `SecretValue` data key and the keyring key, a person's second factor, vault and chat device keys | Only when someone else may know it: a replacement costs people their stores, or is the person's | Nothing |
| Certificates | [Below](#certificates) | Before their end | System › Certificates |

**At once**, whatever the class, when someone else may know it: [Incident response](Incident-Response.md) names what to
replace first.

The check in Health knows when a secret was put only for one in the server's store (`SecretValue`, where the server's own and
`moqui operator secret put` go). One in the conf files, the environment, `runtime/.env`, `seal.json` (the bootstrap
secrets, the database's password among them) or an encrypted field of an entity (a mail account's, a gateway's) has no date
the server knows: a deployer keeps those dates.

## Certificates

| Certificate | Key | Valid | Renewed | Used for, and nothing else |
| --- | --- | --- | --- | --- |
| From ACME | ECDSA P-256, new for each order; in `AcmeCertificate.privateKeyPem`, encrypted, and served from memory | As the authority gives | By `renew_AcmeCertificates_daily` with a third of its life left | HTTPS, and TLS of mail, XMPP and TURN, for its name |
| An operator's, `runtime/cert` | The operator's; the secret `tls-key/<name>`, or a key file, which is warned of | As issued | By the operator; read again within seconds | The same |
| Self-signed, `runtime/cert/self-signed.crt` | ECDSA P-256, a file of mode 0600 | 365 days | By itself in its last 30 days | HTTPS until there is another; names loopback only |
| The development root's leaves | ECDSA P-256; the intermediate's key is a file in `~/.mr-moqui/cert/dev-ca` | Leaves renewed in their last 30 days, intermediate 2 years, root 10 years | By itself; `moqui dev-cert --rotate` for the root | `instance@purpose` `dev` only |
| The cluster's | `cluster-member@tls-key` | 10 years; its dates are not checked, its SHA-256 is | By hand | Traffic between members |
| Edge, manager and local network links | The link keys above | Made from the key each time; the other end pins the key | With the key | That link |
| A managed instance's database and helper | ECDSA P-256; a vault item | As rcgen's default; pinned as the only trusted root | By hand | That instance's TLS |
| A call leg's | The DTLS key above | 365 days, used for one call | Each call | That leg |

Each certificate an outside party checks is on System › Certificates with its end, and near it on the System home. An
outbound TLS client trusts the system's or Mozilla's roots, or the file its setting names
([Outbound](Attack-Surface-Outbound.md#requests-the-server-makes)).

## Algorithms

| Algorithm | Used for | Not for |
| --- | --- | --- |
| AES-256-GCM, a random 96-bit nonce | Encrypted fields, `seal.json`, `SecretValue`, the keyring, vault items; the key of a row in a message of Entity Watch, under a key of that message; TLS | More than 2^32 values under one key (warned of at a quarter) |
| AES-128-GCM, ChaCha20-Poly1305 | TLS, SSH and SRTP; AES-128-GCM the body of a Web Push, ChaCha20-Poly1305 a backup sealed with age | Data the server stores |
| AES-128-CM with HMAC-SHA1-80 | SRTP, where the other end offers nothing better, and phone legs | Anything else |
| HMAC-SHA256 | What the server signs for itself: cookies, tokens, `seal.json`; the blind index of a field found by value; webhooks and deploys signed with a shared secret; requests to S3 and AWS KMS (Signature Version 4) | - |
| HMAC-SHA512 | A system message or a payment provider's webhook, where the other side signs so | - |
| HMAC-SHA1 | TURN credentials, authenticator codes, Twilio's webhook signature: each is the other side's definition | Anything new |
| Ed25519 | SSH host key, edge and manager links, vaults and leases; checking Telnyx's webhooks | - |
| ECDSA P-256 with SHA-256 | Certificates, ACME, Web Push tokens, Apple's client secret, passkeys | - |
| RSA with SHA-256 | DKIM, Google's service account; checking certificates | Encryption (Azure Key Vault's key wrap excepted, RSA-OAEP-256). The signer (`moqui-lib/src/signer.rs`) also has SHA-1 and SHA-512, and its one caller asks for SHA-256 |
| RS and PS 256 to 512, ES256, ES384, EdDSA | Checking the ID token of a sign-in provider | Signing |
| Shamir's secret sharing | The recovery key, and a seal of the `shamir` method | - |
| X25519MLKEM768, X25519, P-256, P-384 | TLS key exchange, the first preferred; the first also seals vault keys, manager bundles and age backups | - |
| Argon2id | Passwords (`user-facade/password@argon2-memory-kib`, `@argon2-passes`), the seal's and a vault's passphrase | Random keys and tokens, which need no stretching |
| HKDF-SHA256 | A key from a key, with a label | Passwords |
| PBKDF2-HMAC-SHA256, and -SHA1 | SCRAM sign-in to a database and of XMPP clients; with SHA-1 only as a client of an XMPP server that offers nothing better | Storing an account's password |
| SHA-256 | Digests of random tokens, pins, content | Passwords |
| SHA-512/256 | SIP digest, the first offered; then SHA-256 | - |
| SipHash-1-3, 64 bits | The name of a record in Entity Watch, and the values of the fields that lists go by, in memory and between the members of a cluster; the key of a form edited together and the mark that stands for a user at a record, which the page is sent | Anything that proves something: the server takes a form's key only from a tab whose own page showed that form |
| SHA-1, MD5 | Not as protection: git's object names, WebSocket's handshake, a digest a script asks for, the piece and info hashes that BitTorrent v1 defines in a release's torrents (the signed `SHA256SUMS` is what vouches for the file). MD5 also in SIP digest with a phone or trunk that knows nothing else, unless `sip-server@md5-digest` is false, and in a Postgres role's own `md5` sign-in, only over TLS or a Unix socket | Anything new |
| Olm and Megolm (X25519, Ed25519, AES-256-CBC with HMAC-SHA256); SFrame (AES-128-GCM with HKDF-SHA256) | Chat and calls that are end to end encrypted, in the browser and the apps ([Chat-Keys](../interfaces/Chat-Keys.md)) | The server, which cannot open them |

**Below 128 bits.** What the server makes has 128 bits of strength or more. What has less is the other end's choice, and is
kept knowingly: the 80-bit tag of AES-128-CM with HMAC-SHA1-80, the one SRTP suite that phones and trunks offer (a forged
packet passes once in 2^80 tries, and is one packet of sound), MD5 in SIP digest as the table says, and keys that others
make, which are taken as they come: a sign-in provider's RSA-2048 (112 bits), an operator's certificate, a DKIM key set by
hand. The 64-bit names of Entity Watch (SipHash-1-3 under a 128-bit key) protect nothing by themselves.

**Import only.** These are in data that comes from Moqui Java. The server writes none of them, and refuses the two of
encrypted fields unless a migration turns `entity-facade@crypt-read-java` on:

| Algorithm | Read in | Until |
| --- | --- | --- |
| AES-128-CBC with a fixed IV, its key by PBKDF2-HMAC-SHA256 with 10 iterations (`PBEWithHmacSHA256AndAES_128`) | Encrypted fields | `rewrap#EncryptedFields` has moved them to AES-256-GCM |
| DES-CBC, its key by MD5 (`PBEWithMD5AndDES`) | The same | The same |
| Salted SHA-256 and SHA-1 | Password hashes | The account's next sign-in with its password, which stores Argon2id |

### Moving to a new algorithm

Where each algorithm is used is the tables above, and every place in the code that calls one is in
[Crypto-Inventory](Crypto-Inventory.md), which a test holds to the code. What a value was made with is written beside it,
so a new one can be brought in while the old one still opens or verifies: an encrypted field has the version of its key
(`v2:field.3:...`), a vault item and `seal.json` their format's version, a password hash its scheme, a signing key of the
keyring its generation, TLS and SSH their negotiation. The way is the same for each:

1. The new algorithm is added beside the old one, reading both and writing the old one.
2. Writing the new one becomes the default with a release; `moqui operator rotate` moves what the server signs, and the
   rewrap job what it sealed. A password moves at its next sign-in.
3. The old one only reads or verifies, for the lifetimes above, then its code goes.

| What | Today | Against a quantum computer | Next, and when |
| --- | --- | --- | --- |
| Key agreement of TLS, SSH, vaults, manager bundles, sealed backups | X25519MLKEM768 first, or X-Wing | Safe where both ends offer it. This goes first, since what is recorded today could be opened later | The classical groups go when the clients in use no longer need them. A phone's or trunk's DTLS follows its library |
| Encryption and hashes: AES-256-GCM, SHA-256, HMAC, Argon2id | As it is | Safe at these sizes | AES-128 stays in SRTP and TLS as the other end offers it. Another algorithm only if one is broken: the envelopes name their version |
| Signatures between ends of ours: edge and manager links, member keys, vaults, leases, the release's | Ed25519, ECDSA P-256 | Not safe, but a signature is forged only while it is still believed, so nothing recorded today is lost | ML-DSA beside today's key once AWS-LC and rustls offer it without a feature of their own, both ends of a link paired again with both. The goal is before 2030 |
| Signatures others check: certificates, DKIM, SSH host keys, Web Push, ACME | ECDSA P-256, RSA-3072, Ed25519 | The same | When the authorities, browsers and mail servers take a new one. A certificate's key is new at each renewal, a host or DKIM key has two steps, so nothing here has to change first |
| Signatures of others we check: sign-in providers, webhooks, passkeys | RS, PS, ES, EdDSA | The same | A new name is added to the list in `sso.rs` when a provider signs with it |
| What only old software needs: MD5 in SIP, HMAC-SHA1 in TURN, authenticator apps and Twilio, SHA-1 in DTLS-SRTP suites | Named above | - | Off when the other end no longer asks; SIP's MD5 has a switch today |

The dates are goals of volunteers, as everything here. So is looking at the lists again once a year, and when AWS-LC, NIST
or the ASVS changes what it recommends.

TLS, SSH and DTLS suites are those of rustls, russh and str0m on AWS-LC; where a weak one is still offered the gap is
in [V11](proofs/V11-Cryptography.md) and [V12](proofs/V12-Secure-Communication.md).

## What data each may protect

A key protects only what its row names. By class ([Data classes](Data-Classes.md)): a **secret** is kept only under
`seal.json`, `SecretValue`, the `field` key or a vault; **restricted** data goes under the `field` key where its field
says `encrypt="true"`, and otherwise has no encryption by the server; mail, chat and backups that leave the server are under the TLS, vault,
chat device or age keys above. No signing key encrypts, and no key of the server protects data a client seals for itself.

## What the deployer decides

The software makes no choice on these, and says so here rather than imply one:

- **Whether the times above are right**, by its own threats and contracts: `seal@key-rotation-days` is the period, 0
  warns of nothing. The commands are in the tables.
- **Whether the keyring rotates by itself** (`seal@rotate-due-keys`). Off, someone rotates it when the server warns.
- **The dates of the secrets the server has none for**, and changing those at their providers.
- **Who holds** the recovery shares, `KEY_ROTATE` (seeded on `ADMIN_ADV`) and the operator group.
- **When old backups are destroyed**, which is when the keys in their recovery bundles stop mattering.

`SecurityDocuments` (`runtime/components/base/framework/test/`) fails when the keyring has a purpose, or the conf
schema a secret, that this page does not name, or when a lifetime here differs from the code.
