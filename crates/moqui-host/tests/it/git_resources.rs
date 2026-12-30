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

//! `git://` files in a database repository on the seeded embedded Postgres: `/resources` (the elFinder protocol) writes them (each write a commit,
//! the objects `bytea` rows of `GitObject`), the file download reads one back, `export#GitRepository` writes the
//! repository to disk, and the git command line, when installed, reads the export. The provider over each storage is
//! `moqui-git/src/tests.rs`.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "git"))]

use std::net::SocketAddr;

use crate::common::{basic, exchange, http_request, start_with_data};
use base64::Engine as _;

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.resource.GitRepository repositoryId="gate-git" repositoryKind="db" description="Gate git"/>
</entity-facade-xml>"#;
const ROOT: &str = "git://gate-git";

fn hash(path: &str) -> String {
    format!("db_{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(path))
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn post(address: SocketAddr, auth: &str, path: &str, body: &str) -> (u16, String) {
    let request = http_request(
        "POST",
        path,
        &[
            ("Authorization", auth),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        body,
    );
    let (status, _, text) = exchange(address, &request);
    (status, text)
}

fn resources(address: SocketAddr, auth: &str, pairs: &[(&str, &str)]) -> (u16, String) {
    let mut body = format!("resourceRoot={}", encode(ROOT));
    for (key, value) in pairs {
        body.push_str(&format!("&{}={}", encode(key), encode(value)));
    }
    post(address, auth, "/resources", &body)
}

fn json(address: SocketAddr, auth: &str, pairs: &[(&str, &str)]) -> serde_json::Value {
    let (status, body) = resources(address, auth, pairs);
    assert_eq!(status, 200, "{pairs:?}: {body}");
    serde_json::from_str(&body).unwrap_or_else(|err| panic!("{pairs:?}: {err}: {body}"))
}

fn git(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[test]
fn a_database_git_repository_is_written_through_resources_and_exported() {
    if !crate::common::own_process() {
        return;
    }
    let gate = start_with_data("git-resources", DATA);
    let address = gate.server.address();
    let john = basic("john.doe", "moqui");

    let opened = json(address, &john, &[("cmd", "open"), ("init", "1")]);
    assert_eq!(opened["cwd"]["mime"], "directory", "{opened}");
    let made = json(
        address,
        &john,
        &[("cmd", "mkdir"), ("target", "db_cm9vdA"), ("name", "docs")],
    );
    assert_eq!(made["added"][0]["hash"], hash("docs"), "{made}");
    let file = json(
        address,
        &john,
        &[("cmd", "mkfile"), ("target", &hash("docs")), ("name", "a.md")],
    );
    assert_eq!(file["added"][0]["hash"], hash("docs/a.md"), "{file}");
    for content in ["# A\n\nfirst\n", "# A\n\nsecond, with ünïcode\n"] {
        let put = json(
            address,
            &john,
            &[("cmd", "put"), ("target", &hash("docs/a.md")), ("content", content)],
        );
        assert!(put["changed"].is_array(), "{put}");
    }
    let got = json(address, &john, &[("cmd", "get"), ("target", &hash("docs/a.md"))]);
    assert_eq!(got["content"], "# A\n\nsecond, with ünïcode\n", "{got}");
    let (status, text) = resources(
        address,
        &john,
        &[("cmd", "file"), ("target", &hash("docs/a.md")), ("download", "1")],
    );
    assert_eq!(status, 200, "{text}");
    assert_eq!(text, "# A\n\nsecond, with ünïcode\n");

    let (status, _, page) = exchange(
        address,
        &http_request(
            "GET",
            "/System/Resource/GitRepositoryDetail?repositoryId=gate-git",
            &[("Authorization", &john)],
            "",
        ),
    );
    assert_eq!(status, 200, "{page}");
    assert!(!page.contains("Error rendering"), "{page}");
    assert!(page.contains("git://gate-git/"), "{page}");

    // with authorization on, a targetPath is a relative path under runtime/git-export (SEC-GIT-07)
    let target = gate.runtime.join("git-export").join("gate-git.git");
    let (status, body) = post(
        address,
        &john,
        "/Tools/Service/ServiceRun/runJson",
        &format!(
            "serviceName={}&repositoryId=gate-git&targetPath={}",
            encode("org.moqui.git.GitServices.export#GitRepository"),
            encode("gate-git.git")
        ),
    );
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("exportPath"), "{body}");
    assert!(target.join("HEAD").is_file(), "{body}");
    let target_dir = target.to_string_lossy().into_owned();
    if let Some(log) = git(&["--git-dir", &target_dir, "log", "--format=%s", "main"]) {
        // mkdir (.gitkeep), mkfile, and two puts
        assert_eq!(
            log.lines().collect::<Vec<_>>(),
            [
                "Update docs/a.md",
                "Update docs/a.md",
                "Create docs/a.md",
                "Create directory docs"
            ],
            "{log}"
        );
        assert_eq!(
            git(&["--git-dir", &target_dir, "show", "main:docs/a.md"]).as_deref(),
            Some("# A\n\nsecond, with ünïcode\n")
        );
        assert!(git(&["--git-dir", &target_dir, "fsck", "--strict"]).is_some());
    }
}

/// A database made before large files of a repository on disk were files has a foreign key from their rows to the content
/// blobs. The move drops it, and brings the content to the repository's directory, where a write in a transaction of the
/// caller's puts the next one.
#[test]
fn large_files_of_a_repository_on_disk_leave_an_older_database() {
    use moqui_core::entity::EntityValue;
    use moqui_core::resource::blob::BlobStore;
    use moqui_core::transaction::TransactionAttribute;
    use moqui_lib::object::Value;

    if !crate::common::own_process() {
        return;
    }
    let data = r#"<entity-facade-xml type="seed">
        <moqui.resource.GitRepository repositoryId="gate-disk" repositoryKind="local" description="On disk"/>
    </entity-facade-xml>"#;
    // the disk of the test may be nearly full
    let room = [("moqui_conf__git_server__lfs_move_reserve_bytes", "0")];
    let gate = crate::common::start_with_conf_properties("git-lfs-move", Some(data), "", &room);
    let factory = std::sync::Arc::clone(gate.server.factory());
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let facade = factory.entity().unwrap();
    let resources = factory.resource();
    let sync = |name: &str, parameters: &[(&str, &str)]| {
        let parameters = parameters
            .iter()
            .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
            .collect();
        let out = moqui_core::service::sync(&format!("org.moqui.{name}"), &parameters).unwrap();
        assert!(
            context.message().errors().is_empty(),
            "{name}: {:?}",
            context.message().errors_text()
        );
        let result = out.get("results").or_else(|| out.get("deletedCount"));
        moqui_lib::json::to_json(result.unwrap_or(&Value::Null))
    };
    sync(
        "git.GitServices.setup#GitLfs",
        &[("repositoryId", "gate-disk"), ("patterns", "*.mp4")],
    );

    // as such a database has it: the key, and an object in a content blob
    let tx = facade.transactions_for("moqui.resource.GitLfsObject").unwrap();
    let execute = |sql: &str| tx.with_reserve(|conn| conn.execute(sql, &[])).unwrap();
    execute(
        "ALTER TABLE git_lfs_object ADD CONSTRAINT old_lfs_blob FOREIGN KEY (oid) REFERENCES content_blob (blob_id)",
    );
    let first: Vec<u8> = (0..400_000u32).map(|n| (n * 17 % 251) as u8).collect();
    let info = BlobStore::new(facade.clone()).put_bytes(&first).unwrap();
    let mut row = EntityValue::make(&facade, "moqui.resource.GitLfsObject").unwrap();
    row.set("repositoryId", Value::string("gate-disk"));
    row.set("oid", Value::string(&info.id));
    row.set("objectSize", Value::I64(400_000));
    row.create(&facade).unwrap();

    let moved = sync("git.GitServices.move#GitLfsObjects", &[("repositoryId", "gate-disk")]);
    assert_eq!(
        (&moved[0]["movedCount"], &moved[0]["stopped"]),
        (&1.into(), &serde_json::Value::Null),
        "{moved}"
    );
    let objects = gate.runtime.join("git/gate-disk/lfs/objects");
    let file = |oid: &str| objects.join(&oid[..2]).join(&oid[2..4]).join(oid);
    assert!(std::fs::read(file(&info.id)).unwrap() == first);

    // the database's copy, past its days, goes once the file was read and is whole, and makes one anew that is not
    let collect = || {
        execute("UPDATE content_blob SET last_updated_stamp = TIMESTAMP '2020-01-01 00:00:00'");
        sync("resource.ResourceServices.gc#ContentBlobs", &[])
    };
    std::fs::remove_file(file(&info.id)).unwrap();
    assert_eq!(collect(), 0);
    assert!(std::fs::read(file(&info.id)).unwrap() == first);
    assert_eq!(collect(), 1);
    assert!(BlobStore::new(facade.clone()).stat(&info.id).unwrap().is_none());

    let second: Vec<u8> = first.iter().rev().copied().collect();
    let location = "git://gate-disk/film.mp4";
    facade
        .transactions_for("moqui.resource.GitRepository")
        .unwrap()
        .run(TransactionAttribute::Cache, None, || {
            resources
                .write_bytes(location, &second)
                .map_err(|err| moqui_lib::error::Error::new(err.message()))?;
            assert!(
                resources.location_bytes(location).unwrap().unwrap() == second,
                "read where it was written"
            );
            Ok(())
        })
        .unwrap();
    assert!(file(&moqui_core::resource::blob::blob_id(&second)).is_file());
    let check = sync("git.GitServices.check#GitLfsObjects", &[("repositoryId", "gate-disk")]);
    assert_eq!(check[0]["checkedCount"], 2, "{check}");
    assert_eq!(check[0]["inDatabaseCount"], 0, "{check}");
}
