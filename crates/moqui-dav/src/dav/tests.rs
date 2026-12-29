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

//! The DAV server on the real services: app passwords (made, taken, revoked, never the web password unless the conf says
//! so, never another user's), discovery from the root to the principal, and WebDAV over a user's drives (folders,
//! uploads and their versions, conditional writes, ranges, move, copy, trash, the desktops' litter, locks, and another
//! user's tree not found). CalDAV and CardDAV are tested with Mantle's adapters (mr-mantle `test/work/Dav.spec.js`).

use std::collections::BTreeMap;

use base64::Engine;
use moqui_lib::object::{to_plain_string, Value};

use super::{serve, DavRequest, DavResponse};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;

fn setup() -> (ExecutionContext, EntityFacade) {
    setup_with("")
}

fn setup_with(conf_text: &str) -> (ExecutionContext, EntityFacade) {
    let ctx = ExecutionContextFactory::test_context_in(
        conf_text,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

/// Somebody of the organization: in a group, so no account from outside, which has no drive of its own.
fn user(facade: &EntityFacade, user_id: &str) {
    account(facade, user_id);
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = facade.make_value("moqui.security.UserGroupMember").unwrap();
    row.set("userGroupId", Value::string("STAFF"));
    row.set("userId", Value::string(user_id));
    row.set("fromDate", Value::I64(0));
    row.create(facade).unwrap();
}

/// An account in no group, as a customer's who registered.
fn account(facade: &EntityFacade, user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = facade.make_value("moqui.security.UserAccount").unwrap();
    row.set("userId", Value::string(user_id));
    row.set("username", Value::string(user_id));
    row.set("userFullName", Value::string(format!("{user_id} Example")));
    row.set("emailAddress", Value::string(format!("{user_id}@example.com")));
    row.set(
        "currentPassword",
        Value::string(moqui_core::user::hash_password("web-Password-1").unwrap()),
    );
    row.set("passwordHashType", Value::string("argon2id"));
    row.create(facade).unwrap();
}

fn login(user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(user_id).unwrap();
}

fn service(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let out = moqui_core::service::sync(name, &parameters).unwrap();
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    assert!(errors.is_empty(), "{name}: {errors}");
    out
}

fn app_password(user_id: &str, name: &str) -> (String, String) {
    app_password_for(user_id, name, "dav")
}

fn app_password_for(user_id: &str, name: &str, scope: &str) -> (String, String) {
    login(user_id);
    // as the account page runs it: the test's internal login is no recent sign-in, which a page's user would have
    let authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let out = service(
        "org.moqui.impl.UserServices.create#UserAppPassword",
        &[("name", Value::string(name)), ("scope", Value::string(scope))],
    );
    drop(authz);
    moqui_core::user::logout().unwrap();
    (
        out.get("appPasswordId").map(to_plain_string).unwrap(),
        out.get("password").map(to_plain_string).unwrap(),
    )
}

struct Client<'a> {
    factory: &'a ExecutionContextFactory,
    authorization: Option<String>,
}

impl Client<'_> {
    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> DavResponse {
        let mut request = DavRequest {
            method: method.to_string(),
            path: path.to_string(),
            headers: headers
                .iter()
                .map(|(key, value)| (key.to_ascii_lowercase(), (*value).to_string()))
                .collect(),
            body: body.as_bytes().to_vec(),
            upload: None,
            secure: true,
            client_ip: "127.0.0.1".to_string(),
        };
        if let Some(authorization) = &self.authorization {
            request.headers.push(("authorization".into(), authorization.clone()));
        }
        let response = serve(self.factory, &request);
        let _ = moqui_core::user::logout();
        response
    }
}

fn basic(username: &str, password: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"))
    )
}

fn body(response: &DavResponse) -> String {
    String::from_utf8_lossy(&response.body_bytes().unwrap()).into_owned()
}

fn header<'a>(response: &'a DavResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

const PROPFIND_ALL: &str = r#"<?xml version="1.0"?><propfind xmlns="DAV:"><allprop/></propfind>"#;

#[test]
fn an_app_password_logs_a_device_in_and_the_web_password_does_not() {
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    user(&facade, "bob");
    let (id, password) = app_password("alice", "Phone");
    assert_eq!(password.len(), 34, "28 in groups of four: {password}");
    assert!(moqui_core::user::looks_like_app_password(&password));
    let factory = context.factory();
    let anonymous = Client {
        factory,
        authorization: None,
    };
    let answer = anonymous.send("PROPFIND", "/dav/", &[("Depth", "0")], "");
    assert_eq!(answer.status, 401);
    assert!(header(&answer, "WWW-Authenticate").is_some_and(|value| value.starts_with("Basic")));
    // OPTIONS answers without a login, as clients probe first
    assert_eq!(anonymous.send("OPTIONS", "/dav/", &[], "").status, 200);
    let web = Client {
        factory,
        authorization: Some(basic("alice", "web-Password-1")),
    };
    assert_eq!(
        web.send("PROPFIND", "/dav/", &[("Depth", "0")], "").status,
        401,
        "the web password is not taken"
    );
    let other = Client {
        factory,
        authorization: Some(basic("bob", &password)),
    };
    assert_eq!(
        other.send("PROPFIND", "/dav/", &[("Depth", "0")], "").status,
        401,
        "not another user's"
    );
    // the dashes and case do not matter
    let typed = password.replace('-', "").to_uppercase();
    let alice = Client {
        factory,
        authorization: Some(basic("alice", &typed)),
    };
    let root = alice.send("PROPFIND", "/dav/", &[("Depth", "0")], "");
    assert_eq!(root.status, 207, "{}", body(&root));
    assert!(body(&root).contains("/dav/principals/alice/"), "{}", body(&root));
    // over plain HTTP the credentials are refused
    let mut request = DavRequest {
        method: "PROPFIND".into(),
        path: "/dav/".into(),
        ..DavRequest::default()
    };
    request
        .headers
        .push(("authorization".into(), basic("alice", &password)));
    assert_eq!(serve(factory, &request).status, 403);
    let _ = moqui_core::user::logout();

    login("alice");
    let listed = service("org.moqui.impl.UserServices.get#UserAppPasswords", &[]);
    let Some(Value::List(list)) = listed.get("appPasswordList") else {
        panic!("{listed:?}")
    };
    assert_eq!(list.len(), 1);
    let Value::Map(first) = &list[0] else { panic!() };
    assert!(
        first
            .get("lastUsedDate")
            .is_some_and(|value| !matches!(value, Value::Null)),
        "the use is written"
    );
    assert!(!first.contains_key("passwordHash"));
    service(
        "org.moqui.impl.UserServices.revoke#UserAppPassword",
        &[("appPasswordId", Value::string(&id))],
    );
    moqui_core::user::logout().unwrap();
    assert_eq!(
        alice.send("PROPFIND", "/dav/", &[("Depth", "0")], "").status,
        401,
        "a revoked password is refused"
    );
}

