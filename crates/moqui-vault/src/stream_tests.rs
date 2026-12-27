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

use std::io::Cursor;

use sha2::{Digest as _, Sha256};

use super::*;
use crate::rng::TestRng;
use crate::text::{hex, unhex};

fn test_key(rng: &mut TestRng) -> Key32 {
    Key32::random(rng)
}

fn pattern_bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| ((i * 31 + 17) & 0xff) as u8).collect()
}

/// Reader that yields at most `max_read` bytes per `read` call, testing partial-read handling.
struct SmallChunkReader<'a> {
    data: &'a [u8],
    pos: usize,
    max_read: usize,
}

impl<'a> SmallChunkReader<'a> {
    fn new(data: &'a [u8], max_read: usize) -> Self {
        Self { data, pos: 0, max_read }
    }
}

impl Read for SmallChunkReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.data.len() {
            return Ok(0);
        }
        let n = buf.len().min(self.max_read).min(self.data.len() - self.pos);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

#[test]
fn header_round_trips_and_validates_bounds() {
    let mut rng = TestRng::new("stream-header");
    let h_known = StreamHeader::new(DEFAULT_CHUNK_SIZE, Some(123_456), &mut rng).unwrap();
    let encoded = h_known.to_bytes().unwrap();
    assert_eq!(encoded.len(), HEADER_LEN);
    assert_eq!(&encoded[..8], &HEADER_MAGIC);
    assert_eq!(StreamHeader::from_bytes(&encoded).unwrap(), h_known);
    assert_eq!(h_known.chunk_count(), Some(2));
    assert_eq!(h_known.ciphertext_len(), Some(40 + 123_456 + 2 * 16));

    let h_stream = StreamHeader::new(MIN_CHUNK_SIZE, None, &mut rng).unwrap();
    let encoded_s = h_stream.to_bytes().unwrap();
    assert_eq!(encoded_s[9], 0);
    assert_eq!(&encoded_s[32..40], &[0u8; 8]);
    assert_eq!(StreamHeader::from_bytes(&encoded_s).unwrap(), h_stream);
    assert_eq!(h_stream.chunk_count(), None);
    assert_eq!(h_stream.ciphertext_len(), None);

    // Out-of-bounds chunk sizes refused.
    assert!(matches!(
        StreamHeader::new(MIN_CHUNK_SIZE - 1, None, &mut rng),
        Err(Error::Format(_))
    ));
    assert!(matches!(
        StreamHeader::new(MAX_CHUNK_SIZE + 1, None, &mut rng),
        Err(Error::Format(_))
    ));
    assert!(StreamHeader::new(MAX_CHUNK_SIZE, Some(0), &mut rng).is_ok());

    // Malformed encoded headers refused.
    assert!(matches!(
        StreamHeader::from_bytes(&encoded[..HEADER_LEN - 1]),
        Err(Error::Format(_))
    ));

    let mut bad_magic = encoded;
    bad_magic[0] ^= 0xff;
    assert!(matches!(StreamHeader::from_bytes(&bad_magic), Err(Error::Format(_))));

    let mut bad_ver = encoded;
    bad_ver[8] = 2;
    assert!(matches!(StreamHeader::from_bytes(&bad_ver), Err(Error::Format(_))));

    let mut bad_flags = encoded;
    bad_flags[9] = 0x02;
    assert!(matches!(StreamHeader::from_bytes(&bad_flags), Err(Error::Format(_))));

    let mut bad_reserved = encoded;
    bad_reserved[10] = 1;
    assert!(matches!(StreamHeader::from_bytes(&bad_reserved), Err(Error::Format(_))));

    let mut bad_stream_len = encoded_s;
    bad_stream_len[39] = 1;
    assert!(matches!(
        StreamHeader::from_bytes(&bad_stream_len),
        Err(Error::Format(_))
    ));
}

