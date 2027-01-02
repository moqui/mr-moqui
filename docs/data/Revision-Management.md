# Revision management

Two kinds of storage keep versions of a file behind the same resource API: `dbresource://` files, whose past versions
are `DbResourceFileHistory` rows, and `git://` files, whose versions are commits. Both answer the version methods of
`ResourceReference`, a line diff between any two versions, and `location#versionName` reads. The wiki services
(`org.moqui.resource.WikiServices`) use only that API, so a wiki space works on either storage.

## The version API

From a script, on `ec.resource.getLocationReference(location)`:

| Method | Answer |
|---|---|
| `supportsVersion()` | True for a `dbresource://` or `git://` file |
| `getVersionHistory()` | Every version, newest first: `{versionName, previousVersionName, versionDate, userId, note}` with Java's `getVersionName()` and the other getters (`getNote()`), `getText()`, `getPreviousVersion()`, `getNextVersions()` and `getMap()` |
| `getCurrentVersion()`, `getRootVersion()`, `getVersion(name)`, `getNextVersions(name)` | As in Java |
| `getText(versionName)` | The text of that version, or null |
| `getVersionDiff(lhs, rhs)` | The line diff from version `lhs` to `rhs` (an empty name is the current text): `{fromName, toName, unifiedDiff, html, stats: {insertions, deletions, hunks}, hunks}`. A version that is not there throws, and so does one over 2 MB |

`ec.resource.textDiff(oldText, newText, fromName, toName)` returns the same diff shape for two texts that are kept
outside resource versioning, such as forum post revisions. The names default to `old` and `new`.

A version's `note` is what was written with it (below, "Version notes").

`ec.resource.getLocationText("dbresource://wiki/page.md#02")`, and a `render-mode` `text location` with a `#version`
suffix, read that version, as Java's `getLocationText` does. A suffix on storage that keeps no versions is ignored.