/// The phone's contacts sync (plans/archive/Comms-Messaging2.md §4): a `carddav` app password opens the user's address books
/// alone, `/dav/addressbooks/<username>/` and below, and no other path (another user's books are not found); a `dav` one
/// opens them too.
#[test]
fn a_carddav_password_opens_the_address_books_alone() {
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "carol");
    let (_, carddav) = app_password_for("carol", "Pixel · Phone contacts", "carddav");
    let (_, dav) = app_password("carol", "Laptop");
    let factory = context.factory();
    let phone = Client {
        factory,
        authorization: Some(basic("carol", &carddav)),
    };
    let laptop = Client {
        factory,
        authorization: Some(basic("carol", &dav)),
    };
    for path in [
        "/dav/",
        "/dav/principals/carol/",
        "/dav/files/carol/",
        "/dav/calendars/carol/",
        "/dav/addressbooks/",
    ] {
        assert_eq!(
            phone.send("PROPFIND", path, &[("Depth", "0")], "").status,
            401,
            "{path}"
        );
    }
    let books = phone.send("PROPFIND", "/dav/addressbooks/carol/", &[("Depth", "0")], "");
    assert_ne!(books.status, 401, "{}", body(&books));
    // another user's address books are not hers: not found, never served
    user(&facade, "dave");
    for path in ["/dav/addressbooks/dave/", "/dav/addressbooks/dave/B1/c.vcf"] {
        for method in ["PROPFIND", "GET"] {
            let theirs = phone.send(method, path, &[("Depth", "0")], "");
            assert_eq!(theirs.status, 404, "{method} {path}: {}", body(&theirs));
        }
    }
    let laptop_books = laptop.send("PROPFIND", "/dav/addressbooks/carol/", &[("Depth", "0")], "");
    assert_eq!(laptop_books.status, books.status, "{}", body(&laptop_books));
    assert_eq!(laptop.send("PROPFIND", "/dav/", &[("Depth", "0")], "").status, 207);
    // the check before a body (a PUT's) asks the same scope by the path
    let put = |path: &str| DavRequest {
        method: "PUT".into(),
        path: path.into(),
        headers: vec![("authorization".into(), basic("carol", &carddav))],
        secure: true,
        client_ip: "127.0.0.1".into(),
        ..DavRequest::default()
    };
    assert!(super::credentials_hold(factory, &put("/dav/addressbooks/carol/B1/new.vcf")).is_ok());
    assert!(super::credentials_hold(factory, &put("/dav/files/carol/Home/new.txt")).is_err());
}