#[test]
fn round_trip_empty_one_byte_exact_multiples_and_multi_chunk() {
    let mut rng = TestRng::new("stream-roundtrip");
    let key = test_key(&mut rng);
    let aad = b"object:round-trip-test";
    let cs = MIN_CHUNK_SIZE; // 4096

    let sizes = [
        0usize,
        1,
        17,
        cs as usize - 1,
        cs as usize,
        cs as usize + 1,
        2 * cs as usize,
        3 * cs as usize,
        4 * cs as usize + 777, // 5 chunks
    ];

    for &size in &sizes {
        let pt = pattern_bytes(size);
        let ct = encrypt_bytes(&key, aad, cs, &pt, &mut rng).unwrap();
        let expected_chunks = chunk_count_for_plaintext_len(cs, size as u64);
        assert_eq!(
            ct.len(),
            HEADER_LEN + size + (expected_chunks as usize) * TAG_LEN,
            "size={size}"
        );

        let header = StreamHeader::from_bytes(&ct).unwrap();
        assert_eq!(header.total_plaintext_len, Some(size as u64));
        assert_eq!(header.ciphertext_len(), Some(ct.len() as u64));
        assert_eq!(
            plaintext_len_from_ciphertext_len(&header, ct.len() as u64).unwrap(),
            size as u64
        );

        let dec = decrypt_bytes(&key, aad, &ct).unwrap();
        assert_eq!(&dec[..], &pt[..], "decrypt_bytes mismatch for size={size}");

        // Streaming Read -> Write in streaming mode (unknown length) with tiny partial reads.
        let mut ct_stream = Vec::new();
        let mut r = SmallChunkReader::new(&pt, 137);
        let stream_hdr = encrypt_stream(&key, aad, cs, None, &mut r, &mut ct_stream, &mut rng).unwrap();
        assert_eq!(stream_hdr.total_plaintext_len, None);
        assert_eq!(ct_stream.len(), ct.len());
        assert_eq!(
            plaintext_len_from_ciphertext_len(&stream_hdr, ct_stream.len() as u64).unwrap(),
            size as u64
        );

        let mut pt_out = Vec::new();
        let mut cr = SmallChunkReader::new(&ct_stream, 211);
        let dec_hdr = decrypt_stream(&key, aad, &mut cr, &mut pt_out).unwrap();
        assert_eq!(dec_hdr, stream_hdr);
        assert_eq!(pt_out, pt, "decrypt_stream mismatch for size={size}");
    }
}

#[test]
fn round_trip_default_64k_chunk_size() {
    let mut rng = TestRng::new("stream-64k");
    let key = test_key(&mut rng);
    let pt = pattern_bytes(DEFAULT_CHUNK_SIZE as usize * 2 + 1234);
    let ct = encrypt_bytes(&key, b"blob-64k", DEFAULT_CHUNK_SIZE, &pt, &mut rng).unwrap();
    assert_eq!(ct.len(), HEADER_LEN + pt.len() + 3 * TAG_LEN);
    let dec = decrypt_bytes(&key, b"blob-64k", &ct).unwrap();
    assert_eq!(&dec[..], &pt[..]);
}

#[test]
fn incremental_encryptor_and_decryptor_with_irregular_slices() {
    let mut rng = TestRng::new("stream-incremental");
    let key = test_key(&mut rng);
    let cs = MIN_CHUNK_SIZE;
    let pt = pattern_bytes(cs as usize * 3 + 500);

    let mut enc = ChunkedEncryptor::new(&key, b"inc", cs, Some(pt.len() as u64), &mut rng).unwrap();
    let mut ct = enc.header_bytes().to_vec();
    // Pass in odd-sized slices including empty slices.
    let mut pos = 0;
    let steps = [0, 1, 19, 4096, 0, 5000, 333, 99999];
    for &step in steps.iter().cycle() {
        if pos >= pt.len() {
            break;
        }
        let end = (pos + step).min(pt.len());
        enc.update(&pt[pos..end], &mut ct).unwrap();
        pos = end;
    }
    enc.finish(&mut ct).unwrap();

    let mut dec = ChunkedDecryptor::new(&ct[..HEADER_LEN], &key, b"inc").unwrap();
    let body = &ct[HEADER_LEN..];
    let mut out = Vec::new();
    let mut cpos = 0;
    for &step in [0, 7, 16, 4112, 1, 3000, 99999].iter().cycle() {
        if cpos >= body.len() {
            break;
        }
        let end = (cpos + step).min(body.len());
        dec.update(&body[cpos..end], &mut out).unwrap();
        cpos = end;
    }
    dec.finish(&mut out).unwrap();
    assert_eq!(out, pt);
}

