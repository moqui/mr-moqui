# conf/demo-server

The project's own demo server: `demo.moqui.org` with the apps, signed in to as John Doe, and `demo-shop.moqui.org` with
[mr-pass](https://github.com/moqui/mr-pass)'s Shop for the demo data's Ziziwork Retail. It is thrown away and made again
each night. For a public demo of your own start with `conf/MoquiDemoConf.xml`
([Run-Deploy, Public demo server](../../../docs/Run-Deploy.md#public-demo-server)); this directory adds the container, the
reset, the Shop's host and the proxy's settings, and names the project's hosts.

```
 visitors ── Cloudflare ── 443, only from Cloudflare (the host's firewall)
                              |
                     container moqui-mr-demo      MoquiDemoServerConf.xml; HTTPS with the origin certificate
                              |                   demo.moqui.org       the apps (webroot)
                     its embedded Postgres        demo-shop.moqui.org  mr-pass's Shop, site ZIZI_SHOP
```

| File | What it is |
|---|---|
| `MoquiDemoServerConf.xml` | The server's conf: what `MoquiDemoConf.xml` sets, the two hosts, Cloudflare's addresses, the demo component |
| `DemoServerData.json` | Publishes the demo data's Shop site at its host. JSON, as each XML file under `conf/` is a conf |
| `Containerfile`, `entrypoint.sh` | The image: a release archive, the demo component and Chromium for PDF; the entrypoint makes the seal and opens it |
| `compose.yml`, `reset.sh` | The container, and a new one in its place with the demo as it first was |
| `build.sh`, `deploy.sh` | Make the image from a published release, and put it on the server |
| `check.py`, `check-privacy.sh` | The pages the web site links to and what must be off; and no visitor's address kept |

## A new release on the demo server

Needs Docker, and a checkout whose demo component is the one to run:

```sh
cd runtime/conf/demo-server
./build.sh 0.1.0            # the image from the release on GitHub, its checksum checked
./check-privacy.sh          # runs it here: check.py as a visitor, then a search of all it stored, about 2 minutes
./deploy.sh user@host       # the image and these files to ~/moqui-mr-demo there, and a reset
./check.py                  # the live hosts
```

`--overlay runtime/<path>` on `build.sh` takes a fix made since the release from this checkout, for files the server reads
from the runtime (screens, scripts, styles, data), not for Rust code. A reset takes about 80 seconds on the server's 4
cores, when the demo does not answer.

## The server, once

- Docker with compose, and `zstd`. No other service: the container holds the database.
- The Cloudflare origin certificate, for `*.moqui.org`, in `~/moqui-mr-demo/certs`: `moqui.org.crt`, and `moqui.org.key`
  readable by its owner alone (uid 1000, the server's user in the container). It is in no repository.
- A DNS record for each host, proxied by Cloudflare, to the server. Its address is kept out of this repository.
- A firewall that lets only [Cloudflare's addresses](https://www.cloudflare.com/ips/) reach port 443. `trusted-proxies` in
  the conf has the same list, so a change of it goes in both.
- The nightly reset, in the user's crontab:

  ```
  00 00 * * * $HOME/moqui-mr-demo/reset.sh >> $HOME/moqui-mr-demo/reset.log 2>&1
  ```

## What is particular to a demo

- **The seal.** A production server starts sealed and waits for an operator. Here the entrypoint makes a passphrase at the
  first start, keeps it in the container for the next ones and throws the recovery shares away. Never do that where
  there is data to keep.
- **Visitors' addresses.** Everyone is John Doe and reads what the server stores, so the
  [demo component](../../components/dev/demo/README.md) keeps no address and turns telemetry off.
- **The Shop** takes orders and accounts from anyone, pays through the test gateways and sends no mail.
