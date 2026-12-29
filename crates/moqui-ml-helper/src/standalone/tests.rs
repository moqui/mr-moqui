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

//! The standalone helper: its settings, the scripts in the binary, `pull` against an HTTPS server on loopback (resumed,
//! a mismatch refused), and the serve mode from its settings answering on loopback.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_ml_meta::store::download::Download;
use moqui_ml_meta::store::sha256_file;
use moqui_ml_proto::message::DeviceInfo;
use moqui_ml_proto::types::DeviceKind;
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};

use super::http::Https;
use super::settings::{self, Flags};
use super::*;
use crate::api::{run, Limits, Setup};
use crate::serve::tests::{safetensors, scratch, EMBED};

/// A test's own directory, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn flags() -> Flags {
    Flags::default()
}

#[test]
fn settings_read_their_defaults_their_paths_in_the_files_directory_and_the_flags_over_them() {
    // nothing given: the models in ./models, every default the server's conf has
    let none = settings::parse("", Path::new("."), &flags()).unwrap();
    assert_eq!(none.engine.models_location, std::path::absolute("models").unwrap());
    assert_eq!(none.engine.device, DeviceKind::Auto);
    assert_eq!(
        (
            none.engine.max_concurrent,
            none.engine.max_memory_mb,
            none.engine.idle_unload_minutes
        ),
        (4, 0, 120)
    );
    assert_eq!(none.parked_mb, moqui_ml_meta::catalog::DEFAULT_PARKED_MB);
    assert!(none.models.is_empty() && none.scripts.is_none() && none.listen.is_none());

    let text = r#"
        models-location = "models"
        model-roots = ["/srv/more"]
        device = "cuda:1"
        threads = 6
        max-concurrent = "auto"
        max-memory-mb = 8192
        idle-unload-minutes = 5
        call-timeout-seconds = 900
        parked-mb = 4096
        listen = "127.0.0.1:8090"
        keys = "keys.txt"
        tls-cert = "/etc/tls/cert.pem"
        tls-key = "key.pem"
        scripts = "ml"
        catalogs = ["mine.json"]

        [[model]]
        id = "qwen3-4b-q4_k_m"
        context-length = 8192
        device = "cpu"
        dtype = "bf16"
        files-location = "/mnt/big/qwen3-4b"
        settings = { temperature = 0.5, top_k = 20 }

        [[model]]
        id = "qwen3-embedding-0.6b"
    "#;
    let base = Path::new("/etc/helper");
    let read = settings::parse(text, base, &flags()).unwrap();
    assert_eq!(read.engine.models_location, PathBuf::from("/etc/helper/models"));
    assert_eq!(read.engine.model_roots, [PathBuf::from("/srv/more")]);
    assert_eq!(read.engine.device, DeviceKind::Cuda(1));
    assert_eq!(
        (
            read.engine.threads,
            read.engine.max_concurrent,
            read.engine.max_memory_mb,
            read.engine.idle_unload_minutes
        ),
        (6, 0, 8192, 5)
    );
    assert_eq!(read.engine.call_timeout, std::time::Duration::from_secs(900));
    assert_eq!(read.parked_mb, 4096);
    assert_eq!(read.listen.as_deref(), Some("127.0.0.1:8090"));
    assert_eq!(read.keys, Some(PathBuf::from("/etc/helper/keys.txt")));
    assert_eq!(read.tls_cert, Some(PathBuf::from("/etc/tls/cert.pem")));
    assert_eq!(read.tls_key, Some(PathBuf::from("/etc/helper/key.pem")));
    assert_eq!(read.scripts, Some(PathBuf::from("/etc/helper/ml")));
    assert_eq!(read.catalogs, [PathBuf::from("/etc/helper/mine.json")]);
    let ids: Vec<&str> = read.models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["qwen3-4b-q4_k_m", "qwen3-embedding-0.6b"]);
    let own = &read.models[0].own;
    assert_eq!(own.context_length, Some(8192));
    assert_eq!(own.device(), Ok(Some(DeviceKind::Cpu)));
    // merged over the entry's as the server merges a row's
    assert_eq!(
        own.merged(&json!({"temperature": 0.7, "top_p": 0.8})),
        json!({"temperature": 0.5, "top_p": 0.8, "top_k": 20, "max_tokens": 8192, "dtype": "bf16"})
    );
    assert_eq!(read.models[0].files_location, Some(PathBuf::from("/mnt/big/qwen3-4b")));

    // the flags over the file: their paths are the current directory's, a --model adds to the file's
    let over = Flags {
        models: Some(PathBuf::from("/data/models")),
        model: vec!["qwen3-embedding-0.6b".to_string(), "qwen3-1.7b-q8_0".to_string()],
        device: Some("cpu".to_string()),
        max_memory_mb: Some("1024".to_string()),
        max_concurrent: Some("2".to_string()),
        ..flags()
    };
    let read = settings::parse(text, base, &over).unwrap();
    assert_eq!(read.engine.models_location, PathBuf::from("/data/models"));
    assert_eq!(read.engine.device, DeviceKind::Cpu);
    assert_eq!((read.engine.max_concurrent, read.engine.max_memory_mb), (2, 1024));
    assert_eq!(read.models.len(), 3);

    // a --config given relative to the current directory: what it names relative to itself is in its directory
    let dir = Scratch(scratch("standalone-relative"));
    std::fs::write(
        dir.0.join("helper.toml"),
        "keys = \"keys.txt\"\ncatalogs = [\"mine.json\"]\n[[model]]\nid = \"a\"\nfiles-location = \"disk/a\"\n",
    )
    .unwrap();
    let up: PathBuf = std::env::current_dir()
        .unwrap()
        .components()
        .skip(1)
        .map(|_| "..")
        .collect();
    let relative = up.join(dir.0.strip_prefix("/").unwrap()).join("helper.toml");
    assert!(relative.is_relative());
    let read = settings::read(&Flags {
        config: Some(relative),
        ..flags()
    })
    .unwrap();
    assert_eq!(read.keys, Some(dir.0.join("keys.txt")));
    assert_eq!(read.catalogs, [dir.0.join("mine.json")]);
    assert_eq!(read.models[0].files_location, Some(dir.0.join("disk/a")));
    assert_eq!(read.engine.models_location, dir.0.join("models"));
}