#[test]
fn random_access_range_decryption_matches_plaintext_byte_for_byte() {
    let mut rng = TestRng::new("stream-range");
    let key = test_key(&mut rng);
    let aad = b"seekable-object";
    let cs = MIN_CHUNK_SIZE; // 4096
                             // 5 chunks: 4 full chunks (16384 bytes) + 901 bytes = 17285 bytes
    let pt = pattern_bytes(cs as usize * 4 + 901);
    let ct = encrypt_bytes(&key, aad, cs, &pt, &mut rng).unwrap();
    let header = StreamHeader::from_bytes(&ct).unwrap();
    assert_eq!(header.chunk_count(), Some(5));

    // Verify single-chunk decryption via decrypt_chunk_at for every chunk.
    let stride = header.ciphertext_chunk_stride() as usize;
    for chunk_idx in 0u64..5 {
        let start = HEADER_LEN + (chunk_idx as usize) * stride;
        let is_final = chunk_idx == 4;
        let end = if is_final { ct.len() } else { start + stride };
        let chunk_pt = decrypt_chunk_at(&header, &key, aad, chunk_idx, &ct[start..end], is_final).unwrap();
        let pt_start = (chunk_idx as usize) * (cs as usize);
        let pt_end = (pt_start + cs as usize).min(pt.len());
        assert_eq!(&chunk_pt[..], &pt[pt_start..pt_end]);

        // Wrong finality or wrong chunk index must fail.
        assert!(decrypt_chunk_at(&header, &key, aad, chunk_idx, &ct[start..end], !is_final).is_err());
        assert_eq!(
            decrypt_chunk_at(&header, &key, aad, chunk_idx + 1, &ct[start..end], is_final),
            Err(Error::Open)
        );
    }

    // Test arbitrary mid-stream and boundary plaintext ranges.
    let ranges: [(u64, u64); 8] = [
        (0, 1),
        (0, 4096),
        (4095, 2),     // crosses chunk 0 -> 1
        (5000, 9000),  // spans chunks 1..=3
        (4096, 4096),  // exact chunk 1
        (12000, 5285), // spans chunks 2..=4 (ends at EOF)
        (16384, 901),  // exact final chunk
        (17284, 1),    // final byte
    ];
    for (offset, len) in ranges {
        let range = ciphertext_range_for_plaintext_range(&header, offset, len).unwrap();
        let (first_chunk, last_chunk, byte_start, byte_end) = range.as_tuple();
        assert_eq!(first_chunk, offset / u64::from(cs));
        assert_eq!(last_chunk, (offset + len - 1) / u64::from(cs));
        let last_is_final = last_chunk + 1 == header.chunk_count().unwrap();
        let ct_slice = &ct[byte_start as usize..byte_end as usize];
        let pt_slice = decrypt_plaintext_range(&header, &key, aad, offset, len, ct_slice, last_is_final).unwrap();
        assert_eq!(
            &pt_slice[..],
            &pt[offset as usize..(offset + len) as usize],
            "range ({offset}, {len}) mismatch"
        );
    }

    // Also test range decryption in streaming mode (total_plaintext_len = None) where caller clamps byte_end to file size.
    let mut ct_stream = Vec::new();
    let hdr_stream = encrypt_stream(&key, aad, cs, None, &mut Cursor::new(&pt), &mut ct_stream, &mut rng).unwrap();
    let total_pt = plaintext_len_from_ciphertext_len(&hdr_stream, ct_stream.len() as u64).unwrap();
    assert_eq!(total_pt, pt.len() as u64);
    let total_chunks = chunk_count_for_plaintext_len(cs, total_pt);
    let r = ciphertext_range_for_plaintext_range(&hdr_stream, 12000, 5285).unwrap();
    let clamped_end = (r.byte_offset_end as usize).min(ct_stream.len());
    let pt_slice = decrypt_plaintext_range(
        &hdr_stream,
        &key,
        aad,
        12000,
        5285,
        &ct_stream[r.byte_offset_start as usize..clamped_end],
        r.last_chunk + 1 == total_chunks,
    )
    .unwrap();
    assert_eq!(&pt_slice[..], &pt[12000..17285]);

    // Invalid ranges refused.
    assert!(ciphertext_range_for_plaintext_range(&header, 0, 0).is_err());
    assert!(ciphertext_range_for_plaintext_range(&header, pt.len() as u64, 1).is_err());
    assert!(ciphertext_range_for_plaintext_range(&header, pt.len() as u64 - 5, 6).is_err());
}

