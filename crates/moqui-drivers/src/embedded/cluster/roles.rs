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

//! The roles of an embedded cluster (ASVS 13.2.2; docs/security/Attack-Surface-Data.md, "Roles of the embedded
//! cluster").
//!
//! The bootstrap superuser reads and writes the host's files and runs its programs, so no pool of the server signs in
//! as it. [`APP_ROLE`] owns the application's databases and everything in them, and is no more than their owner: every
//! pool, the cluster's `LISTEN`, `pg_dump` and `pg_restore` are its. [`REPLICATION_ROLE`] takes the physical backups.
//! The superuser signs in only while a cluster starts ([`prepare`]), to make a database ([`ensure_database`]) and to
//! make the one extension that is its alone to make ([`create_pg_stat_statements`]); each connection is closed when
//! its work is done.

use std::path::{Path, PathBuf};

use moqui_core::driver::DbConnection as _;
use moqui_core::entity::sql_read_only::READER_ROLE;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use postgresql_embedded::BOOTSTRAP_SUPERUSER;

use super::super::{ClusterPasswords, APP_PASSWORD_FILE, REPLICATION_PASSWORD_FILE};
use super::{EmbeddedCluster, DATABASE};
use crate::postgres::{PostgresConn, PostgresDriver};

/// The owner of the application's databases, which every pool of the server signs in as.
pub const APP_ROLE: &str = "moqui_app";
/// The role of a physical backup (`pg_basebackup`) and of a standby: it streams the cluster and owns nothing.
pub const REPLICATION_ROLE: &str = "moqui_replication";

/// The superuser's own database, in which no other role can put an object.
const ADMIN_DATABASE: &str = "postgres";
/// The options of the superuser's connection. Its search path is the system catalog alone, whatever the database's owner
/// set for the database, so no function or operator of the application is reached by a name the work uses. Its statements
/// are neither in the statement stats nor in `pg_stat_activity`, which the application's role and the reader's read:
/// those that set the roles' passwords have the verifiers in them.
const SUPERUSER_OPTIONS: &str = "-c search_path=pg_catalog -c pg_stat_statements.track=none -c track_activities=off";
/// What each role is, set again by every start of a postmaster: nothing here reaches past the databases.
const APP_ATTRIBUTES: &str = "LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS";
const REPLICATION_ATTRIBUTES: &str = "LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE REPLICATION NOBYPASSRLS";
const READER_ATTRIBUTES: &str = "NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS";
/// The roles each of them is in, as granted by the superuser: the monitor and the database screens read every session and
/// setting, and a read-only run of written SQL becomes the reader for its transaction (moqui_entity's sql_read_only).
/// None reaches a file or a program. Every other membership is taken away by a start of a postmaster.
const MEMBERSHIPS: [(&str, &str); 3] = [
    (APP_ROLE, "pg_monitor"),
    (APP_ROLE, READER_ROLE),
    (READER_ROLE, "pg_monitor"),
];
/// The advisory lock, in [`ADMIN_DATABASE`], that one start holds while it makes the roles.
const PREPARE_LOCK: i64 = 0x6d6f_7175_695f_7067;

/// The passwords of the two roles that sign in beside the superuser.
#[derive(Clone)]
pub(super) struct RolePasswords {
    pub app: String,
    pub replication: String,
}

impl RolePasswords {
    /// Those `given`, each other one from its file in the cluster directory `dir`, made there the first time.
    fn of(given: &ClusterPasswords, dir: &Path) -> Result<Self, Error> {
        let one = |given: &Option<String>, file: &str| match given {
            Some(password) => Ok(password.clone()),
            None => kept_password(&dir.join(file)),
        };
        Ok(Self {
            app: one(&given.app, APP_PASSWORD_FILE)?,
            replication: one(&given.replication, REPLICATION_PASSWORD_FILE)?,
        })
    }
}

/// The password in the owner-only file `path`, a new random one written there when there is none.
fn kept_password(path: &Path) -> Result<String, Error> {
    let failed = |err: std::io::Error| {
        Error::new(format!("embedded postgres password file {}", path.display())).with_source(err)
    };
    match std::fs::read_to_string(path) {
        Ok(text) if !text.trim().is_empty() => {
            moqui_lib::private_fs::restrict(path).map_err(failed)?;
            return Ok(text.trim().to_string());
        }
        // left empty by a start that was killed as it made it
        Ok(_) => std::fs::remove_file(path).map_err(failed)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(failed(err)),
    }
    let password = moqui_core::seal::secrets::random_password()
        .map_err(|err| Error::new("a password for a role of the embedded cluster").with_source(err))?;
    super::new_private_file(path, &password)?;
    Ok(password.to_string())
}

