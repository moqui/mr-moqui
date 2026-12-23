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

use std::net::IpAddr;
use std::time::{Duration, Instant};

use super::attempts::{SourceAttempts, UpRefusals};
use super::{new_key, read_answer, write_answer, Answer, Backoff, Identity};

#[tokio::test]
async fn an_answer_reads_back_as_written_and_a_long_one_is_cut() {
    let (mut client, mut server) = tokio::io::duplex(4096);
    write_answer(&mut server, Answer::Refused, "revoked").await.unwrap();
    write_answer(&mut server, Answer::Ok, &"x".repeat(5000)).await.unwrap();
    assert_eq!(
        read_answer(&mut client).await.unwrap(),
        (Answer::Refused, "revoked".to_string())
    );
    let (answer, text) = read_answer(&mut client).await.unwrap();
    assert_eq!(answer, Answer::Ok);
    assert_eq!(text.len(), 1024);
}

#[test]
fn the_backoff_doubles_to_its_cap_with_jitter_in_the_upper_half() {
    let backoff = Backoff::default();
    assert_eq!(backoff.delay(0, 0.0), Duration::from_millis(500));
    assert_eq!(backoff.delay(0, 1.0), Duration::from_secs(1));
    assert_eq!(backoff.delay(3, 1.0), Duration::from_secs(8));
    assert_eq!(backoff.delay(10, 1.0), Duration::from_secs(30));
    assert_eq!(backoff.delay(40, 0.0), Duration::from_secs(15));
    assert_eq!(Backoff::refused().delay(20, 1.0), Duration::from_secs(600));
    for _ in 0..20 {
        let jitter = super::jitter();
        assert!((0.0..1.0).contains(&jitter), "{jitter}");
    }
}

#[test]
fn a_node_key_gives_the_same_fingerprint_each_time_and_a_bad_one_is_refused() {
    let key = new_key().unwrap();
    let first = Identity::from_key(&key, "local-1").unwrap();
    let again = Identity::from_key(&key, "local-1").unwrap();
    assert_eq!(first.fingerprint, again.fingerprint);
    assert_eq!(first.fingerprint.len(), 64);
    let other = Identity::from_key(&new_key().unwrap(), "local-1").unwrap();
    assert_ne!(first.fingerprint, other.fingerprint);
    assert!(Identity::from_key("not base64!", "x").is_err());
    assert!(Identity::from_key("AAAA", "x").is_err());
}

#[test]
fn a_generated_secret_seeds_an_ed25519_link_key_with_a_stable_fingerprint() {
    use base64::Engine as _;
    let seed = base64::engine::general_purpose::STANDARD.encode([7_u8; 32]);
    let first = Identity::from_key(&seed, "moqui-edge-link").unwrap();
    let again = Identity::from_key(&seed, "moqui-edge-link").unwrap();
    assert_eq!(first.fingerprint, again.fingerprint);
    assert_eq!(
        crate::tls_pin::public_key_sha256(&first.cert()).map(|digest| crate::tls_pin::hex(&digest)),
        Some(first.fingerprint.clone())
    );
    let other = base64::engine::general_purpose::STANDARD.encode([8_u8; 32]);
    assert_ne!(Identity::from_key(&other, "x").unwrap().fingerprint, first.fingerprint);
}

/// Pair attempts count by /64 and start again after the window; sources whose window ended are swept once a window,
/// so the table does not keep them (HL-032).
#[test]
fn pair_attempts_count_by_source_in_a_window() {
    let mut attempts = SourceAttempts::default();
    let window = Duration::from_secs(600);
    let t0 = Instant::now();
    let a: IpAddr = "2001:db8:7:7::1".parse().unwrap();
    let a2: IpAddr = "2001:db8:7:7::2".parse().unwrap();
    assert!(attempts.allowed(a, t0, window, 2));
    assert!(attempts.allowed(a2, t0, window, 2));
    assert!(!attempts.allowed(a, t0, window, 2), "the third from the /64");
    let v4: IpAddr = "198.51.100.9".parse().unwrap();
    let mapped: IpAddr = "::ffff:198.51.100.9".parse().unwrap();
    assert!(attempts.allowed(v4, t0, window, 1));
    assert!(
        !attempts.allowed(mapped, t0, window, 1),
        "an IPv4-mapped address is its IPv4 one"
    );
    assert_eq!(attempts.sources(), 2);
    let later = t0 + window + Duration::from_secs(1);
    assert!(attempts.allowed(a, later, window, 2), "a new window");
    assert_eq!(attempts.sources(), 1, "the expired source was swept");
}

/// SEC-CLU-84: refused up connections are counted by source, and a source that reached the limit in the window is
/// refused before its key is looked up; asking does not count, and the next window starts again.
#[test]
fn refused_up_connections_are_counted_by_source() {
    let mut refused = SourceAttempts::default();
    let window = Duration::from_secs(600);
    let t0 = Instant::now();
    let ip: IpAddr = "203.0.113.84".parse().unwrap();
    assert!(!refused.reached(ip, t0, window, 2));
    assert_eq!(refused.charge(ip, t0, window), 1);
    assert!(!refused.reached(ip, t0, window, 2), "asking does not count");
    assert_eq!(refused.charge(ip, t0, window), 2);
    assert!(refused.reached(ip, t0, window, 2));
    assert!(
        !refused.reached("203.0.113.85".parse().unwrap(), t0, window, 2),
        "another source"
    );
    assert!(!refused.reached(ip, t0 + window, window, 2), "a new window");
}

/// A source that had its limit of refused up connections is refused before the look-up, but not with a key paired here,
/// so a paired node behind the same address links; only the first few refusals are for the log.
#[test]
fn a_paired_key_links_from_a_source_refused_often() {
    let refusals = UpRefusals::default();
    let window = Duration::from_secs(600);
    let ip: IpAddr = "203.0.113.84".parse().unwrap();
    refusals.note_known("paired");
    let logged: Vec<bool> = (0..4).map(|_| refusals.count(ip, window)).collect();
    assert_eq!(logged, [true, true, true, false]);
    assert!(refusals.refuses("another", ip, window, 4));
    assert!(!refusals.refuses("paired", ip, window, 4));
    assert!(!refusals.refuses("another", ip, window, 5), "under the limit");
}
