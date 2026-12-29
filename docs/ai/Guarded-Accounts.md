# Guarded accounts: no AI for an account, or around it

An account that others look after, such as a child's, can be kept from every language, speech and image model. The framework
permission `GUARDED_ACCOUNT` marks it. The framework grants it to no group: an application grants it to its group of such
accounts (IronStone HOME: `HOME_CHILDREN`). It restricts, so no session, key or Assist setting withholds it (`NEVER_WITHHELD` in
`crates/moqui-core/src/user/withhold.rs`), and it counts from the next question after it is granted.

It is not `EXTERNAL_USER`: its holder is one of the organization's own people and sees others' presence, record rooms and
record folders as anyone does. What the two share is that no model works for either.

Whoever looks after the account can allow it some of what is refused at the start ([What it is allowed](#what-it-is-allowed)).

What reads the mark and the policy is one file, `crates/moqui-core/src/user/models.rs`. Everything that would reach a model asks it one of three things.

## For the account

`models_refused(user, use)` answers yes for a guarded account and for an external user, whatever the use:

- the agent permissions are never theirs, whatever a group grants (`AGENT_PERMISSIONS`: `AgentUse`, `AgentAdmin`,
  `AgentAudit`, `AgentWatchAll`, `LlmGatewayUse`, `A2aServerUse`, `McpServerUse`), so there is no Assist, no MCP or A2A
  server and no gateway for them;
- no run starts for them on any surface, and one under way ends at its next step;
- no text service, `ec.llm` call (nor [`call#Model`](Gateway.md#from-a-services-script), which is one, or an answer it kept), embedding of a text of theirs, image, video, speech to text or reading aloud is made
  for them;
- they decide no agent's request in a chat room, and `!assist` in chat does nothing for them.

An external user may be allowed one thing, a question answered from published articles ([Outside answers](Outside-Answers.md),
`outside_answer_allowed`). A guarded account never is, whatever a group grants.

## Around the account

`agents_kept_from(user)` is asked of the others' agents, and answers no for an account whose policy has `allowAgentsAround` on.
With several guarded accounts in a room or a call, what follows holds until every one of them has it on. It gives the account no
model of its own: an agent answers what others ask in the room and not what the account asks, and the account starts no captions
and, as the host of a call in a room that keeps transcripts, no transcript.

- **Rooms.** No agent is added to a room with a guarded account in it, made with one, or given the agent's role there
  (`ChatServices.check#AgentMembers`). A guarded account may join a room an agent is in: the agent then says once for each
  mention that someone in the room has an account without AI, and does nothing. Agents working elsewhere do not read the room
  and do not post in it (`find#AgentHiddenRooms`, reason `guardedMember`). A room that also has people from outside follows
  this rule, the stricter one: a presenter takes no request there either.
- **Calls.** While a guarded account is in a call nobody turns on captions, Assist or a transcript (`guardedInCall`), and no
  agent or presenter joins one that it, or a member of the call's room, is in. When it joins, the captions, the transcript and
  the agents of the call stop before its sound comes in, and the other users in it are told why (a guest or a phone is
  not). They do not start again by themselves when it leaves. The same happens at once when somebody in the call becomes a guarded
  account, or `allowAgentsAround` is turned off for one (`recheck#GuardedCalls`).
- **Voices in a place** ([Comms](../tools/Comms.md#voices-in-a-place)), as in the streets of a 3D town. They reach no model and are not recorded or
  written down, and everybody in the same space hears them, strangers too. Whether a guarded account may be there is for the component whose place
  it is to say: the framework asks nothing of it. IronStone THREE keeps guarded accounts out of its town.
- **What it said.** A voice note it recorded, a voicemail it left from its own phone here, and the recording of a call it was
  in are not turned into text, whoever asks and whichever job runs (`transcribe#Audio` `speakerUserIdList`), and no summary is
  made of such a call. This goes with the sound: a voice note that somebody forwards is still that of who recorded it
  (`ChatAttachment.firstUploadedByUserId`), and a call merged into another keeps who was in it (`CallUserLog`). The sound
  itself is kept as any other is.

## What it is allowed

A row of `moqui.agent.AgentUserPolicy` for the account, by `userId`:

| Field | At the start | Allows |
|---|---|---|
| `allowLinks` | off | Making a link that works without an account: to a call, into a chat room, to a live location, to a file or folder, a published calendar |
| `allowOutsideSites` | on | Opening a link to another site from a page here, after the page has shown [where it goes](#links-to-other-sites) |
| `allowOutsideMail` | off | A mail account of another server: adding one, or moving one to another server |
| `allowOutsideCalls` | off | Calling, forwarding or transferring to, adding to a call and texting an outside number, beside what an administrator allows every user. An emergency number is never refused by it |
| `allowAgentsAround` | off | Others' agents, captions and transcripts in its rooms and calls ([above](#around-the-account)) |

An account without a row has the values of the start. With `disabled` on, nothing more than those is allowed, and what was turned
off stays off. A row that cannot be read allows nothing. A refusal says that whoever looks after the account can allow it.

`org.moqui.agent.AccountPolicyServices.store#AccountPolicy` writes the row. The framework does not know who looks after an
account, so an application's service checks that and calls it with authorization disabled, without which it is refused, as it is for
one's own account and by a guarded one. `withdraw#Allowances` turns off what was allowed beyond the start when whoever
looked after the account does so no more and nobody else does. It turns nothing on, links to other sites either. The row's changes are in the audit log. `get#AccountPolicies` answers what is allowed to
each guarded account of a list; scripts ask `service/org/moqui/agent/AccountPolicy.js` (`refusalOf`, `refuses`, `guardedAmong`), and a
new way to reach the outside asks it too.

What was made while it was allowed stays: a link until it ends or is ended, a mail account of another server, which goes on
receiving. Whoever turns the switch off ends those too where that is meant.

## Links to other sites

The page asks, as no server can (`moqui.config.guardedAccount`). A link to another site that a guarded account follows on a page here first shows
its whole address, and that it leaves; the person's own press then opens it in a new window, which has no way back to the page (`noopener`). With
`allowOutsideSites` off the address is text, to read and copy, with the words that whoever looks after the account can allow it. No other account is
asked, unless [`webapp@leave-notice`](../Run-Deploy.md#settings-and-the-environment) is on, which names the site alone.

One listener on the page has every link in it, however it is made and followed (`js/WebrootVue.qvt.js` `onOutsideClick`): a click, the keyboard, the
middle button, the browser's own menu of the link and a link dragged out. A mail's frame has it too, and opens nothing by itself for such an
account. A script that opens an address itself does it in `moqui.askOutside(url, open)`; `moqui.openLink` does. A page of the html render mode asks in
the browser's own words (`js/moqui-html.js`). In the terminal an outside address is text for everybody: Enter says it in the message line.

This is for the links of pages here. It does not control the browser, where any address can be typed, nor the terminal a session runs in, which may
make a link of an address by itself. Pages outside the apps (a public page, a call's guest page) and a sign-in at another provider ask nothing.

## People

A guarded account and somebody it shares no chat room with do not reach each other: neither finds the other in the people search
or the dialer's, writes a first message, calls, or puts the other in a room, and each is answered as if the other did not exist
(`service/org/moqui/chat/RoomReach.js`, asked by `ChatServices.get#RefusedUsers` and the calls' `refusedTargets`). A room that both
are in now counts, of any kind, and a direct room also after one of them left it.

The framework knows rooms and nothing else, so an application says who else may be reached, such as the relatives of a household:
its `chat-target` or `call-target` provider ([Comms](../tools/Comms.md#for-app-authors)) names them in `allowedUserIdList`. Being left out
of `refusedUserIdList` is not enough. A person whom the provider's own suite, or a provider of no suite, refuses stays refused.

On other XMPP servers a guarded account keeps the conversations it has. It starts none, takes no first message, adds no contact
there and invites nobody but its contacts into a room, whatever it chose in its settings.

## Embeddings

A stored record does not say reliably who wrote what is in it. So while any open account holds `GUARDED_ACCOUNT`, no text at
all is sent to an embedding model outside this server (`outside_embedding_refused`): not by the search index, the vector fields,
a search's query, the skills, `ec.llm.embed` or the gateway. This holds for the whole server, its business records included.
A model on the built-in engine or on an endpoint the conf marks `local` goes on. Without one, searches go by words, documents and
rows wait to be embedded, and none of them is marked failed; once the last such account is closed the waiting ones are embedded.
An account locked for a while after failed sign-ins is still open. A server that has guarded accounts should bind `embed` to a
[built-in model](Built-In-Models.md). While semantic search is on and there is none, the System home and `get#Readiness` say so
(the check `admin.guardedEmbedding`).

## What it does not cover

- Someone in a call or a voicemail who is not signed in here (a guest link, a phone number) cannot be told to be a guarded
  account.
- A person can still give a model what they know or have: their own words about someone, a text they copy, a sound file they
  picked from their files.
- What it wrote in a room it has left since is read there like any other message.
- Reports of errors and use ([Client events](../tools/Monitoring.md#client-events), off by default) measure a guarded account as
  anyone's, and it turns them off for itself as anyone does.
- Speech to text by the person's own device, in its keyboard or browser, is the device's.
- A business job that runs as an account of its own (a trigger, an email classification) works on the records it is for.
- An account whose membership in the group of guarded accounts starts at a later time: a call it is in at that time goes on with
  its captions until the next person joins, though no caption is kept from then on. A mark that counts at once stops them at once.
- Somebody else's public room or record room, and an invite link of somebody the account reaches: by these people come to share a
  room. An invite link of somebody it does not reach opens nothing for it, and its own opens nothing for them.
- A text that comes in to an outside number the account was given, and a bridge to another network that an administrator set up.
- A file it sends from a chat app over XMPP: the file has an address that opens without an account
  ([XMPP](../interfaces/XMPP.md)), whatever `allowLinks` says.
- What it writes in a room that an adult gave a text member: it goes to that outside number as the adult's text, whatever
  `allowOutsideCalls` says.
