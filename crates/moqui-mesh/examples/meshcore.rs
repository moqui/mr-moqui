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

//! CM2's command-line check (plans/archive/Chat-Mesh.md §6): connect to a MeshCore companion over TCP or serial, print
//! its identity, settings and contacts, send a direct or channel message, and print what comes in for a while.
//!
//! ```sh
//! cargo run -p moqui-mesh --example meshcore -- --tcp 127.0.0.1:5000 --to Echo --text "hello"
//! cargo run -p moqui-mesh --example meshcore -- --serial /dev/ttyACM0 --channel 0 --text "hello all"
//! ```
//!
//! `--to` takes a contact's name or the start of its key in hex. `--listen SECS` (10) is how long to print events.
//! `--no-clock` leaves the radio's clock alone.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use moqui_mesh::meshcore::{ConnectOptions, Connection, MeshCore};
use moqui_mesh::{MeshEvent, MeshNetwork, NodeKey};

struct Args {
    tcp: Option<String>,
    serial: Option<String>,
    baud: u32,
    to: Option<String>,
    channel: Option<u8>,
    text: Option<String>,
    listen: u64,
    set_clock: bool,
}

fn usage() -> ! {
    eprintln!(
        "usage: meshcore (--tcp HOST:PORT | --serial PATH [--baud N]) [--to NAME|HEX | --channel N] [--text TEXT] \
         [--listen SECS] [--no-clock]"
    );
    std::process::exit(2);
}

fn parse() -> Args {
    let mut args = Args {
        tcp: None,
        serial: None,
        baud: 115_200,
        to: None,
        channel: None,
        text: None,
        listen: 10,
        set_clock: true,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        if arg == "--no-clock" {
            args.set_clock = false;
            continue;
        }
        let Some(value) = it.next() else { usage() };
        match arg.as_str() {
            "--tcp" => args.tcp = Some(value),
            "--serial" => args.serial = Some(value),
            "--baud" => args.baud = value.parse().unwrap_or_else(|_| usage()),
            "--to" => args.to = Some(value),
            "--channel" => args.channel = Some(value.parse().unwrap_or_else(|_| usage())),
            "--text" => args.text = Some(value),
            "--listen" => args.listen = value.parse().unwrap_or_else(|_| usage()),
            _ => usage(),
        }
    }
    args
}

fn start(args: &Args, options: ConnectOptions) -> Connection {
    if let Some(addr) = &args.tcp {
        let Some((host, port)) = addr.rsplit_once(':') else {
            usage()
        };
        let port: u16 = port.parse().unwrap_or_else(|_| usage());
        return Connection::start(moqui_mesh::link::TcpConnector::new(host, port), options);
    }
    #[cfg(feature = "serial")]
    if let Some(path) = &args.serial {
        return Connection::start(
            moqui_mesh::link::SerialConnector::new(path.as_str(), args.baud),
            options,
        );
    }
    #[cfg(not(feature = "serial"))]
    if args.serial.is_some() {
        eprintln!("this build has no serial feature (baud {} unused)", args.baud);
        std::process::exit(2);
    }
    usage()
}

fn now() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32)
}

fn main() {
    let args = parse();
    let options = ConnectOptions {
        set_clock: args.set_clock,
        app_name: "moqui-mesh example".into(),
        ..Default::default()
    };
    let core = MeshCore::new(start(&args, options));

    let until = Instant::now() + Duration::from_secs(15);
    while !core.is_connected() {
        if Instant::now() > until {
            eprintln!("no answer from the radio: {:?}", core.connection().status().last_error);
            std::process::exit(1);
        }
        core.next_event(Duration::from_millis(200));
    }
    let status = core.connection().status();
    if let Some(info) = &status.self_info {
        println!("radio {} key {}", info.name, info.key);
        println!(
            "  preset {:.3} MHz, {:.1} kHz, SF {}, CR {}, TX {} dBm",
            f64::from(info.frequency_khz) / 1000.0,
            f64::from(info.bandwidth_hz) / 1000.0,
            info.spreading_factor,
            info.coding_rate,
            info.tx_power_dbm
        );
    }
    if let Some(device) = &status.device_info {
        println!(
            "  firmware {} (level {}, built {}), model {}, {} channels, {} contacts",
            device.version,
            device.firmware_code,
            device.build_date,
            device.model,
            device.max_channels.unwrap_or(0),
            device.max_contacts.unwrap_or(0)
        );
    }
    match core.radio_state() {
        Ok(state) => {
            println!(
                "  battery {:?} mV, airtime sent {:?} s",
                state.battery_mv, state.airtime_tx_secs
            );
            println!("contacts ({}):", state.heard.len());
            for contact in &state.heard {
                let hops = contact.hops.map_or("flood".to_string(), |h| format!("{h} hops"));
                println!(
                    "  {:<24} {} {:?} {hops} {:?}",
                    contact.name, contact.key, contact.kind, contact.position
                );
            }
        }
        Err(e) => eprintln!("reading the radio's state failed: {e}"),
    }

    let mut awaiting_ack = None;
    if let Some(text) = &args.text {
        if let Some(to) = &args.to {
            let contacts = core.contacts().unwrap_or_default();
            let wanted = NodeKey::from_hex(to);
            let found = contacts
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(to) || wanted.as_ref().is_some_and(|w| c.key.starts_with(&w.0)));
            match found {
                Some(contact) => match core.send_direct(&contact.key, text, now(), 0) {
                    Ok(sent) => {
                        println!(
                            "sent to {} by {}; waiting {:?} for ack {:08x}",
                            contact.name,
                            if sent.flood { "flood" } else { "route" },
                            sent.timeout,
                            sent.ack
                        );
                        awaiting_ack = Some(sent.ack);
                    }
                    Err(e) => eprintln!("send failed: {e}"),
                },
                None => eprintln!("no contact named or keyed {to}"),
            }
        } else if let Some(channel) = args.channel {
            match core.send_channel(channel, text, now()) {
                Ok(()) => println!("sent on channel {channel}"),
                Err(e) => eprintln!("send failed: {e}"),
            }
        }
    }

    let until = Instant::now() + Duration::from_secs(args.listen);
    while let Some(event) = core.next_event(until.saturating_duration_since(Instant::now())) {
        match event {
            MeshEvent::Acknowledged { ack, round_trip } if Some(ack) == awaiting_ack => {
                println!("acknowledged after {round_trip:?}")
            }
            other => println!("{other:?}"),
        }
    }
}
