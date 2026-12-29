# Recovering a lost second factor

> Archived 2026-12-25: built, nothing open. The guide is [docs/security/Factor-Recovery](../../docs/security/Factor-Recovery.md).

Status 2026-12-23: design approved as written, and built: the guide is
[docs/security/Factor-Recovery](../../docs/security/Factor-Recovery.md), and [As built](#as-built) has where it differs. It closes ASVS v5.0.0-6.4.4 for PASS and BOSS and the open half of
SEC-BOS-145 ([proofs](../../docs/security/proofs/V6-Authentication.md), [Remaining-Work](../Remaining-Work.md)).

## The problem

A person who loses their phone and has no printed code cannot sign in. The requirement: whoever recovers the account
must show who they are as well as they did when the factor was set up.

- **BOSS staff.** An administrator ends the factor on Admin's UserDetail (`resetAuthentication` in mr-mantle
  `party/Identity.js`) with an optional reason. The password alone then enrols a new factor. Whoever knows the password
  and talks an administrator into the reset has the account.
- **PASS customers.** There is no recovery at all. The site's staff would have to use the staff reset.

Printed single-use codes (`create#SingleUseAuthcCodes`) stay the first answer and are not changed.

## One record, two ways to it

A recovery is a row, `moqui.security.FactorRecovery`: the account, the factors it will end, how it was verified and by
whom, a hash of its one-time code, when it may be used, when it expires, and its status (Requested, Ready, Used,
Cancelled, Expired). The old factor keeps working until the recovery is used, and a sign-in with it cancels the recovery.

Using a recovery takes **the password and the recovery code**. It ends the old factors, opens enrolment and nothing else,
and signs the person in only after the new factor is confirmed. It also ends the account's other sessions, keys and app
passwords. Wrong codes count as failed sign-ins, as any factor's do.

### BOSS staff: an administrator who checked

1. The administrator picks how they verified the person: in person, by a video call with someone who knows them, or by
   calling the number on their employee record. Mail and chat are not choices, since a taken account can send both. A
   note is required.
2. The administrator gets a recovery code, shown once, to give over that same channel. It lasts one hour.
3. The person signs in with their password and the code, and enrols.
4. For an account that holds a sealed permission, a second administrator must approve before the code is made.

The present Reset button starts this instead of ending the factor at once.

### PASS customers: the mailbox and a wait

A customer enrolled with a password and a mailbox, so recovery asks for both, and adds time for the real owner to object.

1. After the right password, the second factor page offers "I lost my authenticator". This mails a link to the address
   on the account; following it makes the request.
2. The account waits **72 hours**. A notice with a Cancel link goes out at the start and again a day before the end, to
   the mailbox and to any other validated contact.
3. Then a recovery code is mailed, good for 24 hours. Password and code lead to enrolment.
4. A change of address or password during the wait cancels the request.

An account that signs in to BOSS too, or is in a group whose `requireAuthcFactor` is set, cannot use the PASS way: it
goes to an administrator.

## Limits, records and settings

- One open recovery an account; three requests a week. The page answers the same whether or not a request was made.
- Each step writes the security event log and the account's audit rows: who, how verified, the note, never the code.
- `user-facade/factor-recovery`: `customer-wait-hours` (72), `staff-code-minutes` (60), `customer-enabled` (true).

## Size and tests

About 500 lines: the entity and four services in the framework (request, approve, use, cancel), Admin's dialog and the
approval in BOSS, two pages in PASS, and the mail templates.

Proofs under 6.4.4, black-box: the code without the password is refused, and the password without the code; a code works
once; the PASS code is refused before the wait ends; the old factor's sign-in cancels it. In-process: no code is stored
in clear, and a sealed account needs a second administrator.

## The owner's decisions (2026-12-23)

1. A customer waits 72 hours.
2. An account with sealed permissions needs a second administrator. Where an instance has only one, `moqui operator`
   approves.
3. PASS customers may start a recovery themselves; it is on by default.

## As built

Where the design left a choice or did not work as written, the safer way was taken (2026-12-23):

- **The old factors end when the new one gave its first code**, in one transaction, not when the recovery's code is entered. An
  enrolment left half done never leaves the account with its password alone. The enrolment lasts 30 minutes, in the session that
  gave the code.
- **A second administrator** also approves for a member of a privileged group, not only for a holder of a sealed permission. A
  request waits three days for it. Who asked shows the code; who approved does not. Access that ended in the last 30 days, or
  begins later, counts, and access given after the approval needs another.
- **`moqui operator` approves, or starts a recovery, only where no administrator could**: an instance's only administrator who loses
  their own factor has nobody else to ask. No job, script or request can do it in its place.
- **An account in any user group**, now, in the last 30 days or from a later date, is an administrator's to recover, whether or not
  it opens BOSS.
- **A code makes one new factor**, and is not spent by being entered: the password and the code open the setting up again, with
  another secret, for as long as the code is good.
- **No mail, no offer:** a site offers a customer's recovery only where all four of its mails can be sent.
- **A changed address or password cancels** an administrator's recovery too.
- **No other way:** an administrator neither ends nor adds a factor of an account whose sign-in asks for one.
- **On web pages only.** The terminal's sign-in dialog, `ssh`, `/rest/login` and the client apps' own sign-in forms do not take a
  recovery's code; the person uses the sign-in page of the server or the site.
