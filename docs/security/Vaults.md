# Vaults

A vault holds secrets under a key the server does not hold ([Vault-Instances](../../plans/archive/Vault-Instances.md) has
the design). It covers the crypto every client and the server share, what the server keeps and serves (V1): personal
keys, key checks, vaults of both locks, items, members, deliveries and events, with the `moqui vault` command;
operational vaults (V2): the deposit key, leases, machine access and reveal, with System › Vaults and the lease dialog;
organization recovery split k of n (V4); the browser module and the vault screens' policy; and the vault in the
desktop and mobile apps (V5). Commons › Vault (V3) is mr-boss's, on these services; mr-home shows the same page in a
household's Commons.

## What V1 offers

- **Your personal key.** Each user who shares a vault, or receives a delivery, has one personal key: a key pair to
  receive and one to sign. It is made in your client, under a **key passphrase** that is not your sign-in password and
  never reaches the server, with a **recovery code** to print or save. The server keeps the public halves and the two
  wraps, and no hash of either secret.
- **A strong, recent sign-in to set it up and fetch it.** The server sends your wrapped personal key only to you, and
  only after a sign-in with a password and a second factor, an SSO sign-in, or a request from a paired device (the
  desktop and mobile apps) whose key a strong sign-in made (or a strong re-authentication on it renewed), with a
  recent sign-in on it, within `vault@key-fetch-max-age` seconds (300 by default). An app password, a login, API or
  scoped key, a device's key made after a password alone, or a password alone is never enough: an account with a
  password and no second factor is told to set one up. Setting up a key (`setup#PersonalKey`), a new passphrase
  (`rewrap#PersonalKey`) and a new key (`replace#PersonalKey`) need the same sign-in, so a weak session cannot plant
  a key for someone who has none.
- **Fingerprints.** Before you share a vault with someone, or send them a value, compare their key's fingerprint (six
  pronounceable words) with them by another channel: in person, or on a call. Your client then signs a key check,
  which names the user you compared it with, and stores it; a check vouches for that key as that user's only. Nothing is wrapped to a key you have not checked, and when someone's key changes it is checked again:
  your client refuses, and so does the server, which takes a member's wrap only when the manager who made it has a
  stored check of that member's current key. A fingerprint accepted without comparing it lets a server swap in a key
  of its own (§3.12).
- **Vaults.** A vault is **single-secret** (one password or generated key, its owner only, no members, no recovery)
  or **shared-key** (each member's personal key holds the vault key). A personal vault's name and every item's name,
  type and value are sealed in the client; the server sees ids, sizes, dates, members and roles, and ciphertext.
- **Members.** A personal shared-key vault has manage, write and read; an operational one manage, approve and reveal.
  A manager adds a member with a wrap signed by them and a signed member list. A manager removes a member by rotating
  the vault key: a new key version without that member, every item key rewrapped and every remaining member's wrap
  remade, all in one change that names the vault's revision it was made from, so two managers cannot interleave and
  an item written meanwhile (which also moves the revision) is never overwritten. Demoting a manager, or changing a
  manager's key, remakes in the same change every wrap of this key version that manager signed. The
  removed member's wraps are deleted and a write at the old version is refused; the others keep their earlier wrap
  until they open the new version. Your client accepts a key version only through the chain of member lists, each
  signed by a manager of the one before, back to a signer whose key you checked, and `moqui vault` remembers the
  highest version and member list it accepted, so a server that hands back an older one is refused.
- **Many items.** `list#VaultItems` answers every item, but at most 8 MB of bodies at once: a row past that says
  `bodyLeftOut`, and the page, the apps and the command line ask for those by id (`itemIds`) until they have them all.
- **Leaving.** A member may leave a shared vault themselves (`leave#Vault`, *Leave the vault* on its page,
  `moqui vault leave`): their wraps are deleted at once, so no device of theirs is given anything of it again, and the
  apps forget its key at their next look. The leases they asked for end, and an open recovery for them is cancelled. Only
  a manager signs a member list and makes a new key, so the managers are told to remove them (*Members* on a personal
  vault's page, `moqui vault remove <vaultId> <username>` for any vault), which rotates the key, and to change what they
  knew at its source. Until then the page shows them as having left. The owner of a personal vault and the last manager
  cannot leave: they delete the vault or make another person its manager first; an operational vault keeps recovery on or
  two people. What the person gave stays: the recovery shares they hold until their key is replaced, and a machine access
  they approved until it is revoked.
- **Closed accounts.** A person whose account is closed signs in no more, but stands in the member lists until they are
  removed; they count neither as a manager nor as one of two people. When an account closes, or its end date has passed (a
  daily check), the managers of its person's vaults are told to remove them, once, and again when it opens. Where no
  manager's account is open the holders of `VAULT_ADMIN` are told of an operational vault: a manager's account has to be
  opened again. The member list and a recovery key's holders show a closed account. One is not added to a vault, made a
  holder of a recovery key, recovered to or sent a delivery.
- **Deliveries.** A value sealed to one person's key and signed by its sender. Only the recipient lists and files it,
  and their client checks the signature against a key they checked first. Filing takes it off the list and deletes a
  user's sealed value, which is in the vault then; the record of who sent it stays, and so does an instance's share.
- **How much a person keeps.** The `vault` conf element limits it, each 0 for no limit: `max-vaults` (100) personal
  vaults one person owns, `max-items` (5,000) items in those and `max-megabytes` (100) of the sealed items with their
  earlier revisions, whoever wrote them; `max-revisions` (50) earlier revisions of an item of any vault, the oldest
  deleted first, but none replaced within `keep-revision-days` (30), so that nobody who may write an item writes its
  earlier values away at once (up to four times as many stay then, and a further write is refused until the oldest is
  that old); `max-unfiled-deliveries` (20) values of one sender that wait unfiled with one recipient;
  `max-waiting-leases` (20) leases one person asked for that wait for an approval, in all vaults, a deploy's and a
  rotation's too, machine access not counted. Above a limit
  a write that adds is refused and says what to delete; what is stored can be read and deleted. A new revision over the
  megabytes first lets the item's own oldest ones go (past `keep-revision-days`), and the first write of an item after a
  member was removed, a deposit taken in and a rotation's new value are refused by none of these. An operational vault
  counts for nobody, since `VAULT_ADMIN` makes it. When a vault's owner is removed from it, or gets a role below
  manage, it is and counts for the manager who did it, also when that takes them above a limit: the change is not
  refused, their next new item is.
- **Events.** Every change writes a `VaultEvent` row in its own transaction: a vault made or deleted, a wrapped key
  fetched, a personal key set up, replaced or rewrapped, a member added or removed, a rotation and its acks, an item
  made, changed or deleted, a delivery sent or filed. A vault's members read its events; anyone reads their own.

### Single-secret vaults

Only the password or the generated key opens a single-secret vault. It is never sent to the server and it is not
stored anywhere: not an administrator, not your organization, not the makers of this software can open the vault
without it, and if it is lost, everything in the vault is lost for good. Keep it in a password manager you already
trust that is not on this server, or on paper with your important papers; keep two copies in two places, and never the
only copy inside this vault or anywhere on this server. A generated key is long and random, so it cannot be guessed:
download or print it, then keep it the same way. Commons › Vault (V3) walks through these steps when the vault is made.

A generated key is 256 random bits, so its wrap is HKDF, not Argon2id (`vault_key_generated_wrap`, which makes the key
in the module and answers it once to print, and `vault_key_generated_open`); a password's wrap is Argon2id at the
target. When an open finds a password's wrap under the target it answers a new wrap, which the owner stores with
`update#VaultSecretWrap` (`PUT /rest/s1/vault/vaults/{id}/secretWrap`): a strong, recent sign-in, the floor and
ceiling checked; the same call changes the password or moves the vault to a generated key. The wrap itself is given to
the vault's owner in any valid session, with no recent sign-in asked: the vault's password or generated key is its
protection, so choose a password that holds against someone who has the wrap.

### What a client keeps, and what a rotation carries

- A personal vault's name is its **header**, sealed by the vault key of the current version (`header_seal`,
  `header_open`; the vault's `headerCipher`). A removal's rotation seals it again under the new version
  (`vault_rotate` takes `header_cipher` and answers the new one), and `remove#VaultMember` refuses a rotation of a vault
  with a header that does not carry it.
- An item key is made once and rewrapped at each rotation, so an item row has two versions: `keyVersion`, the version
  its key is wrapped under, and `itemKeyVersion`, the version the key was made at, which a rotation leaves. The
  item's first write after a key-version change makes a new item key (decision (c) of §9), so a removed member's old item
  keys open nothing written later. A client takes the key's age from the wrap, where the member who made the key sealed
  it, not from the server's row; `update#VaultItem` refuses such a write without `newItemKey`.
- Every member's write of an operational item makes a new item key: the server made the one of a deposit, and opened
  the one of a lease, so it could read a later value under it. `item_seal` never keeps the key of an item with a label,
  and `update#VaultItem` refuses one without `newItemKey`. A lease open at the write goes on with the value it was
  approved for, from the item's history, and an event of the lease says which revision that was; when the write says that the value changed at its source (`rotated`), or a
  rotation changed it, a read under the lease is refused and says to ask again. Machine access goes stale with the write.
- `vault_key_forget` drops one opened vault key version, so a page can undo a `vault_rotate` whose server call failed.
- A rename seals the header again (`header_seal` under the current key version) and stores it with
  `update#VaultHeader` (`PUT /rest/s1/vault/vaults/{id}/header`, `{headerCipher, expectedRevision}`): a manager of a
  shared-key vault or a single-secret vault's owner, from the revision they read, ciphertext only, with a
  `VeHeaderChanged` event; `keyVersion`, the version it is sealed under, is refused when it is not the vault's. Two
  renames at once: the last stored wins. An operational vault's name is in the clear and is not changed there.
- `item_summary` answers an item's name, type, URIs, tags and unmasked fields, never a masked field (by its type's
  `masked` names, which the page passes, or a field whose name says it holds a secret) nor its notes: a list view does
  not hold every item's secrets. `copy` clears the clipboard after 30 seconds, and when the page has no focus then,
  when the window has focus again.

### One-time codes

A vault is also an authenticator: an item may hold the seed of a site's two-step sign-in, as an `otpauth://totp/` URI
or a bare base32 secret, in a field of kind TOTP (the `otp` type's, "One-time code", or a login's `totp`). The codes are
made in the module (`moqui_vault::otp`, which the server's own sign-in factor also checks codes with: HOTP and TOTP on
HMAC-SHA1, SHA-256 or SHA-512, 6 to 8 digits, any period up to an hour), so a page shows them and never holds the seed:

- `item_summary` answers `otp`, what the seed is (issuer, account, algorithm, digits, period), or why it does not read,
  never the seed. The page passes `otp_fields`, the names of the TOTP fields of every type; else the field `totp`.
- `item_otp` answers an item's `code`, the `next` one and `remaining_ms` at the page's `now`. It is passive: a list
  refreshing its codes does not count as use, so a vault left showing codes still locks at its idle time (in the
  browser `VaultClient.js` does not reset its timer for it; the apps do not count it as a call).
- `otp_parse` reads what a user scanned or pasted (an `otpauth://totp/` URI, a bare secret, or a Google Authenticator
  export, `otpauth-migration://`, of many seeds) into each seed's `otpauth` URI for the page to seal, with its current
  code to compare. A counter (`hotp`) or Steam seed is refused; a counter seed in an export is left out.

Commons › Vault's Codes view lists the codes of the open vaults, and `moqui vault codes` prints a vault's. A site
checking a code is not this server, so the codes are made by the device's clock; a page whose clock is 15 seconds or
more off the server's (by its answers' `Date`) says so, and can follow the server's time for the tab.

