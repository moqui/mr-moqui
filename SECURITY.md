# Security Policy

## Supported Versions

The primary supported version for this repository is the latest commit in the master (primary) branch.

Moqui Ecosystem projects are maintained by volunteer contributors, primarily people who use and work with the code as part of their employment or professional services. There are periodic community releases but most distributions and releases involve custom code and are managed, internally or publicly, by third parties. Community releases are checkpoint releases, not maintained release branches, and are best for evaluation rather than production use.

Moqui uses a continuous release approach for managing code repositories. Aside from new (work-in-progress) and archived repositories, the master branch in each repository is considered production ready. Rather than running a centrally dictated release schedule and process, the focus is on keeping master branches in a production ready state so that users may use whatever release process and frequency they prefer.

For most use cases we recommend using code directly from the master branch in each repository. For stabilization and periodic updates (instead of continuous) we recommend using a fork for each git repository with an upstream remote pointing to the Moqui Ecosystem repository for easy upstream updates.

## Reporting a Vulnerability

**Before 0.1.0.** MR Moqui is not ready for production: run it only on development machines, with no real business
data or credentials. The first security review is finished (2026-11-27; its register is
[plans/archive/Security-Review.md](plans/archive/Security-Review.md), its map
[docs/security/](docs/security/Attack-Surface.md), and what it left in
[plans/Remaining-Work.md](plans/Remaining-Work.md#sessions-notifications-and-security)). No security
review has read mr-home and mr-three yet. Until 0.1.0 findings, open vulnerabilities included, are recorded openly in
this repository. With no production systems to protect, the repository is the project's internal disclosure, and a
finding may be reported in an issue or a pull request. From 0.1.0 the policy below applies, as it does for Moqui
Java: a private report to the board, kept in the board's private repository until it is fixed.

To report security issues that should not be disclosed publicly before they are fixed, please use the private **[moqui-board@googlegroups.com](mailto:moqui-board@googlegroups.com)** mailing list. Anyone can send messages to it. Only members of the group can read them.

The report "Security" of a self audit ([Self-Audit.md](docs/ai/Self-Audit.md)) goes the same way: a person sends it to that list. Its other report is for a public issue, and is read once more for security problems before it is filed.

A report helps most when it says how to make the problem happen: exact steps on the demo data, or a spec that fails. One that was not reproduced is welcome when it says so.

## Vulnerable dependencies

MR Moqui is a volunteer-driven open source project, not a commercial product. The times here are goals the contributors
aim for, not commitments, and there is no service level agreement (SLA).

The goal for a dependency with a published vulnerability is to fix it, or upgrade to a version that has the fix, within:

| Severity | Goal |
| --- | --- |
| Critical | 14 days |
| High | 30 days |
| Everything else, an unmaintained or yanked package included | The next release |

An advisory with no score, about half of the RustSec database's, is taken as high unless it says itself how severe it is.
The time is counted from the day the advisory is published. For a library with no known vulnerability the goal is an update
at each release ([Before a release](docs/Build-Test.md#before-a-release)).

**How it is watched.** `cargo deny check advisories` compares `Cargo.lock` with the RustSec database: a vulnerability or
a yanked version fails it, and [deny.toml](deny.toml) ignores none. `./moq deny-apps` does the same for the desktop and
mobile apps' own targets and for the crates of the GPL helper, the separate program that converts media and talks to mesh
radios. `./moq audit-js` checks the npm lock files and the libraries that are copied into the
repository. `./moq release-audit` runs all three before a release. `./moq advisories` lists what the first two find with
the day that is each one's goal, and what is past it; nightly jobs ([ci.xml](ci.xml)) run it, `cargo deny` and
`./moq audit-js`, which fails on any advisory from the night the registry has it, since the registry gives no day of
publication to count from. `./moq outdated-js` lists newer
versions of the JavaScript libraries; `./moq update-js` takes one that is at least 14 days old, and with `--security` a
newer one that fixes a vulnerability.

**What they do not see.** A dependency taken from a git fork ([Forks](docs/Build-Test.md#forks)), and the programs that
the packages carry or run (Postgres and its extensions, OpenSearch, the browser engine, and FFmpeg with the codec
libraries that the GPL helper links: libvpx, SVT-AV1, dav1d, Opus, LAME), are in no advisory check; looking for newer
versions of them is a step [before a release](docs/Build-Test.md#before-a-release). The project may not hear of a
vulnerability in one, or may hear late, so for these the goal is counted from when a contributor learns of it. A report
of one is welcome.

**When no version has the fix.** The ways there are: patch it in a fork, replace the dependency, or leave the feature
that uses it out of the build. An advisory that is let through instead is named under `ignore` in `deny.toml` with its
reason, where the next audit shows it.

## Issues and Pull Requests

For more information on submitting issues and pull requests please see the [Issue and Pull Request Guide](https://moqui.org/m/docs/moqui/Issue+and+Pull+Request+Guide) on moqui.org. Code contributions also need a signature in [AUTHORS.md](AUTHORS.md); its Contributing section says what happens to a pull request from an account that has not signed.

## Attack surface

A map of the HTTP routes, screens, REST, WebSocket, and the other listeners in this repository starts at [Attack-Surface.md](docs/security/Attack-Surface.md), which holds the lock-down options and the table of the map's files. Each area has its own file, `docs/security/Attack-Surface-*.md`: web authentication and controls, routes and REST, administration, tools, the LLM gateway (`/llm/v1`), A2A (default off), MCP and Assist, git, mail, DAV and SFTP, SSH, calls and messaging, the cluster and edge node, clients, stored secrets, and the BOSS, HOME, Marble, PASS and THREE applications.

Proof tests (what is covered, and how to run them with `moqui test-client`): [Proof-Tests.md](docs/security/Proof-Tests.md).
