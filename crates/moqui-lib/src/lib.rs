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

//! Standalone utilities. No `ExecutionContext`.
//!
//! Feature `http` links blocking `reqwest`. It is off unless a dependent enables it.

#[cfg(feature = "age")]
pub mod age;
pub mod barcode;
pub mod cache;
pub mod certificate;
pub mod codec;
pub mod collection;
pub mod color;
pub mod context_stack;
pub mod cron;
pub mod datefmt;
pub mod decimal_expr;
#[cfg(feature = "http")]
pub mod dev_ca;
#[cfg(feature = "docker")]
pub mod docker;
pub mod env;
pub mod error;
pub mod etl;
pub mod flatpak;
pub mod form_defaults;
pub mod format;
pub mod fs_link;
pub mod geo;
pub mod git_read;
pub mod histogram;
pub mod html_bounds;
pub mod html_md;
#[cfg(feature = "http")]
pub mod http;
pub mod json;
#[cfg(feature = "pin")]
pub mod lan;
pub mod mail_auth;
pub mod markdown;
pub mod net;
pub mod node;
pub mod object;
#[cfg(feature = "http")]
pub mod outbound_limits;
pub mod pim;
pub mod pmtiles;
pub mod private_fs;
pub mod proposal;
pub mod reconnect;
pub mod remote_login;
pub mod remote_url;
pub mod resource;
#[cfg(feature = "s3")]
pub mod s3;
pub mod safe_html;
pub mod shared_runtime;
pub mod shortcut;
pub mod signer;
#[cfg(feature = "sigv4")]
pub mod sigv4;
pub mod source_guard;
pub mod string;
pub mod sync;
pub mod test_budget;
pub mod text_edit;
#[cfg(feature = "pin")]
pub mod tls_pin;
pub mod vfs;
pub mod visible;
pub mod write_root;
pub mod xml_edit;

/// Marker so a downstream crate links this one.
pub fn candidate() -> &'static str {
    "moqui-lib"
}
