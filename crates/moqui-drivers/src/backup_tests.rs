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

use std::path::PathBuf;

use super::*;

struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A scratch directory of its own: the process, the time and a count, since the clock's nanoseconds are microseconds on
/// macOS and two tests starting in one of them took the same directory (its pgpass "File exists").
fn temp_dir() -> PathBuf {
    static TAKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let count = TAKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("moqui-backup-{}-{nanos}-{count}", std::process::id());
    if Path::new("/tmp").is_dir() {
        PathBuf::from("/tmp").join(name)
    } else {
        std::env::temp_dir().join(name)
    }
}

/// The archive `bytes`, which has the table `table`, grants nothing to the cluster's read-only role: its contents, not
/// compressed, name each grant, which another server's restore would fail on.
#[cfg(unix)]
fn assert_names_no_role(bytes: &[u8], table: &str) {
    let text = String::from_utf8_lossy(bytes);
    assert!(text.contains(table));
    assert!(!text.contains("moqui_sql_reader"));
}

fn request(mode: BackupMode, backup_dir: PathBuf, daily: u32) -> BackupRequest {
    BackupRequest {
        mode,
        backup_dir: Some(backup_dir),
        daily,
        weekly: 5,
        monthly: 12,
        yearly: None,
        full_every: 7,
        chain_incrementals: false,
        // A spread checkpoint on the idle test cluster takes about 30 seconds for each pg_basebackup.
        fast_checkpoint: true,
        timeout: Duration::from_secs(180),
        recipient: None,
        // the defaults, so a dump round trip shows pg_dump takes them
        exclude_table_data: moqui_core::backup::exclude_table_data(""),
    }
}

#[test]
fn a_backup_directory_inside_the_data_directory_is_refused() {
    let base = temp_dir();
    let _guard = DirGuard(base.clone());
    let data = base.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let target = ToolTarget {
        prefix: "moqui".to_string(),
        bin_dir: base.join("bin"),
        username: "moqui_app".to_string(),
        password: "secret".to_string(),
        replication_username: "moqui_replication".to_string(),
        replication_password: "secret".to_string(),
        port: 5432,
        host: data.display().to_string(),
        database: "moqui".to_string(),
        data_dir: data.clone(),
    };
    let err = run(&[target], &base, &request(BackupMode::Dump, data.join("backup"), 7)).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("outside"), "{text}");
    assert!(!data.join("backup").exists());
}

/// A backup whose directory another backup holds fails before its sweep, so the other's unfinished archive stays.
#[test]
fn a_backup_while_another_holds_the_directory_fails_and_leaves_its_partial() {
    let base = temp_dir();
    let _guard = DirGuard(base.clone());
    let data = base.join("data");
    let backup = base.join("backup");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&backup).unwrap();
    let partial = backup.join("moqui-20261101T020000Z-d.dump.partial");
    std::fs::write(&partial, b"another run's archive").unwrap();
    let held = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(backup.join(".backup.lock"))
        .unwrap();
    held.lock().unwrap();
    let target = ToolTarget {
        prefix: "moqui".to_string(),
        bin_dir: base.join("bin"),
        username: "moqui_app".to_string(),
        password: "secret".to_string(),
        replication_username: "moqui_replication".to_string(),
        replication_password: "secret".to_string(),
        port: 5432,
        host: data.display().to_string(),
        database: "moqui".to_string(),
        data_dir: data.clone(),
    };
    let err = run(&[target], &base, &request(BackupMode::Dump, backup.clone(), 7)).unwrap_err();
    assert!(err.to_string().contains("another backup is running"), "{err}");
    assert!(partial.exists(), "the other run's partial was removed");
}

