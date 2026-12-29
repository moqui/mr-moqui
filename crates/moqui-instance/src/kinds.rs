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

//! The instance kinds (plans/archive/Vault-Instances.md §4.1, §4.2): `mr-moqui`, `postgres`, `mysql`, `opensearch` and `ml-helper`. A kind's
//! rows (`InstanceKind` with its env, volume, host config, secret and dependency rows, framework/data/
//! InstanceTypeData.xml) say what its container is made of; this module turns an instance's rows into the container
//! that stays ([`ContainerSpec`]), with each secret a file under `/run/secrets` and the image's `*_FILE` setting naming
//! it. What a database kind does on a server is [`crate::database`].
//!
//! OpenSearch reads no `*_FILE` setting, so its entrypoint is wrapped: a shell reads the admin password from its file
//! into the setting the image's demo security configuration takes and starts the image's entrypoint. The value is in
//! no container's environment, labels or command (`docker inspect` shows none), though the OpenSearch process is
//! started with it in its own environment, as the image requires.

use std::collections::BTreeMap;
use std::time::Duration;

use moqui_lib::docker::{
    ContainerSpec, Gpu, HealthCheck, Mount, MountKind, PortBinding, RestartPolicy, SecretFile, SECRETS_DIR,
};
use moqui_lib::error::Error as LibError;

use zeroize::Zeroizing;

use crate::common::fail;

/// The file a database instance's TLS certificate is given as, beside its key (the kind's `tls` secret, `tls.key`), which
/// its kind's command names. The certificate is public: on the instance's row (`AppInstance.tlsCertificate`), not in the
/// vault.
pub const TLS_CERT_FILE: &str = "tls.crt";
/// The file an instance's database's certificate is given as: what its datasource trusts in place of the public
/// authorities ([`DATABASE_CA_SETTING`]), and checks the server's name against (verify-full, the default).
pub const DATABASE_CA_FILE: &str = "db-ca.crt";
/// The setting that names [`DATABASE_CA_FILE`] to an mr-moqui instance's transactional datasource.
pub const DATABASE_CA_SETTING: &str = "moqui_conf__entity_facade__datasource__TRANSACTIONAL__sslrootcert";

/// A database instance's TLS key pair, made at its provision: a new ECDSA P-256 key, and a certificate it signs itself
/// for `name`, the instance's name on the environment's network, which its clients connect to and check
/// (verify-full against this certificate alone). The key as PKCS#8 PEM, and the certificate as PEM.
///
/// # Errors
///
/// When the key cannot be made, or `name` is not a name a certificate holds.
pub fn tls_key_pair(name: &str) -> Result<(Zeroizing<String>, String), LibError> {
    instance_key_pair(name, false)
}

/// A helper can also be reached by a published loopback port. Keep database certificates name-only.
pub(crate) fn instance_key_pair(name: &str, helper: bool) -> Result<(Zeroizing<String>, String), LibError> {
    let mut names = vec![name.to_string()];
    if helper {
        names.push("127.0.0.1".to_string());
    }
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
        .map_err(|err| fail(format!("a TLS key for {name}: {err}")))?;
    let mut params =
        rcgen::CertificateParams::new(names).map_err(|err| fail(format!("a TLS certificate for {name}: {err}")))?;
    params.distinguished_name.push(rcgen::DnType::CommonName, name);
    let certificate = params
        .self_signed(&key)
        .map_err(|err| fail(format!("a TLS certificate for {name}: {err}")))?;
    Ok((
        Zeroizing::new(pem("PRIVATE KEY", &key.serialize_der())),
        pem("CERTIFICATE", certificate.der()),
    ))
}

/// PEM of `der` under `label`, in lines of 64 (the workspace's rcgen has no pem feature).
fn pem(label: &str, der: &[u8]) -> String {
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(der);
    let mut text = format!("-----BEGIN {label}-----\n");
    for line in encoded.as_bytes().chunks(64) {
        text.push_str(std::str::from_utf8(line).unwrap_or_default());
        text.push('\n');
    }
    text.push_str(&format!("-----END {label}-----\n"));
    text
}