/// A connection of the superuser to `database` for one piece of work ([`SUPERUSER_OPTIONS`]), closed when it is dropped.
fn superuser(cluster: &EmbeddedCluster, database: &str) -> Result<PostgresConn, Error> {
    let password = &cluster.server.settings().password;
    cluster
        .driver_as(BOOTSTRAP_SUPERUSER, password, database)
        .options(SUPERUSER_OPTIONS)
        .connect_postgres()
}

/// Make the roles and the `moqui` database of a cluster whose postmaster is up, as its superuser, and give the roles'
/// passwords. A second start finds them: one that runs the postmaster sets the roles' attributes, memberships and
/// passwords again (a password put in the seal, or a cluster restored from a physical backup, then needs nothing by
/// hand, and a role given more is put back), and one that adopts another process's postmaster changes nothing that is
/// there.
///
/// # Errors
///
/// A cluster an earlier build made, whose tables are the superuser's: it is refused as it is, with what to do.
pub(super) fn prepare(cluster: &EmbeddedCluster, dir: &Path, given: &ClusterPasswords) -> Result<RolePasswords, Error> {
    let mut conn = superuser(cluster, ADMIN_DATABASE)?;
    // of two processes that start one cluster at once the second waits here, and finds what the first made
    conn.query_once("SELECT pg_advisory_lock(?)::text", &[Value::I64(PREPARE_LOCK)])?;
    let owner = owner_of(&mut conn, DATABASE)?;
    if owner.as_deref().is_some_and(|owner| owner != APP_ROLE) {
        return Err(Error::new(format!(
            "The embedded Postgres cluster {} was made by an earlier build of MR Moqui: its database {DATABASE} is the \
             superuser's, not the role {APP_ROLE}'s that the server signs in as now. This build does not convert it, \
             and has changed nothing in it. Make a new one: move the directory away (or `./moq clean-db` in a \
             development runtime), then load the data (`moqui load`), or restore a dump that the earlier build's \
             `moqui save-db` wrote with `moqui load-save`",
            dir.display()
        )));
    }
    let passwords = RolePasswords::of(given, dir)?;
    let present: Vec<String> = conn
        .query_once(
            "SELECT rolname::text AS name FROM pg_roles WHERE rolname IN (?, ?, ?)",
            &[
                Value::string(APP_ROLE),
                Value::string(REPLICATION_ROLE),
                Value::string(READER_ROLE),
            ],
        )?
        .iter()
        .filter_map(|row| row.get("name").map(to_plain_string))
        .collect();
    let mut statements = Vec::new();
    for (role, attributes, password) in [
        (APP_ROLE, APP_ATTRIBUTES, Some(&passwords.app)),
        (REPLICATION_ROLE, REPLICATION_ATTRIBUTES, Some(&passwords.replication)),
        (READER_ROLE, READER_ATTRIBUTES, None),
    ] {
        let verb = if present.iter().any(|name| name == role) {
            if cluster.adopted {
                continue;
            }
            "ALTER"
        } else {
            "CREATE"
        };
        // the verifier, not the password, so no statement or log line has it
        let password = password.map_or_else(String::new, |password| {
            format!(
                " PASSWORD '{}'",
                postgres_protocol::password::scram_sha_256(password.as_bytes())
            )
        });
        statements.push(format!("{verb} ROLE {role} {attributes}{password}"));
    }
    if !statements.is_empty() {
        if !cluster.adopted {
            statements.extend(revoked_memberships(&mut conn)?);
        }
        for (member, role) in MEMBERSHIPS {
            // the reader's rights are for the transactions that take it, not the application's role's own
            let inherit = role != READER_ROLE;
            statements.push(format!(
                "GRANT {role} TO {member} WITH ADMIN FALSE, INHERIT {inherit}, SET TRUE"
            ));
        }
        conn.begin()?;
        for sql in &statements {
            conn.execute(sql, &[])?;
        }
        conn.commit()?;
    }
    if owner.is_none() {
        create_database(&mut conn, DATABASE)?;
    }
    Ok(passwords)
}