/// A child process that starts as a backup ends holds the lock's file for a moment; the directory is free all the same.
#[test]
fn a_backup_that_ended_leaves_its_directory_free_though_another_process_has_the_lock_file_open() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let held = lock_backup_dir(&dir).unwrap().unwrap();
    let as_a_child_has_it = held.0.try_clone().unwrap();
    assert!(lock_backup_dir(&dir).is_err());
    drop(held);
    lock_backup_dir(&dir).unwrap();
    drop(as_a_child_has_it);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn dump_round_trip_rotates_the_same_week_and_incremental_when_the_tools_exist() {
    use std::os::unix::fs::PermissionsExt;
    use std::slice::from_ref;

    use super::super::embedded::EmbeddedCluster;

    let base = temp_dir();
    let _guard = DirGuard(base.clone());
    let (cluster, driver) = EmbeddedCluster::start(base.join("embedded"), 20).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    conn.execute("CREATE TABLE backup_kept (n int)", &[]).unwrap();
    conn.execute("INSERT INTO backup_kept (n) VALUES (?)", &[Value::I32(7)])
        .unwrap();
    // a telemetry table: the dump keeps its definition and none of its rows
    conn.execute("CREATE SCHEMA IF NOT EXISTS search", &[]).unwrap();
    conn.execute("CREATE TABLE search.otel_spans (doc_id text)", &[])
        .unwrap();
    conn.execute("INSERT INTO search.otel_spans (doc_id) VALUES ('span')", &[])
        .unwrap();
    drop(conn);

    let target = cluster.tool_connect("moqui");
    let backup = base.join("backup");
    std::fs::create_dir_all(&backup).unwrap();
    std::fs::write(backup.join("moqui-20000101T000000Z-d.dump.partial"), b"partial").unwrap();
    let older = Timestamp::now().checked_sub(SignedDuration::from_secs(2)).unwrap();
    let same_week = week_key(older) == week_key(Timestamp::now());
    let old_name = archive_name("moqui", older, Tier::Daily, true);
    if same_week {
        std::fs::write(backup.join(&old_name), b"older").unwrap();
    }

    let outcome = run(from_ref(&target), &base, &request(BackupMode::Dump, backup.clone(), 1)).unwrap();
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.backup_kind, "dump");
    assert!(outcome.archive_path.is_file(), "{}", outcome.archive_path.display());
    let mode = std::fs::metadata(&outcome.archive_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(!backup.join("moqui-20000101T000000Z-d.dump.partial").exists());
    assert!(outcome.keep.iter().all(|kept| !kept.name.ends_with(".partial")));
    if same_week {
        assert!(!backup.join(&old_name).exists(), "{old_name} stayed");
        assert!(
            outcome.removed.iter().any(|name| name == &old_name),
            "removed {:?}",
            outcome.removed
        );
        let weekly = std::fs::read_dir(&backup)
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().contains("-w"));
        assert!(!weekly, "a same-week daily was promoted");
    }

    cluster.load_save(&outcome.archive_path).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn.query_once("SELECT n FROM backup_kept", &[]).unwrap();
    assert_eq!(rows[0].get("n"), Some(&Value::I32(7)));
    let spans = conn
        .query_once("SELECT count(*)::int AS n FROM search.otel_spans", &[])
        .unwrap();
    assert_eq!(spans[0].get("n"), Some(&Value::I32(0)), "the table is restored empty");
    drop(conn);

    // Explicit opt-out includes the data, even on the same cluster with the default exclusions.
    let mut conn = driver.connect_postgres().unwrap();
    conn.execute("INSERT INTO search.otel_spans (doc_id) VALUES ('included')", &[])
        .unwrap();
    drop(conn);
    let mut all = request(BackupMode::Dump, base.join("with-telemetry"), 1);
    all.exclude_table_data = moqui_core::backup::exclude_table_data("none");
    let full_dump = run(from_ref(&target), &base, &all).unwrap();
    assert!(full_dump.errors.is_empty(), "{:?}", full_dump.errors);
    cluster.load_save(&full_dump.archive_path).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    let spans = conn
        .query_once(
            "SELECT count(*)::int AS n FROM search.otel_spans WHERE doc_id = 'included'",
            &[],
        )
        .unwrap();
    assert_eq!(spans[0].get("n"), Some(&Value::I32(1)));
    drop(conn);

    let combine = tool_bin(&target.bin_dir, "pg_combinebackup");
    let verify = tool_bin(&target.bin_dir, "pg_verifybackup");
    if !combine.is_file() || !verify.is_file() {
        eprintln!("skipping incremental backup: pg_combinebackup or pg_verifybackup is not in the theseus install");
        return;
    }
    let incr = base.join("backup-incr");
    let first = run(
        from_ref(&target),
        &base,
        &request(BackupMode::Incremental, incr.clone(), 7),
    )
    .unwrap();
    if first.errors.iter().any(|err| err.contains("pg_hba")) {
        assert!(
            first
                .errors
                .iter()
                .any(|err| err.contains("leaves that file unchanged")),
            "{:?}",
            first.errors
        );
        return;
    }
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    assert_eq!(first.backup_kind, "full");
    assert!(first.archive_path.join("backup_manifest").is_file());
    assert!(first.archive_path.join("PG_VERSION").is_file());
    let sidecar = std::fs::read_to_string(first.archive_path.join(SIDECAR)).unwrap();
    assert!(sidecar.contains("kind=full"), "{sidecar}");
    let full_name = first.archive_path.file_name().unwrap().to_string_lossy().into_owned();

    let second = run(from_ref(&target), &base, &request(BackupMode::Incremental, incr, 7)).unwrap();
    if second.errors.iter().any(|err| err.contains("pg_hba")) {
        assert!(
            second
                .errors
                .iter()
                .any(|err| err.contains("leaves that file unchanged")),
            "{:?}",
            second.errors
        );
        return;
    }
    assert!(second.errors.is_empty(), "{:?}", second.errors);
    assert_eq!(second.backup_kind, "incremental", "{:?}", second.errors);
    let sidecar = std::fs::read_to_string(second.archive_path.join(SIDECAR)).unwrap();
    assert!(sidecar.contains("kind=incremental"), "{sidecar}");
    assert!(sidecar.contains(&format!("parent={full_name}")), "{sidecar}");

    let combined = base.join("combined");
    let output = Command::new(&combine)
        .args([
            "-o",
            combined.to_str().unwrap(),
            first.archive_path.to_str().unwrap(),
            second.archive_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(combined.join("PG_VERSION").is_file());
}

/// The content group's database in the entity cluster is a target of its own: dump mode archives each database under its
/// prefix, and the content archive restores that database.
#[cfg(unix)]
#[test]
fn another_database_of_the_cluster_is_archived_under_its_own_prefix() {
    use super::super::embedded::EmbeddedCluster;

    let base = temp_dir();
    let _guard = DirGuard(base.clone());
    let (cluster, _driver) = EmbeddedCluster::start(base.join("embedded"), 20).unwrap();
    let content = cluster.database_driver("moqui_content").unwrap();
    let mut conn = content.connect_postgres().unwrap();
    conn.execute("CREATE TABLE content_kept (n int)", &[]).unwrap();
    conn.execute("INSERT INTO content_kept (n) VALUES (?)", &[Value::I32(9)])
        .unwrap();
    drop(conn);
    let targets = [
        cluster.tool_connect("moqui"),
        cluster.tool_connect_database("moqui_content", "moqui_content"),
    ];
    let backup = base.join("backup");
    std::fs::create_dir_all(&backup).unwrap();
    let outcome = run(&targets, &base, &request(BackupMode::Dump, backup.clone(), 1)).unwrap();
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert!(
        outcome
            .archive_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("moqui-"),
        "the moqui archive is the outcome's: {}",
        outcome.archive_path.display()
    );
    // the archives of one run share their stamp, so a restore of the moqui archive finds the content archive
    let siblings = super::super::embedded::sibling_dumps(&outcome.archive_path);
    assert_eq!(siblings.len(), 1, "{siblings:?}");
    assert_eq!(siblings[0].0, "moqui_content");
    let content_archive = siblings[0].1.clone();
    assert!(outcome.keep.iter().any(|kept| kept.name.starts_with("moqui_content-")));
    assert_names_no_role(&std::fs::read(&content_archive).unwrap(), "content_kept");

    let mut conn = content.connect_postgres().unwrap();
    conn.execute("DROP TABLE content_kept", &[]).unwrap();
    drop(conn);
    cluster.load_database("moqui_content", &content_archive).unwrap();
    let mut conn = content.connect_postgres().unwrap();
    let rows = conn.query_once("SELECT n FROM content_kept", &[]).unwrap();
    assert_eq!(rows[0].get("n"), Some(&Value::I32(9)));
}

#[cfg(unix)]
fn week_key(stamp: Timestamp) -> (i16, i8) {
    let week = stamp
        .to_zoned_datetime(moqui_core::l10n::server_time_zone())
        .date()
        .iso_week_date();
    (week.year(), week.week())
}

#[test]
fn a_chained_incremental_is_taken_from_the_newest_archive_of_its_generation() {
    let at = |seconds: i64| Timestamp::from_second(1_800_000_000 + seconds).unwrap();
    let physical = |name: &str, seconds: i64, parent: Option<&str>| Physical {
        name: name.to_string(),
        stamp: at(seconds),
        parent: parent.map(str::to_string),
        full: parent.is_none(),
    };
    let archives = vec![
        physical("old-full", 0, None),
        physical("old-incr", 10, Some("old-full")),
        physical("full", 20, None),
        physical("incr1", 30, Some("full")),
        physical("incr2", 40, Some("incr1")),
        physical("stray", 50, Some("old-incr")),
    ];
    let full = newest_full(&archives).unwrap();
    assert_eq!(full.name, "full");
    let generation = generation(&archives, &full.name);
    assert_eq!(generation.len(), 3);
    assert_eq!(incremental_parent(&archives, full, &generation, false).name, "full");
    assert_eq!(incremental_parent(&archives, full, &generation, true).name, "incr2");
}

/// SEC-DAT-06: pg_dump writes into a partial file made `0600` before it runs, an older partial emptied and made so too,
/// so a dump is never readable by others while it is written.
#[cfg(unix)]
#[test]
fn a_dump_s_partial_file_is_this_user_s_alone_before_pg_dump_writes_it() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = temp_dir();
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let fresh = dir.join("fresh.dump.partial");
    private_partial(&fresh).unwrap();
    assert_eq!(mode(&fresh), 0o600);
    let stale = dir.join("stale.dump.partial");
    std::fs::write(&stale, "an older run's dump").unwrap();
    std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o644)).unwrap();
    private_partial(&stale).unwrap();
    assert_eq!(mode(&stale), 0o600);
    assert_eq!(std::fs::metadata(&stale).unwrap().len(), 0);
}

