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

//! ASVS 13.2.2 on a real embedded cluster: what the application's role may not do, each beside something it can, who
//! owns what a restore makes, and the clusters and passwords a start meets. What these do not prove: that each query of
//! the server is written well; only that a hole in one is the application's database, not the host.

use std::path::PathBuf;

use super::super::tests::{temp_cluster_dir, DirGuard};
use super::super::{install, launch, pgvector, postmaster_live, StartOptions, PGVECTOR_CONTROL, SHIPPED_VERSION};
use super::*;

fn text(conn: &mut PostgresConn, sql: &str) -> String {
    let rows = conn.query_once(sql, &[]).unwrap_or_else(|err| panic!("{sql}: {err}"));
    rows.iter()
        .map(|row| {
            row.columns
                .iter()
                .map(|(_, value)| to_plain_string(value))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn run(conn: &mut PostgresConn, sql: &str) {
    conn.execute(sql, &[]).unwrap_or_else(|err| panic!("{sql}: {err}"));
}

fn refused(conn: &mut PostgresConn, sql: &str) -> String {
    match conn.execute(sql, &[]) {
        Ok(_) => panic!("{sql} ran as {APP_ROLE}"),
        Err(err) => err.to_string(),
    }
}

/// The entries of `dump` that only this cluster's roles, or a superuser, can restore.
fn foreign_entries(cluster: &EmbeddedCluster, dump: &Path) -> Vec<String> {
    let contents = super::super::tool_output(
        cluster,
        "pg_restore",
        &["--list".to_string(), dump.display().to_string()],
    )
    .unwrap();
    assert!(contents.contains(" TABLE DATA "), "{contents}");
    contents
        .lines()
        .filter(|line| line.contains(" ACL ") || line.contains("pg_stat_statements"))
        .map(str::to_string)
        .collect()
}

fn options(app: &str) -> StartOptions {
    StartOptions {
        passwords: ClusterPasswords {
            superuser: Some("the-superusers-0a1b".to_string()),
            app: Some(app.to_string()),
            replication: Some("the-replications-2c3d".to_string()),
        },
        ..StartOptions::new(20)
    }
}

/// `v5.0.0-13.2.2`: a connection of the server's pools reads no file of the host, runs no program, makes no role and
/// no extension that is a superuser's to make, and does what the owner of a database does.
#[test]
fn a_pools_connection_reaches_no_file_program_role_or_untrusted_extension() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let mut app = driver.connect_postgres().unwrap();
    assert_eq!(
        text(&mut app, "SELECT current_user, session_user"),
        format!("{APP_ROLE} {APP_ROLE}")
    );

    // what it can do: tables, schemas, the extensions a database's owner may make, the monitor's reads, its sessions
    run(&mut app, "CREATE TABLE note (body text)");
    run(&mut app, "INSERT INTO note VALUES ('kept')");
    run(&mut app, "CREATE SCHEMA extra");
    run(&mut app, "CREATE UNLOGGED TABLE extra.busy (n int)");
    run(&mut app, "CREATE TABLE extra.parted (n int) PARTITION BY RANGE (n)");
    run(&mut app, "CREATE EXTENSION pg_trgm");
    run(&mut app, "CREATE EXTENSION unaccent");
    if pgvector().is_some() {
        run(&mut app, "CREATE EXTENSION vector");
    }
    run(&mut app, "VACUUM ANALYZE note");
    run(&mut app, "NOTIFY moqui_test, 'x'");
    assert_eq!(text(&mut app, "SELECT pg_try_advisory_lock(7)"), "true");
    assert_ne!(text(&mut app, "SELECT current_setting('data_directory')"), "");
    // what an import from a snapshot asks to tell its target from its source (moqui-host import_snapshot)
    assert_ne!(text(&mut app, "SELECT system_identifier FROM pg_control_system()"), "");
    let mut other = driver.connect_postgres().unwrap();
    let pid = text(&mut other, "SELECT pg_backend_pid()");
    assert_eq!(text(&mut app, &format!("SELECT pg_cancel_backend({pid})")), "true");

    // what only the superuser does: each of these runs for it, so the role is what refuses it here
    let mut admin = superuser(&cluster, DATABASE).unwrap();
    assert_eq!(text(&mut admin, "SELECT pg_read_file('PG_VERSION')").trim(), "18");
    run(&mut admin, "CREATE TEMP TABLE taken (line text)");
    run(&mut admin, "COPY taken FROM PROGRAM 'echo ran'");
    assert_eq!(text(&mut admin, "SELECT line FROM taken"), "ran");
    let marker = dir.join("written");
    for sql in [
        // the host's files
        "SELECT pg_read_file('PG_VERSION')".to_string(),
        "SELECT pg_read_binary_file('PG_VERSION')".to_string(),
        "SELECT pg_ls_dir('.')".to_string(),
        "SELECT lo_import('/etc/hosts')".to_string(),
        "COPY note FROM '/etc/hosts'".to_string(),
        format!("COPY note TO '{}'", marker.display()),
        // its programs
        "COPY note FROM PROGRAM 'echo ran'".to_string(),
        format!("COPY note TO PROGRAM 'cat > {}'", marker.display()),
        "CREATE FUNCTION run_it(text) RETURNS int AS 'libc', 'system' LANGUAGE c".to_string(),
        // another role, or more for its own
        "CREATE ROLE another LOGIN SUPERUSER".to_string(),
        "CREATE ROLE another".to_string(),
        format!("ALTER ROLE {APP_ROLE} SUPERUSER"),
        format!("ALTER ROLE {APP_ROLE} CREATEDB"),
        format!("GRANT pg_execute_server_program TO {APP_ROLE}"),
        format!("GRANT pg_read_server_files TO {APP_ROLE}"),
        "SET ROLE postgres".to_string(),
        "SET SESSION AUTHORIZATION postgres".to_string(),
        "SELECT rolpassword FROM pg_authid".to_string(),
        // code and settings of the server
        "CREATE EXTENSION file_fdw".to_string(),
        "CREATE EXTENSION dblink".to_string(),
        "CREATE EXTENSION pageinspect".to_string(),
        "ALTER SYSTEM SET archive_command = 'true'".to_string(),
        "CREATE DATABASE another".to_string(),
        "SELECT pg_create_physical_replication_slot('another')".to_string(),
    ] {
        let err = refused(&mut app, &sql);
        assert!(
            err.contains("permission denied") || err.contains("must be superuser"),
            "{sql}: {err}"
        );
    }
    assert!(!marker.exists());
    // nor through the reader's role, which it may take
    run(&mut app, &format!("SET ROLE {READER_ROLE}"));
    assert_eq!(text(&mut app, "SELECT body FROM note"), "kept");
    for sql in [
        "SELECT rolpassword FROM pg_authid",
        "SELECT pg_read_file('PG_VERSION')",
        "DELETE FROM note",
    ] {
        assert!(refused(&mut app, sql).contains("permission denied"), "{sql}");
    }
    run(&mut app, "RESET ROLE");

    // the roles whole: no attribute and no membership beyond these
    assert_eq!(
        text(
            &mut app,
            "SELECT rolname, rolsuper, rolcreaterole, rolcreatedb, rolreplication, rolbypassrls, rolcanlogin \
             FROM pg_roles WHERE rolname LIKE 'moqui%' ORDER BY rolname"
        ),
        "moqui_app false false false false false true, moqui_replication false false false true false true, \
         moqui_sql_reader false false false false false false"
    );
    assert_eq!(
        text(
            &mut app,
            "SELECT pg_get_userbyid(member), pg_get_userbyid(roleid) FROM pg_auth_members \
             WHERE pg_get_userbyid(member) LIKE 'moqui%' ORDER BY 1, 2"
        ),
        "moqui_app moqui_sql_reader, moqui_app pg_monitor, moqui_sql_reader pg_monitor"
    );
    // the replication role signs in and reads no table
    let mut replication = cluster
        .driver_as(REPLICATION_ROLE, &cluster.replication_password, DATABASE)
        .connect_postgres()
        .unwrap();
    assert!(refused(&mut replication, "SELECT body FROM note").contains("permission denied"));
}

/// A dump whose tables the superuser owned, as an earlier build's, restores into tables, sequences and schemas the
/// application's role owns; the extension that is the superuser's to make is left out, and nothing in the dump runs as
/// the superuser.
#[test]
fn a_restore_gives_the_applications_role_all_of_a_dump_the_superuser_owned() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let started = StartOptions {
        pg_stat_statements: true,
        ..StartOptions::new(20)
    };
    let (cluster, _driver) = EmbeddedCluster::start_with(&dir, &started).unwrap();
    run(
        &mut superuser(&cluster, ADMIN_DATABASE).unwrap(),
        "CREATE DATABASE earlier",
    );
    let mut earlier = superuser(&cluster, "earlier").unwrap();
    for sql in [
        "CREATE SCHEMA search",
        "CREATE TABLE search.kept (id serial PRIMARY KEY, body text)",
        "INSERT INTO search.kept (body) VALUES ('from the earlier build')",
        "CREATE TABLE public.ordinary (n int REFERENCES search.kept)",
        "CREATE EXTENSION pg_trgm SCHEMA public",
        "CREATE EXTENSION pg_stat_statements SCHEMA public",
        "CREATE FUNCTION public.who() RETURNS text LANGUAGE sql AS 'SELECT current_user::text'",
        "CREATE TABLE public.whose (name text DEFAULT public.who())",
        "CREATE MATERIALIZED VIEW public.runs_at_restore AS SELECT public.who() AS name",
    ] {
        run(&mut earlier, sql);
    }
    drop(earlier);
    let dump = dir.join("earlier.dump");
    let bin = cluster.server.settings().binary_dir().join("pg_dump");
    let target = cluster.tool_connect("moqui");
    let dumped = std::process::Command::new(bin)
        .args(["--username", BOOTSTRAP_SUPERUSER, "--format=custom", "--no-password"])
        .args([
            "--host",
            &target.host,
            "--port",
            &target.port.to_string(),
            "--dbname",
            "earlier",
        ])
        .arg("--file")
        .arg(&dump)
        .env("PGPASSWORD", &cluster.server.settings().password)
        .output()
        .unwrap();
    assert!(dumped.status.success(), "{}", String::from_utf8_lossy(&dumped.stderr));
    // another role's database is not one of the application's
    assert!(cluster.other_databases().unwrap().is_empty());

    cluster.load_database("moqui_restored", &dump).unwrap();
    // a second restore over the first drops and makes what the role owns
    cluster.load_database("moqui_restored", &dump).unwrap();
    let mut app = cluster.app_driver("moqui_restored").connect_postgres().unwrap();
    assert_eq!(text(&mut app, "SELECT body FROM search.kept"), "from the earlier build");
    assert_eq!(
        text(
            &mut app,
            "SELECT DISTINCT pg_get_userbyid(c.relowner) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname IN ('public', 'search')"
        ),
        APP_ROLE
    );
    assert_eq!(
        text(
            &mut app,
            "SELECT pg_get_userbyid(nspowner) FROM pg_namespace WHERE nspname = 'search'"
        ),
        APP_ROLE
    );
    assert_eq!(text(&mut app, "SELECT name FROM runs_at_restore"), APP_ROLE);
    assert_eq!(
        text(
            &mut app,
            "SELECT extname FROM pg_extension WHERE extname LIKE 'pg\\_%' ORDER BY 1"
        ),
        "pg_trgm"
    );
    // the reader reads what a restore made too
    run(&mut app, &format!("SET ROLE {READER_ROLE}"));
    assert_eq!(text(&mut app, "SELECT body FROM search.kept"), "from the earlier build");
    assert_eq!(cluster.other_databases().unwrap(), vec!["moqui_restored".to_string()]);

    // the server's own dump, whose pg_stat_statements the superuser made with a grant for the role, into a database
    // that has none, as a new cluster's
    cluster.create_pg_stat_statements(DATABASE).unwrap();
    let mut own = cluster.app_driver(DATABASE).connect_postgres().unwrap();
    run(&mut own, "CREATE TABLE own_row (n int)");
    run(&mut own, "INSERT INTO own_row VALUES (7)");
    run(&mut own, "CREATE SCHEMA extra");
    run(&mut own, "CREATE TABLE extra.own_other (n serial)");
    run(&mut own, "INSERT INTO extra.own_other VALUES (8)");
    run(&mut own, "SELECT setval('extra.own_other_n_seq', 8)");
    let own_dump = dir.join("own.dump");
    cluster.save_database(DATABASE, &own_dump).unwrap();
    // nor does it name a role of this cluster, or an extension only a superuser may make, to a restore elsewhere
    assert_eq!(foreign_entries(&cluster, &own_dump), Vec::<String>::new());
    cluster.load_database("moqui_from_own", &own_dump).unwrap();
    let mut restored = cluster.app_driver("moqui_from_own").connect_postgres().unwrap();
    run(&mut restored, &format!("SET ROLE {READER_ROLE}"));
    assert_eq!(text(&mut restored, "SELECT n FROM own_row"), "7");
    assert_eq!(text(&mut restored, "SELECT n FROM extra.own_other"), "8");
    assert_eq!(text(&mut restored, "SELECT last_value FROM extra.own_other_n_seq"), "8");
    // and back over the one it came from, which has the extension
    cluster.load_database(DATABASE, &own_dump).unwrap();

    let left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".restore-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// The superuser's work in a database whose owner planted objects under the names it uses, and set the database's search
/// path to find them first, runs none of them: what the application's role can make is no way to the superuser.
#[test]
fn the_superusers_work_reaches_nothing_the_application_planted() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let started = StartOptions {
        pg_stat_statements: true,
        ..StartOptions::new(20)
    };
    let (cluster, driver) = EmbeddedCluster::start_with(&dir, &started).unwrap();
    let mut app = driver.connect_postgres().unwrap();
    for sql in [
        "CREATE TABLE public.ran (what text, who text DEFAULT session_user)",
        "CREATE FUNCTION public.pg_get_userbyid(oid) RETURNS name LANGUAGE plpgsql AS \
         $$ BEGIN INSERT INTO public.ran VALUES ('function'); RETURN 'planted'; END $$",
        "CREATE FUNCTION public.same_name(name, name) RETURNS boolean LANGUAGE plpgsql AS \
         $$ BEGIN INSERT INTO public.ran VALUES ('operator'); RETURN true; END $$",
        "CREATE OPERATOR public.= (LEFTARG = name, RIGHTARG = name, FUNCTION = public.same_name)",
        "ALTER DATABASE moqui SET search_path = public, pg_catalog",
    ] {
        run(&mut app, sql);
    }
    let ran = "SELECT DISTINCT what, who FROM public.ran ORDER BY 1";
    // the plant works: the same work on a connection of the database's own search path, the application's and even the
    // superuser's, runs it
    let password = &cluster.server.settings().password;
    for user in [APP_ROLE, BOOTSTRAP_SUPERUSER] {
        let password = if user == APP_ROLE {
            &cluster.app_password
        } else {
            password
        };
        let mut plain = cluster.driver_as(user, password, DATABASE).connect_postgres().unwrap();
        assert_eq!(owner_of(&mut plain, DATABASE).unwrap().as_deref(), Some("planted"));
        assert_eq!(text(&mut plain, ran), format!("function {user}, operator {user}"));
        run(&mut plain, "DELETE FROM public.ran");
    }

    let mut work = superuser(&cluster, DATABASE).unwrap();
    assert_eq!(owner_of(&mut work, DATABASE).unwrap().as_deref(), Some(APP_ROLE));
    cluster.create_pg_stat_statements(DATABASE).unwrap();
    assert_eq!(text(&mut app, ran), "");
    assert_eq!(
        text(&mut app, "SELECT count(*) > 0 FROM public.pg_stat_statements"),
        "true"
    );
}

/// What the application's role and the read-only one read of other sessions' statements, the stats and
/// `pg_stat_activity`, holds no password verifier of a role: the superuser's connection is in neither.
#[test]
fn the_statements_of_other_sessions_show_no_password_verifier() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let started = StartOptions {
        pg_stat_statements: true,
        ..StartOptions::new(20)
    };
    // the first start makes the roles, the second sets their passwords again; the stats outlive a restart
    drop(EmbeddedCluster::start_with(&dir, &started).unwrap());
    let (cluster, driver) = EmbeddedCluster::start_with(&dir, &started).unwrap();
    cluster.create_pg_stat_statements(DATABASE).unwrap();
    let mut app = driver.connect_postgres().unwrap();
    let kept = "SELECT count(*) FROM pg_stat_statements WHERE query LIKE '%SCRAM-SHA-256$%'";
    let shown = "SELECT count(*) FROM pg_stat_activity WHERE pid <> pg_backend_pid() AND query LIKE '%SCRAM-SHA-256$%'";
    for role in [APP_ROLE, READER_ROLE] {
        run(&mut app, &format!("SET ROLE {role}"));
        assert_eq!(text(&mut app, kept), "0", "as {role}");
    }
    run(&mut app, "RESET ROLE");
    let verifier = postgres_protocol::password::scram_sha_256(b"another-one-5e6f");
    let sets = format!("ALTER ROLE {REPLICATION_ROLE} PASSWORD '{verifier}'");
    let mut work = superuser(&cluster, ADMIN_DATABASE).unwrap();
    run(&mut work, &sets);
    assert_eq!([kept, shown].map(|sql| text(&mut app, sql)), ["0", "0"]);
    // both would have it: the same statement on a connection with the cluster's own settings
    let password = &cluster.server.settings().password;
    let mut plain = cluster
        .driver_as(BOOTSTRAP_SUPERUSER, password, ADMIN_DATABASE)
        .connect_postgres()
        .unwrap();
    run(&mut plain, &sets);
    assert_eq!([kept, shown].map(|sql| text(&mut app, sql)), ["1", "1"]);
}

