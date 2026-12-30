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

//! The git server against the git command line, without the host: a small HTTP/1.1 listener here calls
//! [`super::serve_http`] (stateless RPC, protocol v0 and v2) and a `git://` listener calls [`super::serve_ssh`] (one
//! stateful conversation, as over SSH), on the in-memory database. Each test is skipped when git is not installed.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use gix::objs::Kind;
use moqui_lib::object::Value;

use super::{pack_out, plan, GitHttpRequest, GitService, HttpResponder};
use crate::ops::{self, Author, Edit};
use crate::store::{GitStore, MemoryStore};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};

pub(crate) const WRITER: &str = "git.writer";
pub(crate) const READER: &str = "git.reader";
pub(crate) const PASSWORD: &str = "moqui-test-1";

pub(crate) struct Fixture {
    pub(crate) context: ExecutionContext,
    pub(crate) entity: EntityFacade,
    pub(crate) dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub(crate) fn create(entity: &EntityFacade, name: &str, pairs: &[(&str, &str)]) {
    let mut row = EntityValue::make(entity, name).unwrap();
    for (field, value) in pairs {
        row.set(*field, Value::string(*value));
    }
    row.create(entity).unwrap();
}

pub(crate) fn user(entity: &EntityFacade, username: &str) {
    let mut row = EntityValue::make(entity, "moqui.security.UserAccount").unwrap();
    row.set("userId", Value::string(username));
    row.set("username", Value::string(username));
    row.set("userFullName", Value::string(format!("Test {username}")));
    row.set("emailAddress", Value::string(format!("{username}@example.com")));
    row.set(
        "currentPassword",
        Value::string(moqui_core::user::hash_password(PASSWORD).unwrap()),
    );
    row.create(entity).unwrap();
}

/// `username`'s account as failed sign-ins leave it: locked for a while, not closed.
pub(crate) fn lock_for_a_while(fixture: &Fixture, username: &str) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut row = fixture
        .entity
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", Value::string(username))
        .one()
        .unwrap()
        .unwrap();
    let now = Value::I64(moqui_core::user::now_millis());
    row.set("disabled", Value::string("Y"));
    row.set(
        "disabledDateTime",
        moqui_lib::object::basic_convert(&now, "Timestamp").value,
    );
    row.update(&fixture.entity).unwrap();
}

/// Two users: the writer has every action on every repository, the reader only `view`.
pub(crate) fn fixture(name: &str) -> Fixture {
    fixture_in(name, std::path::PathBuf::from("."))
}

/// [`fixture`] in a framework directory: with its services, for the drive rule.
pub(crate) fn fixture_in(name: &str, framework: std::path::PathBuf) -> Fixture {
    fixture_with(name, framework, "")
}

/// [`fixture_in`] with more of the conf (`extra`, elements of `moqui-conf`).
pub(crate) fn fixture_with(name: &str, framework: std::path::PathBuf, extra: &str) -> Fixture {
    let context = ExecutionContextFactory::test_context_in(
        &format!(
            r#"<moqui-conf><artifact-execution-facade>
            <artifact-execution type="AT_GIT_REPOSITORY" authz-enabled="true"/>
            <artifact-execution type="AT_ENTITY" authz-enabled="true"/>
        </artifact-execution-facade>{extra}</moqui-conf>"#
        ),
        moqui_core::service::ServicePools::idle(),
        framework,
    );
    let entity = moqui_core::testing::open();
    context.factory().set_entity(entity.clone());
    crate::install(context.factory()).unwrap();
    crate::tests::allow_temp_roots();
    let dir = std::env::temp_dir().join(format!("moqui-git-server-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    {
        let _entered = context.enter();
        let _authz = context.disable_authz();
        user(&entity, WRITER);
        user(&entity, READER);
        create(
            &entity,
            "moqui.security.ArtifactGroup",
            &[("artifactGroupId", "GIT_ALL")],
        );
        create(
            &entity,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "GIT_ALL"),
                ("artifactName", ".*"),
                ("artifactTypeEnumId", "AT_GIT_REPOSITORY"),
                ("nameIsPattern", "Y"),
                ("inheritAuthz", "N"),
            ],
        );
        for (group, member, action) in [
            ("GIT_WRITERS", WRITER, "AUTHZA_ALL"),
            ("GIT_READERS", READER, "AUTHZA_VIEW"),
        ] {
            create(&entity, "moqui.security.UserGroup", &[("userGroupId", group)]);
            let mut row = EntityValue::make(&entity, "moqui.security.UserGroupMember").unwrap();
            row.set("userId", Value::string(member));
            row.set("userGroupId", Value::string(group));
            row.set(
                "fromDate",
                moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
            );
            row.create(&entity).unwrap();
            create(
                &entity,
                "moqui.security.ArtifactAuthz",
                &[
                    ("artifactAuthzId", group),
                    ("userGroupId", group),
                    ("artifactGroupId", "GIT_ALL"),
                    ("authzTypeEnumId", "AUTHZT_ALWAYS"),
                    ("authzActionEnumId", action),
                ],
            );
        }
    }
    Fixture { context, entity, dir }
}

pub(crate) fn define(fixture: &Fixture, id: &str, kind: &str) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut row = EntityValue::make(&fixture.entity, crate::GIT_REPOSITORY).unwrap();
    row.set("repositoryId", Value::string(id));
    row.set("repositoryKind", Value::string(kind));
    if kind != "db" {
        row.set(
            "localPath",
            Value::string(fixture.dir.join(format!("{id}.git")).to_string_lossy()),
        );
    }
    row.create(&fixture.entity).unwrap();
}

// ---- an HTTP/1.1 listener over serve_http ----

struct Chunked<R> {
    inner: R,
    left: usize,
    done: bool,
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.done {
            return Ok(0);
        }
        if self.left == 0 {
            let mut line = String::new();
            self.inner.read_line(&mut line)?;
            if line.trim().is_empty() {
                line.clear();
                self.inner.read_line(&mut line)?;
            }
            self.left = usize::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16)
                .map_err(|_| std::io::Error::other(format!("bad chunk size {line:?}")))?;
            if self.left == 0 {
                self.done = true;
                let mut end = String::new();
                self.inner.read_line(&mut end)?;
                return Ok(0);
            }
        }
        let wanted = buf.len().min(self.left);
        let read = self.inner.read(&mut buf[..wanted])?;
        self.left -= read;
        if self.left == 0 {
            let mut end = [0u8; 2];
            self.inner.read_exact(&mut end)?;
        }
        Ok(read)
    }
}

struct Responder {
    stream: std::io::BufWriter<TcpStream>,
    status: Option<u16>,
}

impl HttpResponder for Responder {
    fn head(&mut self, status: u16, headers: &[(&str, String)]) -> std::io::Result<()> {
        self.status = Some(status);
        write!(self.stream, "HTTP/1.1 {status} X\r\n")?;
        for (name, value) in headers {
            write!(self.stream, "{name}: {value}\r\n")?;
        }
        write!(self.stream, "Connection: close\r\n\r\n")
    }

    fn body(&mut self) -> &mut dyn Write {
        &mut self.stream
    }
}

fn handle(factory: &Arc<ExecutionContextFactory>, stream: TcpStream) {
    let context = factory.new_context();
    let _entered = context.enter();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut parts = line.split_whitespace();
    let (method, target) = (
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
    );
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let rest = path.strip_prefix("/git/").unwrap_or("");
    let (repository, tail) = super::path::split_request(rest).unwrap_or((rest, ""));
    if let Some(lfs_path) = tail.strip_prefix("info/lfs/") {
        let content_length = headers
            .get("content-length")
            .and_then(|value| value.parse::<u64>().ok());
        let request = super::lfs::LfsHttpRequest {
            repository: super::repository_of(repository).unwrap_or_default(),
            method: method.clone(),
            path: lfs_path.to_string(),
            query: query.to_string(),
            authorization: headers.get("authorization").cloned(),
            api_key: None,
            range: headers.get("range").cloned(),
            content_length,
            secure: !headers.contains_key("x-test-insecure"),
            client_ip: "127.0.0.1".into(),
            origin: headers.get("host").map(|host| format!("http://{host}")),
        };
        let mut body = reader.take(content_length.unwrap_or(0));
        let mut responder = Responder {
            stream: std::io::BufWriter::new(stream),
            status: None,
        };
        super::lfs::serve_lfs(&request, &mut body, &mut responder);
        let _ = responder.stream.flush();
        // a body not read (a refused request) is read, so closing does not reset the connection
        let _ = std::io::copy(&mut body, &mut std::io::sink());
        return;
    }
    let (service, advertise) = match (method.as_str(), tail) {
        ("GET", "info/refs") => (query.strip_prefix("service=").and_then(GitService::from_name), true),
        ("POST", name) => (GitService::from_name(name), false),
        _ => (None, false),
    };
    let mut responder = Responder {
        stream: std::io::BufWriter::new(stream),
        status: None,
    };
    let Some(service) = service else {
        responder.head(404, &[]).unwrap();
        return;
    };
    let request = GitHttpRequest {
        repository: super::repository_of(repository).unwrap_or_default(),
        service,
        advertise,
        git_protocol: headers.get("git-protocol").cloned(),
        gzip: headers.get("content-encoding").is_some_and(|value| value == "gzip"),
        authorization: headers.get("authorization").cloned(),
        api_key: headers.get("api_key").cloned(),
        secure: !headers.contains_key("x-test-insecure"),
        client_ip: "127.0.0.1".into(),
    };
    let mut body: Box<dyn Read> = if headers.get("transfer-encoding").is_some_and(|value| value == "chunked") {
        Box::new(Chunked {
            inner: reader,
            left: 0,
            done: false,
        })
    } else {
        let length: u64 = headers
            .get("content-length")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        Box::new(reader.take(length))
    };
    super::serve_http(&request, &mut body, &mut responder);
    let _ = responder.stream.flush();
    // what is left of the body (a refused request's, the last chunk's end after a pack) is read, so closing does not
    // reset the connection before the client has the response
    let _ = std::io::copy(&mut body, &mut std::io::sink());
}

/// Serve HTTP on a free port of loopback; the base URL.
pub(crate) fn http_server(factory: &Arc<ExecutionContextFactory>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let factory = Arc::clone(factory);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let factory = Arc::clone(&factory);
            std::thread::spawn(move || handle(&factory, stream));
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// Serve `git://` on a free port: the first pkt-line names the service and repository (and `version=2` in its extra
/// parameters), then the conversation is stateful, as over SSH, as `username`.
pub(crate) fn daemon(factory: &Arc<ExecutionContextFactory>, username: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let factory = Arc::clone(factory);
    let username = username.to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let factory = Arc::clone(&factory);
            let username = username.clone();
            std::thread::spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                let mut input = stream.try_clone().unwrap();
                let Some(super::pktline::Packet::Data(first)) = super::pktline::read(&mut input).unwrap() else {
                    return;
                };
                let mut fields = first.split(|byte| *byte == 0);
                let command = String::from_utf8_lossy(fields.next().unwrap_or_default()).into_owned();
                let protocol = fields
                    .map(|field| String::from_utf8_lossy(field).into_owned())
                    .find(|field| field.starts_with("version="));
                let (service, path) = command.split_once(' ').unwrap_or((&command, ""));
                let mut output = std::io::BufWriter::new(stream);
                let mut errors = Vec::new();
                super::serve_ssh(
                    &username,
                    &format!("{service} '{path}'"),
                    protocol.as_deref(),
                    &mut input,
                    &mut output,
                    &mut errors,
                );
                let _ = output.flush();
            });
        }
    });
    format!("git://127.0.0.1:{port}")
}

// ---- the git command line ----

pub(crate) fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

/// Run git in `dir` (with a home of its own, so no user config is read). Its output, and whether it succeeded.
pub(crate) fn git_in(dir: &Path, home: &Path, args: &[&str]) -> (bool, String) {
    git_in_with(dir, home, args, std::process::Stdio::null())
}

