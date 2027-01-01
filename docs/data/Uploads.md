# Uploads in parts

A file a user sends to a drive goes in parts, so it can be larger than one request may be (`max-upload`, and 25 MB from
the desktop and mobile apps), and it goes on where it was after a lost connection, a new page, or a restart of the server.
Parts may arrive at different servers of an installation. A form's own upload, a public drop link and WebDAV are one
request as before.

- `org.moqui.resource.UploadServices`: the services, whose rules are `resource/Uploads.js` in the framework component
- `crates/moqui-core/src/resource/upload.rs`: the parts
- `moqui.resource.ResourceUpload`: a row for each upload
- `js/WebrootUploads.js`: `moqui.uploads` and its card in the page ([Qvt-Client](../ui/Qvt-Client.md#uploads))

## From a page

```js
moqui.uploads.add({ url: this.url('uploadStart'), params: { driveId, path }, files, onFile: (item) => this.reload() })
        .then(({ isWhole }) => { /* none of them is under way any more */ })
```

The screen has one transition of its own, which says where a file goes. The rest are the webroot's, `/qapps/uploadPart`,
`uploadState`, `uploadList`, `uploadFinish`, `uploadGroupFinish` and `uploadCancel`, on the current user's own uploads.

```xml
<transition name="uploadStart" method="post">
    <actions><script><![CDATA[
        const out = ec.service.sync().name('org.moqui.resource.UploadServices.start#Upload').parameters({uploadId, uploadGroupId, fileName,
            relativePath, totalSize, contentType, modifiedDate, isContinued: isContinued === 'true', driveId, path, conflictPolicy}).call()
        ec.web.sendJsonResponse(ec.message.hasError() ? {} : out)
    ]]></script></actions>
    <default-response type="none"/>
</transition>
```

## The steps

| Service | |
|---|---|
| `start#Upload` | Begins one, or goes on with it: `uploadId` is the client's own name, so a start sent twice is one upload. Asks the right to write, the drive's quota for the whole size, and the limits below. Answers `receivedSize` and `partBytes` |
| `send#UploadPart` | Bytes from `offset`. One that begins at or before what is held adds what is new in it; one past it is not taken, and `receivedSize` says where to go on |
| `get#Upload`, `list#Uploads` | How far one is; the user's unfinished ones |
| `finish#Upload` | Puts the file in its place; called again, it answers the same |
| `finish#UploadGroup` | Puts the files sent together that wait in their place, as one commit ([below](#files-sent-together)) |
| `cancel#Upload` | Drops one with its parts. Too late once the file is in its place |
| `clean#Uploads` | The hourly job (`clean_Uploads_hourly`): what had no part for `expire-hours` goes, finished or not. First it finishes the groups that went quiet, and tells the services that failed |

The finish asks the place and the right to write again, compares the SHA-256 with `contentHash` when the client gave one, holds
the file to [what is asked of a file as it arrives](../security/Attack-Surface-Files.md#what-is-asked-of-a-file-as-it-arrives)
and the malware scan outside any transaction, and writes it with `FileServices.upload#Resource`, which asks the quota
again. What it finds is one of two kinds:

- `refused`, for good, its parts gone: malware, a file the rules refuse, another checksum. `message` says why.
- an error, with the upload still `open` and all it holds kept: a full drive, a right that was taken away, a scanner that does
  not answer. Finish it again, or cancel it.

A request that puts a file in its place has it for itself for a time that goes by its size (`finishing`). When its server
stops in the middle, another finish takes over after that.

**`replace` is for what was there at the start.** The upload's row keeps the tag of that content (`foundTag`). What came to the
name since, or was changed there, is not what the person said to replace: the file is then kept beside it, under a free name,
and `outcome` is `renamed`. A start sent again by a person who was asked again takes what is there now; a client that goes
on by itself says `isContinued`.

**At once.** Starts of one user, and files put in one drive with a quota, take turns (`ResourceUploadLock`), so the limits and the
quota hold for requests that come together. A request that puts a file in its place has a key of its own (`claimKey`); one
whose time ran out writes nothing once another has the upload.

## Files sent together

Files sent together have one `uploadGroupId`, the client's own name for them. On a drive kept in git they are one commit, with
one note. Each arrives, is checked and is scanned by itself, and then has the status `waiting`. `finish#UploadGroup` puts
those that wait in their place in one change set. On other drives each file is in its place once it is whole, and the group
means nothing.

- **Who is waited for.** The page finishes the group when none of its files is under way. One that was cancelled or refused
  does not hold up the others. One that is paused, or was interrupted by a reload, does: until it is there, until the person
  chooses Save them, or until the group had no part for `group-wait-minutes` (30), when the hourly job commits those
  that are there, as their user. What comes after is a commit of its own.
- **What may not be written.** The place and the right to write are asked again for each file, and the quota for all of them
  together, in the order of their paths. A file that is refused there is `open` again with its reason, to finish again; the
  others are committed. When the commit itself fails, all go on waiting and `message` says why.
- **Again.** A finish that is repeated takes what waits by then, and answers the same for the rest. The `writtenServiceName` of
  each file is called as for a file by itself.
- **How many.** A commit has at most `group-files` files (5,000). More are more commits, which the page asks for one after
  the other (`isMore`). Files that wait count toward `max-open-bytes` and not toward `max-open`. Files whose target service sends them
  to different folders are a commit for each folder.

## An archive to unpack

With `isArchive` at the start, the file is a zip, or a tar, gzipped or not, that is unpacked into the folder it would go to and is not
kept: `relativePath` `photos/photos.zip` unpacks into the folder `photos`, which is not made twice when the archive has all
in one of that name. The finish checks and scans the archive whole, unpacks it to `runtime://tmp/drive-import`, and writes its
files with `FileServices.upload#Resource` as one change set, one commit on a drive kept in git, whatever group it came with.
`conflictPolicy` is for each file in it. At most 100,000 files and 4 GB unpacked, and what is left of the quota, else
nothing is written. `result` has `outcome` `unpacked`, the folder as `path`, and `unpacked` with `counts`, `message` and `noteList`
(what failed or was left out: links, paths that lead out of it, what macOS adds, and hidden names on a `disk://` drive).
It takes edit permission on the folder, so an upload-only share takes none. An archive that cannot be unpacked is `refused`.

## A target of your own

Code whose files do not simply go to a path of a drive names two services at the start, never from a request's parameters:

- `targetServiceName` implements `UploadServices.target#Upload`. It gets `target` (what the starting code gave), the file's
  name, size and times, and answers `driveId`, `path` and, when needed, another `relativePath`, or an error to refuse. It is
  asked at the start and again at the finish. With `asInternal` true its word is the right to write, in place of the user's
  own on the drive.
- `writtenServiceName` implements `UploadServices.written#Upload`. It is told where the file is, and `more` of its answer
  goes to the page. After an error it is called again at the next finish, with the file already there.

## Where the parts are

| Drive | The parts | At the finish |
|---|---|---|
| Database tree, git in the database | Rows of `ContentBlobChunk`, each part in one transaction with the upload's row | They become the file's content, with no copy. A file small enough to be a row's own data, or a plain git object, is written as one |
| `disk://` | A hidden file (`.moqui-part-…`) in the drive's folder | It is renamed to the file. Copied when the file's folder is on another file system than the drive's; a drive whose folder takes no such file has its parts in the database, and copies them |
| git on the disk | Rows of `ContentBlobChunk` | Copied into the repository as a stream, then removed |

Nobody sees anything of a file before it is whole: a list, a search, a walk and a drive's size leave its parts out, and the
file then appears in one step. The parts take room beside the drive's quota until the finish, held by `max-open-bytes`.

No step reads a file whole. The SHA-256 goes on from part to part (`hashState`), so the finish does not read a file only for
its checksum. A git repository reads it once for the object's id.

## Limits

The settings are `resource-facade/upload-parts` ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)). The malware scan
has its own: with a scanner set and `malware-scan@over-size` `refuse`, a file over its `max-bytes` (100 MB) is refused at
the start, so raise that, and clamd's `StreamMaxLength`, or allow larger files unscanned.