#[test]
fn tamper_reordered_chunks_fails() {
    let mut rng = TestRng::new("stream-reorder");
    let key = test_key(&mut rng);
    let cs = MIN_CHUNK_SIZE;
    let stride = cs as usize + TAG_LEN;
    let pt = pattern_bytes(cs as usize * 3);
    let ct = encrypt_bytes(&key, b"aad", cs, &pt, &mut rng).unwrap();

    // Swap chunk 0 and chunk 1.
    let mut swapped = ct.clone();
    let c0 = ct[HEADER_LEN..HEADER_LEN + stride].to_vec();
    let c1 = ct[HEADER_LEN + stride..HEADER_LEN + 2 * stride].to_vec();
    swapped[HEADER_LEN..HEADER_LEN + stride].copy_from_slice(&c1);
    swapped[HEADER_LEN + stride..HEADER_LEN + 2 * stride].copy_from_slice(&c0);
    assert_eq!(decrypt_bytes(&key, b"aad", &swapped), Err(Error::Open));

    // Duplicate chunk 0 into chunk 1.
    let mut dup = ct.clone();
    dup[HEADER_LEN + stride..HEADER_LEN + 2 * stride].copy_from_slice(&c0);
    assert_eq!(decrypt_bytes(&key, b"aad", &dup), Err(Error::Open));

    // Drop chunk 0 so chunk 1 becomes chunk 0.
    let mut dropped_first = Vec::new();
    dropped_first.extend_from_slice(&ct[..HEADER_LEN]);
    dropped_first.extend_from_slice(&ct[HEADER_LEN + stride..]);
    assert_eq!(decrypt_bytes(&key, b"aad", &dropped_first), Err(Error::Open));
}

#[test]
fn tamper_truncation_fails() {
    let mut rng = TestRng::new("stream-truncation");
    let key = test_key(&mut rng);
    let cs = MIN_CHUNK_SIZE;
    let stride = cs as usize + TAG_LEN;
    let pt = pattern_bytes(cs as usize * 3);

    // Test truncation in streaming mode (total_plaintext_len = None) so ONLY `is_final` catches it!
    let mut ct = Vec::new();
    encrypt_stream(&key, b"aad", cs, None, &mut Cursor::new(&pt), &mut ct, &mut rng).unwrap();

    // Drop final chunk (chunk 2), leaving chunks 0 and 1 intact.
    let truncated_to_two = &ct[..HEADER_LEN + 2 * stride];
    assert_eq!(decrypt_bytes(&key, b"aad", truncated_to_two), Err(Error::Open));

    // Drop chunks 1 and 2, leaving only chunk 0 intact.
    let truncated_to_one = &ct[..HEADER_LEN + stride];
    assert_eq!(decrypt_bytes(&key, b"aad", truncated_to_one), Err(Error::Open));

    // Drop all chunks, leaving only the 40-byte header.
    assert!(decrypt_bytes(&key, b"aad", &ct[..HEADER_LEN]).is_err());

    // Empty 0-byte stream truncated to header only must also fail.
    let empty_ct = encrypt_bytes(&key, b"aad", cs, b"", &mut rng).unwrap();
    assert_eq!(empty_ct.len(), HEADER_LEN + TAG_LEN);
    assert!(decrypt_bytes(&key, b"aad", &empty_ct[..HEADER_LEN]).is_err());
    assert!(decrypt_bytes(&key, b"aad", &empty_ct[..HEADER_LEN + TAG_LEN - 1]).is_err());
}

