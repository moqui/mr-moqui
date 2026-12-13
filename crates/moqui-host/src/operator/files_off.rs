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

//! `moqui operator` on the files in a build with no server (no `axum` with a database): it has no operator commands of
//! its own, so only a server's socket answers.

use std::path::Path;

use moqui_lib::error::Error;
use serde_json::Value;

/// Never made in this build.
pub(crate) struct Files;

impl Files {
    /// # Errors
    ///
    /// Always: this build works on no runtime's seal.
    pub(crate) fn open() -> Result<Self, Error> {
        Err(Error::new(
            "this build has no server, so it works on no seal: run `moqui operator` from a build with one, or reach a \
             server with --socket",
        ))
    }

    pub(crate) fn seal_path(&self) -> &Path {
        Path::new("")
    }

    /// # Errors
    ///
    /// Never reached: [`Self::open`] makes none.
    pub(crate) fn call(&self, _request: Value) -> Result<Value, Error> {
        Err(Error::new("this build works on no seal"))
    }
}

/// Whether a server answers on `socket`.
pub(crate) fn answers(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}