## Operational vaults

An operational vault holds the secrets of deployed instances: database passwords, registry logins, TLS keys. Its
members are managers, approvers and revealers (§3.9), each with their own wrap of the vault key, and it keeps
recovery on or at least two members. Making one needs `VAULT_ADMIN`. In normal use no member sees a value and no value
goes to a page: the server uses an item for one operation under a lease a member approves, then forgets it.

### The deposit key

The server makes some credentials itself, while provisioning, and must put them in the vault without being able to
read the vault. A manager makes the vault's **deposit key** in their client: a key pair whose public half is stored
on the vault in the clear, signed by them, and whose private half is wrapped by the vault key
(`set#VaultDepositKey`). The server deposits a new item by wrapping its item key to the public half (`VwDeposit`),
after checking that signature against the vault's signed member list: a deposit key with no manager's signature, or of
an earlier key version, is refused when it is stored and at each deposit. The server can write the item and cannot
read it back. A removal's rotation makes and stores the new version's deposit key. The server is who checks the
deposit key's signature; a member's client gets the key with the vault (`get#Vault`), and takes a deposited item in by unwrapping its key with
the deposit key's private half and wrapping it by the vault key (`deposit_adopt`); a lease cannot name an item until
then. A removal never waits on one: its rotation takes every deposited item in on the way (`vault_rotate` with the old
deposit key's wrapped private half).

The deposit key's public half is no secret, so the server signs each deposit with its lease key (`depositSignature`, over
the item, its label, its revision, its sealed body's hash and the wrapped item key; the list of items gives a member the
hash, as `bodyHash`, in place of the body). A client that has a check of that key proves with it that the server made
the deposit (`deposit_origin` and `deposit_adopt` answer `origin` `proved`). One the server's lease key did not sign
(`refuted`), or signed by another lease key than the one the user checked (`otherKey`), is refused until the user says to
take it in anyway (`take_unproved`). A user who never compared a lease key is told that the origin is not proved
(`unchecked`), and nothing is refused. A signature that does not read counts as none. A removal goes on in every case, and
its rotation answers what it could not prove (`unproved`).

