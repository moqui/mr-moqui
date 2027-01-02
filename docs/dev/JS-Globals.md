# Globals and host values in server scripts

What a server script has besides `ec`: the names it can use without declaring them, and the host value types that
are not plain JavaScript (decimals, timestamps, XML elements, uploaded files). It is for someone writing or porting a
service or screen script. The `ec.*` API is in [JS-Core-API](JS-Core-API.md); what a service body sees and returns is
in [JS-Service-Scripts](JS-Service-Scripts.md); the XML actions are in [JS-XML-Actions](JS-XML-Actions.md); screen
scripts are in [JS-Screen-Scripts](JS-Screen-Scripts.md); the declarations an editor reads are in
[JS-Types-Tooling](JS-Types-Tooling.md).

Contents: [Bare names](#bare-names) · [Decimals](#decimals) · [Dates and times](#dates-and-times) ·
[Converting and comparing](#converting-and-comparing) · [List helpers](#list-helpers) ·
[Text helpers](#text-helpers) · [The script library](#the-script-library) · [Helper objects](#helper-objects) · [MNode](#mnode) ·
[System, ResourceReference, EdiHandler, SftpClient](#system-resourcereference-edihandler-sftpclient) ·
[Uploaded files and streams](#uploaded-files-and-streams) · [sri](#sri) ·
[Differences from Moqui Java and Groovy](#differences-from-moqui-java-and-groovy)

## Bare names

A name a script does not declare is looked up in this order: the script's own `const`, `let`, `var` and `function`
declarations, the global object (the JavaScript built-ins and the host globals below), then the context stack
(`script/oxide/names.rs` `GlobalNames`).

- **A bare read is the context stack.** `orderId` is the value the stack holds for it, the top map first.
- **An unset name is null.** It does not throw a `ReferenceError`. `typeof unset` is `"object"`. Test with `== null`.
- **A bare assignment writes the top map.** `total = 5` sets `total` in the context. A declared name is a local and
  is not in the context.
- **A list or map read by name can be changed in place.** `items.push(x)` and `map.key = value` are written back to
  the stack.
- **`context` is the stack itself**, the same object as `ec.context`, with Java's Map methods and `push`/`pop`
  ([JS-Core-API](JS-Core-API.md#eccontext)). `context.name` and the bare `name` read the same value. The stack
  refuses the name `context`.
- **A global wins over a context name.** A parameter named `compare` or `Map` is read as `context.compare`. A
  script's own declaration of the name hides the global for that script only.

### Host globals

| Global | |
|---|---|
| `ec` | The execution context ([JS-Core-API](JS-Core-API.md)) |
| `context` | The context stack |
| `sri` | The screen renderer ([sri](#sri)) |
| `toDecimal`, `toNumber` | [Decimals](#decimals) |
| `basicConvert`, `compare` | [Converting and comparing](#converting-and-comparing) |
| `orderMapList`, `filterMapList`, `filterMapListByDate` | [List helpers](#list-helpers) |
| `numberToWords`, `numberToWordsWithDecimal`, `elasticQueryAutoWildcard` | [Text helpers](#text-helpers) |
| `StringUtilities`, `ObjectUtilities`, `CollectionUtilities`, `WebUtilities`, `UserSecurityChecks` | [Helper objects](#helper-objects) |
| `MNode` | [MNode](#mnode) |
| `System`, `ResourceReference`, `EdiHandler`, `SftpClient` | [Below](#system-resourcereference-edihandler-sftpclient) |

A host global cannot be assigned (`script/oxide/engine.rs` `FREEZE_HOST_GLOBALS_JS`). One runtime serves every
script on a thread, so a replaced global would stand for the scripts after it.

- `compare = 1`, `StringUtilities = {}`, `MNode = null` and an assignment to any other host global throw
  `TypeError: compare is a host global and cannot be assigned`, in sloppy code too.
- An assignment to `ec`, `sri`, `toDecimal` or `basicConvert` does nothing in sloppy code and throws in strict code.
- The helper objects, their functions and `System` are frozen: `StringUtilities.cleanHtml = f` does nothing in
  sloppy code and throws in strict code.
- Names that begin `__` (`__moquiWrap`, `__compareOrder`, `__inDateRange`, `__isEmpty`, `__isGroovyFalse`, and
  `__moquiTrace`, the trace calls of an XML actions script a Dev AIDE Try traces) are the framework's own. Do not call
  them.

### JavaScript built-ins

The engine is quickjs-oxide. It has the ECMAScript built-ins: `Object`, `Array`, `Map`, `Set`, `WeakMap`, `WeakRef`,
`JSON` (with `JSON.rawJSON`), `Math`, `Date`, `RegExp`, `Promise`, `Proxy`, `Reflect`, `Symbol`, `BigInt`,
`Iterator`, the typed arrays, `ArrayBuffer`, `DataView`, the error classes, `encodeURIComponent` and the rest, and
explicit resource management (`using`, `DisposableStack`, `AsyncDisposableStack`, `SuppressedError`,
`Symbol.dispose`). Strings have `normalize(form)` (`"NFC"` by default, `"NFD"`, `"NFKC"`, `"NFKD"`), and a regular
expression with the `u` flag has the Unicode properties (`\p{L}`, `\p{M}`, `\p{Nd}`). One match takes 200 million steps at most, about a
second, and then throws an `InternalError`; a pattern somebody else wrote belongs in `StringUtilities.regexTest`. The framework adds these (`script/oxide/builtins.rs`), which a script may replace as it may any
built-in:

| Built-in | |
|---|---|
| `queueMicrotask(callback)` | Runs the callback one job later |
| `btoa(text)`, `atob(text)` | Base64 of Latin-1 text, as in a browser. An invalid character throws a `DOMException` named `InvalidCharacterError`. For UTF-8 text and bytes use `StringUtilities.base64Encode` |
| `DOMException` | `new DOMException(message, name)` with `name`, `message` and the legacy `code` |
| `performance` | `performance.now()` in fractional milliseconds on a monotonic clock, and `performance.timeOrigin` |

It does not have:

| Not there | Use |
|---|---|
| `console` | `ec.logger` ([JS-Core-API](JS-Core-API.md#eclogger)) |
| `setTimeout`, `setInterval` | A service job or an async service call. A script runs to its end on one thread |
| `fetch`, `XMLHttpRequest` | `ec.service.rest()` ([JS-Core-API](JS-Core-API.md#ecservice)), `WebUtilities.simpleHttpStringRequest` |
| `require`, `process`, `Buffer`, `fs` and the other Node APIs | `ec.resource` for files, `System.getProperty` for the environment, `Uint8Array` for bytes |
| `Intl` | `ec.l10n` ([JS-Core-API](JS-Core-API.md#ecl10n)) |
| `TextEncoder`, `URL`, `structuredClone`, `crypto` | The host helpers below |

A bare read of one of these is null, since it is an unset context name: `console.log(x)` fails with a `TypeError`
on null, not a `ReferenceError`.

### Engine limits

Each thread has one runtime with a 64 MiB heap. A script is stopped by the time left in its transaction or request,
64 scripts may nest, and a value that crosses to the framework may nest 200 levels. A whole number past 2^53 cannot
reach a script. The table is in [JS-Service-Scripts](JS-Service-Scripts.md#engine-limits).

## Decimals

A decimal is a host value, not a JavaScript number (`script/oxide/decimal.rs`, typed as `Decimal`). It holds up to
28 digits exactly and keeps its scale, as Java's `BigDecimal` does: `1.50` stays `1.50`.

**How one arrives.** A service parameter of type `BigDecimal`, an entity field of a decimal type
(`number-decimal`, `number-rate`, `currency-amount`, `currency-precise`), `basicConvert(x, "BigDecimal")`, a `<set>` with
`type="BigDecimal"`, and `toDecimal(x)`. A number literal such as `1.5` is a JavaScript number.

| Global | |
|---|---|
| `toDecimal(value)` | A decimal from a decimal, a number or numeric text. Null, a boolean, `NaN` or other text throws "toDecimal takes a decimal, a number or numeric text" |
| `toNumber(value)` | A JavaScript number from a decimal, a number or numeric text. Null and `""` give null |

Every method that takes another value takes a decimal, a number or numeric text. Anything else throws "a decimal
method takes a decimal, a number or a numeric string". A method returns a new decimal: a decimal does not change.

| Method | |
|---|---|
| `add(other)`, `subtract(other)` | The scale is the larger of the two. Overflow throws |
| `multiply(other)` | The scale is the sum of the two |
| `divide(other)` | Rounded half up to a scale of 10, or the larger scale of the two when that is more. Division by zero throws |
| `divide(other, scale, roundingMode)`, `divideScaled(other, scale, roundingMode)` | Java's `divide`: the quotient at `scale` places. The mode is `HALF_EVEN` when none is given |
| `setScale(scale, roundingMode)` | The value at `scale` places. With no mode, a value that needs rounding throws "rounding necessary" |
| `abs()`, `negate()` | |
| `eq(other)` | Numeric equality: `1.0` equals `1.00` |
| `compare(other)` | -1, 0 or 1 |
| `isZero()` | |
| `scale()` | The digits after the decimal point |
| `toNumber()` | A JavaScript number, with float rounding |
| `toString()` | The plain digits with the scale: `"20.50"` |
| `toJSON()` | What `JSON.stringify` writes: a JSON number, with all its digits when a JavaScript number would round them |
| `valueOf()` | Throws "decimal valueOf is not supported; use add, subtract, multiply, divide, eq, compare, isZero, or toNumber" |

A rounding mode is a Java `RoundingMode` name (`UP`, `DOWN`, `CEILING`, `FLOOR`, `HALF_UP`, `HALF_DOWN`,
`HALF_EVEN`, `UNNECESSARY`) or the old `ROUND_*` number `0` to `7`.

**Operators do not work on a decimal.** JavaScript has no operator overloading, and a silent conversion to a float
would lose the exactness a decimal is for, so `valueOf` throws.

| Do not write | It does | Write |
|---|---|---|
| `a + b`, `a * 2`, `a > 0`, `a == 0`, `Number(a)` | Throws: `valueOf` is not supported | `a.add(b)`, `a.multiply(2)`, `a.compare(0) > 0`, `a.isZero()`, `a.toNumber()` |
| `a == b`, `a === b` on two decimals | False unless they are the same object | `a.eq(b)` |
| `if (a)`, `a \|\| fallback`, `!a` | Always true: an object is truthy, zero included | `a != null && !a.isZero()` |
| `` `${a}` ``, `String(a)` | Works: the plain digits | |

```js
const lineTotal = toDecimal(quantity).multiply(unitAmount).setScale(2, "HALF_UP");
if (lineTotal.compare(creditLimit) > 0) ec.message.addError("Over the credit limit");
grandTotal = (grandTotal ?? toDecimal(0)).add(lineTotal);
const shown = ec.l10n.format(lineTotal, "#,##0.00");
```

**Where one goes.** Assigned to an entity field or passed as a service parameter it is the same decimal.
`JSON.stringify` writes it as a JSON number (`{"price":10.25}`). In a JSON answer of a transition, in a server-static
template and in the browser it is a string. `ec.l10n.format(value, "#,##0.00")` and `ec.l10n.formatCurrency` take
one.

## Dates and times

**A timestamp, a date and a time reach a script as text of epoch milliseconds** (`script/runtime/convert.rs`
`temporal_text`): an entity field, a service parameter or result, and a context value alike.

| Type | In the script |
|---|---|
| `Timestamp` (`date-time`) | The epoch milliseconds: `"1709647629000"` |
| `Date` (`date`) | The epoch milliseconds of midnight UTC of that day |
| `Time` (`time`) | The milliseconds since midnight |

The text converts back where a type is known: an entity field on a write, a declared service parameter, a find
condition on a date field, `basicConvert(text, "Timestamp")`. Besides the text of epoch milliseconds, those places
take a number of milliseconds, a JavaScript `Date` (it crosses as a timestamp), and text such as
`"2026-10-16 08:30:00"` or ISO-8601. Text with no offset is read in the session's time zone.

| Call | |
|---|---|
| `ec.user.nowTimestamp` | Now, or the effective time set with `ec.user.setEffectiveTime`, as text of epoch milliseconds |
| `ec.user.timestampMillis(value)` | The epoch milliseconds as a number, from the text, a number, a `Date` or date text. Null for null, `""` and what is not a time |
| `ec.user.getNowCalendar()` | A JavaScript `Date` of the effective time |
| `ec.l10n.format(value, pattern, locale, timeZone)` | Text in a Java date pattern. With no pattern, text of epoch milliseconds is formatted as `yyyy-MM-dd HH:mm`. The zone is an IANA name, the session's when left out |
| `ec.l10n.parseTimestamp(text, pattern, locale, timeZone)` | The timestamp, or null. Text with no offset is read in the zone named, else the session's |
| `ec.l10n.parseDate(text, pattern)`, `ec.l10n.parseTime(text, pattern)` | The date or time, or null |

```js
const day = 24 * 60 * 60 * 1000;
const dueMillis = ec.user.timestampMillis(invoice.invoiceDate) + 30 * day;
invoice.dueDate = dueMillis;                                  // a number of milliseconds converts on the write
const overdue = ec.user.timestampMillis(ec.user.nowTimestamp) > dueMillis;
const label = ec.l10n.format(invoice.invoiceDate, "MMM d, yyyy");
const when = new Date(ec.user.timestampMillis(invoice.invoiceDate));   // for the Date methods
```

- **Compare and add as numbers.** `a < b` on two texts compares characters, which goes wrong when the lengths
  differ. Use `ec.user.timestampMillis(a) < ec.user.timestampMillis(b)`, `Number(a) < Number(b)`, or
  `compare(a, "less", b, null, null, "Timestamp")`.
- **`new Date(invoice.invoiceDate)` is an invalid date**, as `new Date` does not read the text of milliseconds, and every
  comparison with it is false. `moqui lint --scripts` warns of one where the row comes from a find in the same file
  (`new-date-of-stored-time`); give it `ec.user.timestampMillis(value)`.
- **`+` on the text joins text.** `invoice.invoiceDate + day` is `"170964762900086400000"`.
- **A `date` field is midnight UTC.** `ec.l10n.format` formats text of epoch milliseconds as a timestamp in the
  session's time zone, so pass `"UTC"` as the zone for a date: `ec.l10n.format(value, "yyyy-MM-dd", null, "UTC")`.
- **A screen field shows it formatted.** A form field whose `from` is a plain path to a temporal value gets the
  value itself, and the display formats it.

## Converting and comparing

`basicConvert(value, type)` converts a value to a type by its Java name, as the `type` of `<set>` does. The short
name and the full one (`java.math.BigDecimal`) are both taken.

| Type | Result in the script |
|---|---|
| `String` | Text. A decimal gives its plain digits, a timestamp its epoch milliseconds |
| `Boolean` | `true` for the text `true` or `y` in any case and for a number that is not zero, else `false` |
| `Integer`, `Long` | A whole number. A decimal is truncated; a float with a fraction does not convert |
| `Double`, `Float` | A number |
| `BigDecimal` | A decimal |
| `Timestamp`, `Date`, `Time` | Text of epoch milliseconds. Timestamp text with no offset is read in the session's time zone |
| `byte[]`, `Blob` | A `Uint8Array` |

Null stays null. A value that does not convert, and any other type name, gives the value back unchanged: it does
not throw. Test the result when the input is not trusted.

`compare(field, operator, value, toField, format, type)` is Java's `ObjectUtilities.compare`, the compare of
`<if-compare>` and `<compare>`. The right side is `value`, or `toField` when `value` is null. Both sides are
converted to `type`; with no `type` (or `"Object"`) to the type of `field`. `format` is accepted and not used.

| Operator | |
|---|---|
| `equals`, `not-equals` | Equal by value after the conversion. Numbers are equal when their values are: a decimal `10.0` equals `10.00`, and a decimal `10.00` equals the whole number `10`. Any operator not in this table is `equals` |
| `less`, `greater`, `less-equals`, `greater-equals` | Ordered. A null `field` sorts after a value. A null on the right, or two values of different types, throws |
| `contains`, `not-contains` | The text of `field` contains the text of the right side |
| `matches`, `not-matches` | The whole text of `field` matches the regular expression |
| `empty`, `not-empty` | `field` is null, `""`, an empty list or an empty map |

```js
compare(amount, "greater", "100")                         // amount is a decimal: "100" converts to one
compare(statusId, "matches", "Order(Placed|Approved)")
compare(fromDate, "less", thruDate, null, null, "Timestamp")
```

A timestamp is text in a script, so pass `"Timestamp"` as the type to compare two of them as times.

## List helpers

They change the list in place and return nothing. Each works on an array of plain objects and on an entity list,
reading a field with `get(name)` when the item has one. A null list is left alone (`script/runtime/helpers.rs`).

| Function | |
|---|---|
| `orderMapList(list, fields)` | Sorts by the field names in the array. A `-` before a name is descending, a `+` ascending. A null sorts last |
| `filterMapList(list, values, exclude)` | Keeps the items whose fields equal every entry of `values`, as `compare` has `equals`. With `exclude` true it removes those items. Empty `values` changes nothing |
| `filterMapListByDate(list, fromName, thruName, valid, ignoreIfEmpty)` | Keeps the items in effect at `valid`: from date null or not after it, thru date null or after it. A null or empty `valid` is `ec.user.nowTimestamp`, or with `ignoreIfEmpty` true the list is left as it is |

```js
const members = ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).list();
filterMapListByDate(members, "fromDate", "thruDate", null);
orderMapList(members, ["-fromDate", "userGroupId"]);
```

## Text helpers

| Function | |
|---|---|
| `numberToWords(value, useAnd)` | A whole number in English words, the first letter capital: `numberToWords(21)` is `"Twenty one"`. Zero is `""`. `useAnd` puts `and` before the last part |
| `numberToWordsWithDecimal(amount)` | The whole part in words, then the cents: `"Five and 00/100"` |
| `elasticQueryAutoWildcard(query, allFieldPrefix)` | A `*` after each plain word so partial words match, and with `allFieldPrefix` true `*:` before it. `AND`, `OR`, `NOT` and words with query syntax are left alone. Null or blank is `"*"` |

## The script library

The helpers server scripts used to copy into each file (`blank`, `text`, `ms`, `find`, `enumText` and the rest) are one
module, `component://framework/service/org/moqui/ScriptLib.js`, with one meaning for each name. They are not globals: a
global named `text` would hide a service parameter of that name ([Bare names](#bare-names)). A script imports what it
uses by destructuring, under its own name where that differs:

```js
const {blank, textOrNull: text, find, one} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
```

The line goes first in a service module, an inline `<script>`, or a screen's actions; in an inline script, take a name the
service has as a parameter under an alias (`const {text: trimmed} = ...`). An `.html.fancy` template reads it with
`<#assign lib = ec.resource.script("...")>`. Browser code (`.qvue`, webroot JavaScript) cannot. The module is inert, so
it is made once for the run however many scripts import it ([JS-Service-Scripts, Script modules](JS-Service-Scripts.md#script-modules)).
Keep `const L = text => ec.l10n.localize(text)` in each file: a table of `L("...")` labels is inert only with its own `L`.

| Function | |
|---|---|
| `blank(v)` | Null, undefined, or only white space |
| `text(v)` | Trimmed text, `""` for null: safe to join, compare and measure |
| `textOrNull(v)` | Trimmed text, null when blank: for a field to write or a parameter to leave out |
| `dec(v)` | A decimal, 0 for null and `""`; other text that is not a number throws. Not for checking input |
| `yes(v)` | `true`, `"true"` or `"Y"`, and nothing else (not `basicConvert`'s rule, where `1` and `"y"` are true) |
| `maskedAddress(v)` | An email address or phone number as shown before its owner signed in: `a•••@example.com`, `•••23` |
| `maskedAddresses(list)` | Each of the addresses a choice is made of, masked and told apart: a little more of those that read the same (`ann•••@example.com`), then a number |
| `likeText(v)` | A `like` pattern that finds the text anywhere, its `\`, `%` and `_` escaped. A new search uses the `contains` operator ([JS-Core-API, Conditions](JS-Core-API.md#conditions)) |
| `unique(list)` | The distinct values in their first order, without null and `""` |
| `quantityText(v)` | `#,##0.###` in the session's locale; `""` for null and `""` |
| `bytesText(v)` | `B`, `KiB`, `MiB`, `GiB`, `TiB`, one decimal under 10; `""` for blank and what is not a size |
| `json(text, fallback)` | Parsed JSON, or the fallback (null) for empty or unreadable text, which it logs |
| `toMillis(v)` | Epoch milliseconds as a number from epoch text, a number or a `Date`, other text through `ec.user.timestampMillis` (no offset: the session's zone); null for null, `""` and what is not a time |
| `nowMillis()` | `ec.user.nowTimestamp` as milliseconds: the effective time when one is set. Never `Date.now()` |
| `dayKey(v)` | A time's day, `yyyy-MM-dd` in the session's zone, to compare and key; `""` for none |
| `dayText(v)` | A time's day to read, `d MMM yyyy` in the session's zone; `""` for none. Timestamps only |
| `calendarDateText(v)` | A `date` field's own day (midnight UTC), `yyyy-MM-dd`, in any session zone; `""` for null; not a time throws |
| `calendarDayText(v)` | A `date` field's own day to read, `d MMM yyyy`, in any session zone; `""` for null; not a time throws |
| `dayNumber(day)` | The day count since 1970-01-01 of a `yyyy-MM-dd`; null for anything else |
| `active(row, date)` | Whether a dated row is in effect at a time (now for none): `[fromDate, thruDate)`. A date given that is not a time throws, so it never counts as in effect |
| `rowInEffect(rows, date, rank)` | The row in effect with the highest rank, then the latest start; null for none |
| `checkedFind(entity, map)`, `checkedOne(entity, map)`, `checkedRows(entity, map)` | A find under the current authorization and entity filters, its row, its rows |
| `checkedOneWith(entity, key, match)`, `checkedRowsIn(entity, field, values, map)` | A checked key lookup with additional values verified on the row, or a checked set lookup that returns no rows for an empty set |
| `find(entity, map)`, `one(entity, map)`, `rows(entity, map)` | A find with artifact authorization off, its row, its rows |
| `oneWith(entity, key, match)` | The row of a whole primary key when it also has `match`'s values (a missing value matches none) |
| `rowsIn(entity, field, values, map)` | The rows whose field is one of the values; none for none |
| `map(row)`, `pick(row, fields)` | A row as a plain map; the fields it has |
| `enumText(id)`, `statusText(id)` | The `Enumeration` or `StatusItem` description (cached and localized by the entity), else the id; `""` for none. An app's own status words stay its own (`StatusLabels.js`) |
| `page(query, p, field, count, options)`, `pageList(list, p, field, options)` | One page with a form-list's page fields; `pageSize` 1 to 100, `options.pageSize` when the request gives none (else 20) |
| `refusal(code, reason, extra)` | A refusal as an answer: `{applied: false, reasonCode, reason, ...extra}`. Not Refusals.js's `refused`, an error to throw |
| `denied(text)` | Refusals.js's: **returns** an error, which the caller throws (`throw denied("PERMISSION_DENIED: ...")`), a 403. Mantle's `EntityLib.denied(reason, message)` throws by itself: a call written for one does nothing, or the wrong thing, with the other |
| `reasonCode(error)`, `check(test)` | A refusal's code (`error.reason`, else the `CODE:` of its text); whether a check passes, `{allowed, reasonCode}` |
| `call(name, parameters)`, `checkedCall(name, parameters)` | Call with service authorization, throwing any errors recorded in the message facade |
| `probe(name, parameters)`, `checkedProbe(name, parameters)` | The same call in its own transaction and error frame, restoring the caller's errors even on a refusal |
| `uncheckedCall(name, parameters)`, `uncheckedProbe(name, parameters)` | The two calls with authorization off for that one call, the user kept: for a write the service has checked itself, which the entity filters of the user's grant need not admit |
| `errorsError()` | The errors left on the message facade as an error to throw |

Use the checked reads for new work. The older `find`, `one`, `rows`, `oneWith` and `rowsIn` turn authorization off and
need a separate check of the caller's access to the records. Service calls and probes keep the
[nested service checks](JS-Service-Scripts.md#authorization). `moqui lint --scripts` refuses a new local copy of one of these
functions ([JS-Types-Tooling](JS-Types-Tooling.md), `script-lib-copy`); the copies there were are being replaced where
they are proved to answer the same (`node scripts/script-lib-copies.mjs` compares each with the library's). Mantle's `EntityLib.js` keeps its own (`money`, `amount`,
`dateText`, `partyName`, the posting operations) beside the ones it shares.

## Helper objects

Java's static helper classes, as objects of functions. They are frozen ([Host globals](#host-globals)). The bare
helper functions above are also on the class Java has them on. Sources: `script/host/globals.rs`,
`script/host/utilities.rs`, `script/host/tools.rs`.

### StringUtilities

| Member | |
|---|---|
| `base64Encode(value)` | Standard base64 of text (its UTF-8) or of a `Uint8Array`. Null is `""` |
| `base64Decode(text)` | The bytes, a `Uint8Array`. White space is skipped and padding is optional. Other text throws |
| `base64UrlEncode(text)`, `base64UrlDecode(text)` | URL-safe base64 with no padding, text to text |
| `camelCaseToPretty(text)` | `"productStoreId"` to `"Product Store ID"` |
| `prettyToCamelCase(text, firstUpper)` | The reverse. Characters that are not letters or digits start a new word |
| `cleanHtml(text)` | The HTML cleaned as an `allow-html="safe"` parameter is |
| `cleanChatHtml(text)` | The HTML cleaned for a chat message: the safe set, with an image only when its `src` is this server's `/richTextImage/<id>` |
| `cleanMarkdown(text)` | Markdown whose rendered HTML holds nothing the safe set removes comes back as written; otherwise each piece of raw HTML that holds something it removes is cleaned to it (a block whole, an inline tag in its context), the markdown around it as it was. What `update#WikiPage` saves for an `md` page of a space without `allowAnyHtml`; `render#WikiPage` cleans again when it shows the page |
| `regexTest(pattern, text, ignoreCase)` | Whether the text has a match of the pattern, matched in time linear in the text by the Rust `regex` syntax (no back-references or look-around), so a pattern a user writes cannot backtrack for as long as the request lasts (a forum's content rule). `\<` and `\>` are the characters, as in a `RegExp`. A pattern over 1000 characters or one that does not compile throws |
| `regexMask(pattern, text, mask, ignoreCase)` | The text with each character of each match replaced by the first character of `mask` (`*` by default), matched as `regexTest` matches |
| `stripTags(text, replacement)` | The text with each `<...>` replaced (by nothing by default), as `text.replace(/<[^>]*>/g, replacement)` gives, but in time linear in the text whatever it holds. Use it, not the pattern, on text a user or another system wrote, after cutting it to the length you keep. The result is text to show or search, never cleaned HTML (`cleanHtml`) |
| `stripStyleScript(text, replacement)` | The text with each closed `<style>` and `<script>` element replaced, its content too, in linear time; before `stripTags` for the text of a mail |
| `encodeForXmlAttribute(text, addZeroWidthSpaces)` | Text escaped for an XML attribute, characters above ASCII as character references |
| `decodeFromXml(text)` | `&lt;`, `&gt;`, `&quot;`, `&apos;` and `&amp;` put back. Null for null |
| `urlEncodeIfNeeded(text)` | URL-encoded unless it is already safe. A space is `+` |
| `encodeAsciiFilename(filename)` | A path with the characters a URI does not allow escaped |
| `paddedNumber(number, length)` | The whole number with zeros before it: `paddedNumber(42, 5)` is `"00042"` |
| `paddedString(text, length, rightPad)`, `paddedString(text, length, padChar, rightPad)` | Cut or padded to the length, on the left unless `rightPad` |
| `removeNonAlphaNumeric(text)`, `replaceNonAlphaNumeric(text, replacement)` | Null for null |
| `isAlphaNumeric(text, also, marks)` | Every character is a letter, a digit or one of the characters of `also`. With `marks` true a combining mark (`\p{M}`: a Devanagari or Thai vowel sign, an Arabic vowel, an accent in NFD) is one too, but only after a letter, a digit or another mark, so never first |
| `findFirstNumber(text)` | The first run of digits, or null |
| `getRandomString(length)` | Random text, as `ec.user.randomString` |
| `pathStringToList(path, skipSegments)` | The segments between `/`, without the first `skipSegments` |
| `escapeElasticQueryString(query)` | The query syntax characters escaped with `\` |
| `toStringCleanBom(text)` | The text without a leading byte order mark |
| `masker(mask, placeholder)` | A formatter for a mask such as `"###-###-###"`, or null for no mask. `valueToString(value)` fills the mask (`#` digit, `U` and `L` a letter made upper or lower case, `A` letter or digit, `?` letter, `H` hex digit, `*` any, `'` quotes a literal); a short value is filled with the placeholder and an invalid character throws |
| `getYearList(years)` | This year and the ones after it, as text |
| `elasticQueryAutoWildcard`, `numberToWords`, `numberToWordsWithDecimal` | The [text helpers](#text-helpers) |

### ObjectUtilities

| Member | |
|---|---|
| `isEmpty(value)` | Null, `""`, an empty array, `Set`, `Map`, entity list or plain object. `0` and `false` are not empty |
| `compare(...)`, `basicConvert(value, type)` | The [globals](#converting-and-comparing) |
| `compareLike(value, pattern)` | SQL `LIKE`: `%` is any run and `_` any one character. Case matters |
| `countChars(text, digits, letters, other)` | How many characters are of the kinds asked for |
| `toPlainString(value)` | A decimal's plain digits, else `String(value)`. Null for null |
| `addNumbers(left, right)` | A number for two numbers, else a decimal. A null side gives the other |

### CollectionUtilities

| Member | |
|---|---|
| `orderMapList(list, fields)` | The [list helper](#list-helpers); returns the list |
| `filterMapList(list, values, exclude)`, `filterMapListByDate(...)` | The [list helpers](#list-helpers) |
| `getMapArrayListValues(list, key, excludeNull)` | The value under `key` of each map in the list, null for a map without it unless `excludeNull`. Null when `list` is not an array |
| `flattenNestedMap(map)` | One map of the entries of the map, its nested maps and the maps in its nested lists. A later key replaces an earlier one. Null for what is not a map |
| `findFieldNestedMap(key, map)` | The first value under `key` in the map or a map or list nested in it, or null |
| `mapMatchesFields(map, fields)` | Each entry of `fields` equals the map's, as `compare` has `equals` |
| `mergeNestedMap(base, overrides, overrideEmpty)` | Puts the overrides into `base`: nested maps are merged, lists joined. An empty override value replaces only with `overrideEmpty` |
| `removeNullsFromMap(map)` | Removes the null entries, in nested maps and lists too; returns the map |
| `toHashMap(map)` | A shallow copy as a plain object |
| `addToListInMap(key, value, map)` | Pushes onto the array under `key`, made when missing |
| `addToSetInMap(key, value, map)` | Adds to the `Set` under `key` |
| `addToMapInMap(keyOuter, keyInner, value, map)` | Sets `map[keyOuter][keyInner]` |
| `addToBigDecimalInMap(key, value, map)` | Adds `value` to the decimal under `key`. A null value changes nothing |
| `addToBigDecimalInMapInMap(keyOuter, keyInner, value, map)` | The same in the map under `keyOuter` |
| `paginateParameters(count, listName, context)` | Sets `{listName}Count`, `PageIndex`, `PageSize`, `PageMaxIndex`, `PageRangeLow` and `PageRangeHigh` on the map given, from its `pageIndex` (0) and `pageSize` (20); returns them. When `{listName}Count` is already set it only sets `{listName}AlreadyPaginated` |
| `paginateList(listName, pageListName, context)` | Sets the page of the list `context[listName]` as the bare name `pageListName` (the list's own name when null), with the page values beside it. A list that is already a page is left as it is |

### WebUtilities

| Member | |
|---|---|
| `encodeHtml(text)` | HTML-escaped text: `& < > " '` and `{`, which is `&#123;` so that `{{ }}` in the text is not an expression of a qvt page (a Vue template); it reads as `{` in HTML text and attributes. Null is `""` |
| `encodeHtmlJsSafe(text)` | HTML escapes (`{` among them) plus those a single-quoted JavaScript string needs: for text in the script of an attribute, such as `@click="$root.setUrl('...')"`, where the HTML escapes are read back before the script is |
| `fieldValuesEncodeHtmlJsSafe(map)` | The map as a JavaScript object literal with its values escaped that way; `"null"` for what is not a map |
| `ipMatches(patterns, address)` | The address matches one of the patterns. No patterns matches every address |
| `isSafeSinglePathSegment(text)` | The text is one path segment of URL-safe characters |
| `isSameOriginRedirect(url, configuredHost)` | The URL is a path on this server, or an `http(s)` URL whose host is `configuredHost` (else the webapp's `http-host`). The request's `Host` header does not count |
| `lastPathSegment(path)` | The part after the last `/` or `\`. Null for null |
| `reportSaveLocationProblem(location)` | Why a scheduled report may not be saved at the location (outside the conf's `report` `save-roots`, through `..`, in a component, the conf or a `.env` file), or null when it may |
| `urlParts(text)` | `{scheme, host, port, path, query, userInfo}` of an absolute URL, read by the parser an outbound call uses, so a check of the host and the call agree; null for other text. The scheme and host are in lower case, an IPv6 host has no brackets, a number standing for an address is the address, and `port` is the scheme's default when none is written; `host`, `port`, `query` and `userInfo` are null when the URL has none. Use it, not a regular expression, to decide where a URL goes |
| `isRestrictedGenericEntity(entityName)` | The entity, or a view over it, is one the generic tools (auto screens, data edit, data import) do not take from a request |
| `isGenericWriteRefused(entityName, fieldName?)` | `isRestrictedGenericEntity`, or an entity only its own services write (one whose definition says `generic-access="read"`, the entity audit log, Monitor's recovery rows, drains, ingest keys, scrape targets and synthetic checks, the mail OAuth providers): a generic tool's write refuses it. With `fieldName`, also true when no generic write takes that field: a password field of the entity (`UserAccount`'s `currentPassword`, `passwordSalt` and the rest, by name or through a view), and an identity field of `UserAccount` (`username`, `emailAddress`, `externalUserId`, `publicKey`, `disabled`, `ipAllowed`, `requirePasswordChange` and the rest) |
| `genericRecord(plainValueMap)` | What an entity value's `getPlainValueMap` gives, as a generic tool shows it, each record in it by its `_entity`: without the password fields, `<field>IsSet` for an encrypted one, of `customFields` the ones the user sees, and without the records of an entity `isRestrictedGenericEntity` refuses. Null for null |
| `simpleHttpStringRequest(location, body, contentType)` | The response text of a `POST` of the body, or of a `GET` with no body |
| `simpleHttpMapRequest(location, parameters)` | The response text of a `POST` of the parameters as a form |

### UserSecurityChecks

The checks `Security.eecas.xml` runs before a write of a group membership or a permission grant. A denied check
throws, so the write fails.

| Member | |
|---|---|
| `assertPrivilegedGroupMembership(userGroupId)` | Throws when the group is privileged and the user may not write a membership in it |
| `assertSealedPermissionGrant(userPermissionId)` | Throws when the permission is sealed and the user may not grant it |
| `assertSealedGroupMembership(userGroupId, thruDate, hasStored, storedThruDate)` | Throws for a membership in a group that grants a sealed permission the user does not hold. `hasStored` is true for an update that found the stored row, so a change that only ends the membership sooner passes |
| `assertDocumentExpression(fieldPath)` | Throws for a data document field path that is an expression (it has a `(`) unless the user has `DATABASE_ADMIN` |
| `assertDocumentTemplate(text)` | Throws for a data document title or link URL or label that is a template (it has `${`) unless the user has `DATABASE_ADMIN` |
| `assertDocumentCondition(condition)` | Throws for a data document link condition that is not empty unless the user has `DATABASE_ADMIN` |
| `assertStoredTemplate(text, what)` | Throws for stored text that is a template (it has `${`) unless the user has `DATABASE_ADMIN`: an email template's sender or subject, an attachment's file name, a message remote's send URL, a subscreen row's menu title. `what` names the field in the message |
| `assertTranslation(original, localized)` | Throws for a translation that adds a `${}` expression to its original, or a message key's template that holds one, unless the user has `DATABASE_ADMIN` |
| `assertStoredExpression(text, what)` | Throws for a stored expression that is not empty unless the user has `DATABASE_ADMIN`: a filter map, an apply or attachment condition, an identity mapping's expression, a database form's condition |
| `assertFormAttribute(attributeName, value)` | Throws for a database form field's attribute that is not data (a text that is shown, a number, a flag, a date type or format) unless the user has `DATABASE_ADMIN` ([Db-Forms](../ui/Db-Forms.md#text-and-expressions)) |
| `assertJobChange(jobName, serviceName, parameterName, parameterValue)` | Throws when the signed-in user has no recent sign-in and the job asks at its start, as it is stored or with the service or the parameter given: one that imports or exports a data snapshot or backs up the database, or whose service a component names in its conf's `recent-auth-job` ([Recent-Auth](../security/Recent-Auth.md)) |
| `jobAsksRecentAuth(jobName)` | Whether starting the job, or any change of it, asks a person for a recent sign-in: the jobs of `assertJobChange`. What another job runs, its service and parameters, asks by the entity's rule (`JobRecentAuth.js`) |
| `assertRecentAuth()` | Throws, and sets the header a browser asks by, when the signed-in user has no sign-in of the last five minutes, for a service that gives access, takes a copy of everything or the like. A caller with authorization disabled passes: call it in the service's own script, as a nested service call has authorization on again ([Recent-Auth](../security/Recent-Auth.md)) |
| `recentAuthAnswered(fn)` | `fn()`, in which `assertRecentAuth` asks nobody, and what it returned: for a grant of access that a rule gives (a hire's groups, an accepted invitation's), or the rows of work whose person was asked as it began. Only in a service's own code, or with authorization disabled |
| `assertOwnPreference(userId, preferenceKey, preferenceValue)` | Throws for a value of a preference that only its user sets (`own-preference` in a component's conf), but for those the conf lets others set, unless it is that user who is at work here. The rule `UserPreferenceOwn` asks it at each write of a `UserPreference` |
| `privilegedGroups()` | The effective privileged group ids, sorted |
| `sealedPermissions()` | The effective sealed permission ids, sorted |
| `endUserSessions(userId, visitIds)` | Ends the web sessions of the user for the visits named, or all of them with none; the number ended. With none, in a transaction, those begun until it commits end then too. It checks no authority: the caller does |
| `seedLoadRunning()` | Whether a seed or install load runs here (an entity data load of a location that does not restrict sensitive entities: the CLI's, a deploy's, a component's data files), not a Tools load, an entity sync or a load of a request's text. The endpoint-change rule (`admin/EndpointSecrets.js`) lets only such a load keep a stored secret beside a new address |
| `assertUsernameFree(username, userId)` | The `UserAccountCanonicalUsername` rule's check of a write of a username: its canonical form (NFKC, trimmed, case folded; [Sealed-Secrets §3.6](../../plans/archive/Sealed-Secrets.md)) to store, or null for a name that collides with another account's during a seed or install load (no account of that form then keeps one). Throws when another account has the form outside such a load |
| `assertCanonicalForm(username, canonicalUsername)` | The same rule's check of a write that gives `canonicalUsername` without the username (the framework's fill or clear of it): it must be the username's canonical form, or null. Throws otherwise |
| `noteSecurityEvent(event, detail)` | Record a security event for the alert to a channel outside the server ([Incident-Response](../security/Incident-Response.md)): the `moqui.security.events` counter and a warning on the `moqui::security::event` log target. A script records only `revoke_all_access`, `privileged_member` and `factor_recovery`; another kind throws |

## MNode

An XML element as data with methods, Java's `MNode` (`script/host/tools.rs` `wrappers.Node`, typed as `MoquiNode`).

| Static | |
|---|---|
| `MNode.parseText(location, text)` | The root element of the XML text. Null when the text does not parse. `location` is not used |
| `MNode.parse(location)` | The root element of the XML at a resource location. Null when there is none or it does not parse |
| `MNode.make(name, attributes)` | A new element |

| Member | |
|---|---|
| `name`, `getName()` | The element name |
| `attributes`, `getAttributes()` | A plain object of the attributes, all text |
| `attribute(name)` | The attribute, or null |
| `setAttribute(name, value)` | Sets it as text, or removes it for null; returns the node |
| `text`, `getText()` | The text content, or null |
| `setText(text)` | Returns the node |
| `childNodes` | The array of child elements |
| `children(name)` | The children of that name, or all with no name |
| `first(name)` | The first child of that name, or the first child; null for none |
| `hasChild(name)` | |
| `append(name, attributes)` | Makes a child and returns it |
| `append(node)` | Adds a node and returns it |
| `remove(name)`, `remove(index)` | Removes the children of that name, or the one at the index; whether any went |
| `deepCopy()` | A copy of the element and all below it |
| `depthFirst(matches)`, `breadthFirst(matches)` | The elements below this one that the function holds for |
| `descendants(name)` | The elements of that name at any depth |
| `descendants(names)` | An object of those arrays by name |
| `toString()` | The XML text |

```js
const root = MNode.parseText(null, '<root kind="a"><item name="one"/></root>');
root.append("item", {name: "two"});
root.setAttribute("kind", "b");
const names = root.children("item").map((item) => item.attribute("name"));   // ["one", "two"]
const xml = String(root);
```

A node kept in the context keeps its methods. The form, service and entity definitions `ec` hands out
(`getFormNode`, `serviceNode`, `getEntityNode`, a REST response's `xmlNode()`) are nodes of this kind.

## System, ResourceReference, EdiHandler, SftpClient

| Global | |
|---|---|
| `System.getProperty(name)` | A system property or environment value, null when it is not set or empty, null for a conf attribute's environment name (`moqui_conf__...`: read the conf with `ec.factory.getConfValue`, [JS-Core-API](JS-Core-API.md)), and null for a name of a password, secret, token, credential or key (`_key`, `_pass`, `_pw`, `crypt`), so the crypt pass, the session key and passwords given in the environment never reach a script; a credential a script sends to another server (`pass@client-secret`) is named to `RestClient.addPropertyHeader` or, for a key in the URL, `addPropertyParameter` ([JS-Core-API](JS-Core-API.md)), which send it without returning it |
| `System.isPropertySet(name)` | Whether a property, a secret one too, has a value other than the `CHANGEME` placeholder; the value is not returned |
| `System.propertyMatches(name, given)` | Whether `given` is the property's value, compared by digest in constant time on the server; a value written `sha256:<hex>` is the secret's SHA-256 digest, which `given` is hashed and compared with (a PASS authority's client secret, kept so the server does not hold it); false when either is empty or the value is the `CHANGEME` placeholder (or ends with it). For a client secret a caller presents |
| `System.secretEquals(given, expected)` | Whether two texts are equal, compared in constant time by digest; false when either is null or empty. Use it, never `===`, to check a secret, a MAC, a digest or a token a script holds (a SIP digest response), since `===` stops at the first byte that differs ([Sealed-Secrets §3.6](../../plans/archive/Sealed-Secrets.md#36-sign-in-core)) |
| `System.secretCodeHash(name, text)` | `ec.user.singleUseCodeHash` of the secret's value followed by `text`, for `xmpp-server/upload@secret` only (an XMPP file's download token); null when it is not set |
| `ResourceReference.isTextFilename(filename)` | Whether the content type of the file name is a text type. It is the only member: get a reference with `ec.resource.getLocationReference(location)` ([JS-Core-API](JS-Core-API.md#ecresource)) |

### EdiHandler

`new EdiHandler(ec)` reads and writes X12, EDIFACT and iTrade text (`script/host/edi.rs`). The argument is accepted
and not used. The setters and loaders return the handler, so calls chain.

| Member | |
|---|---|
| `loadEnvelope(location)`, `loadBody(location)` | Loads a structure: a script file at the location that evaluates to the structure list |
| `setChars(segmentTerminator, elementSeparator, componentDelimiter, escapeCharacter)` | The separators. A null takes the X12 default: `~`, `*`, `:`, `?` |
| `setX12DefaultChars()`, `setITradeDefaultChars()`, `setEdifactDefaultChars()` | |
| `setSegmentSuffix(character)`, `setPaddingChar(character)` | |
| `parseText(text)` | The message as a map of segments |
| `segmentErrors`, `getSegmentErrors()` | The errors of the last parse, or null |
| `generateText(map)` | The text of a map of segments |
| `splitMessage(headerId, trailerId, text)` | The text split into messages at the header and trailer segment ids, as an array of text |
| `combineSegments(segments)` | The segments as one text, the segment terminator (and suffix) after each |
| `countSegments(map)` | The segments under the map, not counting the map itself |
| `EdiHandler.makeAk3(segmentError)` | Static: the AK3 segment map for a segment error, Java's `segmentError.makeAk3()` |

### SftpClient

`new SftpClient(host, username, port)` is the `moqui-sftp` client (`script/host/sftp.rs`). Bytes are `Uint8Array`s.
Close it in a `finally`: a client left open is closed when it is collected, with an error in the log.

| Member | |
|---|---|
| `SftpClient.SFTP_PORT`, `SftpClient.SSH_PORT` | 115 and 22 |
| `password(password)`, `publicKeyPkcs8(privateKeyPem, publicKey)` | The login. Return the client |
| `hostKeyFingerprint(fingerprint)` | Pins the server's host key, `SHA256:...`. Without it the key is trusted on first use |
| `preserveAttributes(preserve)` | Returns the client |
| `connect()`, `isConnected()`, `close()` | `connect` returns the client |
| `lsFiles(path)` | The file names |
| `ls(path)` | Maps of `name`, `path`, `isFile`, `size`, `lastAccess`, `lastModified` (seconds since the epoch) |
| `getBinary(path)`, `getText(path, charset)` | The file as bytes or text |
| `put(path, filename, data, charset, createDir)` | Writes text, a `Uint8Array`, an `ArrayBuffer`, an uploaded file or a resource reference. Returns the client |
| `openStream(path)` | A read stream: `read(max)` (65536 bytes when left out), `readAllBytes()`, `readText(charset)`, `close()` |
| `putStream(path)` | A write stream: `write(data, charset)`, `close()` |
| `moveFile(filePath, destDirPath, createDir)`, `renameFile(filePath, newFileName)`, `rename(filePath, newFilePath)` | Return the new path |
| `rm(path)` | Returns the client |
| `publicKey(...)`, `getInternalClient()` | Throw: they take Java objects. Use `publicKeyPkcs8` |

```js
const sftp = new SftpClient("files.example.com", "acme").password(secret).connect();
try {
    for (const name of sftp.lsFiles("/outbound")) importFile(name, sftp.getText("/outbound/" + name));
} finally {
    sftp.close();
}
```

## Uploaded files and streams

A script cannot hold a Java stream. An uploaded file and a stream of bytes are host objects that read the bytes
whole, a window at a time, or write them to a resource location as they are read (`script/host/upload.rs`).

An uploaded file is the value of a file field in `ec.web.parameters`, and of a service parameter that takes one.

| Uploaded file | |
|---|---|
| `name`, `fileName`, `getName()` | The file name the browser sent. `toString()` is the same |
| `fieldName`, `getFieldName()` | The form field |
| `contentType`, `getContentType()` | |
| `size`, `getSize()` | Bytes |
| `isInMemory()` | |
| `getString(charset)` | The bytes as text, UTF-8 when no charset is named |
| `getInputStream()` | A stream of the bytes |
| `write(location)` | Stores the file at a resource location as it is read, so a large upload is not held in memory |

A stream comes from `getInputStream()` of an uploaded file and `openStream()` of a resource reference (typed as
`MoquiResourceStream`).

| Stream | |
|---|---|
| `size`, `available()` | Bytes |
| `read(offset, max)` | Up to `max` bytes from `offset` as a `Uint8Array`, at most 8 MiB in one call. Fewer only at the end, none past it. Only the window is read |
| `readAllBytes()` | The whole content as a `Uint8Array` |
| `getText(charset)` | The whole content as text |
| `write(location)` | Writes the content to a resource location a window at a time |
| `close()` | Holds nothing open; for a `try`/`finally` ported from Java |

```js
const file = ec.web.parameters.contentFile;
if (file.size > 20 * 1024 * 1024) return ec.message.addError("The file is too large");
file.write(`dbresource://uploads/${StringUtilities.encodeAsciiFilename(file.fileName)}`);
```

## sri

`sri`, the screen renderer, is a global during a screen render. Its members are in
[JS-Templates-Macros](JS-Templates-Macros.md#the-sri-global); what a screen script sees is in
[JS-Screen-Scripts](JS-Screen-Scripts.md).

## Differences from Moqui Java and Groovy

- **No `BigDecimal` operators.** Groovy's `a + b` and `a > b` on decimals are the [decimal methods](#decimals), and
  a literal `1.5` is a number, not a decimal.
- **No Groovy truth in plain JavaScript.** An empty list, an empty map and a zero decimal are true. `==` on two
  decimals or two entity values is identity ([JS-XML-Actions](JS-XML-Actions.md#truth-and-comparison)).
- **A `List` is an array and a `Map` is a plain object.** `list.size()` is `list.length`, `map.keySet()` is
  `Object.keys(map)`, `map.containsKey(k)` is `k in map`. An entity list keeps Java's list methods, and `context`
  keeps the Map methods. A Java `Set` is a `Set`, and `byte[]` is a `Uint8Array`.
- **A `Timestamp` is text of epoch milliseconds**, not an object with `getTime()` ([Dates and times](#dates-and-times)).
- **An unset name is null**, where Groovy throws `MissingPropertyException` for a name outside the binding.
- **No Java classes.** `new java.util.Date()`, `java.util.UUID` and a static call on a Java class have no form
  here. The classes above are the ones that do, as globals with no package: `new EdiHandler(ec)`, not
  `new org.moqui.impl.util.EdiHandler(ec)`.
- **`ObjectUtilities.compare` ignores `format`.**

For those who come from JavaScript: the Moqui calls compare as a business rule would, not as `===` does. `compare`
with `equals`, and what is built on it (`filterMapList`, `CollectionUtilities.mapMatchesFields`, an entity value's
`mapMatches`, an entity list's `filterByAnd`, `findByAnd`, `removeByAnd` and `indexMatching`, an XML `<compare>`),
converts both sides to one type first and takes numbers by value: `"10"` and `10` are equal, a decimal `10.0` equals
`10.00`, and two timestamps of the same moment are equal. In plain JavaScript `toDecimal("10.0") === toDecimal("10.00")`
is false, because two decimals are two objects: compare them with `eq`, or with `compare`.
- **`MNode.parseText` returns null** for text that does not parse, where Java throws.

These Java statics are not available:

| Java | Use |
|---|---|
| `StringUtilities.calculateCrc16` | No equivalent |
| `ObjectUtilities.objectToMap` | A plain object is already a map; an entity value has `getMap()` |
| `ObjectUtilities.getStreamText` | `getText(charset)` of a [stream](#uploaded-files-and-streams), `ec.resource.getLocationText` |
| `CollectionUtilities.flattenNestedMapWithKeys` | `flattenNestedMap`, which does not prefix the keys |
| `CollectionUtilities.stdDevMaxFromMapField` | Compute it in the script |
| The `WebUtilities` HMAC and redaction helpers | No equivalent |
