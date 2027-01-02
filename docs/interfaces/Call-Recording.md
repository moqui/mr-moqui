# Call recording

A call's host can record it. Recording is off until the deployment turns it on, every leg of the call gets a notice,
and only the host and the one who recorded it can play or download the files. The design is
[plans/archive/Comms-Framework.md](../../plans/archive/Comms-Framework.md) §5.4 "Recording", §6.4 and D-V5. Calls themselves are in
[WebRTC](WebRTC.md); the user guide is [Comms](../tools/Comms.md#calls).

- **Writers:** `crates/moqui-rtc/src/record/` (sans-IO): Ogg Opus, WebM VP8, and the recorder that cuts tracks into
  segments.
- **Recorder:** `crates/moqui-host/src/rtc/recorder.rs`, one thread per recording on the call's media node.
- **Services:** `org.moqui.call.CallRecordingServices` and `CallRecordings.js` (framework), with the model in the
  Recording block of `framework/entity/CallEntities.xml`.
- **Browser:** the Record button, indicator and notice in `m-call` (`webroot` `js/WebrootCall.js`), and the
  Transcript menu, a kept transcript's notice and the save dialog there and in the terminal's call screen
  (`Calls/CallTui.xml`); the Recordings
  screen in BasicComms Calls (`Calls/Recordings.xml`, `Recordings.qvue`, and `RecordingsTui.xml` for the terminal, which
  lists and deletes but neither plays nor exports).
- **Export:** `CallRecordings.js` (`export#Recording`) and the media module's `compose#Recording`
  ([Export and playback](#export-and-playback)).
- **Transcripts:** a recording's (a job of the transcripts' drain), a call's kept live for its hosts and a file's, saved
  to Knowledge or Files ([Transcripts](#transcripts)).

| Property | Default | |
| --- | --- | --- |
| `calls/transcript@ack-required` | `false` | Each leg must acknowledge that a transcript is kept; nothing is kept until every current leg has |
| `calls/transcript@prompt-audio`, `calls/transcript@prompt-text` | empty | What a phone leg hears after the transcript tone |
| `calls/assist@prompt-audio`, `calls/assist@prompt-text` | empty, "Assist is listening: the hosts, and the members they choose, can ask it by name" | What a phone leg hears after the Assist tones ([Assist listening](#the-notice-and-consent)) |
| `calls/transcript@max-file-mb` | `256` | The most of a file or a recording's segment speech to text reads into memory at once |
| `calls/transcript@workers` | `1` | The recordings transcribed at once by the transcripts' drain, and as many files |
| `calls/transcript@file-job-days` | `7` | How long a file's transcript, made and not saved, is kept for its requester |

## Turning it on

| Property | Default | |
| --- | --- | --- |
| `calls/recording@enabled` | `false` | Lets a call's host record it. Off: every start is refused (`recordingOff`) |
| `calls/recording@ack-required` | `false` | Each leg must acknowledge the notice; the recording pauses until every current leg has |
| `calls/recording@policy-revision` | `1` | Logged with each notice; change it when the policy's wording changes |
| `calls/recording@retention-days` | `90` | Recordings are deleted this long after they start; `0` keeps them |
| `calls/recording@queue-frames` | `4096` | Frames queued from the media thread to the recorder; a recorder further behind fails |
| `calls/recording@segment-mb`, `calls/recording@segment-minutes` | `64`, `30` | When a file is cut and the next segment starts |
| `calls/recording@max-mb` | `2048` | A recording's total; it stops there |
| `calls/recording@prompt-audio` | empty | A WAV file a phone leg hears after the recording tone ([SIP, Notices](SIP.md#notices)) |

The policy must meet the deployment's jurisdiction. The notice alone does not.

## What is recorded

During **Present this screen**, the recording omits the presentation. Members navigate in their own sessions, and the optional tab video goes only to guests. The other eligible call tracks are recorded as usual.

- **Each track**, as it was sent, with no transcoding: a leg's microphone and screen audio as Opus in Ogg, and its
  camera and screen share as VP8 in WebM. A simulcast track is recorded at its best layer that sent a keyframe: it
  moves up at a better layer's keyframe, and down when its layer is silent for a second. One file per track and
  segment. A WebM file starts at a keyframe, has a cluster at each keyframe, and Cues for seeking. Browsers send a
  keyframe only now and then unless asked, so while a video track waits for one (a start, a resume, a layer switch,
  a cut) the recorder asks the room's publishers for one, at most once a second.
- **The mixed audio** of the whole call: the mix-minus mixer's `all()` (the M0 `AudioRoom`, on a 20 ms tick), coded
  with `OpusEncoder`, as Opus in Ogg. A recording of kind `mixed` has only this; `perTrack` (the default) has both.
- **Timing** comes from each frame's RTP time. A gap (lost packets, a muted or stopped track) is a jump in the Ogg
  granule position or the WebM timestamp; no audio or video is made up to fill it.
- **Segments.** Pausing closes every open file, and resuming starts the next *period*. A file is also cut at the size or
  time cap. A segment row has its period, its order in the track (`segmentSeq`), and `startOffsetMs` from the start of
  its period, so a player puts the tracks of one period together. A period can be empty.
- **Not recorded:** a composited video of the call. Playback plays the tracks together in the browser; an export
  composes one afterwards ([Export and playback](#export-and-playback)). An end-to-end encrypted call cannot be recorded
  (`encrypted`).

## How it runs

1. `start#Recording` (the host's Record button) makes the `CallRecording`, logs the notice for every current leg, and
   tells the call's media node (`CallSession.mediaNodeId`) with `send#MediaControl`
   (`{action: 'recording', op: 'start', callRecordingId, kind, period, paused, maxBytes, notice}`) after the commit.
2. The media node starts a recorder thread. It takes every frame of the room through a bounded queue
   (`calls/recording@queue-frames`) and decodes the audio for the mix on its own thread, never on the media thread. It
   writes each file to a spool under `runtime/tmp/call-recording/`.
3. Each closed segment goes back through `store#RecordingSegment`, which streams the file with `store#RecordingFile` to
   `dbresource://moqui/call/recording/<callRecordingId>/<segment id>.ogg` (or `.webm`) and writes its track and segment
   rows. A leg that leaves (`TapEvent::Left`) closes its tracks.
4. `pause#`, `resume#` and `stop#Recording` send the same control (`op: pause | resume | stop`). The call's end stops
   the recording, and the last segments are stored. A control never shares the frames' bounded queue: it goes to the
   recorder on a channel of its own, which takes every one, and the notice it carries to the legs waits up to half a
   second for room in the media queue. One that still does not arrive (the recorder ended, the media node is gone) is
   logged with the recording's id.

**On an edge node** ([Edge-Node](../../plans/archive/Edge-Node.md) §5.4), the media node of a local node's calls, the recorder
runs there, and the rows and files are the local node's. Each closed segment is queued to the local node as an item of
the link's queue kind `callRecording`, with the file as the item's content (the spool file goes once queued), keyed by
the recording and the file's name; the recorder's end (`note#RecorderEnd`) goes in the same conversation, the
recording's id, so it never overtakes a segment. The local node's `CallRecordingServices.receive#EdgeRecording` (run
only for the queue, as `_edge_`) stores each with `store#RecordingSegment` from the queue's copy (`fromLocation`, which
`store#RecordingFile` takes only under `dbresource://moqui/edge/content/in/`). While the link is down they wait in the
edge node's queue, kept 14 days. An edge node's segments are at most 32 MiB (`conf/edge/MoquiEdgeConf.xml` sets
`calls/recording@segment-mb` 16), under the queue's 64 MiB content cap.

**Failure ends the recording, not the call.** A full queue, a file error or a store error stops the recorder: its
partial files are removed, and `note#RecorderEnd` marks the recording failed with `lastError`. Reaching
`calls/recording@max-mb` stops it with that as its text. Either way every leg is told the recording stopped, and the
call goes on.

**The drive quota.** A recording's stored files count toward the quota of its owner's personal drive (My files,
`ResourceDrive.quotaBytes`), with the drive's own files: the drive's usage (`get#DriveUsage`), uploads and copies into
it count them (`get#RecordingBytes`). A host whose drive is full cannot start a recording (`quotaFull`). One that
starts gets what is left as its recorder's limit (`maxBytes`), where it stops as at `calls/recording@max-mb`; and a
stored segment that fills the drive (its other files grew meanwhile) stops it, "the drive quota of its owner is full".
After each stored segment the recorder is told the room left (`op: limit`, `maxBytes`: what the recording stored and
what the drive has left after it; never above the limit it started with), so files added to the drive during the call
stop it within a segment. A drive with no quota limits nothing. The open segments may pass the quota by what the drive
gained since the last segment was stored, at most a segment of each track (`calls/recording@segment-mb`).

## Export and playback

With the media helper ([Media-Helper](Media-Helper.md), plans/archive/Media.md §2.4) a recording can be exported and played in
any browser. Without it (Lite, no helper installed, `media@enabled` false) both are refused `notAvailable` and the
Recordings screen offers the files to download.

- **Export video** (`export#Recording`, `exportKind` `video`): the helper's `compose` lays each period out in turn,
  the cameras in a grid, or with `layout` `screenLarge` (the screen's default) a screen share large and the cameras in a
  strip; each segment at its `startOffsetMs` plus the time inside its file; the name under each picture, and a person's
  card (their published avatar, else their initials on a colour, with the name) wherever they have no picture, never
  made-up frames; the mixed audio as the sound. Only people with a camera or a screen share have a tile: someone who
  only spoke is heard in the mix. More than 16 tiles at once is refused (`tooManyPeople`; export the sound instead),
  and so is a recording over 7 h 58 min (`tooLong`: a compose's time limit is three times its length and five minutes,
  at most a day). WebM (VP9, Opus) at 1280 x 720; MP4 (H.264, AAC) with `format` `mp4`
  only where the helper has them (`formatNotAvailable` otherwise). The server draws the names and cards as PNGs
  (moqui-host `src/media/cards.rs`, Atkinson Hyperlegible Next): the helper's FFmpeg has no text drawing.
- **Export audio** (`exportKind` `audio`): the mixed audio of the periods, one after another, as MP3 (M4A with `mp4`
  where the helper has AAC).
- **Who:** whoever may play the recording (its owner and the call's hosts); anyone else gets "not found". A recording
  still going is refused (`notAllowed`), and so is an account from outside, which has no drive of its own.
- **Where it goes:** the requester's personal drive (My files), folder `Call recordings`, as a file of their own (a
  name no file there has), streamed into the drive from the helper's job directory, counted against its quota, and
  indexed. An export that would not fit is refused before it starts (`quotaFull`, from what it is expected to take:
  1.5 Mbit/s of video, 160 kbit/s of audio), and its real size is checked against the room left before it is
  written.
- **Asynchronous:** `export#Recording` writes a waiting `CallRecordingExport` row and wakes the exports' drain after
  its commit (MediaServices `drain#RecordingExports`): one thread of the server that claims the waiting exports oldest
  first (`claim#RecordingExport`) and runs each (`run#RecordingExport`) on a framework thread of its own as its
  requester, at most `media@workers` at once, never on a service worker. An export waits at most a minute for a
  helper; when every helper is busy it waits again and the drain tries later. `compose#Recording` reports its
  progress to the row (`note#ExportProgress`) every two seconds. `get#RecordingExports` lists the user's exports with
  their state (pending, running, done, failed), progress and saved file; the Recordings screen polls it while one is
  being made and offers the saved file's download (`get#ExportFile`, its requester only). One whose requester's account
  was closed while it waited fails, and nothing is made. A user has one export
  waiting or running at a time, of any recording (`exportRunning`). Any failure marks the export failed with its
  reason and removes what it wrote; the hourly `expire#Recordings` fails an export that waited a day or ran past its
  time limit (a server stopped under it, `stale`) and wakes the drain for the exports still waiting.
- **Playback where Ogg Opus or VP8 does not play** (older Safari): the screen asks for each segment's `web-audio`
  (MP3) or `web-video` variant (`get#RecordingVariant`, the same access, made on demand by `get#MediaVariant` and
  kept); where that fails too (no helper, or a browser that plays neither VP9 nor the helper's MP4) the page says so
  and offers the downloads.

## The notice and consent

- Every leg gets the notice: the legs in the call when it starts, and each leg that joins later (`bind#Connection` tells
  the recording, `note#CallChange`). Each notice is a `CallNoticeConsent` row of kind `CnkRecording`: the leg, the scope, the policy
  revision, the time and the method (`CnmWeb`, or `CnmVoice` for a phone).
- Browser and guest legs get an `rtc` frame on their socket, sent by the media node to every leg of the room and again
  to a leg right after it joins:

  ```json
  {"rtc": "recording", "callSessionId": "...", "callLegId": "...", "callRecordingId": "...",
   "state": "recording", "pauseReason": null, "kind": "perTrack", "ackRequired": false, "policyRevision": "1"}
  ```

  `state` is `recording`, `paused`, `stopped` or `failed`; `pauseReason` is `user` (the host paused it), `ack` (a leg has
  not acknowledged) or `withdrawn` (a leg withdrew). The page shows the indicator to everyone, the lobby too
  (`get#RecordingState`).
- Phone legs (phone numbers, and SIP devices later) get the notice through `notify#LegRecording` as a prompt that their
  SIP engine plays over what the phone hears (`VoiceServices.notify#PhoneLeg`, [SIP, Notices](SIP.md#notices)): a
  1400 Hz tone, then the audio that `calls/recording@prompt-audio` names, if any. A phone that answers later hears it
  when it answers: a late joiner, and a leg that joins by a transfer, an added number or a merge (V5,
  [SIP, Transfer and merge](SIP.md#transfer-and-merge)); a browser leg that joins that way gets its frame when it binds.
- **A phone acknowledges by pressing 1.** Under `calls/recording@ack-required` its tone plays twice, which asks for the
  key; set `calls/recording@prompt-audio` to a recording that says so ("This call is recorded. Press 1 to accept, or hang
  up."). The key comes back as the phone's DTMF (`note#PhoneLeg`), and `ack#LegRecordingNotice` logs it in the leg's
  `CallNoticeConsent` with the method `CamDtmf`. A 1 at any other time is the call's own key. A phone withdraws by
  hanging up: its leg leaves, and no longer holds the recording.
- **Assist listening** (plans/archive/Machine-Learning.md §2.8, [Assist in calls](../ai/Assist.md#assist-in-calls)) is a
  phone prompt of its own, though it asks for no key: three rising tones (900, 1200, 1500 Hz), then the audio
  `calls/assist@prompt-audio` names or else `calls/assist@prompt-text` spoken (Prompts from text, [SIP,
  Notices](SIP.md#notices)). Every phone leg hears it when a host lets Assist listen, after the captions' prompt when
  the captions came on with it, and a phone that answers while Assist listens hears both; each is logged in the leg's
  `CallCaptionsNotice` (`assist` Y, `assistStartedDate`, `phonePrompts`), and Assist turned off and on again is heard
  again. Staying on the call is all it asks.
- **One key, one notice.** When the recording's notice and a kept transcript's ([Transcripts](#transcripts)) both wait
  for a phone's 1, a 1 answers only the one, of the notices that ask for a key, whose prompt it heard last (by the
  notices' `noticeDate`; the recording's when both came at once), and the other's prompt plays again, so the caller
  always knows what the next 1 answers. A caller who presses 1 once to the last tone heard never accepts a notice they
  did not hear just then.
- Staying on the call after the notice is consent. With `calls/recording@ack-required`, the recording pauses while any
  current leg has not acknowledged (`ack#RecordingNotice`, the Acknowledge button); the host's own leg counts as
  acknowledged when they start it. Any leg can withdraw (`withdraw#RecordingConsent`), which pauses the recording while
  it is in the call; acknowledging again takes it back, for a recording or a transcript at most 5 times in 10 minutes
  for one person (`tooManyChanges`, and it stays paused meanwhile), while a withdrawal is always taken. A leg that
  leaves no longer holds the recording. Resuming always starts a new period.
- **A withdrawal holds for its party.** A rejoin, a reconnect or a move to another device (`move#Call`) is a new leg of
  the same participant, and a phone that calls back has the same number: such a leg's notice starts withdrawn when its
  party's latest answer on another leg was a withdrawal, so the recording stays paused until that person consents
  again.
- **An acknowledgement holds while its person is in the call.** A browser leg that joins beside one of the same participant (a
  second tab, or a move to another device) starts with the acknowledgement given there, and the recording goes on. Its row has
  that answer's time and method, so `ackDate` is before `noticeDate`. Who left with every leg and comes back is asked again, and so
  is every phone.
- The history stays. A withdrawal sets the leg's `withdrawnDate` and keeps its acknowledgement; acknowledging again
  first copies that acknowledgement and its withdrawal to a `CallNoticeConsentHistory` row, so every answer a leg gave
  is kept, deleted only with the recording.

## Who may do what

- **Record** (start, pause, resume, stop): a host of the call, that is its starter, or the owner of the call link it
  was opened by.
- **Play, download and list:** the one who recorded it and the call's hosts. `find#Recordings` lists only those, and
  `get#RecordingFile` serves one segment by its id; anyone else gets "not found" for the same id. A guest is told the
  call is being recorded before joining and while waiting in the lobby (`check#CallLinkToken` and `get#GuestState`
  answer `recording`: its state and whether acknowledgement is required, nothing else), and gets the rest once let in. No route serves the
  `dbresource://` locations to users, and an app's record links (BOSS) go through these services and never widen this.
- **Export:** whoever may play it, to their own Files ([Export and playback](#export-and-playback)).
- **Delete:** the one who recorded it, once it is not going (`delete#Recording`): its files and rows, its transcripts
  (`CallTranscript`), its playback variants and its exports too; an export still being made is cancelled (its next
  progress report finds its row gone), and so is a transcript job being made. A file already exported to someone's Files, and a transcript already saved to
  Knowledge or Files ([Transcripts](#transcripts)), stays theirs, and the delete dialog says so.
- **Transcribe:** whoever may play it, once it is not going ([Transcripts](#transcripts)).
- **Acknowledge or withdraw:** each leg for itself; a guest by the credential of its page.

## Retention and recovery

The job `expire_Recordings_hourly` (`expire#Recordings`) deletes recordings past `retentionUntilDate`, files and rows,
with their transcripts, variants and exports as a delete does. It also recovers: an export or a transcript job that will
not end fails (`stale`); a recording still marked going whose call ended or whose media node stopped or restarted since it
began fails ("the recorder stopped"), a segment that was not stored is removed with any partial file, and files under the recordings' root that no
recording row names (an upload whose rows rolled back) are deleted. Each item runs on its own, and one that fails is
logged.

## Transcripts

A call's transcript goes to Knowledge or Files, private to the one who saves it
([Machine-Learning](../../plans/archive/Machine-Learning.md) §2.9, D7, D8, D20, D36). The policy is
`org.moqui.call.CallCaptionServices` (the live transcript, `CallCaptions.js`) and `org.moqui.call.CallTranscriptServices`
(the document, the recording's and the file's jobs and the saves, `CallTranscripts.js`). A call that a
[guarded account](../ai/Guarded-Accounts.md) was in has no transcript of its recording and no summary (`guardedInCall`); the
recording itself is made and played as any.

- **Kept live, for the hosts.** A host turns on Keep a transcript in the call (`start#CallTranscript`, the Transcript
  button's menu), or the call's room keeps one from its start (`ChatRoom.keepCallTranscript`, `set#RoomCallTranscript`
  by an owner or moderator: when a host's leg binds, once in the call). It runs the captions
  ([WebRTC, Captions](WebRTC.md#captions)) with the media node keeping each caption (`startCaptions` with `keep`).
  `store#CallTranscript` decides for each caption again: it is the transcript's (`CallTranscript.transcriptStartedDate`)
  only while the transcript is kept and that leg allows it now (noticed, not withdrawn, acknowledged under
  `calls/transcript@ack-required`), which also holds a media node that missed a `keep: false`. A caption kept by
  `calls/captions@store` alone has no `transcriptStartedDate` and is never in a transcript. `stop#CallTranscript` (a
  host) stops keeping it and leaves the captions on; stopping the captions stops it too.
- **Its notice and consent are the recording's** (D7). Every leg is told that the call's hosts keep a transcript and
  which host turned it on: the captions' notice frame carries `transcript` (`{keptBy, keptByUserId, ackRequired, state:
  kept | paused, pauseReason: ack | withdrawn}`), and each leg's notice is a `CallNoticeConsent` row of kind `CnkTranscript` (the method
  `CnmWeb` or `CnmVoice`), a late joiner's when it binds (`note#TranscriptChange`). A phone hears the transcript tone
  (1100 Hz), twice under `calls/transcript@ack-required`, then `calls/transcript@prompt-audio` or `prompt-text`; pressing
  1 acknowledges (`ack#LegTranscriptNotice`, `CamDtmf`; with the recording's notice waiting too, only the one heard last,
  [One key, one notice](#the-notice-and-consent)). Under `calls/transcript@ack-required` nothing is kept while a
  current leg has not acknowledged (`ack#TranscriptNotice`); any leg withdraws (`withdraw#TranscriptConsent`), which
  stops the keeping while it is in the call, and acknowledges again, the earlier answer kept as a
  `CallNoticeConsentHistory` row. A withdrawal holds for its party: a new leg of the same participant or phone
  number starts withdrawn (a rejoin, a reconnect, `move#Call`), and an acknowledgement for a tab beside the one it was given in, as
  for a recording. The host's own leg has acknowledged when they turn it on.
  A guest answers by its page's credential. The terminal's call screen (`Calls/CallTui.xml`) has the same: the notice
  with Acknowledge (or Consent again) and Withdraw consent for everyone in the call, and for a host the Transcript menu
  (Keep a transcript, Stop keeping the transcript, Save the transcript), with the same services.
- **Made from a recording.** Transcribe on a recording (`transcribe#Recording`, whoever may play it, once it stopped)
  asks for a job of the transcripts' drain, as an export is ([Export and playback](#export-and-playback)): the
  recording's `transcriptStatusId` is `CrxPending`, and after the commit `drain#RecordingTranscripts` wakes one thread
  of the server that claims the waiting jobs oldest first (`claim#RecordingTranscript`) and runs each
  (`run#RecordingTranscript`) on a framework thread of its own as its requester, at most `calls/transcript@workers` at
  once, never on a service worker. One job at a time for a recording (`transcribeRunning`). The job runs speech to text
  on each leg's own Ogg Opus track with the batch binding (`SpeechServices.transcribe#Audio` with `turns`): each segment
  decoded on its own timeline (a recorder's gap is silence), cut into stretches of speech by level (moqui-audio
  `stretches`, at most 30 s), and each stretch transcribed with its time; its progress (`transcriptProgress`) is noted
  after each segment. The turns of all tracks are merged by time, at their period's start plus the segment's
  `startOffsetMs`; the speaker is the track's person, no diarization (D36). A recording of the mixed audio only is
  transcribed as one voice. The rows carry `callRecordingId` and `offsetMs`, replace any made before, and go with the
  recording ([Retention and recovery](#retention-and-recovery)). A segment that fails is logged and counted
  (`transcriptFailedCount`); a refusal that holds for all (no model, the quota) fails the job (`CrxFailed`, with its
  reason). A recording with no speech is done with no turns, and its document says nothing was said. The Recordings
  screen polls `get#RecordingTranscript` while a job waits or runs, shows its progress, and opens the save dialog when
  it is done; the hourly `expire#Recordings` fails a job that waited a day or ran past three times the recording's
  length and half an hour (`stale`) and wakes the drain for the jobs still waiting.
- **Made from a file.** Transcribe on an audio or video file in Files (`transcribe#File`, whoever may view it) does the
  same for one voice, as a job too: a `CallFileTranscript` row (its requester, `driveId`, `path`, status, progress)
  that the files' transcripts' drain (`drain#FileTranscripts`, woken after the commit; `claim#FileTranscript`,
  `run#FileTranscript` as the requester, at most `calls/transcript@workers` at once) makes, so no request waits on the
  model and leaving the page loses nothing. A user has one waiting or running at a time: a second is refused
  `transcribeRunning` (counted under a lock on their account row), and one is refused at once when no speech to text
  model is set up. The job reads a WAV or Ogg Opus file in process; any other goes through the media helper
  (`SpeechServices.prepare#SpeechAudio`: `phone-wav` at 16 kHz into `runtime/tmp/speech-audio`, removed after; the
  helper busy puts the job back to wait); with no helper it fails `notAvailable`. A file's type is told from its first
  bytes and its size from its stat: what speech to text reads into memory is at most `calls/transcript@max-file-mb`, so
  a larger WAV or Ogg Opus goes through the helper too, its WAV cut at the length that fits, and with no helper it fails
  `tooLarge` (as `transcribe#Audio` with `turns` refuses any audio over it). Its progress is the part of the sound
  transcribed: `transcribe#Audio` tells its `progressService` (`note#FileTranscriptProgress`) before the first stretch
  and then every two seconds, and stops (`canceled`) when that answers the job is gone. A job that fails keeps its
  `reasonCode` (and the raw `errorText` for the log); one done keeps its document, title and counts until its requester
  saves it (`save#Transcript` with `fileTranscriptId` takes the document and deletes the job) or discards it
  (`discard#FileTranscript`, which also stops a running one), or `calls/transcript@file-job-days` after it ended, when
  the hourly `expire#Recordings` (`expire#FileTranscripts`) deletes it; that also fails a job that waited or ran past a
  day (`stale`) and wakes the drain for those waiting. `get#FileTranscript` shows a job to its requester only (by id,
  or their latest), without the document; anyone else gets `notFound`. The Files screen (mr-boss `Commons/Files`)
  starts it, polls it with its progress, opens the save dialog when it is done, and shows the job again when the page
  is opened later.
- **Made from a video of HOME's Media.** **Write down what is said**, on the page of a video, is the same job with
  `mediaItemId` in place of `driveId` and `path`. It is for who may give the video to a model, which mr-mantle's
  `get#VideoForAssist` answers and the job asks again as it runs: from their own library or their household's, never
  through a share. `get#FileTranscript` with `mediaItemId` is the user's latest job of that video.
- **The document** (Markdown): its title, the call (or file), room, date, duration and people, optionally a summary,
  decisions and action items, then the turns as `hh:mm:ss Name: text`, each its own paragraph
  (`get#TranscriptDocument`). The summary is the host's choice in the save dialog, off by default, by the `summarize`
  binding; when that model is not local, `save#Transcript` refuses it (`summaryNotLocal`) until the dialog has told the
  host where the transcript goes (`summaryNoticeSeen`). `get#TranscriptDocument` with `summary` gives the summary alone
  (`summaryText`) under the same rules, for an app that files a call's summary on a record (mr-boss Sales' Log call).
- **Saved** where the host picks (`save#Transcript`): a page in a Knowledge space by `update#WikiPage` (by default
  their private notes space, `ensure#UserNotesSpace`, made by the first save into it; the dialog's
  `get#TranscriptOptions` only names it), or a Markdown file by `save#Text` (by default `Calls/<date> <room>.md` of
  their personal drive; another drive only one they may write, `notFound` otherwise before any of its paths is looked
  at); a name taken gets " (2)". It is private to them until they share it through the space's or the file's own
  sharing, counts against the drive's quota, and is indexed as any page or file. A live transcript is saved in the
  call (the Transcript menu) or after it: History in Calls shows Transcript for an ended call that kept one, which
  opens the call's page with Save the transcript (`get#Call`'s `transcriptSavable`), while its rows are kept. An account from
  outside has neither notes nor files of its own, so it is told that it cannot keep one (`notAllowed`).
- **Who.** A live transcript is the call's hosts' (D8): its admitted hosts and the owner of the call link it was opened
  by; a recording's, whoever may play it; a file's, whoever may view it. Anyone else gets "not found"; a call that kept
  no transcript, `notKept`.
- **Retention** (D20). Rows from live captions, a transcript's or `calls/captions@store`'s, expire by
  `calls/captions@retention-days` (`expire#Recordings`; a chat voice note's go with its file, never by this); a
  recording's go with it. A saved document is its owner's: deleting the recording, or the rows expiring, leaves it, and
  the save dialog says so.
- **Refused** in an end-to-end encrypted call (`encrypted`), as captions are; a room whose calls are encrypted cannot
  keep transcripts.

## Tests

- `cargo test -p moqui-rtc record::`: valid Ogg pages and CRCs, granule positions with gaps, a WebM that parses, and
  segments at pauses and caps.
- `cargo test -p moqui-host --lib rtc::recorder`: the recorder with frames in memory, its failure and clean-up.
- `cargo test -p moqui-host --test it rtc::`: a short recorded call on a real server, with its tracks, segments, files
  and the mixed audio.
- `cargo test -p moqui-host --lib rtc::recorder::tests::pause_and_resume_are_never_dropped`: 201 controls waiting for
  a busy recorder, none dropped.
- `./moq test framework --spec CallRecording`: the policy, the notice per leg (a late joiner too), the acknowledgement
  and withdrawal pauses with every earlier answer kept as history, access, retention, a recorder failure, the drive
  quota (a segment that fills it stops the recording, a full drive refuses a start that records once there is room),
  and recovery after a media node restart, and an edge node's segment and end through the queue (only for `_edge_`, from
  the queue's copy only).
- `cargo test -p moqui-host --test it edge_call`: a call recorded on an edge node, its segments stored on the local node.
- `./moq test basic-comms --spec BasicCommsCalls`: the Recordings screen and its file transition, and the terminal's
  call screen with a kept transcript (its notice, the Transcript menu and the save dialog; withdraw, consent again,
  save to Knowledge and stop through its transitions).
- `./moq test framework --spec RecordingExport`: an export's access (owner and host, others "not found"), the quota
  refusal, no helper (export and playback variant `notAvailable`), `compose#Recording` only for an internal caller, and
  the delete (exports removed, a saved file kept). `cargo test -p moqui-host --lib media::compose` and `media::cards`:
  the helper's request from a recording and the names and cards drawn.
- `./moq test framework --spec CallTranscript` (the fake engine, no model downloaded): a kept transcript's notice per
  leg, the acknowledgement and the withdrawal with the history kept, a phone's key 1; a caption the transcript's only
  while its leg allows it (`calls/captions@store` never makes one), a withdrawal holding for the person's next leg (the
  recording's too), one key 1 answering only the notice heard last; a room's own setting, an encrypted call refused; the
  document of the transcript's captions only and its access; a recording's two legs merged by a job, one job at a time,
  a recording with no speech saved, the rows going with the recording; the saves to Knowledge and Files, private, the
  options a read, a drive the host may not write refused; the summary off by default and refused until told when not
  local; an ended call's transcript saved from its history; a file's transcript as its requester's job, WAV and Ogg Opus
  in process, another format failed without a helper, one over `calls/transcript@max-file-mb` failed, one at a time for
  a user, saved from the job (the job then gone), another user's job not found, its progress told by speech to text and
  a discarded one stopped, stale and expired jobs; a voice note's transcript past the captions' retention. `cargo test -p moqui-audio` (`stretches`, `ogg` timed decode), `cargo test -p moqui-host --lib
  speech_audio` (the helper's route and the byte cap, on a fake helper) and `rtc::captions` (the media node keeping
  rows while a transcript is kept).
- `./moq accept framework --spec CallTranscriptSaved` (acceptance, the real Qwen3 models at `ml@models-location`, which
  an acceptance run resolves against the checkout's runtime; reported skipped without them): a two-person recording
  transcribed by the job, and its transcript saved to Files and to Knowledge, private.
- `./moq accept basic-comms --spec RecordingExportWalk` (acceptance, the real helper and Chromium): a three-person
  recording with a screen share exported to WebM from the Recordings screen, played, and measured (tiles, cards in a
  gap, the share large, the drift between sound and picture).
