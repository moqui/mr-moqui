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

//! Where the GPU backends keep what they compile, so a model's kernels are built once per machine: the models location's
//! `.kernels`, or where that cannot be written (models used in place from another account's directory or a read-only
//! disk) a directory of the server's or the user's own.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The kernel cache for the models at `models`: its `.kernels` where that can be written, else `own`, a directory that is
/// this account's alone; each made when it is not there. `None` for a models location that is not resolved. Where neither
/// can be written it is the first, whose use says why.
pub fn dir(models: &Path, own: Option<&Path>) -> Option<PathBuf> {
    if !models.is_absolute() {
        return None;
    }
    let beside = models.join(".kernels");
    let Err(why) = writable(&beside) else {
        return Some(beside);
    };
    let Some(own) = own.filter(|own| own.is_absolute()) else {
        return Some(beside);
    };
    match writable(own).and_then(|()| private(own)) {
        Ok(()) => {
            tracing::info!(
                "{} cannot be written ({why}): compiled kernels are kept in {}",
                beside.display(),
                own.display()
            );
            Some(own.to_path_buf())
        }
        Err(error) => {
            tracing::warn!("{} cannot be written either: {error}", own.display());
            Some(beside)
        }
    }
}

/// Makes `dir` and a file in it, which is removed.
fn writable(dir: &Path) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(dir)?;
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(".write-{}-{next}", std::process::id()));
    std::fs::OpenOptions::new().write(true).create_new(true).open(&probe)?;
    std::fs::remove_file(&probe)
}

/// What is in it runs on the GPU in the helper's process, so no other account may write it.
fn private(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let _ = dir;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernels_are_beside_the_models_or_in_the_own_directory() {
        let scratch = std::env::temp_dir().join(format!("moqui-ml-kernels-{}", std::process::id()));
        std::fs::create_dir_all(scratch.join("models")).unwrap();
        // a file in the place of `.kernels` stands for a directory that cannot be written, for root too
        std::fs::create_dir_all(scratch.join("held")).unwrap();
        std::fs::write(scratch.join("held/.kernels"), b"").unwrap();
        let own = scratch.join("own/kernels");

        let beside = scratch.join("models/.kernels");
        assert_eq!(dir(&scratch.join("models"), Some(&own)), Some(beside.clone()));
        assert!(!own.exists());
        assert_eq!(
            std::fs::read_dir(&beside).unwrap().count(),
            0,
            "the file it tried is gone"
        );
        assert_eq!(dir(&scratch.join("held"), Some(&own)), Some(own.clone()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(own.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        }
        assert_eq!(dir(&scratch.join("held"), None), Some(scratch.join("held/.kernels")));
        assert_eq!(dir(Path::new("models"), Some(&own)), None);
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