/// A line of the sample settings with its setting taken out of its comment: `# name = value` and `# [[model]]`.
fn uncommented(line: &str) -> &str {
    match line.strip_prefix("# ") {
        Some(rest)
            if rest == "[[model]]"
                || rest.split_once(" = ").is_some_and(|(name, _)| {
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                }) =>
        {
            rest
        }
        _ => line,
    }
}

#[test]
fn the_sample_settings_of_a_download_read_as_they_are_and_with_every_setting_set() {
    // helper.sample.toml, the helper.toml of the helper's downloads (./moq archive --ml-helper-downloads)
    let sample = include_str!("../../helper.sample.toml");
    let base = Path::new("/srv/helper");
    let read = settings::parse(sample, base, &flags()).unwrap();
    assert_eq!(read.engine.models_location, PathBuf::from("/srv/helper/models"));
    assert_eq!(read.engine.device, DeviceKind::Auto);
    assert_eq!(read.listen.as_deref(), Some("127.0.0.1:8090"));
    assert!(read.models.is_empty() && read.keys.is_none() && read.tls_cert.is_none());

    // every setting it shows in a comment is one the helper takes, and its models are the framework catalog's
    let all = sample.lines().map(uncommented).collect::<Vec<_>>().join("\n");
    let read = settings::parse(&all, base, &flags()).unwrap_or_else(|error| panic!("{error}\n{all}"));
    assert_eq!(read.keys, Some(PathBuf::from("/srv/helper/keys.txt")));
    assert_eq!(
        (read.tls_cert, read.tls_key),
        (
            Some(PathBuf::from("/srv/helper/cert.pem")),
            Some(PathBuf::from("/srv/helper/key.pem"))
        )
    );
    assert_eq!(read.engine.model_roots, [PathBuf::from("/mnt/big/models")]);
    let ids: Vec<&str> = read.models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["qwen3-4b-q4_k_m", "qwen3-embedding-0.6b"]);
    let catalog: Json = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml/catalog.json"),
        )
        .unwrap(),
    )
    .unwrap();
    for id in ids {
        assert!(
            catalog["models"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["id"] == id),
            "{id} is not in the framework's catalog"
        );
    }
}