`html` is a `<table class="moqui-diff">`: old and new line numbers, a sign column, the changed words of a changed line
in `<del>` and `<ins>`, and every text escaped (with `{` written as `&#123;`, so a qvt screen's Vue compile reads no
interpolation in it). The `moqui-diff` rules in the webroot CSS style it in light and dark. Put it in a screen with
`<render-mode><text type="html,qvt"><![CDATA[${diff.html}]]></text></render-mode>`; the gallery's Editor screen
(`runtime/components/dev/example/screen/Gallery/Editor.xml`) and mr-marble's `WikiCompare` do. The diff is
Patience over lines, with three lines of context ([`similar`](https://crates.io/crates/similar)); Rust code calls
`ResourceFacade::version_diff` or `crate::resource::textdiff`.

## `dbresource://` history

Each write of a file that already exists moves the text it replaces into that version's `DbResourceFileHistory` row
and adds the next version (`01`, `02`, ...), as in Java. What the replaced row holds:

- **A reverse delta** (`isDiff="Y"`): a unified diff from the next version's text back to this one (`--- 03` /
  `+++ 02`). `DbResourceFile` always holds the newest text whole.
- **The whole bytes** (`isDiff="N"`) when the file's MIME type is binary, either text is not UTF-8, the version
  number is a multiple of 20, or the delta would be more than half the size of the text it replaces.

Reading a delta version starts from the nearest whole text after it (the file, or a whole past row) and applies the
deltas down to it, so a read applies at most 19 of them. A delta that does not apply exactly (no fuzz) is logged with
the location and version, and that version reads as not there; the other versions still read.

Java writes every history row whole and reads an `isDiff="Y"` row as null, so a Java server sharing the database sees
the delta versions as missing (the current text is unaffected). Rows loaded from data files with `isDiff="N"` read as
before.

A file over `resource-facade` `dbresource-blob-threshold` bytes (64 KiB) is a content blob (`moqui.resource.ContentBlob`, by its
SHA-256, in 1 MiB `ContentBlobChunk` rows; [Git-Hosting](../interfaces/Git-Hosting.md#content-blobs)) named by `DbResourceFile.blobId`,
with `fileData` empty: the same bytes in two files are stored once, a response streams it (with `Range`), and a past
version keeps its blob rather than a copy, so a response for `location#versionName` reads only the range it is asked
for too. `fileSize` gives its size without reading it. `migrate#DbResourceBlobs`
(`org.moqui.resource.ResourceServices`) moves the files written before content blobs. Java reads such a file as empty.

### Trash

The tree keeps no history of its own, so a delete a user asks for moves the file or folder, with the history of
everything under it, into a trash rather than deleting its rows (`org.moqui.resource.TrashServices.trash#Location`,
logic in `Trash.js`). Under a drive's `dbresource` root it goes to that drive's `.trash/<trashId>/<name>`, as Files'
own delete does, and Files lists and restores it ([Drives](#drives)). Elsewhere it goes to
`dbresource://.trash/<trashId>/<name>`, listed under System, Resources, Trash: Restore moves it back with its versions
(refused while something else is at its location), Delete forever and Empty trash take it for good. Each item is a
`moqui.resource.ResourceTrash` row (no `driveId` for the root trash, `path` its whole location). The
`purge_ResourceTrash_daily` job (`purge#Trash`) deletes what has been in any trash, the root's or a drive's, longer than
`resource-facade` `trash-days` (30; 0 keeps it until emptied). A `disk://` location under a drive goes to that drive's
`.trash` in the same way; while its storage, or the drive's `.trash` folder, is not there its row stays and nothing is purged. A location of other storage is deleted (a `git://` one in a commit, which the history keeps).

The deletes users make go there: a wiki page and its files (`WikiServices.delete#WikiPage`, `delete#WikiPageAttachment`;
the page's records do not come back with a restore), a record's file (mr-boss `remove#RecordFile`, into the records
drive's trash), elFinder's `rm`, and SFTP's remove of a file under a `dbresource://` `sftp-root`. A delete through
`ResourceReference.delete()` or a change set stays a delete: internal cleanup, retention and expiry (chat, voicemail,
agent files, temporary files) take the content for good, as they mean to.

In Commons, open Files → Trash → Records. Removing an attachment from its record panel saves its original
content row in the trash entry. Restore puts the file, its versions and that
row back on the original record. The user must still have permission to change that attachment. A retained file from
before attachment snapshots is marked **File only** for a user with edit access to its original drive path. Restore
puts its bytes and versions back at that path. Download the restored file from that path and use **Upload** on the original record
to attach a new copy with the appropriate classification. The old trash entry has no saved content row with the former attachment key, classification and author.

These rows, the content blobs and the objects of `db` git repositories are the `content` entity group, in a database
of their own ([Run-Deploy](../Run-Deploy.md#content-database)). Only the resource implementations use them, so read and
write files through `ec.resource` (`ResourceFacade` in Rust), never by finding these entities.

## `git://` locations

`git://<repositoryId>/<path>` is the file at `path` on the branch of a git repository. `git://<repositoryId>/` is the
top directory. A write is a commit made at once on the branch, by the current user (`UserAccount.userFullName` and
`emailAddress`), with a `Moqui-User-Id:` trailer the history reads back as `userId`. A move is one commit; a delete of
a directory that still has files is refused, as for the other schemes. Git keeps no empty directories, so a new
directory gets an empty `.gitkeep`, and a directory goes away with its last file. Files written together are one
commit (a [change set](#change-sets); `ResourceFacade::write_many` makes one of each repository, as `convert#Image`
writes an image and its sizes). A large write (an upload) is stored as it is read, never all in memory. A file the
`.gitattributes` keep in Git LFS is committed as its pointer, and its reads, size and versions are its content's
([Git-Hosting](../interfaces/Git-Hosting.md#large-files-git-lfs)). An archived repository (`archive#GitRepository`) refuses writes. A
write to a branch that has branch rules passes (the user had the update right where the write was reached) and is
logged ([Git-Hosting](../interfaces/Git-Hosting.md#branch-rules)).

A file's versions are the commits on the branch's first-parent line whose copy of the file differs from their parent's;
a commit that deletes the file is not one. The history follows a move: a commit that adds the file with the blob another
path of the same commit removed (an exact rename, as a move keeps the blob id) is a version, and the versions before it
are those of the old path. Version names are full commit ids; a unique prefix of 7 or more digits also works. The
versions come from the branch's path index (below), not a walk from the head on each call.

### The path index

Each branch has a path index (`crates/moqui-git/src/index.rs`): every commit of its first-parent line with
the files it changed against its first parent, and for each path (a file, or a directory with anything under it) the
last commit that changed it. It is built on first use, extended in place when the head moves forward (a commit, a push
to a `local` repository, a fetch), and built again when the branch was replaced (the old head is not on the new line).
At most 32 branches and about 256 MB are kept, the least used dropped first; a branch longer than 200,000 commits is
indexed back that far. It serves:

- `stat` and the last change of a path: a file's date and user are its own last commit's, not the head's.
- The version history, a version's text (read at the path the file had then), `#version` reads and prefixes.
- The log of the commits under a path, with the paths each changed there (`getChangeLog`).
- The last commit of each entry of a directory in `get#GitTree`, for any branch (each branch its own index) or for a
  tag or commit (an index of that commit's line).

### Repositories

Each repository is a `moqui.resource.GitRepository` row, edited under System, Resources, Git Repositories:

| Field | |
|---|---|
| `repositoryId` | The first segment of the location |
| `repositoryKind` | `db`, `local`, or `remote` (below) |
| `branch` | The branch read and written; `main` when empty, and for `remote` the remote's default branch, from its first fetch |
| `localPath` | The bare repository of a `local` or `remote` kind: a name under `runtime/git`, or an absolute path under a root `git-server@repository-roots` lists; `runtime/git/<repositoryId>` when empty. Set by a holder of `GIT_REPOSITORY_ADMIN` |
| `remoteUrl` | Fetched from by `remote`; the default source of `import#GitRepository` |
| `username`, `accessToken` | HTTPS credentials for a fetch; the token is an encrypted field, and the screen leaves it unchanged when its field is empty. A fetch from another server, or as another user, needs the token given again: the stored one is cleared (a repository renamed or moved on its server keeps it) |
| `fetchIntervalMinutes` | For `remote`: how often the fetch job fetches it; never when empty |
| `fetchDepth`, `fetchRefPattern` | For `remote`: the last commits kept of each branch and tag ([Mirrors with a depth](../interfaces/Git-Hosting.md#mirrors-with-a-depth)), and which of them are fetched (`main, refs/tags/v*`, `HEAD` for the default branch); all when empty |
| `mirrorSetId` | The [mirror set](../interfaces/Git-Hosting.md#mirror-sets) that made it; empty for one a person made |
| `lastFetchDate`, `lastFetchError`, `headCommitId` | Written by fetches and commits, on the repository's state (`GitRepositoryState`, with `lastUpdateDate`, `objectCount`, `storedBytes`, `lastGcDate`, `lastGcResult`), not its row; `GitRepositoryAndState` reads both |

- **`db`**: objects and refs are `GitObject` and `GitRef` rows, an object kept as a pack keeps it: the zlib stream of
  its content, or of git delta instructions against another object, and an object over 8 MiB as a content blob
  ([Git-Hosting](../interfaces/Git-Hosting.md#storage-of-db-repositories): about the size of git's own pack after
  `gc#GitRepositories`). The database backup holds the repository. Objects are byte for byte git's, so an export has
  the same commit ids. Two servers writing the same branch are kept consistent by the ref update, which locks the
  `GitRef` row and compares before it writes.
- **`local`**: a bare repository on disk, created on first use (or by `init#GitRepository`). Clone and push it at
  `/git/<repositoryId>.git` or over SSH ([Git-Hosting](../interfaces/Git-Hosting.md)); a push to its branch is seen on the next
  read.
- **`remote`**: a read-only mirror of `remoteUrl`, under `localPath`. Writes are refused. `fetch#GitRepository`
  replaces the mirror's branch with the remote's; the first fetch creates the mirror. A fetch is refused in sim mode.
  A drive or wiki space made as a mirror is fetched as soon as it is committed, before the call's transition answers; a
  fetch that fails is a warning beside it, and the fetch job tries again.

### Services

`org.moqui.git.GitServices` (`runtime/components/base/framework/service/org/moqui/git/GitServices.xml`). A failure is
an error in the message facade, as for any service.

| Service | |
|---|---|
| `fetch#GitRepository(repositoryId)` | Fetch a `remote` repository now. Needs the delete right on it, or authorization disabled. A fetch from another server, an import's too, ends with an error after `git-server` `remote-fetch-max-seconds` (7200) or once its pack passes `remote-fetch-max-bytes` (8 GiB); 0 is no limit. It has no transaction, as the network and a malware scan take their time, but for the one that records its outcome; a second fetch while one runs is refused at once |
| `fetch#AllGitRepositories` | Fetch each `remote` repository whose `fetchIntervalMinutes` has passed, then those of the mirror sets at each set's pace; a failure is recorded on that row and logged, the repository is tried again after 15 minutes and then after twice as long each time, and the others are still fetched. The `fetch_AllGitRepositories_frequent` ServiceJob runs it every 5 minutes |
| `init#GitRepository(repositoryId, contentRepository)` | Create a `local` bare repository; fetch a `remote` one; nothing for `db`. With `contentRepository`, `setup#GitLfs` too, with its update right |
| `setup#GitLfs(repositoryId, patterns)` | Keep files matching `patterns` (images, video, audio, PDFs and archives when empty) in Git LFS: a commit of `.gitattributes`. A `git://` write of such a file stores it as an LFS object (in the database, or in the directory of a repository on disk) behind a pointer, and reads give the content ([Git-Hosting](../interfaces/Git-Hosting.md#large-files-git-lfs)) |
| `gc#GitRepositories(repositoryId, dryRun)`, `fsck#GitRepository(repositoryId)` | Collect and repack `db` repositories; check every object ([Git-Hosting](../interfaces/Git-Hosting.md#storage-of-db-repositories)) |
| `export#GitRepository(repositoryId, targetPath)` | Write a `db` repository as a bare repository on disk, with its branch and `HEAD`. Needs the delete right on it, or authorization disabled; with authorization on, `targetPath` is a relative path under `runtime/git-export` |
| `import#GitRepository(repositoryId, source)` | Copy a branch with its history into a `db` repository, replacing its branch. `source` is `git://otherRepositoryId`, a repository directory (bare or not), or a URL; the row's `remoteUrl` when empty. An http(s) address must be public unless `git-server@webhook-private-network`. A call with authorization disabled takes only an https URL, unless it sets `trustedSource`. Called with no transaction in place, it has none for the network and the malware scan, and writes what they brought in one of its own; in a transaction of its caller's all of it has that one's time |

### Wiki spaces on git

Create a space with its own repository, `create#WikiSpace(wikiSpaceId: "DOCS", repositoryKind: "db")` (or `local` on
disk; `remote` with a `remoteUrl` is a read-only mirror, for administrators), which makes the `GitRepository`
`WIKI_DOCS` and roots the space at `git://WIKI_DOCS/DOCS.md`; or put it under an existing repository,
`create#WikiSpace(wikiSpaceId: "DOCS", rootPageDirectory: "git://docs")`, or point an existing
`WikiSpace.rootPageLocation` at `git://<repositoryId>/<SPACE>.md`. Each page save is then a commit (its `versionNote`
the message), and the page history, compare, publish and `#version` views work on commits. A space may also live in a
subdirectory of a code repository, beside the code: `create#WikiSpace(wikiSpaceId: "DOCS", rootPageDirectory:
"git://<repositoryId>/docs")` roots it at `docs/DOCS.md` with its pages under `docs/DOCS/`, each save a commit on the
default branch that leaves the other files as they are. Such commits are `git://` writes, so a branch rule on that
branch does not refuse them (they are logged; Git-Hosting, Branch rules); the space's own rights decide who edits it.
A page's directory is listed with its page, so a child page goes under a parent page that exists. The gallery's Editor
screen makes such a space (`EXGIT`, in the `db` repository `example-wiki`) with its "Create the git space" action. The
wiki services are below, "Wiki pages".

### Limits

- **Hosting.** Clone, fetch and push of these repositories over HTTPS and SSH, and the gitECA rules a push runs, are in
  [Git-Hosting](../interfaces/Git-Hosting.md). There is still no push *from* a repository to another server: publish a `db`
  repository with `export#GitRepository` and the git command line.
- **Transports.** HTTPS is built in (reqwest on rustls). A `file://` or local-path URL in a fetch runs the system
  `git-upload-pack`, and an `ssh://` URL the system `ssh`; import from a local repository directory or another
  `git://` repository needs neither, as it copies objects directly.
- **Mirrors** fetch every branch and tag, or those `fetchRefPattern` names, and drop the refs the remote dropped; `git://` locations read the row's branch.
- SHA-1 repositories only. No submodules or signed commits. Git LFS objects are fetched by git-lfs clients from this
  server; a `remote` mirror does not fetch the LFS objects of the repository it mirrors.
- The `git` cargo feature of `moqui-core` (on by default, off in the browser build) links gitoxide. Without it the
  `git` scheme is not installed.

## Folders of the server

`disk://<root>/<path>` is a file in a folder of the server, for files that are too many or too large to keep in the
database, or that other programs put there: a film collection, a photo archive on a NAS share. The conf names each folder,
or a drive is made on a directory by its path, and none ships ([Run-Deploy](../Run-Deploy.md#folders-of-the-server)):

```xml
<resource-facade><disk-root name="video" path="/srv/video" read-only="false"/></resource-facade>
```

- **A directory for one drive.** An administrator can also give a path for a single drive, with no conf: `create#Drive` with
  `storage` `disk` and `directory`, and `readOnly` for one whose files are never changed (Commons › Files › Drives, **Add a
  directory**). It needs `DATABASE_ADMIN`, asked before the disk is looked at. Any directory that the server's process reaches
  will do, but the runtime's own places (its conf, database, logs and the like) and a directory with the runtime in it; what it
  cannot reach, outside a sandbox too, is refused with the system's reason. The path is kept in a `ResourceDiskRoot` row, and
  the drive's location is `disk://dir_<driveId>`. Every server of a cluster looks for it at the same path; a `disk-root` of that
  name in the conf comes first. `getDiskRoots()` does not list it.
- **The name, never the path.** Locations, rows and messages have the root's name, so each server may have the folder
  elsewhere. `read-only` is true unless it is set to `false`; every change is then refused: "This storage is read only:
  video".
- **What is there.** Files and folders beneath the root. A symbolic link is not followed at any step, also one that takes a
  folder's place meanwhile (each step opens its name in the folder it holds open). Links, sockets and devices, names that
  start with a dot, and names that are not UTF-8 are not listed and answer as nothing there; a write to such a name is
  refused. The exception is `.trash`, which is not listed but can be opened, for a drive's trash.
- **No versions.** `supportsVersion()` is false; a change takes the place of the file. A write goes to a hidden file beside it
  (`.moqui-write-...`), is flushed, and is renamed into place, so one that fails leaves the old file. A crash in the middle can
  leave the hidden file; the next write in that folder a day later takes it away. The new file keeps the permissions of the
  one it replaces, and belongs to the server's user. A change set is applied one change after another and is not undone with the transaction.
- **Its content address** is the size, the modification time and a mark, as fine as the file system keeps them: `kind` `file-time`,
  `tag` `disk-<bytes>-<nanoseconds>-<mark>`. The mark is the time the file's status changed, on Windows its number on the volume, so
  files of one size and time that swap names have other tags. A rename, new rights, another owner or a hard link (some backups make
  them) change the tag of the same content too: who keeps a tag compares the content then. FAT, and FUSE and SMB on Linux, have
  no mark to rely on, and a tag without one (`disk-<bytes>-<nanoseconds>`) says so. An open file is checked against its size and time at each window read, so a file that changes while it is sent
  ends the response, and `ec.web.sendPinnedResourceResponse` answers 409 for a changed one, of the same size too. A
  program that writes other content of the same size and puts the old time back is not noticed.
- **Not available here.** A root this server's conf does not have, or whose folder is not there (a disk that is not mounted),
  is an error on every use, "This storage is not available here: video" (`ErrorKind::Unavailable` in Rust), never "no such
  file". An empty folder at the mount point looks like an empty storage, so whoever removes records by what is
  missing checks for that too.

| From a script | |
|---|---|
| `ec.resource.getStorageStatus(location)` | `{available, readOnly, message}` of the storage behind a location, not of its file; `message` is for the user, null when it is available. Other storage is always available |
| `ec.resource.getUnlisted(location, most)` | What a listing of a folder leaves out, `[{name, reason}]`, at most `most` (100): hidden names, links, special files, names that are not UTF-8. Empty on other storage |
| `ec.resource.isStorageReadOnly(location)` | Its `readOnly`, from its conf or row alone: it does not wait on a disk that does not answer |
| `ec.resource.getDiskRoots()` | The conf's roots, `[{name, location, readOnly, available, totalBytes, availableBytes}]`, by name, with no path; the bytes are of the disk, null where the folder is away |
| `ec.resource.isDiskWithin(location, folder)` | Whether a `disk://` location is that folder of the server, or in it, by where the two are on the disk |

The code is `crates/moqui-core/src/resource/disk`. `file://` locations are as they were.

## Version notes

A note is written with a version and read back as the version's `note`: on `git://` it is the commit message (without
its `Moqui-User-Id` trailer; a write with no note is `Create <path>` or `Update <path>`), on `dbresource://` it is
`DbResourceFile.versionNote`, kept on the version's `DbResourceFileHistory` row so it stays with the version when a
later write replaces it. Other storage writes the bytes and drops the note. A version is never relabeled: a commit
cannot be.

| From a script | |
|---|---|
| `ref.putText(text, note)`, `ref.putBytes(bytes, note)`, `ref.putStream(stream, note)` | A write with a note; without one they are as before |
| `ec.resource.putContent(location, content, note)` | The same for text, a `Uint8Array`, an uploaded file or a stream |
| `ec.resource.restoreVersion(location, versionName, note)` | That version written back as the newest (on `git://` one commit that puts the entry of that commit back, so a directory deleted later comes back whole); the new version's name |
| `ec.resource.getVersionBytes(location, versionName)` | A version's bytes as a `Uint8Array`, or null |
| `ec.resource.getLocationReference("location#versionName")` | The file's reference, whose `openStream()`, `getInputStream()` and `getText()` read that version (null when it is not there) |
| `stream.read(offset, max)` | Of a stream from `openStream()` or `getInputStream()`: up to `max` bytes (at most 8 MiB) from `offset` as a `Uint8Array`, fewer only at the end; only that window is read, so a byte range of a large file reads no more |
| `ec.web.sendResourceResponse("location#versionName", inline, fileName)` | That version as the response (404 when it is not there) |

In Rust: `ResourceFacade::write_bytes_noted`, `restore_version`, and `ResourceProvider::write_bytes_noted` (a provider
that keeps no notes need not implement it).

## Change sets

A change set is several writes, deletes, moves and new directories under one root with one message:

```js
const result = ec.resource.makeChangeSet('git://docs/')
        .write('specs/a.md', 'text')              // text, a Uint8Array, an uploaded file or a stream
        .write('img/logo.png', uploadedFile)
        .delete('old')                            // a directory takes everything under it
        .move('draft.md', 'specs/final.md')       // the target must not exist
        .mkdir('empty')
        .commit('Reorganize the specs')           // {versionName, applied: [paths], failures: [{path, error}]}
```

An uploaded file or a stream is written as it is read, never whole in memory. With `{isNew: true}` as the third argument
a write onto a file that is there fails on `disk://`, which keeps no versions.

`.author(userId, date)` before `commit` writes the versions as that user at that date (a timestamp or milliseconds), for
a version copied from other storage with its history: on `git://` the commit's author (name, email, date) and its
`Moqui-User-Id`, with the current user, now, as committer; on `dbresource://` the history row's `userId` and
`versionDate`. A git version's date is its author date, as `git log` shows it. In Rust,
`crate::context::with_version_author` around the writes.

On a `git://` root it is one commit, each change applied to the tree the changes before it made, with the message (or a
summary of the changes). Elsewhere each change applies in order: on `dbresource://` in the caller's transaction, with the
message as each written file's version note. A path is relative to the root; one that is empty or has a `.` or `..`
segment is refused. A change that fails (a move of nothing, a write onto a directory) is in `failures` and the others
still apply. A lone delete of a directory that still has files is still refused; in a change set it takes them.
`ResourceFacade::apply_change_set` and `ResourceProvider::apply_changes` are the Rust side.

## Last changes

| From a script | |
|---|---|
| `ec.resource.getLastChange(location)` | `{isFile, size, versionName, date, userId, note}` of a file or directory, null when nothing is there: on `git://` from the path index (a directory: its last commit under it), on `dbresource://` a file's current version |
| `ec.resource.getChildChanges(location)` | The same for each entry of a directory, with `name`, in name order (on `dbresource://` four queries for the whole folder) |
| `ec.resource.getChangeLog(location, limit)` | The versions under a location, newest first: on `git://` each commit under the path with the `paths` it changed; on `dbresource://` a file's versions, or a directory's files' versions merged by date |
| `ec.resource.getTreeSize(location, maxMillis)` | The bytes of every file under a location, for a quota: an error past a million files and directories (on `git://` a directory that is there under many paths is read once and counts at each). With `maxMillis` null when they were not counted in that time, for a page that shows the size |
| `ec.resource.getContentAddress(location)` | What the storage names a file's content by (`location#versionName`: that version's): `{kind, id, size, tag}`, an LFS object's oid, a git object's id, a content blob's or a small `dbresource://` file's SHA-256, a `disk://` file's size and times, and the strong `tag` the content is sent with; what a reader records to pin a revision (`ec.web.sendPinnedResourceResponse`) |
| `ec.resource.contentTypeOf(filename)` | The content type of a file name |

`ResourceRef::size()` of a `dbresource://` file is its `DbResourceFile.fileSize`, written with each write; a row written
before the field existed is sized from its data until its next write or `migrate#DbResourceBlobs`.

## Walking a tree

`ec.resource.walkChanges(location, {after, limit, sinceVersion})` gives the files under a location a page at a time, for what
goes through a whole library (a scan, an index) however many files it has. It works on `dbresource://`, `git://` and `disk://`;
other storage is refused. `ResourceFacade::walk_changes` is the Rust side, `crates/moqui-core/src/resource/walk.rs` the order.

```js
let after = null
do {
    const page = ec.resource.walkChanges("disk://video/films", {after, limit: 1000})
    for (const file of page.fileList) see(file)   // {path, size, date, versionName, tag, isDeleted}
    after = page.after
} while (after != null)
```

- **Order.** The files of a folder by name, then its folders by name, each with everything under it before the next. Names are
  compared by their UTF-8 bytes, so `Z.txt` is before `a.txt`, and `b.txt` before `a/1.txt`.
- **Cursor.** `after` is a place in that order, not a count: `a/b/c.jpg` goes on after that file, `a/b/` with that folder. On
  `git://` the commit is before it (`<commit>:a/b/c.jpg`), and every page is of that commit. On `disk://` a mark of the folder
  is (its file system and number, and the root's): when another folder is at the location, because its disk was mounted or
  taken away or the folder was made anew, the call throws "not available here", and the walk is begun again. That can also
  follow a restart of the server that mounts the disk. A cursor of `dbresource://` and `git://` can be kept and used later, by
  another server too.
- **What a finished walk says.** Every file that was at its path all the time from the first page to the last was given, or is
  under a path of a `problemList`. **It does not say that a file it did not give is gone.** Elsewhere than on git the tree
  may change meanwhile: a file or a folder moved from after the place to before it is given by neither path, a new file before
  the place is missed, and one moved the other way is given twice. So before a file is taken for gone: the walk ended with a null
  `after`; no path of any page's `problemList` is the file's or a folder above it; `getLastChange` of its location, asked
  then, is null and does not throw; and, on `disk://`, after those questions the storage is still the one that was walked (ask
  for a file that the walk did give: a disk that went away may leave an empty folder, where everything is null).
- **The end** is a page whose `after` is null, and no other. A page has at most `limit` files (500, at most 5000), and ends after
  about five seconds too, so it may be short or empty and still have an `after`.
- **A file** has its `path` from the location, `size`, `date` (milliseconds of its last change), `versionName`, and `tag`, which is
  the tag of `getContentAddress`: another tag is another content. On `disk://` there is no `versionName`; on `git://` it and the
  date are of the last commit that changed the file, null while the path index of a long history is still being made.
- **Left out** are names that start with a dot, links and submodules. A folder that cannot be read, and a name no location can
  say (one with `#`, or not UTF-8), are in `problemList` as `{path, isFolder, reason}` (at most 100 names of a folder), and so is a
  folder that was listed, or that the cursor names, and is no longer there when it is read: **what is in there is not deleted,
  only not seen.** When the storage is not available, or the location itself is gone, the call throws. A disk mounted
  in a folder below the location, and taken away before that folder is read, looks like an empty folder: give it a
  `disk-root` of its own.
- **`sinceVersion`** on `git://` is the `versionName` of an earlier walk: the pages then have only the files that differ between that
  commit and the head, in the same order, one that is gone with `isDeleted` true, and `isWholeTree` is false. A file changed and
  changed back is not among them. `wholeTreeNeeded` true (and no files) says that this cannot be told, as the commit is unknown or
  no ancestor of the head (the branch was replaced) or too much differs, or that the commit of the cursor is gone: begin again
  without `after` and `sinceVersion`. Other storage gives the whole tree whatever is asked, so go by `isWholeTree`.
- **Cost.** The names of a folder are read again for each page of it (of 100,000 files at a `limit` of 1000, 100 times), and only
  one page's are held, so a scan asks for large pages. A small `dbresource://` file is read for its `tag`.

## Drives

Files run on drives (`moqui.resource.ResourceDrive` and the entities beside it in `ResourceEntities.xml`), served by
`org.moqui.resource.FileServices` (`runtime/components/base/framework/service/org/moqui/resource/FileServices.xml`). A drive is a
root location with an owner, members and a quota:

| Kind | Root | Versions |
|---|---|---|
| Personal (`RdkPersonal`, made on first use by `ensure#PersonalDrive`, and [never for an account from outside](../security/Attack-Surface-Files.md#an-account-from-outside)) and folder drives (`RdkShared`, storage `folder`) | `dbresource://drive/personal/<userId>`, `dbresource://drive/shared/<driveId>`; the `resource-facade@drive-root` setting moves `dbresource://drive` (a setting, not a user preference) | Each file's own, as history rows |
| Version-controlled (storage `gitDb` or `gitLocal`) | `git://DRIVE_<driveId>/`, a `GitRepository` of kind `db` or `local` made with the drive | Commits |
| On a folder of the server (`RdkShared`, storage `disk`, admins only) | `disk://<root>/<folder>`, given as `rootLocation`, or `disk://dir_<driveId>` for a `directory` given by its path ([Folders of the server](#folders-of-the-server)) | None |
| Mirror (`RdkMirror`, storage `mirror`, admins only) | `git://DRIVE_<driveId>/` over a `remote` repository, fetched by `fetch_AllGitRepositories_frequent` | Commits; read only |
| Records (`RdkRecords`, set up by an application) | Its record attachment tree, for example `dbresource://mantle/content` | As stored |

A page sends files to a drive in parts, up to 50 GB each ([Uploads in parts](Uploads.md)).

**Access.** These are `moqui.*` entities, which entity filters never apply to, so the services check every call: a user
reaches a drive they own or are a current `ResourceDriveMember` of (a user or a user group) with `RdpView`, `RdpEdit` or
`RdpManage`; a `ResourceShare` to the user, one of their groups or their party grants its permission on its path and
below (`RspView`, `RspEdit`, or `RspUpload`: files may only be added). A share gives this while the one who made it still
has the edit right on its path themselves, as a member or by a share that works, and a share an application made with no
maker always does; nobody shares with themselves. A share with a group or a party is accepted or declined by each member
for themselves (`ResourceShareDecline`), and the others have it as before. `get#Shares` tells a share's maker and the drive's
managers the `state` of each share and link: it works, its item is in the trash, or its maker may no longer edit the item (of a
link: no longer manages the drive), so a manager shares again or ends it. The shares and links of an item in the trash give
nothing, also when something new is at its path: a restore brings them back, and a delete for good ends them
(`resource/Shares.js`). A write over a file keeps them: an upload is a new version of it, and a WebDAV move or copy over it,
as a program that saves by a temporary file makes, leaves them with the path (`keep#ReplacedShares`). A file removed under the
drive's services, by a git push to the drive's repository or in the file manager on storage other than the database, does not go
to the trash: its shares stay and give nothing until a file is at the path again, so end those meant for that file alone. A mirror, an archived drive and one on a `disk-root` or directory that is read only are read only. What
the user cannot reach is "not found". `get#DriveAccess` answers the level, and every service asks it, so a records drive's
rule (below) holds for every caller.

**Services.** Drives: `create#Drive`, `update#Drive`, `archive#Drive`, `add#DriveMember`, `remove#DriveMember`,
`get#DriveMembers`, `get#UserDrives` (the bytes used only with `includeUsage`, and a records drive's only with
`includeRecordsUsage` too, as sizing reads every file under a drive; null for the drives not sized in the three seconds the
list may take), `get#DriveUsage` (the bytes of one drive or a list, for a quota bar shown when it is needed, null when not
known within ten seconds; a records drive's for its managers), `export#Drive` (a `db` repository as a bare
repository on disk, a folder drive as a zip), `find#OwnedDrives` and `transfer#DriveOwner` (a shared drive's owner changed
by its owner, or with `DRIVE_OWNER_CHANGE` when the owner leaves; the new owner an enabled internal account). Files: `list#Folder` (size, modified and modified by from the last change,
version and note, shared, favorite, tags, content and file type; a video or audio file's duration and size once a probe
of its version is kept, never a media job while listing), `get#ResourceInfo`, `find#Resources` (through the `MoquiDriveFile`
search document when search is available, else a walk), `find#Recent`, `upload#Resource` (one change set, a version note,
conflicts replace, keepBoth or skip, the quota; with `expectedDigest`, one file only over the one it was made of, else a
`conflict` as `save#Text` answers it; with `media@variants-at-upload`, its video and audio probed and given a
web variant by `make#DriveMediaVariant`, one call a file once the upload commits), `convert#ImageFile` (a picture as a PNG beside it), `save#Text` (the quota too; with
`expectedDigest`, only over the file it was made of, else a `conflict` with the file's present digest and the diff, which
`get#TextDiff` also gives without a save; a file that has the same text already counts as saved; the
file is not locked, so of two saves in the same instant both may pass, the first then an earlier version),
`create#Folder`, `rename#Resource`, `move#Resource` and `copy#Resource` (within a drive one
change set; a move across drives is a copy and a trash, and an item with something in it that cannot be copied, which
`copy#Resource` names in `leftOutList`, is not moved; at most 100,000 files and folders, 32 folders deep and 4 GB at
once, and what is left of the quota, else nothing is copied), `import#Directory` (a directory of this server copied into a
folder by a holder of `DATABASE_ADMIN`, within the same limits, without links and hidden names; a zip is an
[upload with `isArchive`](Uploads.md#an-archive-to-unpack)), `download#Zip`,
`get#Activity` (versions or commits under the path, shares, trash), `get#Preview` (made once per version under
`runtime://tmp/preview`: an image thumbnail; a PDF's first page and page count, drawn by the vendored pdf.js in the PDF
engine's Chromium page, nothing without an engine; a spreadsheet's or a SQLite file's first rows by sheet or table; a text
excerpt, also of a message or a mailbox's subjects; what an archive holds; what to save an older Office
format as; a video's poster,
duration and size and an audio file's duration and waveform peaks, by the media helper, kind none without one),
`get#PlaybackVariant` (the state of the `web-video` or `web-audio` variant of a file a browser cannot play, made once
per version on a service worker when `start` asks, never in the request; the original stays the download; [Media-Helper](../interfaces/Media-Helper.md#the-servers-side)), `extract#DriveFileText`
(asynchronous: the text of PDFs, spreadsheets and text files into `runtime://tmp/file-text`, which `index#DriveFiles`
reads for the search document's `extractedText`). Trash: `trash#Resource` (on the
database tree the item moves with its history into the drive's hidden `.trash/<trashId>/`, on a folder of the server likewise, on the
same disk, its row committed first and apart, as a rollback does not move the file back; on git it is deleted in one
commit and `ResourceTrash.versionName` is the version before), `list#Trash`, `restore#Resource`,
`delete#TrashForever`, `empty#Trash`; `TrashServices.purge#Trash` deletes what has been there longer than
`resource-facade` `trash-days` ([Trash](#trash)). Versions: `get#Versions`, `get#VersionDiff`, `restore#Version`. Sharing:
`share#Resource` (people or a link; a link's random token is returned once and only its hash kept, as the password),
`revoke#Share`, `accept#Share`, `decline#Share`, `get#Shares` (outgoing, links, incoming; with `ownOnly` only what the user shared and what is shared of drives they own), `set#Favorite`,
`get#Favorites`, `set#Tags`, `get#Tags`. A move or rename carries the path's shares, favorites, tags and recent rows.
`upload#Resource` takes uploaded files or streams (`ref.openStream()`, named by `relativePathList`); a stream passed to a
service, or kept in the context, stays the stream, and anything else that is not a file (an object, a list) fails that
item: no write stores a value as its text.

**Downloads.** `get#ResourceInfo` gives a location (`location#versionName` for a past version), `download#Zip` a zip under
`runtime://tmp/drive-zip` with its name; it refuses files of more than `resource-facade/drive-share`
`user-zip-max-bytes` (8 GiB) in all. Send either with `ec.web.sendResourceResponse(location, inline, fileName)`, a zip
with a fourth argument `true`, which removes it once it was sent: a
version suffix sends that version, `fileName` names the attachment (`Content-Disposition`, so a zip or a copy under a
random name downloads under its own name), a type the name does not tell is `application/octet-stream`, and the response
is `Cache-Control: private, no-store` (only an application's own `component://` or `classpath://` file shown inline may be
kept by a shared cache). `clean#DriveTempFiles` (the `clean_DriveTempFiles_hourly` job) removes what is older than a day
under `runtime://tmp/drive-*` (zips, exports, any copies an application keeps there) and `runtime://tmp/preview`.

**Public links.** `check#PublicShareToken` (the token route's check), `open#PublicShare` (the token, then the password:
a grant for an hour, an HMAC of the share and its expiry keyed by the share's secrets; counts the opening),
`list#PublicShare`, `download#PublicShare` (a file, or a folder as a zip) and `upload#PublicShare` (a file drop with the
uploader's name in the version note; names never replace, and each file is named by the last segment of its own name; 20
files and 100 MiB a call, 30 calls an hour a link and 60 a requester, 1000 files and 2 GiB a link in all). Each is anonymous and checks the token before it reads
anything else, and never answers about a path outside the share. A public page's visitor has no user, and a file on the
database tree is entity rows that visitor may not read, so the page does not send the location itself:
`download#PublicShare` with `sendResponse: true` (and `inline: true` for a picture or a PDF to show in the page) writes the
response after its token and grant checks, under its own anonymous-all authorization, named by the file (a folder as
`<name>.zip`), and sends nothing after an error, so the transition answers then:

```xml
<transition name="download" method="get" read-only="true">
    <actions><script><![CDATA[
        ec.service.sync().name('org.moqui.resource.FileServices.download#PublicShare').parameters({token: token || '',
            grant: grant || null, path: path || null, sendResponse: true, inline: String(inline) === 'true'}).call()
        if (ec.message.hasError()) ec.web.sendJsonResponse({})
    ]]></script></actions>
    <default-response type="none"/>
</transition>
```

**Records drive.** Its `ResourceDriveRecordFolder` rows map a top folder (or a pattern such as `asset/*/maintenance`) to
the record entity and id field of the folders below it; the application that writes those folders seeds them.
`list#Folder` shows the mapped folders at the top with their labels, and gives each record folder `recordEntityName`,
`idField` and `recordId`.

Its access is the records' own. A member below the manage level (its users may well all be members, through one group's
row, as IronStone's `BOSS_USERS`) reaches only the paths in the map whose records they may see, as the record visibility hook answers:
`check#RecordPaths` maps a path to the records it is in (`party/P1/...` is in Party `P1`; `asset/A1/maintenance/M7/...`
in Asset `A1` and AssetMaintenance `M7`, both checked) and asks `ChatServices.check#RecordVisible`, the service the
user's theme names in `STRT_RECORD_VISIBLE_SERVICE`, called as the user with `checkOnly` (IronStone names Mantle's
`get#RecordLinkInfo`); each record is asked once per request (the execution context's `sharedMap`). With no such theme
value no record folder is reached (logged once), only the map. A path outside the map, the trash folder included, is
"not found"; so is a record the user may not see, through a share too, for reads and writes alike. A hook that answers
`fileRule` for a record keeps some of its files from some who see the record: it is asked again with `recordFile`, the
file or folder in the record's own folder that the path goes through, and one it does not answer visible is not found
either. A change is asked about each path it reaches, not only the one it names: an upload's file names with folders in
them, a new folder, the place an item is moved, renamed or copied to, and what is in a folder that is renamed, moved,
trashed, restored or deleted for good. Below the manage level a file of an upload that would land elsewhere fails by itself,
and a folder of the map, or one with something in it that the user may not see, stays as it is ("Only a manager of the
drive changes this folder"; `changeReach` in `resource/DrivePaths.js`). Managers (the owner,
`RdpManage`) and internal work reach every path. `get#DriveAccess` and `get#ResourceInfo` give `recordList`, the records
of the path, innermost first.

An external user, one holding the framework permission `EXTERNAL_USER` (an app grants it to its outside users' group, as
IronStone does to its client contacts), reaches no records drive at all, at any level, whatever their membership, shares or
ownership: `get#DriveAccess` answers level 0, so the drive is not among their drives in the screens, WebDAV or SFTP, and
`check#RecordVisible` answers false for them before any hook is asked.

The lists follow it: `list#Folder` lists the record folders of a mapped folder that the user may see, asking the newest
`recordLimit` (200) and counting the rest in `moreRecordCount` (a folder of thousands of records is not a hook call for
each; open a record's folder by its path, or search); `find#Resources` (the index's hits, or a walk that does not go into
the others), `find#Recent`, `get#Favorites`, `list#Trash`, `get#Activity`, `download#Zip` and `copy#Resource` leave out
what is in records the user may not see.

**Search.** `MoquiDriveFile` (index `moqui_drive`) has no row behind it: `index#DriveFiles` builds the documents (drive,
path, name, folder, content and file type, size, modified date and user, tags) on each upload, write, rename, move, copy,
tag change, restore and trash (which removes them), and `index#MirrorDrives` brings a mirror's documents to its head
after a fetch (the `Files.secas.xml` rules). `find#Resources` filters by the drives the user may open, and by `tagId`
through the `tagIds` list: on Postgres a field `eq` or `in` on a root keyword field also matches an element of a list
held there, as an Elastic term query does.

Files can preview and index text from DOCX, ODT, PPTX, ODP, RTF and EPUB. The workbook list includes XLSM and
XLSB. Previews and search use only visible sheets. Legacy XLS is listed as a spreadsheet but skipped during
extraction. To replace text already in the search index after a reader or policy change, submit
`FileServices.index#DriveFiles` for each affected drive with `pathList` batches of at most 200 files. Its
asynchronous `extract#DriveFileText` worker fills missing text and reindexes those paths. The reader version
in the key keeps earlier empty or incompatible text entries out of the new index. A preview has a distinct
4,000-character cache entry. PDF and Office document cache keys include the reader's input limit. Changing the limit
invalidates those entries on lookup. A search result still requires access to the file to read the current version.

## Wiki pages

`org.moqui.resource.WikiServices` (`runtime/components/base/framework/service/org/moqui/resource/WikiServices.xml`) keeps
knowledge spaces and each user's notes (`ensure#UserNotesSpace`, a private space on database files) over this API.
`WikiSpace` and `WikiPage` are `moqui.*` entities, which entity filters never apply to, so the services check the wiki's
own rules: `get#WikiPageAccess` (view, update, admin, and the storage of a space or page; a space with `restrictView`
through a `WikiSpaceUser` row with `allowView` or `allowAdmin`, a page with it through a `WikiPageUser` row;
`restrictUpdate` likewise through `allowUpdate`, and a space's administrators update what they may view; a chat room's space
follows the room's rights, and a page's own restriction there too; the ADMIN group sees and updates all; a mirror takes no writes; internal work with no user and authorization disabled does everything
else; an account from outside, one that holds `EXTERNAL_USER` or is in no group, has only what its own rows or a chat room
give it, and [no notes of its own](../security/Attack-Surface-Files.md#an-account-from-outside), as if every space were restricted: a project client who is to read a space with no restriction gets a
`WikiSpaceUser` row there, or a `WikiPageUser` row for one page of it) and `get#WikiViewScope` (the spaces a user may view and the restricted pages hidden from them, for the services that
read many pages). Every service that reads or writes a page asks it: `get#WikiPageInfo` (and through it the history,
compare, restore and review requests), `get#PublishedWikiPageText` and `get#WikiPageAttachment` view; `update#WikiPage`,
`set#PublishedVersion` and the attachment upload update; `delete#WikiPage` and the attachment delete ask `canDelete`.

A page's file is the one at its exact path (`get#WikiPageFile`): under the directory named as the root page without its
extension, the directories of the parent path, then the file named as the page. Not `findChildFile`, which searches the
space's tree for a file of that name: a new top-level page `Travel` would be written over `Policies/Travel`. A path with a
`.` or `..` segment is no page.

### A document made a page

`import#WikiPage` makes a page of a DOCX, ODT, RTF, EPUB, PPTX, ODP, HTML, Markdown or text file (`WikiImport.js`; what is kept
of each is `convert#Document`'s, [JS-Framework-Services](../dev/JS-Framework-Services.md#a-file-as-a-page)). The file is an
upload, or one the user has here, by its `fileSource`.

- **The order.** The right to add pages and the parent page are asked first, then the file is found, scanned and converted, and
  its pictures scanned, with no transaction in place. Each page and its files are then written in one transaction
  (`keep#ImportedPage`): all of it, or nothing.
- **Never over a page.** The page is named for the name given, else the document's title, else the file's name
  (`WikiPageName.js` `cleanName`), and takes a number, `Plan (2)`, when a page, a file or a folder there has that name
  (`freePageName`). The space's row is held from that look until the page is there, so two imports at once get two pages.
- **The text** starts with the title as its first heading. It is cleaned of raw HTML also in a space with `allowAnyHtml`, as its
  writer is not one of the space's.
- **Its files** (`save#PageFiles`, one commit on a git space) are its pictures, and the original unless `keepOriginal` is false. The
  original is kept by default but for Markdown and text, whose words are all in the page.
- **A book.** With `split` an EPUB becomes a page with the list of its chapters and a page under it for each, at most 200, in the
  order of the book (`sequenceNum`). Each is made in a transaction of its own: one that fails is logged and named in
  `failedPaths`, and the others stay. A picture is a file of each chapter that shows it, at most 64 MiB in all.
- **Notes.** With no space named the page goes to the user's own notes, where a document is always one page.

### Folder spaces

A space whose `rootPageLocation` is a directory (a location whose last segment has no extension, or one that ends with
`/`, as `file:/srv/project.wiki/`, and that is no file, `WikiPageName.js` `isFolderRoot`) is a folder space: a tree of files on the server, read and written in place. Its root
page and each subdirectory no file page names (`archive/` with no `archive.md`) are folder pages, whose text is the
`README.md` in the folder. A folder page's reference is that `README.md`, there or not, with `matchingDirectoryLocation`
set to the folder, so its children and `_attachments` are the folder's; the page exists when its folder does
(`get#WikiPageFile`, `get#WikiPageInfo` and `get#WikiPageChildren` answer `exists` and `folderPage`). Its first save
writes the `README.md`. A folder page's `README` is no page of its own (an error), and a link to it is a link to the
folder's page; a folder page's links are from the page itself, since its text is in its folder. The children are the
files of a page type, not binaries or dot files, then the folders. A folder page is not moved, and a folder space is
not cloned. Writes are refused when the space's folder is not there. The storage is `files` (Knowledge says "Files on
the server").

`create#WikiSpace` with `directory`, the full path of a directory, makes one on any directory the server's process reaches,
for a holder of `DATABASE_ADMIN` (Knowledge › Spaces › New space offers it to them, for members only unless they open
it). It writes nothing there: the directory's `README.md` is the home page, or there is none until a save. A path that is not there or may not be read, one the desktop app's sandbox
keeps from it too, is refused with what the system says, and so are the server's own places (the runtime's conf, database,
logs, and the like) and a directory with the runtime in it (`FileServices.check#ServerDirectory`).

The demo data mounts mr-moqui's `plans/` (`PLANS_MOQUI`, `runtime://../plans`, in the framework's
`WikiPlansDemoData.xml`) and each add-on's `plan/` (`PLANS_BOSS`, `component://mr-boss/plan`, in the add-on's own
data) for every user to read, with `restrictUpdate` so that only administrators, whose saves write into the source tree,
change them. A package has no plan folders, and production loads no demo data.

Each component's `docs/` is a space too, in its seed data, so in every instance: `DOCS_BOSS` (`component://mr-boss/docs`,
mr-boss's `data/BossDocsWikiData.xml`), `DOCS_MANTLE`, `DOCS_MARBLE`, `DOCS_PASS` and `DOCS_L10N`, each readable by everyone,
with the folder's `README.md` as its home page; mr-moqui's own `docs/` is `DOCS_MOQUI` (`runtime://../docs`, the
framework's `WikiDocsDemoData.xml`), demo data like the plans, since no package carries it. A component's folder is the
installed software, which an upgrade replaces, so on a production instance (`instance@purpose`) no one may change a space
rooted in one (`get#WikiPageAccess` answers no `canUpdate`); on another an administrator's save writes the file in place.

The wiki screens show a page with `sri.baseLinkUrl` set to the space's screen URL (`.../SPACE`), so a relative markdown
link or image in the page (`[x](Other)`, `![i](img.png)`, `../OTHER/Page`) resolves against the space, as Java's did;
an absolute one (`/...`, `//host`, `#anchor`, `?query`, `https:`, `mailto:`) and a link in raw HTML stay as written.
The page's HTML is kept by location without a base, so it is converted again for each render with one.

| Service | |
|---|---|
| `update#WikiPage(wikiSpaceId, pagePath or wikiPageId, pageName, parentPath or parentWikiPageId, pageText, versionNote)` | A new version with its note and a `WikiPageHistory` row; a new name or parent is a `move#WikiPage`. A path that is only the alias of a moved page is a new page there |
| `create#WikiSpace(..., repositoryKind or directory, memberList)`, `clone#WikiSpace(baseWikiSpaceId, ..., repositoryKind, copyHistory)` | Above, "Wiki spaces on git"; the creator administers the space. A clone with history replays every version (below); without, each page once; a page the user may not view is left out with those under it, and a message says how many |
| `move#WikiPage(wikiPageId, toWikiSpaceId, toParentPath or toParentWikiPageId, toPageName, versionNote)` | The page with its child pages and attachments, each one the user may update. On the same storage the files move (the database tree keeps the history rows; on git one commit, which the history follows); into other storage `copy#WikiPageFiles` replays each file's versions oldest first, one change set each by the version's own author at its own date (`.author`, above) with a note naming where it came from, then the old files go. The rows keep their ids (history, categories, users, comments and reviews stay); a replay renames their version names; a `WikiPageHistory` row records the move with `oldWikiSpaceId` and `oldPagePath`, and a `WikiPageAlias` at the old path keeps links to it working |
| `delete#WikiPage(wikiPageId, or wikiSpaceId and pagePath, deleteAttachments)` | The page's file and directory and its rows: aliases, categories, history, users, its links (other pages' links to it stay, to a page not there), reviews, and a child record's parent; a record without a file goes too. Not a root page, a page with child pages or Wiki Blog references, or one with attachments without `deleteAttachments`. Another component's joins go through its SECA (Mantle's comment, task and request joins and followers) |
| `set#PublishedVersion(wikiPageId, publishedVersionName)` | The version `get#PublishedWikiPageText` reads, one of the page's versions (a unique commit prefix is kept in full); empty unpublishes. An approved review publishes its own version |
| `get#WikiPageAttachment`, `upload#WikiPageAttachment`, `delete#WikiPageAttachment` (wikiPageId, or wikiSpaceId and pagePath; filename) | A file of the page's `_attachments` folder; a file name, never a path |
| `get#WikiPageHistory`, `get#WikiPageVersionDiff(fromVersionName, toVersionName, or wikiPageReviewId)`, `restore#WikiPageVersion(versionName, versionNote)` | The History tab: versions with their notes and who wrote them, the server's line diff (of a review: its version against the published one, with the `comparedVersionName` to approve it), and a restore as a new version |
| `get#WikiPageBacklinks`, `get#WikiPageLinks` | `WikiPageLink` rows, indexed from each save's text (markdown links, reference definitions, `[[path]]`, `wiki:SPACE/path`; relative paths from the page's parent; not in code); a page made at a path takes the links written to it, a moved page keeps its backlinks through its alias, a deleted one leaves links to a page not there. A text that cannot be read for links is logged and the save stands |
| `request#WikiPageReview(versionName, reviewerUserIdList, dueDate, note, link)`, `decide#WikiPageReview(decision approve or changes, decisionNote, comparedVersionName, publish, link)`, `cancel#WikiPageReview`, `find#WikiPageReviews(filter toDo, requested or all, wikiSpaceId, statusId)` | `WikiPageReview` rows (`WprRequested`, then `WprApproved`, which publishes the version, `WprChangesRequested` or `WprCancelled`); the reviewer is told on topic `WikiPageReview`, which is approved only beside its change ([Entity-Watch](../logic/Entity-Watch.md#a-review-of-a-page)) and refused in the tray too (`refuse#WikiPageReview` with the reason), the requester on `WikiPageReviewDecision`, whose notification opens the request's link unless the decision gives another |
| `search#WikiPages(text, wikiSpaceId)` | Through any search document on `WikiPage` (its content, title and last change from `get#WikiPageManualDocumentData`, which takes a page whose file was deleted before it was indexed out of the index) when search is available, else the page paths; never a page the user may not view |
| `get#WikiSpacePages(includeDetail)` | The tree, without the restricted pages a user may not view; with the detail each page's title, snippet, last change, categories and pinned (the category `Pinned`), for a notes list |

## Co-editing

Several people edit a wiki page at once in `m-coedit` (Tiptap over Yjs in the browser; [Qvt-Client](../ui/Qvt-Client.md), Collaborative editing),
and the server keeps the document with `yrs`, the Rust Yjs (`crates/moqui-collab/src/`, the socket side
`crates/moqui-host/src/notws/collab.rs`). A document is named by its record, `WikiPage:<wikiPageId>`, and stored as
`moqui.resource.CollabDocument`: the Yjs state, the markdown it renders to, the hash of the page text it was made from or
last saved as, that text itself, and the users whose changes are in no version yet.

- **Join.** A client sends `{"collab":"join"}` with its state vector on the notification socket; the server checks the
  user's view access (`get#WikiPageAccess`; update access to change it), loads the document (from its row, or seeded from
  the page's markdown when there is none, with a change made outside co-editing taken in) and answers the update the
  client lacks. Updates are applied in memory, acknowledged, sent to the other editors and, in a cluster,
  published on the topic `collab-update` for the editors on the other servers; presence (Yjs awareness) goes the same way
  and is not kept.
- **Markdown.** The document is the editor's structure: the `default` XML fragment in y-prosemirror's encoding, with
  Tiptap's node and mark names (`markdown.rs`). The server writes it from the markdown and the markdown from it, so
  nothing depends on a browser being open. HTML and wiki links stay as written. A document has one way to write its markdown
  (`-` bullets, `**` and `*`, fenced code) and does not hold all of it (the alignment of a table's columns, the title of a
  link, front matter as such), so a version keeps each block that nobody changed byte for byte as the file has it, and
  in a list, a table or a quote each item, row and paragraph (`markdown_keep.rs`). Only a changed one is written as the
  document writes it, such as a wrapped paragraph in one line, after the mark or number that the file's list has. When what stood
  between two lists goes, the second gets the other mark (`*` after `-`), or they would be read as one.
- **Adding to an open page.** `CollabServices.append#CollabMarkdown`
  appends a markdown text to the page open on this server (the user's right to change it checked), gives its update to
  the editors and keeps it for the next save, with no version of its own; `appended` false tells the caller to write the page itself
  (**Outside changes**, below, has what becomes of the others' edits then). A capture
  from the desktop app does this (`WikiServices.capture#WikiPage`, [Autofill-Tools §3.10](../../plans/archive/Autofill-Tools.md#310-capture-and-the-commons-tools)).
- **Versions.** The page's text is written only as a version (`update#WikiPage`, as an editor): on Save with a note
  (`org.moqui.resource.CollabServices.save#CollabDocument`), after two minutes without an edit on database files, and when the
  last who edits leaves, though others still look on (a note names the editors). The state is written a second and a half after an edit, merged with what
  another server wrote, and at the latest five seconds after the first edit while typing goes on. A save tells the editors (`saved`).
  What is written is the document as it is once `update#WikiPage` holds the page, with what others wrote until then, and the
  document's row is stored in the same transaction. The page keeps the name and place it has then.
- **Lost updates.** An update relayed to another server once can be lost on the way. Every second each server reads the
  stamps of its open documents' rows in one query, merges the state another server stored since it last read or wrote
  it, and sends its editors what their room lacked (an `update` from `server`); a version is saved with the stored state
  merged first, so it has every edit that reached any server's row.
- **Outside changes.** A page written by anything but its document (the markdown text area, a restore, a service of an app) goes
  into the document too: `update#WikiPage` merges what it writes with the changes that are in no version yet, line by line, and the
  editors see it. When both changed the same lines the write is refused, with the names of those who edit.
  What a text has of theirs already, as one made from the page as an agent reads it, is not put in again.
- **A whiteboard is not put together.** One that is open on the server that writes, or has changes in no version yet, is written by
  its own save only: anything else, as an old version restored, is refused with `conflict` true. One who opens a board while it is
  being written, or saves one that they have not open, gets the drawing that was written. Changes that a server left when it ended, or whose editors may not save them any
  more, become a version when somebody opens the board and saves it. In a cluster a board that is open
  on another server, with all of its changes in a version, is written, and that server's next version is of its own drawing. So is
  one that somebody began to draw on there less than five seconds ago, as the other servers know of changes once they are stored,
  1.5 to 5 seconds after they were made. The one written stays in the history.
- **Who writes a page twice.** When `update#WikiPage` wrote more than it was given it answers that text as `mergedText`. A caller that
  writes the page again from its own copy, as a text area that saves while its user types, goes on from that text, or gives as `baseText`
  the text its own was made from: what the page has beyond that stays. A text without either takes the others' words out, as
  one who saw them and deleted them. BOSS' `KnowledgeServices.save#Page` passes both on, and to an editor that does not know of
  them it answers the former version, so its next save is told of a conflict.
- **Conflicts.** With `baseVersionName`, the version a text was made from, `update#WikiPage` refuses the text once another version was
  written, also when that was while it waited for the page. This, a change of lines that others changed, and an open whiteboard are
  an error with `conflict` true. Any other error is one a caller may try again after, with the same `baseText`.
- **A file changed past the services** (a git pull, a file copied) is merged into the document by the next agent that reads or edits
  the page, by the next to open it when nobody has it open, and at the latest by the next version. Those who have it open see it
  then. No one can be asked there, so where both changed the same lines both are in the page, one after the other, a block of code or HTML
  with all its lines. A folder on disk and a git repository keep what a save wrote though its transaction fails after that; the
  document then takes that text for its own. Only when the server itself ends just there does it find the text as someone
  else's change, and a line changed again since is in the page twice, as it was and as it is.
- **Agents.** `CollabServices.get#CollabPage` reads the text as it is now with a revision for each section, and `edit#CollabPage`
  changes it, open or not, all of a call or nothing ([Assist](../ai/Assist.md#pages-edited-together)). An edit is stored in the row
  at once, under the row's lock. The agents at a page are rows of `moqui.resource.CollabDocumentAgent`, which each server looks
  at every three seconds for the documents open there.

IronStone's Knowledge and Notes use it when the page exists and the page has its notification socket, and the markdown
text area otherwise or when the editor cannot start (`fallback`).

### Whiteboard revisions

The Excalidraw codec stores elements by ID and revision in Yjs. On save it writes the winning elements in scene order, the background and grid settings, the attachment references its image elements use, and a compact tombstone for each deletion in the last 30 days. A stale editor cannot resurrect a shape by sending its earlier revision within that time. Malformed individual entries are logged and skipped when seeding a room; an update that adds an element that is not a drawing element (an iframe, an embeddable, generated HTML) or sets any other editor setting is refused. The image limit counts the images in use.

The saved file is the scene: `type`, `version`, `elements` one per line (a git space diffs by element), `appState`, `files` naming each image's attachment (never a data URL) and `deleted`. A save also writes `_board.svg` and `_board-<version>.svg`, previews the server draws from the scene (or the editor's, when it matches the saved revision); they are served only for `<img>`, never inlined, and are not counted as the board's images. The page's search text is its text elements in reading order.

A room whose last editor lost access saves as another editor who still may change the page, or closes with its state kept in `CollabDocument` for the next save. A board open on two cluster nodes can be compacted by one while the other holds an unflushed change; the other's next flush merges it back. Meeting actors use a call and leg grant. Guest contributions carry their display name and guest designation. Ending the call saves outstanding changes under the host with a note naming the meeting. Closing a fully saved room clears its stored Yjs state only if another writer has not changed it. The next join rebuilds from the versioned scene and its tombstones.

A tool that draws on a board goes through its document too: `CollabServices.get#CollabBoard` answers the scene as it is now, open or not, and writes nothing; `edit#CollabBoard` puts whole elements on it, all or none, and sends them to everyone who has it open. Each element that the board has comes with the revision it was read with: when someone changed one since, nothing is written and `changedIdList` names it, so the caller reads again. The checks are those of a browser's update, and the link of each new element must be one a click may open (a web address, `mailto:` or a path of the server). A board nobody has open is loaded for it and saved a minute after the last such change, so a group of calls is one version. What an agent's tool changes has an editor of its own (`CollabDocumentEditor.byAssist`), so the version's note says "Assist for Ana" beside the users.

Saving prunes unreferenced image attachments after a ten-minute grace period. Version previews, the current preview, and `capture.png` are kept. An older revision that referenced a pruned image can lose that image when reopened.

## Token routes and the public shell

A `token-route` of the webroot `webapp` in the conf makes `/<name>/<token>` an anonymous page:

```xml
<webapp-list><webapp name="webroot">
    <token-route name="s" screen-location="component://my-app/screen/PublicShare.xml"
            token-service="org.moqui.resource.FileServices.check#PublicShareToken" title="Shared files"/>
</webapp></webapp-list>
```

The token service runs first, with `token` and `routeName`, and answers `valid` and `routeContext`; a token it does not
accept gets a short "link expired or not found" page (404) and nothing of the screen runs. Otherwise `/<name>/<token>` is
the public shell (the webroot screen `PublicShell`, `component://webroot/screen/webroot/PublicShell.xml`, under the webroot header and footer): Vue, Quasar, the theme's style sheets and the `m-*`
components of `WebrootVue.qvt.js`, with no header, drawers or session user; `js/WebrootPublic.qvt.js` mounts the route's
screen, loaded as `/<name>/<token>.qvt` (or `.qvue`, `.qjs`, by the screen's render modes), and its transitions are
under `/<name>/<token>/`. The screen's context has `token` and `tokenRoute` (`{name, token, basePath, title,
context}`); a request parameter of either name is replaced. A route named as a framework path (`apps`, `qapps`, `rest`,
...) is left out, and a component's route of the same name replaces an earlier one. The services a public screen calls
check the token again. `runtime/components/dev/example/screen/PublicLink.xml` is a minimal route screen.

A `POST` to `/<name>/<token>` itself is the shell page, as a `GET` is, unless the route has a `post-transition`: then,
after the token check, it runs that transition of the route's screen, as a `POST` to `/<name>/<token>/<transition>`
would, and answers what the transition answers. That is what an RFC 8058 one-click unsubscribe needs: the mail provider
posts `List-Unsubscribe=One-Click` to the `List-Unsubscribe` URL, which is the page a person opens to choose. The poster
has no session, so the transition needs `require-session-token="false"` (the token in the path is its authority):

```xml
<token-route name="u" screen-location="component://my-app/screen/Unsubscribe.xml"
        token-service="my.app.ConsentServices.check#UnsubscribeToken" post-transition="oneClick"/>
<!-- in Unsubscribe.xml -->
<transition name="oneClick" require-session-token="false">
    <service-call name="my.app.ConsentServices.unsubscribe#ByToken" in-map="[token: token]"/>
    <default-response type="none"/>
</transition>
```

A route's token is its credential, so what the server records of a path or URL (the request log, log lines, a Visit's
`initialRequest` and `initialReferrer`, a `returnTo`, browser telemetry) has `/<name>/:token/...` instead. A component
whose own screens take a bearer token in a path segment, under a mount it does not know in advance, declares the
segment with a `token-path` of the same webapp; it changes nothing of how the path is served:

```xml
<token-path pattern="/preview/{token}"/>          <!-- at the root only -->
<token-path pattern="/**/held-mail/{token}"/>     <!-- after any segments, such as a mount's -->
```

A segment there of 8 to 200 letters, digits, `.`, `_`, `~` and `-` is recorded as `:token`; what follows it is kept. For an id
that is shorter, such as a record's, set `min-length` (8 by default); each other name of that length in its place, such as a
transition's, is then left out too.