/// The file an mr-moqui instance's one-time pairing token is given as (§4.2, §4.4); the manager link (M2) reads it.
pub const PAIRING_TOKEN_FILE: &str = "moqui-pairing-token";
/// How long a pairing token works (§4.2): 15 minutes.
pub const PAIRING_TOKEN_MINUTES: i64 = 15;
/// The placeholders a kind's env and volume templates may hold (`${name}`); nothing else is expanded.
pub const PLACEHOLDERS: &[&str] = &[
    "appInstanceId",
    "instanceName",
    "hostName",
    "databaseConf",
    "databaseHost",
    "databasePort",
    "databaseName",
    "databaseUser",
    "searchBackend",
    "searchUrl",
    "secretsDir",
];

/// Fills a template's `${name}` placeholders from `values`; a placeholder that is not one of [`PLACEHOLDERS`] is
/// refused, so no template runs anything (the Java templates were Groovy).
pub fn expand(template: &str, values: &BTreeMap<&str, String>) -> Result<String, LibError> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once("${") {
        out.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            return Err(fail(format!("The template {template:?} has a ${{ with no }}")));
        };
        if !PLACEHOLDERS.contains(&name) {
            return Err(fail(format!(
                "The template {template:?} names ${{{name}}}, which is not one of {}",
                PLACEHOLDERS.join(", ")
            )));
        }
        out.push_str(values.get(name).map_or("", String::as_str));
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}

/// A credential for a secret of `kind`: [`crate::common::new_credential`], with what OpenSearch's password rule asks
/// beside (an upper and a lower case letter, a digit and another character).
pub fn credential_for(kind: &str) -> Zeroizing<String> {
    let mut credential = crate::common::new_credential();
    if kind == "opensearch" {
        credential.push_str("-aA1");
    }
    credential
}

/// What an instance's container is made of: its rows, read by the provision.
#[derive(Debug, Default)]
pub struct ContainerInput {
    pub kind: String,
    pub name: String,
    pub image: String,
    pub pull: bool,
    pub env: Vec<(String, String)>,
    /// Each mount point with its volume's name.
    pub volumes: Vec<(String, String)>,
    /// The host config rows, by name: RestartPolicy, HealthCmd, User, and Cmd (the command, its words split on white
    /// space, when not the image's).
    pub host_config: BTreeMap<String, String>,
    pub labels: Vec<(String, String)>,
    pub network: Option<String>,
    pub container_port: Option<u16>,
    pub host_port: Option<u16>,
    /// The host's address a published port listens on (loopback for a host that is this machine).
    pub host_ip: Option<String>,
    /// `uid:gid` the secret files are owned by.
    pub run_as: Option<String>,
    /// The secret files: each file's name, the image's setting that names it (if any), and its value.
    pub secrets: Vec<(String, Option<String>, Zeroizing<Vec<u8>>)>,
    /// This server's model store, for the ML helper whose `ModelStore` is `server` ([`server_models`]).
    pub models: Option<String>,
}

/// This server's model store (`ml@models-location`), which its local helper in a container reads. Its path comes from
/// the conf alone, never from a row or a caller.
///
/// # Errors
///
/// The store is not a directory yet.
pub(crate) fn server_models() -> Result<String, LibError> {
    let factory = moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().clone())
        .ok_or_else(|| fail("No server context"))?;
    let location = moqui_core::context::conf_env::setting("ml@models-location");
    let location = Some(location.trim())
        .filter(|text| !text.is_empty())
        .unwrap_or("models");
    let path = factory.runtime_dir().join(location);
    path.canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .and_then(|path| path.to_str().map(str::to_string))
        .ok_or_else(|| fail("The model store (ml@models-location) is not there: download a model first"))
}

