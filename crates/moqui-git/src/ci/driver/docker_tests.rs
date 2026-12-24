/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! The container driver's requests, against a small Docker Engine API in this test: over TCP and over a Unix socket.
//! A job on a real Docker or Podman socket is the opt-in `ci_docker` test (docs/interfaces/Pipelines.md).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

use serde_json::json;

use moqui_lib::object::{to_plain_string, Value, ValueMap};

use super::{cleanup_runs_docker, create_body, inspect_run_docker, remove_run_docker, start_run_docker, Hardening};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};

/// A run service of the driver.
type RunService =
    fn(&BTreeMap<String, Value>, &EntityFacade) -> Result<BTreeMap<String, Value>, moqui_lib::error::Error>;

/// What the fake API was asked: the method, the path with its query, and the JSON body.
type Seen = Arc<Mutex<Vec<(String, String, serde_json::Value)>>>;

fn answer(method: &str, target: &str, body: &serde_json::Value, seen: &Seen) -> (u16, String) {
    let path = target.split('?').next().unwrap_or_default();
    let created = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, target, _)| method == "POST" && target.starts_with("/v1.40/containers/create"))
        .count();
    match (method, path) {
        ("POST", "/v1.40/containers/create") => {
            // an image the host does not have: 404 until it was pulled
            let pulled = seen
                .lock()
                .unwrap()
                .iter()
                .any(|(_, target, _)| target.starts_with("/v1.40/images/create"));
            if body["Image"] == "registry.example.com/ci/needs-pull:2" && !pulled {
                (
                    404,
                    json!({"message": "No such image: registry.example.com/ci/needs-pull:2"}).to_string(),
                )
            } else if body["Image"] == "broken" {
                (500, json!({"message": "the daemon is unwell"}).to_string())
            } else {
                (201, json!({"Id": format!("c{created}"), "Warnings": []}).to_string())
            }
        }
        ("POST", "/v1.40/images/create") => (200, "{\"status\":\"Pulling\"}\n{\"status\":\"Done\"}\n".to_string()),
        // an image's own config: a database image declares a VOLUME, as the official ones do
        ("GET", path) if path.starts_with("/v1.40/images/") && path.ends_with("/json") => {
            let image = path
                .trim_start_matches("/v1.40/images/")
                .trim_end_matches("/json")
                .replace("%3A", ":")
                .replace("%2F", "/");
            let pulled = seen
                .lock()
                .unwrap()
                .iter()
                .any(|(_, target, _)| target.starts_with("/v1.40/images/create"));
            let volumes = match image.as_str() {
                "postgres:16" | "with-volume:1" | "leaks-volume:1" => json!({"/var/lib/postgresql/data": {}}),
                "relative-volume:1" => json!({"data": {}}),
                _ => json!(null),
            };
            if image == "registry.example.com/ci/needs-pull:2" && !pulled {
                (404, json!({"message": format!("No such image: {image}")}).to_string())
            } else {
                (200, json!({"Config": {"Volumes": volumes}}).to_string())
            }
        }
        ("POST", "/v1.40/networks/create") if body["Name"] == "moqui-ci-TAKEN-net" => (
            409,
            json!({"message": "network with name moqui-ci-TAKEN-net already exists"}).to_string(),
        ),
        ("POST", "/v1.40/networks/create") => (201, json!({"Id": "n1"}).to_string()),
        ("POST", path) if path.starts_with("/v1.40/networks/") && path.ends_with("/connect") => (200, String::new()),
        ("GET", "/v1.40/containers/json") => (
            200,
            json!([
                {"Id": "old1", "Created": 1000, "Labels": {"moqui.ci.job": "J-ENDED", "moqui.ci.server": "this"}},
                {"Id": "live", "Created": 1000, "Labels": {"moqui.ci.job": "J-RUNNING", "moqui.ci.server": "this"}},
                {"Id": "old2", "Created": 1000, "Labels": {"moqui.ci.job": "J-LOST", "moqui.ci.server": "this"}},
                {"Id": "fresh", "Created": 9000, "Labels": {"moqui.ci.job": "J-NEW", "moqui.ci.server": "this"}},
            ])
            .to_string(),
        ),
        ("GET", "/v1.40/containers/a1/json") => (
            200,
            json!({"State": {"Status": "running", "Running": true, "ExitCode": 0}}).to_string(),
        ),
        ("GET", "/v1.40/containers/dead1/json") => (
            200,
            json!({"State": {"Status": "exited", "Running": false, "ExitCode": 137}}).to_string(),
        ),
        // a created container's own user, from its image: one image runs as root
        ("GET", path) if path.starts_with("/v1.40/containers/c") && path.ends_with("/json") => {
            let index: usize = path
                .trim_start_matches("/v1.40/containers/c")
                .trim_end_matches("/json")
                .parse()
                .unwrap_or(usize::MAX);
            let image = seen
                .lock()
                .unwrap()
                .iter()
                .filter(|(method, target, _)| method == "POST" && target.starts_with("/v1.40/containers/create"))
                .nth(index)
                .map(|(_, _, body)| body["Image"].as_str().unwrap_or_default().to_string())
                .unwrap_or_default();
            let user = match image.as_str() {
                "runs-as-root:1" => "",
                "named-user:1" => "app",
                _ => "1000:1000",
            };
            // an engine that made an anonymous volume although a tmpfs was asked for at its path
            let mounts = if image == "leaks-volume:1" {
                json!([{"Type": "volume", "Destination": "/var/lib/postgresql/data"}])
            } else {
                json!([{"Type": "tmpfs", "Destination": "/tmp"}])
            };
            (
                200,
                json!({"Config": {"User": user, "Labels": {"moqui.ci.server": "this"}}, "Mounts": mounts}).to_string(),
            )
        }
        // Docker's answer: no component named "Podman Engine"
        ("GET", "/v1.40/version") => (
            200,
            json!({"Version": "27.5.1", "Components": [{"Name": "Engine"}]}).to_string(),
        ),
        ("GET", _) => (404, json!({"message": "No such container"}).to_string()),
        ("POST", path) if path.ends_with("/start") => (204, String::new()),
        ("DELETE", path) if path.starts_with("/v1.40/networks/") => {
            (404, json!({"message": "no such network"}).to_string())
        }
        ("DELETE", _) => (204, String::new()),
        _ => (400, json!({"message": "the fake API does not know this"}).to_string()),
    }
}

