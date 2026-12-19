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

//! Stages the theseus Postgres archive the `embedded-postgres` feature embeds (`db::embedded`). It is the archive
//! `scripts/pg-payload.sh strip` keeps in `~/.theseus/postgresql` (downloaded once, with psql and readline taken out),
//! or the file `MOQUI_PG_ARCHIVE` names; nothing is downloaded here. An archive that still holds `bin/psql` or a
//! readline library is refused: readline is GPL (plans/archive/License-Review.md).
//!
//! postgresql_embedded's own `bundled` feature did this from a build script that compiled a second HTTP and TLS stack
//! (reqwest, rustls, aws-lc) for the build machine, about two minutes of CPU on every clean build.
//!
//! pgvector (docs/data/Vector-Search.md) is a second, small archive beside it, which `scripts/pg-payload.sh pgvector`
//! builds for this platform: `pgvector-<version>-pg<postgres version>-<target>.tar.gz`, or the file
//! `MOQUI_PGVECTOR_ARCHIVE` names. It is embedded when it is there. Without it the build goes on with a warning, and
//! the embedded database has no vector search.
//!
//! On x86-64 Linux it also links the libxml2 forwarding library (`build/xmlshim.rs`), which the binary carries.

use std::io::Read;
use std::path::PathBuf;

#[cfg(feature = "embedded-postgres")]
#[path = "build/xmlshim.rs"]
mod xmlshim;

fn main() {
    println!("cargo:rerun-if-env-changed=MOQUI_PG_ARCHIVE");
    println!("cargo:rerun-if-env-changed=POSTGRESQL_VERSION");
    println!("cargo:rerun-if-env-changed=MOQUI_PGVECTOR_ARCHIVE");
    println!("cargo:rerun-if-env-changed=PGVECTOR_VERSION");
    if std::env::var_os("CARGO_FEATURE_EMBEDDED_POSTGRES").is_none() {
        return;
    }
    // .cargo/config.toml forces it to the reviewed exact version, as "=18.6.0".
    let version = std::env::var("POSTGRESQL_VERSION").unwrap_or_default();
    let version = version.trim_start_matches('=');
    assert!(
        !version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.'),
        "POSTGRESQL_VERSION must be an exact version like =18.6.0 (.cargo/config.toml), not {version:?}"
    );
    let target = std::env::var("TARGET").expect("cargo sets TARGET");
    let archive = std::env::var_os("MOQUI_PG_ARCHIVE").map_or_else(
        || {
            home_dir()
                .join(".theseus/postgresql")
                .join(format!("postgresql-{version}-{target}.tar.gz"))
        },
        PathBuf::from,
    );
    println!("cargo:rerun-if-changed={}", archive.display());
    let bytes = std::fs::read(&archive).unwrap_or_else(|err| {
        panic!(
            "embedded-postgres needs the Postgres {version} archive at {} ({err}). Run scripts/pg-payload.sh strip {target} \
             to download it and take out psql, or set MOQUI_PG_ARCHIVE; ./moq build runs it when the archive is missing",
            archive.display()
        )
    });
    if let Some(entry) = gpl_entry(&bytes) {
        panic!(
            "{} holds {entry} (readline, GPL); run scripts/pg-payload.sh strip {target} first",
            archive.display()
        );
    }
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    #[cfg(feature = "embedded-postgres")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64")
    {
        println!("cargo:rerun-if-changed=build/xmlshim.rs");
        xmlshim::build(&out_dir);
    }
    let out = out_dir.join("postgresql.tar.gz");
    std::fs::write(&out, &bytes).unwrap_or_else(|err| panic!("could not write {}: {err}", out.display()));
    println!("cargo:rustc-env=MOQUI_PG_VERSION={version}");
    stage_pgvector(&out_dir, version, &target);
}

