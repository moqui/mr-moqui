# MR Moqui Release Notes

## Release 0.1.0 - Not Yet Released

MR Moqui 0.1.0 is the first release of the Moqui Framework rebuilt in Rust. The XML artifacts of Moqui Java
(entities, services, screens and forms, ECA rules and data files) run on a Rust runtime, with JavaScript for scripts
and templates and an embedded Postgres, in one binary that serves the web client, the terminal UI and the desktop and
Android apps. It is released with the MR series of components, each at 0.1.0: mr-mantle, mr-marble, mr-boss, mr-pass,
mr-home, mr-three and mr-l10n, and the mr-gpl-helper program. mr-home has the first of its apps, Today, Household,
Commons, Comms, Home Lab, Maps, Media and Chores; the rest of it is design. mr-three is built: [its release notes](https://github.com/moqui/mr-three/blob/master/ReleaseNotes.md)
say what to set up and what is off. No security review has read these two.

It is a framework, and applications to start from and change, for you to make your own
([Customizing](docs/dev/Customizing.md)). No institution stands behind it and nothing here is an assurance that it is fit or safe
for your use ([Read this first](README.md#read-this-first), [What we do not claim](SECURITY.md#what-we-do-not-claim)). The
builds of this release are development builds with no production signature; for a signed app, sign your own
([Signed-Builds](docs/Signed-Builds.md)).

What this release includes is recorded in these files, starting with the README's feature overview:

- [README.md](README.md): what MR Moqui is; [What is in the framework](README.md#what-is-in-the-framework), the
  feature overview with a link to each feature's guide; the [applications](README.md#applications); and what changed
  on purpose from Moqui Java ([Significant redesigns](README.md#significant-redesigns))
- [docs/README.md](docs/README.md): the index of the reference guides, one for each built feature
- [docs/dev/Moqui-Java-Migration.md](docs/dev/Moqui-Java-Migration.md): moving a Moqui Java deployment or component,
  with the component and repository renames
- [docs/Run-Deploy.md](docs/Run-Deploy.md) and [docs/Build-Test.md](docs/Build-Test.md): running and deploying it;
  building it, its packages and their features, and its tests
- [docs/security/proofs/README.md](docs/security/proofs/README.md): the project's own reading of the
  framework against OWASP ASVS 5.0, requirement by requirement, with tests you can run to check it
- [plans/README.md](plans/README.md): the index of the designs; [plans/archive/](plans/archive/) holds the design of
  each built feature
- [plans/Remaining-Work.md](plans/Remaining-Work.md), [plans/Testing-Needed.md](plans/Testing-Needed.md) and
  [plans/Future-Plans.md](plans/Future-Plans.md): what is not in this release, the testing still to do, and what
  comes after it
- [docs/Downloads.md](docs/Downloads.md#check-what-you-downloaded): what you can verify of a download, its checksum and
  the release key's signature over the checksums
- [SECURITY.md](SECURITY.md): reporting a vulnerability, from this release on privately to the Board
- [AUTHORS.md](AUTHORS.md) and [LICENSE.md](LICENSE.md): the contributors' signatures, and CC0 1.0 with a Grant of
  Patent License

### Security as shipped

What a deployer or a user meets first. The whole list for a deployment is the
[production checklist](docs/Run-Deploy.md#production-checklist).

Before an instance of an earlier build is started on this one:

- **Back up the git repositories on disk too.** New large files (Git LFS) of a repository of the kind `local` go to the disk from the
  first start on, into its directory under `runtime/git` or a directory of `git-server` `repository-roots`; no backup of the
  database holds them. Have these directories in your backup before the upgrade. The large files that are in the database move
  there each night, and leave the database from 14 days after their move on. A server that is taken back to the earlier build
  answers 404 for the new files ([Where large files are](docs/interfaces/Git-Hosting.md#where-large-files-are)).
- **Load the data that is new**, as nothing loads it by itself: the seed data, and the framework's own setup, `MoquiSetupData.xml`
  ([what to load, in which order](docs/Run-Deploy.md#upgrading)). Without the setup files sent in parts are refused to who is no
  administrator, unfinished ones are never removed, and large files stay in the database.
- **Look at your own screens' links** where a `parameter-map` has a value that may be null: the parameter is taken off the link then,
  where it had the page's own before ([What a link carries](docs/dev/JS-Screen-Scripts.md#widget-expressions)).

On by default:

- **Passwords.** A new password has 8 characters or more and is refused when it is common or breached, or has a name of the
  person, the server or the organization in it; no digit or symbol is asked for
  ([passwords and sign-in codes](docs/Run-Deploy.md#passwords-and-sign-in-codes)). A sent code is good for 10 minutes, in the
  sign-in that asked for it. A lost second factor is replaced by an administrator who verified the person, or for a store's
  customer after a wait ([Factor-Recovery](docs/security/Factor-Recovery.md)).
- **Account notices.** The owner of an account is told, in the application and by mail, of a lock, a right password with no code
  after it, a sign-in after failed attempts or from a new device, a new password, address, factor or key, and a password, key or
  printed codes that end soon. The mails need a From address on the email template `ACCOUNT_NOTICE`
  ([Account-Notices](docs/security/Account-Notices.md)).
- **Confirm it is you.** What gives access, takes a copy of much data, runs code or SQL (every terminal on the server too),
  changes a setting, the conf or what a job runs, or, with mr-mantle, moves money (payment runs, payroll, bank accounts) asks
  for a sign-in of the last five minutes. So does approving an agent's change of the conf or its use of a terminal. No API key counts as one;
  schedules are not asked ([Recent-Auth](docs/security/Recent-Auth.md)).
- **Browsers.** Over https they use https for every host below the server's, and pages run scripts of this server only: see
  "Response headers" in the checklist before you put the server under a name that has other sites below it.
- **Signing out** removes the drafts and unsent messages kept in the browser, and asks first when there are some. Chat keys stay,
  but on a shared device.
- **Files from outside** (Office files, workbooks, mail, archives, pictures) are each read by a process of its own, held to 1.5 GB,
  so a container needs that memory beside the server's; `resource-facade/parsers@apart` turns it off
  ([the process that reads a file](docs/security/Attack-Surface-Files.md#the-process-that-reads-a-file)).
- **An account from outside the organization** (a customer, a visitor, a project's client) has no drive of its own, in Files, over SFTP or
  over WebDAV, and no notes, whiteboards or call transcripts of its own, and keeps no page or file from the desktop's *Keep this page* or the phone's *Share to*: as shipped nothing limits what a
  drive holds (`resource-facade/uploads@personal-drive-max-bytes` sets a limit, for everybody). What is shared with it, it still opens and,
  where it may, changes, the whiteboards of its chats among it. A drive such an account owns already, personal or shared, and its notes
  are not deleted: it reads them and deletes from them, and nothing new comes in but from your own people ([Files](docs/security/Attack-Surface-Files.md#an-account-from-outside)). An account in no group at all counts as one
  from outside, so put your own people in a group.
- **What people say to the agents** is read by administrators: the group `ADMIN` has the permission `AgentAudit`, which opens other users'
  conversations and runs and the questions of people from outside. Each reading is logged, and a private conversation opens only for a
  reason that its user is told. To keep it from them, end that grant.
- **The embedded database** is used by a role that is no superuser
  ([the database's role](docs/Run-Deploy.md#the-databases-role)).
- **People in one place.** Where a component has places in which people see each other move ([rooms](docs/tools/Comms.md#rooms)),
  its own service says who may be there and who sees whom, and whether they are told each other's user ids, as in a call. One who is not shown is told of nobody either, an administrator who
  signed in as somebody is in no place, and where anyone was is kept nowhere. `rooms="false"` on the `/notws` endpoint turns it off.
- **Voices in one place.** Where the component gives a part of a place a sound and call media runs, the people in it can talk to each other
  ([voices in a place](docs/tools/Comms.md#voices-in-a-place)). Each turns on listening and the microphone for themselves, only who is shown hears or
  is heard, and nothing of it is recorded, logged or kept. There are none on a cluster with another live member. `room-voices="false"` on the `/notws`
  endpoint turns them off; `room-voice-people` (50 in one space) and `room-voice-lines` (100 on the server) bound them. A block in the chat now holds at once where the
  two meet in a place.
- **A room's meeting.** An app can have people meet in a chat room's call by walking in: it rings nobody, nobody misses it, and
  it keeps no transcript by itself, even in a room that keeps them, until a host asks
  ([A room's meeting](docs/interfaces/WebRTC.md#a-rooms-meeting)). A call link of the room leads into the call it has. In every call one who joins later sees who is muted and whose
  hand is up, in the order they went up.
- **Requests.** Each address takes only the HTTP method it is made for, a form's action only a POST; another is answered 405. A
  password in an address's query signs nobody in. A transition that reads the path names after its own says so
  (`allow-extra-path`), or a request with such names is answered 404. Every login key says what it opens, and one that says nothing opens nothing.

- **Outside address search in Maps** asks for the permission `MAPS_OUTSIDE_SEARCH`, which administrators have and mr-boss gives to its
  users. Another user of Maps finds places and postal codes of this server and its own index of addresses; for more, grant it to their
  group ([Address and place search](docs/tools/Maps.md#address-and-place-search)).
- **The build** takes Rust crates only from the sources `deny.toml` names, and the Chromium an instance downloads for its PDFs
  and browser tests is a pinned one, checked by its sum (`./moq chromium-download`; `--stable` takes the newest).

Off until you set it: folders of the server's own disks as drives ([`disk-root`](docs/Run-Deploy.md#folders-of-the-server)), a [malware scanner](docs/Run-Deploy.md#malware-scan), a second factor for everyone, the most hours a
session lasts ([session limits](docs/Run-Deploy.md#session-limits)), limits on each client, a list of the hosts the server may
call, limits on a user's files, a model's answers to
[questions of people from outside](docs/ai/Outside-Answers.md), how long old mail, voicemail and files are kept, whether a sign-in code may come by
mail or phone, masked mail addresses and phone numbers in the logs, and MCP clients that must hold a key. A field of your own forms
that takes such as a tax number is marked `isRestricted`, and its answers are kept encrypted ([forms](docs/ui/Db-Forms.md)). The [certifier's guide](docs/security/proofs/Certifier-Guide.md#the-settings-a-deployment-makes)
names the setting for each requirement of OWASP ASVS that one decides.

From a Moqui Java database, encrypted fields are read only while `entity-facade@crypt-read-java` is on, for the migration, and
login keys are made again ([Moqui-Java-Migration](docs/dev/Moqui-Java-Migration.md)).

MR Moqui is a volunteer open source project. The times in [SECURITY.md](SECURITY.md) for reports and updates are goals, not
commitments.

### Earlier Releases

MR Moqui continues Moqui Java, [moqui-framework](https://github.com/moqui/moqui-framework) and
[moqui-runtime](https://github.com/moqui/moqui-runtime), whose releases to 4.0 are in moqui-framework's
[ReleaseNotes.md](https://github.com/moqui/moqui-framework/blob/master/ReleaseNotes.md).