/// [`git_in`] with `stdin` as its input (`git fast-import`'s stream).
pub(crate) fn git_in_with(dir: &Path, home: &Path, args: &[&str], stdin: std::process::Stdio) -> (bool, String) {
    let mut command = Command::new("git");
    command.stdin(stdin);
    command
        .args([
            "-c",
            "user.name=Test Pusher",
            "-c",
            "user.email=pusher@example.com",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(["-c", "credential.helper="])
        .args(args)
        .current_dir(dir)
        // nothing of the desktop: no config but this, no credential helper or keyring, and no askpass dialog when a
        // test sends no credentials (GIT_TERMINAL_PROMPT only stops the terminal prompt)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("XDG_CONFIG_HOME")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "false")
        .env("SSH_ASKPASS", "false")
        .env_remove("SSH_ASKPASS_REQUIRE")
        .env("GIT_ALLOW_PROTOCOL", "file:git:http:https")
        // a test run from a git hook (a pre-commit or pre-push check) inherits the outer repository's: never touch it
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY");
    // MOQUI_GIT_TRACE=1 shows each pkt-line in the failure output
    if std::env::var_os("MOQUI_GIT_TRACE").is_some() {
        command.env("GIT_TRACE_PACKET", "1");
    }
    let started = std::time::Instant::now();
    let output = command.output().expect("git runs");
    if std::env::var_os("MOQUI_GIT_TIMES").is_some() {
        eprintln!("{:>6} ms git {args:?}", started.elapsed().as_millis());
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr);
    (output.status.success(), text)
}

pub(crate) fn git_ok(dir: &Path, home: &Path, args: &[&str]) -> String {
    let (ok, text) = git_in(dir, home, args);
    assert!(ok, "git {args:?} failed:\n{text}");
    text
}

pub(crate) fn url_with(base: &str, username: &str, id: &str) -> String {
    base.replacen("http://", &format!("http://{username}:{PASSWORD}@"), 1) + &format!("/git/{id}.git")
}

pub(crate) fn write_file(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, text).unwrap();
}

pub(crate) fn head_of(fixture: &Fixture, id: &str, name: &str) -> Option<String> {
    let _entered = fixture.context.enter();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    provider
        .repo(id)
        .unwrap()
        .store
        .read_ref(name)
        .unwrap()
        .map(|id| id.to_string())
}

/// Clone, commit, push, fetch into another clone, and read the pushed file through `git://`, at a protocol version.
fn round_trip(fixture: &Fixture, kind: &str, version: &str) {
    let id = format!("rt-{kind}-v{version}");
    define(fixture, &id, kind);
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join(format!("home-{id}"));
    std::fs::create_dir_all(&home).unwrap();
    let url = url_with(&base, WRITER, &id);
    let protocol = format!("protocol.version={version}");

    // an empty repository clones, then takes a first push that names its default branch
    let first = fixture.dir.join(format!("first-{id}"));
    let out = git_ok(
        &fixture.dir,
        &home,
        &["-c", &protocol, "clone", &url, &first.to_string_lossy()],
    );
    assert!(out.contains("empty repository"), "{out}");
    write_file(&first, "README.md", "# Round trip\n");
    write_file(&first, "src/lib.rs", "pub fn one() -> u32 {\n    1\n}\n");
    git_ok(&first, &home, &["add", "."]);
    git_ok(&first, &home, &["commit", "-m", "First commit\n\nTask: RT-100001"]);
    git_ok(&first, &home, &["-c", &protocol, "push", "origin", "main"]);
    let pushed = git_ok(&first, &home, &["rev-parse", "HEAD"]).trim().to_string();
    assert_eq!(
        head_of(fixture, &id, "refs/heads/main").as_deref(),
        Some(pushed.as_str())
    );

    // a second clone sees it; a commit there is fetched into the first
    let second = fixture.dir.join(format!("second-{id}"));
    git_ok(
        &fixture.dir,
        &home,
        &["-c", &protocol, "clone", &url, &second.to_string_lossy()],
    );
    assert_eq!(
        std::fs::read_to_string(second.join("README.md")).unwrap(),
        "# Round trip\n"
    );
    for round in 0..3 {
        write_file(&second, &format!("notes/{round}.md"), &format!("note {round}\n"));
        git_ok(&second, &home, &["add", "."]);
        git_ok(&second, &home, &["commit", "-m", &format!("Note {round}")]);
    }
    git_ok(&second, &home, &["tag", "-a", "v1.0", "-m", "Release 1.0"]);
    git_ok(
        &second,
        &home,
        &["-c", &protocol, "push", "--follow-tags", "origin", "main"],
    );
    git_ok(&first, &home, &["-c", &protocol, "pull", "--ff-only", "origin", "main"]);
    git_ok(&first, &home, &["-c", &protocol, "fetch", "--tags", "origin"]);
    assert_eq!(std::fs::read_to_string(first.join("notes/2.md")).unwrap(), "note 2\n");
    assert!(git_ok(&first, &home, &["tag", "-l"]).contains("v1.0"));
    if let Some(fsck) = Some(git_ok(&first, &home, &["fsck", "--strict"])) {
        assert!(!fsck.contains("error"), "{fsck}");
    }

    // the pushed files are git:// resources
    {
        let _entered = fixture.context.enter();
        let resources = fixture.context.factory().resource();
        assert_eq!(
            resources
                .get(&format!("git://{id}/notes/1.md"))
                .unwrap()
                .read_text()
                .unwrap(),
            "note 1\n"
        );
        resources
            .write_bytes(&format!("git://{id}/notes/web.md"), b"from the web\n")
            .unwrap();
    }
    git_ok(&first, &home, &["-c", &protocol, "pull", "--ff-only", "origin", "main"]);
    assert_eq!(
        std::fs::read_to_string(first.join("notes/web.md")).unwrap(),
        "from the web\n"
    );

    // a branch, a force push, a delete
    git_ok(&first, &home, &["checkout", "-b", "feature"]);
    write_file(&first, "feature.txt", "feature\n");
    git_ok(&first, &home, &["add", "."]);
    git_ok(&first, &home, &["commit", "-m", "Feature"]);
    git_ok(&first, &home, &["-c", &protocol, "push", "origin", "feature"]);
    git_ok(&first, &home, &["commit", "--amend", "-m", "Feature, amended"]);
    let (ok, out) = git_in(&first, &home, &["-c", &protocol, "push", "origin", "feature"]);
    assert!(!ok && out.contains("rejected"), "{out}");
    git_ok(
        &first,
        &home,
        &["-c", &protocol, "push", "--force", "origin", "feature"],
    );
    git_ok(
        &first,
        &home,
        &["-c", &protocol, "push", "origin", "--delete", "feature"],
    );
    assert_eq!(head_of(fixture, &id, "refs/heads/feature"), None);
    let (ok, out) = git_in(&first, &home, &["-c", &protocol, "push", "origin", "--delete", "main"]);
    assert!(
        !ok && out.contains("deletion of the current branch prohibited"),
        "{out}"
    );
}

#[test]
fn http_clone_push_and_fetch_on_each_kind_and_protocol() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("http");
    for kind in ["local", "db"] {
        for version in ["0", "2"] {
            round_trip(&fixture, kind, version);
        }
    }
}

/// The index files of a repository's packs, by name.
fn pack_indexes(repository: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(repository.join("objects/pack"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "idx"))
        .collect();
    found.sort();
    found
}

/// The index of the pack holding `id`.
fn pack_holding(repository: &Path, id: &str) -> Option<PathBuf> {
    let id = gix::ObjectId::from_hex(id.as_bytes()).unwrap();
    pack_indexes(repository).into_iter().find(|index| {
        gix::odb::pack::index::File::at(index, gix::hash::Kind::Sha1)
            .unwrap()
            .lookup(id)
            .is_some()
    })
}

/// The loose objects of a repository.
fn loose_objects(repository: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for dir in std::fs::read_dir(repository.join("objects")).unwrap().flatten() {
        let prefix = dir.file_name().to_string_lossy().into_owned();
        if prefix.len() != 2 {
            continue;
        }
        for file in std::fs::read_dir(dir.path()).unwrap().flatten() {
            found.push(format!("{prefix}{}", file.file_name().to_string_lossy()));
        }
    }
    found.sort();
    found
}

/// Set a file's time to a month ago.
fn age(path: &Path) {
    let month_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 60 * 60);
    std::fs::File::open(path).unwrap().set_modified(month_ago).unwrap();
}

#[test]
fn a_local_repository_is_repacked_into_one_pack() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("gc-local");
    define(&fixture, "packs", "local");
    let path = fixture.dir.join("packs.git");
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home-packs");
    std::fs::create_dir_all(&home).unwrap();
    let url = url_with(&base, WRITER, "packs");
    let work = fixture.dir.join("work-packs");
    git_ok(&fixture.dir, &home, &["clone", &url, &work.to_string_lossy()]);
    // a pack a push
    for round in 0..3 {
        write_file(&work, &format!("notes/{round}.md"), &big_text(round));
        git_ok(&work, &home, &["add", "."]);
        git_ok(&work, &home, &["commit", "-m", &format!("Note {round}")]);
        git_ok(&work, &home, &["push", "origin", "main"]);
    }
    // loose objects a write
    {
        let _entered = fixture.context.enter();
        let resources = fixture.context.factory().resource();
        for round in 0..2 {
            resources
                .write_bytes(
                    &format!("git://packs/web/{round}.md"),
                    format!("from the web {round}\n").as_bytes(),
                )
                .unwrap();
        }
    }
    git_ok(&work, &home, &["pull", "--ff-only", "origin", "main"]);
    // a branch pushed and deleted, whose pack is a month old: unreachable and old
    git_ok(&work, &home, &["checkout", "-b", "doomed"]);
    write_file(&work, "doomed.txt", "only on the doomed branch\n");
    git_ok(&work, &home, &["add", "."]);
    git_ok(&work, &home, &["commit", "-m", "Doomed"]);
    git_ok(&work, &home, &["push", "origin", "doomed"]);
    let doomed = git_ok(&work, &home, &["rev-parse", "HEAD"]).trim().to_string();
    let doomed_blob = git_ok(&work, &home, &["rev-parse", "HEAD:doomed.txt"])
        .trim()
        .to_string();
    git_ok(&work, &home, &["checkout", "main"]);
    git_ok(&work, &home, &["push", "origin", "--delete", "doomed"]);
    let doomed_index = pack_holding(&path, &doomed_blob).expect("the doomed branch has a pack");
    age(&doomed_index);
    age(&doomed_index.with_extension("pack"));
    // loose objects no ref reaches: one a month old, one new
    let (old, recent) = {
        let store = crate::fs::FsStore::open(&path).unwrap();
        let old = store.write(Kind::Blob, b"old garbage\n").unwrap().to_string();
        let recent = store.write(Kind::Blob, b"recent garbage\n").unwrap().to_string();
        age(&path.join("objects").join(&old[..2]).join(&old[2..]));
        (old, recent)
    };
    settled(&fixture);
    assert_eq!(pack_indexes(&path).len(), 4, "a push each");
    assert!(loose_objects(&path).len() >= 8, "{:?}", loose_objects(&path));

    // a push between the new pack and the deletes: its pack stays
    let (hook_work, hook_home) = (work.clone(), home.clone());
    let hooked = Arc::new(std::sync::Mutex::new(None));
    let hook_commit = Arc::clone(&hooked);
    crate::tests::set_local_gc_hook(
        "packs",
        Some(Arc::new(move || {
            write_file(&hook_work, "late.md", "pushed while the gc ran\n");
            git_ok(&hook_work, &hook_home, &["add", "."]);
            git_ok(&hook_work, &hook_home, &["commit", "-m", "Late"]);
            git_ok(&hook_work, &hook_home, &["push", "origin", "main"]);
            let head = git_ok(&hook_work, &hook_home, &["rev-parse", "HEAD"])
                .trim()
                .to_string();
            *hook_commit.lock().unwrap() = Some(head);
        })),
    );
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let mut options = crate::gc::GcOptions::from_conf(false, std::time::Duration::from_secs(120));
    options.reflog_millis = 0;
    let outcome = {
        let _entered = fixture.context.enter();
        provider.gc(Some("packs"), &options).unwrap()
    };
    crate::tests::set_local_gc_hook("packs", None);
    let report = outcome[0].1.as_ref().unwrap();
    assert!(report.stopped.is_none(), "{report:?}");
    assert_eq!(
        report.deleted, 4,
        "the doomed commit, tree and blob, and the old blob: {report:?}"
    );
    assert!(report.saved_bytes > 0, "{report:?}");
    let late = hooked.lock().unwrap().clone().expect("the hook ran");
    let packs = pack_indexes(&path);
    assert_eq!(packs.len(), 2, "the new pack and the late push's: {packs:?}");
    assert!(pack_holding(&path, &late).is_some(), "the late push's pack stays");
    assert_eq!(loose_objects(&path), vec![recent.clone()]);
    {
        let store = crate::fs::FsStore::open(&path).unwrap();
        let has = |id: &str| {
            store
                .find(&gix::ObjectId::from_hex(id.as_bytes()).unwrap())
                .unwrap()
                .is_some()
        };
        assert!(!has(&old) && !has(&doomed) && !has(&doomed_blob));
        assert!(has(&recent));
    }
    // every ref and its history reads, and the repository is whole
    let git_dir = format!("--git-dir={}", path.display());
    let log = git_ok(&fixture.dir, &home, &[&git_dir, "log", "--format=%s", "main"]);
    assert_eq!(log.lines().count(), 6, "{log}");
    git_ok(&fixture.dir, &home, &[&git_dir, "fsck", "--full", "--no-dangling"]);
    let clone = fixture.dir.join("clone-packs");
    git_ok(&fixture.dir, &home, &["clone", &url, &clone.to_string_lossy()]);
    assert_eq!(std::fs::read_to_string(clone.join("notes/2.md")).unwrap(), big_text(2));
    assert_eq!(
        std::fs::read_to_string(clone.join("web/1.md")).unwrap(),
        "from the web 1\n"
    );
    assert_eq!(
        std::fs::read_to_string(clone.join("late.md")).unwrap(),
        "pushed while the gc ran\n"
    );
    {
        let _entered = fixture.context.enter();
        let resources = fixture.context.factory().resource();
        assert_eq!(
            resources.get("git://packs/notes/0.md").unwrap().read_text().unwrap(),
            big_text(0)
        );
        assert_eq!(resources.version_history("git://packs/web/0.md").unwrap().len(), 1);
    }

    // a second run (of every repository) puts the two packs in one; then there is little to do
    let outcome = {
        let _entered = fixture.context.enter();
        provider.gc(None, &options).unwrap()
    };
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].1.as_ref().unwrap().deleted, 0);
    assert_eq!(pack_indexes(&path).len(), 1);
    assert_eq!(loose_objects(&path), vec![recent.clone()]);
    git_ok(&fixture.dir, &home, &[&git_dir, "fsck", "--full", "--no-dangling"]);
    git_ok(&work, &home, &["pull", "--ff-only", "origin", "main"]);
    let outcome = {
        let _entered = fixture.context.enter();
        provider.gc(Some("packs"), &options).unwrap()
    };
    let report = outcome[0].1.as_ref().unwrap();
    assert!(
        report.stopped.as_deref().is_some_and(|why| why.contains("passed over")),
        "{report:?}"
    );
}

