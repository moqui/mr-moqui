# The Constitution

The Constitution is shared guidance for the people and the agents of a Moqui instance: one localized JSON document of
rules. Every Moqui agent run gets it in its system prompt; people read it in System › Constitution, in the Assist
drawer's Rules pane, and in an organization's own application. The design is
[LLM-A2A-Assist §7.10](../../plans/archive/LLM-A2A-Assist.md#710-constitution); this page describes what is
built.

## The document

`runtime/components/base/framework/docs/Constitution.json` is the shipped default: English, Spanish and Simplified
Chinese, rules C01 to C13 in four groups, 37 references. A document is one object:

| Key | What it holds |
| --- | --- |
| `schemaVersion` | `1` |
| `defaultLocale` | The language every text must have (`en` in the default) |
| `title`, `provenance`, `instructions` | Locale maps (`{"en": "…", "es": "…"}`): the title, where the guidance comes from (for readers), the shared agent instructions (when a conflict is raised, what `hold` and `note` mean, how a person's acknowledgement is handled) |
| `groups` | Optional, in order; each `id` and `title` (a locale map): the heading the rules that name it come under |
| `rules` | In order; each `id` (stable: `C01`), `title`, `description` (for people), `instructions` (for agents) and `references`, and optionally `group`, `enforcement` and `applications` |
| `references` | In order; each `id` (stable, unique in the document: `C01-R01`), `title` (a locale map) and one `url` for every language |

A rule's optional keys:

| Key | What it holds |
| --- | --- |
| `group` | The id of one of the document's `groups` |
| `enforcement` | `hold`: an agent leaves a conflicting action undone until the requester acknowledges the rule by id or title. `note`: it names the rule and the conflict once, offers an alternative, and follows the requester's decision. A rule that names neither holds |
| `applications` | A locale map for each domain (`dev`, `sales`: lower-case letters, digits and `-`): how the rule applies in that kind of work. A note interprets its rule and never relaxes it |

The shipped default holds on C02 (choice), C03 (privacy), C05 (truth) and C07 (failure) and notes the other nine; it
has `dev` notes on C05 and C07 and a `sales` note on C11. A document with no groups, levels or notes is valid and reads
as it did before these keys existed, so a customized copy of an older default keeps holding on every rule. The Edit
tab edits them (a rule's Group and level, the Groups box, a rule's Application notes), as BOSS's Admin › Settings ›
Constitution does for an organization's document; the edits are `setRuleOptions`, `setApplication`,
`removeApplication`, `addGroup` (a new group takes the next unused `G01`), `setGroupTitle`, `moveGroup` and
`removeGroup` (its rules stay, under no group). Moving a group changes only the list: a heading is read where a rule
names another group than the rule before it.

Readers see the groups as headings and each rule's level as a badge (Hold or Note), with what the two mean said once
above the rules; the reading service (`get#Constitution`, `get#ConstitutionSnapshot`) gives `groupList` and each rule's
`groupId` and `enforcement` (`hold` for a rule that names none), and an editor also each rule's `applicationList`.

Keys the code does not know are kept through every edit. A text resolves field by field: the exact locale, then its
base language (`es_MX` reads `es`), then the default locale. A reference URL is `https://` (no credentials) or a path on
this server starting with `/` (not `//`, no `.` or `..` segments). Validation names each problem by its JSON path and a
reason code (`crates/moqui-llm/src/constitution/document.rs`).

## Which document applies

One whole document, never merged:

1. **An internal organization's own document**: Mantle's, one `PartyContent` of type `PcntConstitution` per
   organization, the JSON in the resource its `contentLocation` names (`dbresource://mantle/content/party/<id>/constitution/Constitution.json`
   by default), which must be in that folder of the organization: a row with its file anywhere else is logged and not
   used, and the services of a party's other files do not write the type. It applies to the organization's members
   while it is their active organization (the `ACTIVE_ORGANIZATION` preference, under the same rule as
   `get#PartyOrganizationInfo`).
2. **The instance's own document**: `runtime/conf/Constitution.json`.
3. **The shipped default.**

A document made before the revision of Nov 28, 2026 (an instance document, or an organization's copied from the
default before then) keeps its own rule ids and has no groups or levels, so every rule in it holds until it is reset to
the shipped default or edited in System › Constitution › Edit; nothing renumbers it (decided Dec 2, 2026).

A source that cannot be read or is invalid is logged by source and organization and passed over, with a diagnostic
readers and editors see; a provider failure is never taken for "no organization document". When not even the shipped
default can be used, no Constitution applies and agent runs go on without the section.

The framework reads organizations through `constitution-provider` elements of the `llm-facade` conf; Mantle's
`MoquiConf.xml` names `mantle.party.ConstitutionServices.get#ScopedConstitution`, an implementation of
`org.moqui.admin.ConstitutionServices.get#ScopedConstitution` (in `userId`, `organizationPartyId`; out `scopeStatus`
none, inherit or override, the organization and `documentText`). It runs under the read fence.

## Permissions

| Change | Needs |
| --- | --- |
| The instance's document (store, customize, reset) and the trusted reference origins | The sealed `ADMIN_CONSTITUTION_GLOBAL` (framework, granted to `ADMIN`) |
| An organization's own document | `ORG_CONSTITUTION_EDIT` (Mantle, granted to `ADMIN`) for an organization the user works in, or any internal organization for a holder of `ADMIN_CONSTITUTION_GLOBAL`; called with organization entity filters (as IronStone Admin's screen calls it), for an organization in the filtered find on `mantle.party.InternalOrganization` instead (every one for `ADMIN` with no active organization, the active one otherwise) |

Reading needs only a signed-in user whose account is not one from outside (`ec.user.isOutsideAccount()`: it holds `EXTERNAL_USER`, or is in no group besides `ALL_USERS`): the global document for anyone, an organization's for its members, and, under organization entity filters, for an organization in that filtered find. `AgentAdmin`
grants nothing here. An application that edits (IronStone Admin) adds its own screen checks over these.

## Services

`org.moqui.admin.ConstitutionServices` (`runtime/components/base/framework/service/org/moqui/admin/`, bodies in
`crates/moqui-llm/src/constitution/services.rs`):

| Service | What it does |
| --- | --- |
| `get#Constitution` | The document that applies (or `scope` global or shipped, or `organizationPartyId`), localized for reading, with its source, hash, diagnostics and `globalHash` |
| `validate#Constitution`, `edit#ConstitutionDocument`, `preview#ConstitutionPrompt` | Pure helpers both editors use: the problems of a document; one edit (add, change, move, remove a rule or reference; a text in a locale; the default locale; remove a locale) with new ids never reused; the prompt section (with the application notes of `domains`, a comma list) and its size |
| `store#Constitution`, `create#ConstitutionCustomization`, `reset#Constitution` | The instance's document, written whole (temporary file and rename), each change with the hash it was read at |
| `record#ConstitutionChange` | Keeps the before and after documents in `AgentConstitutionSnapshot` and logs actor, scope and hashes to `moqui.monitor.audit` (internal; Mantle calls it) |
| `get#ConstitutionReferences` | READ, an agent tool (`get_constitution_references`, found through `find_tools`): a rule's references, from the run's own document |
| `get#ConstitutionSnapshot`, `resolve#ConstitutionReference` | A run's document for reading; a reference for the dialog, checked at each open |
| `get#ReferenceOrigins`, `store#ReferenceOrigins` | The trusted reference origins |

`mantle.party.ConstitutionServices`: `get#OrganizationConstitution`, `store#OrganizationConstitution` and
`reset#OrganizationConstitution` for an organization's own document, with the same hash checks.

## Agent runs

A run resolves its Constitution when it starts (`crates/moqui-llm/src/constitution/snapshot.rs`): the requester's
active organization's document, or the global one for a job or a run as the agent's own user; the locale is the
requester's (a job's run-as user's), else the document's default. The document is stored once by its hash in
`AgentConstitutionSnapshot`; the run keeps `constitutionSource`, `constitutionOrgId`, `constitutionHash` and
`localeCode` through its steps, pauses and resume.

The prompt section (`render.rs`) comes after the release texts and before the agent's and the organization's
instructions: `## {title}`, the shared instructions, then the rules, and a hint to find `get#ConstitutionReferences`.
It is never cut.

**A small model** (plans/archive/LLM-A2A-Assist2.md AS32). On a model whose context window is under
`llm-facade/constitution@compact-below-tokens` (49152 by default; 0 never) the section carries the shared instructions
and each rule's id, title and level under its group's heading, about a third of the whole, and says to read a rule
before relying on it or raising it: the lazy tool `rule` (`run_tool` with `{"name": "rule", "parameters": {"id":
"C05"}}`, `crates/moqui-llm/src/tools/rule.rs`) answers one rule's text and the notes of the conversation's domains from
the run's snapshot, as the whole section would have written them. The choice is made when a conversation's prefix is
built, by the model it is built for. The 40-turn conversation at a 32k window keeps its first prompt within a fifth of
its budget (`run/tests.rs`), so the next growth of the prefix fails that test before it reaches a user.

```
### {group title}

C05 — {rule title} [hold]
{the rule's agent instructions}
dev: {the rule's application note for dev}
```

A group's heading is written where a rule names another group than the rule before it. `[hold]`, `[note]` and a note's
domain are written as the document has them in every language, as rule ids are, and the shared instructions say what
they mean; a rule that names no level gets no mark. A conversation gets the notes of its domains, set when it starts
(`AgentConversation.constitutionDomains`): its agent's (`AgentDefinition.constitutionDomains`, a comma list; dev-aide's
Dev Assist has `dev`), then those of the screen it started on, where an app's seed data maps a screen path to a domain
(`moqui.agent.AgentScreenDomain`: Marble's Order and Customer screens and BOSS's Sales and Customer Service apps to
`sales`; plans/archive/LLM-A2A-Assist2.md AS31), so only a conversation started there pays for those notes. With none, none. A
change of an agent's domains, or of the screen map, applies to new conversations, as a change of its instructions does. A conversation's frozen prefix records the run key it was built for
(`AgentConversation.constitutionKey`); a run with another key (an edit, another organization, another language)
rebuilds the prefix before its first call, and the same key keeps the same bytes. System › LLM › Prompt Preview shows
the section a new run would get.

