# A local node with a standby

A local node paired with an edge node, and a second machine that is started when the first one dies. The standby has
the same runtime and `.env`, the first machine's recovery bundle, and the data: the same external database, a replica
that is promoted, or the last backup restored. It links with the pairing's key and takes over every name of the
pairing; the edge node tells its administrators. Nothing starts the standby by itself: a person does, or automation the
operator adds. Steps and limits: [Run-Deploy](../../../docs/Run-Deploy.md#a-local-node-with-a-standby).

```
 visitors, mail servers, providers
    |  443, 25, ...
 edge node        ../edge/MoquiEdgeConf.xml   holds the queue and mail while no machine is linked
    ^  one machine at a time dials 443 and keeps the link
 first machine    MoquiLocalConf.xml          the apps and the data
 standby          MoquiLocalConf.xml          stopped; started when the first machine dies
```

| Node | Conf | Package and runtime |
|---|---|---|
| The first machine and the standby | `MoquiLocalConf.xml` | Maximal or Enterprise, the same runtime on each |
| The edge node | [`../edge/MoquiEdgeConf.xml`](../edge/README.md) | Maximal (or Enterprise with an external database) |

## `.env`

- **Both machines, the same**: the first machine's whole `.env`, pairing's lines (`edge/node@url`, `edge/node@pin`,
  `edge/node@id`, `edge/node@pairing`) among them. Copy it again after the wizard or a setting changes.
- **Not in `.env`: the secrets**. The crypt pass and the keys that open the database's secrets are in the first machine's
  `runtime/db/seal.json`, and the standby gets them from its recovery bundle; the pairing's key (`edge/node@key`) and the
  other generated secrets come with the data ([Where secrets live](../../../docs/Run-Deploy.md#where-secrets-live)).
- **Each machine, its own**: its instance id (`runtime/db/instance_id`) and its edge member key, which the bundle leaves
  out. Never copy `runtime/db`.

The conf keeps the SSH server on `127.0.0.1` (on every address by default): the edge node's SSH tunnel is served in
process, so neither machine opens an inbound port.

## Commands

```sh
./moq archive --release --no-data --conf conf/local-failover/MoquiLocalConf.xml   # one archive for both machines
```

1. Pair the first machine with its edge node and run the wizard (System › Edge Node). Keep the recovery shares that its
   `moqui operator init` printed once: the standby needs them. Write its recovery bundle while it serves: `moqui operator
   export-seal FILE`.
2. Prepare the standby, without starting it: copy the `.env`, restore the bundle (`moqui operator init --from FILE`), and
   give it a way of its own to unseal, with the first machine's recovery shares: `moqui operator rekey --method ... --recovery`,
   which needs no server. With `tpm`, `kms` or `transit` it then unseals by itself, which automation needs, for the restore of
   a backup too; with `passphrase` a person enters it ([Sealed start](../../../docs/Run-Deploy.md#sealed-start)). Keep the
   data ready: the database's address, a replica, or the mirrored backups. After a `rotate-root`, new recovery
   shares or a new bootstrap secret on the first machine, export the bundle again, move the standby's `runtime/db/seal.json` aside and repeat this step.
3. When the first machine dies: promote the replica or restore the last backup (`moqui load-save`, which needs the seal: it
   opens by an automatic method of step 2, or else run it at a terminal, where it asks for the passphrase or the first
   machine's recovery shares before it restores anything), then start the
   standby. It serves once it is unsealed: by the method of step 2, or, where that fails or was not set, by `moqui
   operator unseal --recovery` with the first machine's recovery shares, so have them within reach. On the edge node,
   System › Edge Clients › Clients shows the takeover. After a restore, use **Deliver again** there, since the backup's
   time.
4. Keep the first machine stopped: started again, it is refused until the operator lets it link again on Takeovers.