#[test]
fn a_setting_not_known_or_that_does_not_read_is_refused_naming_it() {
    for (text, why) in [
        ("modelslocation = \"m\"", "unknown field"),
        ("engine = \"burn\"", "unknown field"),
        ("device = \"gpu7\"", "device"),
        ("max-concurrent = 0", "max-concurrent"),
        ("max-concurrent = \"many\"", "max-concurrent"),
        ("[[model]]\nid = \"a\"\n[[model]]\nid = \"a\"", "named twice"),
        ("[[model]]\nid = \"a\"\ndevice = \"warp\"", "model a"),
        ("[[model]]\nid = \"a\"\nsettings = 3", "settings"),
        ("[[model]]\nid = \"a\"\ncolour = \"red\"", "unknown field"),
        ("models-location = ", ""),
    ] {
        let error = settings::parse(text, Path::new("/"), &flags()).expect_err(text);
        assert!(error.contains(why), "{text}: {error}");
    }
    let bad_flag = Flags {
        max_memory_mb: Some("lots".to_string()),
        ..flags()
    };
    assert!(settings::parse("", Path::new("/"), &bad_flag)
        .unwrap_err()
        .contains("max-memory-mb"));
}

#[test]
fn the_framework_scripts_and_catalog_are_carried_and_written_out_once() {
    // exactly the framework's ml/ directory's scripts and data
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    for name in [
        "catalog.json",
        "chat.js",
        "qwen4.js",
        "qwen3_embed.js",
        "lib/transformer.js",
        "lib/chat_text.js",
    ] {
        let carried = scripts::files().iter().find(|(path, _)| *path == name);
        let on_disk = std::fs::read(source.join(name)).unwrap();
        assert_eq!(carried.map(|(_, bytes)| *bytes), Some(on_disk.as_slice()), "{name}");
    }
    assert!(scripts::files().iter().any(|(path, _)| path.starts_with("lib/codec/")));
    let catalog = scripts::catalog().unwrap();
    for id in ["qwen3-embedding-0.6b", "qwen3-1.7b-q8_0", "qwen3-4b-q4_k_m"] {
        assert!(catalog.get(id).is_some(), "{id}");
    }

    let dir = Scratch(scratch("standalone-scripts"));
    let models = dir.0.join("models");
    std::fs::create_dir_all(&models).unwrap();
    let places = [models.join(".scripts")];
    let written = scripts::write_out(&places).unwrap();
    assert_eq!(written, models.join(".scripts").join(format!("ml-{}", scripts::hash())));
    assert_eq!(
        std::fs::read(written.join("lib/transformer.js")).unwrap(),
        std::fs::read(source.join("lib/transformer.js")).unwrap()
    );
    let made = std::fs::metadata(written.join("chat.js")).unwrap().modified().unwrap();
    assert_eq!(
        scripts::write_out(&places).unwrap(),
        written,
        "the same directory again"
    );
    assert_eq!(
        std::fs::metadata(written.join("chat.js")).unwrap().modified().unwrap(),
        made,
        "not written again"
    );
    // a copy changed by hand, or with a file added, is written again
    std::fs::write(written.join("chat.js"), "changed").unwrap();
    std::fs::write(written.join("extra.js"), "added").unwrap();
    scripts::write_out(&places).unwrap();
    assert_eq!(
        std::fs::read(written.join("chat.js")).unwrap(),
        std::fs::read(source.join("chat.js")).unwrap()
    );
    assert!(!written.join("extra.js").exists());

    // a catalog entry's script is found there; another component's, or one leaving it, is not
    assert_eq!(
        script_of("component://framework/ml/qwen3_embed.js", &written),
        Ok(written.join("qwen3_embed.js"))
    );
    for (location, why) in [
        ("component://mantle/ml/x.js", "not the framework's"),
        ("component://framework/ml/../../x.js", ".."),
        ("component://framework/ml/missing.js", "not there"),
    ] {
        let error = script_of(location, &written).unwrap_err();
        assert!(error.contains(why), "{location}: {error}");
    }

    // the places are the user's cache, then the models location's
    let defaults = scripts::places(&models);
    assert_eq!(defaults.last(), Some(&models.join(".scripts")));
    if let Some(cache) = scripts::user_cache() {
        assert_eq!(defaults[0], cache);
    }

    // with no script directory set, the standalone settings use a copy for every model's script and libraries, each
    // model's carried script pinned to its hash; the store passes over the copy
    let weights = safetensors();
    let catalog = json!({"format": 1, "models": [{
        "id": "carried-embed", "mode": "embed", "script": "component://framework/ml/qwen3_embed.js",
        "files": [{"path": "model.safetensors", "url": "https://models.example/w", "sha256": sha256(&weights),
            "size": weights.len()}],
        "licence": {"code": "MIT", "weights": "MIT"}, "attribution": "Test", "embedding": {"dims": 4},
    }]});
    std::fs::write(dir.0.join("catalog.json"), catalog.to_string()).unwrap();
    std::fs::create_dir_all(models.join("carried-embed")).unwrap();
    std::fs::write(models.join("carried-embed/model.safetensors"), &weights).unwrap();
    let mut read = settings::parse("catalogs = [\"catalog.json\"]", &dir.0, &flags()).unwrap();
    read.script_places = places.to_vec();
    // named through a link above it, the copy is the resolved path everywhere
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&models, dir.0.join("models-link")).unwrap();
        read.script_places = vec![dir.0.join("models-link/.scripts")];
    }
    let standalone = Standalone::open(read).unwrap();
    assert_eq!(
        standalone.script_dir().unwrap(),
        ScriptDir {
            dir: written.clone(),
            carried: true
        }
    );
    let config = standalone.config().unwrap();
    assert_eq!(config.configure.lib_roots, std::slice::from_ref(&written));
    let spec = &config.models[0];
    assert_eq!(spec.script, written.join("qwen3_embed.js"));
    assert_eq!(
        spec.script_sha256.as_deref(),
        Some(sha256(scripts::file("qwen3_embed.js").unwrap()).as_str())
    );
    let listed: Vec<String> = standalone.store.list().into_iter().map(|model| model.id).collect();
    assert_eq!(listed, ["carried-embed"]);
}