/// Stage the pgvector archive as `pgvector.tar.gz` in `OUT_DIR`, empty when there is none, and pass its version on as
/// `MOQUI_PGVECTOR_VERSION` (empty then too). Only the extension's own files may be in it: its library under `lib`, and
/// `vector.control`, its SQL scripts and its license under `share`.
fn stage_pgvector(out_dir: &std::path::Path, pg_version: &str, target: &str) {
    let version = std::env::var("PGVECTOR_VERSION").unwrap_or_default();
    let version = version.trim();
    let out = out_dir.join("pgvector.tar.gz");
    let write = |bytes: &[u8], version: &str| {
        std::fs::write(&out, bytes).unwrap_or_else(|err| panic!("could not write {}: {err}", out.display()));
        println!("cargo:rustc-env=MOQUI_PGVECTOR_VERSION={version}");
    };
    println!("cargo:rerun-if-env-changed=MOQUI_PGVECTOR");
    if std::env::var("MOQUI_PGVECTOR").as_deref() == Ok("0") {
        write(&[], "");
        return;
    }
    let named = std::env::var_os("MOQUI_PGVECTOR_ARCHIVE").map(PathBuf::from);
    if version.is_empty() && named.is_none() {
        write(&[], "");
        return;
    }
    assert!(
        version.chars().all(|c| c.is_ascii_digit() || c == '.'),
        "PGVECTOR_VERSION must be a version like 1.0.0 (.cargo/config.toml), not {version:?}"
    );
    let archive = named.clone().unwrap_or_else(|| {
        home_dir()
            .join(".theseus/postgresql")
            .join(format!("pgvector-{version}-pg{pg_version}-{target}.tar.gz"))
    });
    println!("cargo:rerun-if-changed={}", archive.display());
    let bytes = match std::fs::read(&archive) {
        Ok(bytes) => bytes,
        Err(err) => {
            assert!(
                named.is_none(),
                "MOQUI_PGVECTOR_ARCHIVE names {}, which cannot be read: {err}",
                archive.display()
            );
            println!(
                "cargo:warning=no pgvector archive at {}: the embedded Postgres is built without vector search. \
                 scripts/pg-payload.sh pgvector builds it (./moq build runs it)",
                archive.display()
            );
            write(&[], "");
            return;
        }
    };
    let found = pgvector_version(&bytes, &archive);
    assert!(
        version.is_empty() || found == version,
        "{} holds pgvector {found}, not the {version} .cargo/config.toml pins; remove it and run scripts/pg-payload.sh pgvector",
        archive.display()
    );
    write(&bytes, &found);
}

/// The `default_version` of the archive's `vector.control`. Panics on an entry that is not one of the extension's files.
fn pgvector_version(bytes: &[u8], from: &std::path::Path) -> String {
    let bad = |err: std::io::Error| -> ! { panic!("{} is not a tar.gz: {err}", from.display()) };
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let mut version = None;
    for entry in archive.entries().unwrap_or_else(|err| bad(err)) {
        let mut entry = entry.unwrap_or_else(|err| bad(err));
        let path = entry
            .path()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        if entry.header().entry_type().is_dir() {
            continue;
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        let known = (path.starts_with("lib/") && name.starts_with("vector."))
            || (path.starts_with("share/") && (name == "vector.control" || name.starts_with("vector--")))
            || path == "share/doc/pgvector/LICENSE";
        assert!(
            known && !path.contains(".."),
            "{} holds {path}, which is not a file of the pgvector extension",
            from.display()
        );
        let mut text = Vec::new();
        entry.read_to_end(&mut text).unwrap_or_else(|err| bad(err));
        if name == "vector.control" {
            version = String::from_utf8_lossy(&text).lines().find_map(|line| {
                let value = line
                    .trim()
                    .strip_prefix("default_version")?
                    .trim_start()
                    .strip_prefix('=')?;
                Some(value.trim().trim_matches('\'').to_owned())
            });
        }
    }
    version.unwrap_or_else(|| panic!("{} has no vector.control with a default_version", from.display()))
}

/// The first entry of the archive that is psql or a readline library, the check of `pg-payload.sh check`.
fn gpl_entry(bytes: &[u8]) -> Option<String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let entries = archive
        .entries()
        .unwrap_or_else(|err| panic!("the Postgres archive is not a tar.gz: {err}"));
    for entry in entries {
        let mut entry = entry.unwrap_or_else(|err| panic!("the Postgres archive is not a tar.gz: {err}"));
        let path = entry
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or_default();
        if path.ends_with("bin/psql")
            || path.ends_with("bin/psql.exe")
            || name.starts_with("libreadline")
            || name.starts_with("libhistory")
        {
            return Some(path);
        }
        // Read through so a truncated archive is an error here, not at the first start.
        let _ = std::io::copy(&mut entry.by_ref(), &mut std::io::sink());
    }
    None
}

fn home_dir() -> PathBuf {
    // Git Bash sets HOME to an MSYS path (`/c/Users/...`), which std::fs cannot open. USERPROFILE is the
    // Windows path of that same directory, and it is where `scripts/pg-payload.sh` keeps the archive.
    #[cfg(windows)]
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(profile);
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}
