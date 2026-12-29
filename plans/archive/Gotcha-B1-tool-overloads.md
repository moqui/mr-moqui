# Part B1: overloads in the tool layer (mr-moqui)

Read at mr-moqui 8f4ff59 (usage counts also over mr-mantle 19a8e93, mr-boss 10e5445, mr-marble 89e9ce2, mr-pass 0ae3502).
Read only; nothing built or run. Counts are grep counts over *.xml and *.js unless said otherwise. Scripts in
/home/user/scripts/B1/ (bools.py, exprattrs.py).

## 1. Summary

- The worst overload is not a name but a hidden rule: **whether an attribute takes `${}` is decided by each renderer,
  not by the schema type.** The terminal renderer writes `container-box type` and `link btn-type` raw, so 32 screens'
  computed tones are lost in the TUI, and `form-list paginate="${...}"` is never expanded anywhere (B1-1).
- `EntityFind.condition(...)` has four shapes with three different rules for combining: one replaces, two AND, and the
  map form drops entries silently (non-fields always, non-key fields under `one()`), which can drop a scope check (B1-2).
- `makeCondition` has four shapes chosen by the type of the first argument, positional `orNull`/`ignoreCase` flags
  (212 bare-boolean calls), and an unknown join operator silently becomes AND (B1-3).
- `setFields(map, true, null, null)` is written about 940 times where `setAll(map)` is the documented same (B1-4).
- Conf: `timeout` is minutes, milliseconds or seconds by element; switches use four vocabularies and "empty" means off,
  default, never or refused by field (B1-6, B1-7). The `setup` verb is taken as read-only by the static-screen lint,
  though five setup services write (B1-8).
