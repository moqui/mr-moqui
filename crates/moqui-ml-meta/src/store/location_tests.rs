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

//! What may be a catalog model's own files location: the denied trees, and the check without a runtime directory (the
//! standalone helper's). The check with one is moqui-llm's test of its `check_files_location`.

use std::path::Path;

use super::*;

/// With no runtime directory (a standalone helper's), a directory in the models location or let in passes, and the
/// rest are held to the same rules.
#[test]
fn without_a_runtime_a_files_location_is_held_to_the_models_location_or_the_denied_trees() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let scratch = std::env::temp_dir().join(format!("moqui-ml-meta-location-{}-{nanos}", std::process::id()));
    let models = scratch.join("models");
    std::fs::create_dir_all(models.join("qwen4")).unwrap();
    std::fs::create_dir_all(scratch.join("disk")).unwrap();
    let real = |path: &str| scratch.join(path).canonicalize().unwrap();
    let none = |_: &Path| false;
    let check = |text: &str, let_in: &dyn Fn(&Path) -> bool| check_files_location(text, None, &models, let_in);
    assert_eq!(
        check(&models.join("qwen4").display().to_string(), &none),
        Ok(real("models/qwen4"))
    );
    let disk = scratch.join("disk").display().to_string();
    if scratch.starts_with("/tmp") {
        let refused = check(&disk, &none).unwrap_err();
        assert!(refused.contains("/tmp"), "{refused}");
    }
    let scratch_real = scratch.canonicalize().unwrap();
    assert_eq!(check(&disk, &|dir| dir.starts_with(&scratch_real)), Ok(real("disk")));
    let refused = check("models/qwen4", &none).unwrap_err();
    assert!(refused.contains("not an absolute path"), "{refused}");
    let _ = std::fs::remove_dir_all(&scratch);
}
/// What a files location may never be, the directory resolved: `/`, in or above a system, temporary or shared tree (of
/// `/var` only its system trees: an ostree system's `/var/home` and `/var/mnt` hold the homes and disks), a system
/// library directory (only those: `/library` is not one), the homes' directory or a user's home itself, a hidden
/// directory of any user's home or a macOS user's Library, the server user's home elsewhere or above it, or a hidden
/// directory of it; a directory of its own in a home, or on another disk, may.
#[test]
fn a_files_location_is_never_a_system_temporary_or_hidden_home_directory() {
    let home = Path::new("/opt/moqui");
    // an ostree system's: /home, /mnt and /srv lead into /var (not /opt here)
    let ostree = |name: &str| matches!(name, "home" | "mnt" | "srv");
    let denied = |path: &str| denied_with(Path::new(path), Some(home), &ostree);
    for (path, why) in [
        ("/", "whole file system"),
        ("/etc/models", "/etc"),
        ("/var", "/var"),
        ("/var/lib/models", "/var"),
        ("/var/cache/x", "/var"),
        ("/var/crash", "/var"),
        ("/var/www/models", "/var"),
        ("/var/roothome/x", "/var"),
        ("/var/usrlocal/models", "/var"),
        ("/tmp/models", "/tmp"),
        ("/root/models", "/root"),
        ("/usr/local/models", "/usr"),
        ("/private/var/folders/x", "/private/var"),
        ("/System/Volumes", "/System"),
        ("/Library/Models", "/Library"),
        ("/lib", "libraries"),
        ("/lib64/x", "libraries"),
        ("/libx32", "libraries"),
        ("/home", "all the users'"),
        ("/Users", "all the users'"),
        ("/var/home", "all the users'"),
        ("/home/other", "a user's home directory"),
        ("/var/home/other", "a user's home directory"),
        ("/home/other/.ssh", "hidden"),
        ("/home/other/.cache/huggingface/hub", "hidden"),
        ("/home/other/models/.secret", "hidden"),
        ("/var/home/other/.aws", "hidden"),
        ("/home/.ecryptfs/alice", "hidden"),
        ("/home/.ecryptfs/alice/models", "hidden"),
        ("/Users/other/Library/Caches/models", "Library of other"),
        ("/opt", "server user's home directory"),
        ("/opt/moqui", "server user's home directory"),
        ("/opt/moqui/.ssh", "hidden"),
    ] {
        let said = denied(path).unwrap_or_default();
        assert!(said.contains(why), "{path}: {said:?}");
    }
    // elsewhere /var's homes and mounts are none of the system's: /var/opt and the rest stay refused
    for path in [
        "/var/opt/gitlab",
        "/var/home/u/models",
        "/var/mnt/bigdisk",
        "/var/srv/models",
    ] {
        let said = denied_with(Path::new(path), Some(home), &|_| false).unwrap_or_default();
        assert!(said.contains("/var"), "{path}: {said:?}");
    }
    assert!(
        denied("/var/opt/gitlab").is_some_and(|why| why.contains("/var")),
        "/opt does not lead there"
    );
    for path in [
        "/mnt/bigdisk/models/qwen4",
        "/srv/models",
        "/home/other/models",
        "/var/home/other/models",
        "/var/home/u/models",
        "/var/mnt/bigdisk",
        "/var/srv/models",
        "/Users/other/models",
        "/opt/moqui/models",
        "/library",
    ] {
        assert_eq!(denied(path), None, "{path}");
    }
}
