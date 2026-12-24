# Account notices

What the owner of an account is told about its sign-in, in the application and by mail. The code is
`service/org/moqui/impl/AccountNotice.js`, the records `moqui.security.AccountNotice` and, for each address,
`AccountNoticeMail`, the mail the template `ACCOUNT_NOTICE` (`screen/AccountNoticeEmail.xml`). It is on by default. What a
deployer sets is in [Run-Deploy](../Run-Deploy.md#account-notices).

## What is told

| What | When | To |
| --- | --- | --- |
| The account was locked for a while | At the wrong attempt that locks it, a password's or a code's | The account's address |
| It was locked by a session of its own | The same, when the wrong attempts came from a browser or key that is signed in to it, or a browser that was: somebody else may be using it | The account's address |
| The right password was given and no right code after it | Ten minutes later, when no sign-in the same way followed; at once when the account was locked after it | The account's address |
| A sign-in after failed attempts | When three or more came before it (`failures-before`) | The account's address |
| A sign-in from a new device | When the browser and network were not seen for 90 days ([the new-device notice](Attack-Surface-Admin.md#the-new-device-notice)); not beside the one above | The account's address |
| A new password, username, email address or sign-in provider | At the change | Every address of the owner, [below](#who-gets-a-mail) |
| A second factor added or ended, codes to print made | At the change; a phone when a code came back from it | The same |
| A new app password, access token, SSH key, key for one service, or connection of an assistant (MCP) | When it is made | The same |
| Printed codes, an access token, an SSH key, a program's key for one service (the AI gateway, tasks, a terminal, Git), a second factor or the password ends soon | 30, 7 and 1 days before (`reminder-days`), each once; not for one made for less time than that | The account's address |

Whether the person or somebody else made a change makes no difference; the mail says when it was another user. A notice says
what happened, when, from which browser and network (never the whole address), and what to do if it was not the reader. It
never holds a password, a code, a key or a link that signs in: its links open the page of the account's settings and the
sign-in page, where a password is reset. A customer of a PASS site gets the name and pages of their site, everybody else this
server's.

## Who gets a mail

A change is told to the account's address, each address the owner verified, a second factor's mailbox (one ended within the
days below too), and, after the account's address was changed, to the one before it: of the new address itself and, for 30
days (`prior-address-days`), of every other change. So whoever moves an account to their own mailbox first does not go on
unseen. Each address has its mail and its tries for itself: one that fails holds up no other, and none gets it twice.

An address that was changed in the last 30 days is not known to be the owner's until they verify it or prove it as a second
factor. The one the account had before those changes counts as theirs.

## What somebody with the account can send to others

They can set the account's address to a stranger's. What the stranger gets:

- **How often.** Five mails a day at most, all kinds of notice together. Of several addresses tried in a row only the one
  before the first change of a mail and the present one get it, not those in between. The log says when the five are used.
- **What it says.** This server's own sentences, the time, a masked address (the first letter of its name and domain, and what
  the domain ends with), and the browser and network of the change. No name that somebody gave: no username, no name of a key.
- **Which address.** One plain address; a list of them is refused, and mailed to nobody.

After 30 days with no change the address counts as the owner's, as does the one an account was made with. Its mail has the
username and the names of keys, on one line, at most 40 characters, without links, addresses, or the dots of a host's name; a
username that is an address is masked. There are at most four mails a day for each of the seven kinds of change and one for
each of the four of attempts. So a stranger whose address an account keeps can get a short name in a mail whose other words
are fixed, some times a day, until an administrator ends the account.

Two mails go the way of any notification, to the account's address alone and with no words of the person's when that address
is not known to be theirs: a sign-in from a new device, one for each browser and network not seen in 90 days (its mail never
has such words), and a reminder, one at each of its days.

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
(`change-minutes`), at most four in a day of one kind of change. The first goes at once. What follows waits, is counted, and goes in
one mail at the end of that time. Each kind has its own count, so many changes of one hide no other. Of changes that wait five
are kept one by one, and the last stands for all after them. The account's row is locked while this is decided, so it holds
for a cluster too.

Whoever guesses at many accounts locks each: past 500 mails of locks in an hour (`lock-mails-per-hour`) the notice is in the
application at once and its mail goes out as soon as the hour has room, the longest waiting first. The log says so. The lock of
a session of the account's own does not count.

## What it cannot do to a sign-in

A request sends and waits for nothing. An attempt's notice starts from its row in the sign-in history, which a worker writes
after the answer, so the answer and its time are the same for a name with no account.

A change's row is written right after the commit of the change, in a transaction of its own. So one that is rolled back is not
told, and a notice that cannot be written, or waits for a lock, undoes no change: the log says it. A server that stops in that
moment tells nothing of the change. A worker sends the notice.

A mail that fails is tried three times in all, the last about half an hour after the first; then the log says it was given
up. Each try is counted before it is made, so an error of any kind ends them. A time zone or language of the account that this
server does not know is left out, one part of a notice that cannot be shown leaves the rest, and the application's notice and
each mail go for themselves. An account is refused a time zone that this server does not know (the rule `UserAccountTimeZone`).

With no mail set up the notice is in the application, and nothing waits; Admin's Readiness shows it (Account notice mail). A
reminder's mail is that of any notification: it is tried once, and the reminder is in the application.

## What a person can turn off

The mail of a reminder, as that of any notification (topic `AccountReminder`). No preference turns off the mail about an
attempt or a change (topic `AccountSecurity`): whoever got into the account would use it first.

## What stays open

- A mail tells of what happened and undoes nothing. The page it opens has the sessions and keys to end.
- Whoever holds the mailbox can delete the mail. The other addresses of the account and the application have it too.
- An intruder who changes the address and waits 30 days to go on is told of to the new address alone. The change of the
  address itself was told to the one before it.
- The address before a change hears of the owner's own changes for those 30 days, whoever has it now.
- With `user-facade/login@history-store` off, attempts and new devices are not told; changes and reminders are.
- A row written by SQL or an import is told to nobody.