- Rust has few multi-bool signatures and none widely called: fine.

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk |
|---|---|---|---|---|---|---|
| B1-1 | hidden behavior | Expression (`${}`) support per attribute is decided by each renderer, not by the schema type. Enum-typed `container-box type` and `link btn-type` are expanded by qvt and html, written raw by the TUI. `form-list paginate` (xs:string) is never expanded. `search-form-inputs paginate` is pasted into generated JS as code in one place and compared with "false" in another | `container-box type` is `color-context` (mr-moqui/runtime/components/base/framework/xsd/mr-xml-screen.xsd:1147, mr-common-types.xsd:145). qvt expands it (template/screen/ScreenQvt.js:3039, `noL10n` = expand, :54), html too (ScreenHtml.js `data-type: noL10n(...)` in containerBoxMacro), TUI writes `jsString(attr(node,"type"))` (ScreenTui.js:1852), and the terminal maps an unknown name to no tone (crates/moqui-tui/src/theme.rs:77-86). `btn-type`: qvt `xn(...)` ScreenQvt.js:1222, html ScreenHtml.js:755-756, TUI raw ScreenTui.js:434. 16 boxes and 16 links use `${}`, e.g. mr-boss/screen/Projects/WorkItems/Import/Result.xml:110, mr-marble/screen/SimpleScreens/Order/OrderDetail.xml:732, mr-moqui/runtime/components/base/tools/screen/System/EdgeNode/Pair/Test.xml:126, mr-boss/screen/Commons/Search.xml:113, mr-boss/screen/Sales/Quotes/QuoteTemplateDetail.xml:156. `paginate`: mr-xml-form.xsd:461, compared raw in ScreenQvt.js:1539, ScreenHtml.js:1209, ScreenHtmlPrint.js:373; the one expression use, mr-boss/template/MaintenanceDowntimeParts.xml:128 `paginate="${!outageTab}"`, can never turn paging off. Search-form-inputs: XmlActions.js:186,194 (value spliced as code) vs :540 (`!== "false"`) | Give every screen and form attribute one of three kinds in the schema: static, `boolean-expandable`, or an expandable enum (`color-context-expandable`). Have the renderers read attributes through one helper per kind (ScreenSupport.js), so the TUI cannot drift. Until then: expand `type` and `btn-type` in ScreenTui.js, and make `paginate` boolean-expandable and expand it (or have `moqui lint` refuse `${}` in a static attribute) | M | Low for the TUI fix (two lines, terminal only). The helper touches four renderers; run the screen render specs |
| B1-2 | overload | `EntityFind.condition` has four shapes with three combining rules: `(field, value)` replaces an earlier value for the field; `(field, op, value)` and `(conditionObject)` are ANDed; `(map)` is ANDed but drops entries that are not fields, and under `one()` with the whole primary key drops the non-key entries, so a scope check put in the key map stops filtering | crates/moqui-core/src/script/host/entities.rs:735-741 (replace), :746-775 (map: non-fields skipped at :773); crates/moqui-entity/src/entity/find.rs:250-262 (`condition_from_map`: "A find one with the whole primary key leaves such an equality out"); docs/dev/JS-Core-API.md:555-563 (the rule spelled out, after SEC-BOS-97), :567-570. `.condition({` 1,511 calls (mr-moqui 463, Mantle 466, BOSS 421, Marble 65, PASS 96), 389 with `.one()` on the same line | Make the shapes say what they do: `condition(map)` always filters by every field it names (as `list()` does), and a new `key(map)` (or `oneByKey`) takes the primary key and ignores extras. Short of that, `moqui lint` warns on a map literal that holds the whole key and another field passed to a find ending in `one()`, and warns on a map entry that is not a field | M | Changes Java's `one()` behavior for map extras, so some finds that today return a row would return null. Each warning needs a look |
| B1-3 | overload | `makeCondition` picks its meaning by the first argument's type; argument 1 is the join for a list but the comparison operator for a map; any join operator other than `or` is AND with no error (a comparison operator typo is an error); `orNull` and `ignoreCase` are bare positional booleans, the fifth one an MR addition duplicating `.ignoreCase()` | crates/moqui-core/src/script/host/conditions.rs:457-500 (dispatch), :407-415 (`join`: not "or" means and), :68-100 (unknown comparison operator errors), :481-487 ("The fifth argument is not Java's"). docs/dev/JS-Core-API.md:773-776. Calls ending `, true)` 149 (orNull), `, false, true)` 61 (ignoreCase), `, true, true)` 2, against 299 `.ignoreCase()`; e.g. mr-moqui/runtime/components/base/framework/service/org/moqui/report/ReportReads.js:249, .../ui/NotificationServices.xml:148, .../resource/WikiPageName.js:64 | Refuse a join operator other than `and`/`or` (an error, as for comparisons). Lint the fifth argument towards `.ignoreCase()` and the fourth towards a named form (`makeCondition(f, op, v).orNull()` or an options object); keep the positional forms working for Java code | S | Refusing unknown joins can break a call that passes a variable; grep shows only literal `and`/`or` (153 calls) |
| B1-4 | inconsistent | `setFields(map, true, null, null)` written by hand about 940 times; `setAll(map)` is documented as exactly that. `pks` is a three-way flag (true key fields, false others, null all) and the text "true" counts as all | docs/dev/JS-Core-API.md:638-639; crates/moqui-core/src/script/host/entities.rs:1951-1962. Long form: mr-moqui 819 (e.g. runtime/components/base/framework/service/org/moqui/call/Calls.js:551,562,566), BOSS 90, Mantle 26, Marble 5, PASS 1; `false, null, null` 18. Generated too: template/XmlActions.js:625 | Use `setAll` in new code and in generated code; a lint hint for the long form. No API change | S | None for a rewrite (same call). Not run |
| B1-5 | overload | `service-call` attributes mix keywords into expression or name slots: `in-map` is `true`/`context` (whole context), `false`/empty (none) or a JS expression; `out-map` is `context` (each result on the stack) or a name; `web-send-json-response` is `true` (all results) or an out-parameter name; `out-map` on an `async` call is dropped with no warning | template/XmlActions.js:316-318, :345 (in-map), :378-394 (out-map, `outMap && !isAsync`), :400-410 (web-send-json-response). Counts: in-map="context" 827, in-map="true" 140, other 1,592; out-map="context" 768, a name 3,421; web-send-json-response="true" 148, a name 21; async="true" 8. docs/dev/JS-XML-Actions.md:159-167 | Keep (Java's). Write one spelling (`in-map="context"`) in docs and lint the other; make `out-map` with `async` a load error | S | None |
| B1-6 | inconsistent | Conf time units: an attribute named `timeout` is minutes, milliseconds or seconds by element; several timeouts state no unit at all | mr-moqui/runtime/components/base/framework/xsd/mr-moqui-conf.xsd:726 (session-config timeout, minutes), :747 (endpoint timeout, milliseconds), :1427 (pdf timeout, seconds), :1919 push timeout and :2019 alias timeout (no unit), :804 websocket-timeout (no unit; conf value 600000, conf/MoquiDefaultConf.xml:736, so ms). Neighbours: :2237 sync-interval minutes, :2379 idle-timeout seconds, :1496 check-interval-ms. Suffixes in use: -seconds 48, -days 48, -minutes 26, -hours 14, -ms 11; about 29 time attributes have no suffix | Document the unit on every time attribute now (docs only). For new attributes, a unit suffix always; for the unsuffixed ones, add suffixed aliases and keep the old names | S | None for docs. Aliases need conf merge tests |
| B1-7 | inconsistent | Conf switches and "empty" mean different things by field: true/false (171 boolean-typed), dev/true/false, off/on/auto, off/shadow/enforce, off/registered/...; empty means off, default, "never in production", or is refused | mr-moqui-conf.xsd:2325-2326 (command-line, host-sessions: dev/true/false, "any other value, empty included, is off"), :2654 (discovery), mr-common-types.xsd:48 (`endpoint-enabled` true/false/dev), :2898 (listen auto/on/off), :323 and :976 (off/shadow/enforce), :1989 (oauth-registration off), :2698 (admin-commands default off). Empty: :856 (turns it off), :1334 (is the default), :1496 (never in production, 2 s otherwise), :833, :850, :2269 (refused: set enabled="false") | Add one shared `switch` type (true, false, dev) in mr-common-types.xsd and use it for every dev-gated switch; say "off" as `false` where the field is a plain switch. In the conf doc, one line per field on what empty does | S | None (types only tighten validation) |
| B1-8 | hidden behavior | A service whose verb is `setup` is taken as read-only by the server-static screen check, but five setup services write | crates/moqui-core/src/screen/statics/report.rs:388-394 (`READ_ONLY_VERBS = ["get","find","setup"]`); mr-service-definition.xsd:152-156 ("A get, find or setup verb is taken as read-only too"). Writers: mr-moqui/runtime/components/base/framework/service/org/moqui/admin/CertificateServices.xml:64 (setup#AcmeName orders a certificate), .../git/GitServices.xml:147 (setup#GitLfs), .../impl/UserServices.xml:1264 (setup#UserAuthcFactorTotp), .../security/VaultServices.xml:31 (setup#PersonalKey), mr-boss/service/ironstone/projects/ProjectServices.xml:1652 (setup#ProjectDocs creates a space) | Drop `setup` from the verb list. Mark the read-only setup services `read-only="true"` (Mantle's setup#UserOrganizationInfo, mr-mantle/service/mantle/party/PartyServices.xml:534, is described as "called per screen render in pre-actions") | S | The lint then reports setup calls in pre-actions until marked. Lint only, no runtime change |
| B1-9 | overload | The attribute name `type` has about ten meanings in the screen, form and actions schemas: an HTML tag, a color, a list of render modes with an `any` fallback, a UI-type key, a value kind, a merge position, a menu style, a message severity, an object type | mr-xml-form.xsd:836 (label: tag), :877 (editable: tag), mr-xml-screen.xsd:1118 (container: tag), :1147, :1297, :1338, mr-xml-form.xsd:1430 (color), mr-xml-screen.xsd:1910 (text: render modes), mr-xml-form.xsd:241 (columns: `_uiType`), :1219 (date-find: value kind), mr-xml-screen.xsd:239 (actions-extend: position), :978 (subscreens-menu: tab/popup), mr-xml-actions.xsd:983, :1006 (message: severity), :1171 (set: object type). label type is used as typography: p 5,358, h5 846, div 797, span 707, h6 309 | No rename (Java names). For new elements use a specific name (`tone`, `tag`, `modes`), and in the widget docs say per element what `type` is | S | None |
| B1-10 | overload | Framework services with a shared union signature or an operation switch, whose parameters say nothing about which call needs what | mr-moqui/runtime/components/base/framework/service/org/moqui/ui/UnitServices.xml:3-39, :42-78 (get#UnitContext, store#Unit, and two more: the same 17 in and 13 out parameters, so a `get` takes changeReason and expectedRevision; no descriptions), :156-167 (end#UnitConversion has its own). .../admin/ConstitutionServices.xml:104 (edit#ConstitutionDocument: 23 operations over 15 optional parameters, the per-operation needs only in prose). 49 mr-moqui services take action, operation, command or op (scan/gotcha-scan.json services.dispatch_sites) | UnitServices: give each service its own parameters and a description. edit#ConstitutionDocument: keep the reducer, put a per-operation parameter table in its description. The rest: see Checked and fine | S | None |
| B1-11 | overload | `like` on a `text-fts` field silently becomes a full-text search; effect on searches is Part C | crates/moqui-db/src/sql/condition.rs:825-833 (`fts_like`) | See Part C | - | - |

## 3. Details

**B1-1, expression support per renderer.** The schema gives three kinds of boolean (`boolean` 147 attributes over
form, screen and actions, `boolean-expandable` 4, and `xs:string` documented as "may be an expression", e.g. status-bar
`read-only`, mr-xml-screen.xsd:1646) and enums such as `color-context` that do not allow `${}` at all. The renderers
ignore the type: each decides per attribute whether to expand. For `container-box type`, qvt generates
`const $type = ${noL10n(...)}` (ScreenQvt.js:3039; `noL10n` expands when the text has `${`, :54) and html writes
`"data-type": ${noL10n(...)}`, but the TUI emits `type:${jsString(attr(node, "type"))}` (ScreenTui.js:1852), so the
terminal gets the text `${result.failedCount ? 'warning' : 'success'}`, which `Role::of_type` (moqui-tui/src/theme.rs:77-86)
maps to no role: the import result, the warranty assessment, the shipment assembly and the order approval boxes lose
their warning or success tone in the terminal only. `link btn-type` is the same (ScreenTui.js:434 against
ScreenQvt.js:1222 and ScreenHtml.js:755-756, whose comment says "a btn-type with ${ can differ by row"). The other way
round, `form-list paginate` is typed `xs:string` with no word on expressions (mr-xml-form.xsd:461) and every renderer
compares the raw text with "false", so BOSS's `paginate="${!outageTab}"` always paginates. On `search-form-inputs`,
the value is pasted into the generated script as code (XmlActions.js:194), so `true`/`false` work and `${x}` would be a
script syntax error, while the iterator choice at :540 treats any value but "false" as true. The drop-down flags show
the right pattern: the TUI tests `${` and expands at run time (ScreenTui.js:612-617). A shared reader per schema kind
would make the schema the one source; a `moqui lint` rule that refuses `${}` in a static or enum attribute would catch
the rest. Overlaps C2-3 only in that both are TUI parity gaps.

**B1-2, `condition` shapes.** Three rules sit behind one name. A second `condition("statusId", x)` replaces the
first (Java's simple map, entities.rs:735-741), but `condition("statusId", "equals", x)` beside it is ANDed. A map is
ANDed, yet entries whose names are not fields are skipped with no warning (entities.rs:773), so a misspelt key widens
the find. And with the whole primary key in the map, `one()` leaves out the map's other entries (find.rs:256-262), so
`find("X").condition({orderId, ownerPartyId}).one()` does not check the owner. JS-Core-API.md:555-563 states the rule
and tells authors to write a scope check as `condition(field, value)`; the 389 same-line `.condition({...}).one()`
calls were not read one by one (not checked whether any carries a scope field). Making the map always filter, or
moving key lookups to their own name, removes the rule a reader has to know.

## 4. Checked and fine

- `begin-transaction` default false on a screen (mr-xml-screen.xsd:80) and true on a transition (:413): a render reads,
  a transition writes. Java's defaults; deliberate.
- `paginate` default true on form-list (mr-xml-form.xsd:461) and false on section-iterate (mr-xml-screen.xsd:1089): the
  form-list shows page controls for a list paged by its find or service; a section-iterate cuts the list itself
  (crates/moqui-core/src/screen/sri/sections.rs:357-364). Different jobs. Whether form-list's default is right is Part A.
- `allow-empty` default true on date-period (mr-xml-form.xsd:1237) and false on drop-down (:1352): different widgets;
  the drop-down default (3,105 explicit `true`) is Part A's.
- `show-order-by` true/false/case-insensitive (mr-xml-form.xsd:1068-1077): an enum, handled alike by all four renderers
  (ScreenQvt.js:2855, ScreenHtml.js:2204, ScreenQvtStatic.js:1775, ScreenTui.js:1425-1428). Java-compatible.
- `read-only` means "skip the insecure-parameter check" on a transition (mr-xml-screen.xsd:417), "writes nothing" on a
  service (mr-service-definition.xsd:152), "no editing" on text-area (mr-xml-form.xsd:1565) and status-bar
  (mr-xml-screen.xsd:1646). Each is local to its element; the setup-verb part is B1-8.
- `service-call multi` true/false/parameter (mr-xml-actions.xsd:128-135): Java-compatible, documented; 59 `true`.
- Rust: 17 functions take three or more bool parameters, none more than four, all private or `pub(crate)`
  (bools.py). The widest, `layout` (crates/moqui-desktop/src/browser/mod.rs:83, 15 calls inside moqui-desktop) and
  `readiness_of` (crates/moqui-host/src/presenter/services.rs:1351, one caller at :1412 plus tests), are local; the media
  `readiness_of` already takes a struct (crates/moqui-host/src/media/services.rs:525). Not worth a change.
- Action-switch services in mr-moqui (49): most are protocol messages or bulk actions whose operations each go
  through their own access-checked service, e.g. set#ThreadState with deleteForever beside read
  (mr-moqui/runtime/components/base/basic-comms/service/org/moqui/comms/InboxServices.xml, set#ThreadState description)
  and change#CallStage (.../framework/service/org/moqui/call/StageServices.xml). Fine as designed.
- Conf ports: "off or empty is refused: set ...-enabled=false" (mr-moqui-conf.xsd:833, :850, :2269, :3014, :3176) keeps a
  port from doubling as a switch. Good pattern; B1-7 proposes it for the rest.
- `ec.cache.getCache(name)` makes an unconfigured cache on first use (JS-Core-API.md:415): Java's; the 18 unconfigured
  names in use (e.g. `mantle.request.MailTrustWarned`) look deliberate.
- Comparison operators: an unknown one is an error (conditions.rs:98-100), and `in` splits text on commas
  (crates/moqui-db/src/sql/condition.rs:278-285), as Java's `valueToCollection`.

## 5. Covered elsewhere

- Hand-written per-mode `text type="qvt"`/`"tui"` markup (the render-mode `type` of B1-9): redundancy C2-3.
- Script helper copies (`yes`, `ms`, `page`) that reimplement framework calls: redundancy A1, A6, A13.
- `likeText` escaping two ways and case-sensitive forum `like`: redundancy B2-13/16, B2-20; LIKE versus full text: Part C.
- Policies and settings services (`store#RecoveryPolicy` mode, runtime settings): Data Model M4.
- Approval dispatchers (`action` submit/approve/refuse): Data Model M5; app-layer dispatchers: Part B2.
- `ignore-error` with `clearErrors` and the form-list and drop-down defaults: Part A.

## 6. Not checked

- Whether `moqui lint` or the screen loader validates enum attributes against the schema (it would flag the 16
  `container-box type="${...}"`); and whether the TUI client expands `${` itself anywhere (no sign of it in
  crates/moqui-tui/src/theme.rs).
- Whether any of the 389 `.condition({...}).one()` calls puts a scope field in the key map (B1-2).
- Whether the Mantle `setup#UserOrganizationInfo` and `setup#ClientProjectInfo` write (B1-8 assumes read-only from the
  description).
- Rust stringly-typed options and `Option` combinations that encode modes; `call_xml`'s bit flags
  (XmlActions.js:299-306) are generated code only.
- What `crypt-pass` empty does at run time beyond the schema text (mr-moqui-conf.xsd:2080); the shipped value is
  generated (MoquiDefaultConf.xml:1981).
- Whether a transition marked `read-only="true"` that writes is caught anywhere.
- Unit of `push@timeout` and `alias@timeout` (B1-6): read from neither code nor doc.
