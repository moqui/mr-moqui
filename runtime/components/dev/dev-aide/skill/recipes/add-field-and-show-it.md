---
name: add-field-and-show-it
title: Add a field to this form
description: Use when the user wants a new field on a record and on its screens: extend the entity and the form from the site.
kind: procedure
screens: [/apps]
requires: [site-customizing, moqui-dev]
agents: [dev, dev-implement]
surfaces: [drawer]
aliases: [add field, new field, custom field, show field]
risk: confirm
---
Adds a field to an entity and shows it on a form, both as extensions in the site component. With a design it starts
from a data statement (the field) and an outline element (the form that shows it), and writes their links.

## Steps
1. `artifact` find the entity of the page's record (or the one the user names) and `describe` it: its fields, file and
   side. From a design, the statement's text and the outline field's label give the name, kind and label (`source`
   the `hemp/` files, or `artifact` trace the statement or element); else ask the name, the kind (text, number, date,
   yes/no, picklist) and the label when the user did not say.
2. `artifact` refs of the entity, kinds `form`: the forms that show it. On an app page, the page's screen's form first;
   from a design, the form the outline element's trace names. `artifact` trace the form before changing it: the designs
   and activities it was built for. `source` the form's element to find the field to place it after.
3. `propose_edit` one change set in the site component (`<site>`: the first of `siteComponents` in the `artifact`
   answers): an `extend-entity` with the `field` in its entity file
   (`component://<site>/entity/<Site>Entities.xml`), and a `screen-extend` at
   `component://<site>/screen-extend/<component>/screen/<path of the screen>` with the form by its name and the
   `field` with `after` and a `default-field title`. From a design, in the same change set: the statement's
   `<link type="implements" artifact="field:<entity>.<field>"/>` with its tag before the new field (`set-tag`), and the
   outline field's `<link type="maps" artifact="field:<entity>.<field>"/>` (usage, no tag).
4. Tell the user the save adds the column at once (the reload report lists the DDL), so the field holds data then.