#[test]
fn webdav_serves_the_users_drives_through_the_file_services() {
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    user(&facade, "bob");
    let (_, password) = app_password("alice", "Laptop");
    let (_, bob_password) = app_password("bob", "Laptop");
    let factory = context.factory();
    let alice = Client {
        factory,
        authorization: Some(basic("alice", &password)),
    };
    let bob = Client {
        factory,
        authorization: Some(basic("bob", &bob_password)),
    };

    let principal = alice.send("PROPFIND", "/dav/principals/alice/", &[("Depth", "0")], PROPFIND_ALL);
    assert_eq!(principal.status, 207);
    assert!(body(&principal).contains("alice Example"), "{}", body(&principal));

    let home = alice.send("PROPFIND", "/dav/files/alice/", &[("Depth", "1")], "");
    assert_eq!(home.status, 207, "{}", body(&home));
    assert!(body(&home).contains("/dav/files/alice/My%20files/"), "{}", body(&home));
    assert_eq!(
        alice.send("PROPFIND", "/dav/files/bob/", &[("Depth", "1")], "").status,
        404,
        "another user's tree"
    );

    let base = "/dav/files/alice/My%20files";
    assert_eq!(alice.send("MKCOL", &format!("{base}/Docs"), &[], "").status, 201);
    assert_eq!(alice.send("MKCOL", &format!("{base}/Docs"), &[], "").status, 405);
    assert_eq!(alice.send("MKCOL", &format!("{base}/No/Deeper"), &[], "").status, 409);
    let put = alice.send(
        "PUT",
        &format!("{base}/Docs/a.txt"),
        &[("Content-Type", "text/plain")],
        "hello there",
    );
    assert_eq!(put.status, 201, "{}", body(&put));
    let first_tag = header(&put, "ETag").unwrap().to_string();
    let got = alice.send("GET", &format!("{base}/Docs/a.txt"), &[], "");
    assert_eq!((got.status, body(&got).as_str()), (200, "hello there"));
    assert_eq!(header(&got, "ETag"), Some(first_tag.as_str()));
    assert_eq!(
        alice
            .send(
                "GET",
                &format!("{base}/Docs/a.txt"),
                &[("If-None-Match", &first_tag)],
                ""
            )
            .status,
        304
    );
    let part = alice.send("GET", &format!("{base}/Docs/a.txt"), &[("Range", "bytes=0-4")], "");
    assert_eq!((part.status, body(&part).as_str()), (206, "hello"));
    assert_eq!(
        alice
            .send("PUT", &format!("{base}/Docs/a.txt"), &[("If-None-Match", "*")], "again")
            .status,
        412
    );
    assert_eq!(
        alice
            .send(
                "PUT",
                &format!("{base}/Docs/a.txt"),
                &[("If-Match", "\"stale\"")],
                "again"
            )
            .status,
        412
    );
    let replaced = alice.send(
        "PUT",
        &format!("{base}/Docs/a.txt"),
        &[("If-Match", &first_tag)],
        "hello again",
    );
    assert_eq!(replaced.status, 204, "{}", body(&replaced));
    assert_ne!(
        header(&replaced, "ETag"),
        Some(first_tag.as_str()),
        "a new version, a new tag"
    );
    login("alice");
    let drive_id = to_plain_string(
        service("org.moqui.resource.FileServices.get#UserDrives", &[])
            .get("personalDriveId")
            .unwrap(),
    );
    let versions = service(
        "org.moqui.resource.FileServices.get#Versions",
        &[
            ("driveId", Value::string(&drive_id)),
            ("path", Value::string("Docs/a.txt")),
        ],
    );
    let Some(Value::List(versions)) = versions.get("versionList") else {
        panic!("{versions:?}")
    };
    assert!(versions.len() >= 2, "the replaced text is a version: {versions:?}");
    moqui_core::user::logout().unwrap();

    // desktop litter is taken and not kept
    assert_eq!(
        alice.send("PUT", &format!("{base}/Docs/.DS_Store"), &[], "x").status,
        201
    );
    assert_eq!(alice.send("PUT", &format!("{base}/Docs/._a.txt"), &[], "x").status, 201);
    let listing = alice.send("PROPFIND", &format!("{base}/Docs/"), &[("Depth", "1")], "");
    assert_eq!(listing.status, 207);
    let text = body(&listing);
    assert!(
        text.contains("Docs/a.txt") && text.contains("<D:getcontentlength>11</D:getcontentlength>"),
        "{text}"
    );
    assert!(!text.contains("DS_Store") && !text.contains("._a.txt"), "{text}");

    // move, copy, trash
    let destination = format!("https://example.com{base}/Docs/b.txt");
    assert_eq!(
        alice
            .send(
                "MOVE",
                &format!("{base}/Docs/a.txt"),
                &[("Destination", &destination)],
                ""
            )
            .status,
        201
    );
    assert_eq!(alice.send("GET", &format!("{base}/Docs/a.txt"), &[], "").status, 404);
    assert_eq!(
        body(&alice.send("GET", &format!("{base}/Docs/b.txt"), &[], "")),
        "hello again"
    );
    assert_eq!(alice.send("MKCOL", &format!("{base}/Archive"), &[], "").status, 201);
    let copied = alice.send(
        "COPY",
        &format!("{base}/Docs/b.txt"),
        &[("Destination", &format!("{base}/Archive/c.txt"))],
        "",
    );
    assert_eq!(copied.status, 201, "{}", body(&copied));
    assert_eq!(
        body(&alice.send("GET", &format!("{base}/Archive/c.txt"), &[], "")),
        "hello again"
    );
    assert_eq!(
        alice
            .send(
                "COPY",
                &format!("{base}/Docs/b.txt"),
                &[("Destination", &format!("{base}/Archive/c.txt")), ("Overwrite", "F")],
                ""
            )
            .status,
        412
    );
    assert_eq!(alice.send("DELETE", &format!("{base}/Docs/b.txt"), &[], "").status, 204);
    assert_eq!(alice.send("GET", &format!("{base}/Docs/b.txt"), &[], "").status, 404);
    login("alice");
    let trash = service(
        "org.moqui.resource.FileServices.list#Trash",
        &[("driveId", Value::string(&drive_id))],
    );
    assert!(
        format!("{trash:?}").contains("b.txt"),
        "a delete goes to the trash: {trash:?}"
    );
    moqui_core::user::logout().unwrap();

    // a lock keeps another user out and not its owner
    let locked = alice.send(
        "LOCK",
        &format!("{base}/Archive/c.txt"),
        &[("Timeout", "Second-60")],
        r#"<?xml version="1.0"?><lockinfo xmlns="DAV:"><lockscope><exclusive/></lockscope><locktype><write/></locktype><owner>alice</owner></lockinfo>"#,
    );
    assert_eq!(locked.status, 200, "{}", body(&locked));
    let token = header(&locked, "Lock-Token").unwrap().to_string();
    assert!(body(&locked).contains("Second-60"));
    assert_eq!(
        alice.send("PUT", &format!("{base}/Archive/c.txt"), &[], "mine").status,
        204
    );
    assert_eq!(
        alice
            .send(
                "UNLOCK",
                &format!("{base}/Archive/c.txt"),
                &[("Lock-Token", &token)],
                ""
            )
            .status,
        204
    );
    // bob reaches only his own drive
    assert_eq!(bob.send("GET", &format!("{base}/Archive/c.txt"), &[], "").status, 404);
    let bob_home = bob.send("PROPFIND", "/dav/files/bob/", &[("Depth", "1")], "");
    assert!(!body(&bob_home).contains("alice"), "{}", body(&bob_home));
    // PROPPATCH is answered, protected properties refused
    let patched = alice.send(
        "PROPPATCH",
        &format!("{base}/Archive/c.txt"),
        &[],
        r#"<?xml version="1.0"?><propertyupdate xmlns="DAV:" xmlns:z="urn:x"><set><prop><z:Win32LastModifiedTime>x</z:Win32LastModifiedTime></prop></set></propertyupdate>"#,
    );
    assert_eq!(patched.status, 207);
    assert!(body(&patched).contains("200 OK"), "{}", body(&patched));
}

