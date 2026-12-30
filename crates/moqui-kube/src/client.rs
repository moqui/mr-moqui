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

//! Kubernetes REST API client over workspace `reqwest` (rustls / aws-lc-rs).
//! Supports both in-cluster ServiceAccount auth and local kubeconfig (including `kind` client-cert mTLS).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KubeError {
    NotFound(String),
    Conflict(String),
    Forbidden(String),
    Config(String),
    Api(String),
}

impl fmt::Display for KubeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(m) => write!(f, "not found: {m}"),
            Self::Conflict(m) => write!(f, "conflict: {m}"),
            Self::Forbidden(m) => write!(f, "forbidden: {m}"),
            Self::Config(m) => write!(f, "kube config: {m}"),
            Self::Api(m) => write!(f, "kube api: {m}"),
        }
    }
}

impl std::error::Error for KubeError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeCondition {
    pub kind: String,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeTaint {
    pub key: String,
    pub value: Option<String>,
    pub effect: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeInfo {
    pub name: String,
    pub uid: String,
    pub labels: BTreeMap<String, String>,
    pub taints: Vec<NodeTaint>,
    pub conditions: Vec<NodeCondition>,
    pub capacity: BTreeMap<String, String>,
    pub allocatable: BTreeMap<String, String>,
}

impl NodeInfo {
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.conditions
            .iter()
            .any(|c| c.kind == "Ready" && c.status == "True")
    }

    #[must_use]
    pub fn has_pressure(&self) -> bool {
        self.conditions.iter().any(|c| {
            matches!(c.kind.as_str(), "MemoryPressure" | "DiskPressure" | "PIDPressure")
                && c.status == "True"
        })
    }

    #[must_use]
    pub fn has_taint(&self, key: &str, effect: &str) -> bool {
        self.taints.iter().any(|t| t.key == key && t.effect == effect)
    }

    /// Count of allocatable general-purpose GPUs on this node (D100).
    #[must_use]
    pub fn allocatable_gpus(&self) -> u32 {
        ["nvidia.com/gpu", "amd.com/gpu"]
            .iter()
            .filter_map(|k| self.allocatable.get(*k))
            .filter_map(|v| v.parse::<u32>().ok())
            .sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaseInfo {
    pub name: String,
    pub namespace: String,
    pub resource_version: String,
    pub holder_identity: Option<String>,
    pub lease_duration_seconds: i64,
    pub renew_time_ms: i64,
    pub lease_transitions: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PodSummary {
    pub name: String,
    pub namespace: String,
    pub uid: String,
    pub phase: String,
    pub node_name: Option<String>,
    pub terminating: bool,
    pub annotations: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PvInfo {
    pub name: String,
    pub local_path: Option<String>,
    pub affinity_nodes: Vec<String>,
}

/// Cluster API operations used by MR Moqui control plane and `moqui-capacity`.
pub trait KubeApi: Send + Sync {
    fn list_nodes(&self) -> Result<Vec<NodeInfo>, KubeError>;
    fn get_node(&self, name: &str) -> Result<Option<NodeInfo>, KubeError>;
    fn patch_node_status_capacity(&self, name: &str, resource: &str, quantity: &str) -> Result<(), KubeError>;
    fn patch_node_taints(&self, name: &str, taints: &[NodeTaint]) -> Result<(), KubeError>;
    fn patch_node_label(&self, name: &str, key: &str, value: Option<&str>) -> Result<(), KubeError>;

    fn get_lease(&self, namespace: &str, name: &str) -> Result<Option<LeaseInfo>, KubeError>;
    fn create_lease(&self, lease: &LeaseInfo) -> Result<LeaseInfo, KubeError>;
    fn replace_lease(&self, lease: &LeaseInfo) -> Result<LeaseInfo, KubeError>;

    fn list_pvs(&self) -> Result<Vec<PvInfo>, KubeError>;

    fn get_pod(&self, namespace: &str, name: &str) -> Result<Option<PodSummary>, KubeError>;
    fn list_pods(&self, namespace: &str, label_selector: Option<&str>) -> Result<Vec<PodSummary>, KubeError>;
    fn create_pod(
        &self,
        namespace: &str,
        manifest: &Value,
        dry_run: bool,
        impersonate_user: Option<&str>,
    ) -> Result<PodSummary, KubeError>;
    fn delete_pod(&self, namespace: &str, name: &str) -> Result<(), KubeError>;

    fn create_job(
        &self,
        namespace: &str,
        manifest: &Value,
        dry_run: bool,
        impersonate_user: Option<&str>,
    ) -> Result<Value, KubeError>;
    fn get_job(&self, namespace: &str, name: &str) -> Result<Option<Value>, KubeError>;
    fn delete_job(&self, namespace: &str, name: &str) -> Result<(), KubeError>;

    fn create_secret(&self, namespace: &str, manifest: &Value) -> Result<Value, KubeError>;
    fn get_secret(&self, namespace: &str, name: &str) -> Result<Option<Value>, KubeError>;
    fn delete_secret(&self, namespace: &str, name: &str) -> Result<(), KubeError>;
}

/// Connection configuration for a Kubernetes API server.
#[derive(Clone)]
pub struct KubeConfig {
    pub server: String,
    pub ca_pem: Vec<u8>,
    pub bearer_token: Option<String>,
    pub client_cert_pem: Option<Vec<u8>>,
    pub client_key_pem: Option<Vec<u8>>,
}

impl fmt::Debug for KubeConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KubeConfig")
            .field("server", &self.server)
            .field("has_token", &self.bearer_token.is_some())
            .field("has_client_cert", &self.client_cert_pem.is_some())
            .finish()
    }
}

impl KubeConfig {
    /// Load in-cluster ServiceAccount configuration.
    pub fn from_in_cluster() -> Result<Self, KubeError> {
        let host = std::env::var("KUBERNETES_SERVICE_HOST")
            .map_err(|_| KubeError::Config("KUBERNETES_SERVICE_HOST not set".into()))?;
        let port = std::env::var("KUBERNETES_SERVICE_PORT")
            .map_err(|_| KubeError::Config("KUBERNETES_SERVICE_PORT not set".into()))?;
        let sa_dir = Path::new("/var/run/secrets/kubernetes.io/serviceaccount");
        let ca_pem = fs::read(sa_dir.join("ca.crt"))
            .map_err(|e| KubeError::Config(format!("read serviceaccount ca.crt: {e}")))?;
        let token = fs::read_to_string(sa_dir.join("token"))
            .map_err(|e| KubeError::Config(format!("read serviceaccount token: {e}")))?
            .trim()
            .to_owned();
        let host_fmt = if host.contains(':') { format!("[{host}]") } else { host };
        Ok(Self {
            server: format!("https://{host_fmt}:{port}"),
            ca_pem,
            bearer_token: Some(token),
            client_cert_pem: None,
            client_key_pem: None,
        })
    }

    /// Load configuration from a standard kubeconfig YAML file (supports `kind` client-cert mTLS and bearer tokens).
    pub fn from_kubeconfig_file(path: &Path, context_override: Option<&str>) -> Result<Self, KubeError> {
        let text = fs::read_to_string(path)
            .map_err(|e| KubeError::Config(format!("read kubeconfig {}: {e}", path.display())))?;
        Self::from_kubeconfig_yaml(&text, context_override)
    }

    /// Parse a kubeconfig YAML document for the selected (or `current-context`) cluster & user.
    pub fn from_kubeconfig_yaml(text: &str, context_override: Option<&str>) -> Result<Self, KubeError> {
        let mut current_context: Option<String> = None;
        let mut clusters: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut contexts: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut users: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();

        let mut section = "";
        let mut cur_name: Option<String> = None;
        let mut pending: BTreeMap<String, String> = BTreeMap::new();

        let flush = |section: &str,
                     name: &mut Option<String>,
                     fields: &mut BTreeMap<String, String>,
                     clusters: &mut BTreeMap<String, BTreeMap<String, String>>,
                     contexts: &mut BTreeMap<String, BTreeMap<String, String>>,
                     users: &mut BTreeMap<String, BTreeMap<String, String>>| {
            if let Some(n) = name.take() {
                let map = std::mem::take(fields);
                match section {
                    "clusters" => {
                        clusters.insert(n, map);
                    }
                    "contexts" => {
                        contexts.insert(n, map);
                    }
                    "users" => {
                        users.insert(n, map);
                    }
                    _ => {}
                }
            } else {
                fields.clear();
            }
        };

        for raw_line in text.lines() {
            let line = raw_line.trim_end();
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            if indent == 0 && !trimmed.starts_with("- ") {
                flush(
                    section,
                    &mut cur_name,
                    &mut pending,
                    &mut clusters,
                    &mut contexts,
                    &mut users,
                );
                if let Some(val) = trimmed.strip_prefix("current-context:") {
                    current_context = Some(unquote(val.trim()));
                    section = "";
                } else if trimmed == "clusters:" {
                    section = "clusters";
                } else if trimmed == "contexts:" {
                    section = "contexts";
                } else if trimmed == "users:" {
                    section = "users";
                } else {
                    section = "";
                }
                continue;
            }
            if trimmed.starts_with("- ") {
                flush(
                    section,
                    &mut cur_name,
                    &mut pending,
                    &mut clusters,
                    &mut contexts,
                    &mut users,
                );
                let after = trimmed.strip_prefix("- ").unwrap_or("").trim();
                if let Some((k, v)) = after.split_once(':') {
                    let k = k.trim();
                    let v = unquote(v.trim());
                    if k == "name" {
                        cur_name = Some(v);
                    } else if !v.is_empty() {
                        pending.insert(k.to_string(), v);
                    }
                }
                continue;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let k = k.trim();
                let v = unquote(v.trim());
                if k == "name" && indent <= 4 {
                    cur_name = Some(v);
                } else if !v.is_empty() {
                    pending.insert(k.to_string(), v);
                }
            }
        }
        flush(
            section,
            &mut cur_name,
            &mut pending,
            &mut clusters,
            &mut contexts,
            &mut users,
        );

        let ctx_name = context_override
            .map(ToOwned::to_owned)
            .or(current_context)
            .ok_or_else(|| KubeError::Config("no current-context in kubeconfig".into()))?;
        let ctx = contexts
            .get(&ctx_name)
            .ok_or_else(|| KubeError::Config(format!("context {ctx_name:?} not found in kubeconfig")))?;
        let cluster_name = ctx
            .get("cluster")
            .ok_or_else(|| KubeError::Config(format!("context {ctx_name:?} has no cluster")))?;
        let user_name = ctx
            .get("user")
            .ok_or_else(|| KubeError::Config(format!("context {ctx_name:?} has no user")))?;
        let cluster = clusters
            .get(cluster_name)
            .ok_or_else(|| KubeError::Config(format!("cluster {cluster_name:?} not found")))?;
        let user = users
            .get(user_name)
            .ok_or_else(|| KubeError::Config(format!("user {user_name:?} not found")))?;

        let server = cluster
            .get("server")
            .ok_or_else(|| KubeError::Config(format!("cluster {cluster_name:?} has no server")))?
            .trim_end_matches('/')
            .to_owned();
        let ca_pem = if let Some(b64) = cluster.get("certificate-authority-data") {
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| KubeError::Config(format!("decode certificate-authority-data: {e}")))?
        } else if let Some(path) = cluster.get("certificate-authority") {
            fs::read(path).map_err(|e| KubeError::Config(format!("read CA {path}: {e}")))?
        } else {
            return Err(KubeError::Config("cluster has no certificate-authority(-data)".into()));
        };

        let bearer_token = user.get("token").cloned();
        let client_cert_pem = if let Some(b64) = user.get("client-certificate-data") {
            Some(
                base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| KubeError::Config(format!("decode client-certificate-data: {e}")))?,
            )
        } else if let Some(path) = user.get("client-certificate") {
            Some(fs::read(path).map_err(|e| KubeError::Config(format!("read client cert {path}: {e}")))?)
        } else {
            None
        };
        let client_key_pem = if let Some(b64) = user.get("client-key-data") {
            Some(
                base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| KubeError::Config(format!("decode client-key-data: {e}")))?,
            )
        } else if let Some(path) = user.get("client-key") {
            Some(fs::read(path).map_err(|e| KubeError::Config(format!("read client key {path}: {e}")))?)
        } else {
            None
        };

        Ok(Self {
            server,
            ca_pem,
            bearer_token,
            client_cert_pem,
            client_key_pem,
        })
    }

