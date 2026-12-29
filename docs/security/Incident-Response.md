# Incident response

The runbook for a suspected compromise of an MR Moqui server: what to have ready before, and what to do during and
after, by what was compromised. The design is [Sealed-Secrets §3.12](../../plans/archive/Sealed-Secrets.md#312-incident-response);
what each zone's compromise gives an attacker is its [§1](../../plans/archive/Sealed-Secrets.md#1-deployment-zones). This page has
not been run as a tabletop exercise yet ([Testing-Needed](../../plans/Testing-Needed.md)).

## Before an incident

1. **Who decides and who acts.** Name the person who decides to contain (seal, stop, revoke) and the people who act,
   and how to reach them outside MR Moqui: a phone list or a chat the server does not host.
2. **Offline copies.** Keep, off the host and away from its credentials:
   - the database backups and each one's recovery bundle (`moqui operator export-seal`, [Run-Deploy, Sealed
     start](../Run-Deploy.md));
   - the recovery shares, each with its own holder (never two in one place);
   - the key inventory ([Attack-Surface-Data, Secret inventory](Attack-Surface-Data.md)) and this runbook, printed.
3. **Alerts to a channel outside the server.** A compromised server can stop sending alerts, but it cannot take back
   what it already sent. Copy the shipped alert rules and give each copy an email or webhook contact point that
   delivers outside the server (System › Monitor › Alerts; [Monitoring](../tools/Monitoring.md)):
   - `security-events`: any security event in the last five minutes, by kind
     (`moqui.security.events`, `crates/moqui-core/src/security_events.rs`);
   - `security-signin-failures`: failed sign-ins of one account, by any path that counts one, above ten in five
     minutes (`moqui.security.signin_failures`);
   - `security-decrypt-rate`: reads of encrypted fields by one reader (a user, or a job with no user) above 500 in
     five minutes (`moqui.security.decrypts`, by `moqui.security.reader`). Each read the decrypt log writes a line for
     counts; a hot-path field it only counts per minute (`audit="count"`) does not. Set the threshold above this
     server's normal, which System › Access › Secret access shows.

   The events counted are a membership written in a privileged group, a component deploy or update, a
   `revoke#AllAccess`, a seal, an unseal, an earlier `seal.json` put back, a key rotation, an accepted keyring reset, each step of a lost second
   factor's recovery (`factor_recovery`), failed sign-ins, and reads of encrypted fields. The counters need telemetry on; without it each security event is still a warning on the
   `moqui::security::event` log target, and each read a line of the decrypt log.

## During an incident

1. **Contain.** Stop the attacker's access before looking further:
   - `moqui operator seal` drops every key from memory and closes the listeners; or stop the service.
   - Once unsealed again, or on a server that must keep serving: `org.moqui.admin.IdentityServices.revoke#AllAccess`
     (ADMIN_IDENTITY_MANAGE and the sealed ADMIN_IDENTITY_GLOBAL, with a sign-in in the last five minutes) ends every
     session, login, API and device key, app password, SSH key, SIP device, linked mesh radio (with its command key), XMPP FAST token, shared-device credential,
     PASS delegation, CI runner, pool and job token, Monitor ingest key, share and chat invite link, call link and
     guest, link to one record of an application, and what was mailed or handed out and not used yet (reset passwords, codes, invitations), and pauses every agent trigger and service job. Open SSH connections, by key or by password and the
     caller's own too, close within a minute, and browsers get no more pushes; the browser session that asks stays. It
     answers the jobs it paused, to resume after. It leaves account passwords and second factors: an attacker who knows
     a password signs in again, so reset those of the accounts the incident touched (a new password also ends the
     account's sessions and its SSH connections by password; a second factor the attacker set up is replaced by its
     [recovery](Factor-Recovery.md)).
   - With nobody able to sign in, or before the server is opened again, an operator ends the same on the server itself:
     `moqui operator end-links --keys --apps --phones --agents --jobs --reason TEXT`, on the running server or, with it
     stopped, on its database ([Credentials](Credentials.md#ending-access)).
   - `revoke#AccountAccess` ends one account's (ADMIN_IDENTITY_MANAGE and a recent sign-in): its sessions (with SSH
     connections by password and browser pushes), login, API and device keys, app passwords, SSH keys, SIP devices,
     linked mesh radios, XMPP FAST tokens, the shared devices that open as it, its PASS delegations and Monitor ingest
     keys, the file share, chat invite and call links it made, and what was mailed or handed out for it and not used yet;
     and it pauses the agent triggers that run as it. It ends none of what the account set that others may use, and names it in its answer (`leftList`) to decide on:
     repository push mirrors and webhooks, its own chat bridges, and the shared devices it registered for other
     accounts. CI tokens name no account, so only `revoke#AllAccess` ends them, and it touches no service job.
   - `revoke#OwnAccess` is the person's own "sign out everywhere": their sessions (SSH connections by password and
     browser pushes too), login, API and device keys, app passwords and linked mesh radios. It leaves their SSH keys,
     SIP devices, tokens and links.