#[test]
fn tamper_extension_appending_chunks_fails() {
    let mut rng = TestRng::new("stream-extension");
    let key = test_key(&mut rng);
    let cs = MIN_CHUNK_SIZE;
    let stride = cs as usize + TAG_LEN;

    // Case 1: 1-chunk exact-size stream in streaming mode (unknown length) extended with another chunk.
    let pt_exact = pattern_bytes(cs as usize);
    let mut ct = Vec::new();
    encrypt_stream(&key, b"aad", cs, None, &mut Cursor::new(&pt_exact), &mut ct, &mut rng).unwrap();
    assert_eq!(ct.len(), HEADER_LEN + stride);

    // Append a copy of chunk 0 after the final chunk.
    let mut extended_chunk = ct.clone();
    extended_chunk.extend_from_slice(&ct[HEADER_LEN..]);
    assert_eq!(decrypt_bytes(&key, b"aad", &extended_chunk), Err(Error::Open));

    // Append even 1 byte after the final chunk.
    let mut extended_byte = ct.clone();
    extended_byte.push(0x42);
    assert_eq!(decrypt_bytes(&key, b"aad", &extended_byte), Err(Error::Open));

    // Case 2: Empty 0-byte stream extended with extra bytes.
    let mut empty_ct = Vec::new();
    encrypt_stream(&key, b"aad", cs, None, &mut Cursor::new(b""), &mut empty_ct, &mut rng).unwrap();
    let mut extended_empty = empty_ct.clone();
    extended_empty.extend_from_slice(&[0u8; 32]);
    assert_eq!(decrypt_bytes(&key, b"aad", &extended_empty), Err(Error::Open));
}

#[test]
fn tamper_header_aad_ciphertext_and_wrong_key_fail() {
    let mut rng = TestRng::new("stream-tamper");
    let key = test_key(&mut rng);
    let wrong_key = test_key(&mut rng);
    let cs = MIN_CHUNK_SIZE;
    let pt = pattern_bytes(cs as usize * 2 + 123);
    let ct = encrypt_bytes(&key, b"ctx-1", cs, &pt, &mut rng).unwrap();

    // Wrong key.
    assert_eq!(decrypt_bytes(&wrong_key, b"ctx-1", &ct), Err(Error::Open));

    // Modified external AAD.
    assert_eq!(decrypt_bytes(&key, b"ctx-2", &ct), Err(Error::Open));
    assert_eq!(decrypt_bytes(&key, b"", &ct), Err(Error::Open));

    // Modified header bytes: base_nonce, total_plaintext_len, chunk_size (to another valid chunk size).
    let mut mod_nonce = ct.clone();
    mod_nonce[16] ^= 1;
    assert_eq!(decrypt_bytes(&key, b"ctx-1", &mod_nonce), Err(Error::Open));

    let mut mod_len = ct.clone();
    mod_len[39] ^= 1;
    assert_eq!(decrypt_bytes(&key, b"ctx-1", &mod_len), Err(Error::Open));

    let mut mod_cs = ct.clone();
    mod_cs[12..16].copy_from_slice(&DEFAULT_CHUNK_SIZE.to_be_bytes());
    assert_eq!(decrypt_bytes(&key, b"ctx-1", &mod_cs), Err(Error::Open));

    // Flipped ciphertext bytes: first chunk body, middle chunk, final tag byte.
    for pos in [HEADER_LEN, HEADER_LEN + cs as usize + TAG_LEN + 50, ct.len() - 1] {
        let mut flipped = ct.clone();
        flipped[pos] ^= 0x80;
        assert_eq!(decrypt_bytes(&key, b"ctx-1", &flipped), Err(Error::Open), "pos={pos}");
    }
}