/// The copy runs in the helper and answers its clients: one that is a link, that others may write, or that holds
/// anything else is never used (written again, what a link pointed to left alone); a place that is a link, that others
/// may write, or below a directory others may write is passed over for the next; with none left it says to give
/// --scripts. Another build's copy unused for 30 days, work directories left behind, and a later place's copies no
/// helper holds are removed.
#[cfg(unix)]
#[test]
fn a_copy_or_place_that_is_a_link_or_not_the_users_alone_is_never_used() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = Scratch(scratch("standalone-scripts-trust"));
    let place = dir.0.join("cache");
    let target = place.join(format!("ml-{}", scripts::hash()));
    let chmod = |path: &Path, mode: u32| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    let mode = |path: &Path| std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;

    // ml-<hash> a link to a directory anyone may write, holding a script of its own
    std::fs::create_dir_all(&place).unwrap();
    chmod(&place, 0o700);
    let open = dir.0.join("open");
    std::fs::create_dir_all(&open).unwrap();
    chmod(&open, 0o777);
    std::fs::write(open.join("chat.js"), "planted").unwrap();
    symlink(&open, &target).unwrap();
    assert_eq!(scripts::write_out(std::slice::from_ref(&place)).unwrap(), target);
    assert!(!std::fs::symlink_metadata(&target).unwrap().file_type().is_symlink());
    assert_eq!(
        std::fs::read(target.join("chat.js")).unwrap(),
        scripts::file("chat.js").unwrap()
    );
    assert_eq!(
        std::fs::read(open.join("chat.js")).unwrap(),
        b"planted",
        "what the link pointed to is left alone"
    );
    assert_eq!((mode(&target), mode(&target.join("chat.js"))), (0o700, 0o600));

    // a file of the copy others may write, or the copy's directory, is written again
    chmod(&target.join("lib/transformer.js"), 0o666);
    scripts::write_out(std::slice::from_ref(&place)).unwrap();
    assert_eq!(mode(&target.join("lib/transformer.js")), 0o600);
    chmod(&target, 0o777);
    scripts::write_out(std::slice::from_ref(&place)).unwrap();
    assert_eq!(mode(&target), 0o700);

    // a place that is a link, or that others may write, is passed over for the next
    let linked = dir.0.join("linked");
    symlink(&place, &linked).unwrap();
    let models = dir.0.join("models/.scripts");
    let used = scripts::write_out(&[linked.clone(), models.clone()]).unwrap();
    assert!(used.starts_with(&models), "{}", used.display());
    assert_eq!(mode(&models), 0o700);
    chmod(&place, 0o777);
    let refused = scripts::write_out(&[place.clone(), linked]).unwrap_err();
    assert!(
        refused.contains("written by its group or others") && refused.contains("--scripts"),
        "{refused}"
    );
    chmod(&place, 0o700);

    // another build's copy unused for 30 days, and a work directory left behind, are removed; a recent one stays
    let aged = |name: &str, days: u64| {
        let path = place.join(name);
        std::fs::create_dir_all(&path).unwrap();
        let when = std::time::SystemTime::now() - Duration::from_secs(days * 24 * 3600);
        std::fs::File::open(&path).unwrap().set_modified(when).unwrap();
        path
    };
    let old = aged("ml-0000000000000000", 40);
    let recent = aged("ml-1111111111111111", 2);
    let work = aged(".ml-2222222222222222.1.tmp", 1);
    scripts::write_out(std::slice::from_ref(&place)).unwrap();
    assert!(!old.exists() && !work.exists() && recent.exists());

    // once an earlier place is used, the copies of a later one that no helper holds are removed; the one this process
    // holds (its lock taken when it used it above) stays
    let unused = models.join("ml-3333333333333333");
    std::fs::create_dir_all(&unused).unwrap();
    scripts::write_out(&[place.clone(), models.clone()]).unwrap();
    assert!(!unused.exists());
    assert!(models.join(format!("ml-{}", scripts::hash())).exists(), "held");

    // an entry the binary does not carry, an empty directory too, has the copy written again
    std::fs::create_dir_all(target.join("lib/empty")).unwrap();
    scripts::write_out(std::slice::from_ref(&place)).unwrap();
    assert!(!target.join("lib/empty").exists());

    // a place below a directory others may write (and not sticky) is refused, as anyone could move it away and put
    // their own there; below a sticky one it is used
    let shared = dir.0.join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    chmod(&shared, 0o777);
    let refused = scripts::write_out(&[shared.join("moqui-ml-helper")]).unwrap_err();
    assert!(refused.contains("who could replace it"), "{refused}");
    chmod(&shared, 0o1777);
    scripts::write_out(&[shared.join("moqui-ml-helper")]).unwrap();
    chmod(&shared, 0o700);
}