/// A MOVE or a COPY over a shared file, as a program that saves by a temporary file does, leaves its shares and links with
/// the path; one over a folder leaves the folder's own, and what was shared below it goes to the trash with it.
#[test]
fn a_move_or_a_copy_over_a_shared_file_keeps_its_shares() {
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    user(&facade, "bob");
    let (_, password) = app_password("alice", "Laptop");
    let factory = context.factory();
    let alice = Client {
        factory,
        authorization: Some(basic("alice", &password)),
    };
    let base = "/dav/files/alice/My%20files";
    for folder in ["Docs", "New"] {
        assert_eq!(alice.send("MKCOL", &format!("{base}/{folder}"), &[], "").status, 201);
    }
    for path in ["Docs/a.txt", "Docs/a.tmp", "New/a.txt"] {
        assert_eq!(alice.send("PUT", &format!("{base}/{path}"), &[], path).status, 201);
    }
    login("alice");
    let drive_id = to_plain_string(
        service("org.moqui.resource.FileServices.get#UserDrives", &[])
            .get("personalDriveId")
            .unwrap(),
    );
    for (path, with) in [
        ("Docs", ("sharedWithUserId", "bob")),
        ("Docs/a.txt", ("sharedWithUserId", "bob")),
        ("Docs/a.txt", ("isLink", "Y")),
    ] {
        service(
            "org.moqui.resource.FileServices.share#Resource",
            &[
                ("driveId", Value::string(&drive_id)),
                ("path", Value::string(path)),
                (with.0, Value::string(with.1)),
            ],
        );
    }
    moqui_core::user::logout().unwrap();
    let working = |path: &str| {
        let _authz = context.disable_authz();
        facade
            .find("moqui.resource.ResourceShare")
            .unwrap()
            .eq("driveId", Value::string(&drive_id))
            .eq("path", Value::string(path))
            .eq("trashId", Value::Null)
            .eq("revokedDate", Value::Null)
            .count()
            .unwrap()
    };
    assert_eq!((working("Docs"), working("Docs/a.txt")), (1, 2));
    let over = |method: &str, from: &str, to: &str| {
        let destination = format!("https://example.com{base}/{to}");
        alice
            .send(method, &format!("{base}/{from}"), &[("Destination", &destination)], "")
            .status
    };
    let text = |path: &str| body(&alice.send("GET", &format!("{base}/{path}"), &[], ""));
    assert_eq!(over("MOVE", "Docs/a.tmp", "Docs/a.txt"), 204);
    assert_eq!(text("Docs/a.txt"), "Docs/a.tmp");
    assert_eq!(working("Docs/a.txt"), 2, "after a move over it");
    assert_eq!(over("COPY", "New/a.txt", "Docs/a.txt"), 204);
    assert_eq!(text("Docs/a.txt"), "New/a.txt");
    assert_eq!(working("Docs/a.txt"), 2, "after a copy over it");
    assert_eq!(over("COPY", "New", "Docs"), 204);
    assert_eq!((working("Docs"), working("Docs/a.txt")), (1, 0));
}