## Reading and references

- **System › Constitution** (`runtime/components/base/tools/screen/System/Constitution/`): Rules (read, Customize,
  Reset), Edit (per language: the document's texts, rules with their group and level, the groups, a rule's references
  and application notes, the languages), Agent Prompt, JSON
  (download, check, save) and Origins. Its parts are `tools/template/ConstitutionParts.xml`.
- **The Assist drawer** has Constitution / Rules in its header menu: the rules of the active run, labeled as such,
  else the rules that apply now, with a reading language and Back to conversation (the draft and the thread's scroll
  stay). A link in an answer that is exactly one of its run's trusted references opens in the reference dialog.
- **The reference dialog** (`js/WebrootConstitution.js`: `m-constitution-view`, `m-reference-dialog`,
  `m-assist-constitution`) opens only on a click; `/assist/constitutionReference` resolves the reference again each
  time (still in the document, still readable, its origin still trusted). The page is framed with
  `sandbox="allow-scripts allow-same-origin"` (no top navigation, popups, forms or downloads), no referrer, and unloaded
  on close; focus returns to the link. A framed page that does not load cannot be told apart from one that does, so the
  dialog always offers Open in a new tab. `/assist/constitution` and `/assist/constitutionReference` need a signed-in
  user, not one from outside, and no `AgentUse`.
