# Sync: CalDAV, CardDAV, WebDAV and SFTP

Phones and desktop apps reach a user's calendars, tasks, contact books and drives over the standard protocols, each logged
in with an **app password** of its own: the DAV server at `/dav` (WebDAV over drives, CalDAV, CardDAV) and SFTP to the
drives on the built-in SSH server. The framework keeps no calendar or contact of its own: an application serves them
through adapter services, and Mantle has them. As of Oct 21, 2026.

The code is `crates/moqui-dav/src/dav/` (the protocol: `mod.rs`, `files.rs`, `pim.rs`, `locks.rs`, `xml.rs`),
`crates/moqui-host/src/dav_http.rs` (the routes) and `crates/moqui-host/src/ssh/sftp_fs.rs` (SFTP). Tests:
`crates/moqui-dav/src/dav/tests.rs`, `crates/moqui-host/tests/it/ssh.rs` and `collab.rs` (the routes), and
mr-mantle `test/work/Dav.spec.js` (CalDAV and CardDAV on Mantle, through `org.moqui.resource.DavServices.serve#DavRequest`).
IronStone's screen is Commons, Settings, Sync.

## App passwords

`moqui.security.UserAppPassword`: one per device or app, made by `org.moqui.impl.UserServices.create#UserAppPassword`
(`name`, and `scope`: `dav` for CalDAV, CardDAV and WebDAV, `carddav` for the user's address books alone, `ssh` for SFTP,
the one protocol that takes it; a row with none is taken by none; the password is in the out parameters only, 28
letters and digits in groups of four, about 138 bits) and ended by
`revoke#UserAppPassword`; `get#UserAppPasswords` lists them with the last use (written at most once a minute). Only the
SHA-256 of the password without its dashes, in lower case, is stored, as for a login key. It logs in with the username
(`moqui_core::user::login_app_password`); the account's own checks apply (disabled, password change, address).

| Taken by | |
|---|---|
| The DAV server | always; the account password only with `dav-server` `account-password="true"`, and never for an account with a second factor |
| SFTP to the drives | as the SSH password, tried first when it has the form of an app password; such a login gets the drives over SFTP and nothing else (no admin shell, `sftp-root`, git, `apps` or `agent-apps`) |
| git over HTTPS | as the password, as an access token is |
| The web login | never |

A refused app password counts for web protection; it is not an account failure, so guessing cannot lock the account.

**A device's password.** With `forThisDevice` true, `create#UserAppPassword` binds the password to the device key the
request signed in with (`UserAppPassword.deviceLoginKey`, the key's stored hash; refused for a request with none). It lives
only as long as that key: the login refuses it once the key's row is gone, past its `thruDate` or another user's, however
the key ended (a sign-out, `revoke#UserDeviceKey`, `revoke#AllAccess`, an end of the credential, its expiry); a revoke and a
sign-out with `revokeLoginKey` also set its `revokedDate`, and the key's renewal moves it to the new key. `get#UserAppPasswords`
lists `deviceLoginKey`, which names the device as `get#UserDeviceKeys` does. The phone's contacts sync makes its password
this way (below).

## The DAV server

| Path | |
|---|---|
| `/.well-known/caldav`, `/.well-known/carddav` | 301 to `/dav/` |
| `/dav/` | the root: `current-user-principal` |
| `/dav/principals/<username>/` | `calendar-home-set`, `addressbook-home-set`, `calendar-user-address-set` (the user's email) |
| `/dav/files/<username>/<drive>/<path>` | WebDAV over the drives |
| `/dav/calendars/<username>/<collection>/<name>.ics` | CalDAV |
| `/dav/addressbooks/<username>/<collection>/<name>.vcf` | CardDAV |

Every request logs in by HTTP Basic (devices send it each time). The scope asked is `carddav` under
`/dav/addressbooks/<username>/` and `dav` elsewhere: a `carddav` password opens the address books and nothing else, a `dav`
one opens every path. Credentials are taken over HTTPS, from the trusted proxy's
`X-Forwarded-Proto: https`, from loopback, or with `dav-server` `allow-http="true"`. A path under another user's name is
not found. OPTIONS answers without a login, with `DAV: 1, 2, 3, calendar-access, addressbook`. What the head answers is
answered before the body is read (the server off, no credentials, credentials over plain HTTP, and for a PUT
credentials that do not hold). A PUT's body is spooled to `runtime/tmp/upload` up to `dav-server` `max-file` (256 MiB; a
calendar or contact object at most 1 MiB); any other body is read whole, up to 1 MiB. A file's content is sent as a
screen download sends a user's file: never sniffed, sandboxed, and an HTML or SVG file as an attachment. The request runs on a request worker in a fresh context, as the user with
authorization on: the drive services are granted to all users through the seed group `DriveDeviceServices`, and each checks
the drive's members and shares itself, as for the Files screens.

| `dav-server` | Default | |
|---|---|---|
| `enabled` | true | false answers 404 under `/dav` |
| `public-url` | the webapp host and port | the base the Sync settings show devices (also the `dav-server@public-url` property) |
| `calendar-services`, `contact-services` | empty | the adapter classes; Mantle's `MoquiConf.xml` sets `mantle.work.CalendarDavServices` and `mantle.party.ContactDavServices` |
| `account-password` | false | take the account password too |
| `allow-http` | false | take credentials over plain HTTP |
| `max-file` | 268435456 | bytes of a PUT's body |
| `sftp-drives` | true | SFTP to the drives for a user without `SSH_SFTP` |

`org.moqui.resource.DavServices.get#SyncAddresses` gives a user's addresses (with `driveId`, that drive's WebDAV folder and SFTP
path), and `serve#DavRequest` serves one request without a socket, in a context of its own, for a spec.

