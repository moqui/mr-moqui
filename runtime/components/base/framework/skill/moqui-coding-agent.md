---
name: moqui-coding-agent
title: Changing Moqui components from a coding agent
description: Use when you edit a Moqui component's files from a terminal or editor and need them live, checked and extended the right way.
kind: guide
aliases: [moqui check, moqui refs, dev reload, live reload, extend-entity, screen-extend, site component, coding agent]
sections:
  reloading: What a saved file reloads on a dev instance, and when a restart or rebuild is needed
  checks: The schema checks moqui check runs on a file
  references: The reference checks of names in a file
  expressions: The expression checks
  extending: Extend an upstream component from the site component instead of editing it
  specs: Running a component's specs
  language-server: moqui lsp for an editor or an agent with an LSP client
  remote: Checks and references from a running dev instance with --server
---
A Moqui component is XML (entities, services, screens, ECA rules, data), JavaScript (scripts and expressions), and
sometimes Rust. On a dev instance (`instance@purpose` dev, the default `./moq run`), the server watches every component
directory: save a file and what it defines is live a moment later. Check what you changed with `moqui check` before
you say it is done.

## Reloading
- A service file: its services are reloaded, added and removed; the next call runs the new definition.
- A SECA, EmECA or gitECA file (`service/*.secas.xml` and the like) and an EECA file (`entity/*.eecas.xml`): the rules
  of that kind are read again.
- A screen file, a `screen-extend` file, a `.qvue`, a template or a script: dropped from the caches at once and read on
  next use.
- A REST API file (`service/*.rest.xml`): the REST roots are read again. A skill file: synced into the skill index.
- An entity file: on a dev instance the entity model is linked again and the table check adds the new tables and columns
  (the reload report lists the DDL). A file that does not parse keeps the old model and says restart to apply.
- `component.xml`, `MoquiConf.xml` or the runtime conf: restart to apply. Rust source or a `Cargo.toml`: rebuild with
  `./moq build`, then restart.
- A file that does not parse keeps the definitions loaded before; the server log names the file and the error.
- The server log has one `Dev reload:` line per change with what was reloaded.

## Checks
Run `moqui check` (or `./moq run check` from the repository) with the files you changed, or with no files to check
what git shows as changed. Each problem is `path:line:col: error: message [rule, skill#section]`; `--json` gives one
JSON object per line. The exit status is 1 when there is an error and 0 otherwise, so it works as a hook.

- A file that does not parse as XML keeps the definitions loaded before.
- A .qvue template that Vue's compiler refuses does not render.
- An element the schema does not allow here is a typo or misplaced.
- An attribute the schema does not define for the element is ignored.
- A required attribute is missing.
- The value is not one the attribute allows.
- The attribute takes one of its listed values as written, so a ${} in it is not expanded.
- The service does not register as written.

The schemas are the framework's XSDs in `framework/xsd`; each element's documentation there says what it does. Schema
problems are warnings: the XSDs trail a few attributes and values the framework reads, so check the framework's code
before changing a file for one. References, expressions and XML that does not parse are errors. A `.qvue` is no XML: its
template is compiled by Vue as the client compiles it, so `&&` and `<` are written as they are in an attribute.

## References
Names in a file are checked against what the server loaded. `moqui refs <name>` lists what uses an artifact (`--in`)
or what it uses (`--out`): the name is an artifact id (`entity:moqui.example.Example`, `service:a.B.run#Thing`,
`screen:component://...`, `form:component://...#Name`), a full or short name (`OrderHeader`, `place#Order`), or a file.
On a dev server the same index answers the MCP tools `artifact` (find, describe, refs, at, trace), `source` and
`check`.