/// A text file of about 20 KB, with `round` changed in a few of its lines.
fn big_text(round: usize) -> String {
    (0..600)
        .map(|line| {
            if line % 97 == round % 97 {
                format!("line {line} was changed in round {round}\n")
            } else {
                format!("line {line} of a file that grows a history of small edits\n")
            }
        })
        .collect()
}

/// The `GitObject` rows of a repository: storage, kind and size by id.
fn object_rows(fixture: &Fixture, id: &str) -> HashMap<String, (String, String, i64)> {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let rows = fixture
        .entity
        .find("moqui.resource.GitObject")
        .unwrap()
        .eq("repositoryId", Value::string(id))
        .list()
        .unwrap();
    rows.iter()
        .map(|row| {
            let text = |name: &str| {
                row.get(name)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            let size = text("objectSize").parse().unwrap_or(0);
            (text("objectId"), (text("storage"), text("objectType"), size))
        })
        .collect()
}

#[test]
fn a_db_repository_keeps_pushed_deltas_and_sends_them_back() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("deltas");
    let id = "deltas";
    define(&fixture, id, "db");
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let url = url_with(&base, WRITER, id);
    let source = fixture.dir.join("source");
    git_ok(&fixture.dir, &home, &["clone", &url, &source.to_string_lossy()]);
    for round in 0..12 {
        write_file(&source, "big.txt", &big_text(round));
        git_ok(&source, &home, &["add", "."]);
        git_ok(&source, &home, &["commit", "-m", &format!("Round {round}")]);
    }
    git_ok(&source, &home, &["push", "origin", "main"]);

    // the push's deltas are rows of their own; commits are whole, and everything is compressed
    let rows = object_rows(&fixture, id);
    let deltas = rows.values().filter(|(storage, _, _)| storage == "delta").count();
    assert!(deltas >= 5, "{deltas} delta rows of {}", rows.len());
    assert!(rows
        .values()
        .all(|(storage, _, _)| storage == "zlib" || storage == "delta"));
    assert!(rows
        .values()
        .filter(|(_, kind, _)| kind == "commit")
        .all(|(storage, _, _)| storage == "zlib"));

    // every version reads back through the store as git has it
    {
        let _entered = fixture.context.enter();
        let provider = crate::provider(fixture.context.factory()).unwrap();
        let store = &provider.repo(id).unwrap().store;
        for commit in git_ok(&source, &home, &["rev-list", "HEAD"]).lines() {
            let blob = git_ok(&source, &home, &["rev-parse", &format!("{commit}:big.txt")]);
            let blob = gix::ObjectId::from_hex(blob.trim().as_bytes()).unwrap();
            let expected = git_ok(&source, &home, &["cat-file", "blob", &blob.to_string()]);
            let (kind, data) = store.find(&blob).unwrap().unwrap();
            assert_eq!(kind, Kind::Blob);
            assert_eq!(String::from_utf8(data).unwrap(), expected);
        }
    }

    // a clone gets them as deltas, with ofs-delta (v2) and without (v0 with the capability turned off is not
    // possible from the client, so both protocols)
    for version in ["0", "2"] {
        let clone = fixture.dir.join(format!("clone-v{version}"));
        let protocol = format!("protocol.version={version}");
        // kept as a pack, small as it is
        let keep = ["-c", "transfer.unpackLimit=1", "-c", &protocol];
        git_ok(
            &fixture.dir,
            &home,
            &[&keep[..], &["clone", &url, &clone.to_string_lossy()]].concat(),
        );
        assert_eq!(std::fs::read_to_string(clone.join("big.txt")).unwrap(), big_text(11));
        let fsck = git_ok(&clone, &home, &["fsck", "--strict", "--full"]);
        assert!(!fsck.contains("error"), "{fsck}");
        let pack_dir = clone.join(".git/objects/pack");
        let index = std::fs::read_dir(&pack_dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "idx"))
            .unwrap();
        let verified = git_ok(&clone, &home, &["verify-pack", "-v", &index.to_string_lossy()]);
        assert!(
            verified.contains("chain length"),
            "the clone's pack has no deltas:\n{verified}"
        );
    }

    // a fetch of one more edit is a thin pack: the delta against the version the client has
    let clone = fixture.dir.join("clone-v2");
    write_file(&source, "big.txt", &big_text(12));
    git_ok(&source, &home, &["commit", "-am", "Round 12"]);
    git_ok(&source, &home, &["push", "origin", "main"]);
    git_ok(&clone, &home, &["pull", "--ff-only", "origin", "main"]);
    assert_eq!(std::fs::read_to_string(clone.join("big.txt")).unwrap(), big_text(12));
    let fsck = git_ok(&clone, &home, &["fsck", "--strict", "--full"]);
    assert!(!fsck.contains("error"), "{fsck}");

    // the same objects pushed again (another branch) are not stored twice
    let before = object_rows(&fixture, id).len();
    git_ok(&source, &home, &["push", "origin", "main:copy"]);
    assert_eq!(object_rows(&fixture, id).len(), before);

    // a collection after a force push deletes what only the old branch had; a clone after it is whole
    git_ok(&source, &home, &["reset", "--hard", "HEAD~1"]);
    git_ok(&source, &home, &["push", "--force", "origin", "main"]);
    git_ok(&source, &home, &["push", "origin", "--delete", "copy"]);
    // the collection keeps what an update still running may read
    settled(&fixture);
    {
        let _entered = fixture.context.enter();
        let provider = crate::provider(fixture.context.factory()).unwrap();
        let store = crate::db::DbStore::new(fixture.entity.clone(), id, crate::db::object_cache());
        store.stamp_all(jiff::Timestamp::now().as_millisecond() - 30 * 24 * 60 * 60 * 1000);
        let mut options = crate::gc::GcOptions::from_conf(false, std::time::Duration::from_secs(120));
        options.reflog_millis = 0;
        let _authz = fixture.context.disable_authz();
        let outcome = provider.gc(Some(id), &options).unwrap();
        let report = outcome[0].1.as_ref().unwrap();
        assert!(report.deleted >= 3, "the commit, tree and blob of round 12: {report:?}");
        let fsck = provider
            .fsck(id, std::time::Instant::now() + std::time::Duration::from_secs(60))
            .unwrap();
        assert!(fsck.errors.is_empty(), "{:?}", fsck.errors);
    }
    let again = fixture.dir.join("after-gc");
    git_ok(&fixture.dir, &home, &["clone", &url, &again.to_string_lossy()]);
    assert_eq!(std::fs::read_to_string(again.join("big.txt")).unwrap(), big_text(11));
    let fsck = git_ok(&again, &home, &["fsck", "--strict", "--full"]);
    assert!(!fsck.contains("error"), "{fsck}");
}

#[test]
fn large_objects_are_content_blobs_streamed_in_and_out() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("large");
    let id = "large";
    define(&fixture, id, "db");
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let url = url_with(&base, WRITER, id);
    let source = fixture.dir.join("source");
    git_ok(&fixture.dir, &home, &["clone", &url, &source.to_string_lossy()]);
    // 9 MiB that does not compress, and 9 MiB of text
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let binary: Vec<u8> = (0..9 * 1024 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    let text: String = (0..300_000)
        .map(|line| format!("line {line} of a large text file\n"))
        .collect();
    std::fs::write(source.join("big.bin"), &binary).unwrap();
    write_file(&source, "big.txt", &text);
    write_file(&source, "small.txt", "small\n");
    git_ok(&source, &home, &["add", "."]);
    git_ok(&source, &home, &["commit", "-m", "Large files"]);
    git_ok(&source, &home, &["push", "origin", "main"]);
    let rows = object_rows(&fixture, id);
    let blob_rows: Vec<_> = rows.values().filter(|(storage, _, _)| storage == "blob").collect();
    assert_eq!(blob_rows.len(), 2, "{rows:?}");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let blobs = fixture
            .entity
            .find("moqui.resource.ContentBlob")
            .unwrap()
            .list()
            .unwrap();
        assert_eq!(blobs.len(), 2);
        let resources = fixture.context.factory().resource();
        assert_eq!(
            resources
                .get(&format!("git://{id}/big.bin"))
                .unwrap()
                .read_bytes()
                .unwrap(),
            binary
        );
        assert_eq!(
            resources
                .get(&format!("git://{id}/big.txt"))
                .unwrap()
                .read_text()
                .unwrap(),
            text
        );
    }
    let clone = fixture.dir.join("clone");
    git_ok(
        &fixture.dir,
        &home,
        &["-c", "protocol.version=2", "clone", &url, &clone.to_string_lossy()],
    );
    assert_eq!(std::fs::read(clone.join("big.bin")).unwrap(), binary);
    assert_eq!(std::fs::read_to_string(clone.join("big.txt")).unwrap(), text);
    let fsck = git_ok(&clone, &home, &["fsck", "--strict", "--full"]);
    assert!(!fsck.contains("error"), "{fsck}");

    // the binary goes from the history; its object, then its blob, are collected
    git_ok(&source, &home, &["rm", "big.bin"]);
    git_ok(&source, &home, &["commit", "--amend", "-m", "Large text only"]);
    git_ok(&source, &home, &["push", "--force", "origin", "main"]);
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let provider = crate::provider(fixture.context.factory()).unwrap();
        let store = crate::db::DbStore::new(fixture.entity.clone(), id, crate::db::object_cache());
        store.stamp_all(jiff::Timestamp::now().as_millisecond() - 30 * 24 * 60 * 60 * 1000);
        fixture
            .entity
            .find("moqui.resource.GitUpdate")
            .unwrap()
            .eq("repositoryId", Value::string(id))
            .update_all([("ecaStatus".to_string(), Value::string("done"))])
            .unwrap();
        let mut options = crate::gc::GcOptions::from_conf(false, std::time::Duration::from_secs(120));
        options.reflog_millis = 0;
        let outcome = provider.gc(Some(id), &options).unwrap();
        let report = outcome[0].1.as_ref().unwrap();
        assert!(report.deleted >= 3, "the old commit, its tree and big.bin: {report:?}");
        let blobs = moqui_core::resource::blob::BlobStore::new(fixture.entity.clone());
        let tomorrow = jiff::Timestamp::now().as_millisecond() + 24 * 60 * 60 * 1000;
        let gc = blobs.collect(tomorrow, false).unwrap();
        assert_eq!(
            (gc.blobs, gc.bytes),
            (1, binary.len() as u64),
            "the binary's blob; the text's is referenced"
        );
        let resources = fixture.context.factory().resource();
        assert_eq!(
            resources
                .get(&format!("git://{id}/big.txt"))
                .unwrap()
                .read_text()
                .unwrap(),
            text
        );
    }
    let again = fixture.dir.join("again");
    git_ok(&fixture.dir, &home, &["clone", &url, &again.to_string_lossy()]);
    assert!(!again.join("big.bin").exists());
    assert_eq!(std::fs::read_to_string(again.join("big.txt")).unwrap(), text);
}

