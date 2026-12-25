# Release checks

Status 2026-11-30: plan, first pass; nothing built. It came out of [Autofill-Tools](archive/Autofill-Tools.md), whose web
tabs make the desktop app a browser that must keep up with Chromium's security fixes, and it stands alone: it serves
servers that never open a web tab. It is short on purpose and is worth expanding before it is built: the feed's exact
format and signing, the pipeline's sources, the component cases and the screens are outlined here, not designed. The
release indexes named for Chromium and CEF are from memory and are checked first.

The goal: someone learns of a new release without having to go and look. Three things can be behind: the Chromium
inside the desktop app, MR Moqui itself, and each installed component, which may be released more often than the
framework. Each gets a check, a place where it shows, and one notification per new release. Nothing here installs
anything: updating stays an administrator's or a user's act.

Privacy comes first. A server asks nobody anything unless its administrator turns the check on, and a check is a plain
read of a public file that says nothing about who asks.

Sections: [1 what is there](#1-what-is-there) · [2 design](#2-design) ([2.1 the feed](#21-the-release-feed),
[2.2 the project's watch](#22-who-watches-chromium), [2.3 apps](#23-in-the-apps), [2.4 servers](#24-on-a-server),
[2.5 components](#25-installed-components)) · [3 phases](#3-phases) · [4 tests](#4-tests) ·
[5 decisions](#5-decisions) · [6 open points](#6-open-points)

## 1. What is there

| Area | Now | Where |
|---|---|---|
| App release check | Built (RC3's first part): the desktop and Android apps ask the release repository for its latest `v*` tag once a day (and at a start after a day away), on by default with a switch (the desktop tray's "Check for updates daily", the account menu's Updates in both), and compare it with the app's own version; a newer release is notified once, with its release page. Any build checks, one with no download of its own too; a build of another's names its repository with `MOQUI_RELEASE_REPO` (empty: no check) | `crates/moqui-client/src/release_check.rs`, `crates/moqui-client-tauri/src/release.rs`, `crates/moqui-desktop/src/updates.rs`, [Privacy](../docs/Privacy.md) |
| App updates | The desktop app's signed update feed, asked when the release check finds a newer release, installs only a package signed by the project's key. A build without a feed (the project's builds of 0.1.0) has no updater: the check's notice links to the release page | `crates/moqui-desktop/src/updates.rs` |
| The app's Chromium | The CEF build `tauri-runtime-cef` pins, its archives' hashes in the repository. Nothing compares it with Chromium's releases | `crates/moqui-desktop/Cargo.toml`, `cef-archives.sha256` |
| Server notices | System › Home "Needs attention" lists the checks of the registered readiness providers (`moqui.server.ReadinessProvider`; states `ready`, `warning`, `failed`, `unavailable`), which Health reads too. A failed check is critical there, a warning or unavailable one a warning | `tools/service/moqui/tools/SystemHomeServices.xml`, `org.moqui.admin.ReadinessServices`, [Practices-App-Dev](../docs/dev/Practices-App-Dev.md) |
| The running version | The framework's version and build package | `crates/moqui-core/src/build_info.rs`, `startup.rs` |
| Components | `component.xml` has a `version`. A component deployed from git on System › Components has Check for Update and Update, by hand, against its branch (`preview#ComponentUpdate`, `update#Component`) | [Component-Deploy](../docs/tools/Component-Deploy.md) |
| Component sources | `addons.xml` names each repository's `release`, `binary` and `git` locations for `./moq component-get`; a component placed from an archive keeps no record of where it came from | `addons.xml`, `scripts/moq/` |
| Managed instances | A manager knows the version each instance reports (`telemetry@service-version`, Monitor's Releases) | Component-Deploy, [Run-Deploy](../docs/Run-Deploy.md#managed-instances) |
| Outgoing requests | A client that takes https and public addresses only (`moqui_lib::http::PublicOnly`) | `crates/moqui-lib/src/http.rs` |

## 2. Design

### 2.1 The release feed

The project publishes one small JSON file per product (`mr-moqui`, the desktop app, the Android app): its releases,
each with the version, the date, a link to the notes, `security` (true when it fixes a vulnerability), and for an app
its Chromium version. A release may name the oldest version that can upgrade to it.

- The release process writes it (a step of the pre-production skill), so a release without its feed entry is not
  done.
- The desktop updater's feed is signed today, and stays so. Whether the plain notice feed is signed too is open (§6).
- It is served from the project's own hosting ([Dogfood](Dogfood.md)), and from the GitHub repository until then.
- A component's repository can publish a feed in the same format (§2.5); Smithy serves one for a repository's
  releases.

### 2.2 Who watches Chromium

The project does, with a scheduled pipeline of the mr-moqui repository:

- It compares the CEF build the desktop app pins with the current stable Chromium and the CEF builds for it (their
  release indexes, to check).
- When the pin is behind a stable release with security fixes it opens an issue and notifies the maintainers, naming
  the `tauri-runtime-cef` release that carries the fix, or that none does yet.
- The project sets a target for the app release that follows (a number of days, with the release process), and the
  issue counts against it.
- The same pipeline can report the other pinned engines and libraries later; the Rust advisories are `cargo deny`'s
  already.
- **The server's Chromium** (added Dec 2 for [Assist-Presenter](archive/Assist-Presenter.md) D27): the browser worker browses
  the web with the server's Chromium (embedded, downloaded or the distribution's), which the CEF pin does not cover.
  The pipeline also compares the Chromium that `embed-chromium` and `./moq chromium-download` take with Stable's
  security releases (a snapshot at the branch position misses Stable's merges), and a server's readiness check (RC2)
  names its worker's Chromium version when it is behind.

### 2.3 In the apps

- **The check** (built): the app asks the release repository for its latest `v*` tag (D4's mechanism: git's own
  `ls-refs` over smart HTTP, no API, no token), not the update feed, so a build with no feed and one for a system with
  no download learn of a release too. Once a day while it runs, and at a start after a day away, as well as when the
  user picks the tray item or the account menu's Updates; on by default (D7), with the tray's switch and the Updates
  dialog's. A newer release is a notification once, and the tray's "MR Moqui <version> is available…" (the account
  menu's Updates on the phone) opens its release page; with an update feed, the feed is then asked and the tray's
  "Install update …" is as before, but in an app installed from a `.deb` or `.rpm`, which opens the release page (to
  check on Linux at a release: the tray of a `.deb` or `.rpm` build with a feed says "is available…" and never "Install
  update"; the AppImage's installs). The `security` mark of a release needs the notice feed (§2.1), not built.
- **Said exactly.** The tray's "About updates…" and [Privacy](../docs/Privacy.md) describe the check in full, for
  those who look into such things:
  - the feed's URL or URLs, written out as this build has them (`MOQUI_DESKTOP_UPDATER_ENDPOINT`), with the request
    as it is sent for this computer (the variables filled in) beside the pattern;
  - what the request carries: a GET over https with the values of the URL's variables and nothing else
    (`{{current_version}}`, `{{target}}`, `{{arch}}`, `{{bundle_type}}`: the app's version, the OS, the processor
    and the package kind), no cookie, no account, no server name and no id of the installation; the feed's host sees
    the computer's address as any web server does;
  - when: once a day while the app runs, at a start after a day away, and on the tray item; the time of the last
    check and what it answered;
  - what it does with the answer: compares versions on this computer, and downloads nothing until the user picks
    "Install update …", from a URL the feed names, which is shown before the download and whose package must be
    signed by the project's key;
  - how to turn it off, and that the build's age still gives a notice then, with no request.
  The app's log has a line for each check with the URL asked. Privacy lists the project's own feed URLs for its
  builds; a build of another's names its own in the app.
- **Without any request,** the app knows its own build date. A build older than a set age says so in the same
  places, so an app that never asks still tells its user to look.
- **Web tabs** ([Autofill-Tools §3.2](archive/Autofill-Tools.md#32-isolation-of-a-web-tab)): an app that is behind a
  `security` release, or past the age, shows a warning in the browser's chrome on every web tab. It does not turn
  them off. A setting can make it do so (links then open the system browser), off by default (D3).
- **A build with no update feed** (a distribution's package, a build of one's own) reads the product feed for the
  notice alone, and describes it the same way: that feed's URL, which has no variables.
- **A node in the app** is updated with the app, so the server's check (§2.4) is not offered there and the app's
  stands for it.
- **As a client:** when the server's client config names a newer version than the app can work with, the shell says
  to update the app. This needs no request beyond the config the client already reads.
- **Android:** Google Play updates a Play install. A direct-download APK checks as the desktop does, with the same
  description in its settings, and links to the download; the OS checks its signature.

### 2.4 On a server

**Off by default.** A server makes no request until an administrator turns the check on (D2). The setting is a conf
element of its own (`release-check`: `enabled="false"`, `feed-url`, `interval-hours`, `components`), with its
defaults in `MoquiDefaultConf.xml`, its XSD attributes and its conf schema entry.

- **Said exactly,** as in the app: the screen and the conf's description give the feed's URL and what a request
  carries, so an administrator knows what turning it on does.
- **By hand:** "Check for releases" on System › Components does one check, on the administrator's act, whether or
  not the scheduled one is on. Where the check is off the screen says so once, with where to turn it on, and nothing
  nags.
- **Scheduled:** with `enabled="true"`, a daily job (`check_Releases`, at a minute chosen at random) reads the
  `mr-moqui` feed and compares it with the running version.
- **The request:** https only, public addresses only, a size limit and a timeout, no credential, and nothing about
  the instance: the server reads the feed and compares by itself.
- **What it keeps:** a table (`moqui.server.ReleaseStatus`): the subject (the framework or a component), the
  installed and newest versions, the date, `security`, when it was checked, and the version an administrator
  dismissed.
- **Where it shows:** a readiness provider reads the table (it changes nothing, as a provider must), so the result is
  in System › Home "Needs attention" and in Health with no screen of its own.

| Found | Check state | Attention |
|---|---|---|
| The check is off and never run by hand | no check | not listed |
| Up to date | `ready` | not listed |
| A newer release | `warning`, until dismissed for that version | warning |
| A newer `security` release | `failed`; it cannot be dismissed | critical |
| On, and the feed not read for a week | `unavailable` | warning |

- **Notification:** once per new release, on a topic of its own (`SystemRelease`) to the users who hold the
  permission the provider names, so it is in the tray's Notifications; a `security` release also by mail to the alert
  contacts where there are some.
- **A cluster** runs the job once. **A manager** of instances checks once and shows on Instances which of them are
  behind, from the version each reports; a managed instance does not ask by itself. An edge node has its own
  setting.

### 2.5 Installed components

A component is checked by where it came from, with the framework's check (the same setting, `components`) or by
hand. Each is checked on its own: one that fails is logged by name and shown as not checked, and the others go on.

| Source | How it is known | The check |
|---|---|---|
| Deployed from git on System › Components | its `DeployedComponent` row: URL, branch, commit | the remote's refs, read without fetching: the branch's head against the deployed commit, and the newest version tag against `component.xml`'s `version` |
| A git clone in a component directory | its `.git`: the origin's URL, the branch, the commit | the same, read only: the working tree is never fetched into or changed |
| A release archive (`./moq component-get`) | `source-url` on its `component.xml` (new: the component names its git home), else the `git` location `addons.xml` gives it | the newest version tag against its `version` |
| A release feed, where the source has one | `release-feed` on its `component.xml` (new), in the format of §2.1 | the feed's newest release, with `security` and the notes |
| The framework's own components (`base`) | ship with the binary | not checked apart |

- **Version tags** are `v` and a semantic version; a pre-release tag counts only for a component that runs one.
  Listing a remote's refs is one mechanism for GitHub, Bitbucket, Smithy and any other git host, with no API of the
  host's and no token for a public repository (D4). A private one is asked with the credential its deployment has,
  or is shown as not checked.
- **Where it shows:** a readiness check per component (the states of §2.4's table), and on System › Components the
  columns Installed, Newest and Checked, beside the Check for Update and Update a git deployment has today.
- **Compatibility:** a feed can say the framework version a release needs; a release that needs a newer MR Moqui is
  shown as such, not as an update to take. Without a feed that is known only at the deploy's preview.
- **A dev instance** shows the results as information only: its components are working trees their developer pulls.
- **A URL a component names** is asked as any other: https, public addresses only, within the limits. A component
  is code an administrator already chose to load.

## 3. Phases

| Phase | What | Done when |
|---|---|---|
| RC1 | **The project's watch and the feed:** the scheduled pipeline for Chromium and CEF; the release feed written by the release process, with `security` and the app's Chromium version | A behind pin opens an issue; a release updates the feed |
| RC2 | **Servers and components:** the `release-check` conf (off), the check by hand, the job, `ReleaseStatus`, the readiness provider, the notification, the component sources with `source-url` and `release-feed`, the columns on System › Components, a manager's Instances | With the check on, a newer framework or component release is in "Needs attention" and notified once; with it off, the server makes no request |
| RC3 | **Apps:** the daily check, its switch and its description (Privacy), built as the release tag check (§2.3); left: the `security` mark from the notice feed, the age notice, the warning on web tabs when behind and the setting that turns them off, the client older than its server | An app behind a security release says so in the tray and on every web tab |

RC2 depends on nothing else. RC1 and RC3 were to be done before Autofill-Tools' web tabs (AT3) are in a release; for
0.1.0 the web tabs ship with links to the system browser by default and a warning by the setting that sends them to
tabs (D8), and the rest of RC1 and RC3 follows. RC1's
server Chromium watch before Assist-Presenter's external web (AP5).

## 4. Tests

- The version and tag comparison and the feed's reading, by table, in Rust.
- One framework spec for the job and the readiness provider against a feed and a git repository the test serves,
  with a component that fails checked beside one that does not, and the default checked: no request while the
  setting is off.
- The app's notices (behind a release, past the age, web tabs with the setting on) in the desktop app's own tests.
- The pipeline against recorded release indexes.

## 5. Decisions

D2, D3 and D7 are the user's of 2026-11-30, D8 and D9 of 2026-12-17; the rest are proposed.

| | Decision | Why |
|---|---|---|
| D1 | A check never installs: updating stays an administrator's or a user's act | |
| D2 | A server's release check is off by default, an option for those who want it | Private by default: a server asks nobody anything unasked |
| D3 | An app behind a security release warns on web tabs and does not turn them off; turning them off is a setting, off by default | The user decides |
| D4 | A component is checked through its git remote's refs and version tags; a release feed only adds the security mark and notes | One mechanism for every git host, no API and no token for a public repository |
| D5 | Results are readiness checks, shown in "Needs attention" and Health, with one notification per release | No new screen; the places administrators already read |
| D6 | The app also warns by its own build's age, with no request | A notice that needs no network and tells nobody |
| D7 | The desktop app's daily check is on by default, with the tray's switch, and the app and Privacy say exactly what it asks: the URLs, what a request carries, when, and what is done with the answer | It is a browser, so it should learn of a security release; those who check on such things can see and verify it |
| D8 | For 0.1.0, links from the desktop app open in the system browser by default; the setting that sends them to web tabs carries the warning that the tabs' Chromium can fall behind its security releases | The public internet goes to the user's own browser until the project watches Chromium (RC1) |
| D9 | The apps' daily check compares the app's version with the release repository's latest version tag, whether or not the release has a download of the app's kind | A build from source, or for a system with no download, learns of a release too |

## 6. Open points

1. **The numbers:** the days a release may follow a Chromium security release, and the age after which a build says
   it is old.
2. **Signing the notice feed,** and what a feed that stops changing means: a signature does not show that a newer
   release is being withheld, so a date in the feed and "not read for a week" may be the better checks.
3. **Where the feed is served** before moqui.org is on Dogfood, and the feed's format in full.
4. **Local clones:** whether a component directory that is a git clone is read through `moqui-git` or the `.git`
   files alone, and what "behind" can say without a fetch.
5. **A release that needs a newer framework** without a feed: whether the check reads the tag's `component.xml`.
6. **Managed instances:** whether the manager's Instances screen shows components too.
