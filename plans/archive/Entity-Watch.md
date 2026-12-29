# Entity Watch: change notices and co-editing for any record

Archived 2026-12-27, built; approved 2026-12-24. How it works is in the guide, [Entity-Watch](../../docs/logic/Entity-Watch.md), which wins
over this text; what is left is in [Remaining-Work](../Remaining-Work.md#entity-watch), what is for after 0.1.0 in
[Future-Plans](../Future-Plans.md#entity-watch), the checks nobody has made in [Testing-Needed](../Testing-Needed.md#entity-watch). The phases
are in [Phases](#phases), what differs from the design in [As built](#as-built), numbers in [Measured](#measured).

## Context

Today two people with the same order open learn nothing of each other until a save is refused, or silently overwrites. Entity Watch keeps
a registry of the records each open screen shows, tells the tabs that show a record when it changes, says who else has it open, and lets
them edit one form together. The version checks some services already do stay as a second layer.

### Decided (2026-12-24)

- **Entities:** watch all but `cache="true"`, `use="configuration"` and `use="logging"` (about 1,130). A new entity attribute `watch` overrides.
- **Change notice:** movable, does not block typing, always asks (Apply or Later). List rows get only a Refresh chip.
- **Co-edit save:** one shared draft. Anyone's Save saves all of it, as that person.
- **Knowledge:** readers stay readers and see who is there. When someone edits, those who may edit join and the others see live text.

### Limits, and why

- **A notice appears only when what the page shows has changed.** Screens read far more than they show, so the tab first checks quietly.
- **The 15 minutes stay absolute per entry**, but a tab in use reads again shortly before and so registers anew. An idle tab lapses and checks on return.
- **A username that is an email address is not shown** across organizations ("someone in another organization" instead). Chat location already has this rule.
- **The shared draft holds only the record's own fields.** The task form also has a private note and the person's own hours; sharing those would show the note and log one person's time as another's.
- **Not every form co-edits from the start.** It works by itself where a form's fields match its record, and is declared on the main edit forms. Most forms take script-built values.
- **New rows:** a line added to an open order is noticed (its owner counts as changed). A new row that would match some list's filter is not.
- **Later, not now:** the plain html client, drive text files.

## Design

### 1. Registry (`crates/moqui-entity/src/entity/watch/`, one per `EntityFacade`)

| Part | Structure |
|---|---|
| Record key | 64-bit SipHash of the entity's full name and its key values, with one hash key for the whole cluster. The values are not stored: a collision costs a needless check, never a missed change |
| Normal form of key values | The field's Java type, the timestamp digits the database keeps (`stored_timestamp` in `cache.rs`), decimals without trailing zeros; one function for reads, writes and the API |
| Index | 16 shards, hash to `{set: u32, entity: u32}`, overflow list for more watchers. The entity `u32` is local to the process, for counts and labels |
| Watch set | One per load of a screen part: tab, scope, load, expiry, `Box<[u64]>`, focus records, forms |
| Tab | Keyed by (user, tab id): credential (session id or login key hash, as `notws.rs` `Credential`), socket, visible, last live frame, sets |

- About 40 to 50 MB for 1M watches in 10k tabs by calculation (string keys: about 670 MB). P1 measures it.
- **Conf** `entity-facade/entity-watch`, all live: `enabled="true"`, `expire-minutes="15"`, `max-records=""` (empty: 1% of the memory limit, 50,000 to 2,000,000),
  `max-user-percent="10"`, `max-tab-records="2000"`, `max-user-tabs="50"`, `max-find-rows="250"`, `co-edit="true"`. At the total limit the user with the most watches loses their oldest.
- **API:** Rust `watch_records`, `watchers_of`, `listen`, `clear_tab|scope|session|login_key|user|all`; in scripts `ec.entity.watchRecord(name, pk, {focus})`, `noteChanged(name, pk, fields)`
  for code that writes with its own SQL, `getWatchers`, `clearWatches`.
- **Entity attribute** `watch`: `true`, `changes` (never who is viewing), `false`. Visits, sessions, notifications and read marks become `false`.

### 2. Reading: the watch flag

- A flag with a drop guard for the request's own render, `/actions` transitions, and GET or `read-only` transitions, only with a tab header, a signed-in user and a browser
  origin. The set is registered when the render or streamed answer is complete.
- Off for exports, emails, nested and agent renders, presenter and picture sessions, sims, filter and authorization reads, internal probes.
- Hooks in `find.rs`: `rows_to_values`, `read_raw`, `before_query` (before rows are cut to the selected fields) and **`cached_list`**, since many watched entities are read
  through the cache; and `PreparedView::row` in `query_rest.rs`.
- **Key columns** are added to a partial select after its order is worked out and dropped again. For a view, only for members the find already joins (`used_members`,
  `moqui-db/src/sql/view.rs:820`): one more joined member would change the rows. Distinct and aggregate finds are not watched.
- **Focus records** are what a screen is about: the record of a rendered `<context record-entity>` or form, or an explicit `watchRecord(…, {focus: true})` after the
  screen's own checks. Never from a request parameter: a refused screen has read the row too. A new `viewers` attribute on `<context>` turns viewers off per record (HR cases, confidential issues).

### 3. Writing: from commit to tab

1. With no tab open, one relaxed atomic load per write.
2. Else, after `on_write_shared`, `on_delete_keys` and `on_create_rows` (so the cache is cleared first), the write keeps only hash, entity and changed field names, never the values.
   Origin (user, tab, co-edited document) is taken at the first write. Over 5,000 records a frame falls back to "entity changed, check". Nothing is kept in a sim.
3. A created or deleted row also counts as a change of its owner: the records its `filter-through` relationships name, else the one whose key leads its own; only when the row's own entity has `watch="true"`.
4. After commit (at once for an autocommit write): into a ring of recent changes, then the index. A rollback drops the list.
5. A host task merges per tab every half second and sends. The saving tab is told "own", takes the new state quietly and shows nothing. The user's other tabs say "you, in another tab".

**No change falls between a read and its registration:** a set goes into the index first and is then compared with the ring from its start number; a start older than the ring
counts as changed; a frame opened before any tab was open reports its entities at its end; a find on a replica compares from 30 seconds earlier.

### 4. Tab, scope and socket (`crates/moqui-host/src/notws/watch.rs`)

- A random tab id per page load. `X-Moqui-Tab: <tab>;<member>;<scope>;<load>` through one helper used by `moqui.request`, `m-form`'s own fetch and the other direct posts,
  to the page's own origin only (no CORS change). Scope and load only on loads of screens, containers, dialogs, static lists and a `.qvue`'s own GETs; option lookups and polling carry the tab alone.
- A scope is one screen level, container, dialog or static list. A `.qvue` GET is a sub-scope of its own (longest matching screen path plus transition), so one answer replaces only its own set.
- The socket sends `{watch: "live", tab, visible, scopes, upTo}` after each navigation, mount, unmount and reopen. The server drops the other sets, refuses a late one, and
  **answers with the scopes it does not hold**, which the tab then checks. An evicted set is reported the same way. This covers restarts and reconnects.
- The client also retries its socket on return to the tab and on input (today it gives up after six tries).
- **Cleared** at logout, forced end, absolute and idle expiry (`expire_idle`, separately), key revocation, and `SESSION_END`; re-keyed only when it says `follows` (Login as must clear). A socket closed for its credential clears at once, any other after 60 seconds.
- **Cluster:** topic `entity-watch`, one joined message per member each half second, with its own queue bound; past it one "check everything" instead of the dirty mark that
  clears all caches. Sets go to the member named in the header. `recover_missed` tells the tabs to check.
- **No record values are pushed.** A frame has scopes, and only for focus records who changed it and the names of fields the tab's own forms show. Never a name to an external user.

### 5. In the browser (new `WebrootWatch.js`; hooks in `MoquiLib.js`, `WebrootVue.qvt.js`)

- **Check:** the tab repeats the scope's GET and compares. It is marked as a check: it runs in the firm read fence Assist's requests use (`screen/mod.rs:500`), reads one-time session values without
  taking them, reads the primary database, and does not count at the tarpit but has a limit per user of its own. A render that took a one-time value (recovery codes) is never checked or applied.
- **Compare** leaves out hidden field values (stamps, random operation keys) and elements marked volatile. Texts of how long ago something was are left out by their words, in the viewer's language too, so no lint is needed.
- **Load:** one check at a time per tab, spread by the number of tabs told, slowing to 5, 15 and 60 seconds per scope while changes go on, only while visible and in use.
- **Notice:** a `WebrootFloats.js` window updated in place (never `open` or `focus` again), a bottom banner where `canFloat()` is false, a strip inside a dialog. `role="status"`.
- **Apply** uses the checked answer and merges in `m-form.created()`:
  - Only what the user typed counts as changed; what widgets set on mount or from a parent drop-down does not. A form takes its saved values as its base after a good save.
  - Untouched and hidden fields take the new value. Both changed: a dialog with mine, theirs or edit.
  - Rows are matched by record key, never by position; a typed row that is gone is shown, not merged. List page, sort, focus and caret are kept.
  - While a dialog opened from the scope is up, the page's Apply waits for it. Typed text that cannot be carried (an open in-place editor, a chatter note) is named, and Apply waits.
- A `.qvue` screen asks to be told with `moqui.watch.follow` (in place of an `entityChanged()` the shell would call); Knowledge, Notes and Chatter do.
- Worked out in the client, with no change of the markup: which fields no control shows (none is bound to them), and a row's record (its values no control shows, without the stamps).
- **Preference** `ENTITY_WATCH`: on by default, a switch in the Appearance dialog, settable per group. Off: no tab id, so no notices and not shown to others.

### 6. Who else is here

- Tabs whose sockets are live and visible and share a focus record see each other: up to 10 names and a count, "editing" when something was typed.
- **Names per recipient:** full name and username within the same organization (sharing a top-level internal one, the rule in `PartyReach.js`) and for administrators, else the
  username as above. A new provider hook `same-organization` runs as the recipient with authorization on; a failure means "not the same"; with no provider at all, everyone is the same.
- External users see no one and are shown to no one. Someone set to Invisible in chat is left out; between two people of whom one blocked the other there is no chat button.
- **Chat** with one person or all: `WatchServices.open#CoEditChat` takes only a form or document the caller is in now, reads the people from the server's room, runs with authorization on,
  and uses the direct chat, a members-only record room where the record type has one, else a private room. Needs a "show this room" event in the chat panel.

### 7. Editing a form together

**Direct messages or Yjs?** Message size is about equal (150 to 200 bytes). For short fields a CRDT is worse: two people setting one select are settled by client id, not by who was last,
and merged digits make a wrong number. So short fields use **direct messages ordered by the server**, with the other person's focus shown (never a lock), and
**plain text areas are merged**: the browser sends what was changed and the version it was changed in, and the server puts it where that is by now (`form/long.rs`). The servers of a
cluster hold the text as a `Y.Text` (`yrs`) and send each other its updates; the browser needs no Yjs for it.

- **Form key:** screen location, form name, and record. Given only when a visible editable field has the record's field name and value, or `co-edit` on the form names the
  record (and `co-edit="false"` on a field leaves it out). "Add" forms get none. P6 declares it on the main BOSS and Marble edit forms (task, order, customer, product, invoice, request, project).
- **The server keeps, per tab and key, the fields rendered enabled and editable.** It takes a value only for those and sends it only to tabs that also have the field editable. A disabled form
  only watches. Hidden, display, file, password, `encrypt` and `ai-opt-out` fields never enter a draft.
- **Room** (`crates/moqui-collab/src/form.rs`, in memory) with the controls of `notws/collab.rs`, not of CalcGrid, as it carries values: access asked again each minute, checks at send time, limits for joins, updates, value size, fields and rooms.
- **Values travel in one form** (instants as epoch ms, plain numbers), as two people may differ in time zone and locale.
- **Save** names the fields and versions it posted; only those leave the draft, later typing stays over the new version. The save lock ends by timeout or when the saver's socket closes.
- **Cluster:** drafts go on a second topic, never over the NOTIFY transport, which may store them; there co-editing works within one member.

### 8. Documents

- **Knowledge:** the page declares its focus record, so readers see each other without joining the document. "Someone edits" means an update in the last two minutes.
  Save and Done keep a person out until a new edit; an auto-joined person who typed nothing leaves when edits stop; no switch while a reader has typed something (a "See it live" button instead); idle joiners do not hold back the saved version.
- **CalcGrid, boards, Notes** co-edit by default already. All get the naming rule. Each declares its record, so the window of section 6 shows who is there, who edits and the chat; no component of its own is needed for it.
- A document's own saves carry its key as origin, so its editors are not told.
- Fixed on the way: `m-coedit` ignores a change of edit rights; an editor joining on another cluster member does not see those already there.

## Agents and the terminal

P1 to P8 are for people at a browser. These phases let AI agents and the terminal client take part. The case they are measured by: several agents, on this server and outside
it, work on one plan. Each edits the page live, is told when another agent or a person changed it, and sleeps in between without holding a worker or a connection.

### What stands in the way today

- **Nothing can wait for a change.** News go to browser tabs with a socket. A run can pause for a terminal command or its workers, not for a record or a document.
- **Agents of one user are one person.** A change says which user made it, not which agent. "Not my own edit" by user would hide the others' edits.
- **A saved page is minutes behind.** A page edited together becomes a version when its editors leave, or after two minutes with no edit; in a git space only then. Agents read the saved page.
- **An agent's save can be lost.** `update#WikiPage` on a page people have open is written over by the next save of the open document, with no error to either side. In a space on plain
  files it is not even in a history.

### 9. The `watch` tool

One tool for records and documents (`crates/moqui-llm/src/tools/watch.rs`), found with `find_tools` and pinned by an agent's tool policy where it should always be there: it does not fit
the tool budget of every agent. It changes nothing but its own rows, so it asks for no approval.

| `action` | Does |
|---|---|
| `start` | Watches a `page` (or board), a `sheet`, a screen `path`, or a record (`entity`, `id`) on a screen or by itself. Optional: `hours`, `wake`. The same target again answers the watch there is |
| `wait` | Until one of the conversation's watches has news, `minutes` at most |
| `list` | The conversation's watches, and what each has that was not told |
| `stop` | Ends one or all |

- **What is told:** what changed, who changed it, when, how many edits; of a page the headings of the sections that differ; of a record watched by itself the names of its fields. Never a value or the
  text: the agent reads that with its usual tools, under its own rights. It is marked as untrusted data, as headings and names are written by others.
- **Two ways to a record** (decided with the user, 2026-12-24):
  - **From any screen where it can be watched.** The screen is rendered as the watch's user, so its own authorization, organization and filters decide. Watched are the records that render reads, as for a
    browser's tab, or with `entity` and `id` that one of them, when the screen is about it or names its id: a screen reads more than it shows. A change is told only when what the screen shows is different, and without field names.
  - **With the permission `AgentWatchAll`** any record by `entity` and `id`, with no screen and no filter. ADMIN has it. Not the entities no generic tool shows (credentials, keys), and never the name of a field that is
    encrypted, `ai-opt-out` or named as a secret.
- **A page** is watched by the wiki's access and the rule of agents' reads (no board of an encrypted room or one with outside members), **a sheet** by its own check and only when it is opened for agents.
- **Not there and not allowed** are answered alike, as the difference says that it is there.
- **Asked again** before each telling, as the user is then and with what narrowed the run that asked. A refusal ends the watch and is told. A failure is tried again.
- **Whose change:** a change's origin has the agent's run and, for an outside agent, its OAuth grant or login key. It is one's own when the run is of the same conversation, or the grant or key the same.
  So agents of one user hear of each other. Not `login key` alone: an OAuth client gets a new one each hour.
- **People** are named as the watch's user may see them (`get#UserNames`), an agent as "agent dev for Ana".

### 10. From a change to an agent

1. **Noted** where it was committed: the registry keeps, beside the tabs, the keys that standing watches name (`entity/watch/standing.rs`). An edit of an open page is reported by `moqui-collab` as it is
   made, on the server that took it (`watch::document_changed`). The version saved from it later is not told again. A sheet's edits are seen by its log's head row.
2. **Joined:** a thread waits until the target was quiet for 5 seconds, 60 at most. One's own changes move only the mark (below).
3. **Kept:** one row for each watch, `moqui.agent.AgentWatch`: the position of its last change (`changeSeq`), the position told (`toldSeq`), the changes not told yet, and a `mark` of what the target was: hashes of a page's
   sections, a sheet's last edit, a hash of the record's fields or of the screen. It holds user ids and hashes, no text and no names.
4. **Found later:** every 5 minutes each watch's mark is compared with the target. A difference that a live server has not told of in that time is a change by someone unknown: what a server that stopped had not written yet,
   a pull into a git space, another process on the database. A write that names no record (over 5,000 rows, or begun before anyone watched) only starts this comparison.
5. **Told:** in the transaction that moves `toldSeq`, so once.
   - **A run at work** reads one note at its next step: a system note at the end of its history, never the user's words.
   - **A run in `wait`** is paused (`PauseKind::Watch`, ended as a manager's wait for its workers is): no worker, no lease.
   - **An ended run:** with `wake` a new turn starts, its input that note. Without, the note waits for the conversation's next turn.
   - **An outside agent:** its waiting call answers (section 11).

No change falls between two of these: the row is written first and then the run looked for; a pause and the end of a run look at the row once they are committed, and so does the sweep.

**A woken turn** is started by the server, so it is held to what held the run that asked:

- Only for a conversation of the drawer or the terminal that is active, never a worker's, a job's or one driven over a mesh. It takes the narrowing of the run that started the watch, and none when that is gone.
- It starts under the conversation's lock and only when no run is active there. The user's own turn, or a question or approval that waits for them, always goes first; the note is not input to it.
- **No endless loops:** none for one's own edit. At most `wakes-per-hour` (6) turns a conversation, and `wakes-unattended` (20) with no word of the user. None after a turn the user stopped, or after three failed in a row,
  until the user writes. None once half of the user's daily quota is used, and none for the last of the runs the user may have at once. Then the watch only collects, which the user's agent inbox says once.
- It never tells a private conversation's user of another model on their behalf. Its approvals also go to the agent inbox. The drawer shows why it began.

A watch lasts 24 hours unless it says otherwise, 7 days at most. It ends with its conversation, and an ended one is deleted after a day. Conf `llm-facade/agent-watch`: `enabled`, `quiet-seconds`,
`longest-quiet-seconds`, `hours`, `max-hours`, `max-per-user`, `wakes-per-hour`, `wakes-unattended`.

### 11. Outside agents (Claude Code, Codex and others)

No one way reaches every harness, so three stand on the same rows, which belong to the OAuth grant, the login key or the app password and end with it:

- **The tool over MCP**, as a read (a read-only grant may use it): `wait` answers within 50 seconds, "nothing yet" included, on a thread of its own and not a request worker. At most half of a user's 16 waits
  and a quarter of the server's are these. No `wake`.
- **`moqui watch <what> --server URL [--since POSITION] [--timeout S]`** ends when something changed (0), at its time (2) or on an error (1). A harness runs it in the background and goes on when it ends.
- **MCP Events** (`io.modelcontextprotocol/events`, official since October 2026, in beta): `events/list` and `events/poll`, which fit a server that answers one JSON object. Streams later.

**The client holds its place.** Several sessions of one harness share a connection, so nothing is marked as told, which would hide a change from the others: `start` answers a position (`100012.0`), a wait takes it as `since`
and answers the next, and a poll's cursor is the same. An answer that was lost is asked for again. The row keeps the last 20 changes one by one, and of older ones their number. With `own` the changes made over the same connection are
told too, for sessions that edit one document together.

**A webhook for cloud agents comes after these.** The outbox there is reaches only a remote chat member within an open turn, which has no rights outside it. A person's own cloud agent needs an endpoint an administrator
makes, bound to that person's grant, and a POST that has the watch's id and position alone.

### 12. Pages edited by agents

- **On every server alike:** a document typed in without a pause is stored after 5 seconds, not only once it is quiet, and before a change of it is told; an edit is checked against the stored document under its row's lock.
- **`page_read`** gives the live text of a page, open or not and on whichever server, with a revision for each of its sections. **`page_edit`** replaces an exact text, inserts in a section, or replaces or deletes a section
  by its revision: all or nothing, only where the text differs, refused with the present text when it moved. Both as `board_read` and `board_change` do for boards, kept open for a minute so a group of edits is one version.
- **`update#WikiPage`** on a page that is open goes through the open document, or is refused; it is never written over in silence.
- **Sections taken:** an agent may say which section it works on, for some minutes. It is shown and told, renewed by its edits, and stops nobody.
- **Agents among the people:** "Also here" and the editors of a document name an agent and who it works for.

### 13. The terminal

- **Notices and people:** the terminal sends a tab id and its parts, checks quietly as the browser does, and shows "Changed by Ana, F5 reads it" and who else is here on its title line, with no dialog,
  as every one takes the keys. A typed field whose value changed underneath asks first: before, a reload kept the text and the next save overwrote the other's.
- **What stands for a session:** over HTTP the login key, as for any client. A terminal in the server's process (SSH, the browser terminal) has neither a session nor a key: its link does, and what it watches ends with it.
- **What a terminal compares** is the document of a part without what no one sees: hidden values, messages, parameters. A look asks with the size the part was loaded with, and the document has
  the words for a time ago in the user's language (`ago`) when a tab loads it. So a stamp alone that others changed is not told, and a save is refused until F5. The browser renews it without a word.
- **Forms together** with the browser's room and messages, and a Knowledge page read live, then edited, through the services of section 12.
- **Knowledge pages, as built.** No message was added to the socket: the screen reads `get#CollabPage` with `onlyEdited`, one find by key more for a page nobody edits, and notes the page's `CollabDocument` record, which is stored 1 to 5 s after an edit; so the news of P12 tell it. A `markdown-view` with `live` has its container's quiet check answer the body too, which is shown in place, no sooner than 2 s after the last. The editor is a `text-area` with `merge`: the text it was made of is posted beside it, and `edit#CollabPage` (`rewrite`) merges both with the document as it is then. `update#WikiPage` cannot do that, as it takes a base for the file's text, which lacks the words others have in no version yet.
- **Changes of a text** are three codes for a reason. `text_edit.rs` (moqui-lib): plain text by words, for a form, never refused. `form/long.rs` (moqui-collab): the order of those edits in one field on a server and between servers, made with `text_edit.rs`. `markdown_rewrite.rs` (moqui-collab): a page's document changed node by node, and a merge by lines that is refused where both changed the same.
- **In a form together** the terminal has the browser's part (`together.rs`, `session/together.rs`): `ScreenTui.js` names the same forms and the same kinds of values as `ScreenQvt.js`, which a test holds
  them to. Alt+E begins, joins and stops. What another typed is no edit of the user's: leaving the screen asks about their own alone. A formatted text is left out, as the terminal does not edit it.
- **What is whose** (after a review of P12 and P13): each client keeps of every field the value its text was made of, and sends only the difference from that, over leaving, joining again, reading the screen again, a save
  and a lost connection. `together.rs` says it in full, `WebrootTogether.js` does the same. The server says with `joined` which fields it knows to be saved: a field in neither list is of a draft that is gone, and
  only the user's own edits go out again. A save waits up to 1.5 seconds until the others' draft has all of it; when it does not, the server is told of the rest as soon as that arrives.
- **By chance:** a random test (`notws/form_chance.rs`) has two to four people fill one form in, at the real terminal session and with the page's real scripts, against the real room, with every message, answer, lost connection,
  restart, save and reading of the screen in an order of its own. Each word typed is one nobody else types, so it can be told afterwards that nothing was lost, doubled or undone. The suite runs a small range of
  it; `CHANCE_WHO` (`t`, `b`, `m`), `CHANCE_FROM`, `CHANCE_SEEDS` and `CHANCE_SHOW` run and show others.
- **What it brought to the messages:** a client numbers its joins, so an answer to one from before it left is not heard. It names the load of the page (`load`) its values are of, and the server knows whether the
  record was changed since (`old`): only a page that is current is believed. `record` says what the record has of a field: what somebody saved who is not in the room goes in the draft once for all, by the server and
  not by each. With `own` it is a text the user's changes are made in, which bring it with them. The server confirms what is saved, to the one who saved too. `saved` names with `of` which value of a short field went over which version.
  A change sent before the last was answered, by one who leaves, says so (`next`).
- **Kinds `date` and `masked`** are new names, so a page from before the update shares such a field with no newer one until it is read again: it would send half a date.

## Phases

One commit each on master, with the specs of what it touched. Each is usable alone; the whole suites run once at the end.

| Phase | What | Status |
|---|---|---|
| P0 | This document | Done 2026-12-24 |
| P1 Registry | `entity/watch/`, the conf element (default, `mr-moqui-conf.xsd`, `conf_schema.rs`, merge in `conf.rs`), the entity attribute, an opt-in `watch_scale` test (`moqui-entity`) | Done 2026-12-24 |
| P2 Read and write hooks | `find.rs`, `query_rest.rs`, `cache.rs`, `value.rs`, `hooks.rs`, `render.rs`; the entity and service speed tests before and after | Done 2026-12-24 |
| P3 Delivery | `notws/watch.rs`, topic, clears in `user/session.rs` and `login.rs`, `REQUEST_HEADERS` in `moqui-client/src/proxy.rs`, check requests, gauges, a status block | Done 2026-12-24 |
| P4 Notices | `WebrootWatch.js`: parts, check, notice, merge, conflict dialog, preference; what is another at each load is left out of the comparison | Done 2026-12-24 |
| P5 People | who is at a record, on every member of the cluster; names by organization and the hook in mr-mantle; `viewers` on `<context>`; chat; who made a change | Done 2026-12-24 |
| P6 Forms together | form keys (`ScreenQvt.js`), the room (`notws/form.rs`, `moqui-collab` `form.rs`), the client (`WebrootTogether.js`), the declared forms of mr-boss and mr-marble | Done 2026-12-24 |
| P7 Documents and text areas | Knowledge live, names in documents for each who reads them (`watch/names.rs`), sheets and boards in the window of section 6, merged text areas (`form/long.rs`) | Done 2026-12-24 |
| P8 Finish | `docs/logic/Entity-Watch.md`, `Qvt-Client.md`, `Run-Deploy.md`, the attack surface pages, the JS API reference and typegen; the acceptance walk `EntityWatchWalk` (mr-boss) with two browsers; what is left is in [Remaining-Work](../Remaining-Work.md#entity-watch) | Done 2026-12-24 |
| P9 Agents watch | the agent in a change's origin, standing watches, `AgentWatch`, the `watch` tool, `PauseKind::Watch`, the note, `wake` and its limits, a list where a person ends one | Done 2026-12-24 |
| P10 Outside agents | `watch` over MCP, `moqui watch`, `events/list` and `events/poll` ([MCP](../../docs/ai/MCP.md#watching-for-changes)) | Done 2026-12-24 |
| P10b A cloud agent woken | the endpoint of a person's cloud agent (`AgentWakeEndpoint`, `agent_watch/endpoint.rs`): a POST with the watch's id and position ([MCP](../../docs/ai/MCP.md)) | Done 2026-12-27 |
| The last batch | the audit of all this against the code, and what it led to: [As built](#as-built) | Done 2026-12-27 |
| P11 Pages for agents | `page_read`, `page_edit`, the guard in `update#WikiPage`, sections taken, agents among the people ([Assist](../../docs/ai/Assist.md#pages-edited-together)) | Done 2026-12-24 |
| P12 Terminal notices | the tab id and parts of the terminal client (`session/watch.rs`), in this process by its link (`watch::of_link`, `notws/link.rs`), the check, the title line, the questions for a typed field and for a save ([Entity-Watch](../../docs/logic/Entity-Watch.md#the-terminal)) | Done 2026-12-24, with the fixes of a review |
| P13 Terminal together | forms edited together: `coEdit` of the `tui` document, the room, Alt+E. Knowledge pages live | Done 2026-12-25: forms, with the fixes of a review and of a random test; Knowledge pages and notes read live and edited as Markdown |

## As built

An audit of about 275 claims of this plan against the code (2026-12-27) found that the design holds, and a number of faults. They were fixed in one batch with
the leftovers the user chose. What to know when reading the design above:

- **P10b.** The position sent is the one before the news, as a new cloud session remembers nothing, and it moves on only when the wake was delivered, or when a routine may have
  started. One waiting wake for each watch, 6 an hour and 24 a day for each endpoint. Three failures in a row, or a refusal, pause it. `wake` together with `own` is refused, as an agent would wake itself.
- **Who may fill in a form together.** The server took the record of a declared form from the page's `<context>` and did not ask whether the page had read it. No screen was found that let
  someone in by it. A form is shared now only when the page read its record as its own user, named it with `watchRecord`, or the application's record rule says yes; 16 BOSS pages name theirs.
- **Record types with no rule** show the people whose own page read the record.
- **Texts typed together.** The words saved over by a join, short values that came back after a save, and pages read before the user's own save were faults of both clients, and one of the server (a version
  number of a text that began anew). All 23 seeds known at the start still failed; 9 pass now. In the ranges run at the start, 50 of 40,000 runs with terminals, 18 of 6,000 with browsers and 8 of 6,000 with both failed;
  [Remaining-Work](../Remaining-Work.md#entity-watch) has the present numbers. Sending the agreed text first was not built: no seed took that way.
- **In a cluster** a server's first word asks who has tabs, as server ids are kept over a restart. One that joins looks at everything once.
- **Files.** The save check compares a digest of the file's bytes and not of its text, as reading a text can lose bytes on a drive that is a folder of the disk. A conflict is a result and not an error, and
  there is no lock: two saves in the same instant can both pass, and the first stays as a version.
- **`.qvue` screens** say with `moqui.watch.follow` which of their requests are watched, and `moqui.watch.unshown` ends one. Files, a record's files, Calendar, Team planner, Timeline and Backlog do.
- **Knowledge and notes in the terminal** have history, compare, restore, tags, pin and files. A page's review is compared with the version published now, also in the browser, and a whiteboard's versions by drawings made
  from what each holds.
- **Declared forms:** 31 in mr-boss and 5 in mr-marble; `CoEditForms.spec.js` in each checks them without a render.

**Checked on 2026-12-27**, with the parts together:

- **Two people in real browsers**, and one in a real terminal at 80x24: an order's and a work order's form filled in at once, a file saved by both on a database and on a git drive, new items offered
  in the lists, a page made, compared, restored and approved. A security review of the whole found nothing above Low.
- **Two servers on one Postgres:** a save made before a server knew of the other's tabs is told, a logout ends the watches on both, one change wakes an agent once, and a restart loses no change.
- **A wake endpoint** posting to a receiver on the same machine. No real routine was fired.
- **What they found is fixed.** The gravest was older than the last batch: after a save from outside the room, the next words typed in a longer text were put into the text from before that save, and
  saved in the wrong place. A terminal client also went on without its terminal until it was killed.

## Measured

P1, `watch_scale`, release build, the Linux desktop, 2026-12-24: 1.2M watches of 1.0M records in 10,000 tabs.

| | |
|---|---|
| Memory | 57.5 MB resident, 48 bytes a watch (its own count says 53.2 MB) |
| Registering a tab's two parts of 60 records and its live message | 11.4 us |
| A change nobody watches | 95 ns |
| A change one tab watches | 247 ns |
| Collecting the news of all 10,000 tabs | 3.1 ms |
| Closing a tab | 6.9 us |

P2, `entity_speed` and `service_speed` before and after, release builds on the same desktop with a load of about 11, best of four and of three runs:

- **Allocations**, which do not vary: the same in every row with no tab open. With a tab open a write in a transaction makes 3 more (create 50 to 53, update 63 to 66, delete 32 to 35), one in its own
  transaction 4 to 6. A find that is watched makes none for each row.
- **Times:** with no tab open and with one, the rows differ by up to about 10% both ways, with no direction; two runs of the same program differ as much. The 2% of the target cannot be told apart on this machine.

P3, over a real server and socket on one machine: a save elsewhere reaches the tab within the half second its news are joined for.

P4, on the BOSS demo data with a debug build: 683 screens loaded twice, about a minute apart, with nothing changed. 675 compare as the same. The other 8 are 6 that show what did change (recent records,
sessions, job times, logs) and 2 with the time in a form handled since.

P5, by hand on the BOSS demo data with two signed-in users (an administrator and the demo sales administrator) at one opportunity: each sees the other with full name and username within a few seconds,
"editing" while something typed is not saved, who made a change in the notice, and the chat button opens their direct room in the tray.

- The app's record rule (`check#RecordVisible`) is asked for the user who asks only. For another user it runs without the grants of any app and refuses all but administrators, and it is not needed: a
  person is listed because their own page showed them the record by their own authorization within the time of a watch.
- 50 of the 60 record types that screens name in `<context>` are known to that rule. The others (a job offer, financial and GL accounts, gateway and schedule setup, ...) show nobody.
- `mantle.product.Product` is cached, so it was not watched. P6 gives it `watch="true"`, as its form is one of those edited together.

P6, by hand with the same two users in the edit dialog of one opportunity: "Edit together" and "Join" in the window over the dialog, each sees the other's text about a quarter of a second after it is typed
and the name on the field the other is in; one saves, the other's dialog has the saved values, the new title and the new revision with no question asked.

- **Declared:** in mr-boss the main forms of a work item, request, change proposal, quote request, invoice, merge request, facility, project, product, opportunity, work order and campaign; in mr-marble the
  party forms. The other mr-marble forms have an entity value as their map and need nothing. mr-boss has no one form of an order's or a customer's own fields to declare.
- **Left out on purpose:** the note, its privacy and the hours of the work item form, and a facility's access code.
- **Not done:** the forms of server-static screens, as none of the main edit forms is in one. A form's record is the one of its own fields; one of an order's line is offered with the order.

P7, by hand with the same two users. A Knowledge page: the reader's page goes live by itself about two seconds after the other's first word, both write, each caret has its name; "Done" keeps the one out
who chose it while the other goes on; one version is saved with both names in its note, and both pages show it within two seconds with nothing asked. The description of an opportunity, both typing in it
at once: nothing lost, each cursor after its own word. A whiteboard: the drawing, the named pointer and the window. Found and corrected on the way:

- A page that sets a preference as it is made (Knowledge does, for the pages opened last) failed every check and so told of no change. A check sets no preferences now, and a page that writes anything else
  is answered as `refused`, never as an error.
- The save of a document did not name the document, so those who wrote it were asked about their own text.
- A script's request with no session left (the chat's poll) was kept as the page to come back to after signing in.
- A sheet with two users and two servers side by side were tried after this: see "Two servers" below.
- **Formatted text areas** (`rich`, `rich-light`, `html`) are not merged: the last text set stands. Merging their markup as text would break it; it takes a shared document, as Knowledge has.

P8, the full run (framework and application suites, once). Two faults of this work, both fixed:
- The window "Also here" opened at the top right, over the buttons a section has there, and counted as a dialog, so "the dialog" of a page with two users was the window. It now opens at the bottom
  right, and it and the notice are regions, as they open by themselves and leave the focus alone. A screen reader no longer says that a dialog opened.
- The `ScreenQvt` spec had no stand-in for `sri.coEditForm`.
- With the watch off the slowest specs take the same time: 29.9 s against 29.7 s for two of Mantle's, and no measurable difference for the page specs.

Two servers, by hand (December 24, 2026): two on one Postgres, a user on each, with the acceptance walk (opportunity, its form together, a Knowledge page) and a CalcGrid sheet. All of it
works across them now; what was wrong, each fixed with a test:

- **Nothing was told across servers:** each hashed the records with a key of its own, as the cluster's is a row of the database that could not be read when the registry was set up. It is taken as the
  server joins its cluster.
- **"Someone else changed" without the name:** a page that looked again after a change forgot who had made it, when it was the only one there with the record open.
- **A page edited by two:** one who joined as another typed could miss that change, and with it all after it; the other's cursor was missing for up to 15 seconds; each server saved a version when its own
  editors had left, so there were several, with not all names. The version is made once all have left, on any server.
- **A sheet:** an edit told of while the cells were being read could stay unseen; a read that failed was not made again, nor said; a document deleted and made again under its id went on as the old one on
  another server; one who joined there was called by their username.

The text of a wiki page in a git repository was not tried: the two servers had a copy each.

P9, agents of this server. Tested in memory with a scripted model (`agent_watch/tests.rs`) and on a seeded server (`moqui-host` `tests/it/agent_watch.rs`: a screen that filters by its user, and a page typed in live). Found on the way:

- **Settings of a component's conf that were never merged:** the merge names each child of `llm-facade`, `resource-facade` and `calls`, and left out `agent-watch`, `self-audit`, `uploads`,
  `document-reader` and `presenter`: set in a conf file they did nothing (from the environment they worked). All are merged, and a test takes every single element of the conf schema through it.
- **A page's text** is read for the server once the user's own access was asked: the services that render a page ask for a screen's grant, which a watch at work has not.
- **A screen says nothing of what it does not show:** a change to another field of a watched record is looked at and dropped. When it falls within the same quiet time as one that shows, both are counted in "changed 2 times".
- **Two reviews before the commit** found what the tests had not: a change made while the agent's own was looked into went into the mark untold (each change has the time of its commit now, and a mark
  moved later holds it), a failed look at one watch kept back the news of all, a wait went on when what it waited for was stopped, five watches could take all of the user's runs, and a record that a
  screen reads without showing could be watched.

P10, agents of other programs. Tested over HTTP (`moqui-llm` `mcp/watch_tests.rs`, `moqui-host` `tests/it/mcp.rs`), and by hand with `moqui watch` on two servers of one cluster: a change on the other server
ends the wait, what changed between two runs is told, one's own only with `--own`, and Stop in the drawer ends the command. No other program's agent was connected. Found on the way:

- **A server of the cluster that does not serve MCP** ended every such watch, as its keeper took "off here" for "the connection is gone". It asks for the credential and the account now, and not for that.
- **Changes just before the end of a watch** (stopped, or its time ran out) were dropped. They are told before the end.
- **Far behind:** a client more than 20 changes behind was told everything since the watch began. It is told how many came before those that are kept.
- **An app password** was not known as a connection's own, so its agent was told of its own edits. A change names the credential it was made with, whichever it is.
- **The role group** of the server's MCP agent bounds the watches of pages and sheets as it does reading them, and the words of others are only in the marked text of an answer.

P11, pages for agents. Tested in memory (`moqui-collab` `page_tests.rs`, `markdown_rewrite_tests.rs` with random edits), with specs (`WikiPageTools`, `WatchPeople`), over HTTP (`tests/it/mcp.rs`) and with a page that is watched
(`tests/it/agent_watch.rs`). No model worked with the tools yet. Found on the way:

- **A revision for each section** and not one position for the page: with one, any edit elsewhere on the page would refuse the call.
- **A page written by a service** while it is open is merged line by line with what is in no version yet, and refused only where both changed the same lines.
- **A page changed outside** co-editing got a new document, and a server that still had the old one open said every line twice. The old document becomes the new text now.
- **A remote chat member** read a wiki page of its user with `page_read` over MCP, which its page resources do not give it. Both tools keep to the rule of the resources.
- **A room's page** saved within the same millisecond as an edit was not read again by the server that had it open.

## Verification

- **Rust:** limits and per-user eviction; read/commit races, a full ring, rollback, joined, `force-new` and autocommit writes; a partial view select returns the same rows with the flag on and off;
  key normal form on both sides; cached finds; two cluster members; the form room.
- **Specs:** a change reaches the other tab and is quiet in the saver's; Login as clears; a field not editable for the sender is refused; names by organization and external user; chat refuses someone not in the room.
- **Client pages** (offline): scopes, check, three-way merge, rows by key, dialog open, reconnect, two forms converging on a fake server as the co-edit page does.
- **By hand:** a server on 8091 and two signed-in browsers: order, task form, Knowledge, CalcGrid, logout, sleep and return.
- **One acceptance walk** with two browsers, run alone.
- **Scale:** 1M watches in 10k tabs: memory and lookup time; write speed with watch off, on with no tabs, and on with tabs. Targets: nothing measurable with no tabs, under 2% with them.
- `cargo lint`, `cargo lint-min`, `./moq test-framework`, `./moq test-apps`.