/// One HTTP/1.1 request to `base`: the status, the headers by lowercase name, and the body.
pub(crate) fn http(
    base: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> (u16, HashMap<String, String>, Vec<u8>) {
    let address = base.trim_start_matches("http://");
    let mut stream = TcpStream::connect(address).unwrap();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let split = response.windows(4).position(|window| window == b"\r\n\r\n").unwrap();
    let text = String::from_utf8_lossy(&response[..split]).into_owned();
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    (status, headers, response[split + 4..].to_vec())
}

/// The LFS token key for one test at a time. The tests that sign and check LFS tokens run in one process: one that set
/// its own key, or cleared it, while another ran broke the other's tokens ("git-server@lfs-token-key is not set"). The guard
/// holds the lock while the test runs and clears the key when it is dropped.
pub(crate) struct LfsKey(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

pub(crate) fn lfs_key(value: &str) -> LfsKey {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    moqui_lib::env::set_property("moqui_conf__git_server__lfs_token_key", value.to_string());
    LfsKey(guard)
}

impl Drop for LfsKey {
    fn drop(&mut self) {
        moqui_lib::env::clear_property("moqui_conf__git_server__lfs_token_key");
    }
}

fn json_of(body: &[u8]) -> serde_json::Value {
    serde_json::from_slice(body).unwrap_or_else(|err| panic!("{err}: {}", String::from_utf8_lossy(body)))
}

#[test]
fn lfs_objects_are_uploaded_downloaded_and_locked_over_the_batch_api() {
    let fixture = fixture_with(
        "lfs",
        std::path::PathBuf::from("."),
        r#"<git-server public-url="https://git.example.org/"/>"#,
    );
    let _lfs_key = lfs_key("the key of the lfs test");
    define(&fixture, "art", "db");
    define(&fixture, "other", "db");
    let base = http_server(fixture.context.factory());
    let basic = |user: &str| {
        format!(
            "Basic {}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!("{user}:{PASSWORD}"))
        )
    };
    let (writer, reader) = (basic(WRITER), basic(READER));
    let lfs_json = "application/vnd.git-lfs+json";
    let content: Vec<u8> = (0..3_000_000u32).map(|n| (n * 7 % 251) as u8).collect();
    let oid = moqui_core::resource::blob::blob_id(&content);
    let batch = |repo: &str, auth: &str, operation: &str| {
        let body = serde_json::json!({ "operation": operation, "transfers": ["basic"],
            "objects": [{ "oid": oid, "size": content.len() }], "hash_algo": "sha256" });
        http(
            &base,
            "POST",
            &format!("/git/{repo}.git/info/lfs/objects/batch"),
            &[
                ("Authorization", auth),
                ("Accept", lfs_json),
                ("Content-Type", lfs_json),
            ],
            body.to_string().as_bytes(),
        )
    };
    let path_of = |href: &str| href[href.find("/git/").unwrap()..].to_string();

    // without credentials: 401 with LFS-Authenticate
    let (status, headers, _) = http(&base, "POST", "/git/art.git/info/lfs/objects/batch", &[], b"{}");
    assert_eq!(status, 401);
    assert!(headers.contains_key("lfs-authenticate"));

    // the writer uploads: an upload and a verify action, each with a token
    let (status, _, body) = batch("art", &writer, "upload");
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let reply = json_of(&body);
    let actions = &reply["objects"][0]["actions"];
    let upload = actions["upload"]["href"].as_str().unwrap().to_string();
    let token = actions["upload"]["header"]["Authorization"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(token.starts_with("MoquiLfs v1."));
    let verify = actions["verify"]["href"].as_str().unwrap().to_string();
    // content that is not the oid's is refused
    let (status, _, _) = http(
        &base,
        "PUT",
        &path_of(&upload),
        &[("Authorization", &token)],
        b"other bytes",
    );
    assert_eq!(status, 422);
    let (status, _, body) = http(&base, "PUT", &path_of(&upload), &[("Authorization", &token)], &content);
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let verify_body = serde_json::json!({ "oid": oid, "size": content.len() }).to_string();
    let (status, _, _) = http(
        &base,
        "POST",
        &path_of(&verify),
        &[("Authorization", &token)],
        verify_body.as_bytes(),
    );
    assert_eq!(status, 200);
    // there now: no actions
    let (_, _, body) = batch("art", &writer, "upload");
    assert!(json_of(&body)["objects"][0].get("actions").is_none());

    // the reader may download, a range too, and may not upload
    let (status, _, body) = batch("art", &reader, "download");
    assert_eq!(status, 200);
    let download = json_of(&body)["objects"][0]["actions"]["download"].clone();
    let (href, token) = (
        download["href"].as_str().unwrap().to_string(),
        download["header"]["Authorization"].as_str().unwrap().to_string(),
    );
    let (status, headers, body) = http(&base, "GET", &path_of(&href), &[("Authorization", &token)], b"");
    assert_eq!(status, 200);
    assert_eq!(headers.get("etag"), Some(&format!("\"lfs-{oid}\"")));
    assert!(body == content);
    let (status, _, body) = http(
        &base,
        "GET",
        &path_of(&href),
        &[("Authorization", &token), ("Range", "bytes=1000-1999")],
        b"",
    );
    assert_eq!(status, 206);
    assert_eq!(body, content[1000..2000]);
    let (status, _, _) = batch("art", &reader, "upload");
    assert_eq!(status, 403);
    // a download token does not upload, not even the writer's, who may upload (v5.0.0-9.2.2)
    let (_, _, body) = batch("art", &writer, "download");
    let writers = json_of(&body)["objects"][0]["actions"]["download"]["header"]["Authorization"].clone();
    for download_token in [token.as_str(), writers.as_str().unwrap()] {
        let (status, _, _) = http(
            &base,
            "PUT",
            &path_of(&upload),
            &[("Authorization", download_token)],
            &content,
        );
        assert_eq!(status, 403);
    }

    // another repository does not have the object until it is uploaded there; then it is stored once
    let (_, _, body) = batch("other", &writer, "download");
    assert_eq!(json_of(&body)["objects"][0]["error"]["code"], 404);
    let (status, _, _) = http(
        &base,
        "GET",
        &format!("/git/other.git/info/lfs/objects/{oid}"),
        &[("Authorization", &writer)],
        b"",
    );
    assert_eq!(status, 404);
    let (status, _, _) = http(
        &base,
        "GET",
        &path_of(&href).replace("/art.git/", "/other.git/"),
        &[("Authorization", &token)],
        b"",
    );
    assert_eq!(status, 401, "a token is for its repository");
    let (_, _, body) = batch("other", &writer, "upload");
    let upload = json_of(&body)["objects"][0]["actions"]["upload"].clone();
    let (status, _, _) = http(
        &base,
        "PUT",
        &path_of(upload["href"].as_str().unwrap()),
        &[("Authorization", upload["header"]["Authorization"].as_str().unwrap())],
        &content,
    );
    assert_eq!(status, 200);
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let blobs = fixture
            .entity
            .find("moqui.resource.ContentBlob")
            .unwrap()
            .list()
            .unwrap();
        assert_eq!(blobs.len(), 1);
        let objects = fixture
            .entity
            .find("moqui.resource.GitLfsObject")
            .unwrap()
            .list()
            .unwrap();
        assert_eq!(objects.len(), 2);
    }

    // locks
    let locks = "/git/art.git/info/lfs/locks";
    let lock_body = serde_json::json!({ "path": "images/logo.psd", "ref": { "name": "refs/heads/main" } }).to_string();
    let (status, _, body) = http(
        &base,
        "POST",
        locks,
        &[("Authorization", &writer)],
        lock_body.as_bytes(),
    );
    assert_eq!(status, 201, "{}", String::from_utf8_lossy(&body));
    let lock = json_of(&body)["lock"].clone();
    assert_eq!(lock["owner"]["name"], WRITER);
    let (status, _, _) = http(
        &base,
        "POST",
        locks,
        &[("Authorization", &writer)],
        lock_body.as_bytes(),
    );
    assert_eq!(status, 409);
    let (status, _, _) = http(
        &base,
        "POST",
        locks,
        &[("Authorization", &reader)],
        lock_body.as_bytes(),
    );
    assert_eq!(status, 403);
    let (status, _, body) = http(
        &base,
        "GET",
        &format!("{locks}?path=images/logo.psd"),
        &[("Authorization", &reader)],
        b"",
    );
    assert_eq!(status, 200);
    assert_eq!(json_of(&body)["locks"].as_array().unwrap().len(), 1);
    let (_, _, body) = http(
        &base,
        "POST",
        &format!("{locks}/verify"),
        &[("Authorization", &writer)],
        b"{}",
    );
    assert_eq!(json_of(&body)["ours"].as_array().unwrap().len(), 1);
    let id = lock["id"].as_str().unwrap();
    let (status, _, _) = http(
        &base,
        "POST",
        &format!("{locks}/{id}/unlock"),
        &[("Authorization", &writer)],
        b"{}",
    );
    assert_eq!(status, 200);
    // "locks/unlock" has the prefix and the suffix but no id between them
    let (status, _, _) = http(
        &base,
        "POST",
        &format!("{locks}/unlock"),
        &[("Authorization", &writer)],
        b"{}",
    );
    assert_eq!(status, 404);
    let (_, _, body) = http(&base, "GET", locks, &[("Authorization", &writer)], b"");
    assert!(json_of(&body)["locks"].as_array().unwrap().is_empty());

    // over SSH, git-lfs-authenticate gives the endpoint and a token
    {
        let factory = Arc::clone(fixture.context.factory());
        let context = factory.new_context();
        let _entered = context.enter();
        let (mut output, mut errors) = (Vec::new(), Vec::new());
        let status = super::serve_ssh(
            WRITER,
            "git-lfs-authenticate 'art.git' upload",
            None,
            &mut &b""[..],
            &mut output,
            &mut errors,
        );
        assert_eq!(status, 0, "{}", String::from_utf8_lossy(&errors));
        let answer = json_of(&output);
        assert_eq!(answer["href"], "https://git.example.org/git/art.git/info/lfs");
        assert!(answer["header"]["Authorization"]
            .as_str()
            .unwrap()
            .starts_with("MoquiLfs "));
        let mut errors = Vec::new();
        let status = super::serve_ssh(
            READER,
            "git-lfs-authenticate 'art.git' upload",
            None,
            &mut &b""[..],
            &mut Vec::new(),
            &mut errors,
        );
        assert_ne!(status, 0, "the reader may not push");
        let status = super::serve_ssh(
            WRITER,
            "git-lfs-transfer 'art.git' upload",
            None,
            &mut &b""[..],
            &mut Vec::new(),
            &mut Vec::new(),
        );
        assert_ne!(status, 0);
    }
}

#[test]
fn shallow_fetches_deepen_and_unshallow() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("shallow");
    let id = "shallow";
    define(&fixture, id, "local");
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let url = url_with(&base, WRITER, id);
    let source = fixture.dir.join("source");
    git_ok(&fixture.dir, &home, &["clone", &url, &source.to_string_lossy()]);
    for round in 0..6 {
        write_file(&source, "file.txt", &format!("version {round}\n"));
        git_ok(&source, &home, &["add", "."]);
        git_ok(&source, &home, &["commit", "-m", &format!("Version {round}")]);
    }
    git_ok(&source, &home, &["push", "origin", "main"]);
    for version in ["0", "2"] {
        let protocol = format!("protocol.version={version}");
        let shallow = fixture.dir.join(format!("shallow-v{version}"));
        git_ok(
            &fixture.dir,
            &home,
            &[
                "-c",
                &protocol,
                "clone",
                "--depth",
                "1",
                &url,
                &shallow.to_string_lossy(),
            ],
        );
        let count = |dir: &Path| git_ok(dir, &home, &["rev-list", "--count", "HEAD"]).trim().to_string();
        assert_eq!(count(&shallow), "1");
        let out = git_ok(&shallow, &home, &["-c", &protocol, "fetch", "--deepen", "2", "origin"]);
        assert_eq!(count(&shallow), "3", "{out}");
        git_ok(&shallow, &home, &["-c", &protocol, "fetch", "--unshallow", "origin"]);
        assert_eq!(count(&shallow), "6");
        assert!(!shallow.join(".git/shallow").exists());
        let fsck = git_ok(&shallow, &home, &["fsck", "--strict"]);
        assert!(!fsck.contains("error"), "{fsck}");
    }
}

#[test]
fn stateful_conversations_over_a_daemon_connection() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("daemon");
    let id = "daemon";
    define(&fixture, id, "local");
    let base = daemon(fixture.context.factory(), WRITER);
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let url = format!("{base}/{id}.git");
    let work = fixture.dir.join("work");
    git_ok(&fixture.dir, &home, &["clone", &url, &work.to_string_lossy()]);
    write_file(&work, "a.txt", "a\n");
    git_ok(&work, &home, &["add", "."]);
    git_ok(&work, &home, &["commit", "-m", "A"]);
    git_ok(&work, &home, &["push", "origin", "main"]);
    for version in ["0", "2"] {
        let copy = fixture.dir.join(format!("copy-v{version}"));
        git_ok(
            &fixture.dir,
            &home,
            &[
                "-c",
                &format!("protocol.version={version}"),
                "clone",
                &url,
                &copy.to_string_lossy(),
            ],
        );
        assert_eq!(std::fs::read_to_string(copy.join("a.txt")).unwrap(), "a\n");
    }
}