/// Serve one connection: one request, then close.
fn serve(stream: impl Read + Write, seen: &Seen) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (
        parts.next().unwrap_or_default().to_string(),
        parts.next().unwrap_or_default().to_string(),
    );
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    let (status, text) = answer(&method, &target, &body, seen);
    seen.lock().unwrap().push((method, target, body));
    let mut stream = reader.into_inner();
    write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )
    .unwrap();
    let _ = stream.flush();
}

struct Api {
    seen: Seen,
    context: ExecutionContext,
    entity: EntityFacade,
}

impl Api {
    /// A context with one instance host `H`, reached as `protocol` says.
    fn new(protocol: &str, address: &str, port: Option<u16>, seen: Seen) -> Self {
        Self::with_conf(protocol, address, port, seen, r#"<git-ci server-id="this"/>"#)
    }

    fn with_conf(protocol: &str, address: &str, port: Option<u16>, seen: Seen, conf: &str) -> Self {
        let context = ExecutionContextFactory::test_context_in(
            &format!("<moqui-conf>{conf}</moqui-conf>"),
            moqui_core::service::ServicePools::idle(),
            std::path::PathBuf::from("."),
        );
        let entity = moqui_core::testing::open();
        context.factory().set_entity(entity.clone());
        {
            let _entered = context.enter();
            let _authz = context.disable_authz();
            let mut host = EntityValue::make(&entity, "moqui.server.instance.InstanceHost").unwrap();
            host.set("instanceHostId", Value::string("H"));
            host.set("hostTypeId", Value::string("docker"));
            host.set("hostProtocol", Value::string(protocol));
            host.set("hostAddress", Value::string(address));
            if let Some(port) = port {
                host.set("adminPort", Value::I64(i64::from(port)));
            }
            host.create(&entity).unwrap();
        }
        Self { seen, context, entity }
    }

    fn tcp() -> Self {
        Self::tcp_with(r#"<git-ci server-id="this"/>"#)
    }

    fn tcp_with(conf: &str) -> Self {
        Self::tcp_at("127.0.0.1", conf)
    }

    /// A fake API on a loopback port, the host row naming it as `address`.
    fn tcp_at(address: &str, conf: &str) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Seen = Seen::default();
        let shared = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &shared);
            }
        });
        Self::with_conf("http", address, Some(port), seen, conf)
    }

    /// Call a run service of the driver. Its result, and the errors it left.
    fn call(&self, service: RunService, parameters: &[(&str, Value)]) -> (BTreeMap<String, Value>, String) {
        let _entered = self.context.enter();
        let _authz = self.context.disable_authz();
        let mut parameters: BTreeMap<String, Value> = parameters
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect();
        parameters.insert("instanceHostId".to_string(), Value::string("H"));
        let out = service(&parameters, &self.entity).unwrap();
        let errors = ExecutionContext::with_current(|ec| {
            let text = ec.message().errors_text().join("\n");
            ec.message().clear();
            text
        })
        .unwrap_or_default();
        (out, errors)
    }

    /// What the fake API was asked, without the engine's `/version` question, which a create asks first.
    fn seen(&self) -> Vec<(String, String, serde_json::Value)> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, target, _)| target != "/v1.40/version")
            .cloned()
            .collect()
    }
}

fn map(pairs: &[(&str, &str)]) -> Value {
    let map: ValueMap = pairs
        .iter()
        .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
        .collect();
    Value::Map(map)
}

fn start_parameters(image: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("name", Value::string("moqui-ci-J1")),
        ("image", Value::string(image)),
        (
            "command",
            Value::List(vec![Value::string("moqui"), Value::string("ci-run")]),
        ),
        (
            "envMap",
            map(&[
                ("MOQUI_CI_SERVER_URL", "https://moqui.example.com"),
                ("MOQUI_CI_TOKEN", "mqcj_abc"),
            ]),
        ),
        ("labels", map(&[("moqui.ci.job", "J1"), ("moqui.ci.server", "this")])),
        ("cpuLimit", Value::string("1.5")),
        ("memoryMb", Value::I64(2048)),
        ("diskMb", Value::I64(10_000)),
        ("pidsLimit", Value::I64(512)),
        ("networkMode", Value::string("ci-egress")),
        ("pullImages", Value::Bool(true)),
    ]
}