    /// Auto-detect: try in-cluster first, then `$KUBECONFIG` / `$HOME/.kube/config`.
    pub fn detect(context_override: Option<&str>) -> Result<Self, KubeError> {
        if context_override.is_none() && std::env::var("KUBERNETES_SERVICE_HOST").is_ok() {
            return Self::from_in_cluster();
        }
        let path = if let Ok(p) = std::env::var("KUBECONFIG") {
            p.split(':').next().unwrap_or(&p).to_owned()
        } else {
            let home = std::env::var("HOME").map_err(|_| KubeError::Config("HOME not set".into()))?;
            format!("{home}/.kube/config")
        };
        Self::from_kubeconfig_file(Path::new(&path), context_override)
    }
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if (s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')) {
        s[1..s.len() - 1].to_owned()
    } else {
        s.to_owned()
    }
}

/// Blocking HTTP/TLS Kubernetes API client on `reqwest` + `rustls` (aws-lc-rs).
pub struct HttpKubeClient {
    server: String,
    http: Client,
    bearer_token: Option<String>,
}

impl HttpKubeClient {
    pub fn new(config: KubeConfig) -> Result<Self, KubeError> {
        let ca = reqwest::Certificate::from_pem(&config.ca_pem)
            .map_err(|e| KubeError::Config(format!("invalid CA PEM: {e}")))?;
        let mut builder = Client::builder()
            .tls_certs_only([ca])
            .timeout(Duration::from_secs(30));

        if let (Some(cert), Some(key)) = (&config.client_cert_pem, &config.client_key_pem) {
            let mut combined = Vec::with_capacity(cert.len() + key.len() + 2);
            combined.extend_from_slice(cert);
            if !combined.ends_with(b"\n") {
                combined.push(b'\n');
            }
            combined.extend_from_slice(key);
            let identity = reqwest::Identity::from_pem(&combined)
                .map_err(|e| KubeError::Config(format!("invalid client cert/key PEM: {e}")))?;
            builder = builder.identity(identity);
        }

        let http = builder
            .build()
            .map_err(|e| KubeError::Config(format!("build reqwest client: {e}")))?;
        Ok(Self {
            server: config.server,
            http,
            bearer_token: config.bearer_token,
        })
    }