#[test]
fn a_lock_holds_another_users_client_on_the_same_file_and_not_the_file_beside_it() {
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    user(&facade, "bob");
    let (_, password) = app_password("alice", "Laptop");
    let (_, bob_password) = app_password("bob", "Laptop");
    let factory = context.factory();
    let alice = Client {
        factory,
        authorization: Some(basic("alice", &password)),
    };
    let bob = Client {
        factory,
        authorization: Some(basic("bob", &bob_password)),
    };
    login("alice");
    service(
        "org.moqui.resource.FileServices.create#Drive",
        &[
            ("driveName", Value::string("Team")),
            (
                "memberList",
                Value::List(vec![Value::Map(indexmap::IndexMap::from_iter([
                    ("userId".to_string(), Value::string("bob")),
                    ("permissionEnumId".to_string(), Value::string("RdpEdit")),
                ]))]),
            ),
        ],
    );
    moqui_core::user::logout().unwrap();

    // each user reaches the drive under their own home: the lock is on the file, not on the href
    let (mine, theirs) = ("/dav/files/alice/Team", "/dav/files/bob/Team");
    assert_eq!(alice.send("PUT", &format!("{mine}/a.txt"), &[], "one").status, 201);
    assert_eq!(alice.send("PUT", &format!("{mine}/b.txt"), &[], "one").status, 201);
    let locked = alice.send(
        "LOCK",
        &format!("{mine}/a.txt"),
        &[("Timeout", "Second-60"), ("Depth", "0")],
        r#"<?xml version="1.0"?><lockinfo xmlns="DAV:"><lockscope><exclusive/></lockscope><locktype><write/></locktype><owner>alice</owner></lockinfo>"#,
    );
    assert_eq!(locked.status, 200, "{}", body(&locked));
    let token = header(&locked, "Lock-Token").unwrap().to_string();
    assert_eq!(bob.send("PUT", &format!("{theirs}/a.txt"), &[], "bob").status, 423);
    assert_eq!(bob.send("DELETE", &format!("{theirs}/a.txt"), &[], "").status, 423);
    let found = bob.send("PROPFIND", &format!("{theirs}/a.txt"), &[("Depth", "0")], PROPFIND_ALL);
    assert!(body(&found).contains("activelock"), "{}", body(&found));
    assert_eq!(bob.send("PUT", &format!("{theirs}/b.txt"), &[], "bob").status, 204);
    assert_eq!(
        bob.send("LOCK", &format!("{theirs}/b.txt"), &[], r#"<?xml version="1.0"?><lockinfo xmlns="DAV:"><lockscope><exclusive/></lockscope><locktype><write/></locktype></lockinfo>"#)
            .status,
        200,
        "the file beside it takes a lock of its own"
    );
    assert_eq!(alice.send("PUT", &format!("{mine}/a.txt"), &[], "two").status, 204);
    assert_eq!(
        alice
            .send("UNLOCK", &format!("{mine}/a.txt"), &[("Lock-Token", &token)], "")
            .status,
        204
    );
    assert_eq!(bob.send("PUT", &format!("{theirs}/a.txt"), &[], "bob").status, 204);
    let got = alice.send("GET", &format!("{mine}/a.txt"), &[], "");
    assert_eq!(body(&got), "bob");
}

/// SEC-FIL-83: a lock holds every other writer off what it covers, so it is taken only where the user may write: a
/// member who only views the drive locks nothing in it (a file, a name not there yet), and nobody locks the drive itself.
/// The owner text a client gives is kept short.
#[test]
fn a_lock_is_taken_only_where_the_user_may_write_and_never_on_the_drive() {
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    user(&facade, "bob");
    let (_, password) = app_password("alice", "Laptop");
    let (_, bob_password) = app_password("bob", "Laptop");
    let factory = context.factory();
    let alice = Client {
        factory,
        authorization: Some(basic("alice", &password)),
    };
    let bob = Client {
        factory,
        authorization: Some(basic("bob", &bob_password)),
    };
    login("alice");
    service(
        "org.moqui.resource.FileServices.create#Drive",
        &[
            ("driveName", Value::string("Shown")),
            (
                "memberList",
                Value::List(vec![Value::Map(indexmap::IndexMap::from_iter([
                    ("userId".to_string(), Value::string("bob")),
                    ("permissionEnumId".to_string(), Value::string("RdpView")),
                ]))]),
            ),
        ],
    );
    moqui_core::user::logout().unwrap();
    let (mine, theirs) = ("/dav/files/alice/Shown", "/dav/files/bob/Shown");
    assert_eq!(alice.send("PUT", &format!("{mine}/a.txt"), &[], "one").status, 201);
    let lockinfo = |owner: &str| {
        format!(
            r#"<?xml version="1.0"?><lockinfo xmlns="DAV:"><lockscope><exclusive/></lockscope><locktype><write/></locktype><owner>{owner}</owner></lockinfo>"#
        )
    };
    // the viewer reads the file and locks nothing: not the file, not a new name, not the drive
    assert_eq!(bob.send("GET", &format!("{theirs}/a.txt"), &[], "").status, 200);
    for path in ["a.txt", "new.txt", ""] {
        let refused = bob.send("LOCK", &format!("{theirs}/{path}"), &[], &lockinfo("bob"));
        assert_eq!(refused.status, 403, "{path}: {}", body(&refused));
    }
    // the owner writes on, and locks a file, never the drive
    assert_eq!(alice.send("PUT", &format!("{mine}/a.txt"), &[], "two").status, 204);
    assert_eq!(
        alice.send("LOCK", &format!("{mine}/"), &[], &lockinfo("alice")).status,
        403
    );
    let locked = alice.send("LOCK", &format!("{mine}/a.txt"), &[], &lockinfo(&"x".repeat(5000)));
    assert_eq!(locked.status, 200, "{}", body(&locked));
    assert!(body(&locked).contains(&"x".repeat(256)) && !body(&locked).contains(&"x".repeat(257)));
}

/// SEC-FIL-83: a user holds at most `MAX_LOCKS_PER_USER` live locks, and a manager of the drive breaks another user's
/// lock with its token (UNLOCK), so a lock its holder left does not hold every other writer; a writer who is no
/// manager does not.
#[test]
fn a_user_holds_so_many_locks_and_a_manager_breaks_another_users() {
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob", "carol"] {
        user(&facade, id);
    }
    let client = |id: &str| {
        let (_, password) = app_password(id, "Laptop");
        Client {
            factory: context.factory(),
            authorization: Some(basic(id, &password)),
        }
    };
    let (alice, bob, carol) = (client("alice"), client("bob"), client("carol"));
    login("alice");
    let member = |id: &str| {
        Value::Map(indexmap::IndexMap::from_iter([
            ("userId".to_string(), Value::string(id)),
            ("permissionEnumId".to_string(), Value::string("RdpEdit")),
        ]))
    };
    service(
        "org.moqui.resource.FileServices.create#Drive",
        &[
            ("driveName", Value::string("Locks")),
            ("memberList", Value::List(vec![member("bob"), member("carol")])),
        ],
    );
    moqui_core::user::logout().unwrap();
    let lockinfo = r#"<?xml version="1.0"?><lockinfo xmlns="DAV:"><lockscope><exclusive/></lockscope><locktype><write/></locktype></lockinfo>"#;
    // bob's locks up to the most a user holds, of names not there yet; one more is refused, one taken again is not
    for n in 0..super::locks::MAX_LOCKS_PER_USER {
        let locked = bob.send(
            "LOCK",
            &format!("/dav/files/bob/Locks/n{n}.txt"),
            &[("Depth", "0")],
            lockinfo,
        );
        assert_eq!(locked.status, 201, "{n}: {}", body(&locked));
    }
    let past = bob.send("LOCK", "/dav/files/bob/Locks/past.txt", &[("Depth", "0")], lockinfo);
    assert_eq!(past.status, 403, "{}", body(&past));
    let again = bob.send("LOCK", "/dav/files/bob/Locks/n0.txt", &[("Depth", "0")], lockinfo);
    assert_eq!(again.status, 201, "{}", body(&again));
    let token = header(&again, "Lock-Token").unwrap().to_string();
    // carol, a writer, does not break bob's lock; alice, the drive's owner, does
    let unlock = |client: &Client<'_>, home: &str| {
        client
            .send(
                "UNLOCK",
                &format!("/dav/files/{home}/Locks/n0.txt"),
                &[("Lock-Token", &token)],
                "",
            )
            .status
    };
    assert_eq!(unlock(&carol, "carol"), 403);
    assert_eq!(unlock(&alice, "alice"), 204);
    assert_eq!(
        alice.send("PUT", "/dav/files/alice/Locks/n0.txt", &[], "mine").status,
        201
    );
}

/// The DAV server's public URL follows the webapp's listener, an explicit `dav-server@public-url`, and the request's origin
/// (moved from moqui-core's web tests).
#[test]
fn generated_urls_share_the_listener_port_and_keep_explicit_and_request_origins() {
    let _lock = moqui_core::user::session::cookie_property_lock();
    let names = [
        "moqui_conf__webapp_list__webapp__WEBROOT__http_port",
        "moqui_conf__webapp_list__webapp__WEBROOT__http_host",
        "moqui_conf__webapp_list__webapp__WEBROOT__https_enabled",
        "moqui_conf__webapp_list__webapp__WEBROOT__https_port",
        "moqui_conf__dav_server__public_url",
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
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><webapp-list><webapp name="webroot" http-host="" http-port=""
            https-enabled="false" https-port=""/></webapp-list></moqui-conf>"#,
    );
    let _entered = context.enter();
    let factory = context.factory();
    let check = |expected: &str| {
        assert_eq!(super::public_base_url(factory), expected);
    };
    assert_eq!(factory.webapp_root_url("webroot"), "http://localhost:8080");
    check("http://localhost:8080");
    // as an environment name would set them over the conf: the running conf, and the property the readers with no
    // factory at hand take
    let set = |name: &str, value: &str| {
        factory
            .set_conf_value(&format!("webapp-list/webapp[webroot]@{name}"), Some(value), false)
            .unwrap();
    };
    for (configured, expected) in [("9090", "http://localhost:9090"), ("80", "http://localhost")] {
        set("http-port", configured);
        assert_eq!(factory.webapp_root_url("webroot"), expected);
        check(expected);
    }
    set("https-enabled", "true");
    set("https-port", "9443");
    check("https://localhost:9443");
    let _web = moqui_core::web::install(std::collections::BTreeMap::new());
    let mut request = moqui_core::web::WebRequest::new("GET", "/apps/git");
    request.https = true;
    request.set_header("host", "public.example:10443");
    moqui_core::web::set_request_info(&request);
    check("https://public.example:10443");
    moqui_lib::env::set_property("moqui_conf__dav_server__public_url", "https://dav.example/base/");
    assert_eq!(super::public_base_url(factory), "https://dav.example/base");
}

