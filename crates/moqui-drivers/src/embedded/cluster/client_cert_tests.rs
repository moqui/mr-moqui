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

//! A Postgres server that signs its roles in by client certificate, from the datasource's conf to a query (`sslcert`
//! and `sslkey`): the shipped server, started again on TCP with TLS on.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use moqui_core::driver::DbConnection as _;
use moqui_core::entity::datasource::datasource_conf;
use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};

use super::tests::{temp_cluster_dir, DirGuard};
use super::{stop_postmaster, EmbeddedCluster, SHIPPED_VERSION};

const ROLE: &str = "moqui_by_cert";

/// `der` as a PEM block of `kind`.
fn pem(kind: &str, der: &[u8]) -> String {
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, der);
    let lines: Vec<&str> = encoded
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    format!("-----BEGIN {kind}-----\n{}\n-----END {kind}-----\n", lines.join("\n"))
}

struct Authority(Issuer<'static, KeyPair>, String);

impl Authority {
    fn new() -> Self {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let pem = pem("CERTIFICATE", params.self_signed(&key).unwrap().der());
        Self(Issuer::new(params, key), pem)
    }

    /// A certificate for `name`, its key beside it, as `<dir>/<file>.pem` and `.key`: the conf's attributes.
    fn issue(&self, dir: &Path, file: &str, name: &str) -> (String, String) {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        let cert = pem("CERTIFICATE", params.signed_by(&key, &self.0).unwrap().der());
        let (cert_path, key_path) = (dir.join(format!("{file}.pem")), dir.join(format!("{file}.key")));
        std::fs::write(&cert_path, cert).unwrap();
        std::fs::write(&key_path, pem("PRIVATE KEY", &key.serialize_der())).unwrap();
        std::fs::set_permissions(&key_path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        (cert_path.display().to_string(), key_path.display().to_string())
    }
}

/// The server on TCP, stopped when dropped.
struct TcpServer {
    child: Child,
    data_dir: PathBuf,
    install_root: PathBuf,
}

impl Drop for TcpServer {
    fn drop(&mut self) {
        // a test that failed at once may be here before the server wrote the pid file `pg_ctl` reads
        if !self.data_dir.join("postmaster.pid").is_file()
            || !stop_postmaster(&self.data_dir, &self.install_root, "fast")
        {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// ASVS 13.2.1 and 12.3.4: a role that `pg_hba.conf` lets in by certificate signs in with the datasource's `sslcert` and
/// `sslkey` and no password, to a server the `sslrootcert` proves. The same server refuses it with no certificate, with
/// one of another authority and with one that names another role, and the datasource refuses a server that the
/// `sslrootcert` does not prove.
#[test]
fn a_datasource_signs_in_to_a_real_server_by_its_client_certificate() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (mut cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    // the server's own role makes no other
    let (superuser, password) = cluster.superuser();
    let mut conn = cluster
        .driver_as(&superuser, &password, "postgres")
        .connect_postgres()
        .unwrap();
    conn.query_once(&format!("CREATE ROLE {ROLE} LOGIN"), &[]).unwrap();
    drop((conn, driver));
    let (data_dir, install_root) = (cluster.data_dir().to_path_buf(), dir.join("install"));
    cluster.stop().unwrap();

    let (own, other) = (Authority::new(), Authority::new());
    let certs = dir.join("certs");
    std::fs::create_dir_all(&certs).unwrap();
    let root = certs.join("root.pem").display().to_string();
    std::fs::write(&root, &own.1).unwrap();
    let other_root = certs.join("other-root.pem").display().to_string();
    std::fs::write(&other_root, &other.1).unwrap();
    let server = own.issue(&certs, "server", "localhost");
    let by_role = own.issue(&certs, "role", ROLE);
    let of_other_role = own.issue(&certs, "other-role", "someone_else");
    let of_other_authority = other.issue(&certs, "other-authority", ROLE);
    std::fs::write(data_dir.join("pg_hba.conf"), "hostssl all all 127.0.0.1/32 cert\n").unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut command = Command::new(install_root.join(SHIPPED_VERSION).join("bin/postgres"));
    command
        .arg("-D")
        .arg(&data_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (name, value) in [
        ("listen_addresses", "127.0.0.1"),
        ("port", &port.to_string()),
        ("unix_socket_directories", ""),
        ("fsync", "off"),
        ("ssl", "on"),
        ("ssl_ca_file", &root),
        ("ssl_cert_file", &server.0),
        ("ssl_key_file", &server.1),
    ] {
        command.arg("-c").arg(format!("{name}={value}"));
    }
    let _server = TcpServer {
        child: command.spawn().unwrap(),
        data_dir,
        install_root,
    };

    let sign_in = |root: &str, client: Option<&(String, String)>| -> Result<Value, Error> {
        let (cert, key) = client.cloned().unwrap_or_default();
        let conf = MNode::parse_text(
            "conf",
            &format!(
                r#"<moqui-conf><entity-facade><datasource group-name="transactional" database-conf-name="postgres"
                    host="localhost" port="{port}" database="postgres" user="{ROLE}" sslrootcert="{root}"
                    sslcert="{cert}" sslkey="{key}"/></entity-facade>
                    <database-list><database name="postgres"/></database-list></moqui-conf>"#
            ),
        )
        .unwrap();
        let driver = crate::entity_db::postgres_driver(&datasource_conf(&conf, "transactional").unwrap())?;
        let rows = driver
            .connect_postgres()?
            .query_once("SELECT current_user::text", &[])?;
        Ok(rows[0].columns[0].1.clone())
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let signed_in = loop {
        match sign_in(&root, Some(&by_role)) {
            Err(err) if std::time::Instant::now() < deadline && err.message().contains("refused") => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(err) if std::time::Instant::now() < deadline && err.message().contains("starting up") => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => break result.unwrap(),
        }
    };
    assert_eq!(signed_in, Value::string(ROLE));

    let refused = |root: &str, client: Option<&(String, String)>| sign_in(root, client).unwrap_err().to_string();
    let none = refused(&root, None);
    assert!(none.contains("requires a valid client certificate"), "{none}");
    let named = refused(&root, Some(&of_other_role));
    assert!(named.contains("certificate authentication failed"), "{named}");
    let authority = refused(&root, Some(&of_other_authority));
    assert!(!authority.contains("refused"), "{authority}");
    let unproved = refused(&other_root, Some(&by_role));
    assert!(unproved.contains("TLS handshake with localhost"), "{unproved}");
}
