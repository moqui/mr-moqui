# runtime/conf

Runtime confs, each merged over `components/base/framework/conf/MoquiDefaultConf.xml` and the components'
`MoquiConf.xml`. One is used at a time: the file `MOQUI_CONF` names (`./moq run -c FILE`, `moqui --conf FILE`),
relative to the runtime directory, else `runtime/MoquiConf.xml`, else `conf/MoquiDevConf.xml`
([Run-Deploy](../../docs/Run-Deploy.md#runtime-directory-and-conf)). Per-host settings go in `runtime/.env`.

The confs of one node are here:

| File | For |
|---|---|
| `MoquiDevConf.xml` | Development (`./moq run`), on this machine only |
| `MoquiProductionConf.xml` | One production server (`./moq run-production`, and an archive's `MoquiConf.xml`) |
| `MoquiDemoConf.xml` | A public demo server |
| `MoquiLoadTestConf.xml` | Load tests, on this machine only |
| `MoquiLimitTestConf.xml` | The test server of `./moq test-limits`: the default conf with web protection on, as behind a proxy ([Build-Test](../../docs/Build-Test.md#the-limits-on-one-client)) |

Each other topology has a directory, with a conf for each kind of node and a README with the diagram, the `.env`
names and the commands ([Run-Deploy, Choose a topology](../../docs/Run-Deploy.md#choose-a-topology)):

| Directory | Topology |
|---|---|
| [`pass/`](pass/README.md) | PASS servers with a BOSS authority |
| [`dev-group/`](dev-group/README.md) | Dev instances with a dev group server |
| [`public-group/`](public-group/README.md) | A public group server: Smithy, the Forum and BOSS Projects for a project or a community |
| [`edge/`](edge/README.md) | A local node with an edge node |
| [`all-in-one/`](all-in-one/README.md) | A local node with an all-in-one node |
| [`multi-domain/`](multi-domain/README.md) | Several local nodes on one edge node |
| [`local-cluster/`](local-cluster/README.md) | A local cluster, behind your own load balancer or an edge node |
| [`local-failover/`](local-failover/README.md) | A local node with a standby |
| [`edge-cluster/`](edge-cluster/README.md) | An edge cluster: several edge nodes on one database, each local node linked to every one |
| [`front/`](front/README.md) | A front node before a local cluster: load balancing and web protection, none of the edge node's comms |
| [`full-stack/`](full-stack/README.md) | The full stack: a front node, an edge cluster with mr-pass's sites, a local cluster as their authority |
| [`demo-server/`](demo-server/README.md) | The project's own demo server, demo.moqui.org: its container, image and nightly reset |

Every file here is built into the binary (`crates/moqui-embedded`), so a runtime without this directory, or without one
of its files, reads the built-in copy: `--conf conf/MoquiProductionConf.xml` works with the binary alone, and `moqui
embedded extract` writes them out. A file added here is built in by the next build too, so keep secrets in `.env`.

`crates/moqui-devkit/src/runtime_conf_tests.rs` checks that every conf here, in the directories too, parses, merges
over the default conf and passes the schema.