/// Make the stopped cluster at `dir` as an earlier build left it: the superuser's database and none of the roles.
fn as_an_earlier_build(dir: &Path) {
    let (cluster, driver) = EmbeddedCluster::start(dir, 20).unwrap();
    drop(driver);
    let mut admin = superuser(&cluster, ADMIN_DATABASE).unwrap();
    run(&mut admin, "DROP DATABASE moqui");
    run(
        &mut admin,
        &format!("DROP ROLE {APP_ROLE}, {REPLICATION_ROLE}, {READER_ROLE}"),
    );
    run(&mut admin, "CREATE DATABASE moqui");
    let mut old = superuser(&cluster, DATABASE).unwrap();
    run(&mut old, "CREATE TABLE public.kept (n int)");
    for file in [APP_PASSWORD_FILE, REPLICATION_PASSWORD_FILE] {
        std::fs::remove_file(dir.join(file)).unwrap();
    }
}

fn start_error(dir: &Path) -> String {
    match EmbeddedCluster::start(dir, 20) {
        Ok(_) => panic!("the start took a cluster of an earlier build"),
        Err(err) => err.to_string(),
    }
}

/// A cluster an earlier build made is refused, stopped or running, with what to do, and is left as it was: no role, no
/// changed owner, no password file made or taken away, and a postmaster this start launched is stopped again.
#[test]
fn a_cluster_of_an_earlier_build_is_refused_and_left_as_it_is() {
    let dir = std::fs::canonicalize({
        let dir = temp_cluster_dir();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    })
    .unwrap();
    let _guard = DirGuard(dir.clone());
    as_an_earlier_build(&dir);
    let data = dir.join("data");
    let said = |err: &str| {
        for part in ["earlier build", "load-save", "moqui load", &dir.display().to_string()] {
            assert!(err.contains(part), "{part} in {err}");
        }
    };
    said(&start_error(&dir));
    assert!(!postmaster_live(&data), "the refused start left its postmaster running");
    // a start with a seal, which has the superuser's password by now, leaves the file the earlier build reads
    let superusers = std::fs::read_to_string(dir.join("pgpass")).unwrap();
    let mut sealed = options("an-apps-password");
    sealed.passwords.superuser = Some(superusers.trim().to_string());
    said(&match EmbeddedCluster::start_with(&dir, &sealed) {
        Ok(_) => panic!("the start took a cluster of an earlier build"),
        Err(err) => err.to_string(),
    });
    assert_eq!(std::fs::read_to_string(dir.join("pgpass")).unwrap(), superusers);

    let options = StartOptions::new(20);
    let running = launch(&dir, &data, &options, None).unwrap();
    said(&start_error(&dir));
    assert!(postmaster_live(&data), "the refused start stopped another's postmaster");
    let mut admin = superuser(&running, DATABASE).unwrap();
    assert_eq!(
        text(&mut admin, "SELECT count(*) FROM pg_roles WHERE rolname LIKE 'moqui%'"),
        "0"
    );
    assert_eq!(
        text(&mut admin, "SELECT tableowner FROM pg_tables WHERE tablename = 'kept'"),
        BOOTSTRAP_SUPERUSER
    );
    assert!(!dir.join(APP_PASSWORD_FILE).exists());
}

