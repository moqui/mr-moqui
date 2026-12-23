# Recovering a lost second factor

A person who lost their phone and has no printed code cannot sign in. This page is how they come back, who may let them, and
what stops somebody else from coming in the same way. It is built to OWASP ASVS v5.0.0-6.4.4
([proofs](proofs/V6-Authentication.md)): whoever recovers an account shows who they are as well as when the factor was set up.

The first answer stays a **printed code**: have people print some (their own account page) and keep them apart from the phone.

One service has all the rules: `org.moqui.impl.FactorRecoveryServices` (`service/org/moqui/impl/FactorRecovery.js`), with one
record, `moqui.security.FactorRecovery`. The pages are Admin's User page (mr-boss), the User Account page of Tools for a server
without it, `/Login`, `/SecondFactor` and `/FactorRecovery` of the webroot, and Account/FactorRecovery of a PASS site.

The code is taken on web pages only: the server's sign-in page and a PASS site's. The terminal's sign-in dialog, `ssh`,
`/rest/login` and the client apps' own forms do not take it.

## In short

- A recovery ends nothing by itself. The present second factors work until the new one is set up, and signing in with one of
  them cancels the recovery.
- Using it takes the **password and the recovery's code**. They open one page: the setting up of a new authenticator app, for
  thirty minutes, in that session. The app's first code ends every earlier factor and printed code, the other sessions, the
  login keys (apps, access tokens, MCP clients) and the app passwords, and signs the person in, in one transaction. SSH keys
  and phones stay, as with "sign out everywhere"; end them on the User page if the lost device held them.
- The account is told, with a link that cancels and needs no sign-in: at its address, at every address the owner verified, at
  its email factors, at its verified phones (where codes by text message are on), and in the apps it is signed in to.
- A new password or address, the end of the account, and a closed account each cancel it.
- One recovery is open at a time, and three of a kind start in a week.

## An administrator verifies the person

For everyone who signs in to the applications. On the User page, **Recover second factor**:

1. Verify the person yourself: in person, by a video call with someone who knows them, or by a call to the number on their
   employee record. Mail and chat are not on the list, because whoever has the account can send both. Write down what you did.
2. You get a code of sixteen digits, shown once, good for an hour (`staff-code-minutes`). Read it to the person in that same
   conversation.
3. They sign in with their password, choose "I lost my second factor", enter the code and set up a new app.

It needs `ADMIN_IDENTITY_MANAGE`, everything the account itself holds (`heldBeyond`), and a sign-in in the last five minutes.
Nobody recovers their own account.

An account that holds a **sealed permission or is in a privileged group** needs a second administrator, with the same rights
and a recent sign-in of their own, who approves it on the same page within a day. The first one then shows the code. Where no
other administrator could approve it, the server's operator does:

```sh
moqui operator factor-recovery               # what waits, how the person was verified, and who could approve it
moqui operator factor-recovery approve 100123
```

The command is root's and the operator group's, not the server's own user's, and refuses while a second administrator could
approve. An administrator who is the only one, and loses their factor, has nobody to start a recovery: give a second person
the rights, or keep printed codes in a safe.

## A customer waits

For an account of a PASS site that is in no user group. After the right password, "I lost my second factor":

1. A link is mailed to the account's address. It works for a week and does nothing until its button is pressed.
2. Then the account waits three days (`customer-wait-hours`, 24 at least). A notice goes out at the start and a day before the
   end, to every contact above.
3. A code is mailed to the account's address, good for 24 hours, at that site only.

The page answers the same for every account. Whoever is sent no link (an account in a user group, one of a server where
everyone owes a second factor, one past its limit) reads on the page that who works here asks an administrator; the log has the
reason.

The steps are made by the job `factor_recoveries`, every ten minutes, one recovery a transaction, which holds its row: of two
servers one does it. A mail that is not taken by the mail server undoes its step, and the next run tries again. The wait counts
from the first notice, and the code comes a day after the second at the earliest, however long the server was down. A step a
week late ends the recovery.

