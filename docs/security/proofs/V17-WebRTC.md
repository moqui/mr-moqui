# V17 WebRTC

The framework's status for each OWASP ASVS 5.0.0 requirement of chapter V17 at levels 1 to 3. The topic is in our words;
the requirement's own text is in [ASVS 5.0.0](https://github.com/OWASP/ASVS/tree/v5.0.0/5.0/en). How to read this
table, and what a status claims, is in the [index](README.md).

## V17.1 TURN Server

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-17.1.1 | 2 | TURN relays only to non-reserved addresses | Framework | `crates/moqui-rtc/src/turn/mod.rs` `peer_allowed`: media nodes' media ports and `allowed-peers` only; an XMPP user's credential only `is_public` addresses (no loopback, private, link-local, shared, multicast, broadcast, documentation; IPv4 inside IPv6 judged); TURN off until `media-server/turn-server@enabled`; SEC-COM-18 open (host's own public address) | `a_peer_that_is_no_media_node_is_refused`, `an_xmpp_users_credential_relays_to_public_addresses_only` (`crates/moqui-rtc/src/turn/tests.rs`) |
| v5.0.0-17.1.2 | 3 | TURN not used up by users opening many ports | Framework | two allocations a call leg over all of its usernames, a total and a rate for each (`crates/moqui-rtc/src/turn/mod.rs` `admit_message`; `media-server/turn-server@max-allocations`, `@max-kbps`), and capped TCP connections per source (`crates/moqui-host/src/rtc/turn.rs` `StreamLimits`); TURN is off by default | `a_leg_holds_its_quota_over_all_of_its_usernames`, `a_username_holds_its_quota` (`moqui-rtc/src/turn/tests.rs`); `tcp_connections_are_capped_per_source_and_closed_by_their_deadlines` (`rtc/turn_tests.rs`) |

## V17.2 Media

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-17.2.1 | 2 | DTLS certificate key handled under a key policy | Framework | made for each call leg in memory and never stored (str0m 0.25 `Rtc` build calls `generate_certificate` on aws-lc-rs; `sfu/mod.rs` sets none), and named in the [Key-Policy](../Key-Policy.md#the-other-keys) with its use and its end | the document (a documentation requirement) |
| v5.0.0-17.2.2 | 2 | Approved DTLS cipher suites and SRTP profiles | Framework | str0m 0.25 with dimpl 0.9 on aws-lc-rs (`Cargo.toml` `str0m` features): DTLS 1.2; ECDHE-ECDSA AES-GCM and ChaCha20-Poly1305 suites; SRTP AEAD_AES_256_GCM, AEAD_AES_128_GCM, AES128_CM_HMAC_SHA1_80 (dependency source; no conf); DTLS offers only ECDHE-ECDSA AES-GCM and ChaCha20 with the extended master secret, SRTP AEAD and AES-CM profiles; a weak ClientHello gets no ServerHello; the DTLS suite follows the client's order; dimpl's PSK suite is filtered out as no PSK is configured | `moqui-rtc` `sfu/tests.rs` `the_media_servers_dtls_and_srtp_take_only_strong_suites` (in-process) |
| v5.0.0-17.2.3 | 2 | SRTP authentication checked against RTP injection | Framework | str0m `SrtpContext::unprotect_rtp` checks the tag (or AEAD) and drops a failing packet; a datagram no peer's ICE session takes is dropped (`crates/moqui-rtc/src/sfu/mod.rs` `handle_receive`); SIP SRTP: 64-packet replay window and tag (map) | `moqui-rtc` `sfu/tests.rs` `rtp_that_fails_its_srtp_authentication_is_dropped_at_the_sfu`; `packets_round_trip_across_a_rollover_and_tampering_and_replays_are_refused` (in-process) |
| v5.0.0-17.2.4 | 2 | Media server survives malformed SRTP packets | Gap | SRTP layer met: str0m's RTP receive returns no error, so a bad packet is dropped and the leg kept (`sfu/peer.rs` `handle_input` disconnects only on an error); the payload past it: SEC-COM-87 open (Opus decoder without bounds checks; captions and phone-leg threads catch no panic; to check) | - |
| v5.0.0-17.2.5 | 3 | Media keeps flowing while a participant floods | Gap | met: commands, TCP reads and taps are bounded each turn, so a slow consumer does not hold up forwarding; not met: one thread reads one UDP datagram a turn with no limit per leg, so one leg's flood crowds out the rest (`crates/moqui-host/src/rtc/driver.rs` `run`, `crates/moqui-rtc/src/sfu/mod.rs` `handle_receive`) | `a_consumer_that_falls_behind_drops_frames_and_forwarding_goes_on` (`sfu/audio_tests.rs`) (part); to write: in-process |
| v5.0.0-17.2.6 | 3 | No race on the first DTLS message | Framework | DTLS is taken only from an address that ICE has already verified, and the SFU drops the rest (str0m `Rtc::accepts`; `sfu/mod.rs` `handle_receive`) | to write: in-process (a ClientHello from an unverified address is ignored and the call still connects); nearest: `rtp_that_fails_its_srtp_authentication_is_dropped_at_the_sfu` |
| v5.0.0-17.2.7 | 3 | Recording goes on while a participant floods | Gap | met: a recording's failure never ends the call, and the segments so far are kept; not met: the recording ends once more than 100 frames were dropped (`crates/moqui-host/src/rtc/recorder.rs` `MAX_DROPPED`), so one flooding leg can end it | to write: in-process |
| v5.0.0-17.2.8 | 3 | The DTLS certificate must match the signaled fingerprint | Framework | str0m compares the peer's certificate with the SDP's fingerprint and disconnects the leg on a mismatch; an offer without one is refused, and nothing turns the check off (`crates/moqui-rtc/src/sfu/peer.rs` `handle_input`) | to write: in-process |

## V17.3 Signaling

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-17.3.1 | 2 | Signaling rate-limited to survive floods | Gap | `/callws`: relayed frames 20 then 5 a second, peer frames 60 (`crates/moqui-host/src/rtc/driver.rs` `RelayBucket`), 64 waiting sockets, 4 a source (SEC-COM-04 fixed); `join` and offer frames not rate-limited (likely); SIP 20 a second a source (map), but SEC-COM-83 open (a To tag passes it), SEC-COM-26 deferred | - |
| v5.0.0-17.3.2 | 2 | Signaling survives malformed messages | Gap | `/callws`: frame 128 KiB, call and leg ids 64 characters, a bad frame answered with an error code (`crates/moqui-host/src/notws/rtc.rs`), SDP 64 KiB (map); SIP message 65,535 bytes (map); SEC-COM-82 open (XMPP stanza past 256 KiB held in memory before sign-in, Medium lead) | - |