### WebDAV over drives

`/dav/files/<username>/` holds a folder per drive the user may open (`FileServices.get#UserDrives`), named by the drive (a
`/` in it as `-`; two of one name get the drive id after it), and below it the drive's files, through the file services as
the user:

| Method | |
|---|---|
| PROPFIND | `list#Folder` and `get#ResourceInfo`: depth 0 or 1 (infinity is 1); size, type, modified, an entity tag of the version, the locks, the user's privileges |
| GET, HEAD | the file (one byte range), `If-None-Match`; a folder as a page of links |
| PUT | `upload#Resource`, replacing: a new version of a file that is there (one commit on a version-controlled drive), the quota checked; `If-Match` and `If-None-Match: *` |
| DELETE | `trash#Resource`: the drive's trash, restored from Files |
| MKCOL | `create#Folder` |
| MOVE, COPY | `rename#Resource`, `move#Resource`, `copy#Resource` (across drives a copy and a trash); `Overwrite: F` refuses a target that is there, else it goes to the trash first |
| PROPPATCH | answered and not kept, so Finder and Windows go on; the server's own properties are refused |
| LOCK, UNLOCK | exclusive write locks kept in the database (`ResourceLock`, so every member of a cluster holds them), up to an hour, on the file or folder (its resource location, `resource/locks.rs`), not the href: another user is refused (423), the owner is not. Every other writer keeps the lock too: the Files screens, SFTP drives and the drive services fail that one file ("locked by another user") and write the rest; a delete or move of a folder fails when something under it is locked |