#[test]
fn chunk_aad_and_nonce_bind_index_and_finality() {
    let header = StreamHeader::with_base_nonce(MIN_CHUNK_SIZE, [0x11; BASE_NONCE_LEN], None).unwrap();
    let header_bytes = header.to_bytes().unwrap();

    // AAD must differ whenever chunk_index or is_final differs.
    let aad_0_mid = chunk_aad(&header_bytes, b"ctx", 0, false).unwrap();
    let aad_0_fin = chunk_aad(&header_bytes, b"ctx", 0, true).unwrap();
    let aad_1_mid = chunk_aad(&header_bytes, b"ctx", 1, false).unwrap();
    assert_ne!(aad_0_mid, aad_0_fin);
    assert_ne!(aad_0_mid, aad_1_mid);
    assert_ne!(aad_0_fin, aad_1_mid);

    // Nonce derivation must be distinct across chunk indices.
    let key = Key32::from_bytes([0x22; 32]);
    let (_, base_iv) = derive_stream_material(&key, &header.base_nonce);
    assert_ne!(derive_chunk_nonce(&base_iv, 0), derive_chunk_nonce(&base_iv, 1));
    assert_ne!(derive_chunk_nonce(&base_iv, 1), derive_chunk_nonce(&base_iv, 2));
}

#[test]
fn known_answer_test_vectors() {
    // Deterministic fixed key, base_nonce, and external AAD.
    let key = Key32::from_bytes([
        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11,
        0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
    ]);
    let base_nonce = [
        0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf,
    ];
    let aad = b"object:kat-001";

    // Vector 1: empty 0-byte stream (chunk_size = 4096, total_plaintext_len = Some(0)).
    let hdr_empty = StreamHeader::with_base_nonce(MIN_CHUNK_SIZE, base_nonce, Some(0)).unwrap();
    let ct_empty = encrypt_bytes_with_header(hdr_empty, &key, aad, b"").unwrap();
    let expected_empty_hdr = "4d51565354524d000101000000001000a0a1a2a3a4a5a6a7a8a9aaabacadaeaf0000000000000000";
    assert_eq!(hex(&ct_empty[..HEADER_LEN]), expected_empty_hdr);

    // Cross-verify Vector 1 tag independently via raw HKDF-SHA256 + AES-256-GCM.
    let hk = Hkdf::<Sha256>::new(Some(&base_nonce), key.as_bytes());
    let mut raw_key = [0u8; 32];
    let mut raw_iv = [0u8; 12];
    hk.expand(b"moqui-vault/stream/v1/key", &mut raw_key).unwrap();
    hk.expand(b"moqui-vault/stream/v1/nonce", &mut raw_iv).unwrap();
    let raw_cipher = Aes256Gcm::new((&raw_key).into());
    let raw_aad0 = aead::associated_data(&[
        b"moqui-vault/stream/v1/chunk",
        &unhex(expected_empty_hdr).unwrap(),
        aad,
        &0u64.to_be_bytes(),
        &[1u8],
    ]);
    let expected_empty_tag = raw_cipher
        .encrypt(
            &Nonce::from(raw_iv),
            Payload {
                msg: b"",
                aad: &raw_aad0,
            },
        )
        .unwrap();
    assert_eq!(&ct_empty[HEADER_LEN..], &expected_empty_tag[..]);
    assert_eq!(hex(&ct_empty[HEADER_LEN..]), "7f7b3baf2a20ab7a25d4f4b46282265c");
    assert_eq!(&decrypt_bytes(&key, aad, &ct_empty).unwrap()[..], b"");

    // Vector 2: 2-chunk stream (4096 + 17 = 4113 bytes deterministic plaintext).
    let pt_multi = pattern_bytes(MIN_CHUNK_SIZE as usize + 17);
    let hdr_multi = StreamHeader::with_base_nonce(MIN_CHUNK_SIZE, base_nonce, Some(pt_multi.len() as u64)).unwrap();
    let ct_multi = encrypt_bytes_with_header(hdr_multi, &key, aad, &pt_multi).unwrap();
    let expected_multi_hdr = "4d51565354524d000101000000001000a0a1a2a3a4a5a6a7a8a9aaabacadaeaf0000000000001011";
    assert_eq!(hex(&ct_multi[..HEADER_LEN]), expected_multi_hdr);
    assert_eq!(ct_multi.len(), HEADER_LEN + 4096 + 16 + 17 + 16);

    // Cross-verify Vector 2 chunks independently via raw HKDF-SHA256 + AES-256-GCM.
    let multi_hdr_bytes = unhex(expected_multi_hdr).unwrap();
    let raw_aad_c0 = aead::associated_data(&[
        b"moqui-vault/stream/v1/chunk",
        &multi_hdr_bytes,
        aad,
        &0u64.to_be_bytes(),
        &[0u8],
    ]);
    let raw_c0 = raw_cipher
        .encrypt(
            &Nonce::from(raw_iv),
            Payload {
                msg: &pt_multi[..4096],
                aad: &raw_aad_c0,
            },
        )
        .unwrap();
    let mut raw_iv_c1 = raw_iv;
    raw_iv_c1[11] ^= 1;
    let raw_aad_c1 = aead::associated_data(&[
        b"moqui-vault/stream/v1/chunk",
        &multi_hdr_bytes,
        aad,
        &1u64.to_be_bytes(),
        &[1u8],
    ]);
    let raw_c1 = raw_cipher
        .encrypt(
            &Nonce::from(raw_iv_c1),
            Payload {
                msg: &pt_multi[4096..],
                aad: &raw_aad_c1,
            },
        )
        .unwrap();

    // Pin exact hex of chunk 0 head (16B), chunk 0 tag (16B), full chunk 1 (33B), and full ciphertext SHA-256.
    let c0_start = HEADER_LEN;
    let c0_end = c0_start + MIN_CHUNK_SIZE as usize + TAG_LEN;
    let c1_start = c0_end;
    assert_eq!(&ct_multi[c0_start..c0_end], &raw_c0[..]);
    assert_eq!(&ct_multi[c1_start..], &raw_c1[..]);
    assert_eq!(
        hex(&ct_multi[c0_start..c0_start + 16]),
        "c032fd21d5239448c943e0a15a6965f0"
    );
    assert_eq!(
        hex(&ct_multi[c0_end - TAG_LEN..c0_end]),
        "59bfb98ded951c4bfdfa92b1b45dc06a"
    );
    assert_eq!(
        hex(&ct_multi[c1_start..]),
        "e6bb195dcfc89d0a49298a9ef486b3e3d07d7e3aaef8fc309f5839d1cfaf2191ba"
    );
    let digest = Sha256::digest(&ct_multi);
    assert_eq!(
        hex(&digest),
        "3e1e528a15ce9b194ad1a0187399d1feb583002e01e1c8f605433ce70ffb1cd6"
    );
    assert_eq!(&decrypt_bytes(&key, aad, &ct_multi).unwrap()[..], &pt_multi[..]);
}

