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

//! Test helpers: scratch directories under the repository's ignored `target/`, and git repositories made in them with
//! git isolated from the desktop's configuration (no global or system config, no prompts, no signing).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

static NEXT: AtomicUsize = AtomicUsize::new(0);
static GIT_ENV: Once = Once::new();

/// A fresh empty directory for one test.
pub fn scratch(name: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/moqui-release-tests")
        .join(format!("{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

/// git for this process's tests: no user configuration, a fixed identity unless a commit names its own.
pub fn isolate_git() {
    GIT_ENV.call_once(|| {
        // Every test of this binary wants the same values, so setting them once for the process is safe.
        for (name, value) in [
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_ASKPASS", "false"),
            ("SSH_ASKPASS", "false"),
            ("GIT_COMMITTER_NAME", "Test Committer"),
            ("GIT_COMMITTER_EMAIL", "committer@example.com"),
            ("GIT_AUTHOR_NAME", "Test Author"),
            ("GIT_AUTHOR_EMAIL", "author@example.com"),
        ] {
            std::env::set_var(name, value);
        }
    });
}

/// Runs git in a directory and panics, with its output, when it fails.
pub fn sh_git(dir: &Path, args: &[&str]) -> String {
    isolate_git();
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git starts");
    assert!(
        out.status.success(),
        "git {}: {}{}",
        args.join(" "),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A new repository on branch master.
pub fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir).expect("repository directory");
    sh_git(dir, &["init", "-q", "-b", "master"]);
}

/// Writes the files and commits them as the author (`Name <email>`), with the message.
pub fn commit(dir: &Path, author: &str, message: &str, files: &[(&str, &str)]) {
    for (path, text) in files {
        let file = dir.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).expect("parent directory");
        }
        std::fs::write(&file, text).expect("file written");
        sh_git(dir, &["add", path]);
    }
    sh_git(
        dir,
        &["commit", "-q", "--allow-empty", "--author", author, "-m", message],
    );
}
