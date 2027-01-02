# Entity Watch

Entity Watch keeps a registry of the records each open browser tab shows. When a record is changed elsewhere (another
user, another tab, a job), the tabs that show it can be told, and people with the same record open can see each other.
The design, its limits and what was measured are in [plans/archive/Entity-Watch.md](../../plans/archive/Entity-Watch.md), what is left in
[Remaining-Work](../../plans/Remaining-Work.md#entity-watch).

## How it works

1. A request that loads a part of a tab's page names the tab and the part in the `X-Moqui-Tab` header. While it renders,
   each record its finds give is noted, and when the answer is whole they are registered as what that part shows.
2. Each write notes the key of its record in its transaction. After the commit the registry looks the keys up and leaves
   news for the tabs that show them. A rolled back write is never told.
3. News say that something changed and never what to. The tab reads its screen again as its own user, so what a user may
   not see is not shown by it.

The registry holds a 64-bit hash of the entity's name and the key values, not the values: about 48 bytes for each record
of each tab. With no tab open a write costs one atomic load. A list is held by its condition, for the rows that it does not have
yet ([Lists](#lists)).

### What the user sees

In the `/qapps` client a change that alters what a page shows opens a small window that can be moved and never takes the
keys, with **Apply** and **Later**. It says who changed it: another person, by the name this user may see, or the user in another
tab. It says only that the page has changed when a job did it, and when what was changed is neither the record the page
[is about](#what-a-screen-is-about) nor that of a form open in it that people may [edit together](#editing-a-form-together): a
line of an order, or a part of it while the user does not have that part's form open. A change that only
alters rows of a list, and one left for later, is a chip at the bottom, one for all lists of the page. A change that alters nothing the user
can see says nothing; the stamps the forms send are renewed without a word.

- **A row that comes, goes or moves** counts as a change of its list. The numbers around a list go with it: how many are open, a
  tab's title, a badge. So a page where only a list and such numbers are others has the chip. A word, a name, a status or a date outside
  the lists, a number in a field, or a change of a record that the page is about opens the window. When a list gets its first row or loses its
  last one, the paragraphs and links outside the lists that are only there or only gone are passed over: they say that there is none and
  what to do then. One that is another now ("Cancelled, do not ship") opens the window.
- **What the user made or changed in this tab** is not offered to them: what has not shown it yet is drawn by itself, a page, a list and a
  screen that loads its own data alike. That waits up to a second for the news of what others changed meanwhile, which came with the same
  answer: with such news it is offered as any change is, and nothing counts as seen before it is drawn. Where it would take something typed
  with it, it comes with the next change. What they do in another tab is offered as others' changes are.
- **When a right of the user's ended** ([The rights of now](#the-rights-of-now)) the page is read again, and what is another is drawn at once
  with no reason shown. Nothing is said when nothing is another. What they typed and has no place any more is offered to be copied, and a
  dialog over a record that is gone closes. A page they may not see any more shows what it shows one who opens it, and is not asked for
  again until they load it.
- **What is drawn unasked** waits while the user presses or drags something and while the mouse goes over a row or a card (15 s at most), and
  in a tab nobody used for five minutes until it is used. For half a second after it a press does nothing where another record is than before.

Apply shows the page as it is now and keeps what was typed:

- A field only the user changed keeps the typed value, one only the others changed gets theirs.
- A field both changed is asked about: mine, theirs or another text. Closing the question keeps what was typed.
- What was typed in a row of a list goes with the row's record, wherever the row is now. When the record is gone the text
  is shown, to be copied.
- Text that Apply cannot keep (outside the forms, or in a row that cannot be told from another) is named first, and is
  given up only with **Apply anyway**.
- What was typed in the forms, or chosen as a file, stays in the same way when the page loads by itself after changes in a list's lanes
  or tree ([Qvt-Client](../ui/Qvt-Client.md#the-changes-of-the-lanes-and-of-a-tree)), also with Entity Watch turned off.
- The text stays at the page and record it was typed at: it is not put in the same form of another record that the user went
  to, or that a link loaded in a container. When the page itself gives a container another record, the text goes with the
  container.
- The row the user looks at stays where it is on the screen when rows come in above it.
- An open dialog stays open. While one that loads a screen of its own is open, the page behind it waits until it is closed.
  A change of the user's own waits while a row's dialog is open, as a row that comes in above would close it. A row's dialog
  is known by the row's number: it closes when the row is another record's by then, also where its own record only has another place, and
  what was typed in it is offered to be copied. So is one of an entry of a `section-iterate`. A page that is made anew opens it again where
  its record is.
- What the same change made of another part of the page is taken with it, though that is looked at a little later.
- The focus goes back to the field or the row it was in before the chip or the window was pressed, else to the list, and never to a button.

A page that cannot be read again quietly has **Reload** in place of Apply. The user turns all of this off with "Tell me when
what I have open is changed" in the Appearance dialog (the preference `ENTITY_WATCH`, `false` for off, which a group's
default may set too): their tabs are then not watched. A `.qvue` screen, which reads its own data, is told only of what it asks to be
([Qvt-Client](../ui/Qvt-Client.md#changes-made-elsewhere)), and the plain HTML client of nothing. In BOSS the Files browser, the
files and the comments of a record, Knowledge, Notes, the Calendar, the Team planner, the Timeline, the Backlog, My time, the Skills
matrix, the shop floor's Station, the Variant builder, Store categories and the changes of a merge request ask, and in
Comms a whiteboard for its history: they are offered a refresh, which leaves alone what is ticked, typed or open in an editor.
When the refresh gets no answer, what was shown stays and the changes are offered again.

### Who else is here

While someone else has the record a page is about open, a chip at the bottom says how many are there. Pressed, it opens a second small
window, at the bottom right, which says who they are and who has typed something not saved yet, with a button to chat with one of
them, or with all. It opens by itself only when others [edit a form together](#editing-a-form-together)
that the user may join. Only tabs that are in view count, on every server of a cluster.

Who is shown to whom is decided for each user who asks (`org.moqui.ui.WatchServices.get#People`):

- **Only between people at the record.** A user is told of others only while a page of their own is about it, and the others
  are those whose own pages are, in the time a watch lasts. Where an app says who
  may see a record (`check#RecordVisible`, the theme value `STRT_RECORD_VISIBLE_SERVICE`) it is asked for the user too, and a
  user it refuses is shown nobody. Where no app says who may, the user's own page is what counts.
- **A type of record the app has no rule for at all** (Mantle: with no `RecordLinkType` row, as a financial account, a time
  period or a wiki space has none). Then only a page that read the record counts: a find with its user's own authorization
  gave it, in that part of the page, or the screen's script named it with `watchRecord`. One that only names it in its
  `<context>`, as when a filter kept it from the user, shows nobody and is shown to nobody.
- **Names.** People of the same organization see each other's full name and username, and the `ADMIN` group sees those of all.
  Others see the username, and when that is an email address only "Someone in another organization". An app says who is of
  the same organization with the [provider hook](../tools/Comms.md) `same-organization`; Mantle answers it from who works
  for the same top-level internal organization. With no provider everyone is; when one fails nobody is.
- **Not shown:** users from outside (`EXTERNAL_USER`), who see nobody either, anyone who turned Entity Watch off, and the name
  of one who is invisible in chat (when they type, that someone is editing is still said).
- **Chat** is offered with those chat may reach: not between two people of whom one blocked the other. With one person it
  is their direct room, with several the record's own room, for its members only, or a private room where the record has
  none, or the app does not say that the user sees the record. Who is in it comes from the server's list of who is there.
- **How many.** Ten are named, and how many more there are is said, of the first thirty that were looked at. Agents at a page
  are listed after the people and are no part of that number.

### Editing a form together

While someone else is at the record, the window offers **Edit together** when the page has a form of it. The others are told
who edits together, and may **Join**. From then on each sees what the others type as they type it, with their name on the
field they are in, until they choose **Stop editing together** or leave the page.

- **One draft.** Each field has one value, the last one set, whoever set it. In a text area with plain text, Markdown or code
  what each types is kept: only what was changed is sent, it is put where it belongs in the text as it is by then, and the
  cursor stays after the same word. In a formatted text (`editor-type` `rich`, `rich-light` or `html`) the last text set
  stands, as in any other field. A name on a field is a word to the others and no lock. What the user had typed before joining goes along; a field the others gave another value is asked about.
  A date, a time or a text with a mask goes to the others when it is whole, or cleared.
- **One save.** Whoever saves saves all of it, as that person. The others' forms then stand on what was saved, and take the
  changed page without a question. What was typed after the form was sent stays, not saved yet. While one save is on its
  way (20 seconds at the most) the others' wait.
- **How a text area is put together.** The server alone does it, and the forms show what it answers. A page sends its text with
  those it was made of, each by a name: what it read in the record, and what its user typed, saved, or kept when they were asked.
  Once the server answered it sends only what was changed. The server knows by the names which of them it has, so what is sent
  twice, or was saved in between, is in the text once, and a word that a user took out does not come back with an older text. What
  the record has it takes from a page that was read since the record was changed last, and from a save that nobody saved after.
- **A save from outside**, by someone who does not edit the form together with them: what it changed in a text area is put in the
  text of those who do, once for all of them, and nobody is asked. Who joins sees the others' text when the server has put what
  the record has in it, so a save pressed meanwhile takes nothing out. Who is in the room with an unsaved text keeps that until the
  server's text with what was saved arrives (below). In another field the draft's value stands until one of them saves. When such a save was sent before the
  user could see a value that the others saved meanwhile, and so put the older one back, the others' value is in the draft again
  and goes with the next save. A value the form was made with the user has seen, and what they save over it stands.
- **Keep mine**, chosen in a text area when the changed page is read, keeps the user's words. The others' saved words come in
  again, beside the user's, when they edit the form together after that; only what the user takes out then stays out.
- **Coming back**, after a lost connection or a form drawn again, sends only what the user typed since they last heard from the
  others. What was saved meanwhile stays saved, with what the user typed since put in it, and a long text is not there twice.
  A save made without a connection is told to the others when there is one again, so no older value goes over it.
  A page that was read while the user's own save was on its way may show what the record had before that. It is looked at again,
  and until then nothing it shows is taken for what the record has. A look at the page that is answered after the save, and changes
  that waited for Apply as the user saved, are read again before they are shown, also when nobody edits the form together.
- **Stopping** leaves in the form what it shows, as the user's own. A draft nobody has open is gone after a minute: what
  is not saved is kept nowhere else but in the forms that show it. Who comes back after that starts a new draft with what they typed
  themselves, and with all that a longer text has in their form; what another brings of the same text is there once.
- **A text over 64 KiB** (less when much of it is changed at once) stays in the user's form, and they are told once that the others do not see it. They can save it.
  What somebody else saved meanwhile is put in the text of each as their page is read again, so that a save does not take it out of the record.
  While the record has a longer text than that, the others do not see what is typed in the field.
- A date and time shows in each user's own time zone, a number with their own separators.
- **What may still go wrong.** Seldom, and nearly always when a connection was lost, the server was started again, or somebody
  saved while others joined. Text can be lost in the first two:
  - What somebody saved is gone from the record when another saves a form that does not have it yet. Of two saves sent before
    either user was told of the other's the later one stands, as for people who do not edit together, also when both edit together
    but one has no connection or is only just joining. The same happens when one of those in the room presses Save in the moment
    before the server's text with what was saved from outside arrived, and when a screen that was read before another's save
    arrives after it, and is saved. A page that the user loads again in the moment of their own save, and that comes after the
    answer to it, may lack what they saved in the same way.
  - What was typed in a browser after a save is gone when the page that the save goes on to comes more than two minutes later.
  - A few words are there twice in a text area: when the server was started again and a user brings back the others' words with
    their own, or when somebody who does not edit together saved a text of which the others had changed or moved most.
  - Words are there once that two users each meant for themselves. What two type at one place at the same moment is taken for one
    text when a third or more of it is the same: "Call Ada" and "Call Bob" become "Call Ada Bob".
  - A word is back that a user took out without a connection, when somebody else saved it with more beside it meanwhile.
  - A name, date or choice shows an older value, or not the same to all, until somebody sets it again: when several set or
    saved it at once, or when one was asked about it and took a value that the other had left the form with.
  - Who presses Save and closes the page before the answer leaves the others with the values from before that save in their form.
    The others' own save then waits for up to 20 seconds, as it does when the one who saves stops editing together meanwhile.

Which forms:

- A `form-single` whose `map` is an entity value, with a full key, is known by that record, and shares the fields that are
  the record's own.
- One whose map a script makes names its entity, `co-edit="mantle.request.Request"`: its key fields are taken from the map or
  the context, and all its fields are shared. While a key field has no value (a form that adds a record) it is its user's
  alone.
- Its user must have been given the record as the page was made, or see it by the app's rule: a find with their own authorization gave
  it, or the screen's script named it with `ec.entity.watchRecord(entityName, pk)`, or `check#RecordVisible` says yes. An id in the address
  of a page is not enough: the form of a record that a filter or a check kept from the user is that user's alone, also when
  the page asks whether another user sees it, or a service signs another user in to read it. A page whose record a service reads with authorization disabled, by a rule of its own,
  calls `watchRecord` once that gave it.
- The entity must be watched, with those who have it open shown ([What is watched](#what-is-watched)). A form of a cached entity that
  does not say `watch="true"`, such as Mantle's `ProductStore`, is its user's alone, also when it names the entity.
- Its page must say [what it is about](#what-a-screen-is-about), with a `<context>` that names a record: the window that offers
  **Edit together** is of the people at that record. It may be another record than the form's: an order's page has the form of one of its parts.
- `co-edit="false"` on a form turns it off, and on a field leaves the field out: what is about this user alone, such as a
  private note or their hours, and a field whose choices or value depend on who looks, such as a list of the user's own calendars or
  projects, or a payment method or financial account that some users are not shown. A field stays shared when only a few of its
  choices are one user's own, such as a request's customer, who may be a private contact: the others then see the id.
- A drop-down keeps what another chose, also when none of the choices this user is offered is that one. It asks its transition for the label, with the
  value as `term` and as `selected`; a search that finds nothing by that shows the id.
- Not in a server-static screen, for a user from outside, nor where the record hides who has it open.

An application's spec can check the forms that name an entity without a render: `checkAll("mr-boss")` of
`component://mr-mantle/test/CoEditForms.js` finds an entity that is missing or not watched, a key field that is neither in the form nor a
parameter of its screen, and a page that names no record or says `viewers="false"` (`CoEditForms.spec.js` in mr-boss and mr-marble).

**What the server lets through.** It keeps for each tab which fields the user's own page let them edit, as it was drawn with
their authorization, takes a value from a tab for no other field, and passes it on only to those whose page lets them edit
that field too. A field that is only shown, hidden or disabled is no part of it, nor a password, a file, an `ai-opt-out`
field or one with the name of an encrypted field. A page that shares a form reads itself again every two minutes; one that
was not read for a little over three, or is not allowed any more, is out. The draft is in memory, never in the database.
The save itself is the form's own request, with all of its checks.

### Documents edited together

Knowledge pages, notes, whiteboards and CalcGrid sheets are edited together by themselves. Each is the record its page is
about, so the window "Also here" shows who has it open, who writes in it and the chat, as for any record.

- **Knowledge.** A reader stays a reader until someone else writes in the page. Then the page shows the text as it is written,
  with a line that says so; who may change the page can write in it at once, and one who may only read sees it. Nothing takes
  the page away from a user who is typing elsewhere on it: they, and one who closed the live text with **Done** or **Close**,
  get the button **See it live**. When the last who may edit has left, and not already when nobody
  types, the page is shown as saved.
- **What is saved.** The version is made when the last who edits leaves, though others still look on
  ([Co-editing](../data/Revision-Management.md#co-editing)). Those who have the document open are told nothing of it, and
  the page of one who just closed it shows it without asking.
- **Names** in a document (carets, cells, presence) are for each user what the window tells them of the others (Names, above).

### The terminal

The [terminal client](../ui/TUI.md) of a person (over SSH, in the browser, and `moqui tui --server`) is told as a tab is. Every one
of its dialogs takes the keys, so it opens none: the title line says **Changed by Ana, F5 reads it**, "by you elsewhere" for the
user's own change in another tab, or only "Changed". Where there is little room that is **Changed (F5)**. Next to it stands who else has the
record open and who types: **Also here: Ana, Ben (editing)**. What others changed is not loaded before the user presses F5 (or clicks the
notice), but for the text of a Knowledge page or a note.

- A list that the server can tell nothing of is [looked at by the clock](#looks-by-the-clock) here too: what came into it is told
  as "Changed" up to two minutes later, without by whom. What is another in a form alone is left to its own news. Numbers alone are looked at
  again after 40 seconds: where they went on, as the hours of a timer that runs, they are no change until they stand still, and a row that comes is.
  A screen that is another at each of two looks, three times in a row, is looked at by the clock no more until it is read again; news of it count as before.
- F5 reads the dialog that is open too, also a quick create and the tray.
- **The cursor of a list** goes with its record when rows come, go or move, as does the highlight of a board, a calendar, a tree and lanes. When
  the record is gone it stays at the place. Selected rows stay selected, and one that is gone from the list is selected no more. Another
  page or order starts at the first row, and keeps what is selected.
- **When a right of the user's ended** the screen is read again and shown as it is now, with no notice and no reason. What was typed and has no
  place any more is said on the message line and kept while the user stays. A screen they may not see any more says **You do not have this
  page** in place of what it showed. This waits while a menu, a list of choices or a question is open, or a card is picked up, and in a
  terminal nobody used for five minutes.
- A screen that does not show what the user saved in this session yet is read again in the same way, up to a second later: a change of
  another's that came with it is told as any other.
- What was typed stays over F5 as before. A field that was typed in and whose value others changed meanwhile is asked about, one
  by one: **Keep mine** (Enter or Esc) or **Take theirs**. A date and time that a form starts with as the present one is no such change.
- A save on a screen that is said to have changed asks first: **Read it first**, **Save anyway** or Cancel.
- A stamp alone that others changed shows nothing, so nothing is said. A save is then refused as before, and goes through after F5.
  The size of the terminal, the view of a list, and the words for how long ago something was (in the user's language too) are no
  change either.
- A browser terminal goes on for a while when its page is closed or its user logs out. The user is then not among the people at a
  record, nor with a page out of view, and a form filled in with others is left until the page is there again.
- **Forms filled in together.** With others at the record Alt+E is **Edit together**, or joins those who already do, whether they
  are at a browser or a terminal; Alt+E again stops. The title line says **Editing with Ana**, and a name stands after the field its
  user is in. It works as [above](#editing-a-form-together): one draft, one save, and what each types in a text area is kept. A
  field both typed in is asked about: **Keep mine** or **Take theirs**. A formatted text, which the terminal only shows, is left out.
  Leaving asks about the user's own edits alone. **Discard** takes only these back: the draft of the others stays as it is, and a user
  who stays on the screen edits the form alone from then on.
- **A Knowledge page or a note** that someone writes shows their text as they write it, under a line that says who: **Being edited by
  Ana**. The screen follows them without F5, at most every two seconds, and the lines the reader has before them stay where they are. It
  asks when the server says that the page's document was stored, a second or two after an edit; a page nobody writes is not asked for.
  The focus stays on the link it is on, also when links come before it; when that link is gone it is on the text.
- **Edit** and **Edit a section** open the page's Markdown in a dialog, for a user who may change the page; anyone else is refused with the
  browser's words. **Save** puts the text into the page as it is then: what others wrote meanwhile stays, those who have the page open
  see the change at once, and it is saved as a version with the note given. Where someone changed the same lines nothing is written: the
  screen says what is there now, and who changed them where only one other person can have, and the text stays in the dialog, to be
  changed, or saved with **Keep mine where someone changed the same lines**. Lines that both took out, or changed alike, are no
  question. A section is found again by its heading and the lines under it, not by its place; when that tells no one section, nothing is
  written. Esc or closing the dialog changes nothing, and the text typed is there when it is opened again, also when the section is gone
  from the page by then.
- **New page**, **Tags**, **Pin**, the page's files with **Download**, and **History** are there too. A link to a page nobody has written
  offers **Create this page**. The history lists the newest 100 versions; **See the change** shows what one changed against the version before,
  with **Restore** and **Publish** under it; Publish asks first, naming the version it takes the place of. A note has the same but for files
  and Publish.
- **A review is decided beside its change only.** The reviews that wait are above the page's text, and **Approve and publish**, **Request
  changes** and **Cancel request** are in the dialog that shows what the version changes, against the one that is published now. When
  another was published since the review was asked for, the dialog says that approving takes it away. A page opened from a review or
  a notification has its reviews on the first screen, without the list of spaces. When the change cannot be shown (a whiteboard, a
  version that is gone) they are not offered. The lists open the page for it, here as [in a browser](#a-review-of-a-page).
- Carets, formatted editing, adding files, moving a page and asking for a review are the browser's.
- A page that is not edited together (a file that Knowledge keeps no record of, or one that is not Markdown) is saved whole. When it is
  not as the user read it any more nothing is written, whatever its version, and the choice is **Replace the whole page with mine**.
- **Rows of a list** that move as the screen is read again take what was typed in them along, and an open editor. A row is known by the
  key fields of its record, or, where a script made the rows, by what tells it from the others: an id that nobody else has there and
  that is not a status or a kind, which others may change. Text of a row that is not shown any more, or that cannot be told from another,
  is kept while the user stays on the screen, which says so, and is in the row again when that is shown. It goes to no other record.
- The preference `ENTITY_WATCH` turns it off here too. An agent's screen session (`agent-apps`, Assist) is no tab and is told nothing:
  it has the `watch` tool. A `moqui tui` that starts a server of its own has nobody else to hear of.

### A review of a page

A page is approved only beside what the version changes, in a browser and in a terminal. The lists (the reviews of Knowledge, the
Alerts panel, Notifications, the approvals of an app, My Account) have **See the change** for it in place of **Approve**, which opens
the page on its review. **Request changes**, **Refuse** and **Cancel request** stay in them, as they publish nothing. **Approve
selected** refuses a page. Two rules hold this, whoever calls:

- A notification topic with `NotificationTopic.approveAtLink` is approved on the page of its link, and
  `NotificationServices.approve#NotificationMessage` refuses it. Such a topic is `WikiPageReview`, and `MarketingPageReview` of
  Marketing's landing pages.
- `WikiServices.decide#WikiPageReview` refuses an approval that publishes without `comparedVersionName`, the version the change was
  compared with. An agent or another caller gets both in one answer: `get#WikiPageVersionDiff` with the review's `wikiPageReviewId`
  gives what the version changes and the `comparedVersionName` to approve it with.

The page in Knowledge approves a review only in the dialog that compares it, against the version that is published now, and says when
that one was published since the review was asked for, as approving takes it away. What was compared goes with the approval: when
another version was published meanwhile the approval is refused, and the dialog compares again.

A whiteboard's two versions are shown by pictures drawn from what each version holds (not the picture files kept beside it, whose
names do not follow a copied or moved page). Under a picture stands what it leaves out: embedded pages and links with their
addresses, and pictures that it does not draw. It is approved when the one asked about could be drawn. A terminal cannot draw it, and
says that it is compared in the browser.

A blog post of Marketing is reviewed as its wiki page, in Knowledge under Marketing's Content or under Commons. A landing page has
**See the change** at its top for an approver: what the version asked about changes against the one on the site, with **Approve** and
**Refuse** under it, which its notification opens. Its approval publishes nothing. A text saved again ends the request, which leaves
the lists and is asked for again.

### Between the tab and the server

The tab says over its notification socket (`/notws`) which parts it shows, and is answered with those the server holds
nothing for, which it reads again: so nothing is missed over a restart, a dropped socket or a part put out by the limits.
News are joined and sent at most twice a second. A message names the part, whether something in it changed, and for the
records the screen is about their id and whether it was the user, another user or the system; no value, no name and no
field. Of the people at a record a message says only that they changed; the tab asks `/watchPeople` who they are.

While others' changes go on, a tab looks at a part ever later: at once, then after 5, 15 and 60 seconds. It begins at once again after two
minutes without one, and after a save, a link or an Apply of the user's own, also where the page is drawn in place. The news of that save
itself does not count.

An answer that is watched has the header `X-Moqui-Watch: 1`, or `once` when it shows something the session gives only once
(a saved message, the values of a failed form), which reading it again would lose. It says so only where the page asked for that. When such a
page is told of a change it is looked at and compared as it was shown; where that is another its user is asked to load it again.

A request with the header `X-Moqui-Watch-Check: 1` is a **check**: the tab looks whether what it shows is still so. It may
only read, does not keep the session from going idle, takes nothing the session gives once, is no page in the user's
history, and is not counted by the tarpit when the server told the tab to look, up to 120 a
minute of one user; more of them count as other requests do. It reads the primary
database. A preference that the page sets as it is made, such as what the user opened last, is not set by a check. A page
that writes anything else as it is made answers a check with `X-Moqui-Watch: refused`, and its user can only reload it.

The watches of a tab end with its session (logout, a forced end, expiry) or login key, and a minute after its socket is
gone, as when it is closed or loses its connection. Its user is not shown to the others any more as soon as the socket is
gone. When an administrator or another server ended the login key they end within a minute, as the socket does.

A terminal client over HTTP does all of this with its login key, as a page does with its session. One in the server's process has
no session, key or socket: its link stands for all three (`moqui_core::watch::of_link`, `notws::link`), known to this process
alone, and its watches end with the link. Its messages are held to the same rates.

### In a cluster

Each server holds the watches of the tabs whose sockets it has. While it has any it says so to the others on the topic
`entity-watch`, and they send it the keys of what is committed on them, joined into one message twice a second. With no
tab open on any other server nothing is sent. What a server committed before it heard that another has tabs was kept for nobody,
so it tells that one to have its tabs look at everything once. A server that starts asks the others whether they have tabs, and
they say so again when one comes. A request that another server answers sends the records it read to the one with the
tab's socket, and keeps the lists. A server that missed messages has its own tabs read their pages again. It asks the others too who has tabs, and where
it did not know what the lists of one go by, that one has the tabs with those lists read again, as rows of theirs may have been written without a
word of them; nobody else looks. Up to 100 parts of pages do so at once, and more of them one after the other within a minute. The servers with tabs also tell each other the ids of the
users at each record, and forget those of a server they have not heard for a minute and a half.

The servers name a record to each other by a hash, which is the same on all of them as each makes it with the key it derives
from the cluster's stored secret when it joins. A server that cannot read the secret then says so in its log: its tabs are told of
the changes made on it only. Start all of them again when the secret (`session-config@cookie-key`) is changed: one that runs on hashes
with the key it started with, and one that has another does not know its records, which nothing says.

The [lists](#lists) of a tab's page are told of what another server wrote too. With its word that it has tabs a server says what their lists go by:
for each entity the names of fields, and no value. The others then send with each row that they write the hash of each of those fields, as it was and as it
is. The server with the tabs judges the row by them as it judges its own, and the finds that filters are made of are in doubt only where the hashes meet
them. Hashes answer an equality (`equals`, `in`, `is-null` and their opposites); by a range or a text that is searched for the tab looks for itself.

Where a user's filter goes by more than that, only the database can say whether they may see the row, and to ask it the server needs the row's
key. That is sent only for such rows, only where a server said that it has such a filter, sealed with a key that the servers derive from their
secret for that message alone, and opened as the question is asked. How the servers reach each other
([Transports](../Run-Deploy.md#transports)) says whether it goes at all:

| `cluster-member@transport` | The key of a row |
|---|---|
| the cluster port (the default) | Is sent: TLS with the cluster's certificate at both ends |
| `ssh` | Is sent: each end proves that it has the cluster's key, and nothing is stored on the way |
| `notify` | Is not sent, as a message may be stored in the database, and not to any server while one is reached so. Such a list is then not told of the row, which is counted (`SilentBy`, `cluster-member`). Lists with no filter, and those whose filter goes by equalities of the row's own fields, are told all the same |

The key is never sent of an entity whose key is a secret (its name says token, secret or password, or it is encrypted) or that generic access may not read.

- **What is new to the others.** They know what a page's filter goes by a moment after it is made. So a page whose filter goes by something that no page of
  the server had in the last hour is told to be read again some seconds later, whether anything was written or not.
- **Very many rows.** Of a transaction that wrote more than 500 rows of an entity, or once a message has 40,000 hashes of fields, the others are told
  only that the entity changed: as of [more than 5,000](#lists) on the server itself.
- **A server of another version**, or one that missed messages, costs looks that find nothing.
- **Rights.** A right that is taken away on one server ends the pages on the others up to a second later, and in that time news may still go to them. They say only that
  something changed: what the page then shows is by the rights of that moment. Each server has a queue and a thread for each other, so one that hangs
  does not hold this up for the rest; it hears of it itself when it goes on, and one that takes in nothing is told that it missed messages. A server that stood still
  for three seconds or more takes it that it missed some.
- **A page that another server rendered** than the one with the tab's socket has its lists on the one that rendered it: neither a condition nor the filter
  of a user leaves a server. That one judges them, by the rights of the user as they are then and within its own limits and memory, and says to the
  other only that this part of this tab is to look. It lets them go when the page has moved on or the tab is gone, which the server with the socket says,
  and when the session ends or a right is taken away; if nobody says anything, after `expire-minutes` (15). When it is gone itself (a deploy, a crash),
  each of its parts is read again at a random moment of the minute after that is known, which is at once when it was started again and else a minute and a
  half after its last word: so what came into such a list may show two and a half minutes later. A server that names a part it did not render is refused, and
  that is logged. When it is the one with the socket that is lost, the lists held for its tabs go as soon as that is known.

A form edited together has its draft on each server with one of its editors. What is typed goes between them on a topic of its
own, `form-draft`, and of two values set at once all servers take the same one; of a text area each takes the changes of all,
with which texts of each page are in it and what the record has, so a page that comes to another server goes on there.
One that brings a text the server does not have yet sends it again a few seconds later, when the other servers were asked for it.
A page or a sheet is edited together from any server, and the version of a page is made once those who edit it have left on
all of them. Where the servers talk through the
database (`cluster-member@transport="notify"`) drafts are not sent, since a message may be stored there: a form is then edited
together by those on one server. Where only some servers do, those are left out and the others share their drafts.

### Agents

An agent can watch too: a record, a page, a sheet or what a screen shows, with the `watch` tool. It is told what changed and by whom, waits for it
or is woken by it ([Assist, Watching for changes](../ai/Assist.md#watching-for-changes)). An agent of another program does so over MCP, and one in
the cloud that is not at work is woken at an address that an administrator set ([MCP, Being woken](../ai/MCP.md#being-woken)). Such a watch is no tab: it lasts for hours, counts
for none of the limits below, and shows nobody as being at a record. Only the [lists](#lists) of a screen that it is of are in the limits of
lists, for its user, and are held by the same rules. When they lapse, or after `expire-minutes`, the server looks at the screen again and holds them anew.

An agent that edits a page is at it, though: the window "Also here" and the line over the editor name it with the user it works for and the section it
is on ([Assist, Pages edited together](../ai/Assist.md#pages-edited-together)). It counts as one who edits for two minutes after an edit, not
while it only said which section it works on. There is no chat with it, and it is told to those who see the
people of the page, by the names they may see. The window does not open by itself for the user's own agent.

## What is watched

Every entity but those that are cached (`cache="true"`), configuration (`use="configuration"`) or logs
(`use="logging"`). The `watch` attribute of an entity says otherwise:

| `watch` | |
|---|---|
| `true` | Changes are told, and those who have a record of it open may see each other |
| `changes` | Changes are told, and nobody is shown |
| `false` | Not watched: what is written often and is no part of a page, such as read marks, presence, the last use of a key and the signs of life of servers |

A new or deleted row counts as a change of the record it belongs to: those its `filter-through` relationships name, else
the one whose key begins its own (an order for an order item). Of a transaction that wrote more than 5,000 records of one entity,
or that wrote it before anyone had a page open, only that is known: every page with a record of that entity is told, and one
that has only the record they belong to is not. A row that comes into a list is told by the list's condition (next). Where the page has
no such list, it is told only of these:

- **A file or folder that comes into a folder of the resource database**, for those who list that folder: made, copied or moved
  there. A folder of a git drive is told of every commit, push and fetch of its repository, and shows a change only where its
  own list is another.
- **A file that comes to a record** (Mantle's `RecordContent` and `OrderContent`; the content of the other records belongs to
  them by its key or relationship), or is back from the trash.
- **A work item that comes into a project**, made there or moved, for the Backlog, the Timeline and any page that read the
  project.

A page is told nothing of the files of a drive that is a folder on the server's disk, whoever writes them: they are no records, and
no repository has them. Nor is it told of the first file of a drive nobody has put anything in. A `.qvue` screen that shows a day by its name (Today) may offer a refresh after midnight, when that is all that changed.

A write with SQL of your own is told only when the code says so, with `ec.entity.noteChanged(entityName, pk, fieldNames)`.

### Lists

A page that shows a list is told of a row that comes into it, leaves it or moves in it, whoever made, changed or deleted the row on
this server. Each `list` and `iterator` find of a page is held by its condition, from before its query until the page is gone, and at
its commit each transaction is judged by the conditions of the entities it wrote: each row once, as it was before the transaction and
as it is in the end. It is told as any other change: that the page may have changed, not which row or why.

- **Yes, no or perhaps.** Where the values do not say how the database would answer (raw SQL, full text, a comparison of texts by
  their order, a field that the write did not read, a term of another member of a view), the tab is told and looks for itself. An update that
  wrote no field of the condition or the order is not told.
- **The user's entity filter is judged apart, and never guessed.** Of a row it hides nobody is told, as they could learn from it that
  there is one. The values say it only when they were written or read in the transaction of the write: a value read before may be old. Where
  they do not (also for a filter through another record), the database is asked after the commit for that row, with the whole condition, and the
  tab is told when it is found.
- **A member that may be missing.** In a view with a `join-optional` member a row can be in the list for having none of it (`is-null`, `not-equals`). When
  the member's row comes, goes, or stops meeting its join, the row it is joined to counts as changed. A member's row that the filter hides
  from the user comes and goes untold. In a view within a view such a row is told of only where the values say who may see it.
- **What a write costs.** A transaction keeps the values of the fields that lists of the entity go by, and none with no list. Judging has a limit of
  steps for a commit (most often far less than a millisecond, a tenth of a second at the worst that was measured), whatever is searched for and however many lists there are: a long text counts by its length. Past it, or for
  more than 8 MB of values, it is as for one of very many rows, below.
- **What is not told.** A row that was deleted or left the list, where the values do not say that the user could see it: nobody can say it
  any more (`before`). A row past the limits for questions (`max-turn-asks`). One of very many (`rows`). One of another server whose key is not sent
  (`cluster-member`). They are counted in the system status (`EntityWatch`, `Silent` and by these names `SilentBy`). Not counted, as nobody can tell:
  - A row that comes into a list or leaves it because the *other* record of a filter with `_exists` changed (a part someone has in a task). Only a
    write of the row itself is judged, so write it too where that matters.
  - A row that such a filter hides after the write, and did not before: the database is asked and does not find it.
  - An update of a row that was read without a lock (`for-update`), when another transaction changed it between that read and the write: it is
    judged by the values that were read. So it may be missed, and a user may be told of a row that was just moved out of their sight.
- **Very many rows.** Of a transaction that wrote more than 5,000 rows of an entity, or that began while nobody had a page open, it is not known which
  rows they were. It is told to the lists with no entity filter, and to the pages that show a record of the entity, also when the filter of their
  user hides all the rows written: they learn that something of the entity changed. So a row that is made or deleted counts as a change of
  the record that owns it (an order and its lines) also for one who may not see the row.
- **Distinct finds and those of groups** (a view with a sum or a count, whether or not the find selects it, and a `having` condition) are lists too.
  Where their rows do not have the key of a record, a change of a field that they show is told as a row that comes, and so is one of a field that is in
  a sum. A user is told of a group only by a row in it that they may see. A row that only doubles one that is there costs a look that finds nothing.
- **Of a view only the members count that the find reads**: those of the fields that it selects, of its conditions and its order, and the joins between
  them. The rows of another one change nothing in the list.
- **What is no list:** `one` and `count` finds, and any that is not made with the user's own authorization (next). Those of a request that is no
  page of a tab (REST, an export) leave nothing behind, nor do those of a page that fails. Some lists are not followed, and counted as such
  (`not-followed`, [below](#limits-of-lists)).
- **A list that a service reads without the user's own authorization** (`disableAuthz()`, `runAsSystem`, `find` and `rows` of the
  [script library](../dev/JS-Globals.md#the-script-library)): its rows are told when they change or go, as records of the page. A *new* row is not,
  until the page is read again or [looks by the clock](#looks-by-the-clock): only the service knows who may see it. Read the list with `checkedFind` or `checkedRows`, where the user has the
  right to the entity, and it is followed as any other. How many such lists pages had is in the system status (`EntityWatch`, `ListsWithoutAuthz`, and by
  entity `ListsWithoutAuthzBy`), apart from those that a limit left out.
- **In a cluster** lists are told of what every server wrote, on whichever server the page was rendered ([how](#in-a-cluster)).

Equal conditions of equal filters are held once, however many tabs show them, and "now" in a date filter is the same condition at any time.
One takes about 3 KB with a short condition. The filter of a user is held once for all of their lists of an entity: one that names what they
may see of 50 projects takes some 70 KB, and a page of such lists 0.7 MB with all that the filter read. A condition is held in memory only; it is in
no message and no log.

### Limits of lists

A list past a limit, or of a kind that is not followed, is not watched by its condition: the page is told of the records it shows, and of no row that comes, but [looks by the clock](#looks-by-the-clock). Each is counted
under the name of its limit in the system status (`EntityWatch`, `ListsLeftOutBy`) and in the gauge `moqui.entity.watch.lists.left_out`. In the log
at `debug` is the same with the name of the entity, and why the map of a filter is not followed.

| Counted as | Limit |
|---|---|
| `max-tab-lists` | The lists of one tab, 100 |
| `max-entity-lists` | The different conditions of one entity, 1,000 judged whole and 1,000 more by one equality. The finds that maps of filters make are not among them: a write is judged only by those of its values, so each user may have finds of their own. Of finds that one row may all be of (by no equality, or by one that all have) there may be 1,000 of an entity too |
| `max-user-percent` | The part of one user, 10%, of the lists of an entity and of the memory for lists |
| `max-records` | The memory for all lists: 48 bytes for each record of `max-records`, and 16 MB at least |
| `length` | A condition of 128 KB with its filter, and one text of 4 KB in it |
| `page-finds` | 60 different finds that the maps of the filters of one page make |
| `find-rows` | 5,000 rows of one such find |
| `not-followed` | No limit: a nearest-vector find, one of a view that a script made, of a view that leaves out groups by a `having` condition of its own, or of views more than four deep in each other. Also a list with a filter whose map reads in a way that is not followed ([The rights of now](#the-rights-of-now)) |

16 MB hold the lists of some 160 users who have a filter that names 50 projects and a page of 5 lists each, or 130 with 15 lists, and only about 20
with a page of the issue tracker, whose filter reads much more. When they are used up a new list is not watched and the old ones stay. An
installation where some hundred people have the tracker open needs `max-records` set: 5,000,000 is 240 MB of lists, for some 300 of them.

Questions to the database are limited too (`max-turn-asks`, `max-tab-asks`), with 2,000 waiting at most, 1,000 rows for one list, a second
for one question and two for a turn. A list that several users have takes the turn of the one who has the fewest questions waiting, and a turn
begins with those who had none in the turn before. A row past these limits is told to nobody, and counted (`Silent`).

### Looks by the clock

A page with a list that is not held (read without the user's own authorization, not followed, or past a limit) looks at it by itself. So does
one with a list of a view that reads a member with a sum of its own, when the user has an entity filter: a row of that sum is told to nobody, as the database cannot be asked whether
the user may see it. What comes into such a list is told **up to two minutes** later (`unheld-look-seconds`), and not at once. The look is the user's own
request for the page: it finds what they may see and nothing else.

It does not go by the write, though that would be sooner. Nobody but the service knows whether the user may see the row, so a look a
moment after each write to the entity would say that something was written which the page does not show, and when. So the time of a
look goes by the part's own last load and by chance alone, between three quarters of the period and all of it, and no write, no
condition and no count of rows moves it. The chance keeps the tabs of a server from looking all at once, also after it was started again.

- The answer to what a tab says it shows names these parts with their seconds (`look`). Lists of what is not watched at all (configuration, logs) are
  not among them.
- Only a page in view that was used in the last five minutes looks, and another as soon as it is used again.
- When nothing is another nothing happens: what was typed, the focus, the scroll and an open dialog stay. What is another is looked at a second
  time, as some pages are another each time; then the page is said to have changed as for news of a list, without by whom, and is not loaded without the user.
- It leaves the waits after news as they are, and is no hit for the tarpit, nor is the second look. One that another server of a cluster answers than the
  one with the tab's socket counts as a request, as for news. A look sooner than three quarters of the period is the user's own request.
- How many there were is in the system status (`EntityWatch`, `ClockLooks`). Each costs what the page costs: to have a row told at once and no
  looks, read the list with `checkedFind`.

### The rights of now

A page is told of changes by the rights and the entity filters it was read with. When its user would be given others now it is told
nothing more but that it is to be read again, never why.

- **Rights:** the user's groups, what groups may do, the entity filters and the user's active organization. A membership that ends by its date is
  noticed when the page is read next.
- **What the map of a filter read** (`filter-map`): each of its finds is held as a list is. When a write may have changed what one answers, the database is
  asked for it again, and only another answer ends the page. What there is to tell waits meanwhile, until each find of the page has answered once after the
  change, and as before: a second or so, however many such writes come after it. The finds that news wait for are asked for first, in turns among the
  users whose news they are; at least a quarter of each turn is for the others. With many hundred finds in doubt it may be some turns. News that
  wait longer than five seconds are counted (`Late`). So what a map reads can be felt by all who have its filter: let it read nothing that they must not know of, such as every confidential record of the system. A write that
  does not say what the row was (a delete by its key alone, a value read before the transaction) may be of the finds of every user, and the database
  is asked for each: read a row of such an entity in the transaction that changes it.
- **What a setup service read** (verb `setup` with `read-only="true"`, called in a screen's always-actions): it puts into the user's context what
  the maps name, such as the organizations they work for and the facilities of those. Its finds are followed as those of a map are, once for the page. So
  they are no records of the page: of a field that it did not select nothing is told. A row that came by the user's own authorization is a
  record as well. Select only the fields that it goes by, with the one that it is ordered by if the first row counts. A right that begins or ends by
  its date with no write is noticed when something is to be told next, then the page is told only to read again: where the date is in the find, and
  where a `date-filter` or `filterByDate` sorts out the rows of a cached one, but not where the script compares dates itself. What it reads can be
  felt by all who have it, which is everybody for that of an app, as with maps: let it read nothing that they must not know of. Where such
  a service cannot be followed (below) its rows are records of the page, and its lists count as not held.
- **Now goes on.** A time that the map was given as now (`ec.user.nowTimestamp`, `conditionDate` with no date) stands for now in its filter and in its
  finds for as long as the page is open: a row of a part that begins later is told, and one of a part that ended is not. That holds for the exact time
  that was given. Any other of the last minute (one reckoned from now, or `new Date()`) may have been now or the end of somebody's right, so it only
  takes away: a comparison with it holds where it does with that time and with now, and a row of a part that begins after the page was read is not told
  until it is read again. One further back ("ended less than an hour ago") stays as it was given for as long as the page is watched, `expire-minutes` at most. And a
  map that finds ids by the time and gives those to its filter is asked for again within a minute, so such a right may begin or end that much later
  here. A list's own condition is no right: there a time of the last minute counts as now, at the cost of a needless look.
- **A map that cannot be followed** (SQL of its own, an `iterator`, a find by similarity, one of more than 5,000 rows, more than 60 finds for a page):
  the lists with that filter are not watched by their conditions. The records of the page are, as of one with no filter. What a map takes from
  elsewhere than the database (the session, a remote service) is not followed either and ends nothing, so a map should read what a right
  goes by with finds.
- **At some moment of a minute.** Each page is told so at a random moment within a minute, also when it is the only one: when it comes says nothing of
  when something was written, and many pages do not all read at once. For its filters a tab is told that once a minute at most. A page that nobody used
  for five minutes reads again only when it is used, and is told of nothing more until then.
- **In a cluster** a change of rights ends the pages on every server, up to a second later. What a map read is asked for again when a row that
  another server wrote may be of it; where it is not known which rows those were, when something waits for it and else within ten seconds. A turn asks
  for at most `max-turn-asks` of them.

## What a screen is about

The record of a screen's `<context record-entity="..." record-id="..."/>` is what the screen is about: those who have it
open may see each other. `viewers="false"` on it leaves them out (an HR case, a confidential issue). A script says the
same with `ec.entity.watchRecord(entityName, pk, {focus: true, viewers: false})`, after the screen's own check that the
user may see the record. Without `focus` it says only that the page shows the record and the user was given it. The functions
are in [JS-Core-API](../dev/JS-Core-API.md#ecentity).

## Settings

The `entity-watch` element of `entity-facade` in the conf. All take effect on a conf reload.

| Attribute | Default | |
|---|---|---|
| `enabled` | `true` | Off drops the registry and watches nothing |
| `expire-minutes` | `15` | How long a watch lasts at most |
| `max-records` | | The most watches of this server. Empty: 1% of the memory it may use, from 50,000 to 2,000,000 |
| `max-user-percent` | `10` | The part of them one user may hold, and of the memory for lists and of `max-entity-lists` |
| `max-tab-records` | `2000` | The most of one tab |
| `max-user-tabs` | `50` | The most tabs of one user |
| `max-find-rows` | `250` | The rows of one find that are watched |
| `max-tab-lists` | `100` | The lists of one tab that are watched by their conditions, each about 3 KB with a short condition of its own and next to nothing when others show the same. `0` for none |
| `max-entity-lists` | `1000` | The different conditions of one entity that are judged whole. Up to as many more are judged by one equality and the user's filter, so their tabs look more often than they need to; any after those are not watched |
| `max-turn-asks` | `100` | How many times in a turn (at most two a second) the database is asked whether users may see rows that came into their lists, up to 50 rows of one list together. Users take turns, and what is left waits for the next one: as many questions for each user, and 1,000 rows for one. Past that they are not told |
| `max-tab-asks` | `10` | The most of them for one tab |
| `unheld-look-seconds` | `120` | How often at most a page in use [looks by itself](#looks-by-the-clock) at a part with a list that is not held. `0` for never; any other below 30 counts as 30 |
| `co-edit` | `true` | Whether forms may be edited together. Pages, whiteboards and sheets are, whatever it says |

At the limit the user with the most watches loses their oldest. How many there are is in the system status (`EntityWatch`)
and in the gauges `moqui.entity.watch.*` ([Monitoring](../tools/Monitoring.md)). The status counts the lists too: how many are held, were
left out and at which limit ([Limits of lists](#limits-of-lists)) or are judged by one equality, how often pages looked by the clock, how often the database was asked, for how many rows
nobody could be told, how many news waited longer than five seconds for the finds of a filter, and how many parts of pages were to be read again for rights or a filter.
