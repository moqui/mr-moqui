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

use super::{dispatch, load_options, parse_load_args, should_load_data, startup_load_flags, LoadFlags};

#[test]
fn runtime_is_found_from_the_start_directory_not_the_executable() {
    let root = std::env::temp_dir().join(format!("moqui-runtime-lookup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let start = root.join("instance");
    let local = start.join("runtime");
    // Nothing there: a new runtime in the start directory, which the server fills with a skeleton.
    std::fs::create_dir_all(&local).unwrap();
    assert_eq!(super::runtime_dir_in(&start), local);
    // The archive layout started in its own directory: the start directory is the runtime.
    std::fs::create_dir_all(start.join("components/base")).unwrap();
    assert_eq!(super::runtime_dir_in(&start), start);
    // runtime in the start directory comes first.
    std::fs::create_dir_all(local.join("components/base")).unwrap();
    assert_eq!(super::runtime_dir_in(&start), local);
    // The desktop app's search still looks beside the executable.
    let archive = root.join("archive");
    std::fs::create_dir_all(archive.join("components/base")).unwrap();
    assert_eq!(
        super::find_runtime_dir(&root.join("elsewhere/runtime"), Some(&archive.join("moqui"))),
        Some(archive.clone())
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn startup_load_honors_all_including_demo() {
    let flags = startup_load_flags(r#"<moqui-conf><tools empty-db-load="all"/></moqui-conf>"#).unwrap();
    assert!(load_options(&flags).data_types.is_empty());
    assert!(should_load_data(0, &flags, true));
    assert!(!should_load_data(1, &flags, true));
}

#[test]
fn startup_load_reads_the_configured_types() {
    let flags = startup_load_flags(r#"<moqui-conf><tools empty-db-load="seed, demo"/></moqui-conf>"#).unwrap();
    assert_eq!(load_options(&flags).data_types, ["seed", "demo"]);
    assert!(should_load_data(0, &flags, true));
    assert!(!should_load_data(1, &flags, true));
}

#[test]
fn load_takes_the_confirmation_of_demo_data() {
    use moqui_core::entity::load_feed::DemoData;
    let confirmed = parse_load_args(&["types=all", "confirmDemoData=true"]).unwrap();
    assert_eq!(load_options(&confirmed).demo_data, DemoData::Confirmed);
    let not_said = parse_load_args(&["types=all"]).unwrap();
    assert_eq!(load_options(&not_said).demo_data, DemoData::Ask);
}

#[test]
fn startup_load_respects_disabled_and_absent_settings() {
    for conf in [
        r#"<moqui-conf><tools empty-db-load="none"/></moqui-conf>"#,
        r#"<moqui-conf><tools empty-db-load=""/></moqui-conf>"#,
        "<moqui-conf><tools/></moqui-conf>",
        "<moqui-conf/>",
    ] {
        let flags = startup_load_flags(conf).unwrap();
        assert!(!should_load_data(0, &flags, true));
    }
}

#[test]
fn explicit_load_keeps_existing_database_and_default_behavior() {
    let flags = LoadFlags::default();
    assert_eq!(load_options(&flags).data_types, ["seed", "seed-initial", "install"]);
    assert!(should_load_data(0, &flags, false));
    assert!(!should_load_data(1, &flags, false));
    let all = parse_load_args(&["types=all"]).unwrap();
    assert!(should_load_data(1, &all, false));
    let components = parse_load_args(&["components=webroot"]).unwrap();
    assert!(should_load_data(1, &components, false));
}

#[test]
fn no_args_start_the_server_and_are_not_called_here() {
    // `dispatch([])` calls `serve` and blocks on the listener. A bad command still names the usage.
    let err = dispatch(["nope"]).unwrap_err();
    assert!(err.message().contains("usage: moqui"), "{err}");
    assert!(!err.message().contains("server not implemented"), "{err}");
}

#[test]
fn unknown_command_names_the_dump_commands() {
    let text = dispatch(["help"]).unwrap().expect("help prints the command list");
    assert!(text.contains("save-db"), "{text}");
    assert!(text.contains("load-save"), "{text}");
    assert!(text.contains("load"), "{text}");
    assert!(text.contains("lint"), "{text}");
    let err = dispatch(["nope"]).unwrap_err();
    let message = err.message();
    assert!(message.contains("usage: moqui"), "{err}");
    assert!(message.contains("moqui help"), "{err}");
    assert!(!message.contains("disableEntityEca"), "{err}");
}

#[test]
fn usage_overview_lists_commands_and_environment() {
    let text = dispatch(["help"]).unwrap().unwrap();
    assert_eq!(dispatch(["--help"]).unwrap().unwrap(), text);
    assert_eq!(dispatch(["-h"]).unwrap().unwrap(), text);
    assert_eq!(dispatch(["-?"]).unwrap().unwrap(), text);
    for needle in [
        "Usage: moqui",
        "save-db",
        "load-save",
        "load",
        "lint",
        "convert",
        "types",
        "test",
        "[component ...]",
        "MOQUI_CONF",
        "moqui_conf__webapp_list__webapp__WEBROOT__http_listen_port",
        "--port",
        "--conf",
        "--no-run-es",
        "-D",
        "serve",
    ] {
        assert!(text.contains(needle), "{needle} missing from {text}");
    }
}

#[test]
fn usage_serve_page_and_a_bad_option_do_not_detach() {
    let text = dispatch(["help", "serve"]).unwrap().unwrap();
    assert_eq!(dispatch(["serve", "--help"]).unwrap().unwrap(), text);
    assert_eq!(dispatch(["serve", "-h"]).unwrap().unwrap(), text);
    assert!(text.contains("moqui.log"), "{text}");
    assert!(text.contains("search log indexes"), "{text}");
    let bogus = dispatch(["serve", "--bogus"]).unwrap_err();
    assert!(bogus.message().contains("unknown option '--bogus'"), "{bogus}");
    assert!(bogus.message().contains("moqui help"), "{bogus}");
    let missing = dispatch(["serve", "--port"]).unwrap_err();
    assert!(missing.message().contains("port"), "{missing}");
}

#[test]
fn usage_load_page_names_the_flags() {
    let text = dispatch(["help", "load"]).unwrap().unwrap();
    assert_eq!(dispatch(["load", "--help"]).unwrap().unwrap(), text);
    assert_eq!(dispatch(["load", "-h"]).unwrap().unwrap(), text);
    assert_eq!(dispatch(["--help", "load"]).unwrap().unwrap(), text);
    for needle in [
        "types",
        "components",
        "location",
        "timeout",
        "raw",
        "disableEntityEca",
        "disableAuditLog",
        "disableFkCreate",
        "disableDataFeed",
    ] {
        assert!(text.contains(needle), "{needle} missing from {text}");
    }
}

#[test]
fn usage_lint_and_types_pages_name_their_modes() {
    let lint = dispatch(["help", "lint"]).unwrap().unwrap();
    assert!(lint.contains("--screens"), "{lint}");
    assert!(lint.contains("--qvt-static"), "{lint}");
    assert!(lint.contains("--groovy"), "{lint}");
    let types = dispatch(["help", "types"]).unwrap().unwrap();
    assert!(types.contains("--out"), "{types}");
    assert_eq!(dispatch(["types", "--help"]).unwrap().unwrap(), types);
}

#[test]
fn usage_test_page_names_the_options() {
    let text = dispatch(["help", "test"]).unwrap().unwrap();
    assert_eq!(dispatch(["test", "--help"]).unwrap().unwrap(), text);
    assert_eq!(dispatch(["test", "-h"]).unwrap().unwrap(), text);
    assert_eq!(dispatch(["--help", "test"]).unwrap().unwrap(), text);
    for needle in [
        "--spec",
        "--feature",
        "--acceptance",
        "--db",
        "none",
        "fresh",
        "snapshot",
        "existing",
        "database: false",
        "--junit",
        "--keep",
        "--log-level",
        "suite.js",
        "dependsOn",
        "test/*.spec.js",
    ] {
        assert!(text.contains(needle), "{needle} missing from {text}");
    }
    let bogus = dispatch(["test", "--bogus"]).unwrap_err();
    assert!(bogus.message().contains("unknown option"), "{bogus}");
    assert!(bogus.message().contains("moqui help test"), "{bogus}");
}

#[test]
fn usage_server_options_do_not_start_the_listener() {
    let missing = dispatch(["--port"]).unwrap_err();
    assert!(missing.message().contains("port"), "{missing}");
    let bogus = dispatch(["--bogus"]).unwrap_err();
    assert!(bogus.message().contains("unknown option '--bogus'"), "{bogus}");
    assert!(bogus.message().contains("moqui help"), "{bogus}");
    let threads = dispatch(["threads=4"]).unwrap_err();
    assert!(threads.message().contains("unknown option 'threads=4'"), "{threads}");
    let dashed = dispatch(["--threads", "4"]).unwrap_err();
    assert!(dashed.message().contains("unknown option '--threads'"), "{dashed}");
    let on_load = dispatch(["load", "--conf", "conf/MoquiProductionConf.xml"]).unwrap_err();
    assert!(on_load.message().contains("load flag"), "{on_load}");
    let before_command = dispatch(["--port", "8081", "save-db"]).unwrap_err();
    assert!(
        before_command.message().contains("unknown option 'save-db'"),
        "{before_command}"
    );
    let help = dispatch(["--port", "8081", "--help"]).unwrap().unwrap();
    assert_eq!(help, dispatch(["help"]).unwrap().unwrap());
    assert_eq!(dispatch(["--port", "8081", "-h"]).unwrap().unwrap(), help);
}

#[test]
fn usage_unknown_topic_points_at_help() {
    let err = dispatch(["help", "nope"]).unwrap_err();
    assert!(err.message().contains("nope"), "{err}");
    assert!(err.message().contains("moqui help"), "{err}");
}

#[test]
fn usage_wrong_arity_names_the_command() {
    let err = dispatch(["save-db"]).unwrap_err();
    assert!(err.message().contains("<cluster-dir>"), "{err}");
    assert!(err.message().contains("moqui help save-db"), "{err}");
    let convert = dispatch(["convert", "--groovy"]).unwrap_err();
    assert!(convert.message().contains("moqui help convert"), "{convert}");
    let lint = dispatch(["lint", "--groovy"]).unwrap_err();
    assert!(lint.message().contains("moqui help lint"), "{lint}");
}

#[test]
fn unknown_load_flag_names_the_flag() {
    let err = dispatch(["load", "nope=1"]).unwrap_err();
    assert!(err.message().contains("unknown load flag nope"), "{err}");
}

#[test]
fn timeout_must_be_an_integer() {
    let err = dispatch(["load", "timeout=soon"]).unwrap_err();
    assert!(err.message().contains("timeout"), "{err}");
}

#[test]
fn missing_types_use_empty_db_defaults() {
    let options = load_options(&LoadFlags::default());
    assert_eq!(options.data_types, ["seed", "seed-initial", "install"]);
    assert!(!options.disable_fk_create);
}

#[test]
fn raw_and_types_parse() {
    let flags = parse_load_args(&[
        "types=seed,seed-initial",
        "raw=true",
        "disableFkCreate=false",
        "components=framework,mantle",
        "timeout=15",
    ])
    .unwrap();
    assert!(flags.raw);
    assert!(!flags.disable_fk_create);
    assert_eq!(flags.timeout_seconds, Some(15));
    assert_eq!(flags.components, ["framework", "mantle"]);
    let options = load_options(&flags);
    assert_eq!(options.data_types, ["seed", "seed-initial"]);
    assert!(options.disable_fk_create);
}

#[test]
fn types_all_clears_the_filter() {
    let flags = parse_load_args(&["types=all"]).unwrap();
    assert!(load_options(&flags).data_types.is_empty());
    let empty = parse_load_args(&["types="]).unwrap();
    assert!(load_options(&empty).data_types.is_empty());
}

#[test]
fn camel_case_flags_are_independent() {
    let flags = parse_load_args(&[
        "disableEntityEca=true",
        "disableAuditLog=yes",
        "disableFkCreate=1",
        "disableDataFeed=y",
    ])
    .unwrap();
    assert!(flags.disable_entity_eca);
    assert!(flags.disable_audit_log);
    assert!(flags.disable_fk_create);
    assert!(flags.disable_data_feed);
    assert!(!flags.raw);
    let options = load_options(&flags);
    assert!(options.disable_fk_create);
}

#[test]
fn lint_groovy_leftover_is_a_process_error() {
    let dir = std::env::temp_dir().join(format!("moqui-lint-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("groovy-leftover.xml");
    std::fs::write(
        &path,
        r#"<services>
                <service verb="groovy" noun="Broken">
                    <actions><set field="x" from="a ?: b"/></actions>
                </service>
            </services>"#,
    )
    .unwrap();
    let err = dispatch(["lint", &path.display().to_string()]).expect_err("lint fails the process");
    assert!(err.to_string().contains("failed lint"), "{err}");
}

#[test]
fn lint_of_a_clean_file_succeeds() {
    let dir = std::env::temp_dir().join(format!("moqui-lint-clean-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("clean.xml");
    std::fs::write(
        &path,
        r#"<services><service verb="clean" noun="Fine"><actions><set field="x" from="a || b"/></actions></service></services>"#,
    )
    .unwrap();
    dispatch(["lint", &path.display().to_string()]).unwrap();
}

/// The services of a crate that is not linked are read, and lint has one line for them and no failure.
#[test]
fn lint_notes_the_services_of_a_crate_that_is_not_linked() {
    let dir = std::env::temp_dir().join(format!("moqui-lint-crate-{}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("elsewhere.xml");
    std::fs::write(
        &path,
        r#"<services>
                <service verb="get" noun="One" type="rust" location="not_linked_here::service::get_one"/>
                <service verb="get" noun="Two" type="rust" location="not_linked_here::service::get_two"/>
            </services>"#,
    )
    .unwrap();
    let runtime = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
    let framework = runtime.join("components/base/framework");
    let options = moqui_core::context::BootOptions {
        artifacts_only: true,
        ..moqui_core::context::BootOptions::default()
    };
    let factory =
        moqui_core::context::ExecutionContextFactory::boot_with_options(&runtime, &framework, options).unwrap();
    let context = factory.new_context();
    let _entered = context.enter();
    let (failures, notes) = moqui_core::service::check_with_notes(&[path]).unwrap();
    assert_eq!(failures, Vec::<String>::new());
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("not_linked_here") && notes[0].contains("2 service(s)"),
        "{notes:?}"
    );
}

#[test]
fn lint_with_no_path_loads_configured_files() {
    // Framework services are not all JavaScript yet, so this may fail. It must not panic.
    let _ = dispatch(["lint"]);
}

struct DirGuard(std::path::PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The main thread's stack declared to the script engine is the stack limit less the arguments and environment above
/// `main` and 1 MiB more, never larger than the real stack; with no limit, or one that would give scripts less than a
/// thread not declared, nothing is declared.
#[cfg(unix)]
#[test]
fn the_main_stack_declared_is_the_limit_less_what_is_above_main() {
    use super::main_stack_size;
    const MIB: usize = 1024 * 1024;
    assert_eq!(main_stack_size(Some(8 * 1024 * 1024), 0), Some(7 * MIB));
    assert_eq!(
        main_stack_size(Some(8 * 1024 * 1024), 2 * MIB),
        Some(5 * MIB),
        "a long environment (Linux)"
    );
    assert_eq!(main_stack_size(None, 0), None, "unlimited");
    assert_eq!(
        main_stack_size(Some(3 * 1024 * 1024), 64 * 1024),
        None,
        "less than 2 MiB left"
    );
    assert_eq!(main_stack_size(Some(512 * 1024), 0), None);
}

/// The sources of the crates the server binary links (the workspace crates less the browser, desktop and mobile
/// clients and the mobile app's plugins, and the dev components), not counting tests: the repository root and each
/// file.
fn server_sources() -> (std::path::PathBuf, Vec<std::path::PathBuf>) {
    const CLIENTS: [&str; 7] = [
        "moqui-browser",
        "moqui-client",
        "moqui-client-tauri",
        "moqui-desktop",
        "moqui-mobile",
        // the phone APK's Android plugins, which only moqui-mobile links
        "tauri-plugin-sim-dialer",
        "tauri-plugin-sim-sms",
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut sources = Vec::new();
    let mut walk = vec![root.join("runtime/components/dev")];
    for entry in std::fs::read_dir(root.join("crates")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !CLIENTS.contains(&name.as_str()) {
            walk.push(path.join("src"));
        }
    }
    while let Some(dir) = walk.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if path.is_dir() {
                if name != "tests" && name != "target" && name != "node_modules" {
                    walk.push(path);
                }
            } else if name.ends_with(".rs")
                && name != "tests.rs"
                && !name.ends_with("_tests.rs")
                && name != "testnet.rs"
            {
                sources.push(path);
            }
        }
    }
    assert!(sources.len() > 1000, "the sources were found: {}", sources.len());
    (root, sources)
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-1.4.1 and v5.0.0-1.4.3 (docs/security/proofs/V1-Encoding-and-Sanitization.md),
/// in-process: the server is safe Rust but for a few named sites. In the sources of the crates the server binary links
/// (the workspace crates less the browser, desktop and mobile clients, and the dev components), not counting tests,
/// `unsafe` code is in exactly the files listed here, as many times each, and each site says why it holds in a
/// `// SAFETY:` comment just above it: detaching the process and the systemd clock (`libc` calls), `moqui test`'s
/// effective uid, the root key's page locked out of swap (`mlock`, Linux), the embedded Postgres handle's one drop, the
/// MySQL driver's connection, a leaked box its streaming
/// result borrows and that only `Drop` frees, the operator socket's inherited descriptor (sealed start), and the ML
/// engine's read-only map of a GGUF file (moqui-ml `weights/gguf.rs`, sound while the file is not written in place,
/// which the model store never does), the two Windows calls that read a model file's id and its volume's file system
/// (moqui-ml-meta `store/checked.rs`, built only for Windows), the one that reads its free memory
/// (`hardware/windows.rs`, built only for Windows), the one that gives a file's reader a closed output
/// (`process/apart.rs`, built only for Windows), the two that read and set the console's mode, for a secret
/// typed with no echo (`echo.rs`, built only for Windows), the five that hold a
/// pipeline step's processes in a job object and end them with it (moqui-git `ci/runner/job_object.rs`, built only for
/// Windows); and the
/// vault crate's browser module (`wasm.rs`, built only to wasm32, not into the server), the pointers its worker passes. Everywhere else the compiler bounds-checks every buffer and string (1.4.1)
/// and ownership frees each allocation once with no reference left to it (1.4.3), and a new `unsafe` fails this test
/// until it is reviewed and listed. It does not prove the listed sites right, nor cover the dependencies' unsafe code or
/// the C of aws-lc; the script engine, quickjs-oxide, forbids `unsafe_code` in its own workspace lints (not read here).
#[test]
fn the_server_has_unsafe_code_only_at_the_listed_reviewed_sites() {
    let listed: std::collections::BTreeMap<&str, usize> = [
        // SO_PEERCRED writes a sized ucred on a borrowed open socket. FICLONE borrows both open files.
        // statvfs receives a zeroed C result structure and a checked, NUL-terminated path.
        ("crates/moqui-code/src/exec/mod.rs", 1),
        ("crates/moqui-code/src/reflink.rs", 3),
        ("crates/moqui-core/src/seal/memory.rs", 1),
        ("crates/moqui-drivers/src/embedded.rs", 1),
        ("crates/moqui-drivers/src/mysql.rs", 4),
        ("crates/moqui-git/src/ci/runner/job_object.rs", 5),
        ("crates/moqui-helper/src/process/apart.rs", 1),
        ("crates/moqui-host/src/detach.rs", 3),
        ("crates/moqui-host/src/echo.rs", 2),
        ("crates/moqui-host/src/operator/socket.rs", 1),
        ("crates/moqui-host/src/systemd_notify.rs", 1),
        ("crates/moqui-host/src/test_cmd/interrupt.rs", 1),
        ("crates/moqui-ml-meta/src/hardware/windows.rs", 1),
        ("crates/moqui-ml-meta/src/store/checked.rs", 2),
        ("crates/moqui-ml/src/weights/gguf.rs", 1),
        ("crates/moqui-vault/src/wasm.rs", 5),
    ]
    .into_iter()
    .collect();
    let (root, sources) = server_sources();

    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut found: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for path in &sources {
        let text = std::fs::read_to_string(path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let shown = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        for (at, line) in lines.iter().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let bytes = code.as_bytes();
            let mut sites = 0;
            for (start, _) in code.match_indices("unsafe") {
                let end = start + "unsafe".len();
                if (start > 0 && word(bytes[start - 1])) || bytes.get(end).is_some_and(|byte| word(*byte)) {
                    continue;
                }
                let after = code[end..].trim_start();
                let attribute = code[..start].trim_end().ends_with("#[") && after.starts_with('(');
                if attribute
                    || after.starts_with('{')
                    || ["fn ", "impl ", "impl<", "extern ", "trait "]
                        .iter()
                        .any(|keyword| after.starts_with(keyword))
                {
                    sites += 1;
                }
            }
            if code.contains("unsafe_code") {
                sites += 1;
            }
            if sites == 0 {
                continue;
            }
            let reasoned = lines[at.saturating_sub(8)..=at]
                .iter()
                .any(|above| above.contains("// SAFETY:"));
            assert!(reasoned, "{shown}:{} has no SAFETY comment: {line}", at + 1);
            *found.entry(shown.clone()).or_default() += sites;
        }
    }
    let found: std::collections::BTreeMap<&str, usize> = found.iter().map(|(path, n)| (path.as_str(), *n)).collect();
    assert_eq!(found, listed, "unsafe code in the server's crates");
}

/// ASVS v5.0.0-11.5.2 (docs/security/proofs/V11-Cryptography.md): when the operating system has no random bytes to give, a
/// key, a nonce or a token is not made. In the server's sources no call drops the random source's error and goes on with
/// the zeros it was to fill: the media key of a call was made so. A heuristic on the text of the call.
#[test]
fn a_failure_of_the_random_source_is_never_ignored() {
    let (root, sources) = server_sources();
    let (mut calls, mut ignored) = (0, Vec::new());
    for path in sources {
        let text = std::fs::read_to_string(&path).unwrap();
        for (at, line) in text.lines().enumerate() {
            let line = line.trim_start();
            if line.starts_with("//") || !line.contains("getrandom::fill(") {
                continue;
            }
            calls += 1;
            if line.starts_with("let _ =") || line.contains(").ok();") {
                let path = path.strip_prefix(&root).unwrap_or(&path);
                ignored.push(format!("{}:{}", path.display(), at + 1));
            }
        }
    }
    assert!(calls > 30, "the calls were found: {calls}");
    assert_eq!(ignored, Vec::<String>::new());
}

/// ASVS v5.0.0-11.2.4 for the framework's scripts: the hash of a code or a token somebody sent is compared with
/// `System.secretEquals`, in constant time, never with `===` or `==`. In the scripts of the framework's services, a line
/// that compares an operand named for one (`codeHash`, `tokenHash`, `verifierHash`, `singleUseCodeHash(...)`,
/// `passSsoHandoffId`) with anything but null, true or false is named. A heuristic on names, as the one for Rust
/// below; the components' scripts are theirs to check.
#[test]
fn a_script_compares_the_hash_of_a_secret_with_secret_equals() {
    const NAMES: [&str; 5] = [
        "codehash",
        "tokenhash",
        "verifierhash",
        "singleusecodehash(",
        "passssohandoffid",
    ];
    let services = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/service/org/moqui");
    // whether a line compares something with anything but null, true or false
    let compares = |line: &str| {
        ["==", "!="].iter().any(|operator| {
            line.match_indices(operator).any(|(at, _)| {
                let right = line[at + 2..].trim_start_matches('=').trim_start();
                !["null", "undefined", "true", "false"]
                    .iter()
                    .any(|word| right.starts_with(word))
            })
        })
    };
    let mut walk = vec![services.clone()];
    let (mut files, mut found) = (0, Vec::new());
    while let Some(dir) = walk.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk.push(path);
                continue;
            }
            if !path.extension().is_some_and(|e| e == "js" || e == "xml") {
                continue;
            }
            files += 1;
            let name = path.strip_prefix(&services).unwrap().display().to_string();
            for (at, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
                let lower = line.to_lowercase();
                if compares(&lower) && NAMES.iter().any(|n| lower.contains(n)) {
                    found.push(format!("{name}:{}: {}", at + 1, line.trim()));
                }
            }
        }
    }
    assert!(files > 100, "the scripts were found: {files}");
    assert_eq!(found, Vec::<String>::new());
}

/// Sealed-Secrets §3.6 "constant time": a secret, MAC, digest, signature or token is compared with `subtle`,
/// `Mac::verify_slice` or `moqui_lib::codec::constant_time_eq`, never with `==` or `!=`, which stop at the first byte
/// that differs. In the server's sources (as [`server_sources`]), an `==` or `!=` with an operand named for one (a word
/// `secret`, `token`, `mac`, `digest`, `signature`, `sig`, `hmac`, `verifier` or `challenge`) is counted, except against
/// a literal, a constant, a length or a `Token::` kind. Each file's count is listed: the sites there were read and
/// compare no secret a caller can probe (a transaction's frame token, a public certificate digest, a value already
/// verified under its MAC, a test fake). A new site fails until it is changed to a constant-time compare or read and
/// listed. A heuristic, it does not prove the absence of a timing leak; scripts use `System.secretEquals`.
#[test]
fn a_secret_is_compared_in_constant_time_or_the_site_is_listed() {
    let listed: std::collections::BTreeMap<&str, usize> = [
        // Local content identities for allocation reuse, staged builds and registered coordinator versions.
        ("crates/moqui-code/src/compute/kube.rs", 3),
        ("crates/moqui-code/src/compute/process.rs", 3),
        ("crates/moqui-code/src/device_host.rs", 1),
        ("crates/moqui-code/src/durable.rs", 2),
        ("crates/moqui-code/src/improve/mod.rs", 3),
        // ids and transaction or frame tokens, not secrets
        ("crates/moqui-core/src/edge/signal.rs", 1),
        ("crates/moqui-core/src/service/call.rs", 1),
        ("crates/moqui-core/src/service/user_keys.rs", 1),
        ("crates/moqui-entity/src/entity/cache/tx.rs", 1),
        ("crates/moqui-entity/src/entity/find.rs", 2),
        ("crates/moqui-entity/src/transaction/manager.rs", 1),
        ("crates/moqui-entity/src/transaction/shapes.rs", 1),
        ("crates/moqui-instance/src/rotate/claim.rs", 2),
        ("crates/moqui-lib/src/geo/overlay/wkt.rs", 1),
        ("crates/moqui-report/src/patterns.rs", 2),
        ("crates/moqui-tui/src/components/code.rs", 1),
        // the id of the image placeholder token in a prompt (Qwen4 vision), not a secret
        ("crates/moqui-ml/src/ops/qwen4/vision/mod.rs", 2),
        // A downloaded file's checksum against the published SHA-256 in the model catalog.
        ("crates/moqui-ml-meta/src/store/shared.rs", 1),
        // the images the container runtime has, by the public digest of each
        ("crates/moqui-instance/src/lifecycle.rs", 1),
        // the channel secrets the attached radio reports against the bridge's own, to choose or check a slot; nobody is let in
        // by it
        ("crates/moqui-channels/src/mesh/drivers/meshcore.rs", 3),
        // a content digest that tells a changed script or form row apart (dev-aide)
        ("runtime/components/dev/dev-aide/src/dbform.rs", 1),
        ("runtime/components/dev/dev-aide/src/local_run.rs", 1),
        // names of secrets, not their values (the chat bridges' webhook digest header, kept out of the queued copy)
        ("crates/moqui-core/src/service/chat_bridge_edge.rs", 1),
        ("crates/moqui-core/src/service/chat_bridge_web.rs", 1),
        ("crates/moqui-host/src/manage_link/commands.rs", 2),
        ("crates/moqui-instance/src/provision.rs", 1),
        ("crates/moqui-instance/src/rotate/mod.rs", 1),
        ("crates/moqui-lib/src/docker/spec.rs", 4),
        // The entity linter compares the audit-hmac configuration flags, never a MAC or its key.
        ("crates/moqui-devkit/src/entity_lint/rules.rs", 1),
        // the token of a wake endpoint against the one stored before, both in the save of who administers agents
        ("crates/moqui-llm/src/agent_watch/endpoint.rs", 1),
        // public digests: a static file's, an ACME challenge's, a pinned certificate's; a DAV lock token
        ("crates/moqui-core/src/screen/static_files.rs", 1),
        ("crates/moqui-dav/src/dav/locks.rs", 1),
        ("crates/moqui-host/src/acme/challenge.rs", 1),
        ("crates/moqui-host/src/acme/check.rs", 1),
        ("crates/moqui-host/src/acme/mod.rs", 1),
        ("crates/moqui-lib/src/tls_pin.rs", 1),
        // an OpenID subject; a value checked after its MAC verified (MCP state); the mail client's own cached tokens
        ("crates/moqui-host/src/sso.rs", 1),
        ("crates/moqui-llm/src/mcp/state.rs", 1),
        ("crates/moqui-mail/src/implementation.rs", 1),
        ("crates/moqui-mail/src/oauth.rs", 2),
        ("crates/moqui-mail/src/sync.rs", 2),
        // a secret against its own encoded form, to scrub both from a text (the iMessage adapter's errors)
        ("crates/moqui-channels/src/bluebubbles/mod.rs", 1),
        // test fakes of a registry, of mail and OAuth servers and of a mesh radio
        ("crates/moqui-lib/src/docker/fake.rs", 2),
        ("crates/moqui-mesh/src/fake/radio.rs", 1),
        ("crates/moqui-mail/src/fake_servers.rs", 4),
    ]
    .into_iter()
    .collect();
    let (root, sources) = server_sources();
    let class = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '(' | ')' | '&' | '*');
    let starts = |c: char| c.is_ascii_alphabetic() || c == '_';
    let left_operand = |text: &str| -> String {
        let text = text.trim_end();
        let run_start = text
            .char_indices()
            .rev()
            .take_while(|(_, c)| class(*c))
            .last()
            .map_or(text.len(), |(at, _)| at);
        let run = &text[run_start..];
        run.find(starts).map_or(String::new(), |at| run[at..].to_string())
    };
    let right_operand = |text: &str| -> String {
        let text = text.trim_start().trim_start_matches(['&', '*']);
        if !text.starts_with(starts) {
            return String::new();
        }
        text.chars().take_while(|c| class(*c)).collect()
    };
    const WORDS: [&str; 9] = [
        "secret",
        "secrets",
        "token",
        "mac",
        "digest",
        "signature",
        "sig",
        "hmac",
        "verifier",
    ];
    let sensitive = |operand: &str| {
        let words: Vec<String> = operand
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let Some(last) = words.last() else { return false };
        if ["len", "kind", "count", "empty"].contains(&last.as_str()) {
            return false;
        }
        words
            .iter()
            .any(|word| WORDS.contains(&word.as_str()) || word == "challenge")
    };
    let constant = |operand: &str| {
        operand.contains("Token::")
            || operand.split(['.', ':']).any(|part| {
                let part = part.split('[').next().unwrap_or("");
                part.len() > 1
                    && part.starts_with(|c: char| c.is_ascii_uppercase())
                    && part
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            })
    };
    let literal = |rest: &str| {
        ["\"", "b\"", "None", "Some(", "'", "true", "false", "[", "&[", "null"]
            .iter()
            .any(|start| rest.starts_with(start))
            || rest.starts_with(|c: char| c.is_ascii_digit())
    };
    let mut found: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut sites = Vec::new();
    for path in &sources {
        let text = std::fs::read_to_string(path).unwrap();
        let shown = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        for (at, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let bytes = code.as_bytes();
            for index in 0..bytes.len().saturating_sub(1) {
                let pair = &bytes[index..index + 2];
                if (pair != b"==" && pair != b"!=")
                    || (index > 0 && matches!(bytes[index - 1], b'=' | b'!' | b'<' | b'>'))
                    || bytes.get(index + 2) == Some(&b'=')
                {
                    continue;
                }
                let (left, right) = (left_operand(&code[..index]), right_operand(&code[index + 2..]));
                let rest = code[index + 2..].trim_start();
                if !(sensitive(&left) || sensitive(&right))
                    || literal(rest)
                    || constant(&left)
                    || constant(&right)
                    || rest.contains("Token::")
                    || left.ends_with("is_some()")
                    || left.ends_with(".len()")
                    || right.ends_with(".len()")
                {
                    continue;
                }
                *found.entry(shown.clone()).or_default() += 1;
                sites.push(format!("{shown}:{}: {}", at + 1, code.trim()));
            }
        }
    }
    let found: std::collections::BTreeMap<&str, usize> = found.iter().map(|(path, n)| (path.as_str(), *n)).collect();
    assert_eq!(
        found,
        listed,
        "== or != on a secret-named operand:\n{}",
        sites.join("\n")
    );
}

/// SEC-CLI-114: `save-db` takes `--recipient <age1...>` and `load-save` `--identity <file>` (or `=`), the identity
/// file's text read; nothing else follows their two paths.
#[test]
fn save_db_and_load_save_take_their_backup_key_option() {
    let args = |items: &[&str]| items.iter().map(|item| (*item).to_string()).collect::<Vec<_>>();
    assert_eq!(super::backup_key_option("save-db", &[]).unwrap(), None);
    assert_eq!(
        super::backup_key_option("save-db", &args(&["--recipient", "age1x"])).unwrap(),
        Some("age1x".to_string())
    );
    assert_eq!(
        super::backup_key_option("save-db", &args(&["--recipient=age1y"])).unwrap(),
        Some("age1y".to_string())
    );
    assert!(super::backup_key_option("save-db", &args(&["--identity", "k"])).is_err());
    assert!(super::backup_key_option("load-save", &args(&["--recipient", "age1x"])).is_err());
    assert!(super::backup_key_option("load-save", &args(&["--identity", "a", "b"])).is_err());
    let file = std::env::temp_dir().join(format!("moqui-identity-{}.txt", std::process::id()));
    std::fs::write(&file, "# public key: age1x\nAGE-SECRET-KEY-1X\n").unwrap();
    let path = file.display().to_string();
    assert_eq!(
        super::backup_key_option("load-save", &args(&["--identity", &path])).unwrap(),
        Some("# public key: age1x\nAGE-SECRET-KEY-1X\n".to_string())
    );
    let _ = std::fs::remove_file(&file);
    assert!(
        super::backup_key_option("load-save", &args(&["--identity", &path])).is_err(),
        "a missing file"
    );
}

/// The `Listening on` line names the address clients use: HTTP's while it is bound, as before (`moqui serve`, the desktop
/// app's node and the restart test parse it as a socket address); with HTTP off (port 0), HTTPS's as a URL; else none.
#[test]
fn the_listening_line_names_http_then_https_then_none() {
    let at = |text: &str| text.parse::<std::net::SocketAddr>().unwrap();
    assert_eq!(
        super::listening_text(at("127.0.0.1:8080"), Some(at("0.0.0.0:8443"))),
        "127.0.0.1:8080"
    );
    assert_eq!(
        super::listening_text(at("127.0.0.1:0"), Some(at("0.0.0.0:8443"))),
        "https://0.0.0.0:8443"
    );
    assert_eq!(
        super::listening_text(at("127.0.0.1:0"), None),
        "no web address: HTTP is off and HTTPS is not bound"
    );
}

/// Secret handles (plans/archive/Sealed-Secrets.md §3.1, S4): the server's own code reads a secret conf attribute by its handle
/// (`conf_env::secret`, `secret_set`, `factory.secret`: a `Zeroizing` value the seal's store answers), not as a `String`
/// through the conf shim. A call of `setting`, `setting_or_property` or `conf_value` whose selector, a literal or a
/// `const` of the same file (else one of one value across the sources), names an attribute the conf marks secret, or
/// one secret by its name, is a site listed here with why; a new one fails this test. A listed file may have fewer.
#[test]
fn a_secret_is_read_by_its_handle_or_the_site_is_listed() {
    let listed: std::collections::BTreeMap<&str, usize> = [
        // the session key's fingerprint, compared with the live members' (Sealed-Secrets S2 makes it a keyring check)
        ("crates/moqui-core/src/cluster/mod.rs", 1),
    ]
    .into_iter()
    .collect();
    let (root, sources) = server_sources();
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let consts_in = |text: &str| -> std::collections::BTreeMap<String, String> {
        let mut found = std::collections::BTreeMap::new();
        for line in text.lines() {
            let Some(rest) = line.trim_start().split("const ").nth(1) else {
                continue;
            };
            let Some((name, value)) = rest.split_once(": &str = \"") else {
                continue;
            };
            if let Some((value, _)) = value.split_once('"') {
                found.insert(name.trim().to_string(), value.to_string());
            }
        }
        found
    };
    let texts: Vec<(std::path::PathBuf, String)> = sources
        .iter()
        .map(|path| (path.clone(), std::fs::read_to_string(path).unwrap_or_default()))
        .collect();
    let mut global: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> = Default::default();
    for (_, text) in &texts {
        for (name, value) in consts_in(text) {
            global.entry(name).or_default().insert(value);
        }
    }
    let mut found: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (path, text) in &texts {
        let local = consts_in(text);
        for (at, _) in text.match_indices('(') {
            let before = &text[..at];
            let call = before.rsplit(|c: char| !ident(c)).next().unwrap_or("");
            if !["setting", "setting_or_property", "conf_value"].contains(&call) {
                continue;
            }
            let arg = text[at + 1..].trim_start().trim_start_matches('&');
            let selector = if let Some(literal) = arg.strip_prefix('"') {
                literal.split('"').next().unwrap_or("").to_string()
            } else {
                let path_text: String = arg.chars().take_while(|c| ident(*c) || *c == ':').collect();
                let name = path_text.rsplit("::").next().unwrap_or("");
                match (local.get(name), global.get(name)) {
                    (Some(value), _) => value.clone(),
                    (None, Some(values)) if values.len() == 1 => values.iter().next().cloned().unwrap_or_default(),
                    _ => continue,
                }
            };
            if !selector.contains('@') || !moqui_core::context::conf_env::selector_secret(&selector) {
                continue;
            }
            let file = path
                .strip_prefix(&root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            let line = text[..at].matches('\n').count() + 1;
            found
                .entry(file)
                .or_default()
                .push(format!("{line}: {call}({selector})"));
        }
    }
    let unlisted: Vec<String> = found
        .iter()
        .filter(|(file, sites)| listed.get(file.as_str()).is_none_or(|count| sites.len() > *count))
        .map(|(file, sites)| format!("{file}: {}", sites.join(", ")))
        .collect();
    assert!(
        unlisted.is_empty(),
        "a secret read as a String through the conf shim; read it by its handle (conf_env::secret), or list the site \
         with why: {unlisted:#?}"
    );
}