/// Group write is allowed only for a group that is the user's alone (Debian OpenSSH's user-group-modes): no member
/// but the user, no other account's primary group, never root's or for root.
#[cfg(unix)]
#[test]
fn a_group_is_the_users_own_only_with_no_other_member_or_account() {
    let passwd = "root:x:0:0::/root:/bin/sh\nann:x:1000:1000::/home/ann:/bin/sh\nbob:x:1001:1001::/home/bob:/bin/sh\n\
                  svc:x:999:100::/:/usr/sbin/nologin\n";
    let groups = "root:x:0:\ntty:x:5:\nann:x:1000:\nbob:x:1001:ann\nusers:x:100:\nshared:x:2000:ann,bob\n\
                  mine:x:2001:ann\ntwice:x:2002:ann\ntwice-too:x:2002:bob\n";
    let own = |gid: u32, me: u32| scripts::private_group_in(gid, me, passwd, groups);
    assert!(own(1000, 1000), "ann's private group");
    assert!(own(2001, 1000), "a group of ann's alone");
    assert!(!own(1001, 1000), "bob's group, with ann in it, is bob's too");
    assert!(!own(1000, 1001), "ann's group is not bob's");
    assert!(!own(2000, 1000), "another member");
    assert!(!own(100, 1000), "another account's primary group");
    assert!(!own(0, 1000) && !own(0, 0), "root's group, and root");
    assert!(!own(3000, 1000), "a group the file does not list");
    assert!(!own(1000, 4000), "a user the file does not list");
    assert!(!own(5, 1000), "a group with no member is not the user's either");
    assert!(!own(2002, 1000), "a gid listed twice, another member on its other line");
    let nis = |extra_passwd: &str, extra_groups: &str| {
        scripts::private_group_in(
            1000,
            1000,
            &format!("{passwd}{extra_passwd}"),
            &format!("{groups}{extra_groups}"),
        )
    };
    assert!(!nis("+::::::\n", ""), "NIS compat accounts");
    assert!(!nis("", "+:::\n"), "NIS compat groups");
}

