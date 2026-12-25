# Mesh helper protocol

A mesh radio whose client API mr-moqui cannot link is driven by a **helper**: a program of its own that speaks the
radio's API on one side and JSON lines to mr-moqui on the other. The first is a radio running Meshtastic, whose
client API is GPL-3.0 protobufs, through `moqui-gpl-helper meshtastic` (plans/archive/Chat-Mesh.md §4.9). The protocol is
mr-moqui's (CC0): `moqui_mesh::helper::proto` (moqui-mesh's feature `helper-proto`), which the helper links too, so
the types have one source. The protocol is defined and tested here; mr-moqui's side of it is moqui-mesh's
`helper::network` (feature `helper`, CM11b), the radio's `MeshNetwork` over the helper's process, and the driver of a
radio running Meshtastic over that ([Chat-Mesh](Chat-Mesh.md#a-radio-running-meshtastic)). Not yet run against the real
helper and a radio.

Contents: [the boundary](#the-boundary) · [framing](#framing) · [versions](#versions) · [commands](#commands) ·
[answers and events](#answers-and-events) · [values](#values) · [errors](#errors) · [code and tests](#code-and-tests)

## The boundary

- **mr-moqui never links GPL code.** The helper is a separate process, in a repository of its own under GPL-3.0
  (github.com/moqui/mr-gpl-helper). In a checkout, `./moq build` clones it into `helpers/mr-gpl-helper` and builds it
  beside `moqui` as the executable `moqui-gpl-helper` ([Build-Test](../Build-Test.md#the-gpl-helper)). mr-moqui's
  archives and desktop app carry it beside `moqui` as a separate program with its source offer, and the source release
  carries its source; on a server without it (`--no-gpl-helper`, a container image) the operator installs it
  (`cargo install`, or the binary copied beside `moqui`).
- **The helper links mr-moqui's protocol module**, a CC0 crate, by git: moqui-mesh with default features off and
  `helper-proto` on, which brings only serde, serde_json and moqui-helper's framing (and moqui-mesh's own small
  dependencies). The helper's
  `Cargo.toml` pins it to a mr-moqui revision; `./moq build` patches it to the checkout's own `crates/moqui-mesh`, so
  both sides of a build speak the same protocol.
- **The server finds the helper** by `chat/mesh@helper-command`: by default `moqui-gpl-helper` beside its own executable
  first, then on the `PATH`; any other value is used as it is.
- **mr-moqui starts the helper** (CM11b) when a radio names it, with the radio's device on the helper's command line, and
  talks to it over the helper's standard input (commands) and standard output (answers and events). The helper's
  standard error is its log, which mr-moqui keeps as the radio's log lines. The helper exits when its standard input
  closes, so it never outlives mr-moqui's side of the link. It writes no core file, and on Linux is not dumpable: no
  other process of its user reads its memory.
- **Secrets stay in the radio.** A channel's key never crosses the line: `list_channels` answers indices and names
  only, and a field the helper sends beyond those is dropped.

## Framing

- **A line is one JSON object** in UTF-8, ended by `\n` (a `\r\n` is read too). JSON's own escapes keep newlines out
  of strings, so a line never holds one.
- **At most 64 KiB** (`MAX_LINE`, 65,536 bytes without the newline). A writer never writes a longer one
  (`encode` refuses it); a reader reads a longer one to its newline and drops it, so one bad line costs only itself.
  A blocking reader uses `read_line`; a reader on its own terms (an async driver) feeds bytes to `LineSplitter`, or
  uses a codec with the same bound (tokio's `LinesCodec::new_with_max_length(MAX_LINE)`), never an unbounded line
  reader; `decode` checks the length again. A long answer is split: `list_contacts` is answered in as many `contacts`
  lines as it needs.
- **Every line has a `type`.** The other keys are the fields of that type; their order means nothing.
- **Fields a reader does not know are passed over.** A field a type needs is required: `id` on every answer,
  `protocol` and `min_protocol` on mr-moqui's `hello` and `protocol` and `network` on the helper's, `from` and `text`
  on a `message`, an address on a contact or an identity, `lat` and `lon` on a position, `to` and `text` on a send;
  a line without one is refused. Another field left out takes its default (absent, empty, false).
- **Each line is checked** after it is read, and refused as a field error when it breaks a rule: numbers finite,
  latitude within ±90 and longitude within ±180, a channel or air utilisation 0 to 100, a battery level 0 to 100 or
  101 (Meshtastic's mark for outside power), a voltage 0 to 100; an address 1 to 128 bytes, a name (long name, role,
  firmware, region, preset, a channel's name) at most 40 bytes (`MAX_NAME`; Meshtastic's long name is 39), a short
  name at most 4 characters (`MAX_SHORT_NAME`, as Meshtastic's), a text or a reason at most 1,024 bytes (`MAX_TEXT`),
  a public key lowercase hex of at most 64 bytes, an error's `code` or a delivery's `outcome` 1 to 40 bytes,
  a hello's `network` not empty, at most 1,024 contacts in a line (`MAX_CONTACTS`) and 64 channels
  (`MAX_CHANNELS`); a `pkc` message carries its `public_key` and no `channel`.
- **A `type` a reader does not know decodes as `Unknown`**, kept whole, never an error that ends the link: mr-moqui
  logs it and goes on; a helper answers an unknown command with an `error` of code `unsupported`. A value of an open
  set a reader does not know (an error's `code`, a delivery's `outcome`) is kept as it came.
- **Commands carry an `id`**, a number mr-moqui gives, unique on the link. Every answer carries the id it answers; an
  event carries none, except `delivery`, which carries its send's.

## Versions

- **The first line is mr-moqui's `hello`**: the highest and lowest protocol versions it speaks (`protocol`,
  `min_protocol`) and its name and version. The helper answers with its own `hello`: the version agreed on (the
  highest both speak, `negotiate`), its name and version, the network it drives (`meshtastic`), the radio's identity
  when it is connected, and the network's limits as it knows them. When the ranges do not meet it answers an `error`
  of code `version` and ends.
- **Nothing before the hello.** A helper answers any other command before it with an `error` of code `bad_request`,
  and sends no event until it has answered the hello.
- **mr-moqui checks the version agreed** is one it speaks (`HelperHello::agreed`); a hello with another, or a
  `network` other than the radio's, ends the link.
- **The version is 1.** A new optional field, a new event type or a new value of an open set does not change it,
  since a reader passes over what it does not know. A field whose meaning changes, or a new field a reader must act
  on, does.

## Commands

mr-moqui to the helper, each with its `id`:

| `type` | Fields | Answered by |
|---|---|---|
| `hello` | `protocol`, `min_protocol`, `client`, `client_version` | `hello`, or `error` `version` |
| `get_identity` | | `identity` |
| `send_direct` | `to` (an address), `text`, `want_ack`, `public_key` (whose radio it is for) | `accepted` once the radio took it; with `want_ack`, a `delivery` later |
| `send_channel` | `channel` (an index or a name), `text` | `accepted` |
| `set_name` | `name`, `short_name` | `accepted` |
| `set_position` | `lat`, `lon`, `alt_m`, `precision_m`, `at` | `accepted` |
| `get_status` | | `status` |
| `list_contacts` | | `contacts`, one or more lines, the last with `more` false |
| `list_channels` | | `channels`: indices and names, never keys |
| `shutdown` | | `accepted`; the helper lets the radio go and ends |

## Answers and events

The helper to mr-moqui:

| `type` | Fields | What |
|---|---|---|
| `hello` | `id`, `protocol`, `helper`, `helper_version`, `network`, `identity`, `limits` | The answer to `hello` |
| `identity` | `id`, `identity` | The radio's own identity |
| `accepted` | `id`, `packet_id` | The radio took the command |
| `status` | `id`, `connected`, `metrics`, `firmware`, `region`, `preset` | The radio's state |
| `contacts` | `id`, `contacts`, `more` | A part of the node list |
| `channels` | `id`, `channels` | The channels: `index`, `name`, `role` |
| `message` | `from`, `channel`, `text`, `pkc`, `public_key`, `sent_at`, `received_at`, `hops`, `snr`, `rssi`, `packet_id` | A text received: on `channel`, or direct to us when it has none. `sent_at` is the sender's own time, only when its packet carries one; `packet_id` the sender's id for the packet, by which one heard again is known (left out, or 0: it has none, and a command in it is not taken without a command key) |
| `delivery` | `id`, `outcome`, `reason` | What became of a `send_direct` with `want_ack`: `delivered`, `relayed` (a neighbour passed it on; the recipient's acknowledgement did not come), `failed` with the radio's reason |
| `node` | a contact | A node was heard or changed |
| `position` | `from`, `position` | A node's position |
| `metrics` | `from` (none for our radio), `battery_level`, `voltage`, `channel_utilization`, `air_util_tx`, `uptime_secs` | A radio's metrics |
| `link` | `up`, `reason`, `identity` | The helper's link to the radio went up (with its identity) or down (with why) |
| `error` | `id`, `code`, `message` | A command failed (with its `id`), or a fault of the helper's own (none) |

- **`pkc` is the trust mark.** A direct message is `pkc` only when it came encrypted to our radio's public key by the
  sender's (Meshtastic's PKC, firmware 2.5 and later), and it then carries `public_key`, the key the radio decrypted
  it with. A channel's message, and a direct message under a channel's shared key, is never `pkc`: anyone on the
  channel can claim its sender. mr-moqui takes a sender as verified (plans/archive/Chat-Mesh.md §4.5) only from a `pkc`
  message whose `public_key` is a registered address's, over a trusted link: verification binds to that key, never to
  a lookup of `from` in the radio's contacts, and a node number alone is never an identity. Verified is what a command
  needs; a post or a follow takes the `pkc` message's key over any link, so on an untrusted one it is the link's word
  ([Chat-Mesh](Chat-Mesh.md#the-line)).
- **A `send_direct` with a `public_key` is for that key's holder**, not for whoever has the address now: the helper
  encrypts it to that key, and answers `unknown_node` when it knows another key for the node, or none. mr-moqui gives
  it for each text to a registered address, and sends nothing to a node once it is reported with another key.
- **A `delivery` is final** for its send: one per `send_direct` with `want_ack`, after its `accepted`.

## Values

- **An address** is the network's text form of a node (Meshtastic: `!a1b2c3d4`, the node number in hex).
- **A public key** is lowercase hex, at most 64 bytes; uppercase is refused, not folded.
- **A channel** is a number (the radio's index for it) or a string (a named group).
- **Times** are Unix seconds; positions are degrees on WGS 84, altitude in metres, with an optional `precision_m`
  where the radio blurs it.
- **Text** is UTF-8, at most 1,024 bytes on the line whatever the network; the network's limits are in bytes, given by the hello's `limits` (`direct_text_max`, `channel_text_max`, and
  `in_flight`, the sends wanting an acknowledgement the radio holds at once). mr-moqui fits its text within them; a
  helper refuses a longer one with `too_long`, never cuts it.

## Errors

- **An `error` answering a command** carries its `id`, a `code` and a `message` for the log. The codes:
  `bad_request` (a line it could not read: when the line had an `id`, the error carries it), `version`, `unsupported`,
  `not_connected`, `timeout`, `too_long`, `unknown_node`, `unknown_channel`, `busy` (the radio's queue is full: try
  again after a delivery), `refused` (the radio's reason in the message), `internal`. A code a reader does not know is
  kept as it came and treated as `internal`.
- **A line that cannot be read** (not JSON, not an object, no `type`, over the limit, not UTF-8, a field missing,
  of the wrong kind or breaking a check) is logged by its reader and dropped; the link goes on. When it was a command
  with a readable `id`, the helper answers `bad_request` to that id.
- **A log never holds a line's content.** A bad line is logged by what was wrong with it, never whole: the errors
  name a missing field or the rule broken, not the value, and show at most 64 bytes of an unknown `type` (`logged`, cut so in an `Unknown` line too). A message's
  text is not logged at all.
- **mr-moqui reads at most 1,024 contacts** in all the `contacts` lines answering one `list_contacts`
  (`ContactsCollector`; the helper's `contacts_lines` sends no more), and gives up on the answer past them. The
  helper leaves out a contact that breaks a check, so one bad node never costs the line it would be in.
- **The helper ending** (its standard output closed, or the process gone) is the radio's link lost: mr-moqui marks
  the radio not connected and starts the helper again with backoff, as it reconnects a radio of its own.
- **A command with no answer** in its time is a timeout for mr-moqui, which goes on; a late answer to it is dropped.

## Code and tests

- `crates/moqui-mesh/src/helper/proto.rs`: the types, `Request` and `FromHelper` with their `encode` and `decode`,
  `HelperHello::agreed`, `contacts_lines` and `ContactsCollector`, and the checks of each line. The dispatch on `type`
  is written out rather than left to serde's tagged enums, which do not read numbers back under serde_json's
  `arbitrary_precision`. The framing it re-exports (`read_line`, `LineSplitter`, `write_line`, `ProtoError`,
  `negotiate`, `MAX_LINE`) and the envelope of a typed line are moqui-helper's `proto`, which the media helper's
  protocol shares ([Media-Helper](Media-Helper.md)).
- `crates/moqui-mesh/src/helper/proto_tests.rs`: every command and line round-tripped, unknown fields and types, bad
  lines, the line limit, version agreement, a long contact list split and capped, channels without keys, required
  fields, the checks, a PKC message's key, errors that echo no values (`cargo test -p moqui-mesh --lib helper`); the
  bounded reader and splitter are tested in moqui-helper (`cargo test -p moqui-helper --lib proto`).
- `crates/moqui-mesh/src/helper/network.rs` (feature `helper`): mr-moqui's side, a layer over moqui-helper's
  supervisor: its hello checked, commands answered by id within their time, events mapped to `MeshEvent` (a direct
  message's `sender_key` only from a `pkc` message's key; a `delivery` as `Acknowledged`, `Relayed` or
  `NotDelivered`), and its watchdog, hung after three commands in a row with no answer; `crates/moqui-mesh/src/fake/helper.rs`
  (feature `fake`): a fake helper of mr-moqui's own over in-memory pipes (`cargo test -p moqui-mesh --lib
  helper::network`).
- `crates/moqui-helper/src/process/` (moqui-helper's feature `process`): the supervisor both helpers share, the helper
  started with its environment cut to the path, home, locale and log filter, its input written by a thread of its own
  through a bounded queue, its log kept, and started again with backoff when it ends or its layer's watchdog takes it
  as hung (killed with its process group); `crates/moqui-helper/src/lookup.rs`: where the program is found
  (`cargo test -p moqui-helper`).
- The helper's side, and its fake device, are in moqui-gpl-helper; mr-moqui's driver (CM11b) is tested against a
  fake helper of its own.
