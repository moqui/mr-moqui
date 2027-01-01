# Moq your apps

To *moq* (it rhymes with "woke") is to make something by customizing or extending what is there. MR Moqui and its
applications are made for it: start with apps that work, change what does not fit, and keep the result as your own. The
applications are starting points and examples, and nobody has checked them against your business, your law or your risks
([Read this first](../../README.md#read-this-first)).

Your changes go in a component of your own, a directory beside the applications, and the applications' own files stay as
they came. An upgrade of an application is then a pull, and what is yours is in one repository.

## From the smallest change to the largest

Take the first one that does the job.

| Change | Where it goes |
| --- | --- |
| A setting | An application's own Settings screens, and its conf element in your component's `MoquiConf.xml` ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)) |
| A field to record and find by | Settings › Custom fields, with no code ([Custom-Fields](../data/Custom-Fields.md)) |
| Names, categories, statuses, who may do what | Data files in your component's `data/`: enumerations, status flows, user groups and their grants |
| Logo, colors, fonts | A theme: `./moq component-create my-theme --kind theme` |
| A field of an entity, a form field, a list column, a box on a screen | `extend-entity` and `screen-extend`, [below](#an-example) |
| Something more that happens when a service runs or a record changes | A rule on it: a SECA (`service/*.secas.xml`) or an EECA (`entity/*.eecas.xml`), whose actions call your service ([Practices-App-Dev](Practices-App-Dev.md)) |
| A service that works another way | A service of the same name, in a file at the same path under your component's `service/`. The component loaded later has the say, so list the other in `depends-on` |
| Screens, services or an app of your own | `./moq component-create my-app`, over Mantle's data model and services or your own ([Practices-App-Dev](Practices-App-Dev.md)) |
| Rust code | A native component ([Native-Components](Native-Components.md)) |
| A change nothing above can make | A fork of the application or of the framework. You merge every upgrade from then on; a pull request that adds the place to extend can save you that ([Contributions](Contributions.md)) |

## An example

Biziwork delivers with its own van, which is on each customer's street one day a week. Whoever takes an order needs to
see that day in the list of accounts. Nothing in IronStone BOSS knows about the van.

Make the component with Dev AIDE's [Create site component](../tools/Dev-AIDE.md), or:

```bash
./moq component-create biziwork --kind data --depends mr-boss
```

Two files make the change. The first adds the field to Mantle's `Party`, and its column is added to the table at the next
start. It is `entity/BiziworkEntities.xml`:

```xml
<entities xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-entity-definition.xsd">
    <extend-entity entity-name="Party" package="mantle.party">
        <field name="deliveryDay" type="text-short"><description>The weekday our van is on this account's street</description></field>
    </extend-entity>
</entities>
```

The second adds a column to the list. A file under `screen-extend/` changes the screen at the same path: this one,
`screen-extend/mr-boss/screen/Sales/Accounts/Accounts.xml`, changes BOSS's `screen/Sales/Accounts/Accounts.xml`.

```xml
<screen-extend xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-xml-screen.xsd">
    <actions-extend when="after">
        <entity-find entity-name="mantle.party.Party" list="parties">
            <econdition field-name="partyId" operator="in" from="accountList.map(account => account.partyId)"/>
            <select-field field-name="partyId,deliveryDay"/>
        </entity-find>
        <script>
            const days = new Map(Array.from(parties, party => [party.partyId, party.deliveryDay]))
            for (const account of accountList) account.deliveryDay = days.get(account.partyId)
        </script>
    </actions-extend>
    <form-list name="AccountList">
        <field name="deliveryDay">
            <conditional-field title="Delivery day" condition="deliveryDay">
                <status-chip text="${deliveryDay}" color="primary"/>
            </conditional-field>
            <default-field title="Delivery day"><display text="Ask"/></default-field>
        </field>
        <columns>
            <column><field-ref name="name"/><field-ref name="pseudoId"/></column>
            <column><field-ref name="deliveryDay"/></column>
            <column><field-ref name="roleTypeId"/></column>
            <column><field-ref name="ownerText"/></column>
            <column><field-ref name="managerText"/></column>
            <column><field-ref name="contactText"/></column>
            <column><field-ref name="openOrderCount"/></column>
        </columns>
    </form-list>
</screen-extend>
```

- `actions-extend` runs after the screen's own actions, so `accountList` is there. One find gets the day of every account
  on the page.
- The `form-list` is merged into the one of its name. The new field is added, and `columns`, when it is given, takes the
  place of the screen's: this one leaves out the Kind column.
- The list only shows the day. BOSS's own edit form posts to a service that keeps only the parameters it declares, so a
  field added to that form alone is not saved. To enter the day, add a small form and a transition of your own to the
  account's page (`screen-extend/mr-boss/screen/Sales/Accounts/ContactDetail.xml`). Have it call a service in your component
  that checks the access with `ironstone.commons.ContactServices.check#ContactAccess`, as BOSS's do, and then updates
  `partyId` and `deliveryDay` alone.

Then check it, restart (`./moq run`) or load it from System › Components, and open Sales › Accounts:

```bash
moqui check --extensions runtime/components/addon/biziwork
```

A `screen-extend` can also add transitions, and widgets before, after or inside any named element (`widgets-extend`).
The whole set is in the `screen-extend` element of `runtime/components/base/framework/xsd/mr-xml-screen.xsd`, and
[JS-Screen-Scripts](JS-Screen-Scripts.md) has what a screen's scripts see.

## Keeping it yours

- **Keep the component in a git repository of its own**, and list it in `myaddons.xml` so that `./moq` gets it with the
  rest.
- **After each upgrade** run `moqui check --extensions` on it: it reports an extension whose screen, form, entity or
  service is no longer there. A form or screen you replaced whole does not get what upstream adds to it, so read the
  incoming changes of those.
- **Test what you depend on.** A spec in your component's `test/` runs with `./moq test biziwork`
  ([JS-Testkit](JS-Testkit.md)). The project's tests cover the applications as they come, not as you changed them.
- **Review the security of what you add**: who may open a new screen or run a new service, and what it shows
  ([SECURITY.md](../../SECURITY.md)).
- **To hand it to others** as an app or a package, build and sign it under your own name
  ([Signed-Builds](../Signed-Builds.md)).