#[cfg(any(test, feature = "json"))]
#[test]
fn ops_session_stream_round_trip_direct_and_vault_item_key() {
    use serde_json::{json, Value};

    fn call(session: &mut crate::ops::Session, rng: &mut TestRng, req: Value) -> Result<Value, String> {
        let answer: Value = serde_json::from_str(&session.call(&req.to_string(), rng)).unwrap();
        if answer["ok"] == json!(true) {
            Ok(answer["result"].clone())
        } else {
            Err(answer["error"].as_str().unwrap().to_string())
        }
    }

    let mut rng = TestRng::new("ops-stream");
    let mut session = crate::ops::Session::default();
    let raw_key = hex(Key32::random(&mut rng).as_bytes());
    let pt = pattern_bytes(MIN_CHUNK_SIZE as usize + 42);
    let pt_hex = hex(&pt);
    let aad_hex = hex(b"blob-meta-1");

    // Whole-blob encrypt / decrypt via ops::Session with explicit key.
    let enc = call(
        &mut session,
        &mut rng,
        json!({
            "op": "stream_encrypt",
            "key": raw_key,
            "plaintext": pt_hex,
            "aad": aad_hex,
            "chunk_size": MIN_CHUNK_SIZE,
        }),
    )
    .unwrap();
    let dec = call(
        &mut session,
        &mut rng,
        json!({
            "op": "stream_decrypt",
            "key": raw_key,
            "ciphertext": enc["ciphertext"],
            "aad": aad_hex,
        }),
    )
    .unwrap();
    assert_eq!(dec["plaintext"], pt_hex);

    // Parse header and compute random-access range.
    let parsed = call(
        &mut session,
        &mut rng,
        json!({ "op": "stream_header_parse", "header": enc["header"] }),
    )
    .unwrap();
    assert_eq!(parsed["chunk_size"], json!(MIN_CHUNK_SIZE));
    assert_eq!(parsed["chunk_count"], json!(2));

    let range = call(
        &mut session,
        &mut rng,
        json!({ "op": "stream_range", "header": enc["header"], "offset": 4096, "len": 42 }),
    )
    .unwrap();
    assert_eq!(range["first_chunk"], json!(1));
    assert_eq!(range["last_chunk"], json!(1));

    // Decrypt chunk 1 directly using stream_decrypt_chunk.
    let ct_bytes = unhex(enc["ciphertext"].as_str().unwrap()).unwrap();
    let start = range["byte_offset_start"].as_u64().unwrap() as usize;
    let end = range["byte_offset_end"].as_u64().unwrap() as usize;
    let chunk1 = call(
        &mut session,
        &mut rng,
        json!({
            "op": "stream_decrypt_chunk",
            "key": raw_key,
            "header": enc["header"],
            "aad": aad_hex,
            "chunk_index": 1,
            "ciphertext": hex(&ct_bytes[start..end]),
            "is_final": true,
        }),
    )
    .unwrap();
    assert_eq!(chunk1["plaintext"], hex(&pt[4096..]));

    // Chunk-by-chunk encryption using an open vault item key (key stays inside Session).
    call(
        &mut session,
        &mut rng,
        json!({ "op": "vault_key_new", "vault_id": "v-stream", "key_version": 1 }),
    )
    .unwrap();
    let sealed_item = call(
        &mut session,
        &mut rng,
        json!({
            "op": "item_seal",
            "vault_id": "v-stream",
            "item_id": "obj-1",
            "key_version": 1,
            "revision": 1,
            "body": r#"{"name":"binary"}"#,
        }),
    )
    .unwrap();
    let wrapped_item_key = sealed_item["wrapped_item_key"].clone();

    let hdr = call(
        &mut session,
        &mut rng,
        json!({ "op": "stream_header_new", "chunk_size": MIN_CHUNK_SIZE, "total_plaintext_len": 100 }),
    )
    .unwrap();
    let sample = pattern_bytes(100);
    let enc_chunk = call(
        &mut session,
        &mut rng,
        json!({
            "op": "stream_encrypt_chunk",
            "vault_id": "v-stream",
            "item_id": "obj-1",
            "key_version": 1,
            "wrapped_item_key": wrapped_item_key,
            "header": hdr["header"],
            "aad": aad_hex,
            "chunk_index": 0,
            "plaintext": hex(&sample),
            "is_final": true,
        }),
    )
    .unwrap();
    let dec_chunk = call(
        &mut session,
        &mut rng,
        json!({
            "op": "stream_decrypt_chunk",
            "vault_id": "v-stream",
            "item_id": "obj-1",
            "key_version": 1,
            "wrapped_item_key": wrapped_item_key,
            "header": hdr["header"],
            "aad": aad_hex,
            "chunk_index": 0,
            "ciphertext": enc_chunk["ciphertext"],
            "is_final": true,
        }),
    )
    .unwrap();
    assert_eq!(dec_chunk["plaintext"], hex(&sample));

    // Wrong AAD fails via ops.
    assert!(call(
        &mut session,
        &mut rng,
        json!({
            "op": "stream_decrypt_chunk",
            "vault_id": "v-stream",
            "item_id": "obj-1",
            "key_version": 1,
            "wrapped_item_key": wrapped_item_key,
            "header": hdr["header"],
            "aad": hex(b"wrong-aad"),
            "chunk_index": 0,
            "ciphertext": enc_chunk["ciphertext"],
            "is_final": true,
        }),
    )
    .is_err());
}