    fn auth(&self, mut req: RequestBuilder, impersonate_user: Option<&str>) -> Result<RequestBuilder, KubeError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(tok) = &self.bearer_token {
            let val = HeaderValue::from_str(&format!("Bearer {tok}"))
                .map_err(|e| KubeError::Config(format!("invalid bearer token: {e}")))?;
            headers.insert(AUTHORIZATION, val);
        }
        if let Some(user) = impersonate_user {
            let val = HeaderValue::from_str(user)
                .map_err(|e| KubeError::Config(format!("invalid impersonate user: {e}")))?;
            headers.insert("Impersonate-User", val);
        }
        req = req.headers(headers);
        Ok(req)
    }

    fn send_json(&self, req: RequestBuilder) -> Result<Value, KubeError> {
        let resp = req.send().map_err(|e| KubeError::Api(e.to_string()))?;
        let status = resp.status();
        let body = resp.text().map_err(|e| KubeError::Api(e.to_string()))?;
        if status.is_success() {
            return serde_json::from_str(&body)
                .map_err(|e| KubeError::Api(format!("decode json ({status}): {e}")));
        }
        let msg = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v["message"].as_str().map(ToOwned::to_owned))
            .unwrap_or(body);
        match status.as_u16() {
            404 => Err(KubeError::NotFound(msg)),
            409 => Err(KubeError::Conflict(msg)),
            403 => Err(KubeError::Forbidden(msg)),
            code => Err(KubeError::Api(format!("HTTP {code}: {msg}"))),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server)
    }
}

