## Inbox and writing mail

The Inbox shows the mail of all your mail accounts together, or of one account, folder or label. It keeps in step with
the mail server: what you read, move or delete here is done on the server too, as in any mail app.

### The rail

**Compose** writes a new message. The views: **Unified inbox** (every account's Inbox), **Flagged**, **Snoozed**,
**Scheduled**, **Drafts**, **Sent**, **Archive**, **Spam**, **Trash**, **Outbox** (mail waiting to go, and mail that
could not be sent) and **All mail**; Scheduled, Drafts, Spam, Trash and Outbox show once you have a mail account. Below
them, each account with its folders and labels, and your saved searches. An account whose sign-in or sync failed has
**Fix**.

### The list and the reading pane

Conversations are grouped by date. Hover a row for Archive, Delete, Mark read or unread, Flag and Snooze; tick rows (or
Select all, then "Every conversation in this view") to act on many at once. The **Reading pane** button puts the
conversation at the right, below, or off (it then opens in place of the list).

A conversation shows its newest messages with the older ones folded ("3 older messages"). Its toolbar has **Archive**,
**Delete** (in the Trash, **Delete forever**, which asks first and cannot be undone), **Report spam** (in Spam, **Not
spam**), **Mark unread** and **Snooze** (Later today, Tomorrow, This weekend, Next week, or a date and time; Unsnooze
brings it back now). Its **More** menu has Move to (a folder, or a new one), Labels, Flag, Expand all and **Print or
view source**. Each message has Reply, Reply all, Forward, Mark unread from here, **Unsubscribe** where a mailing
list offers it, **Block sender** for whoever manages the account (its mail then goes to Spam), and Report spam.

- Pictures from the web in a message stay blocked until you show them; **Always show** trusts that sender from then on.
- An attachment opens or downloads; **Save to Files** copies it into a folder of your drives ("name (2)" when the name
  is taken), when you have a drive.
- An invitation shows its event; where an app on this server keeps a calendar, with Yes, Maybe and No.
- **Link to a record** files the message on a record found by its id or name, and **Create a task**, **a request** or
  **an event** opens a form for a new one, where an app on this server keeps such records. Where none is installed the
  items still show, but Link to a record finds no record and Create answers that this is not available here.
- On a shared account you may only read, only Mark read and unread is offered, and there is no reply.

### Search

The search line takes words and operators: `from:` `to:` `subject:` `has:attachment` `label:` `in:` `is:unread`
`is:flagged` `before:` `after:` `older_than:` `larger:`. **Advanced search** has the same as fields (From, To, Subject,
Has the words, Does not have, Date within, Search in). **Save search** puts it in the rail.

### Writing a message

Compose opens at the bottom right; several can be open, minimized or popped out. **From** is an identity of an account
you may send from, with its signature. To, Cc and Bcc take addresses as chips; a message to Bcc alone goes to
"undisclosed recipients". The quoted message of a reply can be shown, hidden or removed. **Text blocks**, or `/` and a
shortcut, put in text you write often. Attach files by dropping them or with **Attach files**; **Attach from Files**
picks from your drives (My files first, Recent files, a folder or a search): a file over 25 MB, or a folder, goes in
as a link. The draft saves itself every few seconds.

- **Send** (Ctrl+Enter) holds the message in the Outbox for a few seconds (10 by default) with **Undo**, which brings it
  back to Drafts. Send's menu has **Send and archive** for a reply.
- **Schedule send** (Tomorrow morning, Tomorrow afternoon, Monday morning, or a date and time) keeps it in Scheduled;
  **Cancel send** there takes it back.
- **Discard** asks first when there is something in it.
- A message with no recipient, or with files still uploading, is not sent. A send refused because your right to send
  from the account was taken away says so, and the message stays open.
- With no account to send from, Compose says so: add a mail account, or ask the owner of a shared one for send access.

Mail that could not be sent stays in the Outbox with what the server said, and **Edit and retry**.

### The message page

Print or view source opens one message on a page of its own: its header, body, attachments, the records it is filed on,
and its headers and source (folded). It has **Open in Inbox**, **Reply**, **Download .eml**, **Print** and Link to a
record; **Resend** sends a bounced message, or mail the system sent, again, after asking.

### Keys

`j` and `k` next and previous conversation, `o` or Enter open, `u` back to the list, `e` archive, `#` delete, `!` spam,
`r` reply, `a` reply all, `f` forward, `s` flag, `b` snooze, `l` labels, `v` move, Shift+I and Shift+U read and unread,
`x` select, `c` compose, `/` search, `z` undo, `]` and `[` archive and open the next or previous. `g i`, `g s`, `g t`,
`g d` and `g a` go to the Inbox, Flagged, Sent, Drafts and All mail; `g l` to a folder or label by name.
