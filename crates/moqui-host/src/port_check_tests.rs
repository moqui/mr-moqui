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

fn required(listener: &'static str, property: &'static str, port: u16) -> Target {
    Target {
        required: true,
        ..Target::optional(listener, property, "127.0.0.1", port, Proto::Tcp)
    }
}

/// No reservation survives closing a socket. Ask for a fresh candidate right before the check, and only
/// try another if the OS reported a collision. The checks return the OS error as part of their explanation.
pub(crate) fn assert_free_tcp_port(mut check: impl FnMut(u16) -> Result<(), String>) {
    const ATTEMPTS: usize = 5;
    for attempt in 1..=ATTEMPTS {
        let candidate = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = candidate.local_addr().unwrap();
        // Get the platform's own text for AddrInUse, including its error number.
        let busy = TcpListener::bind(address).unwrap_err();
        assert_eq!(busy.kind(), std::io::ErrorKind::AddrInUse);
        drop(candidate);
        match check(address.port()) {
            Ok(()) => return,
            Err(err) if attempt < ATTEMPTS && err.contains(&busy.to_string()) => continue,
            Err(err) => panic!("checking {address}: {err}"),
        }
    }
}

#[test]
fn a_collision_on_the_first_candidate_still_checks_a_free_port() {
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut attempts = 0;
    assert_free_tcp_port(|port| {
        attempts += 1;
        let port = if attempts == 1 {
            held.local_addr().unwrap().port()
        } else {
            port
        };
        check_one(&required("SSH", "ssh-server@port", port))
    });
    assert!(attempts >= 2);
}

#[test]
fn a_held_required_port_is_named_and_a_free_one_passes() {
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let held_port = held.local_addr().unwrap().port();
    assert_free_tcp_port(|port| {
        let free = required("SSH", "ssh-server@port", port);
        check(std::slice::from_ref(&free)).map_err(|err| err.to_string())?;
        let targets = [free, required("HTTP", "http-port", held_port)];
        let err = check(&targets).unwrap_err().to_string();
        assert!(err.contains(&format!("{held_port} (http-port) on 127.0.0.1")), "{err}");
        #[cfg(target_os = "linux")]
        assert!(err.contains(&format!("held by pid {}", std::process::id())), "{err}");
        if err.contains("ssh-server@port") {
            return Err(err);
        }
        Ok(())
    });
}

#[test]
fn a_held_optional_port_is_returned_and_does_not_stop_the_start() {
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let held_port = held.local_addr().unwrap().port();
    let busy = check(&[Target::optional(
        "SMTP",
        "smtp-server@listen-port",
        "127.0.0.1",
        held_port,
        Proto::Tcp,
    )])
    .unwrap();
    assert_eq!(busy, vec![("SMTP", held_port)]);
}

#[test]
fn a_held_udp_port_is_found() {
    let held = UdpSocket::bind("127.0.0.1:0").unwrap();
    let held_port = held.local_addr().unwrap().port();
    let busy = check(&[Target::optional(
        "Call media",
        "media-server@port",
        "127.0.0.1",
        held_port,
        Proto::Udp,
    )])
    .unwrap();
    assert_eq!(busy, vec![("Call media", held_port)]);
    #[cfg(target_os = "linux")]
    assert!(
        holders(held_port, Proto::Udp)
            .holders
            .iter()
            .any(|holder| holder.pid == std::process::id()),
        "this process holds the UDP port"
    );
}

#[test]
fn port_zero_is_not_checked() {
    assert!(
        check(&[required("Cluster", "moqui_conf__cluster_member__https_port", 0)])
            .unwrap()
            .is_empty()
    );
}