fn parse_string_map(v: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            if let Some(s) = val.as_str() {
                out.insert(k.clone(), s.to_owned());
            }
        }
    }
    out
}

fn parse_node(v: &Value) -> NodeInfo {
    let meta = &v["metadata"];
    let taints = v["spec"]["taints"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|t| NodeTaint {
                    key: t["key"].as_str().unwrap_or_default().to_owned(),
                    value: t["value"].as_str().map(ToOwned::to_owned),
                    effect: t["effect"].as_str().unwrap_or_default().to_owned(),
                })
                .collect()
        })
        .unwrap_or_default();
    let conditions = v["status"]["conditions"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|c| NodeCondition {
                    kind: c["type"].as_str().unwrap_or_default().to_owned(),
                    status: c["status"].as_str().unwrap_or_default().to_owned(),
                })
                .collect()
        })
        .unwrap_or_default();
    NodeInfo {
        name: meta["name"].as_str().unwrap_or_default().to_owned(),
        uid: meta["uid"].as_str().unwrap_or_default().to_owned(),
        labels: parse_string_map(&meta["labels"]),
        taints,
        conditions,
        capacity: parse_string_map(&v["status"]["capacity"]),
        allocatable: parse_string_map(&v["status"]["allocatable"]),
    }
}

fn parse_pod(v: &Value) -> PodSummary {
    let meta = &v["metadata"];
    PodSummary {
        name: meta["name"].as_str().unwrap_or_default().to_owned(),
        namespace: meta["namespace"].as_str().unwrap_or_default().to_owned(),
        uid: meta["uid"].as_str().unwrap_or_default().to_owned(),
        phase: v["status"]["phase"].as_str().unwrap_or_default().to_owned(),
        node_name: v["spec"]["nodeName"].as_str().map(ToOwned::to_owned),
        terminating: !meta["deletionTimestamp"].is_null(),
        annotations: parse_string_map(&meta["annotations"]),
    }
}

