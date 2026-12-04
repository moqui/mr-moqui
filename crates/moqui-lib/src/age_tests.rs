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

use std::io::{Read, Write};

use base64::Engine as _;

use super::{b64, bech32, decrypt, Decryptor, Encryptor, Identity, Key, Recipient, CHUNK};

/// A key pair and a file that rage (pyrage 1.x) made, with one of its grease stanzas, whose body is two lines.
const IDENTITY: &str = "AGE-SECRET-KEY-1L30V3C6NPLGY2HV2MY5KH2UE0T7VHJDVD5LUTKW4ARAKFD42K6PQ32HY9N";
const RECIPIENT: &str = "age1wq8w30nsnlgp8nfdg3xrlftccpp5ae48rql8e7hxafjcse769arqjcc753";
const RAGE_FILE: &str = "YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSBPY2d5akZGVlRVWGtpOGlyS3BMMkxmd1ZvUy9QWjJkajZFWWx4dExGdVI4Cnp5WDRjRXE5REtmQWQ2KzFXV0UvSnJvODdLc2M4YTFVTEFuV3g2dG5ncXcKLT4gNi1ncmVhc2UgQ01TcCBiV3ZDO09HUCBxVXM7fgpYYm5XTlFubDRDWkJpUi96NEFFMnhCMUZKbWZmNSt2N040dkxUZksrQkxuTUlkZW5mSEpncWplTGRQWkFuYXkwCkMzaHlGVVFqS0FhMDJOY0VRZ2swNm4rdVJRaVpjNHNsMGFvbW44MlgwbEpKUWI5S0RtTQotLS0geVIrQzJJUEFXWnYybHUzUWhvME1FVXpkM2JRRWV5NTVvU0xpMWUzQmZsYwoHJV7gfvLwkzgJPMNLYm7uIURDjibyxMTH9Bj/C27UB9AEJaS5GtCSC0M5SGdrcK4=";

fn encrypt(recipient: &Recipient, plain: &[u8], write_size: usize) -> Vec<u8> {
    let mut writer = Encryptor::new(Vec::new(), recipient).unwrap();
    for piece in plain.chunks(write_size.max(1)) {
        writer.write_all(piece).unwrap();
    }
    writer.finish().unwrap()
}

#[test]
fn keys_parse_and_print_as_rage_does() {
    let identity = Identity::parse(IDENTITY).unwrap();
    assert_eq!(identity.secret_text(), IDENTITY);
    assert_eq!(identity.recipient().to_string(), RECIPIENT);
    assert_eq!(Recipient::parse(RECIPIENT).unwrap(), identity.recipient());
    assert!(Recipient::parse(&RECIPIENT.to_ascii_uppercase()).is_err());
    assert!(Recipient::parse(&RECIPIENT.replace('w', "q")).is_err());
    assert!(Recipient::parse(IDENTITY).is_err());
    assert!(Identity::parse(RECIPIENT).is_err());
}

#[test]
fn a_rage_file_decrypts() {
    let identity = Identity::parse(IDENTITY).unwrap();
    let file = base64::engine::general_purpose::STANDARD.decode(RAGE_FILE).unwrap();
    assert_eq!(decrypt(&identity, &mut file.as_slice()).unwrap(), b"hello from rage\n");
    let mut changed = file.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert!(decrypt(&identity, &mut changed.as_slice()).is_err());
    let other = Identity::generate().unwrap();
    assert!(decrypt(&other, &mut file.as_slice()).is_err());
}

#[test]
fn chunks_round_trip_at_every_boundary() {
    let identity = Identity::generate().unwrap();
    let recipient = identity.recipient();
    let chunk = 64 * 1024;
    for len in [0, 1, chunk - 1, chunk, chunk + 1, 2 * chunk, 2 * chunk + 7] {
        let plain: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        for write_size in [1000, chunk, 3 * chunk] {
            let sealed = encrypt(&recipient, &plain, write_size);
            assert_eq!(
                decrypt(&identity, &mut sealed.as_slice()).unwrap(),
                plain,
                "{len}/{write_size}"
            );
        }
        // a full last chunk is the last one, not followed by an empty one
        let sealed = encrypt(&recipient, &plain, chunk);
        let header_end = sealed.windows(4).position(|w| w == b"--- ").unwrap();
        let payload =
            sealed.len() - sealed[header_end..].iter().position(|b| *b == b'\n').unwrap() - header_end - 1 - 16;
        assert_eq!(payload, len + len.div_ceil(chunk).max(1) * 16, "{len}");
        // a file cut at a chunk boundary does not decrypt
        if len > chunk {
            let cut = &sealed[..sealed.len() - payload + chunk + 16];
            assert!(decrypt(&identity, &mut &cut[..]).is_err());
        }
    }
}