#[test]
fn a_jobs_container_has_limits_and_no_way_out() {
    let parameters: BTreeMap<String, Value> = start_parameters("moqui-build:1")
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
    let body = create_body(&parameters, &Hardening::default(), None);
    assert_eq!(body["Image"], "moqui-build:1");
    assert_eq!(body["Cmd"], json!(["moqui", "ci-run"]));
    assert_eq!(body["User"], "1000:1000");
    assert_eq!(body["WorkingDir"], "/workspace");
    // the working directory is no unbounded volume: with diskMb it is on the sized root filesystem
    assert!(body.get("Volumes").is_none());
    assert_eq!(body["Labels"], json!({"moqui.ci.job": "J1", "moqui.ci.server": "this"}));
    let env: Vec<&str> = body["Env"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    assert!(env.contains(&"MOQUI_CI_TOKEN=mqcj_abc") && env.contains(&"MOQUI_CI_SERVER_URL=https://moqui.example.com"));
    let host = &body["HostConfig"];
    assert_eq!(host["Privileged"], false);
    assert_eq!(host["CapDrop"], json!(["ALL"]));
    assert_eq!(host["SecurityOpt"], json!(["no-new-privileges"]));
    assert_eq!(host["Init"], true, "an init reaps orphans");
    // the root the pool's diskMb sizes holds the working directory, so it is writable
    assert_eq!(host["ReadonlyRootfs"], false);
    assert!(host["Tmpfs"].get("/workspace").is_none());
    // no host path and no host socket is mounted, and no port is published
    assert_eq!(host["Binds"], json!([]));
    assert_eq!(host["PublishAllPorts"], false);
    assert!(host.get("Mounts").is_none() && host.get("PortBindings").is_none());
    assert_eq!(host["NanoCpus"], 1_500_000_000i64);
    assert_eq!(host["Memory"], 2048i64 * 1024 * 1024);
    assert_eq!(host["MemorySwap"], host["Memory"]);
    assert_eq!(host["PidsLimit"], 512);
    assert_eq!(host["StorageOpt"], json!({"size": "10000m"}));
    assert_eq!(host["NetworkMode"], "ci-egress");
    assert!(host["Tmpfs"]["/tmp"]
        .as_str()
        .unwrap()
        .contains("size=1024m,uid=1000,gid=1000"));
    // with no diskMb the root is read only and the working directory a sized tmpfs
    let mut no_disk = parameters.clone();
    no_disk.remove("diskMb");
    let body = create_body(&no_disk, &Hardening::default(), None);
    assert_eq!(body["HostConfig"]["ReadonlyRootfs"], true);
    assert!(body["HostConfig"]["Tmpfs"]["/workspace"]
        .as_str()
        .unwrap()
        .contains("size=4096m,uid=1000,gid=1000"));
    // never the host's network, another container's or a namespace by path (SEC-GIT-93): only bridge, none or a network
    // of the host by its name
    for rule in [
        "host",
        "HOST",
        "container:abc",
        "ns:/proc/1/ns/net",
        "slirp4netns:allow_host_loopback=true",
        "pasta:-T,22",
        "private:x",
        "private",
        "pasta",
        "slirp4netns",
        "Host",
    ] {
        let mut escaping = parameters.clone();
        escaping.insert("networkMode".to_string(), Value::string(rule));
        assert_eq!(
            create_body(&escaping, &Hardening::default(), None)["HostConfig"]["NetworkMode"],
            "none"
        );
        assert!(!super::valid_egress(rule), "{rule}");
    }
    for rule in ["bridge", "none", "ci-egress", "podman"] {
        assert!(super::valid_egress(rule), "{rule}");
    }
    // root in any form is no container user
    for user in ["0", "0:0", "00", "0:1000", "root", "root:x", "ROOT"] {
        assert!(super::is_root_user(user), "{user}");
    }
    for user in ["1000:1000", "nobody", "10"] {
        assert!(!super::is_root_user(user), "{user}");
    }
    // container-user="image" takes only a numeric uid other than 0: a name may be uid 0 in the image's passwd
    for user in ["1000", "1000:1000", " 10 ", "65534:0"] {
        assert!(super::is_numeric_user(user), "{user}");
    }
    for user in ["", "0", "0:1000", "00", "root", "app", "nobody", "1000x", ":1000"] {
        assert!(!super::is_numeric_user(user), "{user}");
    }
    // with service containers the job is on its own network; with no limits none are sent; the image's user by conf
    let bare: BTreeMap<String, Value> = [("image".to_string(), Value::string("i"))].into_iter().collect();
    let relaxed = Hardening {
        user: None,
        read_only_root: false,
        ..Hardening::default()
    };
    let body = create_body(&bare, &relaxed, Some("moqui-ci-J1-net"));
    assert_eq!(body["HostConfig"]["NetworkMode"], "moqui-ci-J1-net");
    assert_eq!(body["HostConfig"]["ReadonlyRootfs"], false);
    assert_eq!(body["HostConfig"]["Privileged"], false);
    for limit in ["NanoCpus", "Memory", "PidsLimit", "StorageOpt"] {
        assert!(body["HostConfig"].get(limit).is_none(), "{limit}");
    }
    assert!(body.get("User").is_none() && body.get("Cmd").is_none());
    assert_eq!(
        create_body(&bare, &Hardening::default(), None)["HostConfig"]["NetworkMode"],
        "bridge"
    );
}

#[test]
fn the_run_services_speak_the_docker_api() {
    let api = Api::tcp();
    // start: create by name, then start
    let (out, errors) = api.call(start_run_docker, &start_parameters("moqui-build:1"));
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(to_plain_string(&out["instanceRef"]), "c0");
    let seen = api.seen();
    assert_eq!(
        seen.iter()
            .map(|(method, target, _)| format!("{method} {target}"))
            .collect::<Vec<_>>(),
        [
            // the image's VOLUMEs, which a tmpfs covers, before the container is made
            "GET /v1.40/images/moqui-build%3A1/json",
            "POST /v1.40/containers/create?name=moqui-ci-J1",
            "GET /v1.40/containers/c0/json",
            "POST /v1.40/containers/c0/start"
        ]
    );
    assert_eq!(seen[1].2["HostConfig"]["Privileged"], false);
    assert_eq!(seen[1].2["HostConfig"]["Memory"], 2048i64 * 1024 * 1024);
    assert_eq!(seen[1].2["Labels"]["moqui.ci.job"], "J1");
    // the engine was asked, once, for its tmpfs options (seen() leaves the question out)
    assert_eq!(
        api.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, target, _)| target == "/v1.40/version")
            .count(),
        1
    );

    // an image the host does not have is pulled, then created again
    api.seen.lock().unwrap().clear();
    let (out, errors) = api.call(
        start_run_docker,
        &start_parameters("registry.example.com/ci/needs-pull:2"),
    );
    assert!(errors.is_empty(), "{errors}");
    assert!(!to_plain_string(&out["instanceRef"]).is_empty());
    let targets: Vec<String> = api
        .seen()
        .iter()
        .map(|(method, target, _)| format!("{method} {target}"))
        .collect();
    assert!(targets[0].starts_with("GET /v1.40/images/"), "{targets:?}");
    assert_eq!(
        targets[1],
        "POST /v1.40/images/create?fromImage=registry.example.com%2Fci%2Fneeds-pull&tag=2"
    );
    assert!(targets[2].starts_with("GET /v1.40/images/"), "{targets:?}");
    assert_eq!(targets[3], "POST /v1.40/containers/create?name=moqui-ci-J1");
    assert!(targets[5].ends_with("/start"), "{targets:?}");

    // an untrusted pool's run pulls nothing: an image the host does not have is an error
    api.seen.lock().unwrap().clear();
    let mut untrusted = start_parameters("registry.example.com/ci/needs-pull:2");
    untrusted.retain(|(name, _)| *name != "pullImages");
    let (out, errors) = api.call(start_run_docker, &untrusted);
    assert!(out.is_empty());
    assert!(errors.contains("is not on the host"), "{errors}");
    assert!(!api
        .seen()
        .iter()
        .any(|(_, target, _)| target.starts_with("/v1.40/images/create")));

    // service containers: a network of the job's own, each service on it by its name, then the job
    api.seen.lock().unwrap().clear();
    let mut with_service = start_parameters("moqui-build:1");
    let mut service = ValueMap::default();
    service.insert("name".to_string(), Value::string("db"));
    service.insert("image".to_string(), Value::string("postgres:16"));
    service.insert("envMap".to_string(), map(&[("POSTGRES_PASSWORD", "x")]));
    with_service.push(("services", Value::List(vec![Value::Map(service)])));
    let (_, errors) = api.call(start_run_docker, &with_service);
    assert!(errors.is_empty(), "{errors}");
    let seen = api.seen();
    assert_eq!(seen[0].1, "/v1.40/networks/create");
    assert_eq!(seen[0].2["Name"], "moqui-ci-J1-net");
    // the pool's egress is a network of the host: the job's own network reaches nothing outside it
    assert_eq!(seen[0].2["Internal"], true);
    assert_eq!(seen[1].1, "/v1.40/images/postgres%3A16/json");
    assert_eq!(seen[2].1, "/v1.40/containers/create?name=moqui-ci-J1-db");
    assert_eq!(seen[2].2["Image"], "postgres:16");
    assert_eq!(seen[2].2["Labels"]["moqui.ci.job"], "J1");
    // kept in as the job is
    let service_host = &seen[2].2["HostConfig"];
    // its image's VOLUME is a sized tmpfs owned by the container user, not an anonymous volume on the host's disk
    assert_eq!(
        service_host["Tmpfs"]["/var/lib/postgresql/data"],
        "rw,exec,nosuid,nodev,size=1024m,uid=1000,gid=1000,mode=0700"
    );
    assert_eq!(service_host["Privileged"], false);
    assert_eq!(service_host["CapDrop"], json!(["ALL"]));
    assert!(service_host.get("CapAdd").is_none());
    assert_eq!(service_host["Init"], true);
    assert_eq!(seen[2].2["User"], "1000:1000");
    assert_eq!(service_host["NanoCpus"], 1_500_000_000i64);
    assert_eq!(service_host["MemorySwap"], 2048i64 * 1024 * 1024);
    assert_eq!(service_host["StorageOpt"], json!({"size": "10000m"}));
    assert_eq!(service_host["PidsLimit"], 512);
    assert_eq!(
        seen[2].2["NetworkingConfig"]["EndpointsConfig"]["moqui-ci-J1-net"]["Aliases"],
        json!(["db"])
    );
    assert!(seen[3].1.ends_with("/json") && seen[4].1.ends_with("/start"));
    assert_eq!(seen[6].1, "/v1.40/containers/create?name=moqui-ci-J1");
    assert_eq!(seen[6].2["HostConfig"]["NetworkMode"], "moqui-ci-J1-net");
    // and the job on the pool's network too, so its egress is the pool's
    assert_eq!(seen[8].1, "/v1.40/networks/ci-egress/connect");
    assert!(seen[8].2["Container"].as_str().is_some_and(|id| id.starts_with('c')));
    assert!(seen[9].1.ends_with("/start"));
    // a pool on the bridge: the job's network reaches out as the bridge does
    api.seen.lock().unwrap().clear();
    let mut bridged = with_service.clone();
    bridged.retain(|(name, _)| *name != "networkMode");
    let (_, errors) = api.call(start_run_docker, &bridged);
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(api.seen()[0].2["Internal"], false);
    assert!(!api.seen().iter().any(|(_, target, _)| target.ends_with("/connect")));
    // a network of that name there already is another run's: an error, nothing started
    api.seen.lock().unwrap().clear();
    let mut taken = with_service.clone();
    taken.retain(|(name, _)| *name != "name");
    taken.push(("name", Value::string("moqui-ci-TAKEN")));
    let (out, errors) = api.call(start_run_docker, &taken);
    assert!(out.is_empty());
    assert!(errors.contains("409"), "{errors}");

    // a host that refuses: the daemon's words, and nothing started
    api.seen.lock().unwrap().clear();
    let (out, errors) = api.call(start_run_docker, &start_parameters("broken"));
    assert!(out.is_empty());
    assert!(
        errors.contains("creating container moqui-ci-J1: 500 the daemon is unwell"),
        "{errors}"
    );

    // inspect: running, exited with its code, missing
    for (id, state, exit) in [("a1", "running", ""), ("dead1", "exited", "137"), ("ff", "missing", "")] {
        let (out, errors) = api.call(inspect_run_docker, &[("instanceRef", Value::string(id))]);
        assert!(errors.is_empty(), "{errors}");
        assert_eq!(to_plain_string(&out["state"]), state);
        let code = out
            .get("exitCode")
            .filter(|value| !matches!(value, Value::Null))
            .map(to_plain_string);
        assert_eq!(code.unwrap_or_default(), exit, "{id}");
    }

    // remove: forced, with its volumes; the containers of the job's label and its network with it
    api.seen.lock().unwrap().clear();
    let (_, errors) = api.call(
        remove_run_docker,
        &[
            ("instanceRef", Value::string("c0")),
            ("labelName", Value::string("moqui.ci.job")),
            ("labelValue", Value::string("J1")),
            ("filterLabels", map(&[("moqui.ci.server", "this")])),
            ("networkName", Value::string("moqui-ci-J1-net")),
        ],
    );
    assert!(errors.is_empty(), "{errors}");
    let targets: Vec<String> = api
        .seen()
        .iter()
        .map(|(method, target, _)| format!("{method} {target}"))
        .collect();
    // the container named is asked for its labels first: only one this server made is removed
    assert_eq!(targets[0], "GET /v1.40/containers/c0/json", "{targets:?}");
    assert!(
        targets[1].starts_with("GET /v1.40/containers/json?all=true&filters="),
        "{targets:?}"
    );
    assert!(targets[1].contains("moqui.ci.job%3DJ1"), "{targets:?}");
    // only this server's containers of that job run
    assert!(targets[1].contains("moqui.ci.server%3Dthis"), "{targets:?}");
    assert!(
        targets.contains(&"DELETE /v1.40/containers/c0?force=true&v=true".to_string()),
        "{targets:?}"
    );
    assert_eq!(targets.last().unwrap(), "DELETE /v1.40/networks/moqui-ci-J1-net");

    // SEC-GIT-17: an instanceRef that is not a container id goes into no path, and a container without this server's
    // label is not removed
    for bad in ["../images/x", "c0?force=true", "c0/../../info"] {
        api.seen.lock().unwrap().clear();
        let (_, errors) = api.call(inspect_run_docker, &[("instanceRef", Value::string(bad))]);
        assert!(errors.contains("is not a container id"), "{errors}");
        let (_, errors) = api.call(remove_run_docker, &[("instanceRef", Value::string(bad))]);
        assert!(errors.contains("is not a container id"), "{errors}");
        assert!(api.seen().is_empty(), "{:?}", api.seen());
    }
    api.seen.lock().unwrap().clear();
    let (_, errors) = api.call(remove_run_docker, &[("instanceRef", Value::string("dead1"))]);
    assert!(errors.is_empty(), "{errors}");
    assert!(
        !api.seen().iter().any(|(method, _, _)| method == "DELETE"),
        "{:?}",
        api.seen()
    );
    // a listing is held to this server's label whatever filterLabels says
    api.seen.lock().unwrap().clear();
    let (_, errors) = api.call(
        cleanup_runs_docker,
        &[
            ("labelName", Value::string("moqui.ci.job")),
            ("filterLabels", map(&[("moqui.ci.server", "another")])),
        ],
    );
    assert!(errors.is_empty(), "{errors}");
    assert!(api.seen()[0].1.contains("moqui.ci.server%3Dthis"), "{:?}", api.seen());
    assert!(api.seen()[0].1.contains("moqui.ci.runtime%3D"), "{:?}", api.seen());

    // cleanup: this server's containers whose job run is not kept
    api.seen.lock().unwrap().clear();
    let (out, errors) = api.call(
        cleanup_runs_docker,
        &[
            ("labelName", Value::string("moqui.ci.job")),
            ("keepValues", Value::List(vec![Value::string("J-RUNNING")])),
            ("filterLabels", map(&[("moqui.ci.server", "this")])),
            ("createdBefore", Value::I64(5000)),
        ],
    );
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(to_plain_string(&out["removedCount"]), "2");
    let targets: Vec<String> = api
        .seen()
        .iter()
        .map(|(method, target, _)| format!("{method} {target}"))
        .collect();
    assert!(targets[0].contains("moqui.ci.server%3Dthis"), "{targets:?}");
    assert!(targets.contains(&"DELETE /v1.40/containers/old1?force=true&v=true".to_string()));
    assert!(targets.contains(&"DELETE /v1.40/containers/old2?force=true&v=true".to_string()));
    // kept, and made after the list of running jobs was read (a job that just started)
    assert!(
        !targets
            .iter()
            .any(|target| target.contains("/containers/live") || target.contains("/containers/fresh")),
        "{targets:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_host_is_reached_over_a_unix_socket() {
    let path = std::env::temp_dir().join(format!("mq-ci-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let seen: Seen = Seen::default();
    let shared = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            serve(stream, &shared);
        }
    });
    // as Docker and Podman name their sockets, with or without the scheme
    let api = Api::new("unix", &format!("unix://{}", path.display()), None, seen);
    let (out, errors) = api.call(start_run_docker, &start_parameters("moqui-build:1"));
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(to_plain_string(&out["instanceRef"]), "c0");
    let (out, _) = api.call(inspect_run_docker, &[("instanceRef", Value::string("a1"))]);
    assert_eq!(to_plain_string(&out["state"]), "running");
    assert_eq!(api.seen()[1].1, "/v1.40/containers/create?name=moqui-ci-J1");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_host_row_that_cannot_be_reached_says_why() {
    let api = Api::new("ftp", "docker.example.com", Some(2376), Seen::default());
    let (out, errors) = api.call(start_run_docker, &start_parameters("moqui-build:1"));
    assert!(out.is_empty());
    assert!(
        errors.contains("hostProtocol ftp is not unix, http or https"),
        "{errors}"
    );
    // a TLS host with a client certificate: its key is a vault item, which a CI run (unattended) reads under the
    // machine access of the host's environment (plans/archive/Vault-Instances.md §4.1, §3.8); nothing is sent without it
    let api = Api::new("https", "docker.example.com", Some(2376), Seen::default());
    let set = |fields: Vec<(String, Value)>| {
        let _entered = api.context.enter();
        let _authz = api.context.disable_authz();
        api.entity
            .find("moqui.server.instance.InstanceHost")
            .unwrap()
            .eq("instanceHostId", Value::string("H"))
            .update_all(fields)
            .unwrap();
    };
    set(vec![("tlsClientCert".to_string(), Value::string("not a certificate"))]);
    let (out, errors) = api.call(start_run_docker, &start_parameters("moqui-build:1"));
    assert!(out.is_empty());
    assert!(
        errors.contains("InstanceHost:H:tlsClientKey") && errors.contains("machineAccessMissing"),
        "{errors}"
    );
    // with an environment, the key is asked of its machine access (the vault server is linked, a dev-dependency):
    // ci-env holds none, so it is refused and still nothing is sent (moqui-vault-server's tests give the access)
    set(vec![("environmentId".to_string(), Value::string("ci-env"))]);
    let (out, errors) = api.call(start_run_docker, &start_parameters("moqui-build:1"));
    assert!(out.is_empty());
    assert!(
        errors.contains("Environment ci-env has no machine access to InstanceHost:H:tlsClientKey")
            && errors.contains("machineAccessMissing"),
        "{errors}"
    );
    assert!(api.seen().is_empty(), "nothing sent: {:?}", api.seen());
}