Before changing an artifact in a component with a `hemp/` set, find what it was built for:
`moqui refs <file or id> --hemp` (the `artifact` tool's `trace`) lists the designs, activities and stories it traces to,
and from a HEMP item the code built for it. A design names what is built for it with a link
(`<link type="implements" artifact="form:component://...#Name"/>`) and the code names the design with a tag on its own
line directly before the element (`<!-- hemp: my-site:outline/Pack#e3m9 -->`, `// hemp: ...` in Rust or JavaScript);
write or change the link and the tag in the same change, and keep a tag when you move or rename what it is on. A
commit that delivers an activity names it in a trailer at the end of its message, one a line with the component:
`Activity: my-site:story/FulfilOrder#a7k2`.

- No entity or view entity has this name.
- No service has this name, and it is not an entity-auto name of an entity.
- The entity of the find around it has no field of this name.
- The service called has no in-parameter of this name.
- Nothing is at this location.
- A required in-parameter of a service the form's transition calls is given by no field, field-map or parameter.

A name with `${}` in it is made at run time and is not checked. The last is a warning, made from the artifact index
(`moqui check --extensions`): an `in-map` expression or a parameter of the URL may give the value at run time.

## Expressions
- Expressions and scripts are JavaScript, and this one does not parse.

`condition`, `from`, `in-map` and other expression attributes, `${}` in text, and `<script>` bodies are JavaScript.
Groovy idioms (`?.` on a map is fine, but `as`, `?:` with Groovy truth, closures with `->`) need the JavaScript form.

## Agent tools
A screen's tools for agents are its `agent-tool`, `agent-tool-include` and `agent-skill` elements, and those of its
screen-extend files.

- A tool that does not read as written is left out of its screen.
- An include names a tool of the screen at its location.
- A `document` is a parameter of a tool that changes that one document, and neither deletes nor sends.
- A screen has at most 8 tools, which take at most 4,000 characters with its skill text.

A tool is not named as a transition of its screen, which one authorization would name with it. The `document` is the page's
or the call's to give, not one the screen sets. A warning about a script module says that some function of it deletes or
sends: see that the tool does not reach that one.

A `document` tool runs without asking again once the user allowed it for that document, so it is also held to it as it
runs: what the check cannot see in a script fails there.

## Extending
An upstream component (the framework, or any app or library of entities and services the site does not own) is not
edited in place: an edit there is a fork that every upgrade fights. Put the change in the site's own component:

- A field, relationship or index on an upstream entity: `extend-entity` in the site component's entity file.
- A field on an upstream form, a list column, a widget, an action, a subscreen or a transition: a `screen-extend` file
  in the site component's `screen-extend` directory, at the path of the base screen.
- A rule on an upstream service or entity: a new SECA or EECA file in the site component.
- Seed data such as enumerations and status items: a seed data file in the site component.

- A screen-extend file names no base screen at its path.
- The base screen has no element of this name to extend.
- No entity has this name to extend.
- No service or entity has this name for the rule to run on.

`moqui check --extensions` checks every site extension against what it extends, which is worth running after pulling
an upstream component. A `screen-extend` needs a named form, container or section in the base screen to anchor to; a
transition replaces the base screen's transition of its name, else it is a new one. When the base screen has no anchor
where you need it, the anchor is added to the base screen as its own change, never generated.

## Specs
`./moq test <component>` runs a component's JavaScript specs (`test/*.spec.js`); `--spec Name` runs one. A spec calls
services and checks the rows they wrote with `checkData`.

## Language server
`moqui lsp` speaks the Language Server Protocol over stdio: diagnostics of each open Moqui XML file as you type (the
checks of `moqui check`), go to definition and references of the entities, services, screens and forms a file names
(the artifact index, kept current with the open files), hover with an artifact's summary or an element's or
attribute's documentation from the XSDs, completion of elements, attributes, enumerated values and entity and service
names, and document and workspace symbols.

Rename (with prepare) takes the entity field, service, form field or parameter that the attribute value or script
string under the cursor names or defines (a `from` names none) and answers one edit across the files: each
definition, each reference the index resolves to it, what takes the name from it (an `auto-parameters` parameter,
an `alias-all` alias, an `auto-fields` form field, a transition's or REST method's parameter from its service, a form
field that posts to the parameter, a declared one that merges with it, each followed by what it was made from, not
by its name), a view alias's `field`, the `exclude`s that leave it out, a form's `field-ref`s, the `key-map`s that
write both sides, and in data files a record's attribute of the field or a value that is the service's name. A
service keeps its file's prefix: give the new `verb#Noun`. It is refused, with the reason: when a reference of the
name does not resolve; when something reads the name by another name (a prefixed `alias-all`, a REST path
parameter, a form field posting to a parameter outside the rename); when a use depends on the name itself (an
`econdition` or `field-map` with no `from`, a `key-map` with no `related`, a relationship with no `key-map` on the
field as a key or by its name); when a service's noun change would change its entity (`entity-auto`, an
`auto-parameters` with no `entity-name`, a noun that names an entity); and when an edit would land in an upstream
component while `dev-aide@allow-upstream-edits` is off: the site components are those of `dev-aide@site-component` in
the conf, and with none there a rename that edits more than one component is refused.

Expressions and scripts are not references: a `from="row.statusId"`, a `${statusId}`, a script's or a `.qvue`'s use
of the name is not something rename can follow. So a rename ends with a scan that decides it: the name as a plain-text
token (bounded by anything but a letter or digit, so `row.name`, `name_op`, `$name` and `<name>` count), its upper
snake form in any case (`STATUS_ID`, for SQL) and a service's name without its `#`, in any text file of every component
and every open buffer (markup, CDATA and data files included), refuses the rename unless the place is one the rename
edits or another entity's field definition. Each place is listed (up to 20): change or check them, then rename again.
A file that cannot be read or is not UTF-8 refuses it too; binary files are passed over. A common name such as `name`
or `statusId` is written in so many places that its rename practically always refuses: rename it by hand. Code actions
offer the
nearest known names
for an unknown entity, service, field or in-parameter (`reference.entity`, `reference.service`, `reference.field`,
`reference.parameter`). An in-place edit of an upstream component while `dev-aide@allow-upstream-edits` is off (the
open text against the file at git's `HEAD`) is reported as `upstream.edit`, and where it is mechanical (fields added to
an upstream entity, a field added to an upstream form or a column to a list, each after another field) the quick fix
Extend in <site> puts the upstream file back as committed and writes the fields as an `extend-entity` in the site
component's entity file or as a form merge with `after=` in its `screen-extend` of the screen ([Extending](#extending)).
With no `dev-aide@site-component` in the conf nothing is upstream. With `--server` rename is refused, Extend is not
offered, and the quick fixes find entities and services there.

Point an editor's generic LSP client at it for `*.xml` files in a Moqui runtime, for example in Neovim:

```lua
vim.lsp.start({ name = "moqui", cmd = { "target/release/moqui", "lsp" }, root_dir = vim.fn.getcwd() })
```

or in VS Code with any generic LSP client extension, its command `moqui lsp` and its document selector `xml`. Logs go to
stderr; stdout is the protocol's.

## Remote
`moqui check --server URL`, `moqui refs --server URL` and `moqui lsp --server URL` ask a running dev instance (its MCP
tools `check` and `artifact`) instead of booting the model here, as the user of the login key `moqui tui --server URL`
keeps for that server, or of `MOQUI_LOGIN_KEY`. A local file is checked as the `component://` location of the nearest
directory above it with a `component.xml`, so the file must be in a component the server loads.