fn parse_rfc3339_ms(s: &str) -> i64 {
    s.parse::<jiff::Timestamp>()
        .map(|ts| ts.as_millisecond())
        .unwrap_or(0)
}

fn format_micro_time(ms: i64) -> String {
    let ts = jiff::Timestamp::from_millisecond(ms).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let secs = ts.as_second();
    let subsec_micros = (ts.subsec_nanosecond() / 1_000).unsigned_abs();
    let base = jiff::Timestamp::from_second(secs)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_string();
    let prefix = base.strip_suffix('Z').unwrap_or(&base);
    format!("{prefix}.{subsec_micros:06}Z")
}

fn parse_lease(v: &Value) -> LeaseInfo {
    let meta = &v["metadata"];
    let spec = &v["spec"];
    LeaseInfo {
        name: meta["name"].as_str().unwrap_or_default().to_owned(),
        namespace: meta["namespace"].as_str().unwrap_or_default().to_owned(),
        resource_version: meta["resourceVersion"].as_str().unwrap_or_default().to_owned(),
        holder_identity: spec["holderIdentity"].as_str().map(ToOwned::to_owned),
        lease_duration_seconds: spec["leaseDurationSeconds"].as_i64().unwrap_or(15),
        renew_time_ms: spec["renewTime"].as_str().map(parse_rfc3339_ms).unwrap_or(0),
        lease_transitions: spec["leaseTransitions"].as_i64().unwrap_or(0),
    }
}

fn lease_to_json(lease: &LeaseInfo) -> Value {
    let mut meta = json!({
        "name": lease.name,
        "namespace": lease.namespace,
    });
    if !lease.resource_version.is_empty() {
        meta["resourceVersion"] = Value::from(lease.resource_version.as_str());
    }
    let renew = format_micro_time(lease.renew_time_ms);
    json!({
        "apiVersion": "coordination.k8s.io/v1",
        "kind": "Lease",
        "metadata": meta,
        "spec": {
            "holderIdentity": lease.holder_identity,
            "leaseDurationSeconds": lease.lease_duration_seconds,
            "acquireTime": renew,
            "renewTime": renew,
            "leaseTransitions": lease.lease_transitions,
        }
    })
}

