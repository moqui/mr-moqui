# Account notices

What the owner of an account is told about its sign-in, in the application and by mail. The code is
`service/org/moqui/impl/AccountNotice.js`, the record `moqui.security.AccountNotice`, the mail the template `ACCOUNT_NOTICE`
(`screen/AccountNoticeEmail.xml`). It is on by default. What a deployer sets is in
[Run-Deploy](../Run-Deploy.md#account-notices).

## What is told

| What | When | To |
| --- | --- | --- |
| The account was locked for a while | At the wrong attempt that locks it, a password's or a code's | The account's address |
| The right password was given and no right code after it | Ten minutes later, when no sign-in the same way followed; at once when wrong codes locked the account | The account's address |
| A sign-in after failed attempts | When three or more came before it (`failures-before`) | The account's address |
| A sign-in from a new device | When the browser and network were not seen for 90 days ([the new-device notice](Attack-Surface-Admin.md#the-new-device-notice)); not beside the one above | The account's address |
| A new password, username, email address or sign-in provider | At the change | Every address shown to be the owner's: the account's, a verified one, a second factor's. A changed address: the one before it too |
| A second factor added or ended, codes to print made | At the change; a phone when a code came back from it | The same |
| A new app password, access token, SSH key, key for one service, or connection of an assistant (MCP) | When it is made | The same |
| Printed codes, an access token, an SSH key, a second factor or the password ends soon | 30, 7 and 1 days before (`reminder-days`), each once; not for one made for less time than that | The account's address |

Whether the person or somebody else made a change makes no difference; the mail says when it was another user. A notice says
what happened, when, from which browser and network (never the whole address), and what to do if it was not the reader. It
never holds a password, a code, a key or a link that signs in: its links open the page of the account's settings and the
sign-in page, where a password is reset. A customer of a PASS site gets the name and pages of their site, everybody else this
server's.

## What is not told

- What nobody changed: a hash made again at a sign-in, a code sent or used, a device's key that renews itself, seed data, an
  import, another server's sync.
- An account that nobody has used yet: its creation, a hiring, a registration, the first sign-in through a provider.
- A device's own key: its sign-in is the new device's notice. A SIP device or an end-to-end key of a chat signs in to no more
  than calls or a room.
- The recovery of a lost second factor sends its own notices ([Factor-Recovery](Factor-Recovery.md)).

An account closed for good (disabled by an administrator, or past its end) is told nothing, since nobody signs in to it any
more; one that is locked for a while is. An account with no address is told in the application alone.

## How often

One mail of a kind goes to an account in a day for attempts (`attempt-hours`) and in a quarter of an hour for changes
(`change-minutes`). The first goes at once. What follows waits, is counted, and goes in one mail at the end of that time. The
rows are locked while this is decided, so it holds for a cluster too. Whoever guesses at many accounts locks each: past 500
mails of locks in an hour (`lock-mails-per-hour`) the notices are in the application alone, and the log says so.

## What it cannot do to a sign-in

A request sends and waits for nothing. An attempt's notice starts from its row in the sign-in history, which a worker writes
after the answer, so the answer and its time are the same for a name with no account. A change writes its row in its own
transaction, so one that is rolled back is not told, and a worker sends it after the commit. A mail that fails is
tried three times in all, the last about half an hour after the first. With no mail set up the notice is in the application, and nothing waits.

## What a person can turn off

The mail of a reminder, as that of any notification (topic `AccountReminder`). No preference turns off the mail about an
attempt or a change (topic `AccountSecurity`): whoever got into the account would use it first.

## What stays open

- A mail tells of what happened and undoes nothing. The page it opens has the sessions and keys to end.
- Whoever holds the mailbox can delete the mail. The other addresses of the account and the application have it too.
- With `user-facade/login@history-store` off, attempts and new devices are not told; changes and reminders are.
- A row written by SQL or an import is told to nobody.