#[test]
fn credentials_and_rights_are_checked() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("rights");
    define(&fixture, "guarded", "db");
    define(&fixture, "mirror", "remote");
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let work = fixture.dir.join("work");
    git_ok(
        &fixture.dir,
        &home,
        &["clone", &url_with(&base, WRITER, "guarded"), &work.to_string_lossy()],
    );
    write_file(&work, "a.txt", "a\n");
    git_ok(&work, &home, &["add", "."]);
    git_ok(&work, &home, &["commit", "-m", "A"]);
    git_ok(&work, &home, &["push", "origin", "main"]);
    let pushed = git_ok(&work, &home, &["rev-parse", "HEAD"]).trim().to_string();

    // the reader may clone and push no branch (a push for review is review_tests')
    let read = fixture.dir.join("read");
    git_ok(
        &fixture.dir,
        &home,
        &["clone", &url_with(&base, READER, "guarded"), &read.to_string_lossy()],
    );
    write_file(&read, "b.txt", "b\n");
    git_ok(&read, &home, &["add", "."]);
    git_ok(&read, &home, &["commit", "-m", "B"]);
    let (ok, out) = git_in(&read, &home, &["push", "origin", "main"]);
    assert!(!ok && out.contains("permission denied: update"), "{out}");
    assert_eq!(
        head_of(&fixture, "guarded", "refs/heads/main").as_deref(),
        Some(pushed.as_str())
    );

    // a wrong password, no credentials, an unknown repository, a mirror
    let wrong = base.replacen("http://", &format!("http://{WRITER}:wrong@"), 1) + "/git/guarded.git";
    let (ok, out) = git_in(&fixture.dir, &home, &["ls-remote", &wrong]);
    assert!(
        !ok && (out.contains("401") || out.contains("Authentication failed")),
        "{out}"
    );
    // no user may view it, so git is asked for a login it does not have
    let (ok, out) = git_in(&fixture.dir, &home, &["ls-remote", &format!("{base}/git/guarded.git")]);
    assert!(!ok, "{out}");
    let (ok, out) = git_in(&fixture.dir, &home, &["ls-remote", &url_with(&base, WRITER, "nosuch")]);
    assert!(!ok && out.contains("not found"), "{out}");
    let (ok, out) = git_in(&work, &home, &["push", &url_with(&base, WRITER, "mirror"), "main"]);
    assert!(!ok, "{out}");

    // over a transport that takes no credentials nothing asks for them (SEC-GIT-09): a 403 that says to use HTTPS,
    // with no challenge, for git and LFS alike; credentials sent anyway are refused unread
    let insecure = [("X-Test-Insecure", "1")];
    let refs = |headers: &[(&str, &str)]| {
        http(
            &base,
            "GET",
            "/git/guarded.git/info/refs?service=git-upload-pack",
            headers,
            b"",
        )
    };
    let (status, headers, body) = refs(&insecure);
    assert_eq!(status, 403, "{}", String::from_utf8_lossy(&body));
    assert!(!headers.contains_key("www-authenticate"), "{headers:?}");
    assert!(String::from_utf8_lossy(&body).contains("HTTPS"));
    let (status, headers, _) = http(
        &base,
        "POST",
        "/git/guarded.git/info/lfs/objects/batch",
        &insecure,
        b"{}",
    );
    assert_eq!(status, 403);
    let challenged = headers.contains_key("www-authenticate") || headers.contains_key("lfs-authenticate");
    assert!(!challenged, "{headers:?}");
    let basic = format!(
        "Basic {}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!("{WRITER}:wrong"))
    );
    let (status, _, body) = refs(&[("X-Test-Insecure", "1"), ("Authorization", &basic)]);
    assert_eq!(status, 403);
    assert!(String::from_utf8_lossy(&body).contains("plain HTTP"));
    // the same request over a secure transport is asked to log in
    let (status, headers, _) = refs(&[]);
    assert_eq!(status, 401);
    assert!(headers.contains_key("www-authenticate"));

    // an access token (a UserLoginKey) as the password
    let token = {
        let _entered = fixture.context.enter();
        moqui_core::user::internal_login_user(WRITER).unwrap();
        let key = moqui_core::user::get_login_key(Some(1.0)).unwrap();
        moqui_core::user::logout().unwrap();
        key
    };
    let with_token = base.replacen("http://", &format!("http://{WRITER}:{token}@"), 1) + "/git/guarded.git";
    let out = git_ok(&fixture.dir, &home, &["ls-remote", &with_token]);
    assert!(out.contains("refs/heads/main"), "{out}");
}

/// A drive's members reach the repository the drive holds by the drive's own rule, without any AT_GIT_REPOSITORY
/// authorization: a viewer fetches and may not push, an editor pushes, a stranger finds nothing, and an app password
/// stands for the account password.
#[test]
fn a_drive_repository_takes_the_drive_members() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture_in("drive-members", moqui_core::context::framework_dir());
    define(&fixture, "DRIVE_D1", "db");
    let app_password = {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        for name in ["drive.owner", "drive.viewer", "drive.editor", "drive.stranger"] {
            user(&fixture.entity, name);
        }
        // of the organization: the drive of an account in no group, one from outside, takes nothing new from another
        for name in ["drive.owner", "drive.viewer", "drive.editor"] {
            create(
                &fixture.entity,
                "moqui.security.UserGroupMember",
                &[("userGroupId", "STAFF"), ("userId", name), ("fromDate", "0")],
            );
        }
        create(
            &fixture.entity,
            "moqui.resource.ResourceDrive",
            &[
                ("driveId", "D1"),
                ("driveName", "Specs"),
                ("driveKindEnumId", "RdkShared"),
                ("rootLocation", "git://DRIVE_D1/"),
                ("repositoryId", "DRIVE_D1"),
                ("ownerUserId", "drive.owner"),
            ],
        );
        for (id, member, permission) in [("M1", "drive.viewer", "RdpView"), ("M2", "drive.editor", "RdpEdit")] {
            let mut row = EntityValue::make(&fixture.entity, "moqui.resource.ResourceDriveMember").unwrap();
            for (field, value) in [
                ("resourceDriveMemberId", id),
                ("driveId", "D1"),
                ("userId", member),
                ("permissionEnumId", permission),
            ] {
                row.set(field, Value::string(value));
            }
            row.set(
                "fromDate",
                moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
            );
            row.create(&fixture.entity).unwrap();
        }
        moqui_core::user::internal_login_user("drive.viewer").unwrap();
        let out = moqui_core::service::sync(
            "org.moqui.impl.UserServices.create#UserAppPassword",
            &[
                ("name".to_string(), Value::string("CI")),
                ("scope".to_string(), Value::string("git")),
            ]
            .into_iter()
            .collect(),
        )
        .unwrap();
        moqui_core::user::logout().unwrap();
        moqui_lib::object::to_plain_string(out.get("password").unwrap())
    };
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let work = fixture.dir.join("work");
    git_ok(
        &fixture.dir,
        &home,
        &[
            "clone",
            &url_with(&base, "drive.editor", "DRIVE_D1"),
            &work.to_string_lossy(),
        ],
    );
    write_file(&work, "spec.md", "the spec\n");
    git_ok(&work, &home, &["add", "."]);
    git_ok(&work, &home, &["commit", "-m", "Spec"]);
    git_ok(&work, &home, &["push", "origin", "main"]);
    assert!(head_of(&fixture, "DRIVE_D1", "refs/heads/main").is_some());

    let read = fixture.dir.join("read");
    git_ok(
        &fixture.dir,
        &home,
        &[
            "clone",
            &url_with(&base, "drive.viewer", "DRIVE_D1"),
            &read.to_string_lossy(),
        ],
    );
    assert!(read.join("spec.md").exists());
    write_file(&read, "more.md", "more\n");
    git_ok(&read, &home, &["add", "."]);
    git_ok(&read, &home, &["commit", "-m", "More"]);
    let (ok, out) = git_in(&read, &home, &["push", "origin", "main"]);
    assert!(!ok && out.contains("403"), "a viewer may not push: {out}");

    let (ok, out) = git_in(
        &fixture.dir,
        &home,
        &["ls-remote", &url_with(&base, "drive.stranger", "DRIVE_D1")],
    );
    assert!(!ok && out.contains("not found"), "{out}");

    let with_app_password =
        base.replacen("http://", &format!("http://drive.viewer:{app_password}@"), 1) + "/git/DRIVE_D1.git";
    let out = git_ok(&fixture.dir, &home, &["ls-remote", &with_app_password]);
    assert!(out.contains("refs/heads/main"), "{out}");

    // the drive's answer kept in the context is the user's: after another user logs in to the same context, a check
    // is theirs, and as_user's (a context of its own) too
    let _entered = fixture.context.enter();
    moqui_core::user::internal_login_user("drive.editor").unwrap();
    assert!(super::permitted("DRIVE_D1", "update"));
    moqui_core::user::internal_login_user("drive.stranger").unwrap();
    assert!(
        !super::permitted("DRIVE_D1", "view"),
        "the editor's answer is not the stranger's"
    );
    let as_other =
        |user: &str, action: &str| moqui_core::user::as_user(user, || super::permitted("DRIVE_D1", action)).unwrap();
    assert!(as_other("drive.editor", "update") && !as_other("drive.viewer", "update"));
    moqui_core::user::internal_login_user("drive.viewer").unwrap();
    assert!(super::permitted("DRIVE_D1", "view") && !super::permitted("DRIVE_D1", "update"));
    moqui_core::user::logout().unwrap();
}

// ---- packs without the command line ----

fn commit_files(store: &MemoryStore, files: &[(&str, &str)], message: &str) -> gix::ObjectId {
    let edits: Vec<Edit> = files
        .iter()
        .map(|(path, text)| {
            let blob = store.write(Kind::Blob, text.as_bytes()).unwrap();
            Edit::Put(
                path.split('/').map(str::to_string).collect(),
                gix::objs::tree::EntryKind::Blob,
                blob,
            )
        })
        .collect();
    let author = Author {
        name: "Test".into(),
        email: "test@example.com".into(),
        user_id: None,
        seconds: None,
    };
    ops::commit(store, "main", &author, |_| Ok(Some((edits.clone(), message.into()))))
        .unwrap()
        .unwrap()
}

#[test]
fn a_planned_pack_holds_what_the_client_lacks() {
    let store = MemoryStore::default();
    let first = commit_files(&store, &[("a.txt", "a\n"), ("dir/b.txt", "b\n")], "one");
    let second = commit_files(&store, &[("a.txt", "a2\n")], "two");
    let all = plan::plan(&store, &[second], &[], &[], &Default::default(), &[]).unwrap();
    // two commits, the trees (root twice, dir once) and three blobs
    assert_eq!(all.commits, 2);
    assert_eq!(all.objects.len(), 2 + 3 + 3);
    let delta = plan::plan(&store, &[second], &[first], &[], &Default::default(), &[]).unwrap();
    // the new commit, its root tree and the new blob: dir/ and b.txt are under the client's tree
    assert_eq!(delta.commits, 1);
    assert_eq!(delta.objects.len(), 3);
    let mut pack = Vec::new();
    let deltas = pack_out::Deltas { ofs: true, thin: None };
    pack_out::write_pack(&store, &all.objects, deltas, None, &mut pack).unwrap();
    let read = pack_out::read_back(&pack);
    assert_eq!(read.len(), all.objects.len());
    for (id, kind) in read {
        assert_eq!(store.find(&id).unwrap().map(|(found, _)| found), Some(kind));
    }
}

/// A commit of `branch` with one file of `text`.
pub(crate) fn commit_on(store: &MemoryStore, branch: &str, text: &str) -> gix::ObjectId {
    let blob = store.write(Kind::Blob, text.as_bytes()).unwrap();
    let edits = vec![Edit::Put(vec!["f.txt".into()], gix::objs::tree::EntryKind::Blob, blob)];
    let author = Author {
        name: "Test".into(),
        email: "test@example.com".into(),
        user_id: None,
        seconds: None,
    };
    ops::commit(store, branch, &author, |_| Ok(Some((edits.clone(), text.into()))))
        .unwrap()
        .unwrap()
}

/// The number of objects of the pack in a fetch answer (its header's count), 0 when it has none.
fn pack_count(answer: &[u8]) -> u32 {
    answer
        .windows(4)
        .position(|window| window == b"PACK")
        .map_or(0, |at| u32::from_be_bytes(answer[at + 8..at + 12].try_into().unwrap()))
}