/// The statements that take from the three roles every membership but [`MEMBERSHIPS`], such as a `pg_read_server_files`
/// someone granted, each named in a warning.
fn revoked_memberships(conn: &mut PostgresConn) -> Result<Vec<String>, Error> {
    let rows = conn.query_once(
        "SELECT pg_get_userbyid(roleid)::text AS role, pg_get_userbyid(member)::text AS member, \
         pg_get_userbyid(grantor)::text AS grantor FROM pg_auth_members WHERE pg_get_userbyid(member) IN (?, ?, ?)",
        &[
            Value::string(APP_ROLE),
            Value::string(REPLICATION_ROLE),
            Value::string(READER_ROLE),
        ],
    )?;
    let mut statements = Vec::new();
    for row in &rows {
        let text = |name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
        let (role, member, grantor) = (text("role"), text("member"), text("grantor"));
        if grantor == BOOTSTRAP_SUPERUSER && MEMBERSHIPS.contains(&(member.as_str(), role.as_str())) {
            continue;
        }
        tracing::warn!(
            "The role {member} of the embedded cluster was made a member of {role}: taken away, as the server's roles \
             own its databases and no more (ASVS 13.2.2)"
        );
        let quoted = |name: &str| name.replace('"', "\"\"");
        statements.push(format!(
            "REVOKE \"{}\" FROM {member} GRANTED BY \"{}\" CASCADE",
            quoted(&role),
            quoted(&grantor)
        ));
    }
    Ok(statements)
}

/// The role that owns `database`; `None` when there is no such database.
fn owner_of(conn: &mut PostgresConn, database: &str) -> Result<Option<String>, Error> {
    let rows = conn.query_once(
        "SELECT pg_get_userbyid(datdba)::text AS owner FROM pg_database WHERE datname = ?",
        &[Value::string(database)],
    )?;
    Ok(rows.first().and_then(|row| row.get("owner")).map(to_plain_string))
}

fn create_database(conn: &mut PostgresConn, database: &str) -> Result<(), Error> {
    conn.execute(&format!("CREATE DATABASE {database} OWNER {APP_ROLE}"), &[])
        .map(|_| ())
}

/// The database `database` of the application, made by the superuser when it is missing.
///
/// # Errors
///
/// The name is not a plain identifier, or the database is another role's.
pub(super) fn ensure_database(cluster: &EmbeddedCluster, database: &str) -> Result<(), Error> {
    if database.is_empty() || !database.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return Err(Error::new(format!(
            "embedded database name {database:?} is not a plain identifier"
        )));
    }
    let owner = owner_of(&mut cluster.app_driver(DATABASE).connect_postgres()?, database)?;
    match owner {
        Some(owner) if owner == APP_ROLE => {}
        Some(owner) => {
            return Err(Error::new(format!(
                "database {database} of the embedded cluster is the role {owner}'s, not {APP_ROLE}'s: give it to that \
                 role (ALTER DATABASE ... OWNER TO, and each object in it), or name another"
            )))
        }
        None => {
            create_database(&mut superuser(cluster, ADMIN_DATABASE)?, database)?;
            tracing::info!("Created database {database} in the embedded cluster");
        }
    }
    let_reader_read(&cluster.app_driver(database));
    Ok(())
}

/// Let [`READER_ROLE`] read what the application's role makes in the database of `driver`, from now on: the tables of
/// the application and no more, not `pg_read_all_data`, which reads the roles' password verifiers too. A failure is
/// logged and the start goes on: a read-only run then reads less.
pub(super) fn let_reader_read(driver: &PostgresDriver) {
    let given = driver.connect_postgres().and_then(|mut conn| {
        let rows = conn.query_once(
            "SELECT 1 AS given FROM pg_default_acl WHERE defaclnamespace = 0 LIMIT 1",
            &[],
        )?;
        if !rows.is_empty() {
            return Ok(());
        }
        conn.begin()?;
        for what in ["SELECT ON TABLES", "SELECT ON SEQUENCES", "USAGE ON SCHEMAS"] {
            conn.execute(&format!("ALTER DEFAULT PRIVILEGES GRANT {what} TO {READER_ROLE}"), &[])?;
        }
        conn.commit()
    });
    if let Err(err) = given {
        tracing::error!(
            error = %err,
            "Could not let the role {READER_ROLE} read the tables of the embedded cluster: a read-only SQL run fails on \
             the tables it may not read"
        );
    }
}

