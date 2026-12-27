# Inbound mail for hosted and shared accounts (the SMTP listener)

A **hosted** account (`EmailAccount` kind `EakHosted`, an address at a domain the business hosts) and a **shared** account
(`EakShared`, such as orders@ or support@, with members) get their mail from the SMTP listener: the last hop behind an
**edge gateway** that does the internet side. The gateway (Postfix with Rspamd, or another MTA) takes the mail from the
world with TLS, checks SPF, DKIM and DMARC, filters spam and viruses, queues and retries, and hands each message to
mr-moqui over SMTP or LMTP, on a private link or with STARTTLS. The listener stores it in the account's Inbox as the IMAP
sync stores fetched mail and runs what new mail runs. External accounts (Gmail, Microsoft 365, any IMAP or POP server)
keep using the sync. As of Oct 21, 2026.

The code is `crates/moqui-host/src/smtp.rs` (the server) and `crates/moqui-mail/src/delivery.rs` (routing and
delivery). It is the moqui-host feature `inbound-smtp`, in the Debug, Maximal (`--release`) and Enterprise packages
([Packaging](../Build-Test.md#packages)); the Dev and Lite packages leave it out, and add it with:

```
./moq build -- --features inbound-smtp
```

It adds no crate: the server is a small RFC 5321 (and RFC 2033 LMTP) server on Tokio, for the one client it serves, with
rustls for STARTTLS.

## What the deployment configures

The listener starts with the server when `smtp-server@enabled` is true. The settings are the attributes of the
`smtp-server` element in `MoquiDefaultConf.xml`; the deployment ones are also properties (`smtp-server@enabled` and so on,
in the environment or `runtime/.env`), and the others are changed in a runtime or component conf, such as
`<smtp-server max-message-size="52428800"/>`.

They apply while the server runs (plans/archive/Runtime-Config.md RC8): from System › Conf › Services and ports, System › Conf,
`systemctl reload moqui` or a setting a service sets. The switch starts and stops the listener; a new `listen-port`,
`listen-host`, `protocol` or STARTTLS certificate (`starttls`, the `tls-cert-file` pair, or the `runtime/cert` one found
by `hostname`) binds it again; every other setting applies to the next connection, and a session keeps the settings it
started with. Turned off or moved, the listener takes no new connection at once and answers its open sessions
`421 4.3.2` 5 seconds later (at once with "end connections now"), so the gateway queues the mail and sends it again. On
but missing what it needs (no `allowed-addresses` outside internet mode, `proxy-protocol` with no proxy named, a `protocol` that is neither, `require-tls`
without `starttls`), it is a Failed row on System Home naming it. A STARTTLS certificate that does not load fails the
start: with nothing running the row is Failed; with a bind running, that bind is kept, taking the settings that apply
in place, and its row says the new one did not bind, that STARTTLS is not offered there and that `require-tls` is not
in force, so no mail is refused with `530`. The kept bind is not closed to try the certificate again every 30 seconds:
that waits for another change of the settings that bind, or a turn on or change asked from Services and ports.

| Property or attribute | Default | |
| --- | --- | --- |
| `smtp-server@enabled` | `false` | The listener's switch: `true` starts it, on its port, with the server or while it runs; `false` stops it. |
| `smtp-server@listen-port` | `2525` | The port the gateway delivers to. Use a port above 1024: the gateway, not mr-moqui, has port 25. |
| `smtp-server@listen-host` | `127.0.0.1` | The address to listen on: loopback for a gateway on the same host, the WireGuard or private address for a remote one. |
| `smtp-server@allowed-addresses` | empty | The gateway's addresses, IPs and CIDRs separated by commas (`127.0.0.1`, `10.8.0.1`, `fd00::/8`). Every other address gets `554` at connect. **Empty does not start the listener**, so it never takes mail from everyone. |
| `smtp-server` `proxy-protocol` | `false` | Each connection starts with a PROXY v1 or v2 header (a TCP proxy such as HAProxy in front of mr-moqui). The address the header names must be in `smtp-server@allowed-addresses` (in internet mode with that list empty, any address). |
| `smtp-server` `proxy-addresses` | empty | With `proxy-protocol`, the addresses the proxy connects from (IPs and CIDRs): its header is believed, and every other peer gets `554` at connect. Empty means `smtp-server@allowed-addresses`, which must then list the proxy beside the gateway. **With both empty (internet mode) the listener does not start**: set this to the proxy's address. |
| `smtp-server@hostname` | `webapp-list/webapp[webroot]@http-host` | The name in the greeting and in the `Received` field. |
| `smtp-server@authserv-id` | empty | The authserv-id the gateway writes in its `Authentication-Results` (Rspamd: the `authserv_id` of its milter headers, usually the gateway's host name). Only those fields are kept on the message; any other `Authentication-Results` (such as one a sender forged) is dropped. Empty keeps them all as they came. A warning says so at startup on a node whose listener takes mail from a gateway, on a local node paired with an edge node (mail the edge node passes on without an authserv-id of its own is kept as it came); not on an edge node or a listener in internet mode (`smtp-server@internet`), whose listener writes its own fields under its hostname (`smtp-server@hostname`) when this is empty, and Mantle trusts that hostname the same way. It is the listener's one id, matched exactly: a mail provider's id for a synced (IMAP or POP3) mailbox is not put here (a list breaks the listener) but in Mantle's `mantle@mail-provider-authserv-ids`. Mantle counts only a message's topmost `Authentication-Results` field. |
| `smtp-server` `spam-headers` | `X-Spam-Flag,X-Spam-Status,X-Spam` | The gateway's spam verdict fields. A message where one of them starts with `yes` or `true` (`X-Spam-Flag: YES`, `X-Spam-Status: Yes, score=7.2`) goes to the account's Junk folder. |
| `smtp-server` `plus-separator` | `+` | The plus-addressing characters: `sales+news@example.com` goes to `sales@example.com`. Several characters are each a separator (`+-`); `none` turns it off. |
| `smtp-server` `max-message-size` | `26214400` (25 MiB) | Bytes, advertised as `SIZE`. A larger message is refused with `552` (at `MAIL FROM` when its `SIZE` says so, else after its data). A message is held in memory while it is stored. |
| `smtp-server` `max-recipients` | `100` | Recipients of one message; the next gets `452` and the gateway sends to it later. With `smtp-server@rspamd-url` also the next past 48 KiB of recipients, which over a hundred of the longest addresses reach. An address over 254 octets gets `501`. |
| `smtp-server` `max-connections` | `20` | Connections at once; the next gets `421`. |
| `smtp-server` `command-timeout` | `300` | Seconds for each command line and each chunk of data. |
| `smtp-server` `session-timeout` | `1800` | Seconds for a whole connection. |
| `smtp-server` `protocol` | `smtp` | `lmtp` for LMTP (RFC 2033): the gateway says `LHLO`, and after the data the listener answers once for each recipient, so a store that fails for one account is retried for that recipient only (see below). |
| `smtp-server` `starttls` | `false` | Offer STARTTLS (RFC 3207). The certificate is the `smtp-server@tls-cert-file` pair, else the one in `runtime/cert` for the name the gateway asks for (SNI), else for `smtp-server@hostname`, else `default` (the layouts of the HTTPS listener: `<domain>.crt` and `.key`, certbot's `<domain>/fullchain.pem` and `privkey.pem`, mkcert's; renewals picked up without a restart). **With no certificate the listener does not start**; asked for while it runs, the bind it had is kept, with no STARTTLS (see above). |
| `smtp-server` `require-tls` | `false` | Refuse `MAIL` before STARTTLS with `530 5.7.0`, so mail never crosses the link in the clear. Needs `starttls`. |
| `smtp-server@tls-cert-file`, `smtp-server@tls-key-file` | empty | The certificate (with its chain) and private key PEM files, absolute or under the runtime directory (`runtime://` works too); both or neither. Read again when they change. |
| `smtp-server` `chunking` | `true` | CHUNKING (RFC 3030): `BDAT n [LAST]`, the chunk taken as it is (no dot-stuffing). |
| `smtp-server` `dsn` | `false` | DSN (RFC 3461): `RET` and `ENVID` on `MAIL`, `NOTIFY` and `ORCPT` on `RCPT`, checked (`501` when they do not parse) and kept. See [DSN](#dsn). |
| `email-client` `mailbox-quota` | `10737418240` (10 GiB) | The bytes of mail an account keeps when its `EmailAccount.quotaBytes` is empty. See [Mailbox quota](#mailbox-quota). |

The accounts are made as usual (`create#EmailAccount` with `accountKindEnumId` `EakHosted` or `EakShared`, the BOSS
MailAccounts wizard). An account gets the listener's mail when it is hosted or shared, not removed, and has **no incoming
server** (no `storeHost` on its `EmailServer`): a shared account the sync feeds from an IMAP mailbox is left to the sync,
or it would get each message twice. Such an account takes its address from a mail administrator only: making one, giving
one another address, or making an account one (a hosted or shared kind, no incoming server) needs the
`EMAIL_ACCOUNT_HOSTED` permission (the `ADMIN` group has it), or authorization disabled (internal setup). Otherwise any
mail user could take the mail of an address no account has yet, `postmaster@` or a colleague's
(plans/archive/Security-Review.md SEC-MAIL-01). Its outgoing server, if it has one, is how its replies and automatic replies go out,
usually back through the gateway.

## DNS and the gateway

- **MX records point at the gateway**, never at mr-moqui: `example.com. MX 10 mx.example.com.` with `mx.example.com` the
  gateway's public address. SPF, DKIM (the gateway signs outbound mail) and DMARC records are the gateway's.
- The gateway relays the hosted domains to mr-moqui. Postfix, with mr-moqui on the same host:

  ```
  relay_domains = example.com
  transport_maps = hash:/etc/postfix/transport      # example.com  smtp:[127.0.0.1]:2525
  smtpd_recipient_restrictions = permit_mynetworks, reject_unauth_destination, reject_unverified_recipient
  ```

  `reject_unverified_recipient` asks mr-moqui (`RCPT TO`) before it accepts mail from the internet, so mail to an address
  no account has is refused at the edge and nothing bounces later (no backscatter). The listener answers `550 5.1.1` for
  such an address.
- **The gateway must remove** `Authentication-Results` fields with its own authserv-id that came from outside (RFC 8601
  section 5; the `remove` setting of Rspamd's `authentication-results` milter header), and the spam verdict fields that came
  from upstream. The listener trusts what the gateway writes and verifies nothing again.
- A remote gateway (a small VPS for a site with port 25 blocked or no fixed address) forwards over WireGuard or another
  private link: set `smtp-server@listen-host` to mr-moqui's address on that link and `smtp-server@allowed-addresses` to the gateway's.
  Over a link that is not private, turn on `starttls` and `require-tls` and have the gateway require TLS (below).

### LMTP

With SMTP, a message to two accounts gets one answer: when the store fails for one of them the listener answers `451` and
the gateway sends the message to both again (the account that has it sees the same Message-ID and does not store it
twice, but a message with no Message-ID would be). LMTP answers each recipient: `250` for an account that stored it (or
had it), `451` for one whose store failed, which the gateway retries for that recipient only, and `550 5.1.1` for an
account removed since `RCPT TO`. A whole-message answer (too large `552`, not mail `554`, no worker free `451`) is given
once for each recipient.

```
# conf: <smtp-server protocol="lmtp"/>
# main.cf
transport_maps = hash:/etc/postfix/transport        # example.com  lmtp:inet:127.0.0.1:2525
```

Postfix's `lmtp` client uses its own `lmtp_` parameters (`lmtp_tls_security_level` and so on). `reject_unverified_recipient`
works the same, through the transport.

### TLS between the gateway and mr-moqui

```
# conf: <smtp-server starttls="true" require-tls="true"/>, with smtp-server@tls-cert-file and smtp-server@tls-key-file, or
# moqui.example.com.crt and .key in runtime/cert

# main.cf, LMTP: the lmtp_ parameters only touch this link
lmtp_tls_security_level = secure
lmtp_tls_secure_cert_match = moqui.example.com
lmtp_tls_CAfile = /etc/postfix/moqui-ca.pem       # only for a certificate no public CA signed

# main.cf, SMTP: smtp_tls_security_level is also the level for the internet, so raise it for mr-moqui only
smtp_tls_policy_maps = hash:/etc/postfix/tls_policy
# /etc/postfix/tls_policy:   [10.8.0.2]:2525   secure match=moqui.example.com
```

`encrypt` instead of `secure` requires TLS without checking the certificate (a self-signed one with no CA file).
STARTTLS that cannot finish is never skipped silently: with `require-tls` the listener refuses mail until it is done,
and with no certificate it does not start. Bytes the gateway pipelines after `STARTTLS` (before the handshake) end the
session with `554`, and after the handshake the session starts over (`EHLO` or `LHLO` again, STARTTLS no longer offered).

## What happens to a message

At `RCPT TO` the address is looked up without regard to case: an account's address, then one of its `EmailIdentity`
addresses, then the same without the plus tag. An address two accounts claim at the same step goes to the account made
first (the lowest id), with a warning naming both, so an identity a user adds later cannot read another account's mail.

After `DATA` the message is stored once in each account it is for, however many of the account's addresses were
recipients:

1. Trace fields go on top: `Return-Path` (the envelope sender; any the message had is removed), a `Delivered-To` for each
   recipient address of the account, and `Received`. Only the gateway's `Authentication-Results` stay.
2. The `EmailMessage` is stored in the Inbox (Junk for the gateway's spam), unread, with its files as DbResource files
   under `dbresource://email/<account>/<message>/` and its place in a thread, in a transaction of its own. An app's
   `EmailMessage` ECA files it on the records by the account's filing policy (Mantle's `file#ReceivedEmail`: every party
   match for hosted and shared accounts; mail in Junk is not filed).
3. For Inbox mail: the email ECAs (`*.emecas.xml`), the account's rules (`run#EmailRules`), the snooze wake
   (`wake#SnoozedThreads`) and the automatic reply (`send#OutOfOfficeReplies`). Then the counts of the account's users.
   Each of these logs its own failure, and the message stays stored.

The listener answers `250` when every account has it. When a store fails (the database is down, the account has no Inbox
folder), a malware scanner is set and does not answer, or no request worker is free, it answers `451` and the gateway tries again later; an account that stored the
message the first time sees the same Message-ID and does not store it again. A message with no header fields is refused
with `554`. In LMTP each recipient gets its own answer ([LMTP](#lmtp)).

The `Received` field names the protocol (RFC 3848, RFC 6531): `ESMTP`, `ESMTPS` after STARTTLS, `LMTP`, `LMTPS`, and
`UTF8SMTP`, `UTF8LMTPS` and so on for `SMTPUTF8` mail.

### The malware scan

A gateway that filters viruses refuses such mail before the server sees it. Where there is none, or for external accounts,
set the server's own scanner ([Run-Deploy](../Run-Deploy.md#malware-scan)); it is off as shipped. Each file of a message, from the
listener, a sync or an import, is then scanned before the message is stored, a rule reads it or it is filed. The message
is never lost for it: a file the scan refuses is taken out, and a short text under its name with `.txt` after it says so
in its place. The files of a message attached to it are scanned too, up to five messages deep: with a bad file in it, or one
nested deeper, the attached message is taken out whole. The sender is told nothing.

While the scanner does not answer, no message is taken: the listener answers `451` and the gateway tries again, and a sync
or a poll stops at the message, leaves it on its server and starts with it the next time.

A file can also take the scanner longer than `timeout-seconds`, whoever sends it. When the scanner answers a ping just after,
the sync or the poll leaves that message for the next time and goes on with the others. In the third session that ends so,
the message is taken with the text in the file's place, as for a refused one; the file is never let in. An IMAP sync counts the
sessions on the folder (`EmailFolder.storeFailCount`, where the lowest such message is counted); a POP3 sync and
`poll#EmailServer` count in memory, so a restart, or another member of a cluster, begins again. The listener answers `451`
for such a file each time, and the gateway gives up as for any mail it cannot deliver.

The files of one message have a time limit together too: 3 minutes in a sync, at the listener and in an import, 2 in
`poll#EmailServer` (a fifth of the sync's lock and of the poll's transaction). A message past it is treated as one with such a
file, and in the third session the files not scanned by then have the text without a scan. Once half of the session (7.5
minutes, 5 in the poll) went by in scans, the messages with a file still to scan wait for the next session, not counted, and
the others are taken. `sync#EmailAccount` gives the messages left for the next session as `waitingCount`, apart from the
`skippedCount` of those that could not be read or stored.

A message taken with the text for a file that was not scanned stays on its POP3 server, though the server is set to delete
what is read: only there is the file. The sync does not read it again. `poll#EmailServer`, which keeps no list of what it read,
does delete it.

### Mailbox quota

An account keeps at most its `EmailAccount.quotaBytes` of mail, else the conf's `email-client` `mailbox-quota` (10 GiB):
the sum of its messages' `messageSize`, attachments included (the view `EmailAccountBytes`). Once it has that much, a
`RCPT TO` of its address is answered `452 4.2.2 Mailbox full`, which the sender takes as "try again later" (not an
error, so it never closes the connection), and the message goes to the other recipients. Mail already accepted, or
queued by an edge node, when the account filled up is held at delivery (a `451`, or the edge queue's retry) until it is
under. A warning names the account the first time it goes over; telling its owner is not done yet.

### DSN

With `dsn="true"` the listener advertises `DSN` and takes the parameters the gateway passes on from the sender: `RET`
(`FULL` or `HDRS`) and `ENVID` (xtext) on `MAIL`, `NOTIFY` (`NEVER`, or `SUCCESS`, `FAILURE`, `DELAY`) and `ORCPT`
(`rfc822;` and the xtext address) on `RCPT`. Bad syntax is `501`. A recipient with an `ORCPT` gets an
`Original-Recipient` field on its copy. The recipients whose `NOTIFY` has `SUCCESS` and whose account stored the message
get one "delivered" report (`multipart/report`, RFC 3464, with the message's header) to the envelope sender, from the
null reverse path, through the outgoing server of the first such account (usually the gateway); an account with no
outgoing server, or a send that fails, is logged and the mail stays delivered. The report goes only when the sender is
authenticated, so it is never backscatter to an address someone else wrote: `smtp-server@authserv-id` is set (in internet mode
it always is) and the kept `Authentication-Results` show `spf=pass`, or `dmarc=pass` with its `header.from` aligned
with the envelope sender's domain (the same domain, or one a subdomain of the other). Otherwise it is logged and not
sent. The gateway's resend after a `451` tells
nothing again. Failures need no DSN from mr-moqui: it refuses at the time and the gateway reports them. With `dsn` off
the gateway handles `NOTIFY=SUCCESS` itself (Postfix sends a "relayed" notice).

Each session is logged when it ends (the client and its EHLO name, the messages, recipients accepted and refused, how it
ended), and each message with its sender, recipients, size, the accounts and message ids it was stored as, the spam
verdict and the authentication results in short (`spf=pass dkim=pass dmarc=pass`). Message bodies are never logged.

## The edge node as the gateway

A local server behind a firewall gets its mail through its edge node ([Run-Deploy](../Run-Deploy.md#a-local-server-with-an-edge-node),
[plan](../../plans/archive/Edge-Node.md) §5.4). The local node then runs no listener of its own for the internet: the edge node
takes the mail and queues each message for it over the link, and the local node delivers it as this listener would.
`RCPT TO` is answered on the edge node from the local node's accounts, replicated to it, so an unknown address is refused
while the local node is away too. The edge node's offer, its Hello at each new link and the wizard's mail check say
whether it takes mail as its listener runs now, so turning the listener on or off there reaches the local node without
a restart (a link already up is told within a Ping, 15 s).

- **The MTA in moqui** (E5b, the default on an edge node: `moqui_conf__mail_delivery__mta=moqui` in
  [`conf/edge/MoquiEdgeConf.xml`](../../runtime/conf/edge/MoquiEdgeConf.xml)). The edge node takes port 25 itself and
  delivers to each domain's MX. An empty `mail-delivery@mta` keeps E5a's relay to Postfix, so an older edge node is not
  switched by an upgrade.
- **Postfix and Rspamd beside the edge node** (E5a). The gateway above runs on the edge node's host and hands mail to
  the edge node's listener by LMTP on loopback (`moqui_conf__mail_delivery__mta=postfix`, `protocol="lmtp"`). Postfix signs the local
  node's mail out with DKIM through Rspamd and delivers it ([below](#postfix-and-rspamd-beside-the-edge-node)).

The local node's System › Edge Node wizard sets the mail side up: the `edge:` server for `SYSTEM` and the chosen
accounts, and the DNS records (MX, SPF, the DKIM key and DMARC), each checked live. Discover leaves the system's mail
off when `SYSTEM` has a server of its own. Apply keeps the host or server each mail row had (`edgePriorSmtpHost`,
`edgePriorServerId`), and unpairing puts it back. Test checks mail in (the edge node takes mail for a hosted
account's address) and mail out (the servers are on `edge:`, and the edge node can send: its DKIM key, or its Postfix
relay answering).

### Mail in

The SMTP listener runs in internet mode (`moqui_conf__smtp_server__internet=true`): set `moqui_conf__smtp_server__enabled=true`, `moqui_conf__smtp_server__listen_port=25`, `moqui_conf__smtp_server__listen_host=0.0.0.0`
(or `::`) and `smtp-server@hostname` (the MX name, also the authserv-id of its `Authentication-Results`) in the edge node's
`.env`. It offers STARTTLS with the web certificate, limits each address (`max-connections-per-ip`,
`connections-per-minute`), leaves the addresses of one network (an IPv4 /24, an IPv6 /48) at most a quarter of
`max-connections` together (or `max-connections-per-ip`, when that is more; clients named in `allowed-addresses` have no
such share), closes a connection that has no accepted recipient within 60 seconds of its opening or of its last message,
checks SPF, DKIM, DMARC and ARC after the data, removes any `Authentication-Results`
claiming its name, refuses a DMARC failure whose policy is reject (550) and files a quarantine one in Junk. A message
whose author is not one domain (two `From` fields, no `From` address, or `From` addresses of two domains), which DMARC
cannot judge, is refused (550 5.7.1, RFC 7489 section 6.6.1). So is a message whose header block cannot be read, one
with a line that is neither a field nor the continuation of one.

- **Hourly limits.** `smtp-server` `internet-messages-per-hour` (1000) and `internet-bytes-per-hour` (1073741824, 1 GiB)
  limit the messages of an hour from one client address (IPv6 by its /64), over all its connections, each message
  whose data was read, whether it was stored or refused; and the messages stored in an hour from one envelope sender
  (in any case), over all addresses, whichever is reached first. A `MAIL` that would go past one,
  its `SIZE` counted toward the bytes, is answered `451 4.7.1` and the peer tries again later. Mail counts as its
  sender's only when SPF passed for it; other mail that names the sender counts by the network it comes from, with the
  same limits, and past them is answered `451 4.7.1` after its data. A message counts once,
  whatever its recipients; a bounce (the null reverse path) counts only against its client address.

- **Spam.** With `smtp-server@rspamd-url` (Rspamd's HTTP API, `http://127.0.0.1:11333`) Rspamd's verdict sets `X-Spam-Flag`
  and `X-Spam-Status` (any that came are removed); without it there is no spam check. Both fail open: Rspamd not
  reached, or a check that fails, is logged and the mail taken (as not spam); checks that do not finish in 45 seconds
  answer 451, and so does a check not made since a limit of this server's was reached (`resource-facade@outbound-max-connections`
  and those beside it). The names Rspamd is given are the client's, whole, in UTF-8, without control characters.
- **DMARC** is RFC 9989's (`t=y` lowers the policy; there is no `pct`), and a passing ARC chain sealed by one of
  `smtp-server@arc-trusted-sealers` (a forwarder or list you trust) overrides a reject or quarantine when that sealer's
  `ARC-Authentication-Results` records `dmarc=pass` for the From domain (the stored `dmarc=fail` then says it was
  overridden); with none named there is no ARC exception. A DMARC result of `temperror` (a DNS error) is answered 451 when the domain's
  record could not be read or its policy is reject or quarantine (a `p=none` domain's mail is taken), and so is any
  message while the node has no resolver: an instance in internet mode with no DNS defers all mail unless
  `mail-delivery@dns-offline` is `true`.
- **Recipients.** `RCPT TO` is answered from the local node's accounts, replicated to the edge node
  (`mailRecipients`), and each message is queued for the local node, which delivers it as its own listener would,
  trusting the edge node's `Authentication-Results`.
- **An edge cluster** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.6, E18). Every member listens, with an MX record each
  (or one name with an address per member). The copies of the accounts are shared rows; each member builds its
  recipients from them, again when a batch is applied on any member (the one that applied it tells the others on the
  cluster topic `edge-state`). A message taken by any member is one queue item, delivered once to the local node; with
  one member stopped, the others take the mail, and mail out goes on, as any member claims a delivery row.
- **Behind a front node** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.7, E19; [Run-Deploy, Full
  stack](../Run-Deploy.md#full-stack)). The MX points at the front, whose port 25 is an `EdgePort` row of kind `smtp`
  (System › Edge Clients › Ports on the front, to the edge cluster's pairing; only a front node takes the kind, and it
  binds on `edge@smtp-tunnel-host`, every address when empty, at most 128 connections at once). Each connection goes
  down a live member's front link, by the sender's address, with a PROXY v2 header naming the sender; the member's own
  listener serves it as its mail edge and takes the sender's address from that header only because it came over its
  own link, so `smtp-server@allowed-addresses`, the per-address limits and SPF see the sender, not the front. The front relays the
  bytes: it reads none of the mail when the sender uses STARTTLS, but a sender that does not sends it in clear past
  the front, and a compromised front could strip the STARTTLS offer; MTA-STS for the domains makes senders that honor
  it require TLS with a valid certificate. STARTTLS ends on the member, which picks its certificate by the server name
  or `smtp-server@hostname`, so the MX name's certificate goes on every member. Set `edge@mx-host` on the members to
  the front's name and `edge@mail-addresses` on each member to its own addresses (`edge@public-addresses` stays the
  front's, which the host names' A and AAAA records name): the offer then gives the local node's wizard the front's
  name as the MX and every live member's mail addresses (each writes its own on its `ClusterMember` row) as the
  sender addresses, and the wizard checks and suggests an SPF record with an `ip4:` or `ip6:` for each of them, since
  `v=spf1 mx` would name the front, which sends nothing. The listener must run to take them (`smtp-server@enabled`); its own port 25 may stay open for a second
  MX record, or listen on loopback, and a PROXY header sent there is not read. Mail out leaves from each member's own
  address, so reverse DNS, SPF and `smtp-server@hostname` are each member's, not the front's. A local cluster behind a front
  alone ([Run-Deploy, A front node](../Run-Deploy.md#a-front-node)) can take its mail the same way, its members'
  listener in internet mode; that path has no test yet.

### Mail out

On the local node, give `SYSTEM` and the accounts an `EmailServer` with `smtpHost` `edge:`. A send is queued for the
edge node, which DKIM-signs it (`mail-delivery/dkim@key`, generated the first time and kept with the other secrets; selector `mail-delivery/dkim@selector`,
default `moqui`; for `mail-delivery/dkim@domains`, else the hosted accounts' domains) and delivers it to each recipient domain's
MX: STARTTLS when offered, MTA-STS honored (with `mode: enforce`, only the policy's MX hosts, with a valid
certificate), a 4xx tried again from 5 minutes (`mail-delivery@retry-seconds`) doubling to 4 hours, for
`mail-delivery@days` (5).

- **Required TLS.** STARTTLS is opportunistic: an MX that does not offer it, or whose handshake fails, gets the
  message in clear text, and its certificate is not checked, unless the domain publishes an MTA-STS `enforce` policy.
  `mail-delivery@mx-require-tls` names recipient domains (comma-separated, `*` for every one) that get mail only over
  STARTTLS with a certificate valid for the MX host: without it the try waits as for a 4xx, and the message bounces
  after `mail-delivery@days`. Empty by default.

- **Bounces.** Set `mail-delivery@bounce-domain` (as `bounces.example.com`, with its MX at the edge node) and each message
  goes from `bounce+<item>.<tag>@` that domain (the tag a keyed MAC of the item and the recipient domain), so a
  remote server's later bounce names the message. A later bounce counts only for a `Final-Recipient` or
  `Original-Recipient` the edge node recorded for that address (with the MTA in moqui, the recipient domain's; through
  the relay, every recipient of the message), each marked failed on the message's delivery rows: while some recipients
  have not failed the message stays Sent with the failed named in its `sendError` (each address with its status code,
  nothing of the report's own text), and once every recorded recipient has failed it is `ES_BOUNCED`. A refusal at the
  time of sending still marks it bounced (`ES_BOUNCED` for a template's message, the Outbox for a client's). The tag's
  key is derived from the session cookie key: rotating that key makes the addresses of mail already sent untagged, so
  their later bounces are refused. This replaces an app's own bounce address (`send#EmailTemplate`'s
  `bounceAddress`).
- **Reports an app reads.** Without the edge's bounce domain, an app may send with a bounce address of its own per
  message (`send#EmailTemplate`'s `bounceAddress`, as `bounces+<key>@` a domain) to a hosted account (`bounces@` it,
  found by the plus tag), and read what comes back with `org.moqui.mail.EmailServices.read#DeliveryReport`: a delivery
  status notification (RFC 3464) or an abuse report (ARF, RFC 5965) of the stored message, from its report part and
  returned message, with the address it came to. Mantle's bounce intake does so.
- **Failures.** A message no recipient got (refused at the MX, by a later bounce, or after `mail-delivery@days`) goes
  back to a mail client's Outbox with the replies as its send error, as does one the local node could not hand to the
  edge node within the queue's retention period; one some recipients got stays Sent, with the refused named in its
  send error. Mail for an `edge:` server while the local node is not paired is not queued, but fails as retryable and
  stays in the Outbox.
- **Local recipients.** Mail to the local node's own accounts is queued back to it by the edge node, signed and with an
  `Authentication-Results`, not sent round through port 25.

### DNS to publish

For each mail domain: MX at the edge node's name (behind a front node, the front's, `edge@mx-host`); SPF
(`v=spf1 a:edge.example.com -all`, or its addresses; behind a front node an `ip4:` or `ip6:` for each edge member's
`edge@mail-addresses`); the DKIM
key at `<selector>._domainkey.<domain>`, `moqui` until the key is rolled (the selector and TXT value are
`org.moqui.mail.EmailServices.get#DkimRecord`'s `selector` and `record`, run on the edge node; `roll#DkimKey` rolls it
under a second selector, Run-Deploy's key rotation; it is longer than 255 characters, so enter it as several quoted strings of at most 255 each, which DNS
joins); DMARC at `_dmarc.<domain>` (`v=DMARC1; p=quarantine; rua=mailto:...` to start); the bounce domain's MX at the
edge node too. Reverse DNS: the edge node's address must resolve to its `smtp-server@hostname`, and that name back to the
address (set it at the cloud provider). MTA-STS for the domains themselves (`_mta-sts` and
`https://mta-sts.<domain>/.well-known/mta-sts.txt`) is optional. DANE is not checked yet.

### Postfix and Rspamd beside the edge node

They do the internet side instead, with the gateway's rules above. In the edge node's `.env`: `moqui_conf__mail_delivery__mta=postfix`,
`moqui_conf__smtp_server__internet=false`, `moqui_conf__smtp_server__enabled=true`, `moqui_conf__smtp_server__listen_port=10024` and `moqui_conf__smtp_server__allowed_addresses=127.0.0.1,::1`, and `protocol="lmtp"` on
the `smtp-server` in the runtime's conf. Postfix hands mail for the local node's domains to that LMTP listener; set
`smtp-server@authserv-id` on the local node to Rspamd's authserv-id, so only its `Authentication-Results` are kept. Mail out is
relayed to Postfix on `mail-delivery@relay-port` (10025), and Postfix signs it with DKIM through Rspamd and delivers it;
while Postfix is not reached the message waits in the queue.

```
# /etc/postfix/main.cf (the listener answers RCPT TO itself, so no reject_unverified_recipient)
mynetworks = 127.0.0.0/8 [::1]/128
relay_domains = example.com, bounces.example.com
transport_maps = hash:/etc/postfix/transport    # example.com and bounces.example.com  lmtp:inet:127.0.0.1:10024
smtpd_recipient_restrictions = permit_mynetworks, reject_unauth_destination
smtpd_milters = inet:127.0.0.1:11332            # Rspamd: SPF, DKIM, DMARC and spam in; DKIM signing out
non_smtpd_milters = inet:127.0.0.1:11332
milter_default_action = accept
# /etc/postfix/master.cf: the relay port the edge node sends to, for this host only
127.0.0.1:10025 inet n - n - - smtpd
  -o mynetworks=127.0.0.0/8
  -o smtpd_client_restrictions=permit_mynetworks,reject
  -o smtpd_recipient_restrictions=permit_mynetworks,reject
# /etc/rspamd/local.d/dkim_signing.conf: sign mail from this host for the domains
selector = "moqui";
path = "/var/lib/rspamd/dkim/$domain.$selector.key";
sign_local = true;
# /etc/rspamd/local.d/milter_headers.conf: Authentication-Results with the edge node's authserv-id
use = ["authentication-results", "x-spam-status"];
```

### On an all-in-one node

On an all-in-one node ([Run-Deploy](../Run-Deploy.md#an-all-in-one-node), a full server that is also the edge node,
[`conf/all-in-one/MoquiAllInOneConf.xml`](../../runtime/conf/all-in-one/MoquiAllInOneConf.xml)) the listener answers
`RCPT TO` from the server's own accounts first, then the local node's replicated ones, and a message with recipients
on both sides is delivered once to each. An address both sides hold gets 451, logged.

### Several local nodes on one edge node

With several local nodes on one edge node ([Run-Deploy](../Run-Deploy.md#several-local-nodes-on-one-edge-node),
[`conf/multi-domain/`](../../runtime/conf/multi-domain/README.md)) each has its own mail domains, and the MX of each
is the edge node. `RCPT TO` goes to the local node whose replicated accounts have the address, the most specific match
first (`joe+x@` over `joe@`); a domain may be split between local nodes by address. An address two local nodes both
have gets 451, logged, until one lets it go, and a replicated account that claims an address another local node holds
is kept as a replica conflict (System › Edge Clients › Domains). Mail out is DKIM-signed with the edge node's one key,
published in each domain, and only for the sending node's own domains. Delivery gives each local node with mail due an
even share of the sessions, and the queue's size cap holds for each local node alone.

## External accounts: the sync window

An external account's sync (`EmailClientServices.sync#EmailAccount`, `crates/moqui-mail/src/sync.rs`) brings only the
mail of its sync window, `EmailAccount.syncWindowDays` (empty or 0 for all mail; a sign-in's new account has 365,
[Mail-OAuth](Mail-OAuth.md)), at most `email-client@sync-batch` messages a session, newest first.

- **IMAP**: the server's dates, `SEARCH SINCE` the window's first day on a folder's first sync and on its new UIDs after.
- **POP3** has no search and no server-side date, so the sync reads each new message's header (`TOP n 0`; a message
  already synced, by its UIDL, is not read again), newest first, after its size (`LIST n`: one over
  `email-client@max-message-size` is skipped and counted with no TOP). A message's arrival is the date of its topmost
  `Received:` field, the receiving server's (the counterpart of IMAP's INTERNALDATE), else its `Date:`, the sender's; a
  message with neither, or whose dates do not parse, is taken as inside the window. A message that arrived before the
  window is skipped, not an end: a message dated long ago does not hide the mail below it. Ten such messages in a row
  end the scan, as arrival times are in order but for a few out of place (a relay's clock, a message delivered again),
  so a session reads at most ten headers past the window's mail. One whose only date is its sender's is not one of the
  ten: 200 in a row with those end the scan too, so a server that writes no `Received:` costs a session at most that. A skipped message stays new and is read again at the
  next sync. A server that answers `TOP` with `-ERR` (TOP is optional in RFC 1939) gets no window: its new mail is
  fetched whatever its age, with a warning. A connection that fails during the scan fails the sync, as any POP3 error
  does.

## What it does not do

No `AUTH` (the allow-list is the gateway's identity), no client certificates, no relaying: it takes mail only for its own
accounts and only from the gateway. No `ETRN`, no `BINARYMIME`, and no failure or delay DSNs of its own. Out of internet mode no SPF,
DKIM or DMARC checks, no spam filter of its own, no queue: those are the gateway's. A `postmaster` mailbox is an account like any
other (the gateway answers for its own). `VRFY` answers `252`.
