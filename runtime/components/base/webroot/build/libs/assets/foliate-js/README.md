# foliate-js

The positions (EPUB CFI) of `m-book-reader`, kept here because foliate-js is in no npm package
and has no releases; `../../refresh.mjs` (`esbuildFoliate`) bundles them as `libs/foliate/foliate.min.js`, the global
`Foliate`.

- Upstream: https://github.com/johnfactotum/foliate-js/tree/78914aef4466eb960965702401634c2cb348e9b1
  (commit `78914aef4466eb960965702401634c2cb348e9b1`, May 1, 2026): `epubcfi.js` and `LICENSE`,
  unchanged.
- License: MIT, Copyright (c) 2022 John Factotum.

Its other modules are not here: the server reads the book and searches it
([Books](../../../../../../../../docs/interfaces/Books.md)), `js/WebrootBookPage.js` lays out the pages, and the browser
draws the marks (`CSS.highlights`).

To update: take the two files at a newer commit, change the commit in this file and in `refresh.mjs` (`FOLIATE_COMMIT`),
read what changed, as upstream says that its API may, and write the manifest anew with `./moq update-js` of any package, or
`node refresh.mjs --write`. Then run `./moq test-client example --serve --spec BookReader`.
