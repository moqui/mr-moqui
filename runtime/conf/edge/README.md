# A local node with an edge node

A server in the office or at home holds the data and dials a small cloud instance, the edge node, which gives it a
public presence: web access, SSH, mail, chat webhooks, mr-pass's sites, calls with TURN, SIP trunks and outside phones,
and XMPP clients. The local node needs no open port, port forward or fixed address. The desktop and mobile apps are
clients of the local node. Steps and limits: [Run-Deploy](../../../docs/Run-Deploy.md#a-local-server-with-an-edge-node).

```
 visitors, mail servers, chat and phone providers
    |  443, 25, 3478, 10000 (UDP), 5060/5061, 5222/5223, edge@ssh-tunnel-port
 edge node      edge.example.com    MoquiEdgeConf.xml    base components and mr-pass; the link's queue and copies
    ^  the local node dials 443 and keeps one link open
 local node     office or home      MoquiLocalConf.xml   the apps and the data
```

| Node | Conf | Package and runtime |
|---|---|---|
| Edge node | `MoquiEdgeConf.xml` | Maximal (or Enterprise with an external database); base components and mr-pass (`./moq component-get edge`) |
| Local node | `MoquiLocalConf.xml` (any production conf works) | Maximal or Enterprise, with its apps |

## `.env`

- **Edge node**: `webapp-list/webapp[webroot]@http-host`, `edge@public-addresses`; for mail `moqui_conf__smtp_server__enabled=true` (the conf writes
  port 25), `smtp-server@listen-host`, `smtp-server@hostname`, `mail-delivery@bounce-domain`; for calls `media-server@public-address`
  (the conf turns call media and TURN on); for phones `moqui_conf__sip_server__enabled=true`, `sip-server@port`, `sip-server@tls-port`,
  `sip-server@host`, `sip-server@public-address`, `sip-server/registrar@enabled`; for XMPP `edge@xmpp-port`, `edge@xmpp-tls-port`; for SSH
  `edge@ssh-tunnel-port`; for PASS `pass@backend-web-url`. Not in `.env`: `edge@link-key`, generated at the first
  start, and `mail-delivery/dkim@key`, on first use, are secrets in the database, so keep the recovery bundle (`moqui operator
  export-seal FILE`) with its backup. A WebPKI certificate goes in `cert/`.
- **Local node**: `webapp-list/webapp[webroot]@http-host`, and a certificate in `cert/` for each passthrough name; for XMPP
  `moqui_conf__xmpp_server__enabled=true` and `xmpp-server@domain` (the conf keeps its own client ports closed); SSH is
  on by default (`ssh-server@enabled`), which the SSH tunnel needs, and the conf keeps it on `127.0.0.1`, since the
  tunnel is served in process and the node opens no inbound port. Pairing writes
  `edge/node@url`, `edge/node@pin`, `edge/node@id` and `edge/node@pairing` (copy this `.env` to each member of a local
  cluster, which then links too), and keeps `edge/node@key` as a secret in the database; the wizard writes the rest.

Each conf's comments say what each setting does.

## Commands

```sh
# the edge node, from a checkout with only the edge set's components
./moq component-get edge
./moq run-production --release -c conf/edge/MoquiEdgeConf.xml
./moq archive --release --no-data --conf conf/edge/MoquiEdgeConf.xml   # or an archive for the host

# the local node
./moq run-production --release -c conf/edge/MoquiLocalConf.xml
```

Then on the edge node, System › Edge Clients: make a pairing code. On the local node, System › Edge Node: **Pair with
an edge node**, and follow the wizard.
