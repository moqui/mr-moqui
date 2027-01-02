# JavaScript in screens

A screen has JavaScript in several places, and they do not all run in the same place or see the same names. On the
server: the actions of the screen, its sections and its transitions, and the expressions in widget attributes. In the
browser: the expressions of a server-static template, which see a data package and a small `ec`, and the script of a
`.qvue` component, which is ordinary Vue code. This guide says what runs where, in what order, and with which names.

The action elements are in [JS-XML-Actions](JS-XML-Actions.md), the members of `ec` and `ec.web` in
[JS-Core-API](JS-Core-API.md), `sri` and the macro modules in [JS-Templates-Macros](JS-Templates-Macros.md), and the
browser client in [Qvt-Client](../ui/Qvt-Client.md). Screen practices are in
[Practices-App-Dev](Practices-App-Dev.md#5-screens).

## Server contexts

| Place | Runs | As |
|---|---|---|
| `<always-actions>` | For every screen on the path, on a render and on a request to a transition | XML actions |
| `<pre-actions>` | Before a render, for the screens that are rendered | XML actions |
| `<actions>` of the screen or of a `<section>` | When that screen or section renders, after its `<condition>` holds | XML actions |
| `<condition>` of a section, a transition or a response | When it is reached | A condition group, or one expression |
| `<transition>` `<service-call>` and `<actions>` | On a request to the transition | XML actions, two scripts |
| `<agent-tool>` `<actions>`, `<preview>` and `<take-back>` | On an agent's call of the tool ([Tools for agents](#tools-for-agents)), and when its user takes the call back | XML actions; what a script returns is the answer |
| `<row-actions>` of a form-list | Once for each row | XML actions |
| An attribute of a widget or a form field | When the widget renders | An expression or a `${}` template |
| `<parameter from>` and `<parameter value>` | When a transition's or response's parameters are read | An expression, a `${}` template |

All of these run on the server's script engine with the context stack as their variables
(`crates/moqui-core/src/screen/render.rs`, `script/runtime.rs`).

### Names in scope

| Name | |
|---|---|
| Request parameters | Every parameter of the request is a context name, in a frame for the request. A parameter given inline in the path is one too |
| `ec` | The execution context. `ec.web` has the request |
| `context` | The context stack, the same object as `ec.context` |
| `sri` | The screen renderer. It is a global, and its methods work only while a render is in progress ([JS-Templates-Macros](JS-Templates-Macros.md)) |
| What actions set | A name an `always-actions`, `pre-actions` or `actions` block set stays in the context for the screens and widgets under it |
| `<entry>`, `<entry>_index`, `<entry>_has_next`, `sectionEntryIndex`, and the `key` name | In a `section-iterate`, in a frame for each entry |
| The names of a form-list row | See [Form expressions](#form-expressions) |
| `formListFindId`, `orderByField`, `pageIndex`, `pageSize` | Request parameters of a form-list: its saved find, its sort and its page |

An unset name reads as null, and a bare assignment writes the top frame of the stack
([JS-XML-Actions](JS-XML-Actions.md#names)). Screen actions are not isolated as a service body is: they see the
names of the screens above them.

The context holds data, not functions. Do not set a name to an arrow function; compute the value.

### The order of a render

For a request to a screen path (`render.rs` `render_screens`):

1. The request parameters are put in a context frame, and the saved find the request names (or the user's default
   one for the target screen) is applied. A find that is neither the user's own nor shared with a group of theirs is as
   if the request named none, and a page in html, qvt or tui says that the link's find was not used, in the same words
   whether it is another's or is not there. A default find goes by the same test. Only server code renders with any other (`savedFind` of
   [`ec.screen.render`](JS-Core-API.md#ecscreen)), as a schedule does.
2. `always-actions` run for every screen on the path, the root first. Once one leaves an error (a record-scope guard's
   `<return error="true">`), the screens below run none of theirs.
3. `pre-actions` run for each screen from the first one rendered down, unless steps 2 or 3 left an error. In a render
   mode the conf marks `always-standalone` (`qvt`, `qvue`, `qjs`, `csv`, `html-print`), the parents' `pre-actions` run
   too, from the third screen of the path on.
4. An error that steps 2 and 3 left is the request's refusal: the first screen to render writes it in place of its
   widgets and no screen's `actions` run, so an `ignore-error` call or a `clearErrors()` in them cannot take it back
   (Big-Reviews1 NEW-1). An error held before step 2 (a failed login of the request: an anonymous request stays
   anonymous, a signed-in session stays signed in) is no refusal of the path; it stays an error, so services do not
   run while it stands and the sections show it. An error the path adds counts even after a `clearErrors()` (the mark
   counts adds, not the errors held).
5. A `required` screen parameter that is still empty is an error, "Required parameter missing".
6. The first screen to render renders: its root section's `condition`, then its `actions`, then its `widgets`, or
   `fail-widgets` when the condition is false.
7. Each screen below renders where its parent's widgets have `subscreens-active` or `subscreens-panel`, the same
   way: condition, actions, widgets. A parent's `actions` therefore run before its child's.

- A section is the same three steps (`sri/sections.rs` `render_single`). When its actions leave an error, the errors
  are written in a warning box (an `error` node in tui, the text in csv and text) in place of its widgets.
- A screen may keep its widgets below the box by adding its errors with `ec.message.addReportError(message, field)`: a
  validation error it adds on purpose for a value of its own request it could not read (a find field's date, BOSS's
  `FindDates.reportInvalid`), knowing that what it shows does not depend on it. The author vouches for the screen by it: call it last, after every
  guard and filter of the actions, since a check of `hasError()` after it would leave the rest out. While each error held is a report error
  and no service call was skipped since the render started, the box stands above the widgets, which still render, so a
  find form keeps its fields. Any other error replaces them, a validation error that `addValidationError`, a find's
  `search-form-inputs` or a service's parameters added included: after one, a `service-call` (or a script's own
  `hasError()` check) leaves the rest of the actions out, a guard among them, so the widgets could show what it hides. A
  call skipped for a held error, or because its own input did not validate, returns no results; the count of skips is
  never taken back, by `clearErrors`, `pushErrors` or `popErrors`. A service called while the kept widgets render (a
  section's or a form's) is skipped too, after the decision.
- One box is written for the request: the sections, includes and subscreens below write one only for errors added after
  the last it showed, so a section whose widgets are replaced with no new error renders nothing. In csv, text and xlsx
  the errors are written alone, with no rows. A screen a guard of the path refused (step 5) keeps none of its widgets.
- A subscreen rendered on its own (a tab loaded by the client, a `lastStandalone` render) runs its parents'
  `always-actions` and not their `actions`.
- A screen stopped at step 5 runs none of its actions; the errors are written in place of the first rendered screen's
  widgets (the stopped screen's own, when it is the first).
- A screen's own `condition` (its root section's, before `actions`) with no `fail-widgets` says whether the screen is
  offered here. When it is false the screen is left out of the menu data (the browser's tabs and menus) and of
  `sri.getMenuItems` (the terminal's and html's tab bars), and a request that names the screen by its path shows
  "... is not offered here." in place of its widgets, with no actions run. It is evaluated in the context of the
  parents: the menu data runs the path's `always-actions` first when a listed subscreen has a condition, and a tab bar
  is drawn inside its parent's render. Keep such a condition to what `always-actions` set (an app root's `appRoot`, a
  360's tab list), and give the parent a default subscreen, or a `conditional-default`, that is offered in each
  context: the default is not checked. A condition that fails to evaluate leaves the screen offered (logged). With
  `fail-widgets`, the condition only chooses between `widgets` and `fail-widgets`, and the screen is always offered.
- A widget that fails does not fail the page: "Error rendering ..." is written where its output would have been. A
  security error (not logged in, not authorized, a tarpit) does stop the render.
- A screen of the path that fails (its actions or its widgets, other than a section's or an included screen's) is
  written in place the same way, inside the shell above it, but in an html or text render the page then answers the
  error's status, 500 (503 when the database was unavailable), with `Cache-Control: no-store`: the screen the request
  addresses is that screen or under it, so the page lost its own content. An error with a status of its own (a
  `NotFound` thrown in a path screen's `actions`) answers with its error page instead. A qvt or tui subscreen's error is
  shown inside the parents the client keeps, with the request's status as it was. The first screen's failure is the
  render's: its error page.
- The error page renders inside the root screen it is mounted in, with the request's errors set aside, so the services
  that the screens around it call do run. What failed is in `errorMessage`, `errorCode` and `errorType`; the errors are held
  again after the render, for the log.
- `sri.sendRedirectAndStopRender(url)` in `pre-actions` or `always-actions` answers with a redirect and renders
  nothing.

### The order of a transition

For a request to a transition (`render.rs` `run_transition_steps`), in one transaction unless the transition has
`begin-transaction="false"`:

1. `always-actions` of every screen on the path, as for a render: once one leaves an error, the screens below run none
   of theirs. An error they left refuses the transition: neither its `<service-call>` nor its `<actions>` run, and the
   `error-response` (or the `default-response`) is used. (The `actions` transition and `scanResolve` answer the errors
   as JSON.) An error held before them (a failed login) is no refusal of the path, so a REST body still answers it 401.
2. The transition's `path-parameter` names take the path names after the transition's own (a request with more names than
   that is answered 404 before step 1, unless the transition says `allow-extra-path="true"` and reads them from
   `sri.getScreenUrlInfo().extraPathNameList`), and the `parameter` elements of the screen
   and of the transition are set in the context: `from` as an expression, `value` as text, else the context or
   request value. A missing `required` parameter answers 400.
3. The transition's `<condition>`. When it fails, an error is added, nothing runs, and the `error-response` (or the
   `default-response`) is used.
4. The `<service-call>`, only when there is no error so far.
5. The `<actions>`, also after an error of the `<service-call>`, so they can handle it.
6. The response.

The `service-call` of a transition has defaults a `service-call` in actions does not: `in-map="true"` (the whole
context, of which the service takes its declared parameters) and `out-map="context"` (each result is a context name
after the call; [what the request sent under such a name](JS-XML-Actions.md#an-out-map-and-the-requests-values) is not a
result). Java also defaults it to `multi="parameter"` (a multi call when the request has `_isMulti=true`); here
that is the default only when a multi form of the screen posts to the transition (a `form-list` with `multi="true"`, or
a `row-selection` action not in `list-mode`; its own, a `section-include`'s or a `screen-extend`'s), so any other
shortcut is one call whatever the request says, and a posted `<name>_0` cannot stand in for an id the screen pinned
(SEC-RTE-81). Write `multi="parameter"` on a shortcut that another screen's multi form posts to. It is compiled apart
from the `<actions>`, since the call returns when it leaves an error and that must not skip the actions.

```xml
<transition name="openEntity">
    <actions><set field="openDefinition" from="jumpTo == 'definition'"/></actions>
    <conditional-response url="../Schema/Entity"><condition><expression>entityName &amp;&amp; openDefinition</expression></condition>
        <parameter name="selectedEntity" from="entityName"/></conditional-response>
    <conditional-response url="../Data/Grid"><condition><expression>entityName &amp;&amp; !openDefinition</expression></condition>
        <parameter name="entityName"/></conditional-response>
    <default-response url="."/>
</transition>
```

The response is chosen after the actions (`pick_response`):

1. With an error or a validation error in `ec.message`, the `error-response` when there is one.
2. Else the first `conditional-response`, in the order of the file, whose condition holds: its `condition`
   attribute (an expression), else its `condition` element; one with neither always holds. The conditions after it
   are not evaluated. (Moqui Java takes the last that holds.)
3. Else the `default-response`.

The response's `url` is a `${}` template, and its `parameter` elements and `parameter-map` are evaluated in the
context the actions left; a null in the map takes a parameter off ([What a link carries](#widget-expressions)). A `type="none"` response sends nothing: the actions answered. When they left errors and
answered nothing themselves, the errors are the answer, as JSON with their status (400 for a refusal): a drop-down's
choices that are refused say why. When they left messages alone, a JSON request is answered `{messageInfos, messages}`, so a
background form shows them, with the status the actions set; with no message, or a status of no body such as 204, the answer is empty. (Moqui Java sends no messages here.)

A response to a screen has that screen's declared parameters from the same context, besides those it names. For `url="."` after a
link or a form in a row, which posts the row's values of them, one that is still as posted and that the response does not name has
the value the page was opened with, whether the link names it or not ([Practices-App-Dev](Practices-App-Dev.md), "A link or a form in
a row"). They post those values as `moquiPageValues`, which is no request parameter: `ec.web.parameters`, a service and the saved parameters do not have it.

A transition with no `service-call` and no `actions` is read-only: a link, not a post.

### Answering from a transition

```xml
<transition name="saveTask">
    <actions><script><![CDATA[
        const text = 'Gallery: the task "' + (taskName || '') + '" would be saved'
        ec.web.sendJsonResponse({messageInfos: [{message: text, type: 'success'}]})
    ]]></script></actions>
    <default-response type="none"/>
</transition>
```

| Pattern | |
|---|---|
| `ec.web.parameters` | The request's parameters as a map. `requestParameters` is the same map |
| `ec.web.sendJsonResponse(value)` | Sends the value as JSON. Entity values and lists in it are sent as plain maps and lists, an encrypted field as `<field>IsSet`. Use `default-response type="none"` |
| `ec.web.sendJsonError(status, message)`, `sendError`, `sendTextResponse`, `sendResourceResponse` | Other answers a script sends itself |
| `ec.web.sessionAttributes` | The session: read a name, assign one, `put`, `remove` |
| `ec.web.sessionToken` | The CSRF token of the session |
| `ec.web.savedMessages`, `savedErrors`, `savedValidationErrors`, `errorParameters` | What the last request left for this one |

- **Messages cross a redirect.** When a transition answers with a redirect, the messages and errors in `ec.message`
  are saved in the session and shown by the next page. With an error, the request's parameters are saved too
  (passwords and the token left out), so the form shows what was typed (`errorParameters`).
- **A JSON client gets the messages in the answer.** A request to `<transition>.json`, or with `Accept:
  application/json`, is answered with JSON in place of a redirect: `screenUrl`, `screenPathList` and
  `screenParameters` for a screen, the messages and the errors. The messages are then not saved for the next page.
- **A refusal is told in words.** The code of `CODE: words` is not in the text a page gets: a JSON answer has it in
  `reasonCodes`, which the page's code tests, and the refusals that name a field in `fieldRefusals`, which the form shows at the field
  ([Services](../logic/Services.md#a-refusals-code-in-an-answer)). A screen takes no code off
  by itself in a transition.
- `ec.artifactExecution.runAsSystem` is refused in screen actions, transitions and widget expressions. Put the work
  in a service ([JS-Service-Scripts](JS-Service-Scripts.md#authorization)).

## Tools for agents

A screen may define tools for agents: what Assist can do with its data, beside pressing its buttons. They are for a screen
whose content an agent sees little of, such as a whiteboard or a sheet (a `.qvue`, a `tui` template). A list or a form needs
none: the `screen` tool works those. `agent-skill`, `agent-tool` and `agent-tool-include` go beside the transitions, in a
`screen` or a `screen-extend`:

```xml
<agent-skill skill="board-drawing"><![CDATA[
    Read the board before you change it. Put new work beside what is there, in a frame with a title.
]]></agent-skill>
<agent-tool name="board_draw" title="Draw on the board" document="wikiPageId"
        readers="org.moqui.comms.BoardServices.get#BoardReaders">
    <description>Add shapes, text and arrows, or a flow that the server lays out.</description>
    <in-parameters>
        <parameter name="wikiPageId" required="true"/>
        <parameter name="items" type="List"/>
    </in-parameters>
    <preview><script>return `Adds ${(items || []).length} shapes`</script></preview>
    <take-back><script><![CDATA[
        return ec.resource.script('component://basic-comms/service/org/moqui/comms/BoardTools.js').takeBack(wikiPageId, inverse)
    ]]></script></take-back>
    <actions><script><![CDATA[
        return ec.resource.script('component://basic-comms/service/org/moqui/comms/BoardTools.js').draw(context)
    ]]></script></actions>
</agent-tool>
<agent-tool-include name="board_read" location="component://basic-comms/screen/Comms/Board.xml"/>
```

- **A call** runs the always-actions of every screen of the path, as a request to a transition does, then the tool's
  `actions` or its `service-call`, in one transaction. It runs as the user, with authorization on. An error, thrown or in
  `ec.message`, is what the agent is told and rolls back what was written to the database. An error of the always-actions (a
  record guard) keeps the tool from running.
- **Check first, change an open document last.** A change of a document people have open (a co-edited page or board, a
  sheet) is made at once in what they see, and no rollback takes it back. So read, work out and check everything, then
  make the one change, and do nothing after it that can fail. A call that fails after such a change is told that the
  document was changed, and one whose failure came after the commit (a commit hook) that its change was saved. Give a
  sheet its edits in one `edit#CalcDocument` with `allOrNone`, which keeps none of them when one is refused, and try them
  for the preview with `tryOnly`.
- **The answer** is what a script of the actions returns (the last line of actions written in XML is then
  `<script>return out</script>`), or the results of the service. Return plain data: the agent reads it as JSON.
- **The parameters** are a service's `in-parameters`: the same types, defaults, checks and nesting. A List's nested
  `parameter` describes its items, so say there what an item holds. With a `service-call` and no `in-parameters` they
  are the service's. What the call gives is converted, what the tool does not declare is dropped, and each is a bare
  name in the script, null when nothing gives it. An empty value that is given stays, so a call can clear a field. A
  parameter of one value (a String, a number, a date) takes no list or map; give it `type="Object"` when it may be
  either. A Map is given as an object and a List as a list, never as their text. A `service-call` gets these parameters and no others, or those of its `in-map` or `field-map`s.
- **What the page and the screen have is not asked for.** A parameter the page has a value for (in its URL, whether a
  screen `parameter` declares it or not) takes that value, and one whose name the always-actions `set`, or whose screen
  `parameter` has a `from` or `value`, takes the screen's. The agent does not see these in the schema, and a call that names
  another record than the page's, or gives a name the screen sets, is refused and told why. When the page has a value for a
  name that the always-actions `set` (`<set field="orgId" from="orgId || 'ACTIVE'"/>`), the user's card shows it as the
  page's unless the screen replaces it.
- **The always-actions see what the call gives**, as they see a request's parameters, so a record guard there holds for
  a tool as it is. They may not change it, nor the page's value of a parameter: a call is refused when they do, since
  the user was asked about the one shown. A `default-value` they may replace. A name they set in a `<script>` is better
  set with `<set>`, which keeps it from being asked for. A write is refused when they set one of its parameters under a name
  that their text does not say (a `putAll`), since its card could not say so.
- **`authz-action`** is the service's for a `service-call`, else `update`. The tool is authorized as a transition of its
  name is: an `AT_XML_SCREEN_TRANS` record for `<screen location>/<tool name>`, or the screen's inheritable grant for
  that action. An included tool is the including screen's.
- **It works for the agent**: `ec.user.agentId` is the agent's id in the tool, its preview and the services they call, so a
  service can keep from an agent what it shows a person, as chat does with encrypted rooms. It is not set in a `take-back`,
  which is the user's.
- **`view`** makes it a read: it runs at once, in [the read fence](../security/Attack-Surface-AI.md#the-read-fence), where a
  write fails, also one the script catches. Any other tool asks the user first.
- **`document`** is for a tool that changes one open, unsaved or versioned document and nothing else. The user is asked
  once for that document in a conversation. Name the parameter as the id field is named (`wikiPageId`, `definitionId`,
  `roomId`); it comes from the page or the call, never from the screen's own actions. The tool is held to it until its
  transaction has committed. It may change and save a co-edited page or board (`wikiPageId`), save a dashboard or panel
  that is there (`definitionId`), and edit a sheet (`roomId`, or `definitionId` of a saved one). Every other write, a
  message and a call to another server fail, and so does the save of a sheet, which asks each time: give that a tool of its own,
  with no `document`. Its always-actions run in the read fence. Leave `document` out of a tool that saves other records,
  deletes one or sends.
- **`preview`** says what the call would change, for the card the user approves: a text, or a value the card shows. It has
  the same names as the actions and runs in the read fence. Write one for what the sim cannot show, such as a change of an
  open document. It must say the same each time for the same data, with no time and no random id in it: for a tool with no
  `document` it runs again once the user has approved, and another text is a conflict. With a preview the card also shows
  the values that the always-actions set, and the run is held to them, so do not set a parameter to the time there. The
  card keeps what the call gives under Details, closed, when there is a preview: say in it everything that the call would
  change, what is lost first, and name records by their titles. Where there is no room for all, say how many are left out and
  their keys. For a value that the text does not have whole the card says "more than is said above", which is for what the
  user would miss and not for every call. So a preview whose words tell a value in their own way (a record by its title, a
  time by its day) returns `{words, tells}`: the text, and the names of the parameters that it tells in full in this call.
  Name a yes or no (`notify`) that the text says in words: it never counts as said otherwise.
  Leave out the name of one that was cut, or that the call gives and the text says nothing of. Test an ordinary call with
  [`agentTool`](JS-Testkit.md#agenttool) and `{ untold: true }`: it has none. A preview that returns nothing or an empty
  text is none.
- **`take-back`** undoes a call when its user takes it back from the call's line, once. The actions return what undoes the
  call as `inverse` (a plain value: the ids added, the values before), which is taken out of the answer, so the agent does
  not see it, and is kept with the call, up to 256 KB. The script has the call's parameters and that value as `inverse`. It
  runs as the call did: the same checks, authorization, transaction and `document`. Leave out each part that someone
  changed since, and say so with `ec.message.addMessage`. A call that answers no `inverse` cannot be taken back.
- **An agent's change of an open document has an author of its own**, `assist:<userId>`, within a tool and its
  `take-back`, so the user's undo never takes back Assist's work, nor the reverse. Rust code that changes such a document
  names its editor by `moqui_core::screen::agent_tools::editor_key(user_id)`.
- **`readers`** names the service that tells who sees the document, for the card. It implements
  `org.moqui.agent.AgentServices.get#DocumentReaders`: from `documentId` the `title` the card calls it by (with none the
  card shows its id), `readers` (a line, such as "Ana, Ben and the members of Design"), and `outsideList`, the people
  outside who see it (`id`, the same at each look, and `name`), such as by a public link. It runs as the user in the read fence, with no right to it asked: it
  refuses itself a document the user may not see. When someone new is outside, the
  user is asked again; when the service fails, each change asks. `moqui check` refuses a `document` tool without it, and
  one whose `authz-action` is `delete`: what deletes asks each time. The guests of live calls are looked at without it.
- **`mermaid`** names a parameter (`type="Object"`) that takes Mermaid source, which only a browser lays out. The model gives
  text. Before the tool runs, and before its user is asked, their open page turns it into shapes, and the tool has the
  parameter as a Map: `source`, and `shapes`, the List of Excalidraw's converter. When the page cannot, nothing runs and the agent is told why. With no page that follows it stays the text,
  and the tool says what else it takes. The shapes come from a browser: take from them only what you check.
- **What only the page knows**, such as which rows hold changes not saved: the component says it in the `state` of its
  `m-screen-context`, and the script reads it with `org.moqui.agent.AgentServices.get#PageState` (`shown`, by name, with
  authorization disabled). It is told with each message and, while the agent works, whenever it changes. It is empty where no
  page of the user's follows the conversation.
- **No request reaches a tool**: it has no URL, and a transition does not call it. Put what a button and a tool both do
  in a service or a script module. Screens outside a component, a proposed screen, a preview, and a screen that has
  `ai-opt-out` or is under one offer no tools.
- **An `agent-tool-include`** takes a tool that the screen at `location` (or an extension of it) defines, not one that screen
  includes in turn.
- **A `screen-extend`** adds a tool, or replaces the one of its name; its `agent-skill` replaces the screen's. A tool that
  does not read is logged and left out, and the screen still works.
- **Keep it small.** A screen has at most 8 tools, which take at most 4,000 characters with the skill text: they are sent
  with the user's message. Name a tool by its subject first (`board_read`, `board_draw`), say in its description
  what it does and not how, and put longer guidance in the skill file that `skill` names. `moqui check` holds the limits, the
  includes and the `document` tools.

A spec runs a tool with [`agentTool`](JS-Testkit.md#agenttool). The code is `crates/moqui-core/src/screen/agent_tools.rs`.

## Widget expressions

A widget's attributes are compiled with the screen: the macro module of the render mode writes a JavaScript function
for each section, and that function evaluates the attributes when it runs (`screen/generate.rs`).

| Attribute | |
|---|---|
| `condition` | A JavaScript expression, by JavaScript truth: an empty list is true |
| `from`, `in-map`, `parameter-map`, `text-map`, `map` of a form-single, `list` of a `section-iterate`, a form-list, a `list-options` or a `tree-sub-node` | A JavaScript expression |
| Any other attribute with `${...}`, such as `text`, `url`, `title`, `style` | Text, expanded as a template literal. `ec.resource.expand` localizes text shorter than 256 characters before it expands it |
| `<text template="true">` body | A trusted fancy template ([JS-Fancy-Templates](JS-Fancy-Templates.md)) |

**What a link carries.** A link, a dialog or container that loads by itself, a drop-down's transition and any other
element with a `parameter-map` takes the parameters that its target declares from the context, then those of the map, then its
`parameter` elements. A name that the map has with a null (or undefined) value takes the parameter off; a name that it does not
have stays as the context has it:

```xml
<!-- on the page of attendanceDayId=100: --><link url="." text="Reload"/>                    <!-- the same day -->
<link url="." text="Back to attendance" parameter-map="{attendanceDayId:null}"/>          <!-- none -->
<link url="." text="Ended rules" parameter-map="{includeEnded:includeEnded === 'Y' ? null : 'Y'}"/>
```

So a map with an expression that may be null, as `{facilityId:asset?.facilityId}`, never has the page's own in its place: write
`asset?.facilityId ?? facilityId` where that is meant. A response's `parameter-map` has the same rule. An empty text (`''`) is a
value: a post sends it, and an address leaves it out. A `parameter` element with no value changes nothing. In a link the
[page parameters](../ui/Qvt-Client.md#page-parameters) of an app root stay whatever the map says, as the page is still of them; a
response with a null takes them off too. With `pass-through-parameters` those of the request come last, over the map. In a
form's `hidden-parameters` a null only adds nothing. A script's `addParameter(name, null)` changes nothing either: it has
`removeParameter`.

```xml
<section name="NotFound" condition="!enumeration"><widgets>
    <container-box type="warning"><box-header title="Not found"/><box-body>
        <label type="p" text="There is no enumeration ${enumId}. The real screen goes back to the list with a notification."/>
        <link url="list" text="Back to the list"/>
    </box-body></container-box>
</widgets></section>
```

- An expression sees the context as it is when the widget renders, the row or entry frame included.
- A `container-box` `condition` is evaluated as a section's is (`sri.checkCondition`): when it is false nothing of
  the box renders (header, toolbar, body), in every render mode; one that fails is logged and its error shown in place
  of the box, as for a section; in qvt-static it is a `v-if` over the box. Unlike a section, a box has no actions and
  no fail-widgets.
- A decimal in a `${}` prints its digits. Format with `ec.l10n.format(amount, '#,##0.00')` or
  `ec.l10n.formatCurrency(amount, uomId)`.
- A `tui` text is JSON: build it with `${JSON.stringify(...)}`, never by pasting `${}` values into JSON.
- A `render-mode` text for `qvt` is a Vue template. `${}` in it is evaluated on the server before the browser sees
  it; `{{ }}` is Vue's and runs in the browser.

### Form expressions

A form field's `from` is an expression, and its widgets' attributes are templates as above. In a `form-single` the
values come from the form's `map` (an expression, or a context name) and fall back to the context.

A `form-list` makes a context frame for each row (`screen/sri/forms.rs` `form_row`):

1. The list is the result of the form's `entity-find`, or the value of its `list` expression.
2. For each row: the row's fields are names in the frame, with the row itself as `<list>_entry`, its index as
   `<list>_index` and `<list>_has_next`. With `list-entry="item"` the names are `item`, `item_index` and
   `item_has_next`.
3. `row-actions` run in that frame.
4. Each field with a `from` is set under the field's name.

So a field named `statusId` reads the row's `statusId` with no `from`, and `row-actions` can set a name a later
field reads:

```xml
<form-list name="EnumList" list="enumList" ...>
    <entity-find entity-name="moqui.basic.Enumeration" list="enumList">
        <search-form-inputs default-order-by="description,enumId"/>
    </entity-find>
    <row-actions>
        <set field="state" from="optionIndicator ? 'Flagged' : (parentEnumId ? 'Child' : (sequenceNum != null ? 'Ordered' : 'Plain'))"/>
    </row-actions>
    ...
    <field name="state"><header-field title="State"/>
        <conditional-field condition="state == 'Flagged'">
            <link url="." link-type="anchor-button" btn-type="warning" text="${state}" parameter-map="{optionIndicator:'Y'}"/></conditional-field>
        ...
    </field>
</form-list>
```

Here `optionIndicator`, `parentEnumId` and `sequenceNum` are the row's fields, and `state` is a name the
`row-actions` set for the row (`runtime/components/dev/example/screen/Gallery/List.xml`).

`row-actions` run once for each row of the page, so a find or a service call there runs that many times. Read the
related rows for the whole list in the screen's `actions`.

## In a preview of proposed text

A screen that stands at a preview's proposed text (a dev-aide change set or a `screen-xml` canvas, `screen::overlay`)
runs its code on an allow-list host (`crates/moqui-core/src/script/preview.rs`, plans/archive/Security-Review-Low.md
SEC-AI-102). That is its actions (always-, pre-, transition and form row actions, a form's or a drop-down's
`entity-find`, a tree node's), its widget, field and condition expressions, and the forms that `extends` one of its
forms. The screen is told by the nearest screen frame above the last service frame, so a transition, the menu data and
a form's or tree's data are covered as the render is. The code may call:

| Group | Members |
|---|---|
| Entities | `ec.entity.find`, `findOneXml`, `makeValue`, `conditionFactory`; `EntityFind`, `EntityList`, `EntityValue`, `EntityListIterator`, `EntityCondition`; authorization and entity filters apply, and no `disableAuthz()` |
| Services | `ec.service.sync()` and its builder, `callXml`; the service's authorization applies, and no `disableAuthz()` |
| Messages and text | `ec.message`, `ec.l10n`, `ec.logger`; `ec.resource.expand`, `expandNoL10n`, `expression` and `condition`, which run more of the same text on the same host, their value copied out as data; `ec.resource.script` of a `component://` location, which runs inside the same region on the same list |
| Settings | `ec.factory.getConfValue` (a secret one reads as null) |
| Context | names read and written, `ec.context`, its shared map, `ec.user.context` reads |
| The user | `ec.user` `userId`, `username`, `hasPermission`, `isInGroup`, `isOutsideAccount`, `getUserGroupIdSet`, `getPreference`, `getPreferences`, `nowTimestamp`, `timestampMillis`, `locale`, `timeZone`, `getLocale`, `getTimeZone`, `userAccount` |
| Helpers | `StringUtilities`, `CollectionUtilities`, the pure `WebUtilities` encoders, `compare`, the decimal and date globals |
| `sri` | the reads of the render, its field values, options and validations, and the URL builders (`buildUrl`, `makeUrlByType`, `UrlInstance`); no render, write or redirect |
| Authorization | `ec.artifactExecution.authzLocked()`, `isPermitted`, `isPermittedOwn` |

Anything else throws "... is not available in a preview of proposed screen text": every `ec.web` member (the
response's writes, headers, redirects, errors and status, cookies, the session and the request's parameters), the rest
of `ec.resource` (files, locations, a `script` of another location, `template`), `ec.cache`, the rest of `ec.factory`,
the rest of
`ec.artifactExecution`, raw SQL and the other `tools`, the user's switches (sign in and out, `runAsUser`) and the
effective time, `ec.screen`, the search index and notifications. A service the code calls, and the entity filters and
ECA rules its finds and writes reach, run their own code on the whole host, and an entity filter's map reads only
`ec.user.context`, never a name the screen set.

The preview renders on a script runtime of its own, let go after it, and the allow-list holds for all of it. Its built-in
objects are frozen, and so are `ec`, each facade under it, `sri`, the helpers, the host classes' prototypes and a mode's
render functions, each once made, so the proposed text replaces no function the framework's code calls after it. Every
expansion, expression, condition, value and map, and every actions snippet of a definition (a drop-down's
`entity-options` find, a form-list's count find), runs on the allow-list above while a preview holds the runtime,
whoever's frame is on top: the trusted shell's expansion of a proposed screen's menu title among them. The
framework's render units and the screens' code around the proposed text run on a list of their own, the members a render
needs (`sri`, its writes to the page, the reads of the request, the settings, `component://` files and
`ec.llm.isEnabled()` for the shell's client config), and no response write of `ec.web`. An expression a render unit
would write into its code (a `condition`, a field's `hide`, a form-single's `map`, a `text-map`, a
`currency-unit-field`, a `disable-condition`, a report's `variables`, `frame` or `panel`) is never spliced in: it must be
one JavaScript expression alone, or the screen does not load, and it is evaluated from a string literal by
`ec.resource.expression`, as the proposed text's own, its value copied out as data. A name, id, type or size the units
write into the page as it is loses any markup character, and a `default-menu-title` or `menu-title` is made literal (no
markup, no `$`). The proposed text reads a copy of the page's script and
stylesheet lists (`footer_scripts`, `html_scripts`, `footer_stylesheets`, `html_stylesheets`), so it adds no
`<script src>` or `<link>` to the shell's page, and may not set one. A parent screen whose subscreen is proposed is not
proposed for that alone. The response keeps the preview's `Content-Security-Policy`, drops a `Refresh` header and
redirects only to this site.

## Server-static screens

A screen whose `server-static` names `qvt` is sent to the browser as a cached template with no request data in it,
and the browser fills it from `GET <screen>/actions` ([Qvt-Client, Server-static
screens](../ui/Qvt-Client.md#server-static-screens)). This changes where its JavaScript runs:

| | Runs |
|---|---|
| `always-actions`, `pre-actions`, `actions`, `row-actions`, `entity-find` of a form | On the server, for each data request. `always-actions` and `pre-actions` run again for each form-list request |
| Widget attribute expressions | In the browser, as Vue expressions over the data package |

The data package is the context after the actions, as plain data (`screen/statics.rs`): a decimal is a string, a
timestamp is text, an entity value is a map of its fields, credential names are removed, and the lists and page keys
of each form-list are left out and fetched by `GET <screen>/actions/<form>`. A form-list's list the template also reads
beside the form (a section's `condition="rowList.length"`) is sent whole in the package as well, so that condition
does not read undefined; the template's build logs a warning for it, as a flag the actions set (`hasRows`) sends less.

**Only the names the template reads.** When the template is built, the names its compiled render function reads
(`_ctx.name`, `$scope['name']`) are recorded, and the package holds only those, `hideNav`, and the names listed in
`client-context` on the actions that ran: the `always-actions` of every screen on the path (a parent's included), the
`pre-actions` of the screens whose pre-actions ran (from the third screen on), and the screen's own `actions` and the
actions of its sections that ran (a parent's `actions` and sections do not run for a subscreen's request). A name kept is sent whole: `item` read as `item.name` sends the whole `item` map, so a value the browser must not
see is kept out of a map the template reads, not only out of the template. The rows of `GET <screen>/actions/<form>`
keep the names the template reads, the form's fields (with their `_display` texts), the fields its `row-selection` and
views name, and the `client-context` of its `row-actions`; a key of a list entry that no column shows is left out. The
rows of a screen that is not server-static are limited the same way, with no template names: only its list views (a
board's rows, a calendar's range, a tree's children) fetch them, and they read the fields the form and its views name. An
`actions` request that comes before any `.qvt` request (after a restart, on another node) builds the template first;
if it cannot be built, the package holds only the `client-context` names and `hideNav`.

```xml
<actions client-context="chartData"><set field="chartData" from="..."/></actions>
```

`client-context` (a comma or space separated list) is for a name the template reads in a way the build cannot see,
such as by a computed name (`$scope['total_' + period]`, logged as a warning when the template is built), or one a
client component reads by itself. On a `section-iterate`'s actions the names are kept inside each entry; on a
`screen-extend`'s `actions-extend` they are added to the screen's. `moqui lint --screens` lists a `client-context` name
that its actions never set.

**A static expression may use:**

- the names of the package, and of the row or the form's map inside a form;
- `ec.l10n.localize`, `format`, `formatCurrency`, `formatCurrencyNoSymbol`;
- `ec.user.userId`, `username`, `locale`, `timeZone`, `userAccount`, `getPreference(key)`;
- `ec.resource.expand` and `expandNoL10n`, which the template calls for a `${}` text with a table of functions, so
  nothing is evaluated from text;
- `ec.factory.moquiVersion`;
- `StringUtilities.camelCaseToPretty`;
- plain JavaScript: operators, `Math`, `JSON`, string and array methods.

**It may not use** (`screen/static_ast.rs`, the kinds of the compatibility report):

| Kind | |
|---|---|
| `ec` | Any other `ec` area or member: `ec.entity`, `ec.service`, `ec.web`, `ec.message`. In the browser another area throws "ec.X is not available in a server-static qvt screen" |
| `sri` | Any `sri` call. The renderer is not in the browser |
| `context` | `context.x` or `context.get(...)`. Use the bare name |
| `utilities` | `ObjectUtilities`, `CollectionUtilities`, `WebUtilities`, and the rest of `StringUtilities` |
| `server-global` | `System` and other server names |
| `decimal` | `add`, `subtract`, `multiply`, `divide`, `compare`, `isZero`, `setScale`: the package holds a decimal as a string |

Compute such a value in the screen's `actions` and put the result in the context: a formatted amount, a name for an
id, a flag for a condition.

A screen cannot be static at all when (`statics.rs` `structure_reasons`): its qvt macro module is not the built-in
one; its `render-modes` leave out `qvt`; it has `allow-extra-path`; a form is `dynamic="true"`, extends an
expression, takes its fields from an entity or service named by an expression, or says a `server-static` without
`qvt`; a `section-include` or `include-screen` names its target with an expression; or it includes a screen that has
forms.

`moqui lint --screens --qvt-static [report-file]` writes the compatibility report of every screen: whether it is
marked and eligible, the reasons, and each violation with its element. It also renders each screen with a wrapped
`ec` that records a use the static scan could not see.

## In the browser

### The browser `ec`

A static template's expressions see `ec` as the object `qvt.makeEc` makes
(`webroot/screen/webroot/js/WebrootVue.qvt.js`; `MoquiBrowserEc` in `moqui-host.d.ts`). It holds the session's values
and the formatter, and does not reach the server.

| Member | |
|---|---|
| `ec.l10n.localize(text)`, `format(value, pattern)`, `formatCurrency(amount, uomId, digits)`, `formatCurrencyNoSymbol(...)` | From the locale catalog and the client's formatter |
| `ec.user.userId`, `username`, `locale`, `timeZone` | The session's |
| `ec.user.userAccount` | `partyId`, `emailAddress`, `userFullName`, `locale`, `timeZone`; no password fields |
| `ec.user.getPreference(key)` | From the preferences the page was given; null when not there |
| `ec.resource.expand(text, table)`, `expandNoL10n(text, table)` | `table` is the functions the compiled template carries, by expression text. An expression not in the table throws |
| `ec.factory.moquiVersion` | |

Beside `ec`, the template scope has `$mq` (the template's helpers) and `$scope` (the scope itself).

### `.qvue` files

A `.qvue` file is a Vue component served by an XML screen in the `qvue` render mode
([Qvt-Client, Loading a screen](../ui/Qvt-Client.md#loading-a-screen)). Its script runs only in the browser:

```html
<template><div>
    <m-form name="GalleryTask" :action="mScreen.path + '/saveTask'" :fields-initial="initial" v-slot:default="formProps">
        ...
    </m-form>
</div></template>

<script>
module.exports = {
    inject: { mScreen: { default: null } },
    computed: {
        initial() { return { taskName: '' }; }
    }
};
</script>
```

- The `<script>` gives the component as `module.exports = {...}`, `export default {...}` or `define(...)`.
- There is no server `ec`, no context and no `sri` in it, and no `ec` is put in its scope. It talks to the server
  through the transitions of its XML screen, which keep the parameters, the authorization and the actions.
- `inject: ["mScreen"]` gives the screen's own `path` and `parameters`, for building a transition's URL.
- With `template="false"` on its `<text>` element the file is sent as it is: a `${}` in it is not evaluated on the
  server. Such a file (and a `.qvue` file under a screen) is also answered compiled, for a page on the runtime build of
  Vue with no `unsafe-eval` ([Qvt-Client, Bundled qvue](../ui/Qvt-Client.md#loading-a-screen)): then its script runs once
  on the server, with no `ec` and a stand-in `moqui`, to find the string templates of its components, so it must not need
  the browser when it loads (`window`, `document`, `Vue` at the top level; inside methods they are fine), and it cannot be
  a `<script setup>` or a module.
- Use the `m-*` components and the shell's feedback ([Practices-App-Dev](Practices-App-Dev.md#6-vue-single-file-screens-qvue)).

The XML screen beside it declares the mode and the file:

```xml
<screen render-modes="qvue,tui">
    <transition name="saveTask">...</transition>
    <widgets><render-mode>
        <text type="qvue" location="component://example/screen/Gallery/QuickTask.qvue" template="false"/>
        <text type="tui"><![CDATA[...]]></text>
    </render-mode></widgets>
</screen>
```

Such a screen has no html mode. Asked for in html under Standard's `/apps` (its menu, a link, a bookmark), it answers a
redirect to the same path and query under `/qapps`, where Material renders it; elsewhere an html request is a 404.

## `moqui lint --screens`

`moqui lint --screens [report-file]` checks every screen and form XML file under the runtime's components
(`crates/moqui-devkit/src/screen_lint.rs`): the files under a `screen` directory, the screen parts under a `template`
directory (the targets of `section-include` and `transition-include`, by their `screen` root) and `screen-extend` files. The argument is the file the report is written to, not a screen to check:
naming a screen there overwrites that screen. With no file the report goes to standard output.

| It checks | |
|---|---|
| Expression attributes | `condition`, `from`, `in-map`, `parameter-map`, `text-map`, `map` of a form-single and the `list` attributes must parse as JavaScript |
| `${}` in other attributes | Each embedded expression must parse |
| `<script>` and `<expression>` bodies | Must parse |
| `actions`, `always-actions`, `pre-actions`, `row-actions`, and a transition's `service-call` | The generated script must parse |
| `<text template="true">` bodies | Must compile as a fancy template |
| Widget elements | An element no macro names is reported: it would render as a placeholder |
| Attributes | An attribute the XSD does not define on its element (`<container condition>`, `<display align>`) is listed as a warning: the renderers ignore it, or the XSD has not caught up with one they read. It does not change the exit code, as `moqui check`'s schema warnings do not |
| Bulk actions | A field the user fills in a form of a list's `row-selection` that has the name of a `parameter` of the screen, where the transition (or the included one) answers `url="."` or has a response with no url, is an error: the answer shows the list for the value typed. The fields of a form it `extends` count too, and a list in a section is checked with each screen that includes the section. Name the field for what it does (`toAssigneePartyId`), or set the name in the transition when it is meant (`from="owner"` hands it on, which is not setting it) |
| Empty parameters | A `parameter` with `value=""` and no `from` in a `default-response`, `conditional-response`, `error-response`, `link`, `image`, `dynamic-container` or `dynamic-dialog` is an error: it is no value, so the parameter has the context's value of its name. `from="null"` takes it away |
| `key-fields` | A name in the `key-fields` of a `form-list` that is no field of the list (or of one it `extends`), or that is a field the user fills, is an error: no row is known by it after a save drawn in place. A list with `auto-fields-...` is not checked for a name it lacks |
| `update-in-place` | On a screen that is `server-static` for qvt it is listed with the attributes above: it has no effect in the browser |
| Declared actions and panels | An `ext-action` or `ext-panel` the load would leave out (no `name` or `slot`, not exactly one target, a screen by location, a `condition` or `parameter` that is not of its form, an `app-root` that is not a list of names) is an error |
| `plain-screen-link` | A `link`, `image` or transition response (`default-response`, `conditional-response`, `error-response`) with `url-type="plain"` whose `url` is a screen path: a literal `//Name...` (not a host: its first name has no `.` or `:` and is not `localhost`) or a `${}` expression that reads `sharedLinks`, `appLinks` or `linkBase`. A plain url is written as it is, so the browser takes `//People/Person` for the host `People` (a response redirects there); leave out `url-type` or use `screen`. Listed under its name as a warning, with its count (zero when none), and it does not change the exit code. Only what the XML decides is checked: a url from another variable is not |

A parse failure, an unknown element, a declared action or panel that would be left out, a bulk action's field named as a parameter, a parameter with an empty value, a key field that is none, or a template that does not compile is printed and makes the command exit 1.

The report also has, as information:

- the idiom totals by class (Groovy, hazard, valid JavaScript) and the sites of each file, with the idiom names of
  [JS-XML-Actions](JS-XML-Actions.md#moqui-lint);
- the TUI worklist: a `qvt` or `qvue` text with no `tui` text beside it, a `qvue` screen without `tui` in its modes,
  and a `tui` text with a `${` outside `JSON.stringify(`;
- containers, boxes, rows and sections with no `name` or `id`, which a `screen-extend` cannot anchor to;
- `.ftl` template locations, which are listed and not compiled.

Keep a changed screen's idiom count from growing: a hazard such as `empty-collection-truthiness` parses and then
does something other than the Groovy it came from.

## Pitfalls

- `condition="list"` is true for an empty list. Write `list.length`.
- A read in `always-actions` runs on every request to a transition of the screen, a drop-down's search included.
  Read the record in `actions`.
- A transition's `<actions>` run even when its `service-call` failed. Test `ec.message.hasError()` first when they
  must not.
- Two `conditional-response` conditions that both hold give the first response, in document order; the conditions
  after it are not evaluated. Moqui Java takes the last that holds.
- A widget that fails renders its error into the page, with status 200. A test checks the output for
  `Error rendering`.
- In a static screen `context.x` and `ec.web.parameters.x` are violations: a request parameter is a bare name of the
  package.
- A `.qvue` reads its query from `mScreen.parameters`, not from the page's URL: it may be loaded in a dialog or a
  tray.

## Component libraries

A service or screen action can use `ec.resource.script("component://my-app/script/libs/round.js").default(value)`.
The properties of the returned object are the exports of the selected npm entry point.

A screen (or its site's `screen-extend`) selects a client library with
`<client-library library="my-app/round" render-mode="qvt"/>` alongside its extension declarations before the
screen's actions and widgets. Qvt waits for each declared bundle before using the screen. Its client JavaScript
can then call `moqui.libraries["my-app/round"].default(value)`. The same declaration works with server-static
templates and a qvue served as its bundle (`?_qvt=bundle`), whose registration names the libraries. For such a qvue,
put markup in the file's template or a literal component template: the compiler can then generate render functions
without running the library on the server. The desktop shell's bundled screens (`precompiled_qvue`) do not load client
libraries. See [component build and review](../Build-Test.md#add-a-component-library).
