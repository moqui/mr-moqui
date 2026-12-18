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

//! The volume of a clean build (`crate::agent::clean_build`): the `target` of the server's own build of `moqui` from a
//! landing's tree and of the spec runs on that `moqui`. It is made for that one build and removed after it, however it ends,
//! and it is none of the agents' build slots ([`super::slots`]): no command of an agent's ever had it, so the `moqui` in it is
//! what the server built from the tree. A server that stopped while one was there leaves it to the sweep ([`sweep`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use moqui_git::ci::driver::docker::DockerHost;
use moqui_lib::sync::lock;

use super::{slots, LocalEngine, LABEL_RUNTIME};

/// A clean build's volume's name starts so.
pub const NAME_PREFIX: &str = "moqui-clean-build-";
/// The label that makes a volume a clean build's.
pub const LABEL_CLEAN: &str = "moqui.devaide.clean-build";

/// The volumes of the clean builds this server has now.
static HELD: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// A clean build's volume, removed when it is dropped.
pub(crate) struct CleanVolume {
    host: Arc<DockerHost>,
    pub name: String,
    /// A folder on the disk the volume is on, to ask what is free there.
    pub disk: Option<PathBuf>,
}

impl CleanVolume {
    /// A new volume on `engine` for a clean build of `user`'s.
    ///
    /// # Errors
    ///
    /// When the engine refuses.
    pub(crate) fn make(engine: &LocalEngine, runtime: &Path, user: &str) -> Result<Self, String> {
        let name = super::run_name(NAME_PREFIX).map_err(|err| err.to_string())?;
        let mut labels = super::labels(runtime, &name, user);
        labels.push((LABEL_CLEAN.to_string(), "true".to_string()));
        let dir = std::fs::canonicalize(runtime).unwrap_or_else(|_| runtime.to_path_buf());
        labels.push((slots::LABEL_RUNTIME_DIR.to_string(), dir.display().to_string()));
        lock(&HELD).insert(name.clone());
        let mut made = Self {
            host: Arc::clone(&engine.host),
            name,
            disk: None,
        };
        made.host
            .create_volume(&made.name, &labels)
            .map_err(|err| err.to_string())?;
        let found = made.host.inspect_volume(&made.name).map_err(|err| err.to_string())?;
        let found = found.ok_or_else(|| format!("the volume {} is not there after it was made", made.name))?;
        made.disk = slots::disk_of(Path::new(&found.mountpoint));
        Ok(made)
    }
}

impl Drop for CleanVolume {
    fn drop(&mut self) {
        // one that does not go is the sweep's
        if let Err(err) = self.host.remove_volume(&self.name) {
            tracing::warn!(
                "Dev AIDE: the clean build's volume {} was not removed: {err}",
                self.name
            );
        }
        lock(&HELD).remove(&self.name);
    }
}

/// Remove the clean builds' volumes on `engines` that the server of `runtime` has no build in now, and those of a server whose
/// runtime was deleted. One that does not go is logged.
pub(crate) fn sweep(engines: &[LocalEngine], runtime: &Path) {
    let (key, server) = (super::runtime_key(runtime), moqui_git::ci::driver::server_id());
    for engine in engines {
        let found = match engine.host.list_volumes(&[LABEL_CLEAN.to_string()]) {
            Ok(found) => found,
            Err(err) => {
                tracing::warn!(
                    "Dev AIDE: the clean builds' volumes on {} were not listed: {err}",
                    engine.name()
                );
                continue;
            }
        };
        // an engine that reads no filter lists every volume
        let all = found
            .into_iter()
            .filter(|volume| volume.labels.contains_key(LABEL_CLEAN));
        for volume in all {
            let own = volume.labels.get(LABEL_RUNTIME) == Some(&key)
                && volume.labels.get(moqui_git::ci::driver::LABEL_SERVER) == Some(&server);
            let left = if own {
                !lock(&HELD).contains(&volume.name)
            } else {
                slots::left_behind(&volume)
            };
            if !left {
                continue;
            }
            if let Err(err) = engine.host.remove_volume(&volume.name) {
                tracing::warn!(
                    "Dev AIDE: the clean build's volume {} left behind stays: {err}",
                    volume.name
                );
            }
        }
    }
}