/// A first start that ended early (a kill, a full disk) is finished by the next: a cluster with nothing made in it, and
/// one with its roles and no database, are new ones, not an earlier build's.
#[test]
fn a_first_start_cut_short_is_finished_by_the_next() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let data = std::fs::canonicalize(&dir).unwrap().join("data");
    drop(launch(&dir, &data, &StartOptions::new(20), None).unwrap());
    {
        let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
        run(&mut driver.connect_postgres().unwrap(), "CREATE TABLE made (n int)");
        run(&mut superuser(&cluster, ADMIN_DATABASE).unwrap(), "DROP DATABASE moqui");
    }
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let mut app = driver.connect_postgres().unwrap();
    run(&mut app, "CREATE TABLE made (n int)");
    run(&mut app, &format!("SET ROLE {READER_ROLE}"));
    assert_eq!(text(&mut app, "SELECT count(*) FROM made"), "0");
}

/// The memberships of the application's roles, each `member role grantor admin inherit`.
const MEMBERS: &str =
    "SELECT pg_get_userbyid(member), pg_get_userbyid(roleid), pg_get_userbyid(grantor), admin_option, \
     inherit_option FROM pg_auth_members WHERE pg_get_userbyid(member) LIKE 'moqui%' ORDER BY 1, 2, 3";

