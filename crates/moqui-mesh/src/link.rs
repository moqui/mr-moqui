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

//! Links to a radio (plans/archive/Chat-Mesh.md §4.1 "Connections", §4.7): a [`Connector`] opens a [`Link`], a reader
//! and a writer with blocking I/O, again after each loss. Serial (feature `serial`, the `serialport` crate) and TCP
//! (feature `tcp`) are here, and [`host`]: a link whose device I/O is the host app's (the Android app's USB host and
//! Bluetooth LE, in Kotlin), bytes on a stream or whole frames on Bluetooth.

use std::io::{self, Read, Write};

pub use crate::meshcore::Framing;

pub mod host;
pub use host::{HostConnector, HostFeed, HostPort};

/// An open link: blocking halves, and a way to make a blocked read return so the link can be dropped.
pub struct Link {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    /// Ends the link: a blocked read returns (end of stream or an error) soon after.
    pub closer: Box<dyn FnMut() + Send>,
    /// How frames are delimited: [`Framing::Stream`] for serial and TCP, whose reads are bytes in any pieces;
    /// [`Framing::Datagram`] for Bluetooth, where each read is one whole frame and each write must be one.
    pub framing: Framing,
}

/// Opens a link to one radio; called again after the link is lost.
pub trait Connector: Send + 'static {
    fn connect(&mut self) -> io::Result<Link>;
    /// What the link is, for logs and the Mesh section (`tcp 192.168.1.40:5000`, `serial /dev/ttyACM0`).
    fn describe(&self) -> String;
}

/// A connector chosen at run time (a driver's, of a link the caller picked).
impl Connector for Box<dyn Connector> {
    fn connect(&mut self) -> io::Result<Link> {
        (**self).connect()
    }

    fn describe(&self) -> String {
        (**self).describe()
    }
}

#[cfg(feature = "tcp")]
pub use tcp::TcpConnector;

#[cfg(feature = "tcp")]
mod tcp {
    use std::io;
    use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
    use std::time::Duration;

    use super::{Connector, Framing, Link};

    /// A Wi-Fi companion's TCP port (5000 by default). The link has no authentication or encryption of its own, so
    /// the caller keeps it to local addresses (plan §4.2); this type does not judge the address.
    pub struct TcpConnector {
        host: String,
        port: u16,
        connect_timeout: Duration,
    }

    impl TcpConnector {
        pub fn new(host: impl Into<String>, port: u16) -> Self {
            TcpConnector {
                host: host.into(),
                port,
                connect_timeout: Duration::from_secs(5),
            }
        }

        pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
            self.connect_timeout = timeout;
            self
        }

        fn addresses(&self) -> io::Result<Vec<SocketAddr>> {
            Ok((self.host.as_str(), self.port).to_socket_addrs()?.collect())
        }

        /// A link to the first of `addresses` that answers, with no name to resolve: for a caller that checked the
        /// addresses itself (the server keeps a radio to local addresses) and must reach exactly those.
        ///
        /// # Errors
        ///
        /// The last address's failure, or none to try.
        pub fn connect_to(addresses: &[SocketAddr], timeout: Duration) -> io::Result<Link> {
            let mut last = io::Error::new(io::ErrorKind::NotFound, "no address to connect to");
            for addr in addresses {
                match TcpStream::connect_timeout(addr, timeout) {
                    Ok(stream) => {
                        stream.set_nodelay(true)?;
                        let reader = stream.try_clone()?;
                        let closer = stream.try_clone()?;
                        return Ok(Link {
                            reader: Box::new(reader),
                            writer: Box::new(stream),
                            closer: Box::new(move || {
                                let _ = closer.shutdown(Shutdown::Both);
                            }),
                            framing: Framing::Stream,
                        });
                    }
                    Err(e) => last = e,
                }
            }
            Err(last)
        }
    }

    impl Connector for TcpConnector {
        fn connect(&mut self) -> io::Result<Link> {
            let addresses = self.addresses()?;
            if addresses.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no address for {}", self.host),
                ));
            }
            TcpConnector::connect_to(&addresses, self.connect_timeout)
        }

        fn describe(&self) -> String {
            format!("tcp {}:{}", self.host, self.port)
        }
    }
}

#[cfg(feature = "serial")]
pub use serial::SerialConnector;

#[cfg(feature = "serial")]
mod serial {
    use std::io::{self, Read};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use super::{Connector, Framing, Link};

    /// A USB companion's serial port (`/dev/ttyACM0`, `COM5`). The read timeout is short so a closed link's reader
    /// notices within it; the reader sees the timeouts as `TimedOut` and reads again.
    pub struct SerialConnector {
        path: String,
        baud: u32,
    }

    impl SerialConnector {
        pub fn new(path: impl Into<String>, baud: u32) -> Self {
            SerialConnector {
                path: path.into(),
                baud,
            }
        }
    }

    /// A serial reader that ends the stream once closed, instead of timing out for ever.
    struct SerialReader {
        port: Box<dyn serialport::SerialPort>,
        closed: Arc<AtomicBool>,
    }

    impl Read for SerialReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            loop {
                if self.closed.load(Ordering::Relaxed) {
                    return Ok(0);
                }
                match self.port.read(buf) {
                    Err(e) if e.kind() == io::ErrorKind::TimedOut => continue,
                    other => return other,
                }
            }
        }
    }

    impl Connector for SerialConnector {
        fn connect(&mut self) -> io::Result<Link> {
            let port = serialport::new(&self.path, self.baud)
                .timeout(Duration::from_millis(200))
                .open()?;
            let reader = port.try_clone()?;
            let closed = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&closed);
            Ok(Link {
                reader: Box::new(SerialReader { port: reader, closed }),
                writer: Box::new(port),
                closer: Box::new(move || flag.store(true, Ordering::Relaxed)),
                framing: Framing::Stream,
            })
        }

        fn describe(&self) -> String {
            format!("serial {}", self.path)
        }
    }

    /// The serial ports the system lists, for the Mesh section's "add a radio".
    pub fn available_ports() -> Vec<String> {
        match serialport::available_ports() {
            Ok(ports) => ports.into_iter().map(|p| p.port_name).collect(),
            Err(e) => {
                tracing::warn!("listing serial ports failed: {e}");
                Vec::new()
            }
        }
    }
}

#[cfg(feature = "serial")]
pub use serial::available_ports;