/// HEAD answers from the file's size and reads nothing of it: with its stored content gone (its size still kept),
/// HEAD is answered while GET cannot be read; and GET's content is a stream, a range a window of it (HL-010).
#[test]
fn head_answers_without_reading_the_file_and_get_streams_it() {
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    let (_, password) = app_password("alice", "Laptop");
    let alice = Client {
        factory: context.factory(),
        authorization: Some(basic("alice", &password)),
    };
    let file = "/dav/files/alice/My%20files/head.txt";
    assert_eq!(alice.send("PUT", file, &[], "hello there").status, 201);
    let got = alice.send("GET", file, &[("Range", "bytes=6-")], "");
    assert_eq!(got.status, 206);
    assert!(got.body.is_empty() && got.stream.is_some(), "{got:?}");
    assert_eq!(body(&got), "there");
    // the content goes, its size stays
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let resource = facade
            .find("moqui.resource.DbResource")
            .unwrap()
            .eq("filename", Value::string("head.txt"))
            .one()
            .unwrap()
            .unwrap();
        let mut stored = facade.make_value("moqui.resource.DbResourceFile").unwrap();
        stored.set("resourceId", resource.get("resourceId").unwrap().clone());
        stored.set("fileData", Value::Null);
        stored.set("blobId", Value::string("GONE"));
        stored.update(&facade).unwrap();
    }
    let head = alice.send("HEAD", file, &[], "");
    assert_eq!(head.status, 200, "{head:?}");
    assert_eq!(header(&head, "Content-Length"), Some("11"));
    assert!(head.body.is_empty() && head.stream.is_none());
    let got = alice.send("GET", file, &[], "");
    assert!(
        got.status != 200 || got.body_bytes().is_err(),
        "the content cannot be read: {got:?}"
    );
}

/// SEC-FIL-04: what the head answers is answered before the body is read (no credentials, OPTIONS), a PUT's
/// credentials are checked first without a login, and a PUT's body is the file the host spooled, not a copy in memory.
#[test]
fn the_head_is_answered_before_the_body_and_a_put_takes_its_spooled_file() {
    let (context, facade) = setup();
    let _entered = context.enter();
    let factory = context.factory();
    user(&facade, "alice");
    let (_, password) = app_password("alice", "Laptop");
    let head = |method: &str, authorization: Option<String>| DavRequest {
        method: method.into(),
        path: "/dav/files/alice/My%20files/big.bin".into(),
        headers: authorization
            .map(|value| ("authorization".to_string(), value))
            .into_iter()
            .collect(),
        secure: true,
        client_ip: "127.0.0.1".into(),
        ..DavRequest::default()
    };
    let anonymous = super::answer_before_body(factory, &head("PUT", None));
    assert_eq!(anonymous.map(|answer| answer.status), Some(401));
    let options = super::answer_before_body(factory, &head("OPTIONS", None));
    assert_eq!(options.map(|answer| answer.status), Some(200));
    let good = head("PUT", Some(basic("alice", &password)));
    assert!(super::answer_before_body(factory, &good).is_none());
    assert!(super::credentials_hold(factory, &good).is_ok());
    let wrong = head("PUT", Some(basic("alice", "abcd-efgh-jkmn-pqrs-tuvw-xyz2-3456")));
    assert_eq!(super::credentials_hold(factory, &wrong).unwrap_err().status, 401);
    let web = head("PUT", Some(basic("alice", "web-Password-1")));
    assert_eq!(
        super::credentials_hold(factory, &web).unwrap_err().status,
        401,
        "the account password only with account-password"
    );
    assert_eq!(moqui_core::user::current_user_id().unwrap(), None, "nothing logged in");

    let spool_dir = std::env::temp_dir().join(format!("moqui-dav-put-{}", std::process::id()));
    let spool = moqui_core::web::multipart::Spool {
        dir: spool_dir.clone(),
        memory_limit: 16,
        field_limit: 16,
        fields_total: usize::MAX,
        memory_total: usize::MAX,
        max_total: u64::MAX,
    };
    let mut body = moqui_core::web::multipart::BodySpool::new(spool);
    body.write(&[7_u8; 5000]).unwrap();
    let mut put = good;
    put.upload = Some(body.finish("put", "application/octet-stream").unwrap());
    assert_eq!(serve(factory, &put).status, 201);
    let _ = moqui_core::user::logout();
    drop(put);
    assert_eq!(
        std::fs::read_dir(&spool_dir).unwrap().count(),
        0,
        "the spool file goes with the request"
    );
    let alice = Client {
        factory,
        authorization: Some(basic("alice", &password)),
    };
    let got = alice.send("GET", "/dav/files/alice/My%20files/big.bin", &[], "");
    assert_eq!(got.body_bytes().unwrap(), vec![7_u8; 5000]);
    let _ = std::fs::remove_dir_all(&spool_dir);
}