/// A stanza whose share is a low-order point (all zeros) gives the all-zero shared secret, a wrap key anyone can
/// compute: the file is refused, as the age spec requires, and encrypting to such a recipient is refused too.
#[test]
fn a_low_order_share_or_recipient_is_refused() {
    let identity = Identity::generate().unwrap();
    let zero = base64::engine::general_purpose::STANDARD_NO_PAD.encode([0_u8; 32]);
    let file = format!("age-encryption.org/v1\n-> X25519 {zero}\n{zero}\n--- {zero}\n");
    let err = decrypt(&identity, &mut file.as_bytes()).unwrap_err();
    assert!(err.to_string().contains("low-order"), "{err}");

    let low_order = Recipient::parse(&Recipient(Key::X25519([0_u8; 32])).to_string()).unwrap();
    assert!(Encryptor::new(Vec::new(), &low_order).is_err());
}

/// The identity the age spec gives as its example of a hybrid one: its Bech32 checksum holds here.
const SPEC_HYBRID_IDENTITY: &str = "AGE-SECRET-KEY-PQ-1XX76JRALNLXDMEW0CRK45QMCCH4X06SE84UN3VPM33W6HWDX0H3SK3ZQFR";

/// A hybrid (MLKEM768-X25519) key pair prints and parses as the spec's: `AGE-SECRET-KEY-PQ-1...` for the 32-byte seed
/// and `age1pq1...` for the 1216-byte public key, apart from the X25519 forms.
#[test]
fn hybrid_keys_parse_and_print_with_their_own_prefixes() {
    let spec = Identity::parse(SPEC_HYBRID_IDENTITY).unwrap();
    assert_eq!(spec.secret_text(), SPEC_HYBRID_IDENTITY);
    assert!(spec.recipient().is_hybrid());

    let identity = Identity::generate_hybrid().unwrap();
    assert!(identity.secret_text().starts_with("AGE-SECRET-KEY-PQ-1"));
    let recipient = identity.recipient();
    let text = recipient.to_string();
    assert!(text.starts_with("age1pq1"), "{text}");
    // 1216 bytes in 5-bit characters, the prefix, the separator and the checksum
    assert_eq!(text.len(), "age1pq".len() + 1 + (1216 * 8_usize).div_ceil(5) + 6);
    assert_eq!(Recipient::parse(&text).unwrap(), recipient);
    assert_eq!(Identity::parse(&identity.secret_text()).unwrap().recipient(), recipient);
    assert!(Recipient::parse(&text.to_ascii_uppercase()).is_err());
    assert!(Identity::parse(&text).is_err());
    // an X25519 recipient's bytes under the hybrid prefix are not a hybrid key
    assert!(Recipient::parse(&bech32::encode("age1pq", &[7_u8; 32])).is_err());
    assert!(!Identity::parse(IDENTITY).unwrap().recipient().is_hybrid());
}

/// A file sealed to a hybrid recipient has the one `mlkem768x25519` stanza of the spec (the 1120-byte encapsulated
/// key as its argument, a 32-byte body) and opens with that identity only.
#[test]
fn a_file_to_a_hybrid_recipient_opens_with_its_identity_only() {
    let identity = Identity::generate_hybrid().unwrap();
    let plain: Vec<u8> = (0..(CHUNK + 300)).map(|i| (i % 253) as u8).collect();
    let sealed = encrypt(&identity.recipient(), &plain, 5000);
    let header_end = sealed.windows(4).position(|w| w == b"\n---").unwrap();
    let header = std::str::from_utf8(&sealed[..header_end]).unwrap();
    let lines: Vec<&str> = header.split('\n').collect();
    assert_eq!(lines.len(), 3, "{header}");
    assert_eq!(lines[0], "age-encryption.org/v1");
    let args: Vec<&str> = lines[1].split(' ').collect();
    assert_eq!(args[..2], ["->", "mlkem768x25519"]);
    assert_eq!(args.len(), 3);
    assert_eq!(b64().decode(args[2]).unwrap().len(), 1120);
    assert_eq!(b64().decode(lines[2]).unwrap().len(), 32);

    assert_eq!(decrypt(&identity, &mut sealed.as_slice()).unwrap(), plain);
    let other = Identity::generate_hybrid().unwrap();
    assert!(decrypt(&other, &mut sealed.as_slice()).is_err());
    let x25519 = Identity::generate().unwrap();
    let err = decrypt(&x25519, &mut sealed.as_slice()).unwrap_err();
    assert!(err.to_string().contains("no stanza for this identity"), "{err}");
    // and a hybrid identity finds no stanza of its own in an X25519 file
    let to_x25519 = encrypt(&x25519.recipient(), b"plain", 100);
    assert!(decrypt(&identity, &mut to_x25519.as_slice()).is_err());
}

