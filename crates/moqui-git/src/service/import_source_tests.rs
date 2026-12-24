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

//! What `import#GitRepository` takes as a source from its caller (plans/archive/Security-Review.md SEC-GIT-01): another
//! repository only with the view right on it, a server directory or another scheme only with `TERMINAL_HOST`, with
//! authorization disabled either only when the call says the source is its own, and a URL only over https to a public
//! address, whoever calls.

use crate::server::tests::{fixture, user, READER};

fn import_source_allowed(id: &str, source: Option<&str>) -> Result<(), String> {
    super::import_source_allowed(id, source, false)
}

#[test]
fn an_import_source_is_checked_for_the_caller() {
    let fixture = fixture("import-source");
    let _entered = fixture.context.enter();
    {
        let _authz = fixture.context.disable_authz();
        user(&fixture.entity, "outsider");
    }
    moqui_core::user::internal_login_user("outsider").unwrap();
    // another repository, with no view right on it
    let other = import_source_allowed("mine", Some("git://theirs")).unwrap_err();
    assert!(other.contains("not found"), "{other}");
    // a directory of the server, and other schemes
    let directory = import_source_allowed("mine", Some("/etc")).unwrap_err();
    assert!(directory.contains("TERMINAL_HOST"), "{directory}");
    assert!(import_source_allowed("mine", Some("file:///etc")).is_err());
    assert!(import_source_allowed("mine", Some("ssh://git@192.0.2.1/x.git")).is_err());
    // URLs: an internal address, plain http, a credential in it
    let internal = import_source_allowed("mine", Some("https://127.0.0.1/x.git")).unwrap_err();
    assert!(internal.contains("internal"), "{internal}");
    assert!(import_source_allowed("mine", Some("https://[::1]:8443/x.git")).is_err());
    assert!(import_source_allowed("mine", Some("http://192.0.2.1/x.git")).is_err());
    assert!(import_source_allowed("mine", Some("https://user:pw@192.0.2.1/x.git")).is_err());
    // a public address is taken, its scheme written in any case
    assert!(import_source_allowed("mine", Some("https://8.8.8.8/x.git")).is_ok());
    assert!(import_source_allowed("mine", Some("HTTPS://8.8.8.8/x.git")).is_ok());
    // no source is the repository's own remoteUrl
    assert!(import_source_allowed("mine", None).is_ok());

    // a reader of every repository may copy another
    moqui_core::user::internal_login_user(READER).unwrap();
    assert!(import_source_allowed("mine", Some("git://theirs")).is_ok());

    // authorization disabled: only a call that says the source is its own takes more than an https URL
    let _authz = fixture.context.disable_authz();
    for source in ["/tmp", "git://theirs", "ssh://git@192.0.2.1/x.git"] {
        let refused = import_source_allowed("mine", Some(source)).unwrap_err();
        assert!(refused.contains("trustedSource"), "{refused}");
        assert!(super::import_source_allowed("mine", Some(source), true).is_ok());
    }
    assert!(super::import_source_allowed("mine", Some("https://127.0.0.1/x.git"), true).is_err());
}
