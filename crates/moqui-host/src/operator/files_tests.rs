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

use std::path::{Path, PathBuf};

use moqui_core::seal::{file, Keeper, Mode, SealConf};
use serde_json::json;

use super::*;

/// The framework of this checkout, whose conf the runtime merges over.
fn framework() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework")
}

/// A runtime of its own with `conf` as its `MoquiConf.xml`, under the system's temporary directory.
fn runtime(label: &str, conf: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-operator-files-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("db")).unwrap();
    std::fs::write(dir.join("MoquiConf.xml"), conf).unwrap();
    // as the factory names it: the seals open in this process are kept by directory, and a Mac's temporary one is a link
    std::fs::canonicalize(dir).unwrap()
}

/// With no server: `status` and `init` over a runtime's dev seal (the rekey off it, with its recovery shares) and
/// `export-seal` run on the files; `unseal`, `init --take-shares` and a listener need the running server and say so.
#[test]
fn the_seal_commands_run_on_the_files_and_the_server_ones_say_they_need_it() {
    moqui_core::seal::methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
    // a test purpose: a production passphrase seal wraps at the server's Argon2 cost, too slow for a test
    let dir = runtime("init", r#"<moqui-conf><instance purpose="test"/></moqui-conf>"#);
    Keeper::open(&file::path_in(&dir), SealConf::with_purpose("dev"))
        .unwrap()
        .start(Mode::Operator)
        .unwrap();
    let files = Files::open_in(dir.clone(), &framework()).unwrap();
    assert_eq!(files.seal_path(), file::path_in(&dir));
    let status = files.call(json!({"command": "status"})).unwrap();
    assert_eq!(status["status"]["method"], "dev");

    let made = files
        .call(json!({"command": "init", "method": "passphrase", "passphrase": "the first passphrase"}))
        .unwrap();
    assert_eq!(made["recovery_shares"].as_array().unwrap().len(), 5, "{made}");
    assert_eq!(made["status"]["method"], "passphrase");
    let on_disk = file::load(&file::path_in(&dir)).unwrap().unwrap();
    assert_eq!(on_disk.method_kind(), "passphrase");
    assert!(on_disk.recovery.is_some());
    assert!(files.call(json!({"command": "export-seal"})).unwrap()["bundle"].is_string());

    for (request, named) in [
        (
            json!({"command": "unseal", "passphrase": "the first passphrase"}),
            "`unseal`",
        ),
        (json!({"command": "init", "take_shares": true}), "`init --take-shares`"),
        (json!({"command": "listeners"}), "`listeners`"),
    ] {
        let refused = files.call(request).unwrap_err().to_string();
        assert!(
            refused.contains(named) && refused.contains("acts on a running server") && refused.contains("moqui"),
            "{refused}"
        );
    }
    // keyring-reset too works on the database, once the loss is accepted
    let reset = |force: bool| {
        let request = json!({"command": "keyring-reset", "name": "all", "force": force});
        let (refused, lines) = super::super::commands::tests::audited(|| files.call(request).unwrap_err());
        // recorded once it is accepted, though the runtime did not open
        let resets = lines.iter().filter(|line| line.contains("keyring-reset all")).count();
        assert_eq!(resets, usize::from(force), "{lines:?}");
        refused.to_string()
    };
    assert!(reset(false).contains("--accept"), "{}", reset(false));
    // it opens the runtime, whose seal is still open in this process from the `init` above, and then the database
    assert!(reset(true).contains("there is no database"), "{}", reset(true));
    // end-links and secret accept work on the runtime's database, which this runtime has none of, and make none
    for request in [
        json!({"command": "end-links", "kinds": ["sessions"], "dry_run": true, "reason": "a restore"}),
        json!({"command": "secret-accept", "name": "all"}),
    ] {
        let (refused, lines) = super::super::commands::tests::audited(|| files.call(request.clone()).unwrap_err());
        let refused = refused.to_string();
        // the accept is recorded though the runtime did not open
        let accepts: Vec<_> = lines.iter().filter(|line| line.contains("secret accept all")).collect();
        assert_eq!(
            accepts.len(),
            usize::from(request["command"] == "secret-accept"),
            "{lines:?}"
        );
        assert!(
            !refused.contains("acts on a running server") && !dir.join("db/embedded/data").exists(),
            "{refused}"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A server answering on the socket the conf names holds the seal: the files are not opened under it, and the refusal
/// names the socket to send to.
#[test]
fn a_server_on_the_confs_socket_keeps_the_files_closed() {
    let dir = runtime("socket", "<moqui-conf/>");
    let socket = dir.join("server.sock");
    std::fs::write(
        dir.join("MoquiConf.xml"),
        format!(
            r#"<moqui-conf><instance purpose="test"/><seal socket="{}"/></moqui-conf>"#,
            socket.display()
        ),
    )
    .unwrap();
    assert!(!answers(&socket));
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    assert!(answers(&socket));
    let Err(refused) = Files::open_in(dir.clone(), &framework()) else {
        panic!("the files opened under a server");
    };
    let refused = refused.to_string();
    assert!(
        refused.contains("a server answers on") && refused.contains(&format!("--socket {}", socket.display())),
        "{refused}"
    );
    let _ = std::fs::remove_dir_all(dir);
}
