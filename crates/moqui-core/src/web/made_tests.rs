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

use super::*;
use crate::resource::source::ByteSource;

#[test]
fn a_body_with_nothing_to_send_says_so_until_its_wait_is_over() {
    let (sender, receiver) = std::sync::mpsc::sync_channel::<Chunk<String>>(4);
    let source = MadeSource::new("a body", receiver, b"a".to_vec(), Duration::from_millis(120))
        .idling(Duration::from_millis(50), b"\n");
    assert_eq!(source.read_at(0, 10).unwrap(), b"a");
    assert_eq!(source.read_at(1, 10).unwrap(), b"\n");
    // a chunk starts the wait again
    assert!(send_chunk(&sender, Ok(b"b".to_vec()), Duration::from_secs(1)));
    assert_eq!(source.read_at(2, 10).unwrap(), b"b");
    let mut position = 3;
    let error = loop {
        match source.read_at(position, 10) {
            Ok(bytes) => {
                assert_eq!(bytes, b"\n");
                position += 1;
            }
            Err(error) => break error,
        }
    };
    assert!(
        position > 3 && error.to_string().contains("a body stopped coming"),
        "{error}"
    );
    drop(source);
    assert!(!send_chunk(&sender, Ok(Vec::new()), Duration::from_secs(1)));
}
