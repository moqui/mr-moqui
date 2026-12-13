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

//! A link whose device I/O is the host app's (plans/archive/Chat-Mesh.md §4.7, CM10): the Android app's USB host and
//! Bluetooth LE are Kotlin's, the codec and the session Rust's. The host opens, writes and closes the device for a
//! [`HostPort`]; what it reads it hands to the open link's [`HostFeed`], from any thread. On a stream (USB serial) the
//! feed takes bytes in any pieces; on Bluetooth ([`Framing::Datagram`]) each notification is one whole frame, and each
//! write the link makes is one frame, written as one GATT write.

use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use super::{Connector, Framing, Link};

/// The host's side of a link to one device.
pub trait HostPort: Send + Sync + 'static {
    /// Opens the device, returning once it is open (connected, its notifications on) or failed. What it reads goes to
    /// `feed` until it is closed; a loss the host sees is [`HostFeed::closed`].
    ///
    /// # Errors
    ///
    /// The device could not be opened (not there, not permitted, no answer).
    fn open(&self, feed: HostFeed) -> io::Result<()>;

    /// Writes to the open device: bytes on a stream, one whole frame on Bluetooth.
    ///
    /// # Errors
    ///
    /// The write failed or the device is not open.
    fn write(&self, data: &[u8]) -> io::Result<()>;

    /// Closes the device. Nothing more comes to the feed.
    fn close(&self);

    /// What the link is, for logs and the status (`usb 6790:29987`, `ble C0:FF:EE:00:11:22`).
    fn describe(&self) -> String;
}

enum HostRead {
    Data(Vec<u8>),
    Closed(String),
}

/// Where the host hands what it read from one open link. Cloned freely; a feed whose link has gone takes nothing.
#[derive(Clone)]
pub struct HostFeed {
    tx: Sender<HostRead>,
}

impl HostFeed {
    /// Bytes read (a stream), or one whole frame (Bluetooth); false once the link has gone. Empty data is passed over.
    pub fn data(&self, data: &[u8]) -> bool {
        data.is_empty() || self.tx.send(HostRead::Data(data.to_vec())).is_ok()
    }

    /// The host lost the device (unplugged, out of range, refused): the link ends with `reason`.
    pub fn closed(&self, reason: &str) {
        let _ = self.tx.send(HostRead::Closed(reason.to_string()));
    }
}

/// Opens a [`HostPort`] as a link, again after each loss, with the framing of its device.
pub struct HostConnector {
    port: Arc<dyn HostPort>,
    framing: Framing,
}

impl HostConnector {
    pub fn new(port: Arc<dyn HostPort>, framing: Framing) -> Self {
        HostConnector { port, framing }
    }
}

impl Connector for HostConnector {
    fn connect(&mut self) -> io::Result<Link> {
        let (tx, rx) = mpsc::channel();
        self.port.open(HostFeed { tx: tx.clone() })?;
        let port = Arc::clone(&self.port);
        Ok(Link {
            reader: Box::new(HostReader {
                rx,
                framing: self.framing,
                pending: Vec::new(),
            }),
            writer: Box::new(HostWriter {
                port: Arc::clone(&self.port),
            }),
            closer: Box::new(move || {
                port.close();
                // the reader is waiting on the feed: it ends now, not at the host's next word
                let _ = tx.send(HostRead::Closed("closed".to_string()));
            }),
            framing: self.framing,
        })
    }

    fn describe(&self) -> String {
        self.port.describe()
    }
}

/// The link's reader: what the host fed, in order. On a stream a piece longer than the caller's buffer is given over
/// several reads; on Bluetooth each read is one frame, never split or joined.
struct HostReader {
    rx: Receiver<HostRead>,
    framing: Framing,
    /// The rest of a stream piece longer than the last read's buffer.
    pending: Vec<u8>,
}

impl Read for HostReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.pending.is_empty() {
            match self.rx.recv() {
                Ok(HostRead::Data(data)) => self.pending = data,
                Ok(HostRead::Closed(reason)) => return Err(io::Error::new(io::ErrorKind::ConnectionAborted, reason)),
                // every feed and the closer gone: the link was dropped
                Err(_) => return Ok(0),
            }
        }
        if self.framing == Framing::Datagram && self.pending.len() > buf.len() {
            let len = self.pending.len();
            self.pending.clear();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a frame of {len} bytes is longer than the read's {} bytes", buf.len()),
            ));
        }
        let n = self.pending.len().min(buf.len());
        let rest = self.pending.split_off(n);
        if let Some(into) = buf.get_mut(..n) {
            into.copy_from_slice(&self.pending);
        }
        self.pending = rest;
        Ok(n)
    }
}

/// The link's writer: each `write` is the host's one write, taken whole (the driver writes a frame at a time).
struct HostWriter {
    port: Arc<dyn HostPort>,
}

impl Write for HostWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.port.write(data)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