/// Parse a helper GPU setting. The driver derives the vendor-specific paths and requests.
pub(crate) fn helper_gpu(value: &str) -> Result<Option<Gpu>, LibError> {
    let invalid = || fail("Helper GPU must be empty, nvidia:all, nvidia:0,1 or render:128:105 (node and group)");
    match value.trim() {
        "" => Ok(None),
        "nvidia:all" => Ok(Some(Gpu::Nvidia(Vec::new()))),
        value if value.starts_with("nvidia:") => {
            let mut ids = Vec::new();
            for id in value[7..].split(',') {
                let id = id.parse::<u16>().map_err(|_| invalid())?;
                if ids.contains(&id) || ids.len() >= 32 {
                    return Err(invalid());
                }
                ids.push(id);
            }
            Ok(Some(Gpu::Nvidia(ids)))
        }
        value if value.starts_with("render:") => {
            let value = &value[7..];
            let keep_id = value.ends_with(":keep-id");
            let value = value.strip_suffix(":keep-id").unwrap_or(value);
            let (node, group) = value.split_once(':').ok_or_else(invalid)?;
            let node = node.parse::<u8>().map_err(|_| invalid())?;
            let group = group.parse::<u32>().map_err(|_| invalid())?;
            if node < 128 || group == 0 || group == u32::MAX {
                return Err(invalid());
            }
            Ok(Some(Gpu::Render { node, group, keep_id }))
        }
        _ => Err(invalid()),
    }
}