/// SEC-OUT-08: plain http goes to this machine only. A host row with http to another address is refused before
/// anything is sent, for a CI run; `0.0.0.0`, which Linux connects to this machine, is not
/// taken as loopback either.
#[test]
fn plain_http_to_another_host_is_refused_before_anything_is_sent() {
    for address in ["192.0.2.10", "docker.example.com", "0.0.0.0", "::ffff:192.0.2.10"] {
        let started = std::time::Instant::now();
        let api = Api::new("http", address, Some(2375), Seen::default());
        let (out, errors) = api.call(start_run_docker, &start_parameters("moqui-build:1"));
        assert!(out.is_empty(), "{address}: {out:?}");
        assert!(errors.contains("not reached over plain http"), "{address}: {errors}");
        assert!(errors.contains("tlsClientCert"), "{address}: {errors}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{address}: nothing waited on"
        );
    }
    // an empty hostProtocol is http
    let api = Api::new("", "192.0.2.10", Some(2375), Seen::default());
    let (_, errors) = api.call(inspect_run_docker, &[("instanceRef", Value::string("a1"))]);
    assert!(errors.contains("not reached over plain http"), "{errors}");
}

/// Loopback in any form takes plain http: `localhost`, 127.0.0.0/8 and the IPv4-mapped `::ffff:127.0.0.1`.
#[test]
fn plain_http_to_this_machine_is_accepted_in_its_mapped_form_too() {
    for address in ["localhost", "::ffff:127.0.0.1"] {
        let api = Api::tcp_at(address, r#"<git-ci server-id="this"/>"#);
        let (out, errors) = api.call(inspect_run_docker, &[("instanceRef", Value::string("a1"))]);
        assert!(errors.is_empty(), "{address}: {errors}");
        assert_eq!(to_plain_string(&out["state"]), "running", "{address}");
        assert_eq!(api.seen()[0].1, "/v1.40/containers/a1/json", "{address}");
    }
}

/// With `container-user="image"` the container runs as its image's user, which is inspected before it starts: an
/// image with no user, root or a user name (which may be uid 0 in the image) is refused and what was made is removed;
/// one with a numeric uid of its own starts.
#[test]
fn an_image_user_that_is_root_is_refused_before_it_starts() {
    let api = Api::tcp_with(r#"<git-ci server-id="this" container-user="image"/>"#);
    let (out, errors) = api.call(start_run_docker, &start_parameters("runs-as-root:1"));
    assert!(!out.contains_key("instanceRef"), "{out:?}");
    assert!(errors.contains("may run as root"), "{errors}");
    let seen = api.seen();
    assert!(
        !seen.iter().any(|(_, target, _)| target.ends_with("/start")),
        "never started: {seen:?}"
    );
    assert!(seen
        .iter()
        .any(|(method, target, _)| method == "DELETE" && target.contains("/containers/c0")));
    assert!(seen[0].2.get("User").is_none(), "no user set: the image's");

    let api = Api::tcp_with(r#"<git-ci server-id="this" container-user="image"/>"#);
    let (out, errors) = api.call(start_run_docker, &start_parameters("named-user:1"));
    assert!(!out.contains_key("instanceRef"), "{out:?}");
    assert!(errors.contains("numeric uid"), "{errors}");

    let api = Api::tcp_with(r#"<git-ci server-id="this" container-user="image"/>"#);
    let (out, errors) = api.call(start_run_docker, &start_parameters("moqui-build:1"));
    assert!(errors.is_empty(), "{errors}");
    assert!(out.contains_key("instanceRef"));
}

/// Podman refuses a tmpfs's `uid=` and `gid=` (`unknown mount option "uid=1000"`, seen on Podman 5.7): on Podman
/// each tmpfs a numeric user owns takes `U` in their place, and a world-writable one is left as it is.
#[test]
fn on_podman_a_tmpfs_is_the_container_users_by_u_not_uid_and_gid() {
    let mut body = create_body(
        &[("image", Value::string("busybox"))]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        &Hardening::default(),
        None,
    );
    body["HostConfig"]["Tmpfs"]["/open"] = json!("rw,exec,nosuid,nodev,size=8m,mode=1777");
    super::podman_tmpfs(&mut body);
    let tmpfs = &body["HostConfig"]["Tmpfs"];
    assert_eq!(tmpfs["/tmp"], "rw,exec,nosuid,nodev,size=1024m,mode=0700,U");
    assert_eq!(tmpfs["/workspace"], "rw,exec,nosuid,nodev,size=4096m,mode=0700,U");
    assert_eq!(tmpfs["/open"], "rw,exec,nosuid,nodev,size=8m,mode=1777");
    assert_eq!(body["User"], "1000:1000", "U chowns to this user");
}

/// SEC-GIT-93: an image that declares a VOLUME runs with a sized tmpfs at each such path, so the engine makes no
/// anonymous volume on the host's disk; a path no tmpfs can cover is refused before anything is made, and a container
/// the engine gave a volume anyway is refused before it starts and removed with its volumes.
#[test]
fn an_image_volume_is_a_sized_tmpfs_and_one_that_cannot_be_is_refused() {
    let api = Api::tcp();
    let (out, errors) = api.call(start_run_docker, &start_parameters("with-volume:1"));
    assert!(errors.is_empty(), "{errors}");
    assert!(out.contains_key("instanceRef"), "{out:?}");
    let seen = api.seen();
    let created = seen
        .iter()
        .find(|(method, target, _)| method == "POST" && target.starts_with("/v1.40/containers/create"))
        .unwrap();
    assert_eq!(
        created.2["HostConfig"]["Tmpfs"]["/var/lib/postgresql/data"],
        "rw,exec,nosuid,nodev,size=1024m,uid=1000,gid=1000,mode=0700"
    );

    // a pool with no memoryMb: nothing would bound the tmpfs, so the image is refused before anything is made
    let api = Api::tcp();
    let mut unbounded = start_parameters("with-volume:1");
    unbounded.retain(|(name, _)| *name != "memoryMb");
    let (out, errors) = api.call(start_run_docker, &unbounded);
    assert!(!out.contains_key("instanceRef"), "{out:?}");
    assert!(errors.contains("the pool sets none"), "{errors}");
    assert!(
        !api.seen().iter().any(|(method, _, _)| method == "POST"),
        "nothing made"
    );

    let api = Api::tcp();
    let (out, errors) = api.call(start_run_docker, &start_parameters("relative-volume:1"));
    assert!(!out.contains_key("instanceRef"), "{out:?}");
    assert!(errors.contains("VOLUME data that cannot be covered"), "{errors}");
    assert!(
        !api.seen().iter().any(|(method, _, _)| method == "POST"),
        "nothing made"
    );

    let api = Api::tcp();
    let (out, errors) = api.call(start_run_docker, &start_parameters("leaks-volume:1"));
    assert!(!out.contains_key("instanceRef"), "{out:?}");
    assert!(errors.contains("has a volume on the host's disk"), "{errors}");
    let seen = api.seen();
    assert!(
        !seen.iter().any(|(_, target, _)| target.ends_with("/start")),
        "never started: {seen:?}"
    );
    assert!(seen.iter().any(|(method, target, _)| method == "DELETE"
        && target.contains("/containers/c0")
        && target.contains("v=true")));
}

/// A developer's local run is a job's container with the working tree bound over the working directory, as its owner,
/// `HOME` off the read-only root, and on Podman the host's user kept; never root, never privileged.
#[test]
fn a_local_run_mounts_the_working_tree_and_is_kept_in_as_a_job() {
    let run = super::LocalRun {
        name: "moqui-devaide-x-1".into(),
        image: "busybox".into(),
        command: vec!["sh".into(), "-c".into(), "true".into()],
        labels: vec![("moqui.devaide.user".into(), "EX_ANN".into())],
        mounts: vec![super::LocalMount {
            source: "/home/ann/my-site".into(),
            target: "/workspace".into(),
            read_only: false,
        }],
        user: Some("1000:1000".into()),
        memory_mb: 4096,
        pids_limit: 1024,
        network_mode: "bridge".into(),
        ..super::LocalRun::default()
    };
    let hardening = Hardening::default();
    let body = super::local_body(&run, &hardening, super::Engine::Docker).unwrap();
    let host = &body["HostConfig"];
    assert_eq!(body["User"], "1000:1000");
    assert_eq!(body["WorkingDir"], "/workspace");
    assert_eq!(body["Cmd"], serde_json::json!(["sh", "-c", "true"]));
    assert!(
        body["Env"].as_array().unwrap().iter().any(|env| env == "HOME=/tmp"),
        "{body}"
    );
    assert_eq!(body["Labels"]["moqui.devaide.user"], "EX_ANN");
    assert_eq!(host["Mounts"][0]["Type"], "bind");
    assert_eq!(host["Mounts"][0]["Source"], "/home/ann/my-site");
    assert_eq!(host["Mounts"][0]["Target"], "/workspace");
    assert_eq!(host["Mounts"].as_array().unwrap().len(), 1, "{body}");
    assert!(
        host["Tmpfs"].get("/workspace").is_none() && host["Tmpfs"].get("/tmp").is_some(),
        "{body}"
    );
    assert_eq!(host["Privileged"], false);
    assert_eq!(host["CapDrop"], serde_json::json!(["ALL"]));
    assert_eq!(host["ReadonlyRootfs"], true);
    assert_eq!(host["NetworkMode"], "bridge");
    assert_eq!(host["Memory"], 4096_i64 * 1024 * 1024);
    assert!(host.get("UsernsMode").is_none() && host.get("CapAdd").is_none() && host.get("LogConfig").is_none());
    assert_eq!(host["SecurityOpt"], serde_json::json!(["no-new-privileges"]));
    let podman = super::local_body(&run, &hardening, super::Engine::Podman).unwrap();
    assert_eq!(podman["HostConfig"]["UsernsMode"], "keep-id");
    // a tree root owns runs as the conf's user, never root; an image's user is held to the default
    let as_root = super::LocalRun {
        user: Some("0:0".into()),
        ..run.clone()
    };
    assert_eq!(
        super::local_body(&as_root, &hardening, super::Engine::Docker).unwrap()["User"],
        "1000:1000"
    );
    let image_user = Hardening {
        user: None,
        ..Hardening::default()
    };
    let unowned = super::LocalRun { user: None, ..run };
    assert_eq!(
        super::local_body(&unowned, &image_user, super::Engine::Docker).unwrap()["User"],
        "1000:1000"
    );
}

/// What an agent's run adds: more mounts, each as it says, its limits and environment, and for a Chromium alone its seccomp
/// profile (the text on Docker, the file on Podman) with the one capability its sandbox needs.
#[test]
fn a_local_run_has_its_mounts_and_limits_and_a_chromium_alone_its_profile() {
    let profile = std::env::temp_dir().join(format!("local-run-seccomp-{}.json", std::process::id()));
    std::fs::write(&profile, "{\"defaultAction\":\"SCMP_ACT_ERRNO\"}").unwrap();
    let mount = |source: &str, target: &str, read_only| super::LocalMount {
        source: source.into(),
        target: target.into(),
        read_only,
    };
    let run = super::LocalRun {
        name: "moqui-agent-x-1".into(),
        image: "moqui-agent".into(),
        env: vec![("CI".into(), "true".into())],
        mounts: vec![
            mount("/runs/1", "/workspace", false),
            mount("/runs/moqui", "/usr/local/bin/moqui", true),
        ],
        memory_mb: 2048,
        cpus: 1.5,
        cpu_shares: 256,
        oom_score_adj: 500,
        pids_limit: 512,
        log_mb: 8,
        file_mb: 2,
        network_mode: "none".into(),
        chromium_seccomp: Some(profile.clone()),
        ..super::LocalRun::default()
    };
    let hardening = Hardening::default();
    let body = super::local_body(&run, &hardening, super::Engine::Docker).unwrap();
    let host = &body["HostConfig"];
    assert_eq!(host["Mounts"][0]["ReadOnly"], false);
    assert_eq!(host["Mounts"][1]["Target"], "/usr/local/bin/moqui");
    assert_eq!(host["Mounts"][1]["ReadOnly"], true);
    let env: Vec<&str> = body["Env"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|one| one.as_str())
        .collect();
    assert!(env.contains(&"HOME=/tmp") && env.contains(&"CI=true"), "{body}");
    assert_eq!(host["NanoCpus"], 1_500_000_000_i64);
    assert_eq!((&host["CpuShares"], &host["OomScoreAdj"]), (&256.into(), &500.into()));
    assert_eq!(host["NetworkMode"], "none");
    assert_eq!(host["LogConfig"]["Config"]["max-size"], "8m");
    assert_eq!(
        host["Ulimits"],
        serde_json::json!([
            {"Name": "core", "Soft": 1, "Hard": 1},
            {"Name": "fsize", "Soft": 2 * 1024 * 1024, "Hard": 2 * 1024 * 1024}
        ])
    );
    assert_eq!(host["CapDrop"], serde_json::json!(["ALL"]));
    assert_eq!(host["CapAdd"], serde_json::json!(["SYS_CHROOT"]));
    assert_eq!(
        host["SecurityOpt"],
        serde_json::json!(["no-new-privileges", "seccomp={\"defaultAction\":\"SCMP_ACT_ERRNO\"}"])
    );
    let podman = super::local_body(&run, &hardening, super::Engine::Podman).unwrap();
    assert_eq!(
        podman["HostConfig"]["SecurityOpt"][1],
        format!("seccomp={}", profile.display())
    );
    let plain = super::LocalRun {
        chromium_seccomp: None,
        mounts: Vec::new(),
        ..run.clone()
    };
    let body = super::local_body(&plain, &hardening, super::Engine::Docker).unwrap();
    assert!(body["HostConfig"].get("CapAdd").is_none(), "{body}");
    assert!(body["HostConfig"]["Tmpfs"].get("/workspace").is_some(), "{body}");
    std::fs::remove_file(&profile).unwrap();
    assert!(
        super::local_body(&run, &hardening, super::Engine::Docker).is_err(),
        "no profile, no run"
    );
}

/// An agent's build has the one volume it is given, at its own place. Any other is refused before the container starts: one it
/// was not given, its own at another place, and one that the engine made itself.
#[test]
fn a_run_has_no_volume_but_the_named_one_at_its_place() {
    let engine = moqui_lib::docker::fake::FakeEngine::docker();
    let host = engine.host();
    let volume = |name: &str, target: &str| super::LocalVolume {
        name: name.into(),
        target: target.into(),
        read_only: false,
    };
    let given = volume("moqui-agent-build-1", "/workspace/target");
    let run = super::LocalRun {
        name: "moqui-agent-x-2".into(),
        image: "moqui-agent".into(),
        volumes: vec![given.clone()],
        network_mode: "none".into(),
        ..super::LocalRun::default()
    };
    let id = super::start_local(&host, &run, &Hardening::default(), &|| false).unwrap();
    let made = &engine.containers()[&id].body["HostConfig"]["Mounts"];
    assert_eq!(
        made[0],
        serde_json::json!({"Type": "volume", "Source": given.name, "Target": given.target, "ReadOnly": false})
    );
    let allowed = [given];
    for (allowed, reason) in [
        (&[][..], "no run has a volume by itself"),
        (&[volume("moqui-agent-build-2", "/workspace/target")][..], "another's"),
        (&[volume("moqui-agent-build-1", "/workspace")][..], "elsewhere"),
    ] {
        let refused = super::check_made(&host, &id, "x", false, allowed).unwrap_err();
        assert!(refused.message().contains("/workspace/target"), "{reason}: {refused}");
    }
    super::check_made(&host, &id, "x", false, &allowed).unwrap();
}

/// A Podman start that met another one is tried once more, with nothing left of the first; any other failure is not, nor
/// Docker's; and one that its user's limits refuse goes on without them.
#[test]
fn a_podman_start_is_tried_again_only_for_what_passes() {
    let podman = moqui_lib::docker::fake::FakeEngine::podman();
    let start = |engine: &moqui_lib::docker::fake::FakeEngine, name: &str| {
        let run = super::LocalRun {
            name: name.into(),
            image: "moqui-agent".into(),
            network_mode: "none".into(),
            ..super::LocalRun::default()
        };
        super::start_local(&engine.host(), &run, &Hardening::default(), &|| false)
    };
    let made = |engine: &moqui_lib::docker::fake::FakeEngine| engine.containers_ever().len();
    let at_once = "crun: can't get final child's PID from pipe: EOF";
    podman.starts_fail(1, at_once);
    let id = start(&podman, "at-once").unwrap();
    assert_eq!(podman.containers().into_keys().collect::<Vec<_>>(), [id]);
    podman.starts_fail(2, at_once);
    assert!(start(&podman, "twice").is_err());
    assert_eq!(made(&podman), 4);
    podman.starts_fail(1, "no such file");
    assert!(start(&podman, "other").is_err());
    assert_eq!(made(&podman), 5, "not tried again");
    podman.starts_fail(
        1,
        "crun: setting rlimit type 4: operation not permitted: OCI permission denied",
    );
    let id = start(&podman, "limits").unwrap();
    assert_eq!(
        podman.containers()[&id].body["HostConfig"]["Ulimits"],
        serde_json::json!([])
    );
    let docker = moqui_lib::docker::fake::FakeEngine::docker();
    docker.starts_fail(1, at_once);
    assert!(start(&docker, "docker").is_err());
    assert_eq!((made(&docker), docker.containers().len()), (1, 0));
}
