# moqui-mesh

Mesh radios for Chat ([Chat-Mesh](../../plans/archive/Chat-Mesh.md) §4.1): MeshCore's companion protocol, the links to a
radio and a fake radio for tests. No framework dependency, so the server's adapter, the desktop app and the Android
app (through moqui-client) all link it.

- `src/meshcore`: our own codec, written against the
  [companion protocol](https://docs.meshcore.io/companion_protocol/) and, where it is silent or differs, the companion
  firmware's sources (v1.18.0). `Command` and `Event` are the typed frames, `frame` the serial and TCP framing,
  `Session` the exchange (one command in flight, pushes apart, time passed in), `Connection` a session on threads of
  its own with reconnect and backoff, `MeshCore` the `MeshNetwork` trait over it. `fixtures.rs` holds the hand-written
  frames the tests decode, each naming its source.
- `src/network.rs`: the `MeshNetwork` trait, the same for MeshCore and the networks to come (CM13), with what every
  network shares: `NetworkId`, a node's `NodeKey` and its `NodeAddress` with its network, a `ChannelRef` (a slot or a
  named group), and `NetworkTraits`, how networks differ (text limits, the acknowledgement model and its window,
  whether a channel's sender rides in its text, custody, positions, where airtime comes from, signed senders), which
  the server's adapter and the apps read in place of a network's constants. `meshcore::TRAITS` are MeshCore's.
- `src/airtime.rs`: a LoRa packet's time on air (Semtech's formula) and a MeshCore text packet's bytes, for the
  server's airtime budget ([Chat-Mesh, Airtime](../../docs/interfaces/Chat-Mesh.md#airtime)).
- `src/link.rs`: serial (feature `serial`, the `serialport` crate, MPL-2.0) and TCP (feature `tcp`) links; both are
  default features. `src/link/host.rs`: a link whose device I/O is the host app's (the Android app's USB host and
  Bluetooth LE in Kotlin, CM10): a `HostPort` the host opens, writes and closes, fed back through a `HostFeed`, bytes
  on a stream or one whole frame per Bluetooth notification (`Framing::Datagram`, which the connection's session then
  takes frame by frame).
- `src/helper/proto.rs` (feature `helper-proto`, serde and serde_json only): the JSON lines to a helper process that
  drives a radio mr-moqui cannot link (a radio running Meshtastic, through moqui-gpl-helper), which the helper links too
  ([Mesh-Helper](../../docs/interfaces/Mesh-Helper.md)).
- `src/fake` (feature `fake`): a fake companion radio on TCP and a small mesh of them, with scripted contacts,
  acknowledgements (delayed or lost), waiting messages, channels, adverts with positions and key export.

## Run and test

```sh
cargo test -p moqui-mesh                    # the codec against its fixtures, the fake mesh over TCP, and the
                                            # host link over a fake Bluetooth and a fake USB transport
cargo run -p moqui-mesh --features fake --example fake-radio -- --port 5000
cargo run -p moqui-mesh --example meshcore -- --tcp 127.0.0.1:5000 --to Echo --text hello
cargo run -p moqui-mesh --example meshcore -- --serial /dev/ttyACM0 --channel 0 --text hello
```

`fake-radio` starts a radio on the port with peers ("Echo" answers each direct message, "Rover" posts on the Public
channel with `--chatter SECS`); an Android emulator reaches it after `adb reverse tcp:5000 tcp:5000`. `meshcore` is
the command-line check against a real radio: it prints the radio's identity, settings and contacts, sends, and prints
what comes in.
