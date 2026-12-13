# A public group server

An open-source project's or a community's own git hosting on one production instance: Smithy (mr-pass) at the root of
its host with public, members-only and private repositories, issues, merge requests, pipelines, releases and docs; the
Forum and its mailing lists; BOSS Projects for the maintainers; and a dev group server for developers' dev instances.
Steps, mail, runners and backups: [Run-Deploy](../../../docs/Run-Deploy.md#a-public-group-server).

```
 visitors, members   https://code.example.org     Smithy at /, Forum, Account     the public site
 git clients         https, ssh (keys only)       hosted db repositories          framework
 maintainers         https://code.example.org/qapps   BOSS Projects, System       internal accounts
 dev instances       git, /rest, /llm             as a dev group server (../dev-group/)
 runners             another machine's Docker or Podman API, calling back over https
 mail                port 25: lists, replies, security reports
```

| Node | Conf | Package and runtime |
|---|---|---|
| The server | `MoquiPublicGroupConf.xml` | Maximal; mr-boss and mr-pass, which bring mr-mantle. Enterprise as a cluster ([`../local-cluster/`](../local-cluster/README.md)) when one server is not enough |
| A runner host | none: a machine with Docker or Podman, its API open to the server only | the `moqui-build` image ([Pipelines](../../../docs/interfaces/Pipelines.md)) |

## `.env`

- `webapp-list/webapp[webroot]@http-host` and HTTPS as for one production server; behind a proxy
  `webapp-list/webapp[webroot]@trusted-proxies` and `@client-ip-header`.
- `git-ci@server-url`: the https address the runners call back (`https://code.example.org`).
- `ssh-server@public-port` when clients reach SSH on another port than the server listens on.
- Mail: `moqui_conf__smtp_server__enabled=true`, `smtp-server@listen-host` `0.0.0.0` (or `::`) and `smtp-server@hostname`.
  The DKIM key is made the first time it is needed; publish the TXT record `get#DkimRecord` gives. The lists and
  report addresses: mr-pass's [Deployment](../../components/addon/mr-pass/docs/Deployment.md#mail-accounts-and-media).
- `database-backup@recipient`: an age recipient (`age1pq1...` for backups kept for years), so the dumps on the disk are sealed.

## Commands

```sh
./moq component-get mr-boss mr-pass
./moq run-production --release -c conf/public-group/MoquiPublicGroupConf.xml
scripts/restore-drill.sh            # an instance's dumps restored on a second runtime, and checked there
```
