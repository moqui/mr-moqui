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

//! The limits on what [`crate::http::RestClient`] and [`crate::http::send_limited`] send: how long a URL and a request's headers may be (OWASP ASVS 4.2.5:
//! a receiver answers one that is too long with an error of its own, or none), and how many requests are open at once
//! (13.2.6: without a limit a slow service that many calls wait on takes the threads and sockets of the process). A server
//! gives the conf's (`resource-facade@outbound-max-uri-length` and beside it, [`install`]); a client program has none.

use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::error::Error;
use crate::sync::{lock, wait_timeout};

/// The limits, each 0 for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// The characters of a URL.
    pub max_uri_length: usize,
    /// The bytes of a request's headers, names and values together.
    pub max_header_bytes: usize,
    /// The requests open at once in the process, each from its send to the end of its response's body.
    pub max_connections: usize,
}

/// Reads the conf's limits as they are now ([`install`]).
static INSTALLED: OnceLock<fn() -> Limits> = OnceLock::new();

/// Hold every client of this process to the limits `read` answers: moqui-core's at its boot, which has the conf. The first
/// one given stays.
pub fn install(read: fn() -> Limits) {
    let _ = INSTALLED.set(read);
}

/// The limits installed, none of them without an install.
pub(crate) fn installed() -> Limits {
    INSTALLED.get().map(|read| read()).unwrap_or_default()
}

impl Limits {
    /// Those of the conf as shipped, for a setting that is not a number.
    pub const SHIPPED: Self = Self {
        max_uri_length: 16_384,
        max_header_bytes: 65_536,
        max_connections: 512,
    };

    /// Refuse a request whose URL or headers (`header_bytes`, names and values together) are longer than the limits,
    /// before a connection is made for it. `shown` is the URL as a message may show it.
    pub(crate) fn check_size(self, url: &str, header_bytes: usize, shown: &str) -> Result<(), Error> {
        if self.max_uri_length > 0 && url.len() > self.max_uri_length {
            return Err(Error::new(format!(
                "the URL {shown} is {} characters long, more than the {} a request may have \
                 (resource-facade@outbound-max-uri-length)",
                url.len(),
                self.max_uri_length
            )));
        }
        if self.max_header_bytes > 0 && header_bytes > self.max_header_bytes {
            return Err(Error::new(format!(
                "the headers of the request to {shown} are {header_bytes} bytes, more than the {} a request may have \
                 (resource-facade@outbound-max-header-bytes)",
                self.max_header_bytes
            )));
        }
        Ok(())
    }
}

/// The requests open now, and the callers that wait for one of them to end.
#[derive(Debug)]
pub(crate) struct Slots {
    open: Mutex<usize>,
    freed: Condvar,
}

/// The process's requests.
pub(crate) static OPEN: Slots = Slots::new();

impl Slots {
    pub(crate) const fn new() -> Self {
        Self {
            open: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    /// A place for one request among `max` (0 for no limit), waiting up to `wait` for one to end; `stopped` is asked every
    /// 100 ms whether the caller still wants it.
    pub(crate) fn take(&'static self, max: usize, wait: Duration, stopped: impl Fn() -> bool) -> Result<Slot, Error> {
        const CHECK: Duration = Duration::from_millis(100);
        let until = Instant::now() + wait;
        let mut open = lock(&self.open);
        while max > 0 && *open >= max {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || stopped() {
                return Err(Self::full(max));
            }
            open = wait_timeout(&self.freed, open, left.min(CHECK)).0;
        }
        *open += 1;
        Ok(Slot(self))
    }

    /// [`Self::take`] with no wait, for a caller that waits in its own way.
    #[cfg(feature = "http")]
    pub(crate) fn try_take(&'static self, max: usize) -> Option<Slot> {
        let mut open = lock(&self.open);
        (max == 0 || *open < max).then(|| {
            *open += 1;
            Slot(self)
        })
    }

    pub(crate) fn full(max: usize) -> Error {
        Error::new(format!(
            "{max} requests to other servers are open, as many as may be \
             (resource-facade@outbound-max-connections)"
        ))
    }
}

/// One request's place, given back when it is dropped.
#[derive(Debug)]
#[must_use = "the place is given back when this is dropped"]
pub(crate) struct Slot(&'static Slots);

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = lock(&self.0.open);
        *open = open.saturating_sub(1);
        drop(open);
        self.0.freed.notify_one();
    }
}

/// A response's body that holds its request's place until it is dropped.
pub(crate) struct HeldBody {
    pub(crate) body: Box<dyn std::io::Read + Send>,
    pub(crate) _slot: Slot,
}

impl std::io::Read for HeldBody {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.body.read(buffer)
    }
}
