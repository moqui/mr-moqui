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

//! Lightweight lab control-plane HTTP server for `kind-moqui-lab` (`mr-moqui-blue-0` / `mr-moqui-green-0`).
//!
//! Serves `/healthz`, `/readyz` (checking PostgreSQL TCP reachability), `/.well-known/moqui/agent-code`,
//! `GET /v1/cluster/status` (live in-cluster `HttpKubeClient` node/heavy/GPU inventory), and `POST /v1/drain`
//! (graceful 4307 blue/green rollout drain).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use moqui_kube::{HttpKubeClient, KubeApi, KubeConfig};
use serde_json::{json, Value};

const MAX_REQ: usize = 65_536;

struct ControlState {
    env: String,
    slot: String,
    pg_host: String,
    pg_port: u16,
    smithy_url: String,
    gpu_resources: Vec<String>,
    draining: AtomicBool,
    kube: Option<HttpKubeClient>,
}

impl ControlState {
    fn pg_reachable(&self) -> bool {
        let addr_str = format!("{}:{}", self.pg_host, self.pg_port);
        let Ok(mut addrs) = addr_str.to_socket_addrs() else {
            return false;
        };
        let Some(addr) = addrs.next() else {
            return false;
        };
        // limit: egress.server (single bounded readiness probe to Postgres)
        TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_ok()
    }

    fn handle(&self, method: &str, path: &str) -> (u16, Value) {
        match (method, path) {
            ("GET", "/healthz") => (
                200,
                json!({
                    "ok": true,
                    "service": "mr-moqui",
                    "env": self.env,
                    "slot": self.slot,
                }),
            ),
            ("GET", "/readyz") => {
                if self.draining.load(Ordering::Relaxed) {
                    return (503, json!({ "ready": false, "draining": true, "wsCloseCode": 4307 }));
                }
                let pg_ok = self.pg_reachable();
                if pg_ok {
                    (200, json!({ "ready": true, "slot": self.slot, "postgres": "reachable" }))
                } else {
                    (503, json!({ "ready": false, "slot": self.slot, "postgres": "unreachable" }))
                }
            }
            ("POST", "/v1/drain") => {
                self.draining.store(true, Ordering::Relaxed);
                (200, json!({ "draining": true, "slot": self.slot, "wsCloseCode": 4307 }))
            }
            ("GET", "/.well-known/moqui/agent-code") => (
                200,
                json!({
                    "protocol": moqui_code::PROTOCOL,
                    "env": self.env,
                    "slot": self.slot,
                    "wsPath": moqui_code::ENDPOINT,
                    "smithyBaseUrl": self.smithy_url,
                    "gpuResources": self.gpu_resources,
                }),
            ),
            ("GET", "/v1/cluster/status") => {
                let mut nodes_json = Vec::new();
                if let Some(kube) = &self.kube {
                    if let Ok(nodes) = kube.list_nodes() {
                        for n in nodes {
                            nodes_json.push(json!({
                                "name": n.name,
                                "uid": n.uid,
                                "ready": n.is_ready(),
                                "heavy": n.capacity.get("moqui.org/heavy"),
                                "gpus": n.allocatable_gpus(),
                            }));
                        }
                    }
                }
                (
                    200,
                    json!({
                        "env": self.env,
                        "slot": self.slot,
                        "postgresReachable": self.pg_reachable(),
                        "nodes": nodes_json,
                    }),
                )
            }
            _ => (404, json!({ "error": "not_found" })),
        }
    }
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_owned())
}

fn serve_conn(mut stream: TcpStream, state: &ControlState) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let Ok(n) = stream.read(&mut buf) else {
        return;
    };
    if n == 0 || n > MAX_REQ {
        return;
    }
    let head = String::from_utf8_lossy(&buf[..n]);
    let mut parts = head.lines().next().unwrap_or_default().split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/");
    let (status, payload) = state.handle(method, path);
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let body = payload.to_string();
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
}

fn main() {
    let port = env_or("MOQUI_HTTP_PORT", "8080");
    let kube = KubeConfig::from_in_cluster()
        .ok()
        .and_then(|c| HttpKubeClient::new(c).ok());
    let state = ControlState {
        env: env_or("MOQUI_ENV", "lab"),
        slot: env_or("MOQUI_SLOT", "blue"),
        pg_host: env_or("MOQUI_PG_HOST", "moqui-pg-rw.moqui-system.svc.cluster.local"),
        pg_port: env_or("MOQUI_PG_PORT", "5432").parse().unwrap_or(5432),
        smithy_url: env_or("MOQUI_SMITHY_BASE_URL", "http://mr-moqui.moqui-system.svc.cluster.local:8080/apps/smithy"),
        gpu_resources: env_or("MOQUI_GPU_RESOURCES", "nvidia.com/gpu,amd.com/gpu")
            .split(',')
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        draining: AtomicBool::new(false),
        kube,
    };
    let addr = format!("0.0.0.0:{port}");
    eprintln!("moqui-lab-control: listening on {addr} (slot={} pg={}:{})", state.slot, state.pg_host, state.pg_port);
    // limit: egress.server (bounded control-plane readiness & status listener)
    let listener = TcpListener::bind(&addr).expect("bind moqui-lab-control");
    for conn in listener.incoming().flatten() {
        serve_conn(conn, &state);
    }
}
