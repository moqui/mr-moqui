# Custom Fields

Named values in one column of a record, for fields an application's users define: the `json` field type, how a find reads
one key of it, how an update changes only the keys given, and the indexes. An entity with `custom-fields="true"` has such
a field, `customFields`, audited and indexed, and [definitions](#definitions) that say what its keys are and who sees them.

```xml
<entity entity-name="OrderHeader" package="mantle.order" custom-fields="true">
```

```js
order.set("customFields", {severity: "high", "weight:number-decimal": "2.50", colour: null}).update()
const heavy = ec.entity.find("mantle.order.OrderHeader").condition("customFields.severity", "high")
    .condition("customFields.weight:number-decimal", "greater", 2).orderBy("-customFields.weight:number-decimal").list()
```

The entity layer checks the names and the kinds of values of every write. Against the definitions, a script's own finds
and writes are not checked: what they show and store is theirs to decide. The paths that take any entity's fields from a
request or show them all are limited to what the user may see and change ([Who sees a field](#who-sees-a-field)).

## The field

A `type="json"` field holds a flat map: no map inside it, and no list but one of texts. Its value in JavaScript is a map,
or null when it has no values.

| Database | Column |
|---|---|
| Postgres | `JSONB` |
| MySQL, MariaDB | `JSON` |
| SQLite | `TEXT` |
| The others | A long text, stored and read only: a find of a key and a merge are an error |

A key is a lower-case letter, then letters and digits, at most 60 characters. Anything else is refused before a statement
is made: a key is in the text of the SQL, and every value is bound.

| Value | Stored as |
|---|---|
| Text, an id | A string. An empty one is no value |
| A whole number | A number, within 2^53 |
| A decimal | A string in one form: `2.5`, not `2.50` |
| A date | `2026-12-31` |
| A date and time | In UTC, always as `2026-12-31T14:30:00.000Z`, so it sorts as text |
| True, false | `Y`, `N` |
| Several values | A list of strings, without empty ones |

A key with no value is not stored, so an absent key is null. A whole number past 2^53 that is given as a number, and a
decimal of more digits than are kept (28 of a fraction, about 28 in all), are refused, never rounded. (The body of a REST
request is read before the field gets it, a number in it to 28 digits: send a longer one as text, with its type.)

A json field cannot be a primary key, encrypted, not-null or localized, and has no default.

## Reading one key

A find names a key `customFields.severity`, or with the type it compares as `customFields.weight:number-decimal`. That
name is the same in a condition (JavaScript, a map of conditions, `econdition`), an `order-by`, a `select-field` and a
`searchFormMap` or `search-form-inputs` parameter (`customFields.weight:number-decimal_from`, `customFields.severity_op`).

| Type | Compares |
|---|---|
| None, or a text or id type | As text |
| `number-integer`, `number-decimal`, `number-rate`, `number-float`, `currency-amount`, `currency-precise` | As a number. A stored value that is not one is null |
| `date`, `date-time` | As a date or a moment |

A given value that is not of the type is an error. A name of the field that is not a key (`customFields.a-b`) is an error
as a condition of its own; in a map of conditions, an order and a selection it is left out, as any name that is not a field
is. The field itself is a map, which no condition compares: a value for it is an error in a condition and in a map of
conditions alike, for a read and a change, other than null, which asks whether the row has no values. Compare its keys,
`{"customFields.severity": "low"}`. Nor is it an order, which would tell of the values of every key: an `order-by` of the
field is an error. A find by the context's names, or by a search form's input, leaves the field out, as the context has
whatever a service or a form put there, and so does the input's `orderByField`.

A bulk change (`deleteAll`, `updateAll`, `purge`, `entity-delete-by-condition`) is refused, before it reads a row, when
a map given as its condition names a field or key the entity does not have, or when the context or the input had a value
for the field itself: it would take more rows than was asked ([JS-Core-API](../dev/JS-Core-API.md#entityfind)).

The rules of the comparisons:

- **Null.** A row without the key is in no comparison and in no negation of one, as a null column is: `not-equals` finds
  only rows that have another value. `is-null` finds the row, and so does a search form's `_not`: Not of a value finds the
  rows that have none too.
- **Several values.** `equals` finds a list that has the value, and `in` a list that has any of them; `not-equals` and
  `not-in` leave those out. A `like`, a range and an order read the list's JSON text.
- **Long texts.** Every comparison is of the whole text. An order is too, but on MySQL and MariaDB: there texts with the
  same first 255 characters come in any order.
- **An order by a text key** goes on past the 255 characters its index has, so a find of the first 20 rows also reads and
  sorts every row that has the last of their values: on a large table, all of one colour. Name a short type for a key of
  a few values or an id, which is ordered by the index alone: `customFields.color:id`. Types that need no such second part
  are the numbers, the dates, `id`, `id-long` and `text-indicator`.
- **Dates.** As for a date field: digits alone are epoch milliseconds, so `2026` under `date` is a moment in 1970, and a
  moment under `date` is its day in UTC. Dates before the year 0 do not sort right on Postgres.
- **Ignoring case**, a text with `ß`, which is two letters in upper case, is found inside a list and in a cached find, and
  not by the database as a value alone.
- **A text of 29 to 40 digits** under a number type is a number to Postgres, and null in a cached list and in JavaScript,
  which keep about 28.
- **Text on MySQL and MariaDB.** A text that ends with spaces equals the one without them.
- **Numbers on SQLite** are compared as doubles, about 15 digits.
- **Order.** Text sorts by the database's collation, and rows without a value come where the database puts nulls, as for
  any field.

A selected key is in the row by its name without the type: `row.get("customFields.weight")`, as the type's value.

A view entity's alias can be one key, with a type of its own or the name's:

```xml
<alias name="severity" entity-alias="OH" field="customFields.severity"/>
<alias name="weightTotal" entity-alias="OI" field="customFields.weight:number-decimal" function="sum"/>
```

A data document takes a key as the last part of a field path, `customFields.severity` or
`parts:customFields.weight:number-decimal`, named in the document by the key when the field has no `fieldNameAlias`. A
change of any key of the field feeds the document.

## Writing

**Name the type of a key that is compared as a number or a date**, as a find names it: `{"weight:number-decimal": "2.50",
"seen:date-time": ec.user.nowTimestamp}`. The value is checked against the type and stored in its one form, any spelling of
a number, and a date or a date and time as its text, a date object or a script's epoch milliseconds. One that does not fit
is an error that names the key and the type. The row and the audit log have the plain key, `weight`; a map with both `weight`
and `weight:number-decimal` is an error. The services that write by a field's definition always name the type.

| Type | Takes | Stores |
|---|---|---|
| `number-integer` | A whole number within 2^53, or its text | A number |
| The other number types | A number, or its text | A decimal's string |
| `date`, `date-time` | A date or a date and time, its text, or epoch milliseconds | Its text |
| `text-indicator` | True, false, `Y`, `N` | `Y`, `N` |
| The text and id types | Any one value, or a list of them | A string, or a list of strings |

A key without a type is stored as the kind of value given: a text as it is, so a decimal given as `"2.50"` stays that, and
a script's date-time, which is the text of its epoch milliseconds, stays those digits. An equality as a number or a date
does not find such a value on every database.

- **Create** stores the map without its null keys, or null when none is left.
- **Update** changes the keys in the map given and leaves the others; a key given as null goes. The database merges it in
  the update statement, so two transactions that change different keys of a record keep both. That is so for
  `value.update()`, `updateAll`, `store` and `createOrUpdate`, entity-auto services and a data load.
- There is no way to replace the whole map. The field set to null or to an empty map changes nothing, and the value goes on
  holding what it held.
- A value whose primary key was changed since it was read writes all the keys it holds to the row it now names. Its own
  key set again, as the fields of a form or a service's parameters have it, is no change.
- After `set` and after the update, the value holds the merged map: of a value that was read with the field, the record's.
  One that was made, or read without the field, does not know the record's other keys and holds only those given; a null
  given for a key it does not hold still removes it. Until the write, a removed key is in the map as null; a value in Rust
  keeps it there after its update too, until it is read again (`refresh`) or the field is set. A change made inside the
  map (`order.customFields.severity = "low"`) is not a change of the value: set the field.

An `optimistic-lock` entity checks its `lastUpdatedStamp` as for any update. An update that gives the field reads the
stored row first, for the audit log and to leave out what does not change. One that does not give it reads nothing more.
A delete of an entity with an audited json field reads the row.

**Audit log.** With `enable-audit-log`, as `customFields` has, each changed key is a row of `EntityAuditLog` with the
`changedFieldName` `customFields.severity` and the old and new value (a list as its JSON text). A create and a delete have
a row for each key. The rows a transaction wrote, of whatever records, share a `changedInTransactionId`, which counts the
server's transactions: a service that shows history to a user gives a number for each group, not the id.

## Indexes

Finds need none of these; they make them fast on a large table.

- **`method="gin"`** on an entity's `index`, with the json field as its one field: every key and value, on Postgres. It
  serves an equality and `in` on any key. It is partial (`IS NOT NULL`), so rows with no values are not in it. Other
  databases have no index over a whole document, and none is made there. `custom-fields="true"` adds it, named `CF_` and
  the table's name.
- **One key's index**, made and dropped while the server runs. It serves the key's ranges and order, and off Postgres its
  equality:

  ```js
  ec.entity.addJsonKeyIndex("mantle.order.OrderHeader", "customFields.weight:number-decimal")
  ec.entity.dropJsonKeyIndex("mantle.order.OrderHeader", "customFields.weight:number-decimal")
  ```

  Both answer true when the index is there, or gone. Two servers that change one index at once take turns, and both answer
  true. When the database cannot make one, the server logs it with the field's name and answers false, and finds go on
  without it. Text and date keys have one index, number keys another. They check no permission; the service that calls them
  does.

  **No transaction may be open**, the caller's or one suspended around it: the change waits for every transaction that has
  used the table, on Postgres for any of the database that holds a snapshot, so it would wait for its own caller. Both
  refuse with an error that says so. Give the service `transaction="ignore"`, which begins none, and have it run once the
  transaction that asks for it is over:

  ```xml
  <service verb="index" noun="OrderField" transaction="ignore">
      <in-parameters><parameter name="fieldName" required="true"/></in-parameters>
      <actions><script>
          if (!ec.entity.addJsonKeyIndex("mantle.order.OrderHeader", fieldName)) ec.logger.warn("No index on " + fieldName)
      </script></actions>
  </service>
  ```

  ```js
  // in the service that saves the field's definition
  ec.service.special().name("my.FieldServices.index#OrderField")
      .parameters({fieldName: "customFields.weight:number-decimal"}).registerOnCommit()
  ```

  Called from a service with a transaction, a `transaction="ignore"` service runs inside that transaction, and
  `requireNewTransaction(true)` only suspends it: neither will do.

  A change waits a minute at most in all, for another server's turn and for the transactions that have used the table;
  then it logs and answers false. The time the database takes to build the index on a large table is not in the minute,
  and on Postgres a build that has begun waits for the transactions it then finds, each no longer than what was left of
  the minute. Finds and writes of the table go on meanwhile there. On MySQL and MariaDB every statement on a table waits
  behind one that waits for its lock, so the change asks for the lock for two seconds at a time with a second between, and
  another session's statement is held up no longer than that.

  A build that fails is taken back. On Postgres what is left of it can stay when that has to wait too, an invalid index:
  every write keeps it up and no find reads it. The next `addJsonKeyIndex` of the key makes it again, and the next start
  drops it (add it again then); both log it.

| Database | One key's index |
|---|---|
| Postgres | An index on the key's expression, made `CONCURRENTLY` |
| MySQL, MariaDB | A generated column that is not stored and its index, made while the table is read and written, but for a moment's lock at its start and end |
| SQLite | An index on the expression |

A text's index has its first 255 characters; where those are the same, the find reads the rows for the rest. The schema
check knows these indexes and columns and does not report them. MySQL and MariaDB 11.8 use the index for a find of the
key; MariaDB 11.4 does not, so there it only costs.

## The `customFields` field

`custom-fields="true"` is for an `entity` or an `extend-entity`. Whatever takes an entity's fields without naming them
leaves `customFields` out, so that it is read and written only where someone decided how:

- a view's `alias-all` (add `<alias name="customFields" entity-alias="OH"/>`);
- a service's `auto-parameters` (declare `<parameter name="customFields" type="Map"/>`, and check it);
- a form's `auto-fields-entity` and `auto-fields-service`, which leave out every json field.

An entity-auto service, the entity REST calls, a data file and an export take it, as they take every field. In a data
file it is JSON: the text of an XML attribute or a CSV cell, an object in a JSON file. A load merges it as any update, and
so does the import of a [data snapshot](../tools/Database.md#export-and-snapshots), which names a record whose values it
refuses and goes on.

A row with no custom field spends no room on it: a null column is a bit, and the row is not in the index.

## Definitions

A row of `moqui.entity.CustomField` defines one key of one entity:

| Field | What it says |
|---|---|
| `entityName`, `fieldKey` | The entity's full name and the key. The pair is unique, a field that ended included, so old values never come back with a new meaning |
| `label`, `help`, `sequenceNum` | What a form shows, and the order: by number, those without one last |
| `fieldTypeEnumId` | The type, below |
| `isRequired`, `defaultValue`, `minValue`, `maxValue`, `maxLength` | What a value must be |
| `showInList`, `isFilter`, `isIndexed` | A column of the entity's lists, in their find options, an index of its own |
| `typeFieldName` | The entity's field that the values of `CustomFieldRecordType` are of |
| `limitToGroups` | `Y` limits the field to the groups of `CustomFieldUserGroup`. General administrators always see it |
| `isAdminLimit` | `N` when an app's manager set that limit. With `Y`, or none, as from a data file, it is a general administrator's, which [no other changes](#who-defines-a-field) |
| `thruDate` | When the field ended: forms, lists and the input of a search form leave it out, and the values stay |

| Entity | Its rows |
|---|---|
| `CustomFieldOption` | The values of a list, each with its label. One that ended still has its label on a record that holds it |
| `CustomFieldScreen` | The screens the field is on, as paths under the apps root. With none it is on every screen that shows the entity's custom fields. This is about where a field is shown, and keeps nothing secret |
| `CustomFieldRecordType` | The types of record the field is for. With none, all |
| `CustomFieldUserGroup` | With `limitToGroups` `Y`, the groups that see the field, and `mayChange` `Y` for those that change it |

| Type (`fieldTypeEnumId`) | Compares and is stored as |
|---|---|
| `CftText`, `CftLongText`, `CftLink` | `text-medium`, `text-very-long`, `text-long` |
| `CftInteger`, `CftDecimal` | `number-integer`, `number-decimal` |
| `CftDate`, `CftDateTime` | `date`, `date-time` |
| `CftYesNo` | `text-indicator` |
| `CftChoice`, `CftChoices`, `CftUser`, `CftParty` | `id`; `CftChoices` is a list of option values |

The definitions are read once and kept until one changes, on every server of a cluster. The generic tools, the entity REST
calls and a mapping of an ETL import cannot write them: a service or a data file does.

### Who sees a field

Whoever reads a record sees its custom fields and changes them, but for a field with `limitToGroups` `Y`: its groups see
it, and only the groups with `mayChange` `Y` change it. General administrators always see it: the holders of
`CUSTOM_FIELD_ADMIN`, who change its values only as members of a group that may. With `Y` and no group nobody else sees it,
so a lost row never opens a field. A job that runs as no user sees no limited field.

A key with no definition is seen by the holders of `CUSTOM_FIELD_ADMIN` alone, and changed by nobody. The first time one is
left out, the server logs a warning with the entity and the key: values loaded before their definition show again once there
is one. A definition whose key is none (a data file may have one) is left out with an error in the log, and so is its field.

An entity sync carries the values with their records and not the definitions, which only `CustomFieldServices` and data files
write, so load them on the partner by a data file, and again after a change of them: `moqui.entity.CustomField` and its
`CustomFieldOption`, `CustomFieldScreen`, `CustomFieldRecordType` and `CustomFieldUserGroup` rows, with the user groups these
name. Until then only the holders of `CUSTOM_FIELD_ADMIN` see the values there.

An API key and an agent act for a user, and see and change what that user does. What `CUSTOM_FIELD_ADMIN` shows is the
exception. A run from which it is withheld sees a limited field only by the user's groups, and so does a credential made for
one purpose, with the work its request starts: an app password, an access token, a key for one service, an MCP client's
token. A sign-in, a device's key and an SSH key see what the administrator does. Rust code that calls a service with
parameters another chose, as an agent's tool does, says so with `CallOptions::on_behalf`: an entity-auto write then takes
only the custom fields the user may change, as one that a request makes itself.

#### The ways out

No one place sees every value that leaves the server, so each way out keeps the limit itself, and has a line here with the
test that a value limited to others does not get out by it, nor a write of one in. All use one record and one value,
`limited_record` of `moqui_entity::testing::json_fields`, and its `VIEWERS`: a user outside the field's group, a member of
it, and a general administrator, who gets the value where the member does and writes it no more than the first. What a line
leaves out for everyone it leaves out for them too. **A new way for records to leave or enter is a new line**:
`every_way_out_in_the_guide_has_its_test` reads this table.

<!-- ways out -->
| Way | What it does with a field the user does not see | Test in `crates/` |
|---|---|---|
| A form or a list with `auto-fields-custom`, `custom-fields` | Has no such field | `moqui-core/src/screen/tests/custom_fields.rs::a_records_form_has_the_custom_fields_of_its_user`, `moqui-core/src/screen/tests/custom_fields.rs::a_list_has_the_custom_fields_as_columns_find_options_and_choices`, `moqui-core/src/screen/tests/custom_fields.rs::the_widget_shows_a_records_fields_and_a_dialog_that_changes_them` |
| Entity REST, an entity resource of Service REST, a record in the Tools app | Leaves it out; refuses a write of it as of a name that is no field | `moqui-core/src/service/rest_tests.rs::entity_resources_answer_encrypted_fields_as_set_and_read_a_page_at_most` |
| An entity-auto service that a request calls or queues, that a generic tool calls (`generic()`), that a `ServiceJob` names | Refuses a write of it, in a nested record too, and a delete that picks its records by it | `moqui-core/src/service/call_tests.rs::a_write_from_outside_takes_the_custom_fields_the_user_may_change` |
| The answer of a service by REST | Has no `customFields` map in any record, for everyone; leaves it out where a find selected it by its key or a view has an alias of it | `moqui-core/src/service/rest_tests.rs::service_results_lose_user_account_secrets_and_nulls` |
| `sendJsonResponse` | As the answer of a service by REST | `moqui-core/src/screen/tests.rs::script_send_json_response_writes_the_web_slot` |
| The data of a static screen | Has no `customFields` map in any record, for everyone | `moqui-core/src/screen/tests/statics.rs::actions_answers_the_package_without_the_lists_and_with_plain_values` |
| The input of a search form | Takes no condition or order on it, nor an order on `customFields`; refuses a bulk change that names it | `moqui-entity/src/entity/custom_fields_tests.rs::a_search_takes_no_condition_or_order_on_a_limited_field` |
| The data grid | Leaves it out; refuses a sort, a filter and a change of it | `moqui-tools/src/grid_tests.rs::a_row_has_the_custom_fields_the_user_sees` |
| An export to a file | Leaves it out | `moqui-entity/src/entity/data_writer_tests.rs::an_export_has_the_custom_fields_the_user_sees` |
| The source, the lookups and the target of an ETL mapping | Leaves it out of a row; refuses a lookup by it or of it, or of `customFields`, and a write of it | `moqui-tools/src/etl/service_tests.rs::a_mapping_reads_and_writes_the_custom_fields_the_user_may` |
| A data document, its feeds and search index, a report's dataset | Leaves a limited field out for everyone, with a warning in the log; the dataset is refused, as every reader of the report would see it | `moqui-entity/src/entity/custom_fields_tests.rs::a_document_leaves_a_limited_field_out` |
| A report's lookup | Is not resolved | `moqui-report/src/lookup_tests.rs::a_lookup_refuses_secret_fields_other_keys_and_restricted_entities` |
| The audit log | Leaves the changes of it out of a search, a list with `customFieldAuditCondition` and a lookup, their values out of a single row, and the old and new values out of a data document, unless its relationship names a field that is no custom one, as an order's `statusLogs` does | `moqui-entity/src/entity/custom_fields_tests.rs::the_audit_log_shows_no_change_of_a_limited_field` |
| An agent's `data` on an entity | Leaves it out; refuses a filter and an order on it, or on `customFields` | `moqui-llm/src/tools/core_tests.rs::data_reads_basic_entities_directly_and_refuses_the_rest` |
| A service an agent calls, its approval card and what is kept of it | The result is as the answer of a service by REST; the card and its snapshot not this field; a write of it is refused before it is asked for, and when it runs | `moqui-llm/src/tools/lazy_tests.rs::a_tool_keeps_the_custom_fields_the_user_does_not_see` |
| The preview of an agent's change, the steps of its plan | Say that it changes and neither value | `moqui-llm/src/approval/preview.rs::a_previewed_custom_field_limited_to_others_is_shown_without_its_values` |
| The read of a sim run of steps (`run#Steps`), whose result a script gets | Leaves it out of the record's `customFields` | `moqui-llm/src/approval/steps_tests.rs::a_read_result_keeps_plain_values_only` |
| Any of these by an app password, an access token or a key for one service | Shows a general administrator what a user outside the field's groups sees, and a member what they see | `moqui-core/src/service/rest_tests.rs::entity_resources_answer_encrypted_fields_as_set_and_read_a_page_at_most`, `moqui-core/src/screen/tests/custom_fields.rs::a_list_has_the_custom_fields_as_columns_find_options_and_choices` |
| Update with AI | Takes no custom field, for everyone | `moqui-llm/src/members_tests.rs::an_ai_field_proposal_becomes_an_approval_and_never_a_silent_write` |
<!-- end of the ways out -->

The framework spec `SecretAnswers` has a field that a find selected by its key, or a view has an alias of, in a JSON answer.

A saved find that is shared with a group, or that a schedule sends, may be another user's, by a field that its reader does not see. Its names, values and order are in the context of the
page before the actions run. The rows are found without them, but the screen's links and forms have `orderByField`, and whatever the
screen itself keeps of its find. So a list's actions first take out of the context each `customFields.` name, and each part of
`orderByField`, that is of no field in `ec.entity.getCustomFields(entityName)`.

Where a map is left out whole, the records are plain maps that no longer say their entity, so there is nothing to limit by.
A service that means to answer the values gives the list of `get#CustomFieldValues`. Only a map is left out: a list or a
text under that name, as another system's JSON may have, stays.

Not limited, as whoever has them may read all of the database or decided what is read:

- a script's own finds and writes, and a service's calls of entity-auto services;
- a data file, a full backup, an entity sync and the copies between a cluster's servers;
- the SQL screen, the server's shell, and System › Audit's raw log, for the instance administrator;
- a trace of a request in the Dev AIDE, which has each `customFields` an entity call read or wrote, and the address with the
  values a user searched for.

### Who defines a field

`org.moqui.impl.CustomFieldServices` makes and changes definitions, as System › Settings › Custom fields does:

| Service | |
|---|---|
| `find#CustomField` | The fields the user may see the definition of, each with `mayEdit`, and the records, screens and groups a field may have |
| `store#CustomField` | Makes a field, or changes one. What is wrong is an error of its field |
| `end#CustomField` | Ends a field, or brings one back with `restore`. Nothing is deleted |

- **`CUSTOM_FIELD_ADMIN`** (granted to `ADMIN`), a general administrator, defines any field, and is needed for one that is on
  every screen. They [see the values of every field](#who-sees-a-field), and change the groups of a limited one only when
  they see it: not by a credential made for one purpose, unless they are in one of its groups.
- **A manager of an app's screens** defines the fields that are on those screens alone, and may limit one to groups the app
  offers. They see its values only as a member of one. The limit that a general administrator or a data file set
  (`isAdminLimit` is not `N`) stays, and so does one to a group the app does not offer: the manager changes the rest of such
  a field. A field that is also on another app's screen is in the list of both, and only a general administrator changes it.
  A key that records already have with no definition is a general administrator's to define, as nobody else sees such values.
  A manager who ends a field is told that records keep a value and not how many, as the count is over every organization.

  An app says which its screens are with a provider in its root screen, whose service implements `get#ManagedScreens`: it
  checks that the user manages the app's settings, and answers the screens they may open, the groups a field may be limited
  to, in `screenLabels` the names of its other screens, and in `recordLabels` what the app calls a record
  (`{'mantle.work.effort.WorkEffort': 'Task'}`; without it, the name of the entity). A path that is of no screen is left out with an error in the log.

  ```xml
  <shell-providers><custom-field-screens name="shop.fields" service="shop.SettingServices.get#ManagedScreens"/></shell-providers>
  ```

  A holder of `CUSTOM_FIELD_ADMIN` chooses from what the providers answer them, so a provider answers them its screens too.
  A save asks again, for the screens the field has and the ones it is given: an app cannot take over another app's field.
  The app shows the screen among its own settings
  ([Mounting the administration screens](../../runtime/components/base/tools/README.md#mounting-the-administration-screens)).

What stays as it is made: the entity and the key always, the type once a record has the key. An option left out of the list
goes when no record has it and ends when one does. A label, a help text, an option and a default may not have `${` in them, as
they are attributes of a form. A field that a data document has cannot be limited to groups.

An index of a field (`isIndexed`) is made on commit, dropped when the field ends or is no longer indexed, and made again when
it comes back. One the database does not make is logged, and finds work without it.

### The values of a record

Two `internal` services read and store a record's values by the definitions. **Neither checks the record: the service that
calls them has**, so [only a service may call them](../logic/Services.md#a-service-that-only-services-call). `CALLERS`
in the spec `CustomFields` of tools lists each that does, with its check: a new one is a line there.

The transition passes on all that the form posted, as a service gets only the parameters it declares:

```xml
<transition name="updateTask" method="post">
    <service-call name="shop.TaskServices.update#Task" in-map="{workEffortId, values: ec.web.parameters}"/>
    <default-response url="."/>
</transition>
```

```xml
<service verb="update" noun="Task">
    <in-parameters>
        <parameter name="workEffortId" required="true"/>
        <parameter name="values" type="Map"/>
    </in-parameters>
    <actions>
        <!-- first the check that the user may change this task, then the task's own fields -->
        <service-call name="org.moqui.impl.CustomFieldServices.store#CustomFieldValues"
                in-map="{entityName: 'mantle.work.effort.WorkEffort', primaryKey: {workEffortId}, values}"/>
    </actions>
</service>
```

- **`store#CustomFieldValues`** takes from `values` what a form posts (`customFields.weight`, or with its type,
  `customFields.weight:number-decimal`) and a map `customFields`, and leaves any other name alone. A service that checks a value
  of its own accord first, such as whether the user sees the party a field names, reads `values` by key with
  `ec.resource.script("component://framework/service/org/moqui/impl/CustomFields.js").givenValues(values)`, so that no
  spelling goes past its check. It stores the values that are given and answers the `changedNames`. An empty value removes the
  key. When one is refused, each has its error, on its field, and nothing is stored. A field the user may not change has the
  error of one that is not there. No `values` at all is an error of the caller. Of a date, eight digits alone are a day
  (`20261231`) and fewer are refused.
- **What was left alone.** A form posts what each field started from (`customFieldsRead`). A field that the form gives back
  as it was given is untouched: both are read as the field's type, so `"2.50"` is 2.5, a moment is one without the seconds a
  form does not show, one in the hour a clock change repeats is itself, and one stored with no offset, as an import may do,
  is in UTC. Nothing of it is written, checked or refused, so it keeps a value that is none of its type, and neither a rule
  made stricter since nor a limit to other groups blocks the form. A value from a caller with no form is what it says, to the
  millisecond.
- **Two people at once.** So a field its user left alone keeps what someone else gave it meanwhile, and one that both changed
  is refused with who changed it to what. This holds for any entity, with `optimistic-lock` or not. A caller without a form
  passes the `lastUpdatedStamp` it read instead, which refuses the whole save when the record has another now. **Compare the
  stamp once**: a service that stores the record's own fields first compares it before that, and leaves it out here, as its
  own write has changed it.
- **A new record.** Say `isCreate`: everything the form shows is then stored, what a copy or a form filled beforehand started
  from too, by the rules a value has today. A required field of the screen that the user may change must be given; a field that
  is not given gets its default, one the user does not see too, without telling, unless the record has a value already. For an
  existing record a required field may be left out, as one made required later has no value yet, but not emptied.
- **Of another record type.** A form posts the fields it hides when the user chooses another type. So a value that comes with
  the record's type (the field's `typeFieldName`) is left out when the field is not for that type: it is neither asked for
  nor stored. Any other value of a field that is not for the record's type is refused, as when someone else changed the type
  while the form was open.
- The screen is the one the form was on (`customFieldsScreen`, which a form posts); `screenPath` says another. What the
  browser posts can be changed: a request made by hand can name another screen, and is then neither asked for the required
  fields of this one nor given their defaults. Where a field must be given whoever calls, the service passes its `screenPath`.
- Call it after the record's own fields are stored: the record's type says which fields it has.
- **More to ask before it writes.** With `checkOnly` it stores nothing: the errors are those of a store, and `changedValues` is what
  it would store, by key, for a service whose own rules judge the change with the record's other fields. `recordValues` are fields
  that the caller is about to write, such as the record's type.
- **Without a form.** With `skipRequired` no field is asked for, as when an import or an email makes the record; with `isCreate` it
  still gets the defaults.
- **`get#CustomFieldValues`** answers `fieldList`: `name`, `key`, `label`, `help`, `type`, `required`, `mayChange`, `value`,
  `text` (the value as shown) and `options`, of the fields the user sees. Give this in a service's answer, as an answer that
  has a `customFields` map loses it ([Who sees a field](#who-sees-a-field)). Without a `primaryKey` it answers a new record's.

A script reads the definitions with [`ec.entity.getCustomFields`](../dev/JS-Core-API.md#entity-definitions-and-admin-calls),
and an audit list leaves the changes of limited fields out with `ec.entity.customFieldAuditCondition`.

In Rust, `moqui_entity::entity::custom_fields` answers who sees and changes a field: `custom_field_access(facade, entity)`
for a record's `customFields`, and `sensitive::generic_access` for any field, a view's aliases among them.

### On screens

`auto-fields-custom` in a form adds the fields defined for an entity that the user sees and that are on this screen, each
named `customFields.<key>`. A field that ended is left out, and one the form has itself stays as it is; what that one started
from is posted with the others.

```xml
<form-single name="EditTask" transition="updateTask" map="task">
    <field name="workEffortId"><default-field><hidden/></default-field></field>
    <field name="workEffortTypeEnumId"><default-field title="Type"><drop-down>...</drop-down></default-field></field>
    <auto-fields-custom entity-name="mantle.work.effort.WorkEffort" options-transition="customFieldOptions"/>
    <field name="submitButton"><default-field title="Save"><submit/></default-field></field>
</form-single>
```

| Attribute | |
|---|---|
| `field-type` | `edit` (the default): an input for each field the user may change, text for the others. `display`: text only. A list always shows text, and has no find options with `display` |
| `screen-path` | The screen the fields are chosen for, a path below the apps root (`Projects/WorkItems/WorkItemDetail`), when it is not the one rendered: a dialog's, or a tab's. It is expanded, so a screen that several apps show takes it from its context |
| `options-transition` | Answers the options of a user or party field as [dynamic-options](../dev/Practices-App-Dev.md) takes them, given `term`, `customFieldId` and `type` (`CftUser`, `CftParty`), and checks what the user may search. Without it the field takes an ID |
| `after` | The form's field the new ones follow; the one before the element when left out. In a `field-layout` they go below that field's line, or where `fields-not-referenced` is |
| `per-row` | How many of them share a line of the `field-layout`, 1 by default and up to 4 |
| `condition` | An expression: with a false one the render has none of them |
| `required-fields`, `read-only-fields` | In a `form-single`, for one render: the fields that get a mark as required beside those defined so, and those shown as text to one who may change them. Comma lists of keys or names, expanded, as the rules of a status flow give them. The browser holds nobody up for the mark: the save's service says what is missing |
| `type-field` | In a `form-single`, the input that holds the record's type when it is not named as the entity's field (`type` for `purposeEnumId`): it shows and hides the fields for some types of record |

- **In a `form-single`** the values are those of `customFields` in the form's `map`, so name the record there. A map that
  does not have the entity's primary key is a new record, which shows the defaults and asks for what is required: an empty or
  null one, one with what the screen knows beforehand, or a copy, `Object.assign({}, task.getMap(), {workEffortId: null})`.
  **The map of a record that is there must have its key.** A form without it would post what it shows as new, over what
  someone else changed meanwhile, so saving it is refused with a fault of the form, and the log names the entity; so is a new
  record whose service leaves out `isCreate`. A copy whose form shows a custom field as a `<display/>` of its own gives that
  `also-hidden="false"`: it posts the value else, which is refused for a user who may not change the field. Opening a record
  that has no value gives it none, and does not ask for it. A field for some types of record shows and is required by the
  form's own type field when that is an input, else by the record's type. The form also posts what its fields started from
  and the screen they were chosen for, in two hidden fields, so the transition passes all of `ec.web.parameters` on to its
  service, as [above](#the-values-of-a-record), and one of a shared screen need not know where it is shown.
- **In a `form-list`** the fields marked `showInList` are columns and those marked `isFilter` are find options; the user can
  choose any of them as a column. The list's `entity-find` selects them with their types, so numbers and dates sort and
  compare as such. Rows from a service show them when each has its `customFields` map, and the service filters and sorts with
  `searchFormMap`.

Where a record's own form is a place of its own, or there is none, `custom-fields` shows the values, two on a line, with an
Edit button that opens the form for them:

```xml
<custom-fields id="TaskCustom" entity-name="mantle.work.effort.WorkEffort" record="task"
        transition="storeCustomFields" read-only="${!canUpdate}"/>
```

It stands for a section with those two forms, so every render mode draws it, and it takes `screen-path` and
`options-transition` as `auto-fields-custom` does. It is nothing when the record is null or has no field to show, and has no
Edit button without a `transition`, when it is `read-only`, or for a user who may change none of the fields. The form posts
the record's key, its `lastUpdatedStamp`, the fields and what they started from; the transition's service checks the record,
whatever the widget shows.

A label, a help text and an option are shown as written: nothing in them is run. The fields are added for each render, as
who sees them is the user's; a form that gets none is the one its screen has, and costs what it did. In the qvt mode such a
screen is not one with a static template.

### Limits

- **Choices that are no option.** In the html mode a form shows only the options of a field of several choices. A stored
  value that is none of them, which only an import can bring, is lost when the form is saved. The other modes keep it.
- **Documents of the audit log.** A field that is in a data document cannot be limited to groups. A document of the audit
  log's own (`moqui.entity.EntityAuditLog`) does not name the field, so it does not stop the limit, and what its index took
  in before the limit stays there until the document is indexed again. No document of the framework's is one.

## Tests

`moqui_entity::testing::json_fields` holds the checks every database runs: the browser's SQLite in `cargo test -p
moqui-browser --lib json_fields`, and Postgres, with the plans that use the indexes, in `cargo test -p moqui-host --test it
json_fields`. For MySQL or MariaDB, name a server and an empty database:

```
MOQUI_TEST_MYSQL=user:pass@127.0.0.1:3306/scratch MOQUI_TEST_MYSQL_DIALECT=mysql8 \
    cargo test -p moqui-host --test it json_fields_on_mysql -- --ignored
```

`MOQUI_TEST_MYSQL_DIALECT` is `mysql` for MariaDB and MySQL 5.7. The test drops and makes its tables in that database.
