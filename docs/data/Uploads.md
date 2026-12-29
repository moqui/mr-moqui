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
`uploadState`, `uploadList`, `uploadFinish` and `uploadCancel`, on the current user's own uploads.

```xml
<transition name="uploadStart" method="post">
    <actions><script><![CDATA[
        const out = ec.service.sync().name('org.moqui.resource.UploadServices.start#Upload').parameters({uploadId, fileName,
            relativePath, totalSize, contentType, modifiedDate, driveId, path, conflictPolicy}).call()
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
| `cancel#Upload` | Drops one with its parts |
| `clean#Uploads` | The hourly job (`clean_Uploads_hourly`): what had no part for `expire-hours` goes, finished or not |

The finish asks the place and the right to write again, compares the SHA-256 with `contentHash` when the client gave one, holds
the file to [what is asked of a file as it arrives](../security/Attack-Surface-Files.md#what-is-asked-of-a-file-as-it-arrives)
and the malware scan outside any transaction, and writes it with `FileServices.upload#Resource`, which asks the quota
again. What it finds is one of two kinds:

- `refused`, for good, its parts gone: malware, a file the rules refuse, another checksum. `message` says why.
- an error, with the upload still `open` and all it holds kept: a full drive, a right that was taken away, a scanner that does
  not answer. Finish it again, or cancel it.

A request that puts a file in its place has it for itself for a time that goes by its size (`finishing`). When its server
stops in the middle, another finish takes over after that.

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

Each file is finished on its own, so on a git drive each is a commit, with the same note. `FileServices.upload#Resource` with
several files is one commit for all of them.

No step reads a file whole. The SHA-256 goes on from part to part (`hashState`), so the finish does not read a file only for
its checksum. A git repository reads it once for the object's id.

## Limits

The settings are `resource-facade/upload-parts` ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)). The malware scan
has its own: with a scanner set and `malware-scan@over-size` `refuse`, a file over its `max-bytes` (100 MB) is refused at
the start, so raise that, and clamd's `StreamMaxLength`, or allow larger files unscanned.
