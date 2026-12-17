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

use std::path::Path;

use super::{builds, errors_of, missing_crate, without_progress};

/// A command line that runs cargo has a build's container, wherever cargo is in it; one that only names it has not.
#[test]
fn a_command_that_runs_cargo_is_a_build() {
    for line in [
        "cargo check",
        "cd crates/moqui-core && cargo test -p moqui-core --lib cache",
        "RUST_BACKTRACE=1 cargo test -p dev-aide",
        "time cargo lint 2>&1 | tail -5",
        "if cargo check; then echo ok; fi",
        "(cargo check)",
        "env A=b /usr/local/bin/cargo build -p moqui",
        "echo start\ncargo check",
        "rustc --version",
        "timeout 600 cargo test -p moqui-core",
        "timeout -k 5 10m cargo check",
        "env -u RUSTFLAGS cargo check",
        "nice -n 10 cargo lint",
        "cd crates && /usr/bin/time -v cargo check",
    ] {
        assert!(builds(line), "{line}");
    }
    for line in [
        "rg cargo docs",
        "cat Cargo.toml",
        "ls ~/.cargo/registry",
        "echo 'run cargo check'",
        "moqui test example",
        "",
    ] {
        assert!(!builds(line), "{line}");
    }
}

const PRINTED: &str = "   Compiling moqui-core v0.1.0 (/workspace/crates/moqui-core)
warning: unused variable: `x`
 --> crates/moqui-core/src/a.rs:1:1

error[E0308]: mismatched types
  --> crates/moqui-core/src/cache.rs:10:5
   |
10 |     1
   |     ^ expected `bool`, found integer

error[E0425]: cannot find value `y` in this scope
  --> crates/moqui-core/src/b.rs:2:5

error[E0308]: mismatched types
  --> crates/moqui-core/src/cache.rs:10:5
   |
10 |     1
   |     ^ expected `bool`, found integer

Some errors have detailed explanations: E0308, E0425.
error: could not compile `moqui-core` (lib) due to 2 previous errors
";

/// The errors come whole and once, the first first, without what compiled and what only warns; what does not fit is counted.
#[test]
fn the_errors_of_a_build_come_first_and_whole() {
    let errors = errors_of(PRINTED, 10_000).unwrap();
    assert!(errors.starts_with("error[E0308]: mismatched types\n  --> crates/moqui-core/src/cache.rs:10:5"));
    assert!(
        errors.contains("expected `bool`, found integer\n\nerror[E0425]"),
        "{errors}"
    );
    assert_eq!(errors.matches("cache.rs:10:5").count(), 1, "said once: {errors}");
    assert!(
        !errors.contains("unused variable") && !errors.contains("Compiling"),
        "{errors}"
    );
    assert!(errors.trim_end().ends_with("due to 2 previous errors"), "{errors}");
    let short = errors_of(PRINTED, 420).unwrap();
    assert!(
        short.starts_with("error[E0308]") && short.contains("more errors)"),
        "{short}"
    );
    assert!(short.chars().count() < 480, "{short}");
    assert!(errors_of("    Finished `dev` profile in 1s\n", 1000).is_none());
}

/// What cargo compiles is left out, and nothing else.
#[test]
fn what_cargo_compiles_is_left_out() {
    let left = without_progress(
        "   Compiling a v1.0.0\n    Checking b v1.0.0\nChecking by a test\n    Finished `dev` profile in 1s\nCompiling x",
    );
    assert_eq!(
        left,
        "Checking by a test\n    Finished `dev` profile in 1s\nCompiling x"
    );
}

/// Of failed tests it is what each printed.
#[test]
fn the_failed_tests_of_a_build_are_its_errors() {
    let printed = "running 3 tests\ntest a ... ok\ntest b ... FAILED\ntest c ... FAILED\n\nfailures:\n\n---- b stdout ----\n\n\
        thread 'b' panicked at src/lib.rs:5:9:\nassertion failed\n\n---- c stdout ----\nc said\n\n\nfailures:\n    b\n    c\n\n\
        test result: FAILED. 1 passed; 2 failed\n\nerror: test failed, to rerun pass `-p x --lib`\n";
    let errors = errors_of(printed, 10_000).unwrap();
    assert!(
        errors.starts_with("---- b stdout ----\n\nthread 'b' panicked"),
        "{errors}"
    );
    assert!(
        errors.contains("\n\n---- c stdout ----\nc said\n\nerror: test failed"),
        "{errors}"
    );
    assert!(!errors.contains("test a ... ok"), "{errors}");
}

/// What cargo says of a crate it may not download has words that say what to do, in each of its forms.
#[test]
fn a_crate_that_is_not_there_says_what_to_do() {
    for printed in [
        "error: no matching package named `serde_yaml` found\nlocation searched: crates.io index\nnote: offline mode (via \
         `--offline`) can sometimes cause surprising resolution failures",
        "error: failed to download `zeroize v1.0.0`\n\nCaused by:\n  attempting to make an HTTP request, but --offline was specified",
        "Caused by:\n  can't checkout from 'https://github.com/x/y': you are in the offline mode (--offline)",
    ] {
        let (main, worktree) = (Path::new("/work/mr moqui"), Path::new("/wt/agent-x"));
        let hint = missing_crate(printed, main, Some(worktree)).unwrap_or_default();
        // started in the worktree, cargo would run what its .cargo/config.toml names
        assert!(
            hint.contains("`cd '/work/mr moqui' && cargo fetch --manifest-path '/wt/agent-x/Cargo.toml'`"),
            "{printed}: {hint}"
        );
        let hint = missing_crate(printed, main, None).unwrap_or_default();
        assert!(hint.contains("`cd '/work/mr moqui' && cargo fetch`"), "{hint}");
    }
    assert!(missing_crate(PRINTED, Path::new("/"), None).is_none());
}
