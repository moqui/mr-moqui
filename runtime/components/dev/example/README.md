# example

Examples of Rust in an MR Moqui component, kept with the framework and added to over time, and the screen archetype
gallery of the IronStone BOSS style guide (`screen/Gallery.xml`, at `/qapps/gallery` once signed in). It is a dev
component: it loads when `instance@purpose` is `dev` (`./moq run` and `./moq test`), not on a production instance.

## Turning it off

- For one run: `./moq run -D example_disabled=true`. `component.xml` has `disabled="${example_disabled ?: 'false'}"`,
  so the property, as a `-D` option or an environment variable, decides.
- In a conf: a `component-list` that names components loads only those, so one that leaves `example` out turns it
  off; one that names it loads it even when its `component.xml` is disabled:

  ```xml
  <component-list><component name="example" location="components/dev/example"/></component-list>
  ```

The binaries with the dev tools (Maximal, the default, and Debug; Lite only with `--features devtools`) link this crate.
Its implementations are only used when the component loads. A binary without it (Lite, Enterprise) on the dev conf
loads the component and leaves its tool factory out with an error line, so the gallery works and the rust services and
tool do not.

## What is here

| File | Shows |
| --- | --- |
| `Cargo.toml` | A component crate on `moqui-core` and `moqui-lib`; here from the workspace, by path in `runtime/components/addon`. |
| `src/lib.rs` | `submit_component!`, which puts the crate's implementations in the linked catalogue under the component name. |
| `src/services.rs` | A `type="rust"` service function bound in the catalogue at `service_location!(echo)`, `example::services::echo`. |
| `src/example_tool.rs` | A `ToolFactory` with `pre_facade_init` (binding a closure service over its state), `init`, `get_instance`, `type_declaration` and `destroy`. Two `Tool`s show methods, a property, `getTool` parameters, and a method that returns another tool. |
| `MoquiConf.xml` | Selects the tool factory by the class the crate registers, `example::ExampleToolFactory`. |
| `service/example/ExampleServices.xml` | The two rust service definitions, and XML Actions that keep the tool in a field and call it. |
| `test/Example.spec.js` | Specs for each of these. |
| `screen/Gallery.xml`, `screen/Gallery/*.xml`, `*.qvue` | The screen archetype gallery of the IronStone BOSS style guide (`runtime/components/addon/mr-boss/plan/style-guide.md` §3, §4 and §10): one screen per archetype over framework data, mounted at `/qapps/gallery`; `Board`, `Calendar` and `QuickTask` show `.qvue` screens. `NavCards` (`/qapps/gallery/NavCards`) shows the `nav-card` element, and `Media` (`/qapps/gallery/Media`, not in the menu) `m-media-grid` and `m-media-viewer` over up to 100,000 made-up pictures; `Player` (`/qapps/gallery/Player`, not in the menu) plays sounds made on the page and a film of twelve seconds, `PlayerFilm.webm`, in the shell's player. `Book` (`/qapps/gallery/Book`, not in the menu) shows `m-book-reader` over e-books and a PDF that `service/example/GalleryBook.js` and `GalleryPdf.js` make. |
| `data/ExampleSecurityData.xml` | Seed authorization: the gallery for the ADMIN group. |
| `entity/ExampleEntities.xml`, `data/ExampleDemoData.xml` | `moqui.example.Example` (a type, a status flow, a size, a start and end) with seed and demo data, for the gallery's `Views` screen: one form-list as a board, a calendar and a tree. |
| `screen/Gallery/Lanes.xml`, `LanesOperation.xml`, `LanesMove.xml` | A list as steps in lanes with arrows (form-list `view-lanes`): a process story, a flow map, a routing and a status flow, each editable, and a flat list whose rows change places (`view-tree max-level`). Each list posts the version it was read with, as an editor of a file or a map does. `get#` and `change#GalleryLanes` keep the steps in the session. |
| `mod/example-yard/` | A mod for the town of [mr-three](https://github.com/moqui/mr-three): a house with a room and what waits there, a look, a guided walk, a specialist who only reads, an emote, a word between people and a part of the page, one small file of each kind, to copy ([Mods](https://github.com/moqui/mr-three/blob/master/docs/Mods.md)). It is off until an administrator of the village turns it on, and nothing asks for it where mr-three is not installed. |
| `screen/ExampleYard.xml`, `screen/ExampleYard/`, `screen/exampleyardstatic/`, `service/example/YardServices.xml`, `data/ExampleYardData.xml` | What that mod needs of an ordinary app: its two pages with the sources on the root screen (`/qapps/exampleYard`, for ADMIN), its script for the browser, the service that counts, and the agent of its specialist. |
| `hemp/` | The HEMP book's appendix as a HEMP set (plans/archive/Dev-HEMP.md §3, `runtime/components/dev/dev-aide/book/Examples.md`): a summary story and the detailed story it names, the actors, the Group Manager's experience story, data statements, the Group Tasks by Milestone screen outline with its data mapping and wireframe image, and three artifacts that are not the book's: a graphic design with a mockup, a deployment and migration plan, and the documentation page below. Its prototype is `screen/Gallery/GroupTasksByMilestone.xml` (`/qapps/gallery/GroupTasksByMilestone`, not in the menu), with the tags that name the outline. |
| `docs/Group-Tasks.md` | A page of end user documentation, with the tag of the story and the outline it documents. |
| `test/acceptance/Gallery.spec.js` | Acceptance: renders every gallery screen in its render mode through `ec.screen.makeTest()` (`./moq accept example`). |
| `test/client/HandheldScan.spec.js` | The Handheld screen (`density="handheld"`, `scan-input` over `resolve#GalleryScan`) at 390 px: the density over the compact preference, one match, the chooser, no match, and Confirm (`moqui test-client example --serve --spec HandheldScan`). |
| `test/acceptance/client/GallerySmoke.spec.js` | Acceptance: loads each gallery screen in the `/qapps` shell at 1280 with a clean console and no render error (`./moq accept example`). |

## Rust in your own component

Put `Cargo.toml` and `src/` at the root of the component, in `runtime/components/addon/<name>`, as this one is. A crate there
is not a member of the mr-moqui workspace, so where this `Cargo.toml` inherits it names its own values: a `version`,
`edition = "2021"` and so on in `[package]`, and these dependencies, with no `[lints]` table:

```toml
[dependencies]
moqui-core = { path = "../../../../crates/moqui-core", default-features = false }
moqui-lib = { path = "../../../../crates/moqui-lib" }
tracing = "0.1"
```

`./moq build` finds the crate (a `Cargo.toml` beside a `component.xml`) and links it into the binary with the
framework. How the crate's code is selected, the tool and service lifecycles, and calling tools from scripts are in
`docs/dev/Native-Components.md`.