/// SEC-GIT-82: a fetch's `shallow` line naming a commit the readers may not read (here one of a branch that is not
/// advertised, as another fork's or a hidden merge request's is) is dropped, as one the store lacks is: with `deepen`
/// of all of history it is not unshallowed, its parents are not sent, and the answer does not say the store holds it.
/// A shallow commit the readers do read is unshallowed as before.
#[test]
fn a_fetch_unshallows_only_commits_its_readers_read() {
    let store = MemoryStore::default();
    let visible = commit_on(&store, "main", "visible one\n");
    let tip = commit_on(&store, "main", "visible two\n");
    commit_on(&store, "hidden", "hidden parent\n");
    let hidden = commit_on(&store, "hidden", "hidden tip\n");
    let advertised = super::Advertised {
        head: Some(tip),
        branch_ref: "refs/heads/main".into(),
        refs: vec![super::AdvertisedRef {
            name: "refs/heads/main".into(),
            id: tip,
            peeled: None,
        }],
        review: Vec::new(),
        shallow: Vec::new(),
    };
    let readable: HashSet<gix::ObjectId> = [visible, tip].into_iter().collect();
    let wanted = |ids: &[gix::ObjectId]| -> Result<HashSet<gix::ObjectId>, moqui_core::context::Error> {
        Ok(ids.iter().filter(|id| readable.contains(*id)).copied().collect())
    };
    let fetch = |shallow: &gix::ObjectId| -> Vec<u8> {
        let mut request = Vec::new();
        super::pktline::text(&mut request, "command=fetch").unwrap();
        super::pktline::delim(&mut request).unwrap();
        super::pktline::text(&mut request, &format!("want {tip}")).unwrap();
        super::pktline::text(&mut request, &format!("shallow {shallow}")).unwrap();
        super::pktline::text(&mut request, &format!("have {shallow}")).unwrap();
        super::pktline::text(&mut request, &format!("deepen {}", plan::INFINITE_DEPTH)).unwrap();
        super::pktline::text(&mut request, "no-progress").unwrap();
        super::pktline::text(&mut request, "done").unwrap();
        super::pktline::flush(&mut request).unwrap();
        let mut answer = Vec::new();
        super::upload::serve_v2(
            &store,
            &advertised,
            &wanted,
            &mut &request[..],
            &mut answer,
            true,
            Some(1),
        )
        .unwrap();
        answer
    };
    // the hidden tip, which the client says it has: not unshallowed, and its parent's commit, tree and blob are not
    // sent; the pack is the two visible commits, their trees and blobs
    let answer = fetch(&hidden);
    let text = String::from_utf8_lossy(&answer);
    assert!(!text.contains(&format!("unshallow {hidden}")), "{text}");
    assert_eq!(pack_count(&answer), 6, "{text}");
    // the client's own shallow commit of the branch it reads is unshallowed: the commit below it is sent
    let answer = fetch(&tip);
    let text = String::from_utf8_lossy(&answer);
    assert!(text.contains(&format!("unshallow {tip}")), "{text}");
    assert_eq!(pack_count(&answer), 3, "{text}");
}

/// A store that counts the objects read from it.
#[derive(Debug, Default)]
pub(crate) struct CountedStore {
    pub(crate) inner: MemoryStore,
    pub(crate) reads: std::sync::atomic::AtomicUsize,
}

impl GitStore for CountedStore {
    fn find(&self, id: &gix::ObjectId) -> Result<Option<(Kind, Vec<u8>)>, moqui_core::context::Error> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.inner.find(id)
    }
    fn find_prefix(&self, prefix: &str, limit: usize) -> Result<Vec<gix::ObjectId>, moqui_core::context::Error> {
        self.inner.find_prefix(prefix, limit)
    }
    fn write(&self, kind: Kind, data: &[u8]) -> Result<gix::ObjectId, moqui_core::context::Error> {
        self.inner.write(kind, data)
    }
    fn read_ref(&self, name: &str) -> Result<Option<gix::ObjectId>, moqui_core::context::Error> {
        self.inner.read_ref(name)
    }
    fn list_refs(&self, prefix: &str) -> Result<Vec<(String, gix::ObjectId)>, moqui_core::context::Error> {
        self.inner.list_refs(prefix)
    }
    fn update_refs(
        &self,
        edits: &[crate::store::RefEdit],
        atomic: bool,
    ) -> Result<Vec<crate::store::RefOutcome>, moqui_core::context::Error> {
        self.inner.update_refs(edits, atomic)
    }
}

/// SEC-GIT-83: a v0 negotiation with one old common commit that the want does not reach, the want named many times,
/// and many haves that are not common walks the want's history once, not once a have: the answer for the same common
/// commits is kept, and the wants are taken once each. The pack is still sent.
#[test]
fn a_v0_negotiation_walks_history_once_for_haves_that_add_nothing() {
    let store = CountedStore::default();
    // the old branch's commit first, so it is the oldest common one and the walk from the want goes back to it
    let old = commit_on(&store.inner, "old", "an unmerged branch\n");
    let mut tip = commit_on(&store.inner, "main", "main 0\n");
    for at in 1..60 {
        tip = commit_on(&store.inner, "main", &format!("main {at}\n"));
    }
    let advertised = super::Advertised {
        head: Some(tip),
        branch_ref: "refs/heads/main".into(),
        refs: ["main", "old"]
            .into_iter()
            .map(|name| super::AdvertisedRef {
                name: format!("refs/heads/{name}"),
                id: if name == "main" { tip } else { old },
                peeled: None,
            })
            .collect(),
        review: Vec::new(),
        shallow: Vec::new(),
    };
    let wanted = |ids: &[gix::ObjectId]| -> Result<HashSet<gix::ObjectId>, moqui_core::context::Error> {
        Ok(ids.iter().copied().collect())
    };
    let haves = 2_000;
    let mut request = Vec::new();
    super::pktline::text(&mut request, &format!("want {tip} multi_ack_detailed no-progress")).unwrap();
    for _ in 0..50 {
        super::pktline::text(&mut request, &format!("want {tip}")).unwrap();
    }
    super::pktline::flush(&mut request).unwrap();
    super::pktline::text(&mut request, &format!("have {old}")).unwrap();
    for at in 0..haves {
        super::pktline::text(&mut request, &format!("have {at:040x}")).unwrap();
    }
    super::pktline::text(&mut request, "done").unwrap();
    let mut answer = Vec::new();
    super::upload::upload_v0(
        &store,
        &advertised,
        &wanted,
        &mut &request[..],
        &mut answer,
        true,
        Some(1),
    )
    .unwrap();
    assert!(pack_count(&answer) > 0, "{}", String::from_utf8_lossy(&answer));
    // each have is looked up once, the history of 60 commits walked once, and the pack read; once a have, the walk
    // would read 60 commits for each of the 2,000
    let reads = store.reads.load(std::sync::atomic::Ordering::Relaxed);
    assert!(reads < haves + 1_000, "{reads} objects read");
}

#[test]
fn ssh_commands_name_a_service_and_a_repository() {
    use super::parse_ssh_command;
    assert_eq!(
        parse_ssh_command("git-upload-pack '/code.git'"),
        Some((GitService::UploadPack, "code".to_string()))
    );
    assert_eq!(
        parse_ssh_command("git receive-pack 'git/code'"),
        Some((GitService::ReceivePack, "code".to_string()))
    );
    assert_eq!(
        parse_ssh_command("git-upload-pack code.git"),
        Some((GitService::UploadPack, "code".to_string()))
    );
    assert_eq!(
        parse_ssh_command("git-upload-pack '/moqui/mr-moqui.git'"),
        Some((GitService::UploadPack, "moqui/mr-moqui".to_string()))
    );
    assert_eq!(parse_ssh_command("git-upload-pack '--upload-pack=x/code.git'"), None);
    assert_eq!(parse_ssh_command("git-upload-archive '/code.git'"), None);
    assert_eq!(parse_ssh_command("git-upload-pack '../etc/passwd'"), None);
    assert_eq!(parse_ssh_command("git-upload-packx 'code'"), None);
}

// ---- gitECA rules on pushes ----

const RULES: &str = r#"<gitecas>
    <giteca rule-name="NoWip" event="pre-receive">
        <condition><expression>newCommits.some(c => c.summary.startsWith('WIP'))</expression></condition>
        <actions><message error="true">WIP commits are not accepted</message></actions>
    </giteca>
    <giteca rule-name="Hello" event="pre-receive"><actions><message>Hello from moqui</message></actions></giteca>
    <giteca rule-name="ProtectMain" event="pre-ref-update" ref-pattern="refs/heads/main">
        <condition><expression>changeType == 'force'</expression></condition>
        <actions><message error="true">main cannot be forced</message></actions>
    </giteca>
    <giteca rule-name="RecordCommits" event="commit">
        <actions>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="row"
                map="{testId: 'C' + commit.shortId, testMedium: commit.summary, value: refName, testLong: (commit.trailers.Task || []).join(',')}"/>
            <entity-create value-field="row"/>
        </actions>
    </giteca>
    <giteca rule-name="RecordTags" event="tag">
        <actions>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="row"
                map="{testId: 'T' + tag.tagName, testMedium: tag.message ?? '', value: tag.annotated ? 'annotated' : 'light'}"/>
            <entity-create value-field="row"/>
        </actions>
    </giteca>
    <giteca rule-name="RecordMain" event="ref-update" default-branch-only="true">
        <actions>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="row"
                map="{testId: 'R' + updateId, testMedium: changeType, testNumberInteger: newCommitIds.length}"/>
            <entity-create value-field="row"/>
        </actions>
    </giteca>
    <giteca rule-name="FailsOnPurpose" event="post-receive" priority="9">
        <actions><message error="true">post rule failed on purpose</message></actions>
    </giteca>
</gitecas>"#;

