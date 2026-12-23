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

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use moqui_core::sftp::SftpConfig;
use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::keys::{HashAlg, PrivateKey, PublicKeyOrCertificate};
use russh::{cipher, client, server};

use super::*;

/// What a peer offers, and whether a connection to it gets past the key exchange.
struct Case {
    name: &'static str,
    kex: &'static [kex::Name],
    cipher: &'static [cipher::Name],
    mac: &'static [mac::Name],
    taken: bool,
}

const CASES: &[Case] = &[
    Case {
        name: "group14 only",
        kex: &[kex::DH_G14_SHA256],
        cipher: &[cipher::AES_256_GCM],
        mac: &[mac::HMAC_SHA256_ETM],
        taken: false,
    },
    Case {
        name: "group exchange only",
        kex: &[kex::DH_GEX_SHA256],
        cipher: &[cipher::AES_256_GCM],
        mac: &[mac::HMAC_SHA256_ETM],
        taken: false,
    },
    Case {
        name: "plain hmac-sha2 with a CTR cipher",
        kex: &[kex::CURVE25519],
        cipher: &[cipher::AES_256_CTR],
        mac: &[mac::HMAC_SHA512, mac::HMAC_SHA256],
        taken: false,
    },
    Case {
        name: "the etm MAC with a CTR cipher",
        kex: &[kex::CURVE25519],
        cipher: &[cipher::AES_256_CTR],
        mac: &[mac::HMAC_SHA256_ETM],
        taken: true,
    },
    Case {
        name: "group15",
        kex: &[kex::DH_G15_SHA512],
        cipher: &[cipher::AES_128_CTR],
        mac: &[mac::HMAC_SHA512_ETM],
        taken: true,
    },
    // an authenticated cipher takes no MAC, so a peer with none in common still connects
    Case {
        name: "ChaCha20-Poly1305 and no MAC in common",
        kex: &[kex::MLKEM768X25519_SHA256],
        cipher: &[cipher::CHACHA20_POLY1305],
        mac: &[mac::HMAC_SHA256],
        taken: true,
    },
];

impl Case {
    fn preferred(&self) -> Preferred {
        Preferred {
            kex: Cow::Borrowed(self.kex),
            cipher: Cow::Borrowed(self.cipher),
            mac: Cow::Borrowed(self.mac),
            ..Preferred::DEFAULT
        }
    }
}

struct AnyKey;

impl client::Handler for AnyKey {
    type Error = russh::Error;

    async fn check_server_key(&mut self, _key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

/// The SSH server refuses a client that offers only a key exchange under 128 bits of security (group14), one whose
/// group the server would choose (group exchange), or a MAC of the plaintext beside a CTR cipher; a client with the etm
/// MACs, a group of 3072 bits, or an authenticated cipher connects (ASVS 11.3.5, 11.6.2). Each client here is russh's
/// own, over a stream served as an edge node's tunnel, with the settings every bind serves with.
#[tokio::test]
async fn the_ssh_server_refuses_plain_macs_group14_and_group_exchange() {
    let host = PrivateKey::from(Ed25519Keypair::from_seed(&[7; 32]));
    let configs = crate::ssh::intake::Configs::new(&host);
    for access in [
        crate::ssh::live::Access::Open,
        crate::ssh::live::Access::Login,
        crate::ssh::live::Access::Key,
    ] {
        for case in CASES {
            let (near, far) = tokio::io::duplex(256 * 1024);
            let served = tokio::spawn(server::run_stream(configs.of(access), far, Refuses::default()));
            let config = Arc::new(client::Config {
                preferred: case.preferred(),
                ..client::Config::default()
            });
            let connected = client::connect_stream(config, near, AnyKey).await;
            assert_eq!(connected.is_ok(), case.taken, "{}: {:?}", case.name, connected.err());
            served.abort();
        }
    }
}

/// A server of this test that notes whether a client got as far as signing in, and refuses it.
#[derive(Clone, Default)]
struct Refuses(Arc<AtomicBool>);

impl server::Handler for Refuses {
    type Error = russh::Error;

    async fn auth_none(&mut self, _user: &str) -> Result<server::Auth, Self::Error> {
        self.0.store(true, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }

    async fn auth_password(&mut self, _user: &str, _password: &str) -> Result<server::Auth, Self::Error> {
        self.0.store(true, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }

    async fn auth_publickey_offered(
        &mut self,
        _user: &str,
        _offer: server::PublicKeyOffer<'_>,
    ) -> Result<server::Auth, Self::Error> {
        self.0.store(true, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }
}

/// Both SSH clients, the SFTP client and the cluster channel's, refuse a server that offers only what the server of
/// this framework refuses, before they send a user or a password; one with the etm MACs or a stronger group is asked to
/// sign them in (ASVS 11.3.5, 11.6.2).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_ssh_clients_refuse_plain_macs_group14_and_group_exchange() {
    let host = PrivateKey::from(Ed25519Keypair::from_seed(&[8; 32]));
    let fingerprint = host.public_key().fingerprint(HashAlg::Sha256).to_string();
    let own = Arc::new(PrivateKey::from(Ed25519Keypair::from_seed(&[9; 32])));
    for case in CASES {
        for cluster in [false, true] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let config = Arc::new(server::Config {
                keys: vec![host.clone()],
                preferred: case.preferred(),
                auth_rejection_time: std::time::Duration::ZERO,
                ..server::Config::default()
            });
            let asked = Refuses::default();
            let handler = asked.clone();
            let served = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                if let Ok(session) = server::run_stream(config, stream, handler).await {
                    let _ = session.await;
                }
            });
            let refused = if cluster {
                crate::ssh::cluster::connect(&address.to_string(), &fingerprint, &own)
                    .await
                    .err()
            } else {
                let config = SftpConfig {
                    host: "127.0.0.1".into(),
                    port: address.port(),
                    username: "joe".into(),
                    password: Some("not a password".into()),
                    keys: Vec::new(),
                    host_key_fingerprint: None,
                    deny_internal: false,
                };
                crate::ssh::client::login(&config, crate::ssh::client::Trust::Any)
                    .await
                    .err()
            };
            let refused = refused.expect("no sign-in is taken either way").to_string();
            assert_eq!(
                asked.0.load(Ordering::SeqCst),
                case.taken,
                "{} (cluster {cluster}): {refused}",
                case.name
            );
            served.abort();
        }
    }
}