2. **Preserve.** Take a disk snapshot, and copy the logs (and the decrypt log, once there is one) off the host,
   before anything changes. Do not clean a compromised host: it is evidence.
3. **Scope.** Which secrets were read, and by whom, in the window: the audit log (`org.moqui.admin.AuditServices.find#Changes`), the access
   review (`AccessServices.get#GrantReview`), each account's credentials (`IdentityServices.get#AccountCredentials`; what no command ends is listed in
   [Credentials](Credentials.md#ending-access)),
   and the security events above.
4. **Rotate, by what was compromised:**
   - **BOSS process (the server's memory or root on it):** `moqui operator rotate-root` first, since the attacker may
     hold the old root key: the new one comes with new keys for the keyring's rows and the stored secrets, and on a
     cluster the other members are restored from this one's new bundle; then `moqui operator rotate all --emergency`
     (every keyring key: the previous signing keys are refused at once, the encryption keys decrypt only until the rewrap
     moves the values), whose new keys the old root key does not open; then every external
     credential at its provider (OAuth clients, SMTP, API keys, FCM), each put back with `moqui operator secret put`.
     It ends every session, and within a minute the SSH connections signed in by a password; those by key end with their
     key (step 1).
   - **BOSS disk or backup only:** no secret, but only for a disk or backup made since the secrets left `.env`
     (Sealed-Secrets S4). An older snapshot or backup, or a copy of an old `.env`, holds the keys of its time: rotate
     every key and credential it held.
   - **PASS or an edge node only:** that zone's own keys and the PASS client credential. BOSS keys are not there.
   - **A manager:** `rotate-root` on the manager, then a `rekey` of each managed instance onto a new transit key, then
     every operational vault item that was leased or under machine access in the window, at its source (the vault
     events name them). The manager also saw the root key of each instance that unsealed by `transit` in the window,
     and each recovery bundle that came: with a backup of such an instance it reads every row, so that instance runs
     `rotate-root` and rotates every key too.
5. **Recover** on a clean host from a known-good binary and a backup made before the compromise, with its recovery
   bundle and the recovery shares (the old host's TPM is not needed). Run `moqui operator
   end-links` with every option again before the server is opened, which works while it is stopped: the backup brings
   back every session, key and link revoked since it was made. Resume the jobs it paused once the cause is closed.
6. **Notify** the users and the authorities the law names, within its deadline (72 hours under the GDPR, from when the
   breach is known).

## After an incident

7. **Learn.** A written review: the cause, how it was found, what each step above took. Add a test for the hole (a
   regression test, or a proof in `test/proofs/`), and change the threat model in
   [Attack-Surface-Data](Attack-Surface-Data.md#threat-model-stored-secrets) where it was wrong.