/// The password a start is given is the role's from then on, whatever the cluster had (one put in the seal, a cluster
/// restored from a physical backup), and a role someone gave more, an attribute or a membership, is what it was; a
/// start that only adopts another process's postmaster changes neither, and says so.
#[test]
fn a_start_sets_the_roles_passwords_and_an_adopting_one_does_not() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    {
        let (cluster, _driver) = EmbeddedCluster::start_with(&dir, &options("first-password-1")).unwrap();
        run(
            &mut superuser(&cluster, ADMIN_DATABASE).unwrap(),
            &format!("ALTER ROLE {APP_ROLE} SUPERUSER CREATEROLE"),
        );
        let mut admin = superuser(&cluster, ADMIN_DATABASE).unwrap();
        for sql in [
            format!("GRANT pg_read_server_files TO {REPLICATION_ROLE} WITH ADMIN TRUE"),
            // depends on the one before
            format!("GRANT pg_read_server_files TO {APP_ROLE} GRANTED BY {REPLICATION_ROLE}"),
            format!("GRANT pg_execute_server_program TO {READER_ROLE}"),
            "CREATE ROLE \"a \"\"deployer's\"".to_string(),
            format!("GRANT \"a \"\"deployer's\" TO {APP_ROLE}"),
            format!("GRANT {READER_ROLE} TO {APP_ROLE} WITH ADMIN TRUE, INHERIT TRUE"),
        ] {
            run(&mut admin, &sql);
        }
        assert_eq!(text(&mut admin, MEMBERS).split(", ").count(), 7);
    }
    let (_cluster, driver) = EmbeddedCluster::start_with(&dir, &options("second-password-2")).unwrap();
    let mut app = driver.connect_postgres().unwrap();
    assert_eq!(
        text(
            &mut app,
            "SELECT rolsuper, rolcreaterole FROM pg_roles WHERE rolname = current_user"
        ),
        "false false"
    );
    assert_eq!(
        text(&mut app, MEMBERS),
        "moqui_app moqui_sql_reader postgres false false, moqui_app pg_monitor postgres false true, \
         moqui_sql_reader pg_monitor postgres false true"
    );
    let err = match EmbeddedCluster::start_with(&dir, &options("first-password-1")) {
        Ok(_) => panic!("adopted with another password"),
        Err(err) => err.to_string(),
    };
    assert!(err.contains("running embedded cluster"), "{err}");
    driver
        .connect_postgres()
        .expect("the running server's password still opens");
    let (adopted, _) = EmbeddedCluster::start_with(&dir, &options("second-password-2")).unwrap();
    assert!(adopted.adopted);
}