/// The container that stays for `input`: settings that are not secret, each secret a file owned by the kind's user
/// (0400) and named by its `*_FILE` setting, the volumes, the environment's network, the published port, the restart
/// policy and health check. [`ContainerSpec::check`] refuses it, before anything is sent, when a secret's value is in
/// its environment, labels, command or entrypoint.
pub fn container_spec(input: ContainerInput) -> Result<ContainerSpec, LibError> {
    let (uid, gid) = match input.run_as.as_deref().and_then(|run_as| run_as.split_once(':')) {
        Some((uid, gid)) => (
            uid.trim()
                .parse()
                .map_err(|_| fail(format!("runAsUser {uid}:{gid} is not uid:gid")))?,
            gid.trim()
                .parse()
                .map_err(|_| fail(format!("runAsUser {uid}:{gid} is not uid:gid")))?,
        ),
        None => (0, 0),
    };
    let mut env = input.env;
    let mut secrets = Vec::with_capacity(input.secrets.len());
    for (file, setting, bytes) in input.secrets {
        let path = format!("{SECRETS_DIR}/{file}");
        if let Some(setting) = setting.filter(|setting| !setting.is_empty()) {
            env.retain(|(name, _)| *name != setting);
            env.push((setting, path));
        }
        secrets.push(SecretFile::new(file, bytes, uid, gid));
    }
    let mut mounts: Vec<Mount> = input
        .volumes
        .into_iter()
        .map(|(target, source)| Mount {
            kind: MountKind::Volume,
            source,
            target,
            read_only: false,
        })
        .collect();
    let mut gpu = None;
    if input.kind == "ml-helper" {
        gpu = helper_gpu(input.host_config.get("Gpu").map_or("", String::as_str))?;
        // Override a CUDA base image's default "all" even on a host where the NVIDIA
        // runtime runs by default. CPU and render-node instances get no NVIDIA grant.
        env.retain(|(key, _)| !matches!(key.as_str(), "NVIDIA_VISIBLE_DEVICES" | "NVIDIA_DRIVER_CAPABILITIES"));
        let visible = match &gpu {
            Some(Gpu::Nvidia(ids)) if ids.is_empty() => "all".to_string(),
            Some(Gpu::Nvidia(ids)) => ids.iter().map(u16::to_string).collect::<Vec<_>>().join(","),
            _ => "void".to_string(),
        };
        env.push(("NVIDIA_VISIBLE_DEVICES".to_string(), visible));
        if matches!(gpu, Some(Gpu::Nvidia(_))) {
            env.push((
                "NVIDIA_DRIVER_CAPABILITIES".to_string(),
                "compute,utility,graphics".to_string(),
            ));
        }
        let store = input.host_config.get("ModelStore").map(String::as_str);
        if store == Some("server") {
            // The server downloads and removes models. The container only reads them, so its kernel caches go to its
            // own volume, Mesa's where the helper keeps the others: its sandbox lets it write nowhere else there.
            let source = input.models.ok_or_else(|| fail("Missing the server's model store"))?;
            mounts.push(Mount {
                kind: MountKind::Bind,
                source,
                target: "/models".to_string(),
                read_only: true,
            });
            env.push(("MESA_SHADER_CACHE_DIR".to_string(), "/control/cache/moqui-ml-helper/kernels".to_string()));
        }
        if store == Some("host") {
            if !moqui_lib::docker::valid_name(&input.name) {
                return Err(fail("Invalid helper instance name"));
            }
            // Only an instance's own directory under a host-admin-controlled root can be mounted.
            mounts.push(Mount {
                kind: MountKind::Bind,
                source: format!("/mnt/moqui-models/{}", input.name),
                target: "/models".to_string(),
                read_only: false,
            });
        }
    }
    let restart = match input.host_config.get("RestartPolicy").map(String::as_str) {
        None | Some("" | "no") => RestartPolicy::No,
        Some("always") => RestartPolicy::Always,
        Some("unless-stopped") => RestartPolicy::UnlessStopped,
        Some("on-failure") => RestartPolicy::OnFailure(5),
        Some(other) => {
            return Err(fail(format!(
                "RestartPolicy {other} is not no, always, unless-stopped or on-failure"
            )))
        }
    };
    let health = input
        .host_config
        .get("HealthCmd")
        .filter(|command| !command.trim().is_empty())
        .map(|command| HealthCheck {
            test: vec!["CMD-SHELL".to_string(), command.clone()],
            interval: Some(Duration::from_secs(10)),
            timeout: Some(Duration::from_secs(5)),
            retries: Some(12),
            start_period: Some(Duration::from_secs(30)),
        });
    let ports = match (input.container_port, input.host_port) {
        (Some(container_port), Some(host_port)) => vec![PortBinding {
            container_port,
            protocol: "tcp".to_string(),
            host_port: Some(host_port),
            host_ip: input.host_ip,
        }],
        _ => Vec::new(),
    };
    let entrypoint = if input.kind == "opensearch" {
        opensearch_entrypoint(&secrets)
    } else {
        Vec::new()
    };
    // a command that names files, never a value ([`ContainerSpec::check`] refuses a secret in it)
    let cmd = input
        .host_config
        .get("Cmd")
        .map(|command| command.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    Ok(ContainerSpec {
        name: input.name,
        image: input.image,
        pull: input.pull,
        cmd,
        entrypoint,
        env,
        labels: input.labels,
        mounts,
        network: input.network,
        ports,
        gpu,
        restart,
        health,
        user: input.host_config.get("User").filter(|user| !user.is_empty()).cloned(),
        secrets,
        ..ContainerSpec::default()
    })
}

/// OpenSearch's wrapped entrypoint: its admin password read from its file into `OPENSEARCH_INITIAL_ADMIN_PASSWORD`,
/// then the image's own entrypoint. The command names the file, never the value.
fn opensearch_entrypoint(secrets: &[SecretFile]) -> Vec<String> {
    let Some(file) = secrets.iter().find(|secret| secret.name == "opensearch-admin-password") else {
        return Vec::new();
    };
    vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        format!(
            "OPENSEARCH_INITIAL_ADMIN_PASSWORD=\"$(cat {})\"; export OPENSEARCH_INITIAL_ADMIN_PASSWORD; \
             exec /usr/share/opensearch/opensearch-docker-entrypoint.sh opensearch",
            file.path()
        ),
    ]
}
