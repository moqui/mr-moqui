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

use super::{authorized, WorkerOptions};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn the_worker_needs_an_address_with_a_port_and_a_token() {
    std::env::set_var("MOQUI_TEST_WORKER_TOKEN", " secret ");
    let options = WorkerOptions::parse(&args(&[
        "--listen",
        "127.0.0.1:7700",
        "--token-env",
        "MOQUI_TEST_WORKER_TOKEN",
        "--max-sessions",
        "3",
    ]))
    .unwrap();
    assert_eq!(options.token, "secret");
    assert_eq!(options.max_sessions, 3);
    assert_eq!(options.listen.port(), 7700);
    // a child tells the port it got to the server that started it
    let child = [
        "--listen",
        "127.0.0.1:0",
        "--token-env",
        "MOQUI_TEST_WORKER_TOKEN",
        "--with-parent",
    ];
    assert_eq!(WorkerOptions::parse(&args(&child)).unwrap().listen.port(), 0);
    for bad in [
        &["--token-env", "MOQUI_TEST_WORKER_TOKEN"][..],
        &["--listen", "127.0.0.1:0", "--token-env", "MOQUI_TEST_WORKER_TOKEN"],
        &["--listen", "127.0.0.1:7700"],
        &["--listen", "localhost", "--token-env", "MOQUI_TEST_WORKER_TOKEN"],
        &[
            "--listen",
            "127.0.0.1:7700",
            "--token-env",
            "MOQUI_TEST_WORKER_TOKEN",
            "--max-sessions",
            "0",
        ],
        &[
            "--listen",
            "127.0.0.1:7700",
            "--token-env",
            "MOQUI_TEST_WORKER_TOKEN",
            "--no-sandbox",
        ],
    ] {
        assert!(WorkerOptions::parse(&args(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn only_the_bearer_token_opens_the_socket() {
    let request = |header: Option<&str>| {
        let mut builder = tokio_tungstenite::tungstenite::http::Request::builder().uri("/");
        if let Some(header) = header {
            builder = builder.header("Authorization", header);
        }
        builder.body(()).unwrap()
    };
    assert!(authorized(&request(Some("Bearer s3cret")), "s3cret"));
    assert!(!authorized(&request(Some("Bearer s3cre")), "s3cret"));
    assert!(!authorized(&request(Some("Basic s3cret")), "s3cret"));
    assert!(!authorized(&request(None), "s3cret"));
}