/// One target checked alone (a listener turned on while the server runs): a held port says what the start check says
/// of it, and a free one or port 0 passes.
#[test]
fn check_one_explains_a_held_port_as_the_start_check_does() {
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let held_port = held.local_addr().unwrap().port();
    let target = required("SSH", "ssh-server@port", held_port);
    let err = check_one(&target).unwrap_err();
    assert!(
        err.starts_with(&format!("{held_port} (ssh-server@port) on 127.0.0.1: ")),
        "{err}"
    );
    #[cfg(target_os = "linux")]
    assert!(err.contains(&format!("held by pid {}", std::process::id())), "{err}");
    let whole = check(std::slice::from_ref(&target)).unwrap_err().to_string();
    assert_eq!(whole, format!("Ports not available, not starting: {err}"));
    assert!(check_one(&required("Cluster", "cluster-member@https-port", 0)).is_ok());
    assert_free_tcp_port(|port| check_one(&required("SSH", "ssh-server@port", port)));
}

#[test]
fn explain_names_the_port_property_host_and_error() {
    let err = std::io::Error::new(std::io::ErrorKind::AddrInUse, "address in use");
    // port 1 of 127.0.0.2: nothing listens there, so no holder is named
    let tcp = Target::optional("SMTP", "smtp-server@listen-port", "127.0.0.2", 1, Proto::Tcp);
    assert_eq!(
        explain(&tcp, &err),
        "1 (smtp-server@listen-port) on 127.0.0.2: address in use"
    );
    let udp = Target::optional("Call media", "media-server@port", "127.0.0.2", 1, Proto::Udp);
    assert_eq!(
        explain(&udp, &err),
        "1/udp (media-server@port) on 127.0.0.2: address in use"
    );
}

#[test]
fn busy_names_the_port_of_a_skipped_listener() {
    *lock(&BUSY) = vec![("SIP", 5060)];
    assert_eq!(busy("SIP").as_deref(), Some("port 5060 was busy at the start check"));
    assert_eq!(busy("XMPP"), None);
    lock(&BUSY).clear();
}

#[cfg(target_os = "linux")]
#[test]
fn holders_finds_this_process() {
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let lookup = holders(held.local_addr().unwrap().port(), Proto::Tcp);
    let me = lookup
        .holders
        .iter()
        .find(|holder| holder.pid == std::process::id())
        .expect("this process holds the port");
    assert!(!me.name.is_empty());
    assert!(me.exe.is_some());
}

#[test]
fn listening_sockets_reads_listen_rows_of_the_port() {
    let text = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1 0000000000000000 100 0 0 10 0
   1: 0100007F:1F90 0100007F:D431 01 00000000:00000000 00:00000000 00000000  1000        0 4343 1 0000000000000000 20 4 30 10 -1
   2: 0100007F:08AE 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 4444 1 0000000000000000 100 0 0 10 0
";
    assert_eq!(
        listening_sockets(text, 8080, Proto::Tcp),
        vec![Socket { uid: 1000, inode: 4242 }]
    );
    assert_eq!(
        listening_sockets(text, 2222, Proto::Tcp),
        vec![Socket { uid: 0, inode: 4444 }]
    );
    let v6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000000000000:20FB 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 5151 1 0000000000000000 100 0 0 10 0
";
    assert_eq!(
        listening_sockets(v6, 8443, Proto::Tcp),
        vec![Socket { uid: 1000, inode: 5151 }]
    );
    let udp = "   sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops
  100: 00000000:13C4 00000000:0000 07 00000000:00000000 00:00000000 00000000  1000        0 6161 2 0000000000000000 0
";
    assert_eq!(
        listening_sockets(udp, 5060, Proto::Udp),
        vec![Socket { uid: 1000, inode: 6161 }]
    );
    assert!(listening_sockets(udp, 5060, Proto::Tcp).is_empty());
}