/// Wait until no update of the fixture is still to run. An update still pending after a while is run here, as the job
/// that runs pending updates would (the git pool may have refused its run); the panic names each update still busy.
pub(crate) fn settled(fixture: &Fixture) -> Vec<EntityValue> {
    let started = std::time::Instant::now();
    let mut ran_pending = false;
    loop {
        let rows = {
            let _entered = fixture.context.enter();
            let _authz = fixture.context.disable_authz();
            fixture
                .entity
                .find(crate::events::GIT_UPDATE)
                .unwrap()
                .order_by("updateId", false)
                .list()
                .unwrap()
        };
        let busy: Vec<String> = rows
            .iter()
            .filter_map(|row| {
                let status = row.get("ecaStatus").and_then(Value::as_str)?;
                matches!(status, "recording" | "pending" | "running").then(|| {
                    let field = |name: &str| {
                        row.get(name)
                            .map(moqui_lib::object::to_plain_string)
                            .unwrap_or_default()
                    };
                    format!(
                        "{} of {} ({status} since {})",
                        field("updateId"),
                        field("repositoryId"),
                        field("updateDate")
                    )
                })
            })
            .collect();
        if busy.is_empty() {
            return rows.iter().cloned().collect();
        }
        let elapsed = started.elapsed().as_secs();
        if elapsed >= 10 && !ran_pending && busy.iter().any(|row| row.contains("(pending since")) {
            ran_pending = true;
            eprintln!("git updates still pending after {elapsed}s, running them here: {busy:?}");
            let _entered = fixture.context.enter();
            let _authz = fixture.context.disable_authz();
            if let Err(err) = crate::provider(fixture.context.factory()).unwrap().process_pending() {
                eprintln!("running the pending git updates failed: {err}");
            }
        }
        assert!(elapsed < 30, "git updates did not settle, still busy: {busy:?}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

pub(crate) fn test_rows(fixture: &Fixture) -> HashMap<String, EntityValue> {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    fixture
        .entity
        .find("moqui.test.TestEntity")
        .unwrap()
        .list()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.get("testId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                row.clone(),
            )
        })
        .collect()
}

#[test]
fn git_eca_rules_check_pushes_and_see_their_commits_and_tags() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("eca");
    moqui_core::service::git_eca::install(fixture.context.factory(), RULES);
    define(&fixture, "eca", "db");
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let url = url_with(&base, WRITER, "eca");
    let work = fixture.dir.join("work");
    git_ok(&fixture.dir, &home, &["clone", &url, &work.to_string_lossy()]);

    // a pre-receive rule refuses a WIP commit; every rule's messages show
    write_file(&work, "a.txt", "a\n");
    git_ok(&work, &home, &["add", "."]);
    git_ok(&work, &home, &["commit", "-m", "WIP first try"]);
    let (ok, out) = git_in(&work, &home, &["push", "origin", "main"]);
    assert!(
        !ok && out.contains("WIP commits are not accepted") && out.contains("Hello from moqui"),
        "{out}"
    );
    assert_eq!(head_of(&fixture, "eca", "refs/heads/main"), None);

    // accepted: the commit rule sees each commit, its ref and its trailers
    git_ok(
        &work,
        &home,
        &["commit", "--amend", "-m", "First commit\n\nTask: ECA-100001"],
    );
    write_file(&work, "b.txt", "b\n");
    git_ok(&work, &home, &["add", "."]);
    git_ok(&work, &home, &["commit", "-m", "Second commit"]);
    let out = git_ok(&work, &home, &["push", "origin", "main"]);
    assert!(out.contains("Hello from moqui"), "{out}");
    git_ok(&work, &home, &["tag", "-a", "v1", "-m", "Version one"]);
    git_ok(&work, &home, &["tag", "light"]);
    git_ok(&work, &home, &["push", "origin", "--tags"]);
    let updates = settled(&fixture);
    let rows = test_rows(&fixture);
    let first = git_ok(&work, &home, &["rev-parse", "HEAD~1"]);
    let first = rows
        .get(&format!("C{}", &first.trim()[..10]))
        .expect("the first commit's row");
    assert_eq!(first.get("testMedium").and_then(Value::as_str), Some("First commit"));
    assert_eq!(first.get("value").and_then(Value::as_str), Some("refs/heads/main"));
    assert_eq!(first.get("testLong").and_then(Value::as_str), Some("ECA-100001"));
    assert_eq!(
        rows.keys().filter(|id| id.starts_with('C')).count(),
        2,
        "{:?}",
        rows.keys()
    );
    assert_eq!(rows["Tv1"].get("value").and_then(Value::as_str), Some("annotated"));
    assert_eq!(
        rows["Tv1"].get("testMedium").and_then(Value::as_str),
        Some("Version one")
    );
    assert_eq!(rows["Tlight"].get("value").and_then(Value::as_str), Some("light"));

    // the push log: the refused push, the branch push and the tag push; the failing rule is recorded and the others ran
    let field = |row: &EntityValue, name: &str| row.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
    let statuses: Vec<String> = updates.iter().map(|row| field(row, "ecaStatus")).collect();
    assert_eq!(statuses, ["none", "failed", "failed"], "{updates:?}");
    assert!(field(&updates[1], "lastError").contains("post rule failed on purpose"));
    // the run of its rules counted as an attempt (M7's attemptCount); none for a push that changed nothing
    let attempts = |row: &EntityValue| {
        row.get("attemptCount")
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    assert_eq!(
        (attempts(&updates[0]), attempts(&updates[1])),
        (String::new(), "1".to_string()),
        "{updates:?}"
    );
    let main = rows
        .get(&format!("R{}", field(&updates[1], "updateId")))
        .expect("the ref-update row of main");
    assert_eq!(main.get("testMedium").and_then(Value::as_str), Some("create"));
    assert_eq!(
        moqui_lib::object::to_plain_string(main.get("testNumberInteger").unwrap_or(&Value::Null)),
        "2"
    );

    // the push log gives back each event's contexts as the rules had them (the Dev AIDE's Try the condition against a
    // push, events::context)
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let provider = crate::provider(fixture.context.factory()).unwrap();
        let contexts = |update: &EntityValue, event: &str| {
            provider
                .event_contexts("eca", &field(update, "updateId"), event, 50)
                .unwrap()
                .contexts
        };
        let at = |context: &crate::events::context::EventContext, name: &str| {
            context
                .fields
                .get(name)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        };
        let commits = contexts(&updates[1], "commit");
        let summaries: Vec<String> = commits
            .iter()
            .map(|context| match context.fields.get("commit") {
                Some(Value::Map(commit)) => commit
                    .get("summary")
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(summaries, ["First commit", "Second commit"]);
        assert_eq!(at(&commits[0], "refName"), "refs/heads/main");
        assert_eq!(at(&commits[0], "updateId"), field(&updates[1], "updateId"));
        let refs = contexts(&updates[1], "ref-update");
        assert_eq!(refs.len(), 1);
        assert_eq!(
            (at(&refs[0], "changeType"), at(&refs[0], "isDefaultBranch")),
            ("create".into(), "true".into())
        );
        let tags: Vec<String> = contexts(&updates[2], "tag")
            .iter()
            .map(|context| context.label.clone())
            .collect();
        assert_eq!(tags, ["refs/tags/light", "refs/tags/v1"]);
        assert_eq!(contexts(&updates[2], "post-receive").len(), 1);
        // the refused push: its pre events with every ref it asked for, its objects gone, so no commits and said so
        let refused = contexts(&updates[0], "pre-receive");
        assert_eq!(refused.len(), 1);
        assert_eq!(at(&refused[0], "newCommitsTruncated"), "true");
        assert_eq!(contexts(&updates[0], "pre-ref-update")[0].label, "refs/heads/main");
        assert!(provider
            .event_contexts("eca", &field(&updates[0], "updateId"), "nothing", 50)
            .is_err());
        assert!(provider
            .event_contexts("other", &field(&updates[0], "updateId"), "commit", 50)
            .is_err());
    }

    // a pre-ref-update rule protects main from a force push
    git_ok(&work, &home, &["commit", "--amend", "-m", "Second commit, rewritten"]);
    let (ok, out) = git_in(&work, &home, &["push", "--force", "origin", "main"]);
    assert!(!ok && out.contains("main cannot be forced"), "{out}");
}

/// SEC-GIT-94: the events of an update run as its pusher in a context of their own, and the caller is the caller after;
/// a pusher who may not sign in (a disabled account) has them run with no user, never as the caller.
#[test]
fn an_updates_events_run_as_its_pusher_or_no_one_never_as_the_caller() {
    let fixture = fixture("eca-pusher");
    moqui_core::service::git_eca::install(
        fixture.context.factory(),
        r#"<gitecas>
            <giteca rule-name="Who" event="post-receive"><actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="row"
                    map="{testId: 'U' + updateId + '-' + (ec.user.userId || 'none')}"/>
                <entity-create value-field="row"/></actions></giteca>
        </gitecas>"#,
    );
    define(&fixture, "pushed", "db");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        user(&fixture.entity, "git.disabled");
        let mut account = fixture
            .entity
            .find("moqui.security.UserAccount")
            .unwrap()
            .eq("userId", Value::string("git.disabled"))
            .one()
            .unwrap()
            .unwrap();
        account.set("disabled", Value::string("Y"));
        account.update(&fixture.entity).unwrap();
        // and one whose account is gone (a deleted user): no user, never the caller
        for (id, pusher) in [
            ("BY_READER", READER),
            ("BY_DISABLED", "git.disabled"),
            ("BY_GONE", "git.no.such.user"),
        ] {
            let mut update = EntityValue::make(&fixture.entity, crate::events::GIT_UPDATE).unwrap();
            for (name, value) in [
                ("updateId", id),
                ("repositoryId", "pushed"),
                ("source", "push"),
                ("ecaStatus", "pending"),
                ("userId", pusher),
            ] {
                update.set(name, Value::string(value));
            }
            update.create(&fixture.entity).unwrap();
        }
    }
    let _entered = fixture.context.enter();
    moqui_core::user::internal_login_user(WRITER).unwrap();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    for id in ["BY_READER", "BY_DISABLED", "BY_GONE"] {
        provider.process_update(id).unwrap();
        assert_eq!(
            moqui_core::user::current_user_id().unwrap().as_deref(),
            Some(WRITER),
            "the caller after {id}"
        );
    }
    drop(_entered);
    let rows = test_rows(&fixture);
    assert!(rows.contains_key(&format!("UBY_READER-{READER}")), "{:?}", rows.keys());
    assert!(rows.contains_key("UBY_DISABLED-none"), "{:?}", rows.keys());
    assert!(rows.contains_key("UBY_GONE-none"), "{:?}", rows.keys());
    assert!(
        !rows.keys().any(|key| key.ends_with(&format!("-{WRITER}"))),
        "{:?}",
        rows.keys()
    );
}

/// The events of a push by a narrow credential (an app password, an access token) run with what that credential may; those
/// of a whole sign-in's with all its user may.
#[test]
fn a_pushs_events_have_the_scope_of_its_credential() {
    let fixture = fixture("eca-scope");
    moqui_core::service::git_eca::install(
        fixture.context.factory(),
        r#"<gitecas>
            <giteca rule-name="May" event="post-receive"><actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="row"
                    map="{testId: updateId + '-' + ec.user.hasPermission('CONF_EDIT')}"/>
                <entity-create value-field="row"/></actions></giteca>
        </gitecas>"#,
    );
    define(&fixture, "scoped", "db");
    let _entered = fixture.context.enter();
    {
        let _authz = fixture.context.disable_authz();
        for (entity, fields) in [
            ("moqui.security.UserGroup", vec![("userGroupId", "GIT_CONF")]),
            (
                "moqui.security.UserGroupMember",
                vec![("userGroupId", "GIT_CONF"), ("userId", WRITER)],
            ),
            (
                "moqui.security.UserGroupPermission",
                vec![("userGroupId", "GIT_CONF"), ("userPermissionId", "CONF_EDIT")],
            ),
            (
                crate::events::GIT_UPDATE,
                vec![
                    ("updateId", "WHOLE"),
                    ("repositoryId", "scoped"),
                    ("source", "push"),
                    ("ecaStatus", "pending"),
                    ("userId", WRITER),
                ],
            ),
            (
                crate::events::GIT_UPDATE,
                vec![
                    ("updateId", "NARROW"),
                    ("repositoryId", "scoped"),
                    ("source", "push"),
                    ("ecaStatus", "pending"),
                    ("userId", WRITER),
                    ("narrowScope", "git"),
                ],
            ),
        ] {
            let mut row = EntityValue::make(&fixture.entity, entity).unwrap();
            for (name, value) in fields {
                row.set(name, Value::string(value));
            }
            if entity.ends_with("Member") || entity.ends_with("Permission") {
                row.set("fromDate", Value::I64(0));
            }
            row.create(&fixture.entity).unwrap();
        }
    }
    moqui_core::user::internal_login_user(WRITER).unwrap();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    for id in ["WHOLE", "NARROW"] {
        provider.process_update(id).unwrap();
    }
    assert_eq!(moqui_core::user::withhold::floor_scope(), None, "the caller is whole");
    drop(_entered);
    let rows = test_rows(&fixture);
    assert!(
        rows.contains_key("WHOLE-true") && rows.contains_key("NARROW-false"),
        "{:?}",
        rows.keys()
    );
}

#[test]
fn a_tag_that_cannot_be_read_fails_alone_and_the_other_events_run() {
    let fixture = fixture("eca-tolerant");
    moqui_core::service::git_eca::install(
        fixture.context.factory(),
        r#"<gitecas>
            <giteca rule-name="Tags" event="tag"><actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="row" map="{testId: 'T' + tag.tagName}"/>
                <entity-create value-field="row"/></actions></giteca>
            <giteca rule-name="Refs" event="ref-update" run-on-error="true"><actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="row" map="{testId: 'R' + shortName}"/>
                <entity-create value-field="row"/></actions></giteca>
            <giteca rule-name="After" event="post-receive" run-on-error="true"><actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="row" map="{testId: 'P' + updateId}"/>
                <entity-create value-field="row"/></actions></giteca>
        </gitecas>"#,
    );
    define(&fixture, "tolerant", "db");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let repo = provider.repo("tolerant").unwrap();
    let tree = repo.store.write(Kind::Tree, b"").unwrap();
    let commit = repo
        .store
        .write(
            Kind::Commit,
            format!("tree {tree}\nauthor A <a@example.com> 0 +0000\ncommitter A <a@example.com> 0 +0000\n\nFirst\n")
                .as_bytes(),
        )
        .unwrap();
    // a tag object that does not parse
    let bad = repo.store.write(Kind::Tag, b"not a tag at all").unwrap();
    let mut update = EntityValue::make(&fixture.entity, crate::events::GIT_UPDATE).unwrap();
    for (name, value) in [
        ("updateId", "TOLERANT"),
        ("repositoryId", "tolerant"),
        ("source", "push"),
        ("ecaStatus", "pending"),
    ] {
        update.set(name, Value::string(value));
    }
    update.create(&fixture.entity).unwrap();
    for (name, new) in [("refs/heads/main", commit), ("refs/tags/bad", bad)] {
        let mut row = EntityValue::make(&fixture.entity, crate::events::GIT_UPDATE_REF).unwrap();
        row.set("updateId", Value::string("TOLERANT"));
        row.set("refName", Value::string(name));
        row.set("newObjectId", Value::string(new.to_string()));
        row.set("changeType", Value::string("create"));
        row.set("result", Value::string("ok"));
        row.create(&fixture.entity).unwrap();
    }
    assert_eq!(provider.process_update("TOLERANT").unwrap(), "failed");
    drop((_authz, _entered));
    let rows = test_rows(&fixture);
    // the tag's rule did not run; the rules that run after an error (as the framework's own: merge requests, webhooks)
    // still ran for both refs and post-receive, where the unread tag stopped them all before
    assert!(!rows.contains_key("Tbad"), "{:?}", rows.keys());
    assert!(
        rows.contains_key("Rmain") && rows.contains_key("Rbad"),
        "{:?}",
        rows.keys()
    );
    assert!(rows.contains_key("PTOLERANT"), "{:?}", rows.keys());
    let updates = settled(&fixture);
    let failed = updates
        .iter()
        .find(|row| row.get("updateId").and_then(Value::as_str) == Some("TOLERANT"))
        .unwrap();
    let error = failed.get("lastError").and_then(Value::as_str).unwrap_or_default();
    assert!(error.contains("refs/tags/bad"), "{error}");
}

#[test]
fn mirror_fetches_and_opted_in_writes_raise_events() {
    if !git_available() {
        eprintln!("skipped: a file:// fetch runs git-upload-pack, and git is not on the PATH");
        return;
    }
    // the mirrors fetch file:// URLs, which only a server that allows private networks fetches (SEC-BOS-90)
    let fixture = fixture_with(
        "sources",
        std::path::PathBuf::from("."),
        r#"<git-server webhook-private-network="true"/>"#,
    );
    moqui_core::service::git_eca::install(
        fixture.context.factory(),
        r#"<gitecas>
            <giteca rule-name="FetchedCommits" event="commit" source="fetch">
                <actions>
                    <entity-make-value entity-name="moqui.test.TestEntity" value-field="row"
                        map="{testId: 'F' + commit.shortId, testMedium: commit.summary, value: source}"/>
                    <entity-create value-field="row"/>
                </actions>
            </giteca>
            <giteca rule-name="Writes" event="commit" source="write" repository-pattern="src.*">
                <actions>
                    <entity-make-value entity-name="moqui.test.TestEntity" value-field="row"
                        map="{testId: 'W' + commit.shortId, testMedium: commit.summary, value: userId ?? ''}"/>
                    <entity-create value-field="row"/>
                </actions>
            </giteca>
        </gitecas>"#,
    );
    define(&fixture, "src", "local");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut row = EntityValue::make(&fixture.entity, crate::GIT_REPOSITORY).unwrap();
        row.set("repositoryId", Value::string("mirror"));
        row.set("repositoryKind", Value::string("remote"));
        row.set(
            "localPath",
            Value::string(fixture.dir.join("mirror.git").to_string_lossy()),
        );
        row.set(
            "remoteUrl",
            Value::string(format!("file://{}", fixture.dir.join("src.git").display())),
        );
        row.create(&fixture.entity).unwrap();
    }
    {
        let _entered = fixture.context.enter();
        moqui_core::user::internal_login_user(WRITER).unwrap();
        let resources = fixture.context.factory().resource();
        resources.write_bytes("git://src/a.md", b"one\n").unwrap();
        resources.write_bytes("git://src/a.md", b"two\n").unwrap();
        moqui_core::user::logout().unwrap();
    }
    // the in-memory test database commits whole tables, so the runs of two repositories must not overlap
    settled(&fixture);
    {
        let _entered = fixture.context.enter();
        moqui_core::user::internal_login_user(WRITER).unwrap();
        crate::provider(fixture.context.factory())
            .unwrap()
            .fetch("mirror")
            .unwrap();
        moqui_core::user::logout().unwrap();
    }
    settled(&fixture);
    let rows = test_rows(&fixture);
    let writes: Vec<&EntityValue> = rows
        .iter()
        .filter(|(id, _)| id.starts_with('W'))
        .map(|(_, row)| row)
        .collect();
    assert_eq!(writes.len(), 2, "{:?}", rows.keys());
    assert!(writes
        .iter()
        .all(|row| row.get("value").and_then(Value::as_str) == Some(WRITER)));
    let fetched: Vec<&EntityValue> = rows
        .iter()
        .filter(|(id, _)| id.starts_with('F'))
        .map(|(_, row)| row)
        .collect();
    assert_eq!(fetched.len(), 2, "{:?}", rows.keys());
    assert!(fetched
        .iter()
        .all(|row| row.get("value").and_then(Value::as_str) == Some("fetch")));
}