/// Make the `pg_stat_statements` extension in `database`, as the superuser: its files do not mark it as one a
/// database's owner may make. The application's role may reset its counts.
pub(super) fn create_pg_stat_statements(cluster: &EmbeddedCluster, database: &str) -> Result<(), Error> {
    let mut conn = superuser(cluster, database)?;
    conn.execute("CREATE EXTENSION IF NOT EXISTS pg_stat_statements SCHEMA public", &[])?;
    conn.execute(
        &format!("GRANT EXECUTE ON FUNCTION public.pg_stat_statements_reset TO {APP_ROLE}"),
        &[],
    )
    .map(|_| ())
}

/// The table of contents of `dump` for `pg_restore --use-list`, without the extensions only the superuser may make, in
/// an owner-only file under `dir`; `None` when the dump has none of them. The restore is the application role's, which
/// would fail on each.
pub(super) fn restorable_list(
    cluster: &EmbeddedCluster,
    dir: &Path,
    database: &str,
    dump: &Path,
) -> Result<Option<super::TempFile>, Error> {
    let contents = super::tool_output(
        cluster,
        "pg_restore",
        &["--list".to_string(), dump.display().to_string()],
    )?;
    if !contents.lines().any(|line| extension_of(line).is_some()) {
        return Ok(None);
    }
    let superusers: Vec<String> = cluster
        .app_driver(database)
        .connect_postgres()?
        .query_once(
            "SELECT DISTINCT name::text AS name FROM pg_available_extension_versions WHERE NOT trusted",
            &[],
        )?
        .iter()
        .filter_map(|row| row.get("name").map(to_plain_string))
        .collect();
    let (list, left_out) = without_extensions(&contents, &superusers);
    if left_out.is_empty() {
        return Ok(None);
    }
    for name in &left_out {
        if name == "pg_stat_statements" {
            tracing::info!("{name} is not restored: the next start makes it where the datasource has it on");
        } else {
            tracing::warn!(
                "The extension {name} of {} is not restored, nor made by the server: only the superuser may make it",
                dump.display()
            );
        }
    }
    let path: PathBuf = dir.join(format!(".restore-{}-{database}.list", std::process::id()));
    let _ = std::fs::remove_file(&path);
    super::new_private_file(&path, &list)?;
    Ok(Some(super::TempFile(path)))
}

/// `contents`, a `pg_restore --list`, without the entries of the extensions `names`, and those of them it had. A grant
/// on a function of one of them ([`create_pg_stat_statements`] gives one, which `pg_dump` keeps apart from the
/// extension) goes with it.
fn without_extensions(contents: &str, names: &[String]) -> (String, Vec<String>) {
    let mut left_out: Vec<String> = Vec::new();
    for name in contents.lines().filter_map(extension_of) {
        if names.iter().any(|other| other == name) && !left_out.iter().any(|other| other == name) {
            left_out.push(name.to_string());
        }
    }
    let of_one_left_out = |line: &str| {
        extension_of(line).is_some_and(|name| left_out.iter().any(|other| other == name))
            || granted_function(line).is_some_and(|function| {
                left_out.iter().any(|name| {
                    function
                        .strip_prefix(name.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
                })
            })
    };
    let mut list = String::with_capacity(contents.len());
    for line in contents.lines().filter(|line| !of_one_left_out(line)) {
        list.push_str(line);
        list.push('\n');
    }
    (list, left_out)
}

/// The function whose grants `line` of a `pg_restore --list` restores
/// (`4030; 0 0 ACL public FUNCTION pg_stat_statements_reset(userid oid, ...) postgres`).
fn granted_function(line: &str) -> Option<&str> {
    let (_, entry) = line.split_once("; ")?;
    let mut words = entry.split_whitespace().skip(2);
    if words.next()? != "ACL" {
        return None;
    }
    let _schema = words.next()?;
    if words.next()? != "FUNCTION" {
        return None;
    }
    words.next()?.split('(').next()
}

/// The extension that `line` of a `pg_restore --list` makes (`2; 3079 16386 EXTENSION - pg_trgm`) or comments on
/// (`4021; 0 0 COMMENT - EXTENSION pg_trgm`).
fn extension_of(line: &str) -> Option<&str> {
    let (_, entry) = line.split_once("; ")?;
    let mut words = entry.split_whitespace().skip(2);
    let name = match (words.next()?, words.next()?) {
        ("EXTENSION", "-") => words.next()?,
        ("COMMENT", "-") if words.next() == Some("EXTENSION") => words.next()?,
        _ => return None,
    };
    Some(name.trim_matches('"'))
}

#[cfg(all(test, unix))]
#[path = "roles_tests.rs"]
mod tests;