An account from outside has no drive of its own, over WebDAV and SFTP too: it sees the drives shared with it, or none
([Files](../security/Attack-Surface-Files.md#an-account-from-outside)).

`.DS_Store`, `._name`, `Thumbs.db` and `desktop.ini` are taken and not kept. A records drive is read below its managers, by
the record visibility of its folder map.

### CalDAV and CardDAV

The adapter class has four services, called as the user, which check access themselves:

| Service | In | Out |
|---|---|---|
| `get#DavCollections` | `collectionId` (only that one) | `collectionList`: `collectionId`, `name`, `description`, `color`, `order`, `readOnly`, `ctag`, `components` (`VEVENT`, `VTODO`) |
| `get#DavObjects` | `collectionId`, `objectNameList`, `withData`, `componentType`, `start`, `end` (epoch millis) | `objectList`: `name`, `etag`, `data`, `componentType` |
| `put#DavObject` | `collectionId`, `objectName`, `data`, `ifMatch`, `ifNoneMatch` | `etag`, `created`, `status` (a refusal: 400, 403, 409, 412) |
| `delete#DavObject` | `collectionId`, `objectName`, `ifMatch` | `status` |

The server answers PROPFIND (with `getctag` and `getetag`), GET, PUT, DELETE and the REPORTs `calendar-multiget`,
`calendar-query` (a component and a time range), `addressbook-multiget` and `addressbook-query`; a client keeps in step by
the ctag and the entity tags (sync-collection is not served, and not offered). MKCALENDAR and a DELETE of a collection are
refused: collections are made in the app.

**Mantle's adapters.** CalDAV (`mantle.work.CalendarDavServices`): each calendar the user may view, not free/busy only (read
only below edit permission and for a subscription); an event series is one object with its changed instances, written as a
calendar object (no METHOD, the user's reminders as alarms) by the ICalendar tool from `get#EventIcsMaps`; a PUT goes
through `store#CalendarFeedEvents` by its UID, the name the client used kept in `CalendarWorkEffort.davName`, after a new
time of an event that holds a room or equipment is checked as a move in the app is (`check#ResourceBookings`: a clash with
another booking is refused with 409); a DELETE cancels the event, or only takes it out of the calendar when it is in
another. The **Tasks** collection (`tasks`, VTODO) is the user's assigned `WetTask` work efforts (completed ones for 30
days): a new to-do is `create#SimpleTask` assigned to the user, a change goes through `update#Task` (name, description,
priority, percent, start, due) and `set#TaskStatus` along the task's status flow (a move the flow has not, or completing a task
with open sub-tasks or blockers, is refused with 409; a reopened to-do goes to the first open status the flow
allows), and a delete ends the user's assignment. One time of a household's chore goes through the chores' own services
(`ChoreDav.js`): completed is Done and cancelled is Skip, when the to-do says it was pressed, open again is Undo, and a
delete is "I can't this time". What they refuse is a 409 and leaves nothing of the put when the client sent `If-Match`.
Without one it is a 204 with no entity tag, for a DELETE too: the to-do gets another tag for this user, and the client
reads at its next sync what is so (Tasks.org sends no `If-Match`, and an error ends its sync of the whole account). The
calendars that an app computes (`projected-<id>`, read only: `CalendarProjection`, each answered by its owner's service,
`define#ProjectionOwner`) are there while the user has them on in their calendar, those of HOME's apps for every household
the user is in, each with at most 1,000 events of the days that its owner answers a phone, whatever days are asked for. For
somebody in more than one household an event has the household's name after its title. When a part of one cannot be read, a
request for its events is a 409 and it is listed with an empty `getctag`, so the client keeps what it has and asks again; the
other calendars are answered. Not
carried: a to-do's alarms, attendees a client writes, and the instances a client removes from a series. CardDAV
(`mantle.party.ContactDavServices`): each contact book the user may view, as vCard 3.0 from `export#Contacts`; a personal
book is written (a new card a personal contact through `import#ContactRow`, a changed card replaces the names, the
emails, phones, addresses and websites, and a person's company and title, ORG and TITLE, which are the person's
`PrtContact` relationship to the organization and its `relationshipName`: only the relationship the card was made from
follows it (a person's other organizations stay), another company or none ends it, and an employee relationship to the
company is never changed by a card. A card stored otherwise than sent (its company's name in the stored case, the
person's next organization once the card left out its ORG) is answered with no ETag, so the client fetches it again;
the phone's client does. A deleted card leaves the book and is deleted when it is
in no other of the user's books), a shared book is read only. A department (ORG's second part, Android's
`Organization` department) has no Mantle field: the card's reading (`read#ContactRows`, as a contact import) folds it
into the title after a comma ("Engineer, Sales"), and the card comes back with it there; the card's UID and name are kept in `ContactBookParty.davUid` and `davName`. The entity
tags hash the rows each text is made of; the ctag the tags.

**PHOTO.** The vCard reader and writer are `moqui_lib::pim::vcard`, shared with the phone's client. A card's PHOTO reads
into `photo` (the base64), `photo.type` (image/jpeg, image/png, image/gif or image/webp), `photo.id` (the `X-MOQUI-ID`
parameter, the server's id of the photo) or `photo.uri` for a URI value: from 2.1 `PHOTO;JPEG;ENCODING=BASE64`, 3.0
`ENCODING=b;TYPE=` and `VALUE=uri`, and 4.0 `data:` and other URIs; a PHOTO over 1 MB of text is left out and the rest of
the card read. A contact map's `photo` (`{data, mediaType, id, uri}`, or the flat keys) is written as 3.0
`PHOTO;ENCODING=b;TYPE=PNG;X-MOQUI-ID=<id>:<base64>` or 4.0 `PHOTO;X-MOQUI-ID=<id>:data:image/png;base64,<base64>`, folded,
and a URI alone as `PHOTO;VALUE=uri:<uri>` or `PHOTO:<uri>`. Mantle keeps it as the party's newest PcntFaceImage
(plans/archive/Comms-Messaging2.md §4, PHOTO): a card carries its card.png (256 px, made when the photo is stored) or a JPEG,
PNG or GIF original of at most 512 KB, with `X-MOQUI-ID` its PartyContent id; the photo as served sent back, or any
URI, keeps it with the same tag; other base64 (JPEG, PNG, GIF or WebP, at most 512 KB) replaces it
(`store#CardPhoto`); a card with no PHOTO removes it.

## The phone's contacts sync

The Android app syncs the user's address books into the phone's contacts, both ways, with the server's CardDAV and a
password of its own (plans/archive/Comms-Messaging2.md §4; the phone's side is [Mobile-Client](../ui/Mobile-Client.md)).

- `/qapps/clientConfig` names the address-book home as `server.features.contacts = {addressBooksUrl}` when
  `get#SyncAddresses` answers `enabled` and an `addressBooksUrl` (a server with `dav-server` `contact-services`, which
  mr-mantle sets); without it the app offers no sync.
- `/qapps/contactsAppPassword` (POST, `replaceAppPasswordId`), to a device key's request alone (403 otherwise): without a
  sign-in in the last five minutes (`check#RecentAuth`; a device key keeps a re-authentication made in a request it signed)
  it answers 200 `{reasonCode: 'reauthRequired'}` and makes nothing, and `{reasonCode: 'unavailable'}` without contact
  books; else it revokes `replaceAppPasswordId` when that is a `carddav` password made for this request's device key (any
  other id is passed over) and makes a `carddav` password `forThisDevice`, named after the device ("Pixel · Phone
  contacts"): `{appPasswordId, password, username, addressBooksUrl}`. It calls `create#UserAppPassword` with authorization
  off, after its own `check#RecentAuth`: the service checks a recent sign-in (`require_recent_auth`) only when
  authorization is on, so the transition's check is the one that holds. A new device key has no recent sign-in, so the app
  re-authenticates first (`moqui.reauth`). `/qapps/revokeContactsAppPassword` (POST, `appPasswordId`) revokes it, likewise
  only a `carddav` password of this device key: `{revoked}`.
- The password is listed with the user's others and revoked there on its own; the phone's next sync gets 401. It ends with
  its device key (above).
- An address book the server no longer lists is asked for itself before the phone takes it away. When the server answers
  that it is not there (404), its group and contacts leave the phone, but for a contact edited on the phone and not sent
  yet, which goes up as a new card in the user's first writable book. On any other answer everything stays for the next
  sync.
- A change: `org.moqui.ui.NotificationServices.send#WebPush` with `kind` contactsChanged, `userIdList` and `loginKeyList`
  (the device keys that sync the book; required for this kind) pushes a data message of `kind` and `pushId` alone, sealed
  to the device's push keys as a notification is (`enc`), by FCM and UnifiedPush only (no browser), normal priority, an
  hour to live, collapse key `contactsChanged`. mr-mantle's contact feed sends it for the books' sync devices
  (the real-time DataFeed MantleContactDav, documents MantleContactCard and MantleContactBookShare;
  `ContactDavServices.notify#ContactSyncDevices`: the books' owner, share users and group members with a current
  carddav password whose device key is live). A deleted share, whose document names no user, wakes its user's or group's
  devices through the entity ECA `ContactBookShareDeleteSync`.
- A ring's push carries a phone leg's caller as `callerNumber` (E.164), and a chat push an outside sender's E.164
  number as `senderAddress`, each in the sealed or encrypted part only, so the app names and shows them from the phone's
  contacts.

## SFTP to the drives

A user with `SSH_SFTP` who logs in with a key or the account password gets `ssh-server` `sftp-root` as before. Any other
login to the SSH server (an app password whoever the user, a key, or the password of an account with no second factor)
gets the drives they may open, one folder each, named as in WebDAV (`moqui_dav::dav::files::tree`): a write is an upload
and a new version, a removal goes to the trash, a rename across folders or drives is a move. Each call logs the user in on
a request worker. `dav-server` `sftp-drives="false"` gives such a user no SFTP. A file open for writing is held in memory
until it is closed; the open files of one user hold at most `ssh-server` `sftp-max-file` over all of the user's channels,
and a connection has at most 8 session channels open.