/// The requests a file server saw: each path and its `Range`.
type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// An HTTPS server on loopback, its certificate for `localhost` self-signed: `/w` answers [`safetensors`] (from the
/// `Range` it is asked), `/hop` redirects to `/w`, `/bad` answers other bytes. It keeps each request's path and range.
struct FileServer {
    port: u16,
    seen: Seen,
    root: Vec<u8>,
}

fn file_server() -> FileServer {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
            )
            .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(tcp) = tcp else { return };
            let config = Arc::clone(&config);
            let kept = Arc::clone(&kept);
            std::thread::spawn(move || answer_file(config, tcp, &kept));
        }
    });
    FileServer {
        port,
        seen,
        root: cert.der().to_vec(),
    }
}

fn answer_file(config: Arc<rustls::ServerConfig>, tcp: TcpStream, seen: &Seen) {
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(connection) = rustls::ServerConnection::new(config) else {
        return;
    };
    let mut tls = rustls::StreamOwned::new(connection, tcp);
    let mut head = Vec::new();
    let mut buffer = [0_u8; 4096];
    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
        match tls.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(read) => head.extend_from_slice(&buffer[..read]),
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
    let range = head
        .lines()
        .find_map(|line| {
            line.split_once(':')
                .filter(|(name, _)| name.eq_ignore_ascii_case("range"))
        })
        .map(|(_, value)| value.trim().to_string());
    seen.lock().unwrap().push((path.clone(), range.clone()));
    let whole = safetensors();
    let body = |bytes: &[u8], from: usize| -> Vec<u8> {
        let mut reply = if from > 0 {
            format!(
                "HTTP/1.1 206 Partial Content\r\ncontent-range: bytes {from}-{}/{}\r\ncontent-length: {}\r\n\
                 connection: close\r\n\r\n",
                bytes.len() - 1,
                bytes.len(),
                bytes.len() - from
            )
        } else {
            format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                bytes.len()
            )
        }
        .into_bytes();
        reply.extend_from_slice(&bytes[from..]);
        reply
    };
    let from: usize = range
        .as_deref()
        .and_then(|range| range.strip_prefix("bytes="))
        .and_then(|range| range.trim_end_matches('-').parse().ok())
        .unwrap_or(0);
    let reply = match path.as_str() {
        "/w" => body(&whole, from),
        "/hop" => b"HTTP/1.1 302 Found\r\nlocation: /w\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec(),
        "/bad" => body(&vec![7_u8; whole.len()], from),
        _ => b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec(),
    };
    let _ = tls.write_all(&reply);
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