- **Trusted origins** are instance policy in `runtime/conf/ConstitutionOrigins.json` (`https://grok-the-rock.org` when
  there is none): exact `https://` origins on the default port. A file that cannot be used trusts nothing. A
  Constitution reset leaves them; an organization's document cannot add one; they are not CORS. A new or changed
  reference URL of an untrusted origin is refused on save.

The app's screen pages send no `frame-src`, so the allowlist is enforced by `resolve#ConstitutionReference` and the
client rather than by the browser; adding `frame-src` would mean listing every frame the app uses. A destination's own
`frame-ancestors` or `X-Frame-Options` still decides whether it can be framed.

## Tests

- `cargo test -p moqui-llm constitution` and `prompt`: validation, locale fallback, edits, rendering (groups, levels
  and the notes of an agent's domains), the shipped default's rules, groups, levels, notes, completeness and size, the
  hash, the origins, section order and the prefix rebuild.
- `./moq test tools --spec Constitution`: stores, the sealed permission, customize, edit and reset, the prompt preview
  with a domain, origins, and System › Constitution › Rules in qvt and tui.
- `./moq test mr-mantle --spec Constitution`: an organization's document, its provider answer and its refusals.
- `./moq test webroot --spec WebrootAssist`: the reference dialog's logic in the page.

Not covered by regression tests: the dialog's drawing, focus and framing in a browser, and whether a model follows the
rules (an opt-in live-model evaluation).
