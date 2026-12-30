# Risky third-party components

The dependencies that would do the most harm if one had a fault, why each is on the list, and what holds it in. All
dependencies, with their licenses, are in `Cargo.lock` and the npm lock files; how advisories are watched, and
the goals for a vulnerable one, are in [SECURITY.md](../../SECURITY.md#vulnerable-dependencies). A component is listed for one
or more of these:

- **C**: compiled from C or C++, or a program that is, so a memory fault is possible in it;
- **Input**: it parses bytes that someone outside chose;
- **Fork**: it is built from a git revision, which no advisory check covers ([Forks](../Build-Test.md#forks));
- **Early**: its version is an alpha or a release candidate.

| Component | Why | Used for | What holds it in |
| --- | --- | --- | --- |
| AWS-LC (`aws-lc-sys`) | C, Input | All cryptography: TLS, SSH, WebRTC, signatures | The only crypto library: `deny.toml` refuses ring and a second copy |
| Chromium, for PDF and the presenter | C, Input | Rendering pages; the presenter opens web pages | A process of its own; the presenter's runs with its sandbox or not at all, behind the server's proxy ([Process](Attack-Surface-Process.md)) |
| Postgres with its extensions; OpenSearch | C (Postgres) | The database; search | Processes of their own; the embedded database has no TCP port on Unix. The embedded Postgres brings the libraries it loads (OpenSSL, ICU, libxml2, lz4, zstd; on Linux Kerberos too), so their fixes come with a new Postgres archive, not with the system's updates; their notices are in its `dependency-notices` |
| The GPL media helper (`moqui-gpl-helper`), with FFmpeg and its codecs | C, Input | Converting uploaded media | A process of its own, never linked. Its crates are in the advisory checks; FFmpeg and the codecs, pinned by version and sum, are in none |
| jemalloc | C | Memory allocation of the binaries | - |
| SQLite; CEF, GTK and the system's web views | C, Input | The apps' local store and windows; not in the server | - |
| quickjs-oxide | Fork, Input | Scripts and templates, on every request | Forbids `unsafe`; no JIT; time and memory limits on a script |
| `imap` 3.0.0-alpha.15 | Early, Input | Reading mailboxes of outside servers | A size and a time limit on an answer ([External systems](External-Systems.md)) |
| `mail-parser`, `html5ever`, `ammonia` | Input | Mail from anyone, and HTML before it is shown | HTML is cleaned by `ammonia` |
| `image`, `zip`, `calamine`, IronCalc (Fork), `tar`, `flate2` | Input | Uploaded pictures, archives and spreadsheets | Limits on size ([Files](Attack-Surface-Files.md)) |
| `gix` | Input | Packs that a git client pushes | `git-server@max-object-size` and `git-server@max-delta-depth` |
| `yrs` | Fork, Input | Updates of documents edited together | The fork bounds the depth and the memory of an update |
| `hyper`, `axum`, `tonic`, `rustls` | Input | Every web request | Limits on headers, bodies and time |
| `russh`, `russh-sftp`, and the `ssh-key` that `russh` takes | Input | The SSH server, and the SSH and SFTP clients | - |
| `str0m`, `rsipstack`, `turn-server-proto` (Fork) | Input | Calls, phones and TURN | Off until turned on |
| `mysql` | Fork, Input | A MySQL database, where one is used | Verified TLS unless it is turned off |
| candle (Fork), `tokenizers`, `minijinja` | Input | Models that an administrator installs | The model runs in the helper process |
| `tinyasr` (copied into `crates/moqui-ml/vendor`), `ptts`, `xn` | Input | Speech models that an administrator installs | They run in the helper process, on files checked by SHA-256. No advisory check covers the copy of `tinyasr` |
| `huskarl` | Fork, Input | OAuth and OpenID Connect sign-in | - |

A new dependency that is C, or that parses input from outside, belongs in this table; one in C also needs its reason in
[Native code and C libraries](../Build-Test.md#native-code-and-c-libraries).