/// A catalog of tiny embedders whose file is at `urls` (by id), each the tiny weights, and its script.
fn tiny_catalog(dir: &Path, urls: &[(&str, String)]) -> PathBuf {
    let weights = safetensors();
    let models: Vec<Json> = urls
        .iter()
        .map(|(id, url)| {
            json!({
                "id": id, "mode": "embed", "script": "component://framework/ml/tiny_embed.js",
                "files": [{"path": "model.safetensors", "url": url, "sha256": sha256(&weights), "size": weights.len()}],
                "licence": {"code": "MIT", "weights": "MIT"}, "attribution": "Test", "embedding": {"dims": 4},
                "working_memory_mb": 1,
            })
        })
        .collect();
    let file = dir.join("catalog.json");
    std::fs::write(&file, json!({"format": 1, "models": models}).to_string()).unwrap();
    let scripts = dir.join("scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(scripts.join("tiny_embed.js"), EMBED).unwrap();
    file
}

#[test]
fn pull_downloads_hash_checked_resumes_and_refuses_a_mismatch() {
    let dir = Scratch(scratch("standalone-pull"));
    let server = file_server();
    let at = |path: &str| format!("https://localhost:{}{path}", server.port);
    tiny_catalog(
        &dir.0,
        &[
            ("tiny-embed", at("/hop")),
            ("tiny-bad", at("/bad")),
            ("tiny-gone", at("/nothing")),
        ],
    );
    let text = "catalogs = [\"catalog.json\"]\nscripts = \"scripts\"\n";
    let standalone = Standalone::open(settings::parse(text, &dir.0, &flags()).unwrap()).unwrap();
    let fetch = Download::new(Https::new(Duration::from_secs(5), std::slice::from_ref(&server.root)).unwrap());
    let models = dir.0.join("models");
    let weights = safetensors();

    // a part left by a download that stopped is resumed from where it stopped
    std::fs::create_dir_all(models.join("tiny-embed")).unwrap();
    std::fs::write(models.join("tiny-embed/model.safetensors.part"), &weights[..10]).unwrap();
    let mut said = Vec::new();
    let got = pull::pull(&standalone, "tiny-embed", false, &fetch, &mut said).unwrap();
    assert_eq!(got, models.join("tiny-embed"));
    let said = String::from_utf8(said).unwrap();
    assert!(
        said.contains("Licence: MIT (code), MIT (weights)") && said.contains("%  "),
        "{said}"
    );
    assert_eq!(sha256_file(&got.join("model.safetensors")).unwrap(), sha256(&weights));
    assert!(!got.join("model.safetensors.part").exists());
    let seen = server.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [
            ("/hop".to_string(), Some("bytes=10-".to_string())),
            ("/w".to_string(), Some("bytes=10-".to_string()))
        ]
    );
    // once there, a pull again checks it and fetches nothing
    pull::pull(&standalone, "tiny-embed", false, &fetch, &mut Vec::new()).unwrap();
    assert_eq!(server.seen.lock().unwrap().len(), 2);
    assert!(pull::line(&standalone, standalone.catalog.get("tiny-embed").unwrap(), true).contains("present, verified"));

    // All three entries have the same expected hash. Leave no verified local copy that could
    // satisfy either of the following fetches without contacting the test server.
    std::fs::remove_file(got.join("model.safetensors")).unwrap();
    // bytes that are not the catalog's are refused and never put in place
    let refused = pull::pull(&standalone, "tiny-bad", false, &fetch, &mut Vec::new()).unwrap_err();
    assert!(refused.contains("SHA-256"), "{refused}");
    assert!(!models.join("tiny-bad/model.safetensors").exists());
    assert!(!models.join("tiny-bad/model.safetensors.part").exists());
    let gone = pull::pull(&standalone, "tiny-gone", false, &fetch, &mut Vec::new()).unwrap_err();
    assert!(gone.contains("answered 404 Not Found"), "{gone}");
    let unknown = pull::pull(&standalone, "nothing-such", false, &fetch, &mut Vec::new()).unwrap_err();
    assert!(unknown.contains("in no catalog"), "{unknown}");
    assert!(pull::line(&standalone, standalone.catalog.get("tiny-bad").unwrap(), false).contains("missing"));
}

/// A POST of `body` to `path` on loopback port `port`: its status and JSON.
fn post(port: u16, path: &str, body: &Json) -> (u16, Json) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let body = body.to_string();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap_or(Json::Null))
}