/// SEC-FIL-03: a user's file is sent as the screen download sends one: never sniffed and sandboxed, and an HTML file
/// (which could run script on the application's origin, where the same browser's session cookie applies) an attachment.
#[test]
fn a_users_html_file_is_an_attachment_and_every_file_is_sandboxed() {
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    let (_, password) = app_password("alice", "Laptop");
    let alice = Client {
        factory: context.factory(),
        authorization: Some(basic("alice", &password)),
    };
    let page = "/dav/files/alice/My%20files/page.html";
    let put = alice.send(
        "PUT",
        page,
        &[("Content-Type", "text/html")],
        "<script>alert(1)</script>",
    );
    assert_eq!(put.status, 201, "{put:?}");
    let got = alice.send("GET", page, &[], "");
    assert_eq!(got.status, 200, "{got:?}");
    assert!(
        header(&got, "Content-Disposition").is_some_and(|value| value.starts_with("attachment")),
        "{got:?}"
    );
    assert_eq!(header(&got, "X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(header(&got, "Content-Security-Policy"), Some("sandbox"));
    let text = "/dav/files/alice/My%20files/note.txt";
    assert_eq!(alice.send("PUT", text, &[], "a note").status, 201);
    let got = alice.send("GET", text, &[], "");
    assert_eq!(
        header(&got, "Content-Disposition"),
        None,
        "a passive file is shown: {got:?}"
    );
    assert_eq!(header(&got, "X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(header(&got, "Content-Security-Policy"), Some("sandbox"));
}

/// The SFTP view of the drives (`files::tree`), as the SSH server's `sftp-drives` serves it: a write is an upload that
/// makes a new version, and a user reaches only what the drive lets them, reading a view-only drive and writing none
/// of it, and not seeing another user's drive at all (HL-010).
#[test]
fn the_sftp_tree_writes_versions_and_refuses_what_the_drive_does_not_allow() {
    use super::files::tree;
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    user(&facade, "bob");
    login("alice");
    tree::make_directory("/My files/Docs").unwrap();
    tree::write("/My files/Docs/a.txt", b"one".to_vec()).unwrap();
    tree::write("/My files/Docs/a.txt", b"two".to_vec()).unwrap();
    assert_eq!(tree::read("/My files/Docs/a.txt").unwrap(), b"two");
    let drive_id = to_plain_string(
        service("org.moqui.resource.FileServices.get#UserDrives", &[])
            .get("personalDriveId")
            .unwrap(),
    );
    let versions = service(
        "org.moqui.resource.FileServices.get#Versions",
        &[
            ("driveId", Value::string(&drive_id)),
            ("path", Value::string("Docs/a.txt")),
        ],
    );
    let Some(Value::List(versions)) = versions.get("versionList") else {
        panic!("{versions:?}")
    };
    assert!(versions.len() >= 2, "each write is a version: {versions:?}");
    service(
        "org.moqui.resource.FileServices.create#Drive",
        &[
            ("driveName", Value::string("Viewed")),
            (
                "memberList",
                Value::List(vec![Value::Map(indexmap::IndexMap::from_iter([
                    ("userId".to_string(), Value::string("bob")),
                    ("permissionEnumId".to_string(), Value::string("RdpView")),
                ]))]),
            ),
        ],
    );
    tree::write("/Viewed/shared.txt", b"alice's".to_vec()).unwrap();
    login("bob");
    assert_eq!(tree::read("/Viewed/shared.txt").unwrap(), b"alice's");
    assert!(
        tree::write("/Viewed/shared.txt", b"bob's".to_vec()).is_err(),
        "a view-only drive"
    );
    assert!(tree::write("/Viewed/new.txt", b"bob's".to_vec()).is_err());
    assert!(
        tree::read("/My files/Docs/a.txt").is_err(),
        "alice's own drive is not bob's"
    );
    assert!(tree::stat("/My files/Docs/a.txt").unwrap().is_none());
    let _ = ExecutionContext::with_current(|ec| ec.message().clear_errors());
    login("alice");
    assert_eq!(
        tree::read("/Viewed/shared.txt").unwrap(),
        b"alice's",
        "bob's writes were refused"
    );
}

/// An account from outside has no drive of its own, over WebDAV and SFTP: nothing it sends is kept but where a drive is shared
/// with it. One from before, of somebody who left every group, is read and emptied, and takes nothing new.
#[test]
fn an_account_from_outside_stores_only_in_what_is_shared_with_it() {
    use super::files::tree;
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    user(&facade, "lee");
    account(&facade, "vic");
    let own_drives = |user_id: &str| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let drives = facade.find("moqui.resource.ResourceDrive").unwrap();
        drives.eq("ownerUserId", Value::string(user_id)).count().unwrap()
    };
    let (_, password) = app_password("vic", "Laptop");
    let vic = Client {
        factory: context.factory(),
        authorization: Some(basic("vic", &password)),
    };
    let home = vic.send("PROPFIND", "/dav/files/vic/", &[("Depth", "1")], "");
    assert_eq!(home.status, 207, "{}", body(&home));
    assert!(!body(&home).contains("My%20files"), "{}", body(&home));
    let put = |path: &str| vic.send("PUT", &format!("/dav/files/vic/{path}"), &[], "vic's").status;
    assert_eq!(put("My%20files/a.txt"), 404);
    login("vic");
    assert!(tree::list("/").unwrap().is_empty());
    assert!(tree::write("/My files/a.txt", b"vic's".to_vec()).is_err());
    assert_eq!(own_drives("vic"), 0);

    login("alice");
    service(
        "org.moqui.resource.FileServices.create#Drive",
        &[
            ("driveName", Value::string("Together")),
            (
                "memberList",
                Value::List(vec![Value::Map(indexmap::IndexMap::from_iter([
                    ("userId".to_string(), Value::string("vic")),
                    ("permissionEnumId".to_string(), Value::string("RdpEdit")),
                ]))]),
            ),
        ],
    );
    assert_eq!(put("Together/a.txt"), 201);

    login("lee");
    tree::write("/My files/old.txt", b"lee's".to_vec()).unwrap();
    let left = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let member = facade.find("moqui.security.UserGroupMember").unwrap();
        member.eq("userId", Value::string("lee")).delete_all().unwrap()
    };
    assert_eq!(left, 1);
    login("lee");
    assert_eq!(tree::read("/My files/old.txt").unwrap(), b"lee's");
    for refused in [
        tree::write("/My files/old.txt", b"more".to_vec()),
        tree::write("/My files/new.txt", b"more".to_vec()),
        tree::make_directory("/My files/New"),
        tree::rename("/My files/old.txt", "/My files/new.txt"),
    ] {
        assert!(refused.is_err());
        let _ = ExecutionContext::with_current(|ec| ec.message().clear_errors());
    }
    assert!(tree::remove("/My files/old.txt").unwrap());
    assert!(tree::list("/My files").unwrap().is_empty());
}

/// A drive on a folder of the server (`disk://`), by WebDAV and by the SFTP tree: its files as any drive's, a delete in
/// the trash on the same disk, what is hidden or a link not there, and a read only one refusing each change.
#[test]
fn a_drive_on_a_folder_of_the_server_is_served_as_any() {
    use super::files::tree;
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-scratch")
        .join(format!("dav-disk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("films")).unwrap();
    let folder = folder.canonicalize().unwrap();
    std::fs::write(folder.join("films/one.mp4"), "a film").unwrap();
    std::fs::write(folder.join("films/.secret"), "hidden").unwrap();
    std::fs::write(folder.join("outside.txt"), "outside").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(folder.join("outside.txt"), folder.join("films/link.txt")).unwrap();
    let (context, facade) = setup_with(&format!(
        r#"<moqui-conf><resource-facade><disk-root name="box" path="{path}" read-only="false"/>
            <disk-root name="shelf" path="{path}"/></resource-facade></moqui-conf>"#,
        path = folder.display()
    ));
    moqui_core::resource::disk::install(context.factory()).unwrap();
    let _entered = context.enter();
    user(&facade, "alice");
    let (_, password) = app_password("alice", "Laptop");
    login("alice");
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        for (name, location) in [("Films", "disk://box/films"), ("Shelf", "disk://shelf/films")] {
            service(
                "org.moqui.resource.FileServices.create#Drive",
                &[
                    ("driveName", Value::string(name)),
                    ("storage", Value::string("disk")),
                    ("rootLocation", Value::string(location)),
                ],
            );
        }
    }
    assert_eq!(tree::read("/Films/one.mp4").unwrap(), b"a film");
    assert_eq!(
        tree::open("/Films/one.mp4").unwrap().source.read_at(2, 4).unwrap(),
        b"film"
    );
    tree::make_directory("/Films/New").unwrap();
    tree::write("/Films/New/two.mp4", b"second".to_vec()).unwrap();
    assert_eq!(std::fs::read(folder.join("films/New/two.mp4")).unwrap(), b"second");
    tree::rename("/Films/New/two.mp4", "/Films/three.mp4").unwrap();
    assert!(tree::stat("/Films/.secret").unwrap().is_none());
    assert!(tree::stat("/Films/link.txt").unwrap().is_none());
    assert!(tree::write("/Shelf/new.mp4", b"x".to_vec()).is_err());
    assert!(tree::remove("/Shelf/one.mp4").is_err());
    let _ = ExecutionContext::with_current(|ec| ec.message().clear_errors());
    moqui_core::user::logout().unwrap();

    let alice = Client {
        factory: context.factory(),
        authorization: Some(basic("alice", &password)),
    };
    let base = "/dav/files/alice/Films";
    let listed = alice.send("PROPFIND", &format!("{base}/"), &[("Depth", "1")], "");
    let listed = body(&listed);
    assert!(listed.contains("three.mp4") && listed.contains("one.mp4"), "{listed}");
    for hidden in [".secret", "link.txt", ".trash", folder.to_str().unwrap()] {
        assert!(!listed.contains(hidden), "{hidden}: {listed}");
    }
    let put = alice.send("PUT", &format!("{base}/one.mp4"), &[], "another film");
    assert!(put.status < 300, "{}: {}", put.status, body(&put));
    let part = alice.send("GET", &format!("{base}/one.mp4"), &[("Range", "bytes=8-11")], "");
    assert_eq!((part.status, body(&part).as_str()), (206, "film"));
    assert_eq!(alice.send("DELETE", &format!("{base}/one.mp4"), &[], "").status, 204);
    let trash: Vec<_> = std::fs::read_dir(folder.join("films/.trash"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(std::fs::read(trash[0].path().join("one.mp4")).unwrap(), b"another film");
    let shelf = "/dav/files/alice/Shelf";
    assert_eq!(alice.send("GET", &format!("{shelf}/three.mp4"), &[], "").status, 200);
    assert_eq!(alice.send("PUT", &format!("{shelf}/three.mp4"), &[], "x").status, 403);
    assert_eq!(std::fs::read(folder.join("films/three.mp4")).unwrap(), b"second");
    let _ = std::fs::remove_dir_all(&folder);
}

/// SEC-FIL-86: a PROPFIND that names thousands of properties is answered for the first `MAX_ASKED_PROPS` of them, each
/// once, and a multistatus past `MAX_MULTISTATUS` bytes is refused with 507 rather than held whole.
#[test]
fn a_propfind_answers_a_bounded_list_of_properties_in_a_bounded_body() {
    let mut body = String::from(r#"<?xml version="1.0"?><D:propfind xmlns:D="DAV:" xmlns:X="urn:x"><D:prop>"#);
    body.push_str("<D:getetag/><D:getetag/>");
    for at in 0..5_000 {
        body.push_str(&format!("<X:p{at}/>"));
    }
    body.push_str("</D:prop></D:propfind>");
    let parsed = super::xml::parse(body.as_bytes()).unwrap();
    let super::PropRequest::Some(asked) = super::PropRequest::from_propfind(parsed.as_ref()) else {
        panic!("a prop list");
    };
    assert_eq!(asked.len(), super::MAX_ASKED_PROPS);
    assert_eq!(asked[0], (super::DAV.to_string(), "getetag".to_string()));
    assert_eq!(asked[1], ("urn:x".to_string(), "p0".to_string()));
    let fits = super::multistatus_of(&["<D:response/>".to_string()]);
    assert_eq!(fits.status, 207);
    let past = super::multistatus_of(&["x".repeat(super::MAX_MULTISTATUS)]);
    assert_eq!(past.status, 507);
}

/// What the file services refuse a user is 403 to a client, so it does not take the write for a conflict to try again.
#[test]
fn a_refusal_of_the_file_services_is_a_403() {
    for (error, status) in [
        ("You may not change this file", 403),
        ("Only a manager of the drive changes this folder", 403),
        ("File not found", 404),
        ("already exists", 412),
        ("something else", 409),
    ] {
        assert_eq!(super::status_of_error(error), status, "{error}");
    }
}