What the client found is told with the take-in (`take#VaultDeposit` and a removal's item keys, `origin`), is in the
event, and stays with the item until its next write (`depositOrigin`): the vault's page and the lease dialog show it, so
who approves a lease of the item later knows to check the value at its source. It is that member's word, not a proof.

### Leases

A lease is how the server uses operational items (§3.7):

1. An operation asks for a lease of the items it needs, by binding (`AppInstance:demo:dbPassword`), with its time
   limit: at most `vault@lease-max-hours` (4). The server makes an ephemeral hybrid key pair for it, keeps the
   private half in the memory of the cluster member that runs the operation, and signs the lease with its **lease
   key**: the lease id, the vault and key version, each item's id, type, binding and name, the operation, the cluster
   member, the time limit and the lease's public key. The vault's approvers get a notification (topic
   `VaultLeaseWaiting`).
2. A member with the approve role opens the **lease dialog** (System › Vaults › Lease, from the notification, a deploy's
   page or an instance's page), which shows what the signed lease names, never a column. Their client checks the
   lease's signature against a lease key they checked, opens their personal key with the key passphrase, opens the
   vault key through the member-list chain, unwraps each named item key under the type, binding and name the lease
   gives (so an item that is not the one named does not unwrap), seals them to the lease's key and signs the approval.
   The server needs the approve role and a sign-in in the last five minutes (`approve#VaultLease`), checks its own
   signature on the lease and the approver's, and stores the approval with its event in one transaction, on any
   cluster member; the member that holds the lease is woken by the `vault-lease` cluster topic and also reads the row
   every two seconds. Before it opens the sealed keys, that member checks again that the approver's key is their
   active one and that they hold the approve role at the lease's key version, by their member row and by the member
   list its managers signed. That stops an approval by a role changed in the member's row alone. It is no proof against
   somebody who writes the whole database: the server takes the first signer's key from the same database, where a
   member's client anchors the list at a key its user compared. Two people for a lease: its requester
   does not approve it while another member holds the approve role (the dialog says so); a vault with one approver
   lets that approver approve their own.
3. The operation reads a value by binding: in Rust through the lease registry, in a kind's script service run under
   the lease with `ec.vault.leased(binding)` ([JS-Core-API](../dev/JS-Core-API.md#ecvault)). The member opens the
   sealed item keys with the lease's private key, checks that the item row is the one the lease names, writes a
   `VeLeaseUsed` event in a transaction of its own, checks the lease is still held, and only then decrypts and
   returns the value. When that event cannot be written, nothing is returned. The lease is the thread's while the
   operation runs: every script on that thread under it (a rule a service call fires, a template it renders, another
   service it calls synchronously) can read its items by binding, not only the service the operation called. That is a
   limit: an operation runs code it trusts under its lease.
4. The lease ends when the operation ends, at its time limit (a timer drops it within 30 seconds, read again or
   not), on Revoke (`revoke#VaultLease`, by a manager, an approver, its requester or `VAULT_ADMIN`), and when the
   server stops or seals: its keys are dropped, which zeroes them, and nothing stored can open the sealed keys on its
   row. A restart ends the member's leases: a use after it is refused with "lease ended; ask again", and once the
   cluster has started and named the member, it marks the leases that member had asked for ended (only its own: a
   lease names its cluster member, and another member's leases are that member's).

A lease's operation, and an operational item's binding, name and type, hold no control character (a newline, an
escape): the server refuses one, and `moqui vault` (in all it prints of the server's and other members' names, ids and
fingerprints) and the shell show any they find escaped, so a name cannot forge a line of the approval prompt or drive
the terminal.

A leased value stays in its operation. It is never a parameter of a queued or scheduled call: an async call, a call
registered for the end of a transaction, a job run, a call queued when the service queue is full and a call's tx
rules kept in the outbox (their parameters and results) each refuse a value, or a map key, that holds a secret the
lease handed to the operation on that thread. The secrets it looks for are the item's masked fields, by its type
(`VaultItemTypeField.masked`), or, for a type that registers no fields, the fields named like `password`,
`passphrase`, `secret`, `key`, `token` or `pin`, of at least 8 characters: a host, a user name or a short PIN would
match ordinary text. Another thread's operation keeps its own out. A leased value is never written to a log or an
event.

**The lease key** is an Ed25519 key of the server. Its seed is the generated secret `vault@lease-key`, which the
seal's store keeps as a `SecretValue` (Sealed-Secrets S4, made at its first read); with S1 it becomes the keyring's
`vault-lease` purpose key. Its fingerprint changes once at the upgrade to S4, from a seed that was in `runtime/.env`
to one in the store, and at every boot of an ephemeral runtime whose store does not outlive it: approvers check the
new key once. Each approver checks its fingerprint once (System › Vaults shows it, as does
`get#VaultLeaseKey`), comparing it with the server's operator by another channel, and their client stores the check
as a `VaultKeyCheck` row. A client refuses a lease that is not signed, or signed by a key its user has not checked, so
a database writer cannot put its own key or items on a lease. A new seed is a new key, which every approver checks
again.

### Machine access

An environment that needs unattended work (a demo that deploys after every green merge, a runner host whose key the
engine uses for queued jobs) can hold **machine access** to named items (§3.8). A holder of `VAULT_ADMIN` asks for it
(`ask#VaultMachineAccess`), which makes a lease for the grant; an approver approves it as any lease; then the server
seals each item key under its **machine key** with the vault crate's AES-256-GCM and the environment, vault and item
ids as associated data, so a row moved to another environment or item does not open. Until Sealed-Secrets S1 the
machine key is HKDF of `entity-facade@crypt-pass` with the label `vault-machine`, read through the factory's secret
handle as the entity facade reads it (since S4 from `seal.json` when the conf leaves it at `CHANGEME`): whoever holds
that pass and the database opens these items, so they are as strong as the server's own keys, and the vault's page
says so. After `operator rotate` of the pass, a row sealed under the one before (`entity-facade@crypt-pass-old`)
still opens and is sealed again under the new one at its next use. The column is not an entity `encrypt="true"`
field, so no find, cache, export or sync decrypts it. An operation of the environment then uses a lease approved by
"machine", recorded and used as any other; the environment is the operation's own, which the provision, deploy and
rotation operations (M1, M3, M5) pass from the `InstanceEnvironment` of the instance they act on, never one a request
names; a CI run reaches its https runner host with the key the host's environment (`InstanceHost.environmentId`) holds,
under a machine lease for that one call (`moqui_core::vault_hooks::machine_run`). For a value that goes into a
container the row keeps each Docker host and image repository it went to (`places`), and an instance operation that would
take it elsewhere asks a lease that a member approves, once ([Run-Deploy](../Run-Deploy.md#provisioning)); the daily
rotation goes on with the other items meanwhile. When an item
is written, by a member or by a rotation at its source, it has a new item key, and its machine access goes stale: a lease under it is refused with `machineAccessStale` and the vault's
page shows it, until machine access is given again. The answer of `update#VaultItem` names those environments
(`staleEnvironments`). Nothing gives the access again by itself: ask for it as the first time (`ask#VaultMachineAccess`
with the environment and the item's binding), a member approves the lease, and the new item key is sealed for the
environment. Revoking machine access (`revoke#VaultMachineAccess`) deletes the
sealed keys, ends the environment's machine leases open on the vault, and names the items to rotate at their source,
since the server could have kept them. Deleting an item, or its vault, does the same for every environment, and ends the
leases that name it, waiting or open, on whichever cluster member holds them; the answer's `rotateItems` names the items
the server held a key of. The events stay.

### Reveal

A member with the reveal role can see one value: `reveal#VaultItem` sends that item's wrapped key and ciphertext to
their client, which opens it with the vault key, and writes a `VeReveal` event first. No other call sends an
operational body to a client.

### Rotation of operational items

An operational item has a rotation age: its own (`rotationDays`, which a manager of the vault sets with
`set#VaultItemRotation`), else its type's (`VaultItemType.rotationDays`), counted from `rotatedDate`, when its value
last changed at its source. Making or depositing an item sets it, and so does a write marked `rotated`
(`update#VaultItem`, which its event says) after the value was changed by hand; taking a deposit in or changing notes
does not. An item written before rotation ages is given the time of the next start (once), so its age counts from the
upgrade. Past its age the item is due.

The instance manager rotates the credentials it can change at their source (Vault-Instances §4.7,
[Run-Deploy](../Run-Deploy.md#rotation)). Before it changes the source it stages the new value: the lease opens the
item's body on the server, only the rotated field is changed (its other fields, notes, tags and URIs stay), and the body
is sealed under a new item key wrapped to the deposit key, a `VaultItemPending` row (`stage_revision`); no caller gets
the body. Once the source and the instances took the value, the staged value becomes the item's next revision
(`promote_revision`, event `VeItemRotated`), refused when the item was written since the rotation read it; the revision
before is kept in `VaultItemHistory` with its wrapped key and body as they were, the way back that a member opens in
their client. When the rotation puts the old value back, the staged one is dropped; when it cannot put it back
everywhere, the staged one is kept (`keptDate`), since the source may hold it: `list#VaultItemHistory` lists it
(`pendingList`, no body) and `reveal#VaultItem` with its `pendingId` sends it to the reveal role. Staging and the new
revision move the vault's revision, so a member removal computed before is refused. Like any deposit, a member takes the
new revision in before a lease names the item again; an environment's machine access to it is marked stale, since its
sealed key is of the old item key. A rotation checks the deposit key before it changes anything at a source. The
provision's undo (`withdraw_item`) takes only a first revision, never a rotated one.

**Taking a deposit in.** `take#VaultDeposit` takes a member's client's rewrap of a deposited item's key from the deposit
key to the vault key (`deposit_adopt`), at the vault's current key version, naming the revision it was made from; the
body stays as it is. A vault's page in System › Vaults offers *Take in* for its deposited items: the vault worker loads
as the lease dialog's does, the key passphrase opens the personal key there, and only the wrapped item keys come back. Before the take-in the
page says when the user has not checked the server's lease key, or checked another, and shows its fingerprint to compare
there; an item that key did not sign goes in only when *Take in anyway* is set.

Removing a member from an operational vault rotates the vault key, but the removed member may have kept item keys or
values, so the removal's answer (`rotationOffer`) lists the vault's items: which the instance manager can rotate at
their source, and what to do by hand for the rest (§3.9).

### System › Vaults

The operational vaults the user is a member of; a vault's members and roles, its items (names, bindings, types,
revisions and the days since each changed, never a value), its leases (waiting, open, ended) with Revoke, its machine
access with Revoke, and its events; the leases waiting for the user's approval; and the lease key's fingerprint. Its
pages run under [the vault screens' policy](#the-vault-screens-policy). The SSH admin shell lists leases (`leases [vaultId]`) and revokes one (`lease revoke
<leaseId>`) but never approves: the key passphrase would be typed on the server.

## Organization recovery

A shared-key vault can have the organization's **recovery key** on, so that a member who loses both their key
passphrase and their recovery code gets the vault back (§3.10). Recovery is **off by default for a personal shared-key
vault** and **on by default for an operational one**, which keeps recovery on or at least two members: making one, and
removing a member, refuse to leave it with neither. A single-secret vault has no members and never has recovery: only
its password or key opens it. A vault shows whether recovery is on (`recoveryOn`, and the recovery key in its member
list), so a person asked to join sees it.

- **The recovery key is split k of n.** A holder with the sealed permission `VAULT_RECOVERY` and a recent sign-in
  makes it in their client (`moqui vault recovery make`, or `create#VaultRecoveryKey` from a client): the key's seed is
  split into n shares, one wrapped to each holder's personal key (each holder holds `VAULT_RECOVERY`, and the maker has
  checked their key), and the seed is dropped. No one holds the whole key between recoveries, and no k − 1 holders can
  open a vault (a recovery rebuilds it in one client: see the limit below). It is kept by user group or by instance (`userGroupId`, `instanceId`). A holder who replaces their personal key can no
  longer open their share: make a new recovery key while k of the others still can.
- **Who sees a recovery key.** Who holds an organization's shares is not for every account to know:
  `list#VaultRecoveryKeys` names the holders of a key only to a holder of `VAULT_RECOVERY` (every key), to its own
  holders and to its maker. A member of a vault gets the record and the maker's public key of the keys its member lists
  name, which their client checks the list with, and whether one was used. The unused keys are offered, with what each
  is kept for and without the holders, to who may turn recovery on: a manager of a shared-key vault who is not external
  (`EXTERNAL_USER`) is offered those not kept for an instance, whichever group each is kept for; a holder of
  `VAULT_ADMIN` those kept for an instance too; and a manager of a vault that lists a used key, also an external one, those kept for the same group or
  instance as the used one, to replace it.
- **Turning recovery on.** A manager checks the key of the holder who made the recovery key, then lists the recovery
  key in the vault's member list (under `recovery:<id>`, with the manage role) and wraps the vault key to it
  (`add#VaultMember`, or `moqui vault recovery on`). A client refuses a recovery key whose maker's key its user has not
  checked, so a server cannot hand out a recovery key of its own. Every rotation wraps the new vault key to the
  recovery key as to any member. Removing that member (`remove#VaultMember`) turns recovery off and rotates the key.
- **A recovery takes k holders, each with `VAULT_RECOVERY` and a recent sign-in.** The member makes a new personal
  key. A holder who has checked that new key (and the key of one of the vault's managers, which anchors the vault's
  member list for their client) starts a recovery (`moqui vault recovery start`): their client makes an ephemeral key,
  kept only in its memory, and signs a session naming it, the vault, the member and the new key. k − 1 other holders
  see what the session recovers, check that its starter is a holder (the maker's signature over the starter's share)
  and the member's new key themselves, and seal their shares to the ephemeral key (`moqui vault recovery share`). The
  recovering client combines the shares with its own, checks the result against the recovery key's signed public
  halves, opens the vault key through the recovery key's wrap of that session's vault only, signs the next member list
  as the recovery key (giving the member the new key, with the same members each once and nothing else changed, which
  every member's client checks) and wraps the vault key to the new key (`complete#VaultRecovery`). The combined key
  lives in that module only from the combine to the rekey: any other call, the rekey itself and a lock drop it, with
  the vault key it opened. A holder who is also a member may have that key version open already, and needs to forget
  nothing first: the recovery key's wrap must then open the same key (another is refused), and the version stays open
  after the rekey as it was before. The server takes the end only with k − 1 other holders' shares from holders who still hold
  `VAULT_RECOVERY`, and the new key still the member's active one. A session takes shares for a day; the recovering
  holder, the member, or any other person in the vault's member list can cancel it. The server gives the starter the
  recovery key's wrap (`get#VaultRecoverySession`) only while the session is open, once those shares are delivered, and
  with a recent sign-in: whoever kept a whole recovery key opens no vault without the other holders.
- **Replacing a used recovery key.** Shamir rebuilds the recovery key in the recovering holder's client, so once that
  holder was given the shares it needs their client can hold the whole key and keep it, also when a session is then
  cancelled or runs out. Shares of one key combine whichever session they came through, so the server counts the holders
  who ever gave that starter a share of it, in any session, of a vault deleted since too. With the last of those shares
  the key is marked used (`usedDate`;
  `list#VaultRecoveryKeys` answers `used`, and a screen shows it as "used, replace") and the managers of every vault that
  lists it are told that they can replace it now; a recovery still under way there then starts again with the new one. Until
  they do it still recovers those vaults: a second try, or
  another vault. After a recovery `moqui vault recovery start` offers to make a new one for the same holders.
  A manager replaces it with `moqui vault recovery replace <vaultId> --key <new>`: one rotation that removes the used
  key and lists the new one (`remove#VaultMember` of the old recovery member, with the new one in the entry), so the
  vault key the recovering client saw is replaced too and an operational vault is never without recovery.
- **Every member is told.** A start, each share, the end and a cancel are `VaultEvent`s (`VeRecoveryStarted`,
  `VeRecoveryShared`, `VeRecovery`, `VeRecoveryCancelled`; a recovery key made is `VeRecoveryKeyMade`), and a start and
  the end are notices to every member of the vault (topic `VaultRecovery`), so a member can cancel a recovery they did
  not ask for.
- **There is no waiting time.** A recovery can complete as soon as its shares are in, which holders who act together do
  in minutes, so a cancel may come too late: what protects the vault is that it takes k holders. A member who sees a
  recovery they did not ask for end tells a manager, who removes the member it gave access to, which gives the vault a
  new key, and changes at their source the values it holds.
- **The limit.** k holders who also hold a copy of the database could open every vault with recovery on with that
  recovery key; `VAULT_RECOVERY`, the recent sign-in, the event and the notice are rules the server keeps, not
  cryptography. For a personal shared-key vault with recovery on, k holders acting together are administrators who can
  open it (§3.12). Shamir rebuilds the whole key in the recovering holder's client at each recovery: a client that
  has been changed (or a holder who changed it) keeps it, and opens every vault that lists that key until each has
  replaced it. That is why a used key is replaced, not kept.

BOSS Admin › Security, which shows the recovery keys and holders for each organization, is mr-boss's, on these
services (`/rest/s1/vault/recoveryKeys` and `/rest/s1/vault/recoveries`).

## On the server

The tables are `moqui.security.vault` (`framework/entity/VaultEntities.xml`): `Vault`, `VaultKeyVersion` (the signed
member-list chain), `VaultMember` (a member's wrap of one key version, with their role), `VaultItem` and
`VaultItemHistory`, `VaultPersonalKey`, `VaultKeyCheck`, `VaultDelivery`, `VaultEvent`, the item types
(`VaultItemType`, `VaultItemTypeField`, seeded in `framework/data/VaultTypeData.xml`: login, note, card, identity,
contact, SSH key, API key, database credential, TLS key pair, registry login, recovery code, recovery share),
`VaultLease` and `VaultMachineAccess` (V2), and recovery's `VaultRecoveryKey`, `VaultRecoveryHolder`,
`VaultRecoverySession` and `VaultRecoveryDelivery` (V4). No column is an entity `encrypt="true"` field: they hold
ciphertext and signed records already.

The services are `org.moqui.security.VaultServices` (`crates/moqui-vault-server`), also at `/rest/s1/vault`
(`framework/service/vault.rest.xml`). Records cross in the vault crate's JSON shapes, so a client hands an answer to
its vault module as it came. Each service checks its caller itself: a vault and its items are "not found" to anyone
but its members (and a single-secret vault's owner), writes need the write or manage role, the member list the manage
role and an entry signed by the caller's own unlocked personal key, a deletion the manage role and a recent sign-in, an
operational vault `VAULT_ADMIN` to make or delete; a delivery is listed and filed only by its recipient. A member whose
account is closed cannot sign in and so gets nothing more; they stay in the member list until a manager removes them,
which makes a new vault key, as for anyone who leaves. After a restore, look at the members again
([Credentials](Credentials.md#what-holds-for-every-row)). Ids are made by the client (the vault crate binds them into what it seals);
an id that is taken, or that a deleted record had (its events stay), is refused in the same words, so a deleted
vault's events never show under a new vault. The server checks what it can (each key version follows the latest and is signed by a manager of it, with
the caller's active key; each wrap by a manager of its version; each key check and delivery by its maker's active
key; a write only at the current key version, an update only from the current item revision), and the client checks
it all again, since a server that has been changed would not.

## The `moqui vault` command

`moqui vault --server URL --user USERNAME <command>` is a vault client on your own machine. It runs the same vault
crate natively, so the key passphrase and every key stay in its process; each run signs in with your password and
second factor and keeps nothing of the sign-in. A password, passphrase or key is typed with the terminal's echo off, and
refused in a terminal whose echo stays on (Git for Windows' own window: use PowerShell or cmd there); answers from a pipe
are read as they come.

| Command | What it does |
|---|---|
| `key init` | Makes your personal key here (the passphrase twice, under the same rule as in Commons › Vault: 12 characters or more, no common word, and a mix of kinds below 16) and prints its recovery code and fingerprint |
| `key show` | Your key's fingerprint |
| `key check <username>` | Shows a user's fingerprint to compare with them; on yes, stores your signed check |
| `list` | Your vaults |
| `forget-seen <vaultId>` | Once you know that the server was restored from a backup: forgets, on yes, what this client has seen of the vault, so the older copy opens. No sign-in |
| `open <vaultId> [--item ID]` | Opens a vault through its member list and lists its items, or prints one |
| `codes <vaultId> [--watch]` | Opens a vault and prints the one-time codes of its items with a seed (each made here, the seeds never printed); `--watch` redraws them each second, the seconds left in yellow from 10 and red from 5 |
| `leases [--vault ID]` | The leases waiting for your approval and those you asked for, or one vault's |
| `approve <leaseId>` | Shows what the signed lease names, has you compare the lease key's fingerprint the first time, and on yes approves it here |
| `recovery list` | The organization's recovery keys, and the recoveries you may seal a share to |
| `recovery make --k K [--group G] <username>...` | Makes a recovery key split K of these holders (each key checked first) |
| `recovery on <vaultId> [--key ID]` | As a manager: turns recovery on for a vault (the recovery key's maker checked first) |
| `recovery start <vaultId> <username> [--key ID]` | As a holder: recovers the vault to the member's new key (checked first); waits for the other shares |
| `recovery share <recoverySessionId>` | As another holder: shows what a recovery recovers and seals your share to it |
| `recovery replace <vaultId> --key ID` | As a manager: lists a new recovery key in place of a used one, in one rotation |
| `remove <vaultId> <username or user id>` | As a manager: takes a member out of a vault, an operational one too, with whoever left it, in one rotation, and names what to change at its source |
| `export-open FILE [--item ID]` | Opens an encrypted export file of Commons › Vault here, with its password: no server, no sign-in |
| `shares [--vault ID]` | As a managed instance's recovery holder: checks each share an instance delivered to you against its link key as the manager pinned it, files it into your personal vault ID as a `recovery-share` item with that link key's fingerprint (else prints both once), and sends your signed confirmation ([Run-Deploy](../Run-Deploy.md#managed-sealed-start)) |
| `seal-share <appInstanceId> --vault ID` | As a recovery holder: takes the share you filed for the instance in vault ID, checks the key the sealed instance made for this unseal against the link key fingerprint filed with it (not one the manager gives) and its expiry, and seals the share to it; the manager relays only the ciphertext |

What it has accepted of each vault's member list, and the highest revision it opened of each item, is kept in
`~/.config/moqui/vault/state.json` (mode 0600, no keys); an older list or body is refused.

## The crypto

All of it is one crate with no I/O and no framework dependency, `crates/moqui-vault`, linked natively and built to a
wasm module for the browser, so a vault written on a phone opens the same way in a browser and on the server.

| What | How |
|---|---|
| Symmetric | AES-256-GCM with a random 96-bit nonce: `nonce ‖ ciphertext ‖ tag`. The associated data is a list of parts, each with a 4-byte length, so no two lists give the same bytes |
| Names | Every associated data and HPKE `info` but a stream's (its row below) starts with `moqui-vault/1`, then the purpose (`vault-key`, `item-key`, `body`, `deposit-key`, `lease`, `machine` and the others in `names.rs`), the vault id, the item id, the key version, and a byte that says whether an operational item's type, binding and clear name follow (so names with no label never encode as labelled ones). A value copied to another row, vault, version or purpose, or an operational item whose clear columns changed, does not open |
| Bodies | The item's revision and its JSON, padded to 256-byte steps (`0x80` then zeros); at most 64 KiB before padding. A body's names carry no key version (it is 0): a rotation rewraps item keys, not bodies, and the item key's wrap names the version |
| Streams | Chunked AES-256-GCM (`stream.rs`) for large binary objects: a 40-byte header (`MQVSTRM\0`, version 1, flags, chunk size 4 KiB..=4 MiB default 64 KiB, 16-byte random base nonce, optional 64-bit plaintext length), per-stream HKDF-SHA256 subkey and 96-bit base IV, per-chunk nonce `base_iv XOR chunk_index`, and length-prefixed AAD over `(domain, header, external_aad, chunk_index, is_final)`. It names no vault and no item: the caller's `external_aad` says what the stream is |
| Text | Base32 and hex of keys, shares and codes are encoded and decoded in constant time: arithmetic on masks, no table indexed by a secret, and a bad character refused only after the whole text |
| Passwords | Argon2id v1.3. The floor m=64 MiB, t=3, p=1 and the ceiling m=256 MiB, t=6, p=4 are refused below and above; the target starts at the floor, and a wrap under it opens and is wrapped again at the target. The parameters and a 16-byte salt are stored with each wrap |
| Keys from keys | HKDF-SHA256. A recovery code or a generated key is 256 random bits as Crockford base32 in groups of four, so it needs no Argon2id |
| Public-key wraps | HPKE (RFC 9180) base mode: the hybrid post-quantum KEM MLKEM768-X25519 (X-Wing, draft-ietf-hpke-pq, KEM id 0x647a), HKDF-SHA256, AES-256-GCM, single shot, `enc (1120 bytes) ‖ ciphertext`; a public key is 1216 bytes. A wrap recorded today is read later only by breaking both ML-KEM-768 and X25519. Keys and wraps of the X25519-only suite before it (to Dec 2026) are refused with an error naming them, with no migration |
| Signatures | Ed25519, verified strictly, over a statement: `moqui-vault-signature/1`, its kind and its parts, length-prefixed. The kinds: member wrap, key version, deposit key, deposited item, recovery key, recovery share, recovery session, recovery session share, delivery, lease, lease approval, key check, approver set, unsealed proof, unseal key, share confirm, proof rotated |
| Shares | Shamir over GF(2^8), constant time, k of n with 1 < k ≤ n ≤ 255. A share's text is `share-<index>-` and base32 of its value with a SHA-256 checksum, so a typo is caught |
| Fingerprints | Six proquints (five-letter pronounceable words) over 96 bits of SHA-256 of both public keys of a personal key, or of the lease key |
| Memory | Keys are `Key32` and the types over it: cleared on drop, compared in constant time, `Debug` redacted |

What each wrap carries and who signs it:

- **Personal key**: a hybrid (MLKEM768-X25519) key pair to receive and an Ed25519 key pair to sign. The two private halves are sealed
  together by the key passphrase (Argon2id) and, separately, by the recovery code (HKDF), with the personal key's id
  and both public keys in the associated data; opening checks the private halves against the stored public ones.
- **Single-secret vault**: the vault key under the password (Argon2id) or the generated key (HKDF).
- **Member wrap**: the vault key by HPKE to the member's personal key, signed by the manager who made it over the
  vault, the version, the member, both of their public keys and the wrap's hash.
- **Key versions**: each entry of a vault's member list (a version and a revision) is signed by a manager of the entry
  before, with the key that entry lists for them, back to the maker; a list that names one user twice is
  refused. A client accepts the chain only when its user has checked one signer's key as that person's (the user and key
  id the check names are the signer's in the list), and trusts it only from the first entry such a signer signed (the
  entries before could be a forged history): a check of a key its owner replaced since still anchors what that key
  signed, so older vaults open. A member wrap is accepted only
  from a manager of that version, in a trusted entry, to a member of it. A client with memory keeps the highest entry
  and its member-list hash, and refuses a chain that does not hold that entry with that list: a rollback, or a fork
  however high it goes.
- **Key checks**: a `VaultKeyCheck` row is signed by the checker over the checked key's id, both its public keys (or
  the lease key) and the time. A check covers one key; nothing is wrapped to a personal key, and no chain is anchored
  in one, before a check signed by the user's own key covers it. A check of the lease key serves to approve a lease
  alone: that key is the server's, which signs no member list, so it anchors no chain.
- **Item bodies**: the item's revision (8 bytes, the one the write makes) and then the JSON, sealed together, so a
  client learns the revision from who wrote the item and not from the server's row. A client tells an older copy by it
  once it has opened a later one: a client that never opened the item cannot. Taking a deposit in, or a removal's
  rotation, leaves the body as it is, so an item's row may name a later revision than its body, never an earlier.
  A body or an export (now `v` 2) written by a build from before this form does not open: there is no conversion before
  0.1.0.
- **Items**: an item key, with the key version it was made at in front of it, by the vault key; or, for an item the server makes in an operational vault, by HPKE to the
  deposit key, which is accepted only for the current key version and only with a manager's signature of that version
  on it. A rotation (§3.9, Remove) rewraps every item key, wraps to each remaining member and makes a new deposit key;
  an item's first write after a key-version change gets a new item key (decision (c)).
- **Lease**: signed by the server's lease key over its id, vault, version, items (id, type, binding, name), operation,
  cluster member, time limit and ephemeral public key. The approver's client refuses a lease key its user has not
  checked and a lease past its time limit or more than 4 hours away, unwraps each item key under the lease's own type,
  binding and name, seals it by HPKE to the lease and signs the approval.
- **Machine access**: an item key under the machine key (the keyring's `vault-machine` key), with the environment, vault and item ids as associated data.
- **Recovery key**: a key pair of the personal key's shape (the hybrid key and Ed25519, both by HKDF from one 32-byte seed),
  its public halves signed by its maker; the seed split k of n, each share by HPKE to one holder and signed, and then
  dropped. A vault with recovery on lists it as a manager in its member list, and the vault key is wrapped to it as a
  member wrap. A recovery session is signed by the recovering holder over its ephemeral hybrid key, the vault and the
  member's new key; each other holder's share goes by HPKE to that ephemeral key, signed by the holder over the
  session; the recovering client combines them with its own and checks the result against the signed public halves.
  An entry of a member list signed by the recovery key may only give one person a new key.
- **Delivery**: a value by HPKE to one user, signed by the sending user or instance. A delivery carries no freshness,
  so a client files each `delivery_id` once in an unlocked session and drops a repeat (`delivery::Filed`).

### Chunked streaming cipher

`moqui_vault::stream` encrypts and decrypts binary objects larger than the 64 KiB item-body limit in bounded memory,
with random-access byte-range decryption for seekable reads (such as HTTP `Range` requests on encrypted binary objects):

- **Header (40 bytes)**: `magic` (`MQVSTRM\0`, 8 bytes), `version` (`1`, 1 byte), `flags` (`0x01` when
  `total_plaintext_len` is committed, 1 byte), `reserved` (`0x0000`, 2 bytes), `chunk_size` (`u32` big-endian,
  4 KiB..=4 MiB, default 64 KiB), `base_nonce` (16 random bytes), and `total_plaintext_len` (`u64` big-endian, 0 in
  streaming mode).
- **Per-stream key and per-chunk nonce**: HKDF-SHA256 with salt `base_nonce` derives a dedicated 256-bit stream key
  (`moqui-vault/stream/v1/key`) and a 96-bit base IV (`moqui-vault/stream/v1/nonce`). Chunk `i` encrypts under
  `base_iv XOR (0u32 || i.to_be_bytes())`, so no two chunks of a stream have the same nonce.
- **A header is for one pass over one plaintext**, and the crate holds to it, not its caller: an encryptor makes its own
  header, seals the plaintext once from its start, and is ended by its finish or its first error. No function and no call takes a
  header or a chunk's number to seal with. An upload is resumed by sending the chunks already sealed; what is sealed
  again, changed or not, begins a new stream with a new header.
- **Per-chunk authentication**: every chunk binds the length-prefixed associated data
  `("moqui-vault/stream/v1/chunk", header_bytes, external_aad, chunk_index, is_final)`. Reordering chunks, truncating
  before the final chunk, appending extra chunks after the final chunk, modifying the header or external AAD, flipping
  any ciphertext byte, or using the wrong key all fail authentication. An empty 0-byte stream emits one authenticated
  0-byte final chunk (16-byte tag), so a truncated empty stream fails authentication.
- **What the stream is**: `external_aad` (`aad` of the calls, empty when it is not given) has to name it, such as the
  record, the file and its version. Two streams under one item key with the same `aad` each open in the other's place, so a
  server that keeps them could give the old version for the new one. Between items it holds without: the item key's wrap
  names the vault and the item.
- **Random-access ranges**: every non-final chunk has exact ciphertext stride `chunk_size + 16`.
  `ciphertext_range_for_plaintext_range(header, offset, len)` translates any plaintext range to
  `(first_chunk, last_chunk, byte_offset_start, byte_offset_end)`, and `decrypt_chunk_at` / `decrypt_plaintext_range`
  decrypt and verify only the touched chunks. That says nothing of the rest: whether a file is whole is known from a
  decryptor's finish alone.
- **The module's calls** (`ops_stream.rs`): the session holds the encryptor or decryptor from its start to its end.
  `stream_encrypt_start` answers a random `stream` id and the header; `stream_encrypt_update` takes the next bytes, any number of
  them, and answers the chunks they fill; `stream_encrypt_finish` takes the last. `stream_decrypt_start` (with the `header`), `_update`
  and `_finish` open one in its order, from the first chunk: one cut short, out of order or with more after its end is refused, and
  what the updates gave is the whole file only once the finish went well. The key is an open vault item's (`vault_id`,
  `key_version`, `item_id`, `wrapped_item_key`), which stays in the module, or a 32-byte hex `key`.
- **A stream ends** with its finish, any call that names it and fails, `stream_drop`, a lock, or `vault_key_forget` of the vault
  key version that opened its item. Its keys and what it kept of the plaintext are cleared, and its id names nothing after.
  A session holds 16 side by side, each with at most one chunk in memory. One more takes the place of the one not used for the
  longest, so a page that left files half way can go on. A page that closes ends its session, in a browser with its worker and
  in the apps by the app.
- **Beside them**, with nothing held: `stream_encrypt` and `stream_decrypt` for a blob in one call, `stream_header_parse`,
  `stream_range`, and `stream_decrypt_range` for the bytes of a range.

## The browser module

The browser runs the same crate as a wasm module, `runtime/components/base/webroot/screen/webroot/js/vault/moqui_vault.wasm`
(about 600 KB), built for `wasm32-unknown-unknown` with no wasm-bindgen and no getrandom: its one import is
`env.moqui_vault_random`, which the worker fills from `crypto.getRandomValues`.

- `VaultWorker.js` is a module Worker that hosts the module. The opened personal key, the unwrapped vault keys and a
  combined recovery key stay in the module's memory; the page gets public keys, wraps and the one item it asked for.
  On lock, or when a call traps, the worker overwrites the module's whole memory with zeros (even when the module
  could not answer) and starts a fresh, locked instance; an `init` zeroes the instance it replaces.
- `VaultClient.js` (`MoquiVaultClient`) is the page side: it fetches the worker's script and the module, each with its
  integrity hash when given (and that hash in its URL, `?v=`, as the pages load `VaultClient.js` itself, so a copy the
  browser cached before an upgrade is never asked for under the new hash, which it would fail), starts the worker from a `blob:` URL, gives it the module's bytes, and has a typed method
  for each call (`personalOpen`, `vaultKeyOpen`, `itemOpen`, `itemOtp`, `leaseApprove`, ...). It locks after 15 minutes
  with no call but a passive one, `itemOtp` (a lock never rejects; a worker that cannot answer is ended), and
  `copy(text)` clears the clipboard after 30 seconds when it still holds that text.
- `streamEncrypt(args)` and `streamDecrypt(args)` of the client answer a `MoquiVaultStream`, for a
  [large file](#chunked-streaming-cipher): `header`, `update(bytes)`, `finish(bytes)` and `drop()`, in `Uint8Array`s. It makes its
  calls one after the other, as the app's bridge may answer calls made at once in any order. Each of them holds off the idle
  lock, and a lock ends the stream. `streamRange` and `streamDecryptRange` read a part of a file.
- The calls are JSON, one request and one answer (`crates/moqui-vault/src/ops.rs`); the raw ABI is `src/wasm.rs`, the
  crate's only `unsafe`. The module decides what it trusts itself, never by the page's say-so: a trust anchor or a key
  to wrap to is only one named by a key check its own personal key signed; a vault key opens only through the
  member-list chain (verified, checked against the remembered entry, the wrap accepted by it); each signed statement
  is built in the module from its parts (a key check only with the fingerprint the user compared), and there is no
  call that signs arbitrary bytes; a recovery key is combined and used in the module, and no share or combined key
  goes back to the page. An opened vault key version is never replaced. The request's strings are overwritten after
  each call, and the answer is written to a buffer of its exact size, which the worker's read frees and zeroes.

The module is not kept in git: `scripts/vault-wasm.sh` builds it on demand, with paths remapped so the same rustc
builds the same bytes on any machine, and writes beside it its stamp, `moqui_vault.wasm.json`, the build record: the
SHA-256 over the crate's source files (not its tests), the root `[workspace.dependencies]` lines of its workspace
dependencies, the `[profile.release]` settings of `.cargo/config.toml` and the Cargo.lock entries the module links;
those entries; the rustc version; and the module's own SHA-256. The script rebuilds only when one of those changed
(`--check` reports it without building), refuses a dependency tree with getrandom or wasm-bindgen, and adds the
`wasm32-unknown-unknown` target with rustup when it is missing. `./moq build`, `./moq archive`, `podman/build.sh` and
the moq test tasks run it first ([Build-Test, Build](../Build-Test.md#build)); a build with the production or all
runtime built in refuses to build without the module. On a runtime without it, the lease dialog says the module is not
built, and Commons › Vault gets no integrity hash for it and does not load it. The desktop and mobile shells
carry their own copy (plans/archive/Vault-Instances.md §3.6): a shell build that bundles it runs the script first.

### The vault screens' policy

The worker runs in the page's document, and the `/qapps` shell loads every screen into the one document it was served
as, so a policy a screen's own answer carried would never reach it. The policy goes by the screen a request resolves
to instead (`crates/moqui-core/src/web/vault_policy.rs`): a request whose path names one of `vault@screen-names`
(`Vault`, `Vaults`, `VaultKey`, `VaultContacts`, `RecoveryKeys`: the apps' fixed list too) among its screens or their
default subscreens, never an extra-path name such as a Knowledge page called `Vault`, gets the site's `screen-render`
policy with `vault@screen-policy`'s directives added, when the response sets no policy of its own. The `/qapps` page is
resolved as the same path under `/apps`, and a host's own root screen is resolved for its host. A directive the site
sets is kept and given only the worker's `blob:` and `'wasm-unsafe-eval'`, less each `unsafe` word this one does not name
(the default site policy allows inline script, a vault page does not); a fetch directive the site leaves to its
`default-src` starts from it. The site's other headers, `X-Frame-Options` among them, stay. By default the added
directives are:

```
default-src 'self'; script-src 'self' 'unsafe-eval' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline';
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; media-src 'self' data: blob:;
worker-src 'self' blob:; frame-src 'self'; object-src 'none'; base-uri 'self'
```

Everything comes from this origin, so a theme's script, style sheet or font from another host does not load on a vault
screen. There is no inline script: the shell's page has none (its settings are a JSON block, which runs nothing).
`'unsafe-eval'` stays because the shell compiles server-merged templates and `.qvue` components at run time (the
runtime build of `qvt-static-only` would not need it), and `'unsafe-inline'` for styles because Quasar and the
components set inline styles. So the policy keeps out a script from another host, not one the server sends or markup
its templates run (§3.12 of the plan). WebSockets go to this origin under `connect-src 'self'`.

The page is told whether it was served that way (`qvtConfig.vaultDocument`, from the request attribute
`moqui.vault.document`), and the shell's client (`WebrootVue.qvt.js`, `setUrl`) loads a vault screen as a new page
unless it was, keeping a navigation's body parameters for that page and calling its `onComplete` first. Leaving a vault
screen keeps the page; Commons › Vault locks its keys when the page goes anywhere but the vault screens and Commons ›
Contacts of the same app, whose `VaultContacts` container reads the open vault and starts no worker, as the apps lock
when their page leaves the vault screens; going between a business's vault page and a household's locks too. Both settings are read at each response; an empty `screen-policy` leaves the site's policy.
A response that sets its own policy keeps it: only the screen builder's preview of proposed screen text and dev-aide's
preview overlay do (`frame-ancestors 'self'`, so the dev tools can frame it), and only on a dev instance.

The files carry their integrity hash as `?v=`. A file asked for with a `v` that is a SHA-256 digest (or its content
version, the first 16 hex digits) gets the year-long cache only when it is that file's (`static_files::asked_version`);
any other `v` is answered `no-cache` with its `ETag`, so a request made with a new hash before the new file reached this
server does not keep the old bytes under the new name, and the browser asks again (a 304 while the bytes are the same).

## The desktop and mobile apps

The apps (the desktop app's client mode and the mobile app, [Desktop-Client](../ui/Desktop-Client.md)) run the vault
crate natively (`moqui_client::vault`) in place of the browser's worker, one session per page (an app window, or the
phone's one webview), as a browser has one worker per tab. The vault screens are still the server's, but
`VaultClient.js` finds the page bridge's `moquiDesktop.vault` and sends it the same calls; the keys stay in the app's
process.

- **The module is the app's.** The app never loads the server's module: its schemes refuse `VaultWorker.js` and
  `moqui_vault.wasm` on every origin, the shell's too (`moqui_client_tauri::scheme`, by path, so best effort), the
  shell's staged files leave out `js/vault`, and `VaultClient.js` in an app loads no worker. The page is still code the
  server sends (§3.12's limit), so the module decides what it trusts by itself, as in the browser.
- **Only a vault screen calls it.** Every screen of every app shares the app origin, so the app lets a page call the
  vault only while its window's top-level document was loaded at a vault screen (a path under `/qapps/` or `/apps/`
  naming `Vault`, `Vaults`, `VaultKey`, `VaultContacts` or `RecoveryKeys`, a component file by its name without
  `.qvt`, `.qvue` or `.qjs`) and it has loaded no other app screen or frame since (WebrootVue's screen loads and frames
  are seen by the scheme, and the window's own document by a mark the app's runtime sets on its request, any document
  without it being a frame's), and its current URL is still a vault screen. The page's own loads are not others: the
  screens above its document on its path (the app's root first, as WebrootVue loads them) and the header's components,
  which are no app's screens (`/ssstatic/lib/`).
  Leaving, or loading anything else into the page, locks its session; each new document starts a fresh one. A vault
  page the app refuses for that (back by the app's menu) loads itself anew (`VaultClient.js`), at most once in ten seconds. The app's
  scripts run in the main frame only, and since a same-origin frame could reach its parent's adapter, any frame that
  is not a vault screen ends the page's right too. A script injected into the vault screen itself is still §3.12's
  limit.
- **Locking.** A page's session locks after its idle time with no call (the page's `idleMinutes`, 15 by default, at
  most 60; the app sweeps every 30 seconds whether or not a page calls), on the page's Lock, when the page leaves the
  vault screens or its window closes, on sign-out, revocation and removal, and when another account becomes current.
  On the desktop also when the screen locks or the computer goes to sleep, as the OS tells it
  (`moqui-desktop` `client/screen_lock.rs`): on macOS its lock and sleep notices and a switched session; on Linux
  logind's `PrepareForSleep` and the session's `Lock` and `LockedHint`, and the screen saver's `ActiveChanged` on the
  session bus (GNOME, KDE); on Windows `WTS_SESSION_LOCK` and `PBT_APMSUSPEND` to a hidden window of the app's. Where a
  bus cannot be reached the app logs it and the idle time still locks. On macOS, Linux and Android also when the
  client's clocks show a sleep; on the phone when the app leaves the screen (the phone locked or another app in
  front), and in any of the app's processes when the screen goes off or comes on again (Android 14 and later may hand
  a cached process only the screen-on, which replaces the screen-off), including one the OS started for the autofill
  or the Credential Manager provider alone. On every platform that runs the sweep (the desktop's and the phone's) the
  vault also locks when the sweep's wait has run more than 75 seconds on the monotonic clock (twice its 30-second
  period and a margin). That clock stands still while the device sleeps, so a wake is not taken for this. It catches
  a paused process: a cached Android process the OS froze while the phone was locked and unlocked with the CPU kept
  awake, a suspended virtual machine, a debugger's stop, heavy swapping, a Windows sleep (whose monotonic clock runs
  on), and possibly App Nap on macOS. It locks once for a pause, and costs one unlock (a biometric or the lock screen)
  after it. A sleep found by the sweep (its clocks, or a late wait) locks every session, as the OS's notice does. Where
  that notice is missing (Linux without logind's, or Windows, where the late wait finds the sleep), the sweep finds the
  sleep up to 30 seconds after the wake. A key opened in those first seconds is then locked once more, and asks
  again. On the phone, a fill's or the provider's request also locks first when the screen is off, the device is locked,
  or the device slept since the screen last came on. A page hears of a lock the app made on its own (any of these but
  its own Lock: the idle time, the device's lock or sleep, the app leaving the screen, sign-out, another account, a
  memory that ended, or the page left the vault screens) at its next call that needs a key: the app adds "(the vault
  was locked by the app)" to the module's refusal (`moqui_client::vault` `LOCKED_BY_APP`, until the page locks or
  opens its personal key again; a window that closed, and an account signed out, keep no such mark), and the vault
  screens then forget what they show (and offer Open from this device where the device remembers the key). A refusal
  for a vault key the page never opened says nothing of the kind.
- **Rollback memory** (decision (d) of §9). The app keeps, per account and vault, the highest key version and revision
  it accepted with the hash of that member list (`vault/<account>.seen.json` in the client's directory, owner-only),
  and hands it to `chain_verify`, `vault_key_open`, `key_version_next`, `vault_rotate`, `recovery_open_vault` and
  `recovery_rekey` in place of the page's `remembered`: an older chain, or one that went another way, is refused
  across restarts. It also keeps the highest revision opened of each item (at most 20,000 items of each of 1,000
  vaults), which it hands to the calls that open an item as `seen_revision`: a body sealed as an earlier revision is
  refused, whatever revision the server's row names ([What each wrap carries](#the-crypto)), and
  `revisionsSeen({vault_id, items})` answers the items of a list whose row is older. An earlier version of the history,
  a pending value or an export is opened with `current: false`: nothing is compared or kept. A kept value is never
  lowered. A server restored from a backup gives older copies too, which only a person can know: the app's refusal says
  to remove the account from the app and add it again, which starts its memory anew. In a browser `VaultClient.js` keeps
  the highest revisions in `localStorage` per user (the client's `userId`) and vault, which tells an older copy but does
  not refuse it; the warning has *The server was restored from a backup*, which forgets them once the user confirms.
- **Device memory** (§3.5). With the personal key open, the user may have the app remember it for a time
  (`remember(minutes)`, at most 24 hours and at most `vault@device-memory-max-hours`, 8 by default; 0 offers none). It
  goes on only once the person confirms in the app's own native dialog ("Remember your vault key on this computer?",
  naming the time and the account from the app's own record, `"john.doe" on moqui.example`: the server's username
  quoted, cut at 40 characters and shown in visible characters only (format characters and blank letters as `?`),
  and the host of the address the person entered always in full (`vault::account_text`);
  `ShellHost::confirm_vault_memory`: `rfd` on the desktop, an `AlertDialog` guarded against touches through another
  app's window on Android, `VaultConfirm.kt`), whose words are the app's, never the page's: a server page's script can
  call the app's IPC itself with any argument, so nothing the page sends counts as consent. One such dialog shows at a
  time; no answer in a minute is a no (a desktop dialog left open then does nothing when answered, and no other is shown
  until the person closes it, so no stack of identical dialogs builds up: meanwhile the page is told to answer or
  close that dialog, which is not a decline); a memory whose time ends while the dialog
  is open is forgotten, not opened; after the person
  declines, the app asks nothing more about the account's device memory for 30 seconds, by the monotonic clock, from
  any page (`DECLINE_PAUSE`), so a page cannot put it up again and again. A call with nothing to ask about (no key
  store, no key open, nothing kept) asks nothing, and a page that left the vault screens while it showed gets nothing.
  A restore asks under the account's memory lock once it has read the memory kept (`Vaults::restore_at`'s `confirm`),
  so a memory another page's remember records while the restore waits is never opened unasked; while it asks, the
  account's sign-out waits for the answer (a minute at most), and the vault's sweep passes over that account's memory
  and still locks idle sessions. On Linux the dialog is
  zenity's; without zenity the answer is Cancel and device memory is refused. The private halves are wrapped
  (`personal::wrap_with_device_key`; the memory's id, user and end time in the
  associated data) into `vault/<account>.memory.json`, under a key made by HKDF of two halves
  (`personal::device_wrap_key`): the device's, kept in its key store, and the server record's 32-byte secret
  (`memorySecret`, an encrypted field), which `check#VaultDeviceMemory` hands only to a device's key and only while the
  record is live. The device's key store is the desktop's OS key store (Keychain, Credential Manager, Secret Service),
  opened by the computer's sign-in, or on Android a Keystore key the user authorizes at each use with a strong
  biometric or the lock screen (BiometricPrompt with the cipher), only while the phone is unlocked (Android 11 and
  later, with a secure lock screen). A fingerprint enrolled later opens it too: Android invalidates on enrollment only a
  key bound to biometrics alone, and this one takes the lock screen as well, so whoever can enroll a finger can open it
  with the PIN anyway; removing the lock screen invalidates it. Where the keys are in a plain file
  (a desktop with no key store, a development run), no device memory is offered. The user's Vault key settings list
  the devices that remember the key (`list#VaultDeviceMemories`) and can take one off (`forget#VaultDeviceMemory`).
- **When it ends.** At its time (the memory, its key and the sessions opened from it go), on the page's Lock with
  `forget`, on `forget()`, on sign-out and removal, and whenever the server's record ends: taken off the list, past its
  time, the personal key replaced, or the device's key no longer taken. Since the record's secret is half of the key,
  this is cryptographic, not only the app's rule: a revoked device opens nothing even when the app was not running at
  the revocation. While a session opened from memory is open the app asks the server every five minutes and locks it
  when the record has ended. A server that cannot be reached gives no secret: the memory is kept and not opened. A
  restore needs the person's Open in the app's dialog too; on the phone the Keystore then asks for the lock screen or a
  biometric, and on the desktop it opens with no further prompt (macOS LocalAuthentication and Windows Hello would need
  bindings the app does not carry), so it relies on that dialog, the vault-screen rule and the OS key store's own
  access control. There is no iOS app yet; the passkey slot (WebAuthn PRF) waits for passkeys, as another kind of
  memory key store (`MemoryKeys`).

The desktop app's node modes (the node in this process or as a sidecar) serve the vault screens from the app's own
bundled runtime, so their pages use the browser module from the app's own files.

### The app's own tools

The desktop app's quick viewer ([Autofill-Tools](../../plans/archive/Autofill-Tools.md#35-the-hosts-vault-session) §3.5,
§3.7) uses a session no page can reach, the host's (`moqui_client::vault::host`, the page label `host`): it locks with
the others (idle time, the OS's lock and sleep, sign-out, revocation, another account) and keeps the same rollback
memory, and device memory opens it after the same dialog. It reads the item ciphertexts itself with the account's
device key, keeps each item's summary (never a masked field or a seed) while it is open, and opens one item's field
for a copy or a reveal. In the node modes the app signs in to its own node once for a device key of its own, which
the vault's rules treat as any device's: the personal key is sent to it only when that sign-in was strong (a second
factor, SSO). The matching of items to sites is `moqui_vault::fill` (§3.4): the registrable domain by default, by the
Public Suffix List, or the host, the origin, a prefix, or never, per URI.

The web tabs fill a sign-in from the same session (§3.6, `src/browser/fill.rs`): on the user's act the host finds the
fields in an isolated world of the frames of the page's own site, reads the top document's and the frame's origins from
Chromium, and fills only an item one of whose URIs matches the frame; at the fill it reads the frame again and fills
only the document it checked, each value set by the script that finds its field there, whatever has the focus. A site
no item names is filled only after the user adds it to the item, a new revision
(`host_add_uri`). A fill or a copy of an item of a vault someone else holds too is an event, `record#VaultItemUse`
(`VeItemFill`, `VeItemCopy`, the item and its own URI that matched, never the page's URL); for a vault the user holds
alone the app sends nothing, and the service refuses it (D8). An identity, a contact or a card fills the fields a form
names by their autocomplete tokens (§3.8; the types have the address in its parts and a card its brand and expiry month
and year, D10), a card only into an https frame of an https page. A form's sign-in is saved as a new item
(`host_new_login`, sealed at the vault's key version) or as a matching item's new password (`host_set_password`), and a
generated password (`generate_password`: 20 characters of the OS's random source, every class) goes only into the
form's new-password fields.

An operational vault's items are listed to a member with its reveal role by their clear columns alone (name, type,
binding); a pick of one is `reveal#VaultItem` (a `VeReveal`), and its body is held for two minutes for the fill and
its code, then dropped (`host_reveal`). An item is never changed from here.

On Android (§3.12) the autofill service asks the same session through `src/autofill.rs`: an app matches an item only
by a URI `androidapp://<package>#sha256=<signing certificate>`, and a site only when a known browser, by its release
signature, names it (`moqui_vault::fill::app`). The site is that of the page of the field in focus, and only that page's
fields are filled or saved: a frame of another site in it has its own (`AutofillRules.kt`). Only a scheme the browser
states as https is taken as https: on an http page the https site's sign-ins are not offered, and where the browser says
no scheme the picker says so before the pick. A sign-in the OS asks to save is saved only on the person's pick
after the unlock, as a new item for that site or app or as a matching item's new password; its password stays in the
app's process (never in an intent) and is cleared once saved.

### Passkeys

A `passkey` item (§3.13) is a WebAuthn credential the vault makes when a site asks the desktop app's web tab for one:
the site (`rpId`), the user, the credential id and the user handle in its fields, and its ES256 private key (P-256)
made in the module and kept in the body wrapped under the item key with its own purpose (`passkey-key`). The vault
screens and `item_open` see only the wrap; `passkey_create` makes the key and answers what the site gets (the `none`
attestation, the authenticator data with the flags of a present, verified user of a synced vault and a zero counter),
and `passkey_assert` signs an assertion for the item's own relying party alone. When an item key is made again (its
first write after a key-version change) `item_seal` rewraps the key from the old item key, and refuses a passkey body
it cannot rewrap, so no key the module did not make is planted. A passkey copied to another vault does not open there.
The host checks the relying party against the origin Chromium reports (`fill::rp_id_valid`) and makes the client data
itself. The known-answer vectors have one (`passkey`), which the browser module answers too.

On Android 14 and later the phone app is a Credential Manager provider (`MoquiCredentialProviderService`,
`crates/moqui-mobile/src/passkey.rs`), so a passkey made in a desktop tab signs in on the phone, in a browser or an
app, and the vault's passwords are offered in the OS's sign-in sheet too. The OS names the calling app (its package
and signing certificates). A browser's origin is taken only from a browser on `fill::app`'s known list by a release
signature: the list is the allowlist given to Android's `getOrigin`, and Rust checks the caller against it again; an
app that set an origin and is not on it is refused, never taken as an app. The relying party is checked against a
browser's origin (`fill::rp_id_valid`, so a site's Related Origin Requests are refused), and the browser's own
clientDataHash is signed. An app's origin is `android:apk-key-hash:` and the SHA-256 of its current signer, and its
client data is always made in the app (an app's own clientDataHash is ignored, since it could hash any origin).
Whether an app speaks for a relying party is the site's Digital Asset Links file, which needs a fetch from the site;
the provider makes none, so it refuses an app's passkey request unless an item of the passkey's own vault (the vault
it is in, or is made in; the passkey item itself counts) names both the app (`androidapp://`, as the autofill's "Add
this app" writes it) and a website the relying party id covers. One vault's item never lets an app use another
vault's passkeys. A passkey made for an app keeps the app's `androidapp://` URI among its own websites
(`passkey_create`'s `app_uri`), so it stays the app's if the sign-in that named the app goes. Passwords follow the autofill's rules. A use of a shared vault's item is recorded; a personal
vault's is not.

The module sets the authenticator data's user-verified flag (UV) only when its caller says it verified the person at
this use (`user_verified` of `passkey_create` and `passkey_assert`); user presence (UP) is always set, as the module
is called only on the person's pick. The desktop's tabs pass it as verified: the click in the chrome is the presence
and the vault unlocked in the app the verification (§3.13). The phone passes it only when the vault opened from
device memory in that activity (its biometric or lock-screen prompt), or after a biometric or lock-screen prompt
asked before the use when the vault was already open. A site whose `userVerification` is `discouraged` gets no
prompt and a passkey without UV.

## Tests and vectors

`cargo test -p moqui-vault` runs the crate's tests, one for each refusal above, and compares the known-answer
vectors in `crates/moqui-vault/testdata/vectors.json` with what the code makes; it includes a vector of
HPKE with KEM 0x647a, KDF 1 and AEAD 2, made by the crate itself. After a deliberate format change, `MOQUI_REGENERATE_VECTORS=1 cargo test -p
moqui-vault` rewrites the file; read its diff before committing. The module, whose source changed, rebuilds on the
next `./moq build` or test task.

`cargo test -p moqui-core vault_policy` checks which paths are vault screens' and that the page at one, and its
screens' answers, get the vault screens' policy while others keep the conf's.

`moqui test-client framework --offline --spec VaultModule` loads the module in its worker in the test browser and
checks that it makes the same vectors, that an item seals, opens and is forgotten on lock there, and that a vault key
crosses to a second worker only through a member list checked there; and that in an app the client calls
`moquiDesktop.vault` and fetches no worker or module.

The apps' vault: `cargo test -p moqui-client vault` (device memory ends at its time and when the device is revoked,
needs a key store and an open key, waits for the device's lock; rollback memory is the app's, not the page's; idle
locking), `cargo test -p moqui-vault-server device_memory` (the server's record), `./moq test-clients tauri` (the
server's module refused in the app; device memory only with the person's answer in the app's dialog),
`./moq test-clients desktop` and `./moq test-clients mobile` (the phone's
Keystore key of the device's lock, with a stand-in for the Keystore). The hand checks on installed apps are in
[Mobile-Desktop-Exit-Checks](../../plans/Mobile-Desktop-Exit-Checks.md#v5-the-vault-in-the-apps).

`cargo test -p moqui-vault-server` runs the server's rules against the in-memory entity facade, with clients that are
the vault crate's own session: no row of a personal vault holds an item's name, type or value in the clear; a
non-member gets no wrap and no body; a removed member has no wrap and a write at the old key version is refused; a
key version or wrap no manager signed is refused by the server and by a member's client; nothing is wrapped to a
changed personal key before it is checked again; a delivery goes only to its recipient; a wrapped personal key needs
a strong, recent sign-in; each change writes its event; and V2's: a lease opens only the items it names and nothing
it held opens after it ends; an approval without the approve role or a recent sign-in is refused; a lease whose event
cannot be written does not open; a lease approved through one cluster member runs on the member that asked; machine
access opens only its items for its environment, and its sealed keys moved to another environment's row do not open;
a client refuses a lease whose public key or items changed after it was signed, and one signed by a lease key its user
has not checked; a binding pointed at another item fails at the unwrap; a deposit key with no manager's signature is
refused; a leased value is not in a job's stored parameters; a restart ends the member's leases; a reveal goes only to
the reveal role; a rename seals the header again, for a manager or a single-secret vault's owner from the revision
read. `moqui test-client framework --serve --spec VaultLease` approves a lease end to end over REST with the
test client's `vault` member. Recovery's: k recovery holders recover a vault to a member's new key and every member
is told, k − 1 cannot, a single-secret vault never gets a recovery wrap, a holder's step without `VAULT_RECOVERY` or a
recent sign-in is refused, and an operational vault cannot drop to one member with recovery off. `moqui test
framework --spec VaultServices` checks the
services' access as a server spec, and `moqui test-client framework --serve --spec VaultShared` the same rules over
REST with the test client's `vault` member ([JS-Test-Client](../dev/JS-Test-Client.md)), which is the vault crate's
session run natively; `--spec VaultRecovery` runs a recovery end to end the same way.