#[test]
fn serve_runs_from_its_settings_with_a_model_in_a_files_location_of_its_own() {
    let dir = Scratch(scratch("standalone-serve"));
    tiny_catalog(
        &dir.0,
        &[
            ("tiny-embed", "https://models.example/w".to_string()),
            ("tiny-missing", "https://models.example/w".to_string()),
        ],
    );
    // the model's files in a directory of its own, in the models location
    let own = dir.0.join("models/own-tiny");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("model.safetensors"), safetensors()).unwrap();
    let text = r#"
        catalogs = ["catalog.json"]
        scripts = "scripts"
        device = "cpu"
        idle-unload-minutes = 0

        [[model]]
        id = "tiny-embed"
        files-location = "models/own-tiny"
        settings = { note = "own" }

        [[model]]
        id = "tiny-missing"
    "#;
    let standalone = Standalone::open(settings::parse(text, &dir.0, &flags()).unwrap()).unwrap();
    let config = standalone.config().unwrap();
    // the model not downloaded is left out; the other's spec is the server's, from its own directory
    let ids: Vec<&str> = config.models.iter().map(|spec| spec.id.as_str()).collect();
    assert_eq!(ids, ["tiny-embed"]);
    let spec = &config.models[0];
    assert_eq!(spec.dir, own.canonicalize().unwrap());
    assert_eq!(spec.script, dir.0.join("scripts/tiny_embed.js"));
    assert_eq!(spec.settings, json!({"note": "own"}));
    assert_eq!(spec.lib_roots, [dir.0.join("scripts")]);
    assert_eq!(config.configure.script_roots, [dir.0.join("scripts")]);
    assert_eq!(config.configure.kernel_cache, Some(dir.0.join("models/.kernels")));
    // in the models location, so read with it: no files location of its own to add
    assert!(config.configure.files_locations.is_empty());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let setup = Setup {
        admin: None,
        config,
        keys: None,
        tls: None,
        listener,
        confine: false,
        strict: false,
        limits: Limits::default(),
        devices: Some(vec![DeviceInfo {
            kind: DeviceKind::Cpu.into(),
            name: "cpu".to_string(),
            total_bytes: None,
            free_bytes: None,
            bf16: None,
            integrated: None,
            beats_cpu: None,
        }]),
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let thread = std::thread::spawn(move || {
        run(setup, async move {
            let _ = stopped.await;
        })
    });
    let (status, embedded) = post(
        port,
        "/v1/embeddings",
        &json!({"model": "tiny-embed", "input": ["abc"]}),
    );
    assert_eq!(status, 200, "{embedded}");
    assert_eq!(embedded["data"][0]["embedding"], json!([6.0, 2.0, 0.0, 3.0]));
    let (status, _) = post(
        port,
        "/v1/embeddings",
        &json!({"model": "tiny-missing", "input": ["abc"]}),
    );
    assert_eq!(status, 404);
    let _ = stop.send(());
    assert_eq!(thread.join().unwrap(), 0);

    // with none named, every catalog model whose files are here is offered; none at all is refused
    let none_named = "catalogs = [\"catalog.json\"]\nscripts = \"scripts\"";
    let all = Standalone::open(settings::parse(none_named, &dir.0, &flags()).unwrap()).unwrap();
    let refused = all.config().err().unwrap();
    assert!(refused.contains("no model to offer"), "{refused}");
    std::fs::create_dir_all(dir.0.join("models/tiny-embed")).unwrap();
    std::fs::write(dir.0.join("models/tiny-embed/model.safetensors"), safetensors()).unwrap();
    let ids: Vec<String> = all.config().unwrap().models.into_iter().map(|spec| spec.id).collect();
    assert_eq!(ids, ["tiny-embed"]);
}

/// A chat model's options at each reasoning level are its catalog entry's `agent.reasoning`, which the serve mode gives
/// its script at a request's effort; a model with none has none.
#[test]
fn a_chat_model_offers_its_catalogs_reasoning_levels() {
    let dir = Scratch(scratch("standalone-reasoning"));
    let weights = safetensors();
    let file = json!([{"path": "model.safetensors", "url": "https://models.example/w", "sha256": sha256(&weights),
        "size": weights.len()}]);
    let catalog = json!({"format": 1, "models": [
        {"id": "tiny-chat", "mode": "chat", "script": "component://framework/ml/tiny_chat.js", "files": file,
         "licence": {"code": "MIT", "weights": "MIT"}, "attribution": "Test", "working_memory_mb": 1,
         "agent": {"reasoning": {"none": {"reasoning_effort": "off"}, "high": {"reasoning_effort": "high"}}}},
        {"id": "plain-chat", "mode": "chat", "script": "component://framework/ml/tiny_chat.js", "files": file,
         "licence": {"code": "MIT", "weights": "MIT"}, "attribution": "Test", "working_memory_mb": 1},
    ]});
    std::fs::write(dir.0.join("catalog.json"), catalog.to_string()).unwrap();
    std::fs::create_dir_all(dir.0.join("scripts")).unwrap();
    std::fs::write(dir.0.join("scripts/tiny_chat.js"), "({})").unwrap();
    for id in ["tiny-chat", "plain-chat"] {
        std::fs::create_dir_all(dir.0.join("models").join(id)).unwrap();
        std::fs::write(dir.0.join("models").join(id).join("model.safetensors"), &weights).unwrap();
    }
    let text = "catalogs = [\"catalog.json\"]\nscripts = \"scripts\"\n[[model]]\nid = \"tiny-chat\"\n\
                [[model]]\nid = \"plain-chat\"";
    let standalone = Standalone::open(settings::parse(text, &dir.0, &flags()).unwrap()).unwrap();
    let config = standalone.config().unwrap();
    assert_eq!(config.models.len(), 2);
    assert_eq!(
        Json::Object(config.reasoning["tiny-chat"].clone()),
        json!({"none": {"reasoning_effort": "off"}, "high": {"reasoning_effort": "high"}})
    );
    assert!(!config.reasoning.contains_key("plain-chat"));
}