/// The spec's checks of a hybrid stanza, made before anything is decrypted: exactly two arguments, the second the
/// base64 of 1120 bytes, and a body of exactly 32 bytes.
#[test]
fn a_malformed_hybrid_stanza_is_refused() {
    let identity = Identity::generate_hybrid().unwrap();
    let sealed = encrypt(&identity.recipient(), b"plain", 100);
    let header_end = sealed.windows(4).position(|w| w == b"\n---").unwrap();
    let header = std::str::from_utf8(&sealed[..header_end]).unwrap();
    let lines: Vec<&str> = header.split('\n').collect();
    let enc = lines[1].rsplit(' ').next().unwrap();
    let file = |stanza: String| {
        let mut out = format!("age-encryption.org/v1\n{stanza}\n").into_bytes();
        out.extend_from_slice(&sealed[header_end + 1..]);
        out
    };
    // unchanged, it opens: the MAC covers the same header bytes
    let whole = file(format!("-> mlkem768x25519 {enc}\n{}", lines[2]));
    assert_eq!(decrypt(&identity, &mut whole.as_slice()).unwrap(), b"plain");
    let short_enc = b64().encode([1_u8; 1119]);
    let long_body = b64().encode([1_u8; 33]);
    for stanza in [
        format!("-> mlkem768x25519 {enc} extra\n{}", lines[2]),
        format!("-> mlkem768x25519 {short_enc}\n{}", lines[2]),
        format!("-> mlkem768x25519 {enc}\n{long_body}"),
    ] {
        let err = decrypt(&identity, &mut file(stanza.clone()).as_slice()).unwrap_err();
        assert!(err.to_string().contains("stanza"), "{err}: {}", &stanza[..40]);
    }
}

/// A reader that hands out at most `step` bytes a call, as a pipe or a slow file can.
struct Trickle<'a> {
    data: &'a [u8],
    step: usize,
}

impl Read for Trickle<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let take = self.step.min(out.len()).min(self.data.len());
        out[..take].copy_from_slice(&self.data[..take]);
        self.data = &self.data[take..];
        Ok(take)
    }
}

/// SEC-CLI-114: a sealed backup is read back as a stream, a chunk in memory at a time, whatever sizes its source hands
/// out and its reader asks for; another identity's file, a changed byte and a file cut at a chunk's end are refused.
#[test]
fn a_stream_reads_back_in_pieces_and_refuses_another_key_a_change_or_a_cut() {
    let identity = Identity::generate().unwrap();
    let chunk = 64 * 1024;
    let plain: Vec<u8> = (0..3 * chunk + 11).map(|i| (i % 253) as u8).collect();
    let sealed = encrypt(&identity.recipient(), &plain, 7000);
    for (step, read_size) in [(1, 1), (7, 4096), (chunk + 3, 10), (usize::MAX, 3 * chunk)] {
        let mut reader = Decryptor::new(Trickle { data: &sealed, step }, &identity).unwrap();
        let mut out = Vec::new();
        let mut buffer = vec![0_u8; read_size];
        loop {
            let read = reader.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buffer[..read]);
        }
        assert_eq!(out, plain, "{step}/{read_size}");
    }

    let other = Identity::generate().unwrap();
    assert!(
        Decryptor::new(sealed.as_slice(), &other).is_err(),
        "another identity opens it"
    );

    let mut changed = sealed.clone();
    let last = changed.len() - 5;
    changed[last] ^= 1;
    let mut out = Vec::new();
    let read = Decryptor::new(changed.as_slice(), &identity)
        .unwrap()
        .read_to_end(&mut out);
    assert!(read.is_err(), "a changed byte goes unseen");

    let payload_start = sealed.len() - (plain.len() + 4 * 16);
    let cut = &sealed[..payload_start + 2 * (chunk + 16)];
    let mut out = Vec::new();
    let read = Decryptor::new(cut, &identity).unwrap().read_to_end(&mut out);
    assert!(read.is_err(), "a file cut at a chunk's end reads as a shorter one");
    assert!(out.len() < plain.len());
}
