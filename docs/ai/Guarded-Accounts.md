# Guarded accounts: no AI for an account, or around it

An account that others look after, such as a child's, can be kept from every language, speech and image model. The framework
permission `GUARDED_ACCOUNT` marks it. The framework grants it to no group: an application grants it to its group of such
accounts (IronStone HOME: `HOME_CHILDREN`). It restricts, so no session, key or Assist setting withholds it (`NEVER_WITHHELD` in
`crates/moqui-core/src/user/withhold.rs`), and it counts from the next question after it is granted.

It is not `EXTERNAL_USER`: its holder is one of the organization's own people and sees others' presence, record rooms and
record folders as anyone does. What the two share is that no model works for either.

The code is one file, `crates/moqui-core/src/user/models.rs`. Everything that would reach a model asks it one of three things.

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

`agents_kept_from(user)` is asked of the others' agents. An application's policy for one account is to be read in the one
function `agents_allowed_around`, which now allows none.

- **Rooms.** No agent is added to a room with a guarded account in it, made with one, or given the agent's role there
  (`ChatServices.check#AgentMembers`). A guarded account may join a room an agent is in: the agent then says once for each
  mention that someone in the room has an account without AI, and does nothing. Agents working elsewhere do not read the room
  and do not post in it (`find#AgentHiddenRooms`, reason `guardedMember`). A room that also has people from outside follows
  this rule, the stricter one: a presenter takes no request there either.
- **Calls.** While a guarded account is in a call nobody turns on captions, Assist or a transcript (`guardedInCall`), and no
  agent or presenter joins one that it, or a member of the call's room, is in. When it joins, the captions, the transcript and
  the agents of the call stop before its sound comes in, and the other users in it are told why (a guest or a phone is
  not). They do not start again by themselves when it leaves.
- **Voices in a place** ([Comms](../tools/Comms.md#voices-in-a-place)), as in the streets of a 3D town. They reach no model and are not recorded or
  written down, and everybody in the same space hears them, strangers too. Whether a guarded account may be there is for the component whose place
  it is to say: the framework asks nothing of it. IronStone THREE keeps guarded accounts out of its town.
- **What it said.** A voice note it recorded, a voicemail it left from its own phone here, and the recording of a call it was
  in are not turned into text, whoever asks and whichever job runs (`transcribe#Audio` `speakerUserIdList`), and no summary is
  made of such a call. This goes with the sound: a voice note that somebody forwards is still that of who recorded it
  (`ChatAttachment.firstUploadedByUserId`), and a call merged into another keeps who was in it (`CallUserLog`). The sound
  itself is kept as any other is.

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
- An account that becomes guarded while it is in a call: captions that are on go on until the next person joins, though no
  caption is kept from then on.
