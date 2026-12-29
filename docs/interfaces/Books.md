# E-books

`org.moqui.media.MediaServices` `read#BookPackage`, `get#BookMember` and `search#Book` read an EPUB for a reader: what the book
says of itself, one clean member at a time, and the places of some words. They are in `crates/moqui-core/src/service/book/`, in
every package, and need no helper. MediaServices.xml has each parameter and reason code; this page has what a reader's page
must know, and why it is so. The text of a book for the search of files and for Assist is another reader's
([Document-Reading](../../plans/archive/Document-Reading.md)).

## How a book is read

- **By range.** The server reads the zip's directory and then one member at a time, never the whole file, where
  the storage can read a part (a git drive holds a file outside LFS whole).
- **By a process of its own.** What a member holds is parsed by `moqui parse`, which gets that member alone
  ([Attack surface](../security/Attack-Surface-Files.md#the-process-that-reads-a-file)). In the server are the zip's directory,
  the unpacking, the first bytes of a picture or a font, and undoing what hides a font.
- **Once.** What the package says is kept beside the [derived pictures](Media-Helper.md#derived-pictures), under the same names
  and the same limit: by the content where the storage has an address of it, else by location, size and time. It is a cache, to be
  deleted at any time. Clean members are not kept.
- **Within `media/books`** ([Run-Deploy](../Run-Deploy.md)): the file, its count of members, what a page, a picture and a call of the
  search unpack to, how many times its packed size a member may be, the time of a call from its first read to its last, and the calls at a time in all and of a user.
  Six more wait up to ten seconds, three of one user; the next is `busy`. So a page fetches its pictures two or three at a
  time, and asks again after `busy`.

## Names

A member is named by its path in the zip. Wherever a clean page or a style sheet refers to one, and in the lists of
`read#BookPackage`, it is written `book:<path>#<fragment>`, both parts percent-encoded:

```
book:OEBPS/images/a%20map.png
book:OEBPS/ch02.xhtml#note-3
```

`decodeURIComponent` of the path is the `memberPath` of `get#BookMember`. No browser knows the scheme, so an address that the page
did not replace loads nothing. Only files of the manifest are members. A place in the same page stays `#<id>`.

## A clean page

**It is XML.** `text` of a page or a drawing is always well-formed and is to be parsed as `application/xhtml+xml`, never as
`text/html` or by `innerHTML`: a parser of HTML would put elements in other places. The book's own page is read as XML when it is
well formed (with the names of characters that HTML knows, and those that its own document type declares for a few plain characters),
else as a browser reads HTML.

**Positions stay.** An EPUB CFI counts the elements of each element, and the characters of the text between two. So no
element is taken out or added, and no text of one that stays changes:

| In the book | In the clean page |
| --- | --- |
| `script`, `iframe`, `frame`, `object`, `embed`, `applet`, `template`, `input`, `button`, `select`, `textarea`, `base`, a `meta` other than the page's size, a `link` other than a style sheet | An empty `x-removed` |
| In SVG: `script`, `animate`, `set`, `metadata` and all that is not on the list; in MathML `annotation-xml` and `mglyph` | An empty `g`; an empty `mrow` |
| `form`, `noscript`, `video`, `audio`, `canvas`, and an element that HTML does not know | `x-part` (`mrow` in MathML) with all that is in it |
| A comment, a processing instruction, the document type | Nothing: a CFI does not count them |
| The text of a `style` | Clean CSS, as one text |
| A character that XML has not | U+FFFD, which is as long |

`x-removed`, `x-part` and what stands for them have the old name in `data-moqui-was`, and keep `id`, `class` and language. A book's
own attributes never begin with `data-moqui`. `lists.rs` has the elements and attributes that stay; any other attribute goes,
every event's too.

**Addresses.** An `href` or `src` is a member's, a place in the page or gone. An address out of the book (`http`, `https`, `mailto`,
`tel`) is in `data-moqui-href` with no `href`: the reader shows it and asks. A small picture in the address itself (`data:`,
base64) stays when its bytes are a JPEG, PNG, GIF or WebP.

**CSS** is written anew from its tokens. `url()` names a picture of the package, `@font-face` a font, `@import` a style sheet; any
other `url()` is `none`. A function that is not on the list goes with its declaration (`image-set()`, `expression()`), and so do
`behavior`, `-moz-binding`, at-rules that are not known, and what a browser would drop as broken. `position` stays, as the frame
holds the page. A style sheet is UTF-8 and has no `@charset`, so a blob of it says `text/css;charset=UTF-8`. Sheets may
import each other in a circle: whoever puts them together stops at one it has seen.

## What a reader does

1. `read#BookPackage`, and keep `structureTag`: with it `get#BookMember` answers `changed` rather than a page of another
   version. It is the hash of the spine's pages by path, size and checksum, so a saved place is good while it is the same.
2. `get#BookMember` for a page, then for each `book:` address in it and in its styles, and put a `blob:` address in its place.
3. Show it in a frame of its own origin whose policy lets it load only `blob:` and `data:`. The cleaning is one of
   three guards, and none is to rest on the others.
4. An `id` of the book may be the name of anything in the page's window, so the frame's own script uses no global by its bare
   name.
5. A position is `epubcfi(<cfi of the spine's page>!<steps in the page>)`. `search#Book` answers such ranges, as foliate-js' `epubcfi.js`
   reads and writes them.
   An id of over 200 characters is not said beside its step. A page that the spine names twice is looked in once, where it is first. An
   answer ends at its `limit` or at some 2 MB, and `after` says where the next goes on.

A cover for a grid: write the bytes of `coverMemberId` to a file and ask `get#DerivedPicture` of it, or show them as they are.

## The frames

`m-book-reader` ([Qvt-Client](../ui/Qvt-Client.md#book-reader)) shows a book in two frames, so that a page the cleaning had let
something through in would still reach nothing:

| | Where it comes from | What it may |
| --- | --- | --- |
| The reader (`WebrootBookReader.js`) | the application's page | asks the host page's functions for members, three at a time |
| The outer frame (`WebrootBookFrame.js`) | `GET /bookFrame` (`crates/moqui-host/src/book_frame.rs`), of this site's origin | has the policy, and makes and places the inner frames; it sees nothing of the book |
| An inner frame for each page of the spine (`WebrootBookPage.js`) | `srcdoc`, `sandbox="allow-scripts"` | shows the page. Its origin is opaque: no cookie, no storage, no window above it. It inherits the policy |

- **The policy** is a header, with a nonce of its own for each answer: `script-src` that nonce alone, `style-src 'unsafe-inline'`,
  pictures and fonts from `blob:` and `data:`, and every other directive `'none'` (`connect-src`, `frame-src`, `form-action`, `base-uri`, ...). It names no
  host, so it is the same in the Android and desktop apps, whose pages have an origin of their own.
- **Everything comes as bytes** over a `MessageChannel` that the reader gives each inner frame. What a frame says back is taken as text and
  numbers of limited size, and what a person does counts only from a page that is shown.
- A page that leads its frame elsewhere is stopped by `frame-src 'none'`, and its frame is closed.
- The page takes the whole document of its frame, `html` element and all, so the steps of a CFI are those of the book. The reader's styles are
  `adoptedStyleSheets` and marks the CSS Custom Highlight API: neither adds an element to the text.
- Of [foliate-js](https://github.com/johnfactotum/foliate-js) only `epubcfi.js` is used (`build/libs/assets/foliate-js`, pinned by commit).

## What is not read

A book with a password (`encrypted`) or whose pages are locked by copy protection (`protected`); fonts hidden by the ways of IDPF and Adobe
are no such lock and are given as they were. Sound, films, spoken text (media overlays) and scripts of a book are not
given. `<?xml-stylesheet?>` is not followed. MOBI and AZW are no EPUB.

## Measured

On 24 books of several makers (0.2 to 147 MB, 8 to 152 pages), a release build:

| | Time |
| --- | --- |
| The first `read#BookPackage`, two to four processes included | 11 to 20 ms; 15 ms for the book of 147 MB |
| Another | up to 3 ms |
| A page, a process included | 4 to 7 ms on average, at most 12 (a page of 250 KB) |
| A cover | 1 to 4 ms, one 11 |
| The search of a whole book | 5 to 67 ms (152 pages) |

592 pages of them and 34 broken or refused fragments were compared in Chrome, clean and as they came, each parsed by Chrome:
every element had its steps and every text its length.

## Code and tests

`archive.rs` the zip, `package.rs` the book as it is kept, `away.rs` what goes to the process, `opf.rs` and `contents.rs` the lists of the
package, `tree.rs` markup as a tree and written, `clean.rs` with `lists.rs`, `css.rs`, `refs.rs` the addresses, `search.rs`,
`limits.rs`. Tests on fragments and books made there: `cargo test -p moqui-core --lib service::book`; the access of the services:
`./moq test framework --spec BookReading`.