## Settings

`user-facade/factor-recovery` ([Run-Deploy](../Run-Deploy.md)): `customer-wait-hours` (72), `staff-code-minutes` (60, 5 to
1440), `customer-enabled` (`true`; `false` leaves every account to an administrator).

The mails go by the four email templates `FACTOR_RECOVERY_LINK`, `_NOTICE`, `_CODE` and `_DONE`, over the mail server `SYSTEM`:
each needs its From address, as `PASSWORD_RESET` does. Without one nothing is mailed and the log says so: a customer's recovery
does not start, and an administrator's goes on with the person not told.

The Cancel link of an administrator's recovery starts with the `webHostName` of the email template `FACTOR_RECOVERY_NOTICE`,
else the link base URL of its mail server, else the webroot's own address. A site's links start with its canonical host. None
is taken from the request.

## What an attacker meets

| Who | What stops them |
|---|---|
| knows the password | the link and the code go to the mailbox; the page shows neither, and a wrong code counts as a failed sign-in |
| reads the mailbox | nothing is mailed without the password, and the code opens nothing without it. A mailed reset password does not count: it only changes the password, which asks for the second factor |
| has both | three days, and two notices to every other contact of the owner. **With a mailbox that is the only contact, an attacker who deletes the notices is stopped by the owner's own next sign-in, which cancels it, and by nothing else.** A second verified address or phone is what helps |
| talks an administrator into it | the administrator has to say how they saw or called the person, over their own name; a mail or chat is no choice; the owner is told at once and can cancel; the code goes to the caller only by that channel, and opens nothing without the password |
| is an administrator | cannot do it alone for an account with sealed access or more than their own; for another account they leave their name, the note and the notice to the owner, and still need its password. One who also holds `ADMIN_PASSWORD` can set that password, and one who may change the address can change it before the notice goes out: each is on the audit log, and nothing else stops the two together (v5.0.0-6.4.6 is open) |
| approves their own request | refused; a second account of the same person is not known to the server, so give the permission to people, not accounts |
| has a stolen session | the owner's: starts nothing, as a recovery is of a sign-in under way. An administrator's: a sign-in in the last five minutes is asked for |
| guesses, reuses or moves a code | sixteen digits, behind the lock of failed sign-ins; its hash is deleted when it is taken; it is the account's alone, and a site's code works at that site |
| wants to lock the owner out, or fill their mailbox | nothing ends before the new factor works; three links a week, each good for a week, need the password; five asks in ten minutes a requester |
| asks whether an account exists | the page is after the right password, answers the same, and the work is done after the answer |

A code that was entered and not used, a closed browser for example, is spent after half an hour; the old factors still work.

## No other way

Ending a factor of somebody else, or adding one for them, is the same as recovering it, so it is refused for an account whose
sign-in asks for a second factor (`check#AccountAction`, `factorChange`): the User page's Reset (gone; Mantle's
`reset#Authentication` answers `FACTOR_RECOVERY`), and `invalidate#UserAuthcFactorEntry`, `create#SingleUseAuthcCodes`,
`create#SingleUseAuthcFactor`, `create#UserAuthcFactorTotp`, `...Email`, `...Sms` and `setup#UserAuthcFactorTotp` from Tools or
any other caller. `UserAuthcFactor` and `FactorRecovery` are closed to the entity REST API and the entity screens. These stay:

- a user ends and adds their **own** factors after a recent sign-in, which asked for the factor;
- an administrator sets up the first factor of an account whose sign-in asks for none;
- code that disabled authorization answers for itself: an invitation's set-up of the first factor does.

## Evidence

Each step is a row of the audit log on the account (`factorRecovery`: who, in which session, how verified, the note) and a
security event, `factor_recovery` ([Incident-Response](Incident-Response.md)). The code, the links' tokens and the new secret are
in none of them. The record keeps hashes; the Cancel token, which each notice repeats, and the new app's secret, until its first
code, are encrypted, and all of it is emptied when the recovery ends.
