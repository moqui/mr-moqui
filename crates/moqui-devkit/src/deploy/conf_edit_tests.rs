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

use moqui_core::context::ComponentInfo;

use super::*;

#[test]
fn a_save_replaces_the_file_whole_and_keeps_its_mode() {
    let dir = std::env::temp_dir().join(format!("moqui-conf-edit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("MoquiConf.xml");
    std::fs::write(&path, "<moqui-conf/>").unwrap();
    // a mode other than a new file's, to see it kept
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    let permissions = std::fs::metadata(&path).unwrap().permissions();
    write_replacing(&path, "<moqui-conf>\n    <instance purpose=\"dev\"/>\n</moqui-conf>\n").unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("purpose=\"dev\""));
    assert_eq!(std::fs::metadata(&path).unwrap().permissions(), permissions);
    // no file of the save is left beside it
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, ["MoquiConf.xml"]);
    assert_eq!(text_hash(&text), text_hash(&text.clone()));
    assert_ne!(text_hash(&text), text_hash("<moqui-conf/>"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A save by a person whose sign-in is not recent is refused with the file as it was, and taken once they signed in again
/// (docs/security/Recent-Auth.md). The one conf file here that can be saved is a component's, in a directory of its own.
#[test]
fn a_save_asks_for_a_recent_sign_in() {
    let dir = std::env::temp_dir().join(format!("moqui-conf-save-{}", std::process::id()));
    let component = dir.join("app");
    std::fs::create_dir_all(dir.join("framework/conf")).unwrap();
    std::fs::create_dir_all(&component).unwrap();
    std::fs::write(dir.join("framework/conf/MoquiDefaultConf.xml"), "<moqui-conf/>").unwrap();
    let path = component.join("MoquiConf.xml");
    std::fs::write(&path, "<moqui-conf/>").unwrap();
    let app = ComponentInfo {
        name: "app".to_string(),
        version: String::new(),
        location: component,
        depends_on: Vec::new(),
        purposes: Vec::new(),
    };
    let context = ExecutionContextFactory::test_context_with_components(
        "<moqui-conf/>",
        moqui_core::service::ServicePools::idle(),
        dir.join("framework"),
        vec![app],
    );
    let entity = moqui_core::testing::open();
    context.factory().set_entity(entity.clone());
    let _entered = context.enter();
    {
        let _authz = context.disable_authz();
        let row = |name: &str, fields: &[(&str, &str)]| {
            let mut row = entity.make_value(name).unwrap();
            for (field, value) in fields {
                row.set(*field, Value::string(*value));
            }
            if name != "moqui.security.UserAccount" {
                row.set("fromDate", moqui_core::user::stamp_value(1_000));
            }
            row.create(&entity).unwrap();
        };
        row(
            "moqui.security.UserAccount",
            &[("userId", "CONF_ADMIN"), ("username", "conf.admin")],
        );
        row(
            "moqui.security.UserGroupMember",
            &[("userId", "CONF_ADMIN"), ("userGroupId", "ADMIN")],
        );
        let grant = [
            ("userGroupPermissionId", "CONF_EDITOR"),
            ("userGroupId", "ADMIN"),
            ("userPermissionId", EDIT_PERMISSION),
        ];
        row("moqui.security.UserGroupPermission", &grant);
    }
    moqui_core::user::internal_login_user("conf.admin").unwrap();
    let text = "<moqui-conf>\n    <instance purpose=\"dev\"/>\n</moqui-conf>\n";
    let save = |minutes_ago: i64| {
        let signed_in = format!("{} CONF_ADMIN", moqui_core::user::now_millis() - minutes_ago * 60_000);
        moqui_core::user::set_session_attribute(moqui_core::user::LAST_AUTH, Some(&signed_in));
        let parameters = BTreeMap::from([
            ("fileIndex".to_string(), Value::string("1")),
            ("text".to_string(), Value::string(text)),
            ("expectedHash".to_string(), Value::string(text_hash("<moqui-conf/>"))),
        ]);
        save_conf_file(&parameters, &entity).unwrap();
        let errors = ExecutionContext::with_current(|ec| ec.message().errors().join("; ")).unwrap_or_default();
        ExecutionContext::with_current(|ec| ec.message().clear_errors());
        errors
    };
    assert!(save(10).contains("Confirm it is you"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "<moqui-conf/>");
    let saved = save(1);
    assert!(!saved.contains("Confirm it is you"), "{saved}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    std::fs::remove_dir_all(&dir).unwrap();
}
