# A front node before a local cluster

A front node balances a local cluster and protects it, with none of an edge node's comms: web access by host name,
load balancing with sticky sessions and health, web protection, TLS and certificates, and TCP ports. The cluster's
members pair with it and dial it, so they need no load balancer of your own and no open port. The cluster keeps its
own mail, chat, calls and phones, or has none. The same front node before an edge cluster is the full stack
([../full-stack/README.md](../full-stack/README.md)). Steps and limits:
[Run-Deploy](../../../docs/Run-Deploy.md#a-front-node).

```
 visitors (and mail servers, with an smtp port)
    |  443 (25, 5222/5223, an SSH port)
 front node   front.example.com   MoquiFrontConf.xml    pairings, host names, ports, certificates; no data
    ^  each member dials 443 and keeps its own link open
 member 1   member 2   member 3                         MoquiLocalConf.xml; 8444 between members only
    +----------+----------+
       shared Postgres                                   the apps and the data
 calls and phones: each member's own address, never through the front
```

| Node | Conf | Package and runtime |
|---|---|---|
| Front node | `MoquiFrontConf.xml` | Maximal (embedded Postgres is enough), or Enterprise with an external database; base components only |
| Each member of the local cluster | `MoquiLocalConf.xml` | Enterprise (`--enterprise`), the same runtime on each, with its apps |
| One local node, not a cluster | [`../edge/MoquiLocalConf.xml`](../edge/README.md) or any production conf: pairing with a front writes `front_node_*` | Maximal or Enterprise |

## `.env`

- **Front node**: `webapp-list/webapp[webroot]@http-host` (its own name, where nodes pair), `edge@public-addresses` (its public addresses).
  A WebPKI certificate in `cert/` for its own name and each terminate host, or
  System › Certificates with ACME. Ports: `edge@ssh-tunnel-port`, `edge@xmpp-port` and `edge@xmpp-tls-port` when used.
  The secrets it makes, `edge@link-key` (the key the nodes behind it pin) among them, are not in `.env`: keep its recovery
  bundle (`moqui operator export-seal FILE`) with the backups of its database.
- **Every member, the same**: the transactional datasource's `host`, `port`, `database`, `user`
  and `password` (`moqui_conf__entity_facade__datasource__TRANSACTIONAL__host` and the rest), and what pairing writes on the first member: `edge/front-node@url`,
  `edge/front-node@pin` and `edge/front-node@id`. A certificate in `cert/` for each passthrough name.
- **Not in `.env`: the secrets the first member makes** (`webapp-list/webapp[webroot]/session-config@cookie-key`, `cluster-member@tls-cert`,
  `cluster-member@tls-key`, `moqui_conf__entity_facade__crypt_pass`) and the pairing's key, `edge/front-node@key`. Another member
  has them by starting from the first one's recovery bundle on the shared database.
- **Each member, its own**: `moqui_conf__cluster_member__base_url=https://<this member's private address>:8444`. Never copy `runtime/db`:
  each member keeps its own instance id, member key and the front's member list there.

The members' conf keeps the SSH server on `127.0.0.1` (on every address by default): SSH from the front comes down a
member's link and is served in process, so a member opens no inbound port for it.

## DNS

The front's own name, and each of the cluster's host names, with an A (and AAAA) record at the front's addresses. With
port 25 on the front for the cluster's mail: an MX record at the front's name, SPF for wherever the cluster's mail
out leaves from, and the MX name's certificate on every member, where STARTTLS ends. Before an edge cluster (the
[full stack](../full-stack/README.md)) the wizard checks these: the edge members' `edge@mx-host` names the front, and
their `edge@mail-addresses` are the addresses SPF lists. With XMPP through the front: the
XMPP SRV records (`_xmpp-client._tcp`, `_xmpps-client._tcp`) at the front's name and ports. Calls and phones need records at the
members' own addresses (TURN, SIP SRV), not the front's.

## Commands

```sh
./moq archive --release --no-data --conf conf/front/MoquiFrontConf.xml          # the front node: Maximal
./moq archive --enterprise --no-data --conf conf/front/MoquiLocalConf.xml       # the members
```

1. Start the front node and make its seal, which makes its secrets: it waits sealed for `moqui operator init --method ...`
   ([Run-Deploy, Sealed start](../../../docs/Run-Deploy.md#sealed-start)). Give it a certificate for its own name.
2. Start the first member and make its seal in the same way. Keep the recovery shares that `init` prints once, and write the
   recovery bundle once it serves: the other members need both.
3. On the front, System › Edge Clients › Clients, make a pairing code; on the first member, System › Edge Node, pair
   with the front's address (the Pair screen shows its role, front) and run the wizard: host names, and XMPP if used.
4. Copy the first member's whole `.env` to each other member, add its own `cluster-member@base-url`, and start it from the first
   one's recovery bundle (as in [`../local-cluster/`](../local-cluster/README.md)). Each links
   once its cluster lists it as live.
5. For mail in through the front: on the front, System › Edge Clients › Ports, add port 25 of kind SMTP for the
   cluster's pairing, and run the SMTP listener on every member in internet mode. The front passes it as it does to an
   edge cluster's members, but this path to a local cluster has no test yet: check a message end to end before
   relying on it.
6. Check Edge Clients › Clients on the front: each member linked and live; Domains: the host names. On a member,
   System › Edge Node shows the front's link and its cluster.