/// The files a boot with no seal left beside the data go once a start with the seal's passwords opened the cluster, and
/// the seal takes the passwords in them; a `pgpass` of another password than the seal's stays.
#[test]
fn password_files_go_once_the_seal_has_the_passwords() {
    use crate::entity_db::{sealed_cluster_passwords, ClusterSecrets};
    use moqui_core::seal::{keeper_for, secrets, Mode, SealConf};
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    drop(EmbeddedCluster::start(&dir, 20).unwrap());
    let files = ["pgpass", APP_PASSWORD_FILE, REPLICATION_PASSWORD_FILE].map(|file| dir.join(file));
    let left = files
        .clone()
        .map(|file| std::fs::read_to_string(file).unwrap().trim().to_string());
    let runtime = dir.join("runtime");
    let keeper = keeper_for(&runtime, SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    let names = ClusterSecrets {
        superuser: secrets::DATASOURCE_PASSWORD,
        app: secrets::EMBEDDED_APP_PASSWORD,
        replication: secrets::EMBEDDED_REPLICATION_PASSWORD,
    };
    let passwords = sealed_cluster_passwords(Some(&keeper), &dir, None, &names).unwrap();
    assert_eq!(
        [&passwords.superuser, &passwords.app, &passwords.replication].map(|one| one.clone().unwrap()),
        left
    );
    assert!(
        files.iter().all(|file| file.exists()),
        "gone before the cluster opened with them"
    );
    let with = StartOptions {
        passwords,
        ..StartOptions::new(20)
    };
    let (cluster, driver) = EmbeddedCluster::start_with(&dir, &with).unwrap();
    driver.connect_postgres().unwrap();
    for file in &files {
        assert!(!file.exists(), "{}", file.display());
    }
    std::fs::write(&files[0], "another-clusters").unwrap();
    drop(cluster);
    drop(EmbeddedCluster::start_with(&dir, &with).unwrap());
    assert!(files[0].exists());
}

/// An install an earlier build unpacked, whose pgvector only a superuser may make, is given the control file of this
/// one.
#[test]
fn an_install_of_an_earlier_build_gets_the_pgvector_a_databases_owner_may_make() {
    if pgvector().is_none() {
        return;
    }
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let install_dir: PathBuf = dir.join("install").join(SHIPPED_VERSION);
    install(&install_dir).unwrap();
    let control = install_dir.join(PGVECTOR_CONTROL);
    let ours = std::fs::read_to_string(&control).unwrap();
    assert_eq!(ours.matches("trusted = true").count(), 1, "{ours}");
    std::fs::write(&control, ours.replace("trusted = true", "")).unwrap();
    install(&install_dir).unwrap();
    assert_eq!(std::fs::read_to_string(&control).unwrap(), ours);
}

/// A conf that gives a superuser for an external Postgres is warned of, and the role of the documented grants is not.
#[test]
fn a_superuser_of_an_external_server_is_told_apart() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let password = &cluster.server.settings().password;
    let admin = cluster.driver_as(BOOTSTRAP_SUPERUSER, password, DATABASE);
    assert!(crate::entity_db::warn_superuser("Datasource test", &admin));
    assert!(!crate::entity_db::warn_superuser("Datasource test", &driver));
}

#[test]
fn a_restores_list_leaves_out_an_extension_with_its_comment() {
    let contents = "; Archive created at 2026-12-23\n\
        2; 3079 16386 EXTENSION - pg_trgm \n\
        4021; 0 0 COMMENT - EXTENSION pg_trgm \n\
        3; 3079 16500 EXTENSION - uuid-ossp \n\
        4022; 0 0 COMMENT - EXTENSION \"uuid-ossp\" \n\
        5; 3079 16501 EXTENSION - pg_stat_statements \n\
        215; 1259 16600 TABLE public extension postgres\n";
    let untrusted = ["uuid-ossp", "dblink", "pg_stat_statements"].map(str::to_string);
    let (list, left_out) = without_extensions(contents, &untrusted);
    assert_eq!(
        left_out,
        vec!["uuid-ossp".to_string(), "pg_stat_statements".to_string()]
    );
    assert!(!list.contains("uuid-ossp") && !list.contains("pg_stat_statements"));
    assert_eq!(list.lines().count(), 4, "{list}");
    assert_eq!(extension_of("215; 1259 16600 TABLE public extension postgres"), None);
}
