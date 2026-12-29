# A local cluster

Several members share one external database, for more capacity or a member that can fail. Any member serves any
request: sessions are rows in the shared database. In front of them is a load balancer of your own, or an edge node,
which pools the members of a pairing and balances over them. Requirements, what is shared and what is not:
[Run-Deploy](../../../docs/Run-Deploy.md#cluster); with an edge node:
[Run-Deploy](../../../docs/Run-Deploy.md#a-local-cluster-with-an-edge-node).

```
        behind your own load balancer                 with an edge node
                   clients                    visitors, mail servers, providers
                      | https                             |  443, 25, ...
               load balancer                  edge node      ../edge/MoquiEdgeConf.xml
           +----------+----------+                ^  each member dials 443 and keeps its own link
       member 1   member 2   member 3         member 1   member 2   member 3     MoquiPooledConf.xml
           +----------+----------+                +----------+----------+
              shared Postgres                        shared Postgres
```

| Node | Conf | Package and runtime |
|---|---|---|
| Each member, behind your own load balancer | `MoquiLocalConf.xml` | Enterprise (`--enterprise`), the same runtime on each |
| Each member, with an edge node | `MoquiPooledConf.xml` | Enterprise (`--enterprise`), the same runtime on each |
| The edge node | [`../edge/MoquiEdgeConf.xml`](../edge/README.md) | Maximal (or Enterprise with an external database) |

## `.env`

- **Every member, the same**: the transactional datasource's `host`, `port`, `database`, `user`
  and `password` (`moqui_conf__entity_facade__datasource__TRANSACTIONAL__host` and the rest). Behind your own load balancer: `webapp-list/webapp[webroot]@trusted-proxies`,
  `webapp-list/webapp[webroot]@client-ip-header`. With an edge node: what pairing writes on the first member, `edge/node@url`,
  `edge/node@pin`, `edge/node@id` and `edge/node@pairing` (its key, `edge/node@key`, is a secret in the shared database).
- **Each member, its own**: `moqui_conf__cluster_member__base_url=https://<this member's private address>:8444`. Leave it empty with
  `cluster-member@transport="notify"`: the others use the address when one is set, and not Postgres NOTIFY. Never copy
  `runtime/db`: each member keeps its own instance id and edge member key there.
- **Not in `.env`: the secrets the first member makes**, which every member needs the same: `webapp-list/webapp[webroot]/session-config@cookie-key`,
  `cluster-member@tls-cert`, `cluster-member@tls-key`, `moqui_conf__entity_facade__crypt_pass`, and for git hosting `ssh-server@host-key` and
  `git-server@lfs-token-key`: a client's SSH connections and LFS requests reach any member, and another one after a
  failover (a member whose SSH host key differs warns at startup). They are in the first member's `runtime/db/seal.json` and,
  sealed, in the shared database. Another member gets them by starting from the first one's recovery bundle.

With an edge node, `MoquiPooledConf.xml` keeps each member's SSH server on `127.0.0.1` (on every address by default):
SSH from the edge node comes down a member's link and is served in process. Behind your own load balancer the members'
SSH is on every address, for a load balancer that forwards 2222; firewall it otherwise.

## Commands

```sh
./moq archive --enterprise --no-data --conf conf/local-cluster/MoquiLocalConf.xml    # or MoquiPooledConf.xml
```

1. Start the first member. It waits sealed for `moqui operator init --method ...`, which makes its secrets and prints the
   recovery shares once: keep them for step 3 ([Run-Deploy, Sealed start](../../../docs/Run-Deploy.md#sealed-start)). Once it
   serves, write its recovery bundle: `moqui operator export-seal FILE`.
2. With an edge node: on the edge node, System › Edge Clients › Clients, make a pairing code; on the first member,
   System › Edge Node, pair and run the wizard.
3. On each other member: copy that `.env` and add its own `cluster-member@base-url`; restore the bundle with
   `moqui operator init --from FILE`; start it and `moqui operator unseal --recovery` with the first one's recovery shares, then
   `moqui operator rekey --method ...` for a way of its own to unseal. With an edge node each member links once its cluster
   lists it as live.
4. Open 8444 between the members only. Behind your own load balancer, open 8080 to it only: `MoquiLocalConf.xml` turns
   the plain HTTP listener on for it (off by default; with HTTPS from the load balancer to 8443, turn it off in `.env`).
5. Check: `SELECT instance_id, cluster_base_url, heartbeat FROM cluster_member;` on the shared database. With an edge
   node, Edge Clients › Clients there lists each member, and System › Edge Node on a member lists its cluster.
