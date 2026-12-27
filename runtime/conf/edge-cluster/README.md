# An edge cluster

Several edge nodes on one external database, for an edge node that can fail or more capacity at the edge. Each local
node pairs once, with any member, then links to every live member at its own address and takes work from each; the
queue, the pairings and the host names are rows the members share. A clustered all-in-one server is the same, with
`../all-in-one/MoquiAllInOneConf.xml` and an external database on each member. Steps and limits:
[Run-Deploy](../../../docs/Run-Deploy.md#an-edge-cluster).

```
 visitors, mail servers, chat and phone providers
    |  443, 25, 3478, 10000 (UDP), 5060/5061, 5222/5223, tunnel ports       an A, MX and SRV record for each member
 edge 1   edge1.example.com   edge 2   edge2.example.com      MoquiEdgeConf.xml; 8444 between members only
    +-------------+-------------+
          shared Postgres                                     the queue, pairings, host names, copies
    ^  each local node dials every member and keeps a link to each
 local node, or each member of a local cluster                ../edge/MoquiLocalConf.xml or ../local-cluster/MoquiPooledConf.xml
```

| Node | Conf | Package and runtime |
|---|---|---|
| Each edge member | `MoquiEdgeConf.xml` | Maximal with an external database, or Enterprise; base components and mr-pass (`./moq component-get edge`), the same on each |
| A local node | [`../edge/MoquiLocalConf.xml`](../edge/README.md): nothing differs, it learns the members from its links | Maximal or Enterprise, with its apps |
| Each member of a local cluster | [`../local-cluster/MoquiPooledConf.xml`](../local-cluster/README.md) | Enterprise (`--enterprise`) |

## `.env`

- **Every edge member, the same** (the first member's, copied before each other one's first start):
  the transactional datasource's `host`, `port`, `database`, `user`
  and `password` (`moqui_conf__entity_facade__datasource__TRANSACTIONAL__host` and the rest); `webapp-list/webapp[webroot]@http-host`, `edge@public-addresses` (every member's addresses), `mail-delivery@bounce-domain`,
  `moqui_conf__smtp_server__enabled=true` (the conf writes port 25), `smtp-server@listen-host`, `moqui_conf__sip_server__enabled=true`,
  `sip-server@port`, `sip-server@tls-port`, `sip-server@host`, `sip-server/registrar@enabled`,
  `edge@xmpp-port`, `edge@xmpp-tls-port`, `edge@xmpp-host`, `edge@ssh-tunnel-port`, `pass@backend-web-url`. A WebPKI
  certificate in `cert/` for the names local nodes pair at; the links present the pinned link key, not it.
- **Not in `.env`: the secrets the first start makes**, which every member needs the same: `webapp-list/webapp[webroot]/session-config@cookie-key`,
  `cluster-member@tls-cert`, `cluster-member@tls-key`, `moqui_conf__entity_facade__crypt_pass`, `edge@link-key` (the one link key
  local nodes pin), `media-server/turn-server@auth-secret`, `acme@account-key` and, once made, `mail-delivery/dkim@key`. Another member
  gets them by starting from the first one's recovery bundle ([Run-Deploy, Cluster](../../../docs/Run-Deploy.md#cluster), Steps).
- **Each edge member, its own**: `moqui_conf__cluster_member__base_url=https://<private address>:8444`, `moqui_conf__edge__link_url=https://<its own
  public name>`, `smtp-server@hostname` (its MX name), `media-server@public-address`, `media-server/turn-server@public-host`, `sip-server@public-address`. Never
  copy `runtime/db`: each member keeps its own instance id there.
- **A local node**: as with one edge node. Pairing writes `edge/node@url`, `edge/node@pin`, `edge/node@id` and
  `edge/node@pairing`, and keeps `edge/node@key` as a secret in the database; the list of edge members is kept in `runtime/db/edge_members`.

## DNS

With no front node before the cluster, for each member: an A (and AAAA) record under each public name a local node
uses (the cluster's `webapp-list/webapp[webroot]@http-host` and each host name), an A record for its own `edge@link-url` name, an MX record
for each mail domain (the same preference on each) with reverse DNS naming its `smtp-server@hostname`, and SRV records for
SIP (`_sip._udp`, `_sip._tcp`, `_sips._tcp`) and XMPP (`_xmpp-client._tcp`, `_xmpps-client._tcp`).

## Commands

```sh
./moq component-get edge
./moq archive --release --no-data --conf conf/edge-cluster/MoquiEdgeConf.xml   # Maximal; or --enterprise
```

1. Start the first member with the shared database settings in `.env`. It waits sealed for `moqui operator init --method ...`,
   which makes its secrets and prints the recovery shares once: keep them, each other member needs them
   ([Run-Deploy, Sealed start](../../../docs/Run-Deploy.md#sealed-start)). Once it serves, write its recovery bundle:
   `moqui operator export-seal FILE`.
2. Copy that `.env` to each other member, add its own lines, set `edge@link-url` on the first one too, and start
   them from the bundle, as in [Run-Deploy, Cluster](../../../docs/Run-Deploy.md#cluster), Steps. Open 8444 between the members only.
3. Check System › Edge Clients › Edge cluster on any member: every member live, each with its link address.
4. Pair each local node as with one edge node (System › Edge Clients › Clients for the code, System › Edge Node on the
   local node). Its System › Edge Node then lists a link to each edge member, and which one carries its work up.