fn parse_pv(v: &Value) -> PvInfo {
    let local_path = v["spec"]["local"]["path"].as_str().map(ToOwned::to_owned);
    let mut affinity_nodes = Vec::new();
    if let Some(terms) = v["spec"]["nodeAffinity"]["required"]["nodeSelectorTerms"].as_array() {
        for term in terms {
            if let Some(exprs) = term["matchExpressions"].as_array() {
                for expr in exprs {
                    if expr["key"].as_str() == Some("kubernetes.io/hostname") {
                        if let Some(vals) = expr["values"].as_array() {
                            for val in vals {
                                if let Some(s) = val.as_str() {
                                    affinity_nodes.push(s.to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    PvInfo {
        name: v["metadata"]["name"].as_str().unwrap_or_default().to_owned(),
        local_path,
        affinity_nodes,
    }
}

impl KubeApi for HttpKubeClient {
    fn list_nodes(&self) -> Result<Vec<NodeInfo>, KubeError> {
        let req = self.auth(self.http.get(self.url("/api/v1/nodes")), None)?;
        let body = self.send_json(req)?;
        Ok(body["items"]
            .as_array()
            .map(|items| items.iter().map(parse_node).collect())
            .unwrap_or_default())
    }

    fn get_node(&self, name: &str) -> Result<Option<NodeInfo>, KubeError> {
        let req = self.auth(self.http.get(self.url(&format!("/api/v1/nodes/{name}"))), None)?;
        match self.send_json(req) {
            Ok(v) => Ok(Some(parse_node(&v))),
            Err(KubeError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn patch_node_status_capacity(&self, name: &str, resource: &str, quantity: &str) -> Result<(), KubeError> {
        let escaped = resource.replace('~', "~0").replace('/', "~1");
        let patch = json!([{
            "op": "add",
            "path": format!("/status/capacity/{escaped}"),
            "value": quantity,
        }]);
        let req = self
            .auth(
                self.http.patch(self.url(&format!("/api/v1/nodes/{name}/status"))),
                None,
            )?
            .header(CONTENT_TYPE, "application/json-patch+json")
            .json(&patch);
        self.send_json(req).map(drop)
    }

    fn patch_node_taints(&self, name: &str, taints: &[NodeTaint]) -> Result<(), KubeError> {
        let arr: Vec<Value> = taints
            .iter()
            .map(|t| {
                let mut obj = json!({ "key": t.key, "effect": t.effect });
                if let Some(v) = &t.value {
                    obj["value"] = Value::from(v.as_str());
                }
                obj
            })
            .collect();
        let patch = json!({ "spec": { "taints": arr } });
        let req = self
            .auth(self.http.patch(self.url(&format!("/api/v1/nodes/{name}"))), None)?
            .header(CONTENT_TYPE, "application/merge-patch+json")
            .json(&patch);
        self.send_json(req).map(drop)
    }

    fn patch_node_label(&self, name: &str, key: &str, value: Option<&str>) -> Result<(), KubeError> {
        let val = match value {
            Some(v) => Value::from(v),
            None => Value::Null,
        };
        let patch = json!({ "metadata": { "labels": { key: val } } });
        let req = self
            .auth(self.http.patch(self.url(&format!("/api/v1/nodes/{name}"))), None)?
            .header(CONTENT_TYPE, "application/merge-patch+json")
            .json(&patch);
        self.send_json(req).map(drop)
    }

    fn get_lease(&self, namespace: &str, name: &str) -> Result<Option<LeaseInfo>, KubeError> {
        let path = format!("/apis/coordination.k8s.io/v1/namespaces/{namespace}/leases/{name}");
        let req = self.auth(self.http.get(self.url(&path)), None)?;
        match self.send_json(req) {
            Ok(v) => Ok(Some(parse_lease(&v))),
            Err(KubeError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn create_lease(&self, lease: &LeaseInfo) -> Result<LeaseInfo, KubeError> {
        let path = format!("/apis/coordination.k8s.io/v1/namespaces/{}/leases", lease.namespace);
        let req = self
            .auth(self.http.post(self.url(&path)), None)?
            .json(&lease_to_json(lease));
        self.send_json(req).map(|v| parse_lease(&v))
    }

    fn replace_lease(&self, lease: &LeaseInfo) -> Result<LeaseInfo, KubeError> {
        let path = format!(
            "/apis/coordination.k8s.io/v1/namespaces/{}/leases/{}",
            lease.namespace, lease.name
        );
        let req = self
            .auth(self.http.put(self.url(&path)), None)?
            .json(&lease_to_json(lease));
        self.send_json(req).map(|v| parse_lease(&v))
    }

    fn list_pvs(&self) -> Result<Vec<PvInfo>, KubeError> {
        let req = self.auth(self.http.get(self.url("/api/v1/persistentvolumes")), None)?;
        let body = self.send_json(req)?;
        Ok(body["items"]
            .as_array()
            .map(|items| items.iter().map(parse_pv).collect())
            .unwrap_or_default())
    }

    fn get_pod(&self, namespace: &str, name: &str) -> Result<Option<PodSummary>, KubeError> {
        let path = format!("/api/v1/namespaces/{namespace}/pods/{name}");
        let req = self.auth(self.http.get(self.url(&path)), None)?;
        match self.send_json(req) {
            Ok(v) => Ok(Some(parse_pod(&v))),
            Err(KubeError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn list_pods(&self, namespace: &str, label_selector: Option<&str>) -> Result<Vec<PodSummary>, KubeError> {
        let mut path = format!("/api/v1/namespaces/{namespace}/pods");
        if let Some(sel) = label_selector {
            path.push_str("?labelSelector=");
            path.push_str(sel);
        }
        let req = self.auth(self.http.get(self.url(&path)), None)?;
        let body = self.send_json(req)?;
        Ok(body["items"]
            .as_array()
            .map(|items| items.iter().map(parse_pod).collect())
            .unwrap_or_default())
    }

    fn create_pod(
        &self,
        namespace: &str,
        manifest: &Value,
        dry_run: bool,
        impersonate_user: Option<&str>,
    ) -> Result<PodSummary, KubeError> {
        let mut path = format!("/api/v1/namespaces/{namespace}/pods");
        if dry_run {
            path.push_str("?dryRun=All");
        }
        let req = self
            .auth(self.http.post(self.url(&path)), impersonate_user)?
            .json(manifest);
        self.send_json(req).map(|v| parse_pod(&v))
    }

    fn delete_pod(&self, namespace: &str, name: &str) -> Result<(), KubeError> {
        let path = format!("/api/v1/namespaces/{namespace}/pods/{name}");
        let req = self.auth(self.http.delete(self.url(&path)), None)?;
        match self.send_json(req) {
            Ok(_) | Err(KubeError::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn create_job(
        &self,
        namespace: &str,
        manifest: &Value,
        dry_run: bool,
        impersonate_user: Option<&str>,
    ) -> Result<Value, KubeError> {
        let mut path = format!("/apis/batch/v1/namespaces/{namespace}/jobs");
        if dry_run {
            path.push_str("?dryRun=All");
        }
        let req = self
            .auth(self.http.post(self.url(&path)), impersonate_user)?
            .json(manifest);
        self.send_json(req)
    }

    fn get_job(&self, namespace: &str, name: &str) -> Result<Option<Value>, KubeError> {
        let path = format!("/apis/batch/v1/namespaces/{namespace}/jobs/{name}");
        let req = self.auth(self.http.get(self.url(&path)), None)?;
        match self.send_json(req) {
            Ok(v) => Ok(Some(v)),
            Err(KubeError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn delete_job(&self, namespace: &str, name: &str) -> Result<(), KubeError> {
        let path = format!("/apis/batch/v1/namespaces/{namespace}/jobs/{name}?propagationPolicy=Background");
        let req = self.auth(self.http.delete(self.url(&path)), None)?;
        match self.send_json(req) {
            Ok(_) | Err(KubeError::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn create_secret(&self, namespace: &str, manifest: &Value) -> Result<Value, KubeError> {
        let path = format!("/api/v1/namespaces/{namespace}/secrets");
        let req = self.auth(self.http.post(self.url(&path)), None)?.json(manifest);
        self.send_json(req)
    }

    fn get_secret(&self, namespace: &str, name: &str) -> Result<Option<Value>, KubeError> {
        let path = format!("/api/v1/namespaces/{namespace}/secrets/{name}");
        let req = self.auth(self.http.get(self.url(&path)), None)?;
        match self.send_json(req) {
            Ok(v) => Ok(Some(v)),
            Err(KubeError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn delete_secret(&self, namespace: &str, name: &str) -> Result<(), KubeError> {
        let path = format!("/api/v1/namespaces/{namespace}/secrets/{name}");
        let req = self.auth(self.http.delete(self.url(&path)), None)?;
        match self.send_json(req) {
            Ok(_) | Err(KubeError::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }
}
