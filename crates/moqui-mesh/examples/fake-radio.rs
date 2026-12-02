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

//! A fake MeshCore Wi-Fi companion on a TCP port, with a few fake peers on its mesh, for trying the server's
//! adapter, the desktop app or an Android emulator (over `adb reverse tcp:5000 tcp:5000`) without a radio:
//!
//! ```sh
//! cargo run -p moqui-mesh --features fake --example fake-radio -- --port 5000
//! ```
//!
//! Options: `--port N` (5000), `--name NAME` ("Fake Base"), `--peers N` (2: "Echo", which answers each direct
//! message, and "Rover"), `--chatter SECS` (Rover posts on the Public channel that often; 0, the default, never),
//! `--queue N` (waiting messages kept, 16). Each peer also listens on a port of its own, printed at start, so a second
//! app can be its user. Stop it with Ctrl-C.

use std::thread;
use std::time::Duration;

use moqui_mesh::fake::{FakeMesh, FakeRadioConfig};

fn main() {
    let mut port: u16 = 5000;
    let mut name = "Fake Base".to_string();
    let mut peers: usize = 2;
    let mut chatter: u64 = 0;
    let mut queue: usize = 16;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next();
        let parsed = match (arg.as_str(), value) {
            ("--port", Some(v)) => v.parse().map(|v| port = v).is_ok(),
            ("--name", Some(v)) => {
                name = v;
                true
            }
            ("--peers", Some(v)) => v.parse().map(|v| peers = v).is_ok(),
            ("--chatter", Some(v)) => v.parse().map(|v| chatter = v).is_ok(),
            ("--queue", Some(v)) => v.parse().map(|v| queue = v).is_ok(),
            _ => false,
        };
        if !parsed {
            eprintln!("usage: fake-radio [--port N] [--name NAME] [--peers N] [--chatter SECS] [--queue N]");
            std::process::exit(2);
        }
    }

    let mesh = FakeMesh::new();
    let mut config = FakeRadioConfig::named(&name);
    config.port = port;
    config.queue_capacity = queue;
    let base = match mesh.add(config) {
        Ok(radio) => radio,
        Err(e) => {
            eprintln!("cannot listen on 127.0.0.1:{port}: {e}");
            std::process::exit(1);
        }
    };
    println!("{name}: tcp {} key {}", base.addr(), base.public_key());

    let peer_names = ["Echo", "Rover", "Sierra", "Tango", "Uniform"];
    let mut others = Vec::new();
    for (i, peer) in peer_names.iter().take(peers).enumerate() {
        let mut config = FakeRadioConfig::named(peer);
        config.echo = i == 0;
        config.position = Some((47.60 + i as f64 * 0.01, -122.33 - i as f64 * 0.01));
        match mesh.add(config) {
            Ok(radio) => {
                println!(
                    "{peer}: tcp {} key {}{}",
                    radio.addr(),
                    radio.public_key(),
                    if i == 0 { " (echoes)" } else { "" }
                );
                others.push(radio);
            }
            Err(e) => eprintln!("peer {peer} not started: {e}"),
        }
    }
    mesh.introduce_all();
    println!("all radios know each other; the Public channel is slot 0 on each");

    let mut count = 0u64;
    loop {
        if chatter == 0 {
            thread::sleep(Duration::from_secs(3600));
            continue;
        }
        thread::sleep(Duration::from_secs(chatter));
        count += 1;
        if let Some(rover) = others.get(1) {
            rover.send_channel(0, &format!("status {count}: all well"));
        }
    }
}
