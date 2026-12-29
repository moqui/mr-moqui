---
name: add-filter
title: Add a filter to this list
description: Use when the user wants to filter a list by another field: add it to the list's find form from the site.
kind: procedure
screens: [/apps]
requires: [site-customizing, moqui-dev]
agents: [dev, dev-implement]
surfaces: [drawer]
aliases: [filter, search field, find by]
risk: confirm
---
Before changing the page's screen, `artifact` trace it (`{action: "trace", id: "<screen id>"}`): the designs and
activities it and its extensions were built for, so the change keeps to them or says which one it departs from.

## Steps
1. `artifact` and `source`: the list and its find form; a list filters by a field when its find uses
   `search-form-inputs` (say why not otherwise).
2. `propose_edit` a `screen-extend` adding the field to the find form (`form-single` by its name), with `after`.
