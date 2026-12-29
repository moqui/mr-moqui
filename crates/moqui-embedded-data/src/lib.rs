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

//! The [`Payload`] of a moqui binary: the runtime files as build.rs packed them, the OpenSearch and Chromium archives
//! under their features, and the source revision. `moqui_embedded` reads them.
//!
//! A binary links this crate by naming it (`use moqui_embedded_data as _;`), which keeps the entry below. No library
//! depends on it: whatever does is compiled again after each edit to a runtime file and each commit.

use moqui_embedded::programs::Archive;
use moqui_embedded::{Level, Payload};

moqui_embedded::submit! {
    Payload {
        blob: include_bytes!(concat!(env!("OUT_DIR"), "/embedded.bin")),
        index: include_str!(concat!(env!("OUT_DIR"), "/embedded.idx")),
        level: Level::from_features(cfg!(feature = "production"), cfg!(feature = "all")),
        opensearch: OPENSEARCH,
        chromium: CHROMIUM,
        revision: env!("MOQUI_GIT_REVISION"),
    }
}

#[cfg(feature = "opensearch")]
const OPENSEARCH: Option<Archive> = Some(Archive {
    bytes: include_bytes!(env!("MOQUI_OPENSEARCH_STAGED")),
    version: env!("MOQUI_OPENSEARCH_EMBEDDED_VERSION"),
});
#[cfg(not(feature = "opensearch"))]
const OPENSEARCH: Option<Archive> = None;

#[cfg(feature = "chromium")]
const CHROMIUM: Option<Archive> = Some(Archive {
    bytes: include_bytes!(env!("MOQUI_CHROMIUM_STAGED")),
    version: env!("MOQUI_CHROMIUM_EMBEDDED_REVISION"),
});
#[cfg(not(feature = "chromium"))]
const CHROMIUM: Option<Archive> = None;

#[cfg(test)]
mod tests;