/// SEC-CLI-114: with a recipient, each database's dump is sealed as pg_dump writes it, `.dump.age`, owner-only, with no
/// plain dump or its rows anywhere in the folder, and it restores once opened with the recipient's identity; a
/// recipient that is not one fails the backup before anything is dumped.
#[cfg(unix)]
#[test]
fn a_sealed_backup_holds_no_plain_dump_and_restores_with_its_key() {
    use std::io::Read as _;
    use std::os::unix::fs::PermissionsExt as _;

    use super::super::embedded::EmbeddedCluster;

    let base = temp_dir();
    let _guard = DirGuard(base.clone());
    let (cluster, _driver) = EmbeddedCluster::start(base.join("embedded"), 20).unwrap();
    let content = cluster.database_driver("moqui_content").unwrap();
    let mut conn = content.connect_postgres().unwrap();
    conn.execute("CREATE TABLE sealed_kept (body text)", &[]).unwrap();
    conn.execute(
        "INSERT INTO sealed_kept (body) VALUES (?)",
        &[Value::string("a row no plain file may hold")],
    )
    .unwrap();
    drop(conn);
    let targets = [
        cluster.tool_connect("moqui"),
        cluster.tool_connect_database("moqui_content", "moqui_content"),
    ];
    let backup = base.join("backup");
    std::fs::create_dir_all(&backup).unwrap();

    let mut refused = request(BackupMode::Dump, backup.clone(), 1);
    refused.recipient = Some("age1notarecipient".to_string());
    let err = run(&targets, &base, &refused).unwrap_err();
    assert!(err.message().contains("database-backup@recipient"), "{err}");
    assert_eq!(
        std::fs::read_dir(&backup).unwrap().count(),
        0,
        "a refused backup left a file"
    );

    let identity = moqui_lib::age::Identity::generate().unwrap();
    let mut sealed = request(BackupMode::Dump, backup.clone(), 1);
    sealed.recipient = Some(identity.recipient().to_string());
    let outcome = run(&targets, &base, &sealed).unwrap();
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let names: Vec<String> = outcome.keep.iter().map(|kept| kept.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    for kept in &outcome.keep {
        assert!(kept.name.ends_with(".dump.age"), "{}", kept.name);
        let bytes = std::fs::read(&kept.path).unwrap();
        assert!(
            bytes.starts_with(b"age-encryption.org/v1\n"),
            "{} is not sealed",
            kept.name
        );
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !text.contains("PGDMP") && !text.contains("a row no plain file may hold"),
            "{}",
            kept.name
        );
        assert_eq!(
            std::fs::metadata(&kept.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // a restore of the moqui archive finds the content archive by the same name
    let siblings = super::super::embedded::sibling_dumps(&outcome.archive_path);
    assert_eq!(siblings.len(), 1, "{siblings:?}");
    let mut opened = Vec::new();
    moqui_lib::age::Decryptor::new(std::fs::File::open(&siblings[0].1).unwrap(), &identity)
        .unwrap()
        .read_to_end(&mut opened)
        .unwrap();
    assert!(opened.starts_with(b"PGDMP"));
    assert_names_no_role(&opened, "sealed_kept");
    let plain = base.join("opened.dump");
    std::fs::write(&plain, &opened).unwrap();
    let mut conn = content.connect_postgres().unwrap();
    conn.execute("DROP TABLE sealed_kept", &[]).unwrap();
    drop(conn);
    cluster.load_database("moqui_content", &plain).unwrap();
    let mut conn = content.connect_postgres().unwrap();
    let rows = conn.query_once("SELECT body FROM sealed_kept", &[]).unwrap();
    assert_eq!(
        rows[0].get("body"),
        Some(&Value::string("a row no plain file may hold"))
    );
}

#[test]
fn excluded_tables_become_pg_dump_exclude_table_data_arguments() {
    assert_eq!(
        exclude_data_args(&["search.otel_spans*".to_string(), "search.otel_logs*".to_string()]),
        [
            "--exclude-table-data=search.otel_spans*",
            "--exclude-table-data=search.otel_logs*"
        ]
    );
    assert!(exclude_data_args(&[]).is_empty());
}
