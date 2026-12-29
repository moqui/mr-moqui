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

use super::*;

fn conf(datasource: &str) -> MNode {
    let text = format!(
        r#"<moqui-conf>
                <entity-facade>{datasource}</entity-facade>
                <database-list>
                    <database name="postgres" default-test-query="SELECT 1"><inline-jdbc pool-maxsize="90"/></database>
                    <database name="mysql8" default-test-query="SELECT 2"><inline-jdbc pool-maxsize="140"/></database>
                    <database name="h2"/>
                    <database name="oracle"/>
                </database-list>
            </moqui-conf>"#
    );
    MNode::parse_text("test", &text).unwrap()
}

/// The embedded cluster's settings of a datasource: a size each, none when not given; anything but a size refused.
#[test]
fn the_embedded_settings_are_sizes_of_the_datasource() {
    let node = conf(
        r#"<datasource group-name="transactional" database-conf-name="" shared-buffers="64MB" work-mem="8MB"
            maintenance-work-mem="128MB"/>"#,
    );
    let ds = datasource_conf(&node, "transactional").unwrap();
    assert_eq!(
        ds.embedded_settings,
        EmbeddedSettings {
            shared_buffers: Some("64MB".to_string()),
            work_mem: Some("8MB".to_string()),
            maintenance_work_mem: Some("128MB".to_string()),
            effective_cache_size: None,
        }
    );
    let none = conf(r#"<datasource group-name="transactional" database-conf-name=""/>"#);
    assert!(!datasource_conf(&none, "transactional").unwrap().embedded_settings.any());
    let injected = conf(
        r#"<datasource group-name="transactional" database-conf-name="" work-mem="8MB'
fsync=off"/>"#,
    );
    assert!(datasource_conf(&injected, "transactional").is_err());
    for bad in ["64mb", "64", "64 MB", "MB", "1kB", "100GB"] {
        let node = conf(&format!(
            r#"<datasource group-name="transactional" database-conf-name="" shared-buffers="{bad}"/>"#
        ));
        let err = datasource_conf(&node, "transactional").unwrap_err().to_string();
        assert!(
            err.contains("transactional") && err.contains("shared-buffers"),
            "{bad}: {err}"
        );
    }
    // on a datasource that is not the embedded cluster's they are ignored, a bad value too
    let external = conf(
        r#"<datasource group-name="transactional" database-conf-name="postgres" host="db.example" schema-name="public"
            work-mem="lots"/>"#,
    );
    assert!(!datasource_conf(&external, "transactional")
        .unwrap()
        .embedded_settings
        .any());
    assert_eq!(size_bytes("4096kB"), size_bytes("4MB"));
    assert_eq!(size_bytes("64mb"), None);
}

#[test]
fn h2_and_empty_are_embedded_with_the_postgres_pool() {
    for name in ["h2", ""] {
        let node = conf(&format!(
            r#"<datasource group-name="transactional" database-conf-name="{name}"/>"#
        ));
        let ds = datasource_conf(&node, "transactional").unwrap();
        assert_eq!(ds.kind, DatasourceKind::Embedded);
        assert_eq!(ds.dialect, "postgres");
        assert_eq!(ds.pool.max, 90);
        assert_eq!(ds.pool.min, 5);
        assert_eq!(ds.pool.reserve, 8);
        assert_eq!(ds.pool.acquire_timeout, Duration::from_secs(30));
        assert_eq!(ds.pool.idle_timeout, Some(Duration::from_secs(60)));
        assert_eq!(ds.pool.test_query.as_deref(), Some("SELECT 1"));
        assert_eq!(ds.read_timeout, None, "the driver's default");
        assert!(ds.host.is_empty());
    }
}

/// The server and credentials are the datasource's own attributes (plans/archive/Conf-Paths.md §6.6).
#[test]
fn postgres_reads_the_datasource_attributes() {
    let node = conf(
        r#"<datasource group-name="transactional" database-conf-name="postgres" host="db.example" port="6543"
            database="moqui" user="moqui" password="pw" schema-name="public"/>"#,
    );
    let ds = datasource_conf(&node, "transactional").unwrap();
    assert_eq!(ds.kind, DatasourceKind::Postgres);
    assert_eq!(
        (
            ds.host.as_str(),
            ds.port,
            ds.database.as_str(),
            ds.user.as_str(),
            ds.password.as_str()
        ),
        ("db.example", Some(6543), "moqui", "moqui", "pw")
    );
    assert_eq!(ds.schema, "public");
    assert!(!ds.startup_add_missing && ds.runtime_add_missing && ds.runtime_add_fks);
    assert!(ds.tls);
    assert_eq!((ds.tls_verify, ds.tls_root_cert.as_str()), (TlsVerify::Full, ""));
}

/// As Java's pool: the `inline-jdbc` `isolation-level`, else the database's `default-isolation-level`; `None`, none set
/// and a name that is no level leave the server's default.
#[test]
fn the_isolation_level_is_the_inline_jdbc_one_else_the_database_default() {
    let level = |database: &str, inline: &str| {
        let text = format!(
            r#"<moqui-conf>
                <entity-facade><datasource group-name="transactional" database-conf-name="mysql8" host="my.example"/></entity-facade>
                <database-list>
                    <database name="mysql8" {database}><inline-jdbc {inline}/></database>
                </database-list>
            </moqui-conf>"#
        );
        datasource_conf(&MNode::parse_text("test", &text).unwrap(), "transactional")
            .unwrap()
            .isolation_level
    };
    let read_committed = r#"default-isolation-level="ReadCommitted""#;
    assert_eq!(level(read_committed, ""), Some(IsolationLevel::ReadCommitted));
    assert_eq!(
        level(read_committed, r#"isolation-level="Serializable""#),
        Some(IsolationLevel::Serializable)
    );
    assert_eq!(level("", ""), None);
    assert_eq!(level(r#"default-isolation-level="None""#, ""), None);
    assert_eq!(level(r#"default-isolation-level="Snapshot""#, ""), None);
    assert_eq!(IsolationLevel::RepeatableRead.sql(), "REPEATABLE READ");
}

#[test]
fn a_postgres_isolation_level_other_than_read_committed_is_logged() {
    let warning = |kind, level| postgres_isolation_warning("transactional", kind, level);
    assert_eq!(
        warning(DatasourceKind::Postgres, Some(IsolationLevel::ReadCommitted)),
        None
    );
    assert_eq!(warning(DatasourceKind::Postgres, None), None);
    assert_eq!(warning(DatasourceKind::Mysql, Some(IsolationLevel::Serializable)), None);
    let serializable = warning(DatasourceKind::Postgres, Some(IsolationLevel::Serializable)).unwrap();
    assert!(serializable.contains("expects READ COMMITTED"), "{serializable}");
    assert!(serializable.contains("serialization error"), "{serializable}");
    let uncommitted = warning(DatasourceKind::Postgres, Some(IsolationLevel::ReadUncommitted)).unwrap();
    assert!(uncommitted.contains("runs as READ COMMITTED"), "{uncommitted}");
    let embedded = warning(DatasourceKind::Embedded, Some(IsolationLevel::RepeatableRead)).unwrap();
    assert!(embedded.contains("not set on the embedded database"), "{embedded}");
}

#[test]
fn sslmode_names_what_tls_checks() {
    assert_eq!(tls_verify(""), TlsVerify::Full);
    assert_eq!(tls_verify("prefer"), TlsVerify::Full);
    assert_eq!(tls_verify("verify-full"), TlsVerify::Full);
    assert_eq!(tls_verify("require"), TlsVerify::Encrypt);
    assert_eq!(tls_verify("REQUIRED"), TlsVerify::Encrypt);
    assert_eq!(tls_verify("verify-ca"), TlsVerify::Ca);
    assert_eq!(tls_verify("VERIFY_CA"), TlsVerify::Ca);
}

#[test]
fn the_datasource_inline_jdbc_wins_with_its_pool_and_uri() {
    let node = conf(
        r#"<datasource group-name="transactional" database-conf-name="postgres">
                <inline-jdbc jdbc-uri="jdbc:postgresql://127.0.0.1:5433/other?sslmode=disable" jdbc-username="a"
                    jdbc-password="b" pool-maxsize="12" pool-minsize="2" pool-reserve="3" pool-time-wait="0"
                    pool-time-idle="5" pool-test-query="SELECT 42" read-timeout="90"/>
            </datasource>"#,
    );
    let ds = datasource_conf(&node, "transactional").unwrap();
    assert_eq!(
        (ds.host.as_str(), ds.port, ds.database.as_str()),
        ("127.0.0.1", Some(5433), "other")
    );
    assert_eq!((ds.user.as_str(), ds.password.as_str()), ("a", "b"));
    let shown = format!("{ds:?}");
    assert!(shown.contains("<redacted>") && !shown.contains("\"b\""), "{shown}");
    assert!(!ds.tls);
    assert_eq!((ds.pool.min, ds.pool.max, ds.pool.reserve), (2, 12, 3));
    assert_eq!(ds.pool.acquire_timeout, Duration::ZERO);
    assert_eq!(ds.pool.idle_timeout, Some(Duration::from_secs(5)));
    assert_eq!(ds.pool.test_query.as_deref(), Some("SELECT 42"));
    assert_eq!(ds.read_timeout, Some(Duration::from_secs(90)));
}

#[test]
fn jdbc_uri_parameters_with_a_driver_equivalent_are_read() {
    let node = conf(
        r#"<datasource group-name="transactional" database-conf-name="postgres">
                <inline-jdbc jdbc-uri="jdbc:postgresql://h:5432/db?ApplicationName=moqui&amp;currentSchema=app&amp;sslmode=disable"/>
            </datasource>"#,
    );
    let ds = datasource_conf(&node, "transactional").unwrap();
    assert_eq!((ds.schema.as_str(), ds.tls), ("app", false));
    let node = conf(
        r#"<datasource group-name="transactional" database-conf-name="postgres">
                <inline-jdbc jdbc-uri="jdbc:postgresql://h/db?sslmode=verify-ca&amp;sslrootcert=/etc/ssl/rds.pem"/>
            </datasource>"#,
    );
    let ds = datasource_conf(&node, "transactional").unwrap();
    assert!(ds.tls);
    assert_eq!(
        (ds.tls_verify, ds.tls_root_cert.as_str()),
        (TlsVerify::Ca, "/etc/ssl/rds.pem")
    );
    // The datasource's own schema-name wins.
    let node = conf(
        r#"<datasource group-name="transactional" database-conf-name="postgres" schema-name="own">
                <inline-jdbc jdbc-uri="jdbc:postgresql://h/db?currentSchema=app"/>
            </datasource>"#,
    );
    assert_eq!(datasource_conf(&node, "transactional").unwrap().schema, "own");
    let node = conf(
        r#"<datasource group-name="transactional" database-conf-name="mysql8">
                <inline-jdbc jdbc-uri="jdbc:mysql://h:3306/db?useSSL=false&amp;serverTimezone=UTC"/>
            </datasource>"#,
    );
    let ds = datasource_conf(&node, "transactional").unwrap();
    assert!(!ds.tls);
    assert_eq!(ds.database, "db");
}

#[test]
fn use_schemas_false_leaves_the_schema_out() {
    let node =
        conf(r#"<datasource group-name="transactional" database-conf-name="postgres" host="h" schema-name="app"/>"#);
    node.first_named("database-list")
        .unwrap()
        .children_named("database")
        .into_iter()
        .find(|database| database.attribute_is("name", "postgres"))
        .unwrap()
        .set_attribute("use-schemas", "false");
    assert_eq!(datasource_conf(&node, "transactional").unwrap().schema, "");
}

#[test]
fn mysql8_uses_port_and_its_own_test_query() {
    let node =
        conf(r#"<datasource group-name="transactional" database-conf-name="mysql8" host="my.example" port="3307"/>"#);
    let ds = datasource_conf(&node, "transactional").unwrap();
    assert_eq!(ds.kind, DatasourceKind::Mysql);
    assert_eq!(ds.dialect, "mysql8");
    assert_eq!((ds.host.as_str(), ds.port), ("my.example", Some(3307)));
    assert_eq!(ds.pool.max, 140);
    assert_eq!(ds.pool.test_query.as_deref(), Some("SELECT 2"));
}

#[test]
fn a_database_without_a_driver_or_a_group_without_a_datasource_is_an_error() {
    let node = conf(r#"<datasource group-name="transactional" database-conf-name="oracle"/>"#);
    let err = datasource_conf(&node, "transactional").unwrap_err();
    assert!(err.to_string().contains("no driver"), "{err}");
    let err = datasource_conf(&node, "nontransactional").unwrap_err();
    assert!(err.to_string().contains("no datasource"), "{err}");
}

/// A group other than `transactional` takes the transactional datasource's server and credentials where its own are
/// empty, but not its database; the datasource's own `xa-properties` (a conf from Java) replace its attributes.
#[test]
fn the_content_datasource_takes_the_transactional_server_where_it_has_none() {
    let node = conf(
        r#"<datasource group-name="transactional" database-conf-name="postgres" host="db.example" port="6543"
                database="moqui" user="moqui" password="pw" sslmode="disable"/>
            <datasource group-name="content" database-conf-name="postgres" host="" database="moqui_content" user="cms"
                password=""/>"#,
    );
    let ds = datasource_conf(&node, "content").unwrap();
    assert_eq!(
        (
            ds.host.as_str(),
            ds.port,
            ds.database.as_str(),
            ds.user.as_str(),
            ds.password.as_str(),
            ds.tls
        ),
        ("db.example", Some(6543), "moqui_content", "cms", "pw", false)
    );
    // a client certificate and its key come together: both of its own or both of the transactional's, and MySQL has none
    let by_cert = |content: &str| {
        let node = conf(&format!(
            r#"<datasource group-name="transactional" database-conf-name="postgres" host="db" sslcert="/t.pem" sslkey="/t.key"/>
                <datasource group-name="content" {content}/>"#
        ));
        datasource_conf(&node, "content").map(|ds| (ds.tls_client_cert, ds.tls_client_key))
    };
    let pair = |cert: &str, key: &str| (cert.to_string(), key.to_string());
    let taken = by_cert(r#"database-conf-name="postgres""#).unwrap();
    assert_eq!(taken, pair("/t.pem", "/t.key"));
    let own = by_cert(r#"database-conf-name="postgres" sslcert="/c.pem" sslkey="/c.key""#).unwrap();
    assert_eq!(own, pair("/c.pem", "/c.key"));
    let half = by_cert(r#"database-conf-name="postgres" sslcert="/c.pem""#).unwrap_err();
    assert!(half.message().contains("needs both"), "{half}");
    assert_eq!(by_cert(r#"database-conf-name="mysql8""#).unwrap(), pair("", ""));
    // a certificate is shown over TLS alone: one of its own without it is an error, and none is taken from another
    let clear = by_cert(r#"database-conf-name="postgres" sslmode="disable" sslcert="/c.pem" sslkey="/c.key""#);
    let clear = clear.unwrap_err();
    assert!(clear.message().contains("sslmode disable"), "{clear}");
    let without = by_cert(r#"database-conf-name="postgres" sslmode="disable""#).unwrap();
    assert_eq!(without, pair("", ""));
    let java = conf(
        r#"<datasource group-name="transactional" database-conf-name="postgres" host="ignored" database="moqui">
                <inline-jdbc><xa-properties serverName="java.example" databaseName="erp" user="j"/></inline-jdbc>
            </datasource>"#,
    );
    let ds = datasource_conf(&java, "transactional").unwrap();
    assert_eq!(
        (ds.host.as_str(), ds.database.as_str(), ds.user.as_str()),
        ("java.example", "erp", "j")
    );
    // embedded: a group other than transactional names its database in the cluster
    let embedded = conf(
        r#"<datasource group-name="transactional" database-conf-name="embedded" database="moqui"/>
            <datasource group-name="content" database-conf-name="" database="moqui_content"/>"#,
    );
    assert_eq!(datasource_conf(&embedded, "content").unwrap().database, "moqui_content");
    let transactional = datasource_conf(&embedded, "transactional").unwrap();
    assert_eq!(
        (transactional.kind, transactional.database.as_str()),
        (DatasourceKind::Embedded, "")
    );
}