/// The clone URLs' base follows the listener's webapp settings and the request's origin, and `git-server@public-url` overrides
/// both, as `crate::dav::public_base_url` does for DAV (moqui-core's web tests).
#[test]
fn the_public_base_url_follows_the_listener_and_the_request() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let names = [
        "moqui_conf__webapp_list__webapp__WEBROOT__http_port",
        "moqui_conf__webapp_list__webapp__WEBROOT__http_host",
        "moqui_conf__webapp_list__webapp__WEBROOT__https_enabled",
        "moqui_conf__webapp_list__webapp__WEBROOT__https_port",
        "moqui_conf__git_server__public_url",
    ];
    struct Restore(Vec<(&'static str, String)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            for (name, value) in &self.0 {
                moqui_lib::env::set_property(name, value);
            }
        }
    }
    let _restore = Restore(
        names
            .iter()
            .map(|name| (*name, moqui_lib::env::get_prop_or_env(name)))
            .collect(),
    );
    for name in names {
        moqui_lib::env::set_property(name, "");
    }
    let context = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><webapp-list><webapp name="webroot" http-host="" http-port=""
            https-enabled="false" https-port=""/></webapp-list></moqui-conf>"#,
    );
    let _entered = context.enter();
    assert_eq!(super::public_base_url(), "http://localhost:8080");
    for (configured, expected) in [("9090", "http://localhost:9090"), ("80", "http://localhost")] {
        moqui_lib::env::set_property("moqui_conf__webapp_list__webapp__WEBROOT__http_port", configured);
        assert_eq!(super::public_base_url(), expected);
    }
    moqui_lib::env::set_property("moqui_conf__webapp_list__webapp__WEBROOT__https_enabled", "true");
    moqui_lib::env::set_property("moqui_conf__webapp_list__webapp__WEBROOT__https_port", "9443");
    assert_eq!(super::public_base_url(), "https://localhost:9443");
    let _web = moqui_core::web::install(std::collections::BTreeMap::new());
    let mut request = moqui_core::web::WebRequest::new("GET", "/apps/git");
    request.https = true;
    request.set_header("host", "public.example:10443");
    moqui_core::web::set_request_info(&request);
    assert_eq!(super::public_base_url(), "https://public.example:10443");
    moqui_lib::env::set_property("moqui_conf__git_server__public_url", "https://git.example/base/");
    assert_eq!(super::public_base_url(), "https://git.example/base");
}

/// SEC-GIT-84: an archived repository is read only to LFS as it is to a push: no lock is made and no object is taken,
/// whether it was archived before the request (`Lfs::may_write`) or while the upload came in (`Lfs::writing`).
#[test]
fn lfs_takes_no_lock_or_object_for_an_archived_repository() {
    let fixture = fixture("lfs-archived");
    let _lfs_key = lfs_key("the key of the archived lfs test");
    define(&fixture, "frozen", "db");
    let base = http_server(fixture.context.factory());
    let writer = format!(
        "Basic {}",
        base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            format!("{WRITER}:{PASSWORD}")
        )
    );
    let lfs_json = "application/vnd.git-lfs+json";
    let content = b"an object for an archived repository".to_vec();
    let oid = moqui_core::resource::blob::blob_id(&content);
    let body = serde_json::json!({ "operation": "upload", "transfers": ["basic"],
        "objects": [{ "oid": oid, "size": content.len() }] })
    .to_string();
    let (status, _, reply) = http(
        &base,
        "POST",
        "/git/frozen.git/info/lfs/objects/batch",
        &[
            ("Authorization", &writer),
            ("Accept", lfs_json),
            ("Content-Type", lfs_json),
        ],
        body.as_bytes(),
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&reply));
    let upload = json_of(&reply)["objects"][0]["actions"]["upload"].clone();
    let href = upload["href"].as_str().unwrap();
    let token = upload["header"]["Authorization"].as_str().unwrap().to_string();
    // archived after the batch gave the token
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut row = EntityValue::make(&fixture.entity, crate::GIT_REPOSITORY).unwrap();
        row.set("repositoryId", Value::string("frozen"));
        row.set("archivedDate", moqui_core::user::now_value());
        row.update(&fixture.entity).unwrap();
    }
    let (status, _, reply) = http(
        &base,
        "PUT",
        &href[href.find("/git/").unwrap()..],
        &[("Authorization", &token)],
        &content,
    );
    assert_eq!(status, 403, "{}", String::from_utf8_lossy(&reply));
    let lock = serde_json::json!({ "path": "images/logo.psd" }).to_string();
    let (status, _, reply) = http(
        &base,
        "POST",
        "/git/frozen.git/info/lfs/locks",
        &[("Authorization", &writer)],
        lock.as_bytes(),
    );
    assert_eq!(status, 403, "{}", String::from_utf8_lossy(&reply));
    assert!(String::from_utf8_lossy(&reply).contains("archived"));
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    for entity in [super::lfs::GIT_LFS_OBJECT, super::lfs::GIT_LFS_LOCK] {
        assert!(
            fixture.entity.find(entity).unwrap().list().unwrap().is_empty(),
            "no {entity} row"
        );
    }
}

/// SEC-GIT-84: a repository archived (or marked for deletion) while an upload's body comes in takes no object: the
/// row is made only after the repository's row is read again under its lock (`Lfs::writing`), as a push stores.
#[test]
fn an_lfs_upload_takes_no_object_once_its_repository_is_archived_mid_body() {
    let fixture = fixture("lfs-archived-race");
    let _lfs_key = lfs_key("the key of the lfs race test");
    define(&fixture, "racing", "db");
    let base = http_server(fixture.context.factory());
    let writer = format!(
        "Basic {}",
        base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            format!("{WRITER}:{PASSWORD}")
        )
    );
    let lfs_json = "application/vnd.git-lfs+json";
    let content = vec![7u8; 64 * 1024];
    let oid = moqui_core::resource::blob::blob_id(&content);
    let body = serde_json::json!({ "operation": "upload", "transfers": ["basic"],
        "objects": [{ "oid": oid, "size": content.len() }] })
    .to_string();
    let (status, _, reply) = http(
        &base,
        "POST",
        "/git/racing.git/info/lfs/objects/batch",
        &[
            ("Authorization", &writer),
            ("Accept", lfs_json),
            ("Content-Type", lfs_json),
        ],
        body.as_bytes(),
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&reply));
    let upload = json_of(&reply)["objects"][0]["actions"]["upload"].clone();
    let href = upload["href"].as_str().unwrap();
    let token = upload["header"]["Authorization"].as_str().unwrap().to_string();
    // the request and half its body; the server is reading it, past the write check, when the repository is archived
    let address = base.trim_start_matches("http://");
    let mut stream = TcpStream::connect(address).unwrap();
    let head = format!(
        "PUT {} HTTP/1.1\r\nHost: {address}\r\nAuthorization: {token}\r\nContent-Length: {}\r\n\r\n",
        &href[href.find("/git/").unwrap()..],
        content.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(&content[..content.len() / 2]).unwrap();
    stream.flush().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut row = EntityValue::make(&fixture.entity, crate::GIT_REPOSITORY).unwrap();
        row.set("repositoryId", Value::string("racing"));
        row.set("archivedDate", moqui_core::user::now_value());
        row.update(&fixture.entity).unwrap();
    }
    stream.write_all(&content[content.len() / 2..]).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 403"), "{response}");
    assert!(
        response.contains("or being deleted"),
        "refused when the row was read again: {response}"
    );
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    assert!(fixture
        .entity
        .find(super::lfs::GIT_LFS_OBJECT)
        .unwrap()
        .list()
        .unwrap()
        .is_empty());
}

/// SEC-GIT-85: a repository has at most `git-server` `lfs-max-locks` LFS locks, and a locks page is at most
/// `lfs-locks-max-page` whatever limit the client asks for.
#[test]
fn lfs_locks_are_capped_for_a_repository_and_a_page() {
    let fixture = fixture_with(
        "lfs-lock-cap",
        std::path::PathBuf::from("."),
        r#"<git-server lfs-max-locks="2" lfs-locks-max-page="1"/>"#,
    );
    let _lfs_key = lfs_key("the key of the lfs lock cap test");
    define(&fixture, "capped", "db");
    let base = http_server(fixture.context.factory());
    let writer = format!(
        "Basic {}",
        base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            format!("{WRITER}:{PASSWORD}")
        )
    );
    let locks = "/git/capped.git/info/lfs/locks";
    let lock = |path: &str| {
        let body = serde_json::json!({ "path": path }).to_string();
        let (status, _, reply) = http(&base, "POST", locks, &[("Authorization", &writer)], body.as_bytes());
        (status, String::from_utf8_lossy(&reply).into_owned())
    };
    assert_eq!(lock("a.psd").0, 201);
    assert_eq!(lock("b.psd").0, 201);
    let (status, reply) = lock("c.psd");
    assert_eq!(status, 409, "{reply}");
    assert!(reply.contains("lfs-max-locks"), "{reply}");
    let (status, _, reply) = http(
        &base,
        "GET",
        &format!("{locks}?limit=1000"),
        &[("Authorization", &writer)],
        b"",
    );
    assert_eq!(status, 200);
    let page = json_of(&reply);
    assert_eq!(page["locks"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(page["locks"][0]["owner"]["name"], WRITER);
    assert_eq!(page["next_cursor"], "1");
}
