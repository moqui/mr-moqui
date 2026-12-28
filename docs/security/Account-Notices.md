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
| The password was set with a sign-in code that somebody made for the account ([Sign-In-Pathways](Sign-In-Pathways.md#a-sign-in-code-from-somebody-who-helps)) | When it is used: who made the code, by name, and when | The application alone, also with `enabled` off; the new password itself is told as any |

Whether the person or somebody else made a change makes no difference; the mail says when it was another user. A notice says
what happened, when, from which browser and network (never the whole address), and what to do if it was not the reader. It
never holds a password, a code, a key or a link that signs in: its links open the page of the account's settings and the
sign-in page, where a password is reset. A customer of a PASS site gets the name and pages of their site, everybody else this
server's.

## Who gets a mail

An attempt and a reminder are told to the account's present address alone. A change is told to more of them, and what each gets
depends on what the address is to the account:

| The address | Is told of | Names | Most in a day |
| --- | --- | --- | --- |
| Proven: verified, or a second factor's mailbox once a code sent to it was given back (one ended within the days below too) | Every change | Yes | None |
| The account's, not changed for 30 days | Every change | Yes | 8 from the account |
| The one before the changes of the last 30 days | Every change for 30 days (`prior-address-days`), so whoever moves an account to their own mailbox does not go on unseen | No | 8 from the account |
| One the account was given in the last 30 days: the present one, the last two it had for a day, and of a move the one it left | The same | No | 5 from the account, 8 from all accounts |

- **The move itself.** The address an account moves away from is always told of that move, whatever else it got that day, when it
  was the account's for a day.
- **Names** are the username and the names of keys, devices and assistants. The browser and network of a change are no names:
  every mail has them.
- **8 in a day** (`address-mails-per-day`) is by a hash of the address without its case and without a tag after a plus. An address
  that an account was given lately has them over all accounts, so many do not write to one stranger. One the account has had
  has them from that account, so nobody uses up its owner's mails with other accounts. What is told to a proven address is
  neither limited nor counted. A mail that these two limits keep back is not sent later: the notice is in the application, and
  the log says so.
- Each address has its mail and its tries for itself: one that fails holds up no other, and none gets it twice.

No request says that an address is proven: the services that add a second factor always store it as one to prove.

## What somebody with the account can send to others

They can set the account's address to a stranger's. What the stranger gets:

- **How often.** Eight notices a day at most for the 30 days after they set it, however many accounts are used, and one more from
  each account that had the address for a day and moves away from it. Of several addresses tried in a row only the one before the first change of a mail and the
  present one get it, not those in between.
- **What it says.** This server's own sentences, the time, a masked address (the first letter of its name and domain, and what
  the domain ends with), and the browser and network of the change. No name that somebody gave.
- **Which address.** One plain address; a list of them is refused, and mailed to nobody.

After 30 days with no change the address counts as the account's own, as does the one an account was made with. Its mail has
the names, on one line, at most 40 characters, without links, addresses, or the dots of a host's name; a username that is an
address is masked. So a stranger whose address an account keeps, or was made with, can get such a name in up to eight mails a
day from each such account, whose other words are fixed, until an administrator ends the account. After such an account moves
on, the address gets up to eight a day from it for 30 more days, without names. This takes 30 days with the address, or
somebody who may create accounts: an account that was only moved there and on again stays within the eight of all accounts.

Two mails go the way of any notification, to the account's address alone:

- A sign-in from a new device, one for each browser and network not seen in 90 days, without names. An address that is not
  proven gets no more of them once it had eight that day, notices and these together; the application tells the others. They take nothing
  from the eight of the notices, so together it is 16 at most: over all accounts for an address given to one lately, else from each account.
- A reminder, one a day at most, without names when the address was changed in the last 30 days. It is not counted.

## What is not told

- What nobody changed: a hash made again at a sign-in, a code sent or used, a device's key that renews itself, seed data, an
  import, another server's sync.
- An account that nobody has used yet: its creation, a hiring, a registration, the first sign-in through a provider, one made by
  the invitation to a household.
- What the account's own user accepted: joining a household by an invitation.
- A device's own key: its sign-in is the new device's notice. A SIP device or an end-to-end key of a chat signs in to no more
  than calls or a room.
- The recovery of a lost second factor sends its own notices ([Factor-Recovery](Factor-Recovery.md)).

An account closed for good (disabled by an administrator, or past its end) is told nothing, since nobody signs in to it any
more; one that is locked for a while is. An account with no address is told in the application alone.

## How often

One mail of a kind goes to an account in a day for attempts (`attempt-hours`) and in a quarter of an hour for changes
(`change-minutes`), at most four in a day of one kind of change, and within the limits of an address [above](#who-gets-a-mail). The first goes at once. What follows waits, is counted, and goes in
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
told, and a notice that cannot be written undoes no change. Whoever made the change waits for that row, three seconds at most
when something holds a lock on the notices; then it is given up, and the log has an error that names the user and the changes
they were not told of. A server that stops in that moment tells nothing of the change. A worker sends the notice.

A mail that fails is tried three times in all, the last about half an hour after the first; then the log says it was given
up. Each try is counted before it is made, so an error of any kind ends them. A time zone or language of the account that the
server refuses when it is used is left out, whatever the reason, one part of a notice that cannot be shown leaves the rest, and
the application's notice and each mail go for themselves. An account is refused a time zone that this server does not know, and
stores the name alone (the rule `UserAccountTimeZone`).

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
- An address that was never verified has its limits. An intruder can use up the day's mails with changes that are told, and go on
  with others, the password's among them, that are in the application alone. For an address the account was given in the last 30
  days they can do so with other accounts too, and with the mails of locks as with those of changes. The move to another
  address is told all the same. A verified address, or one that is a second factor of the account, has no limit: where people
  must hear of every change, have them verify their address, or require an emailed second factor. A higher
  `address-mails-per-day` helps less: the five from the account to an address given lately stay.
- With `user-facade/login@history-store` off, attempts and new devices are not told; changes and reminders are.
- With `server-stats@visit-enabled` off, new devices are not told: no sign-in has a device to compare. A right
  password that waits for its code is told from one never finished by the key of its session (`UserLoginHistory.sessionKey`),
  so one whose browser is started again before the code is told as not finished.
- A row written by SQL or an import is told to nobody.
