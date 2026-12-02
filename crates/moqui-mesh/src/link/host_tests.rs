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

use std::io::{ErrorKind, Read, Write};
use std::sync::Mutex;

use super::*;

/// A port that keeps what the link wrote and the feed it was opened with.
#[derive(Default)]
struct Recorder {
    feed: Mutex<Option<HostFeed>>,
    written: Mutex<Vec<Vec<u8>>>,
    closed: Mutex<u32>,
    refuse: bool,
}

impl HostPort for Recorder {
    fn open(&self, feed: HostFeed) -> io::Result<()> {
        if self.refuse {
            return Err(io::Error::new(ErrorKind::PermissionDenied, "no permission"));
        }
        *self.feed.lock().unwrap() = Some(feed);
        Ok(())
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        self.written.lock().unwrap().push(data.to_vec());
        Ok(())
    }

    fn close(&self) {
        *self.closed.lock().unwrap() += 1;
    }

    fn describe(&self) -> String {
        "test".to_string()
    }
}

fn open(framing: Framing) -> (Arc<Recorder>, Link, HostFeed) {
    let port = Arc::new(Recorder::default());
    let link = HostConnector::new(port.clone(), framing).connect().unwrap();
    let feed = port.feed.lock().unwrap().clone().unwrap();
    (port, link, feed)
}

#[test]
fn a_stream_passes_bytes_through_in_order_over_short_reads() {
    let (_port, mut link, feed) = open(Framing::Stream);
    assert!(feed.data(&[1, 2, 3, 4, 5]));
    assert!(feed.data(&[]), "empty data is passed over, not an end");
    assert!(feed.data(&[6]));
    let mut got = Vec::new();
    let mut buf = [0u8; 2];
    while got.len() < 6 {
        let n = link.reader.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
    }
    assert_eq!(got, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn a_datagram_read_is_one_whole_frame() {
    let (_port, mut link, feed) = open(Framing::Datagram);
    let frame: Vec<u8> = (0..176u8).collect();
    feed.data(&frame);
    feed.data(&[0x83]);
    let mut buf = [0u8; 1024];
    assert_eq!(link.reader.read(&mut buf).unwrap(), 176);
    assert_eq!(&buf[..176], frame.as_slice());
    assert_eq!(
        link.reader.read(&mut buf).unwrap(),
        1,
        "the next frame is not joined to the first"
    );
    assert_eq!(buf[0], 0x83);

    // a frame longer than the read's buffer is an error, not two frames
    feed.data(&frame);
    let mut small = [0u8; 100];
    assert_eq!(link.reader.read(&mut small).unwrap_err().kind(), ErrorKind::InvalidData);
}

#[test]
fn each_write_is_one_host_write_and_the_closer_ends_the_read() {
    let (port, mut link, feed) = open(Framing::Datagram);
    link.writer.write_all(&[0x01, 0x03]).unwrap();
    link.writer.write_all(&[0x16, 0x03]).unwrap();
    assert_eq!(*port.written.lock().unwrap(), vec![vec![0x01, 0x03], vec![0x16, 0x03]]);

    (link.closer)();
    assert_eq!(*port.closed.lock().unwrap(), 1);
    assert_eq!(
        link.reader.read(&mut [0u8; 8]).unwrap_err().kind(),
        ErrorKind::ConnectionAborted
    );
    drop(link);
    assert!(!feed.data(&[1]), "a feed whose link has gone takes nothing");
}

#[test]
fn the_host_losing_the_device_ends_the_read_with_its_reason() {
    let (_port, mut link, feed) = open(Framing::Stream);
    feed.closed("unplugged");
    let err = link.reader.read(&mut [0u8; 8]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::ConnectionAborted);
    assert_eq!(err.to_string(), "unplugged");
}

#[test]
fn an_open_the_host_refuses_is_a_connect_error() {
    let port = Arc::new(Recorder {
        refuse: true,
        ..Recorder::default()
    });
    let err = HostConnector::new(port, Framing::Datagram).connect().err().unwrap();
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);
}