#[test]
fn lsof_holders_pairs_pid_and_command() {
    let holders = lsof_holders("p123\ncjava\np456\ncnc\n");
    assert_eq!(
        holders,
        vec![
            Holder {
                pid: 123,
                name: "java".to_string(),
                exe: None
            },
            Holder {
                pid: 456,
                name: "nc".to_string(),
                exe: None
            },
        ]
    );
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
#[test]
fn disabling_http_preserves_the_web_bind_address_and_explicit_test_ports() {
    let setting = |name: &str| match name {
        "http-bind" => "::1".to_owned(),
        "http-listen-enabled" => "false".to_owned(),
        "http-listen-port" => "8080".to_owned(),
        _ => String::new(),
    };
    let web = crate::listen_address(&ListenBind::Property, &setting).unwrap().unwrap();
    assert_eq!(web.ip, std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST));
    assert_eq!(web.http_port, None);
    let explicit = ListenBind::Address("127.0.0.1:0".parse().unwrap());
    let web = crate::listen_address(&explicit, &setting).unwrap().unwrap();
    assert_eq!(web.http_port, Some(0));
}

/// The HTTP listener binds its own written port when its switch is on, and no longer follows http-port, the port of the
/// URLs the server writes (plans/archive/Runtime-Config.md §3.2); an empty or "off" port is not one.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
#[test]
fn http_listens_on_its_own_port_when_its_switch_is_on() {
    let setting = |port: &'static str| {
        move |name: &str| match name {
            "http-listen-enabled" => " True ".to_owned(),
            "http-listen-port" => port.to_owned(),
            "http-port" => "9090".to_owned(),
            _ => String::new(),
        }
    };
    let web = crate::listen_address(&ListenBind::Property, &setting("8081"))
        .unwrap()
        .unwrap();
    assert_eq!(web.ip, std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
    assert_eq!(web.http_port, Some(8081));
    for refused in ["", "off"] {
        let Err(err) = crate::listen_address(&ListenBind::Property, &setting(refused)) else {
            panic!("{refused:?} is not a port");
        };
        assert!(err.to_string().contains("http-listen-port"), "{err}");
    }
}

/// The cluster port is optional and tried anyway when it opens, as HTTP is (plans/archive/Runtime-Config.md §3.5, §6): checked
/// only under `on`, which opens it at every start, not under `auto` (which opens it once another member is live, so a
/// lone server is not warned of a busy port it does not open) nor `off`, nor on a node reached in process only; a port
/// or address that is not one is left to its row.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
#[test]
fn the_cluster_port_is_an_optional_target_only_when_it_is_on() {
    let cluster = |attributes: &str, bind: &ListenBind| -> Vec<Target> {
        let text = format!("<moqui-conf><cluster-member {attributes}/></moqui-conf>");
        let conf = MNode::parse_text("conf", &text).unwrap();
        targets(bind, &conf)
            .unwrap()
            .into_iter()
            .filter(|target| target.listener == "Cluster")
            .collect()
    };
    let property = ListenBind::Property;
    let on = cluster(r#"listen="on" https-port="9444" bind-address="127.0.0.1""#, &property);
    let [target] = on.as_slice() else {
        panic!("one cluster target: {on:?}");
    };
    assert!(!target.required);
    assert_eq!((target.host.as_str(), target.port), ("127.0.0.1", 9444));
    assert!(TRIED_ANYWAY.contains(&target.listener));
    let default = cluster(r#"listen="on" https-port="""#, &property);
    let ports: Vec<(&str, u16)> = default
        .iter()
        .map(|target| (target.host.as_str(), target.port))
        .collect();
    assert_eq!(ports, [("0.0.0.0", 8444)]);
    assert!(cluster(r#"listen="auto" https-port="9444""#, &property).is_empty());
    assert!(cluster(r#"listen="off" https-port="9444""#, &property).is_empty());
    assert!(cluster(r#"listen="on""#, &ListenBind::None).is_empty());
    assert!(cluster(r#"listen="on" https-port="nope""#, &property).is_empty());
    assert!(cluster(r#"listen="on" bind-address="here""#, &property).is_empty());
}
