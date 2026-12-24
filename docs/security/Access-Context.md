# Context in access decisions

What the server looks at besides who the user is and what they are granted, and what it does with it. The rules on
functions, records and fields are the grants' ([Admin](Attack-Surface-Admin.md), [Web](Attack-Surface-Web.md)); a context
below only narrows them, and none ever grants anything. The numbers are the settings' (`MoquiDefaultConf.xml`), named here and not repeated.

| Context | Where it counts | Threshold | What happens |
| --- | --- | --- | --- |
| Client address against `ipAllowed` of the account or one of its groups | Every sign-in with a credential, each request of a session, and once a minute an open notification, terminal, Agent Code or run event stream | The patterns of the row; none is any address | A sign-in is refused; an open session ends, and its next request finds the sign-in page. A sign-in that gives no address is refused where a list holds ([Web](Attack-Surface-Web.md)) |
| Client address against a device's `ipAllowed` | Each request of a [shared device](Shared-Devices.md) | The patterns of the row | The request is refused and logged |
| How much a client asks, and its failures | Every request, where `web-protection` is on; the SSH server always | `rate-limit` and `ban` of `web-protection` | 429, or refused for the ban's time, whoever the user is ([Web](Attack-Surface-Web.md)) |
| Failed tries on one account | Every password, code and recovery code | `user-facade/login@max-failures`, `@disable-minutes` | The account waits, from any address |
| Time since the user proved who they are | Actions on credentials, factors, other accounts and snapshots | Five minutes (`require#RecentAuth`) | Asked to sign in again, then the action goes on ([Recent sign-in](Recent-Auth.md)) |
| Time without a request, and the session's age | Every session | `session-config@timeout`, `@absolute-hours`; a device's `idleTimeoutMinutes` | The session or the device ends |
| How the user signed in | What an account must have for a sign-in (`requireAuthcFactor` of its groups); what a login key, access token or app password may do | The key's scopes | A second factor is asked for; a call outside the scopes is refused ([Credentials](Credentials.md)) |
| The server's own machine or anywhere else | A command line or a host session in the browser; the first administrator's setup | `terminal@remote`, `@remote-reauth-minutes`; `login@initial-admin-local` | From elsewhere a terminal is refused, or with the setting taken over HTTPS after a recent enough sign-in ([Terminal](../ui/Terminal.md)); a setup asks for its secret |
| The page's own site (`Origin`) | Writes and sockets of a browser | The server's own origin and `allow-origins` | Refused ([Web](Attack-Surface-Web.md)) |
| A browser the account has not used | A sign-in | No earlier sign-in like it in the history | Nothing is refused: the owner gets a notice ([Admin](Attack-Surface-Admin.md#the-new-device-notice)) |

The client address is the connection's peer, or what a proxy in `trusted-proxies` says; a header from anybody else is not
read. An address is not a person: people behind one address share its limits, and one person may use several. A list
that names only IPv4 addresses refuses the same person over IPv6.

A change holds at once: a grant, membership or `ipAllowed` list written through the services from the next check, also
for work under way, and in an open socket or stream within a minute. A service call already let in finishes under the
grant that let it in. A list that would shut its own writer out of their account is refused.

## Not used

These decide nothing, and a deployment that needs one puts it in front of the server (an identity provider's or a
proxy's rule) or in its own services:

- the time of day or the day of the week;
- the place an address is in, or a journey too fast to be one person's;
- the health of the device: its system's version, encryption, management or lock;
- a score of risk made of several of these, or of how the user usually works.
