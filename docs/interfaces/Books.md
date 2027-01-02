# E-books

`org.moqui.media.MediaServices` `read#BookPackage`, `get#BookMember` and `search#Book` read an EPUB for a reader: what the book
says of itself, one clean member at a time, and the places of some words. They are in `crates/moqui-core/src/service/book/`, in
every package, and need no helper. MediaServices.xml has each parameter and reason code; this page has what a reader's page
must know, and why it is so. `read#PdfInfo` says a little of [a PDF](#what-the-server-says-of-a-pdf). The text of a book for the search of files and for Assist is another reader's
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
| In SVG: `script`, `animate`, `set`, `metadata`, `feMorphology`, `feConvolveMatrix` and all that is not on the list; in MathML `annotation-xml` and `mglyph` | An empty `g`; an empty `mrow` |
| `form`, `noscript`, `video`, `audio`, `canvas`, and an element that HTML does not know | `x-part` (`mrow` in MathML) with all that is in it |
| A comment, a processing instruction, the document type | Nothing: a CFI does not count them |
| The text of a `style` | Clean CSS, as one text |
| A character that XML has not | U+FFFD, which is as long |

`x-removed`, `x-part` and what stands for them have the old name in `data-moqui-was`, and keep `id`, `class` and language. A book's
own attributes never begin with `data-moqui`. `lists.rs` has the elements and attributes that stay; any other attribute goes,
every event's too.

**Addresses.** An `href` or `src` is a member's, a place in the page or gone. An address out of the book (`http`, `https`, `mailto`,
`tel`) is in `data-moqui-href` with no `href`: the reader shows one of the web and asks, and takes the others for no link. A small picture in the address itself (`data:`,
base64) stays when its bytes are a JPEG, PNG, GIF or WebP.

**CSS** is written anew from its tokens, and what may be is named: the properties, functions and words of `bounds.rs` and the selectors of
`selectors.rs`; the rest goes, a declaration or a rule at a time ([Limits](#limits)). `url()` names a picture of the package, `@font-face` a
font, `@import` a style sheet; any other `url()` is `none`. At-rules that are not known go, and what a browser would drop as broken.
`position` stays, as the frame holds the page. A style sheet is UTF-8 and has no `@charset`, so a blob of it says `text/css;charset=UTF-8`. A
page or a sheet takes in each sheet once, however often it names it. What the sheets of a book import is read with its package, and an
import is left out that would close a circle or by which a sheet or a page came to more than 64 sheets or 4 MB, each counted as often as it
is in there: put together as they are written they stay within that.

## Limits

A browser lays a page out and draws it on one thread, in Firefox the one of the whole application, and nothing stops it once it has begun. So
a page may have what books use, which is named, within limits at least twice as high as the books that were measured come to (15 elements deep,
three boxes in each other). The server holds what it cleans to them (`bounds.rs`, `selectors.rs`, `looks.rs`), and the reader's page
does the same steps for whatever it is given (`WebrootBookBounds.js`); each is to be enough without the other, and a test compares their lists.
What is allowed newly needs its limit here if it can grow.

**What this promises.** A book as they are made is shown as it is. One made to be slow meets the limits, and what they miss is held by the
net below; it may still make a browser slow for a while, or stop the tab once.

| What | May be | Else |
| --- | --- | --- |
| Elements, and how deep they go | 25,000; 60 | The page is refused |
| `display` | `block`, `inline`, `inline-block`, `list-item`, `none` and the kinds of a table | The declaration goes |
| Boxes that are neither block nor inline, in each other: tables, `inline-block`, what floats, is placed or scrolls | 8 | A block in the text |
| Text that is turned about, in each other: `dir`, `bdi`, `bdo`, `direction`; its marks in a text | 20; 20 | It goes as the text around it; the page is refused |
| `::first-line`, `::first-letter` | On an element that is in none with one | The element has none (`data-moqui-within`) |
| Heights in percent | On pictures, and in a page of a fixed layout | The declaration goes |
| Lengths, margins, positions, sizes of letters, borders, shadows, blurs, transforms, attributes of drawings and formulas | A range for each kind; lengths up to 4000 px, in a fixed layout 100,000 | The nearest number in it; for a filter, none |
| The size of a ground | From 4 px on, in no unit of the letters | 4 px; the declaration goes |
| Gradients | `linear-gradient()`, `radial-gradient()`, 4 in a value | The declaration goes |
| Selectors | 8 parts of elements, classes, ids, within, under or after each other; the pseudo-classes of the list; two attributes, `[x]` or `[x=y]`, and `[epub\|type~=y]` | The selector goes |
| Rules times elements | 40 million, an attribute or a pseudo-class as five rules | The page is refused |
| Lists in a value: shadows, grounds, shapes | 8 shadows, 64 others | The declaration goes |
| Reckoning, generated text, counters | One product; 200 characters; 4 lists of counters | The declaration goes |
| Variables, columns, grids, flexible boxes, animation, blending, layers of their own, effects on the ground behind | None | The declaration goes |
| Parts of drawings that name each other: `use`, `symbol`, patterns, gradients, markers, masks, clip paths, filters | Each time counts for all that is in the part, 30,000 elements in a page, a step of a filter as 1500; 16 one in another; none in itself | The name is taken away, the element stays |
| The points of the lines in drawings: the commands of a path or its pairs of numbers, the lists of a `polygon`, a transform or the places of letters, a letter as five, each time that a part is drawn again | 100,000 in a drawing, 150,000 in a page. A map of the world has some 85,000 | The drawing is not shown |
| Long lines (over 300 points) in a page with over 20,000 points; dashes | Thin: 1 px; 2000 points | As thin as that, however wide they were; no dashes in the page |
| Drawings as pictures | As a page; 25,000 elements shown in a page, 1000 in one that a style names | Not shown |
| `colspan`, `rowspan`, `span`, and what a style makes a table | 100; 1000 columns, 400,000 places in a table | The spans go; then the page is refused |
| Text: all of it, that of drawings, lines, one word, marks of direction, accents on a letter | 3 million characters; 20,000; 100,000; 20,000; 2000; 200 | The page is refused |
| Style sheets of a book | 2000, together as much text as a page may unpack to | One is not given |

Two things only a layout tells, so the reader's page alone finds them, before it shows anything: how tall the page is, and how much of it lies
one on another. It tries the page out unseen, as one long text and a large one in growing parts, and gives up when the next part would take
too long.

- A page that is refused is `tooComplicated`. The reader says so and offers the next one.
- **What is ahead is cheap.** A page is laid out before it is read only when its cost is low: each element as often as it is deep, with the
  tables, the drawings, the text and the rules, up to 15,000. A chapter mostly comes to some 2500, and a large one waits until it is read.
- **A net.** Before a chapter is laid out, and before it is first shown, the reader notes the book (`structureTag`), the chapter's number and the
  time in this browser's storage, under the account, and takes the note away when the chapter was drawn, or answers where it is not shown. A
  browser draws beside its scripts, which answer long before a large drawing is there; so the page changes a dot in two frames, and the browser
  gives the third only when the first was drawn. A note of a page that has ended means that the browser stopped there: the reader then does not
  lay that chapter out by itself, and offers to show it anyway or to go on to the next one. So it is too when somebody closes the tab after
  waiting some five seconds for the chapter. A tab that is open beside it answers for its own notes. A note has no title, and goes at a
  sign-out or after 30 days.
- **A watchdog.** The reader asks each page for a sign of life every second. When one gives none for some eight seconds in which the application's own
  thread ran, the outer frame is replaced, the page that said last that it goes to work counts as too complicated, and what was read is shown anew. It helps where frames
  have a process of their own (Chrome); in Firefox the limits and the net do.

## What a reader does

1. `read#BookPackage`, and keep `structureTag`: with it `get#BookMember` answers `changed` rather than a page of another
   version. It is the hash of the spine's pages by path, size and checksum, so a saved place is good while it is the same.
2. `get#BookMember` for a page, then for each `book:` address in it and in its styles, and put a `blob:` address in its place.
   `tooComplicated` is for good: go on with the next page.
3. Show it in a frame of its own origin whose policy lets it load only `blob:` and `data:`. The cleaning is one of
   three guards, and none is to rest on the others.
4. An `id` of the book may be the name of anything in the page's window, so the frame's own script uses no global by its bare
   name.
5. A position is `epubcfi(<cfi of the spine's page>!<steps in the page>)`. `search#Book` answers such ranges, as foliate-js' `epubcfi.js`
   reads and writes them.
   An id of over 200 characters is not said beside its step. A page that the spine names twice is looked in once, where it is first. An
   answer ends at its `limit` or at some 2 MB, and `after` says where the next goes on.

A cover for a grid: `get#DerivedPicture` of the book itself, which is of the picture that `coverMemberId` names
([Derived pictures](Media-Helper.md#derived-pictures)), or the bytes of that member as they are.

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
- **The page's own guard** goes over each page while it is in the document that it was parsed in, which loads nothing: `link`, `meta`, `base`, frames,
  objects, `template`, films and the like are put empty in their places, HTML or SVG and however deep, and an address stays only where it is a member's, a picture in itself or a place in the page. A policy does not stop all that a page can
  lead to (a connection made ahead, for one), so nothing of that kind gets as far as the frame's own document.
- **Limits in the browser**, whatever the server let through: a page takes in each style sheet once, at most 64 and 4 MB of them, 300 of the files they name and 5000 pictures; the styles are read once from start to end.
  A frame may say 120 things for each second, those of ten seconds at once, and ask for 6000 members, else it is closed. What a page may come to is under [Limits](#limits).
- A page that leads its frame elsewhere is stopped by `frame-src 'none'`, and its frame is closed.
- The page takes the whole document of its frame, `html` element and all, so the steps of a CFI are those of the book. The reader's styles are
  `adoptedStyleSheets` and marks the CSS Custom Highlight API: neither adds an element to the text.
- Of [foliate-js](https://github.com/johnfactotum/foliate-js) only `epubcfi.js` is used (`build/libs/assets/foliate-js`, pinned by commit).

## PDF

A PDF is not cleaned on the server: it is pictures of pages, and no page of it is markup. `m-book-reader` reads it in the browser with the vendored
[pdf.js](https://github.com/mozilla/pdf.js) (`webroot/libs/pdfjs`, without its viewer), in the two frames of an EPUB, with one inner frame for the whole file:

| | Where it comes from | What it may |
| --- | --- | --- |
| The reader (`WebrootPdfReader.js`) | the application's page | asks the host page's function for parts of the file, five at a time, and gives the files of pdf.js by name from a list |
| The outer frame (`WebrootBookFrame.js`) | `GET /bookFrame?kind=pdf` | has the policy: that of an EPUB, with `worker-src blob:` and `'wasm-unsafe-eval'` |
| The inner frame (`WebrootPdfPage.js`) | `srcdoc`, `sandbox="allow-scripts"` | shows the pages, unseen text over their pictures, and links |
| Two workers in it | bytes that the reader gave | one parses the file, one draws |

- **Why not in the application's page.** pdf.js handles a stranger's file, and a fault in it once ran scripts of a font. In the frame such a script has no session, no storage and nobody to ask: `connect-src 'none'`.
  The policy names no host, so it is the same in the desktop and phone apps, whose own page has a policy that lets no worker be made of bytes.
- **What never happens**: a script of the file runs (the part of pdf.js that would run one is not shipped), a form is made or sent, XFA is read, an attached file is opened, another program is started, or anything is asked of another server: a font, a character map or a file that is
  elsewhere is not looked for. Of the annotations only links are taken; one that leads out is shown whole and opened only when the person says so.
- **Files of pdf.js.** Character maps (`cmaps`) for East Asian text without its own, the Foxit fonts for the usual serif, fixed and symbol fonts where the system has none, and the decoders of JPEG 2000 and JBIG2 are asked for one at a time, when a file needs one. Without the
  Liberation fonts (their license) the usual sans-serif comes from the system; colors by an ICC profile are approximate.
- **A page that takes long is broken off.** Neither worker holds up the page, and both can be ended: when a page has been worked at for nine seconds without a step, or for 25 in all, the workers are started anew and the page says that it is too complicated. Time in which the
  reader waits for a part of the file does not count.
- **A page that takes much is broken off** too. A few kilobytes can unpack to gigabytes, so the start of each worker counts what the worker takes: what streams unpack to, pictures, canvases, the memory of WebAssembly, and roughly what lists hold; for the page that
  it is at and in all. Over the limit it is given nothing more, the workers are started anew, and the page is said to be too complicated. When only the sum of all is too much no page is at fault, and the page is begun again.
- **A request that is not answered** (nothing is heard of it for 20 seconds, its start or a further part) is given up and made again, and the reader says that there is no connection. Nothing is open after three such: the file could not be read. The members of an EPUB are asked for in the same way.
- **The net** is that of the chapters of an EPUB, with the number of a page. The watchdog too.

| What | Limit |
| --- | --- |
| Pictures of pages | 16 million pixels for one, 64 for all that are there (5 and 20 on a phone or with little memory); a page that is shown larger is drawn in the part that is seen |
| Pages there at once | Those that are seen and one row before and after |
| A picture in the file; a piece of memory of a worker | 120 million pixels (40); four bytes for each |
| Memory of the parser for a page | 1 GB where the device has 8 GB or tells nothing, 500 MB with 4, 300 with 3 and on a phone that tells nothing, 200 below; for all that is kept 1.6 times as much; for the worker that draws 0.6 of both |
| Text of a page | 20,000 pieces, 400,000 characters; more is shown as a picture only |
| Links of a page, parts of its structure, lines of the contents | 2000, 5000, 5000 |
| Pages; the file | 100,000; 1.5 GB |
| Starts of the workers | 8 in five minutes, then the file is closed |

The list of pages of some files has no parts (many scans are so): pdf.js then looks at each page once when it opens the file, with a small request for each in a large one.

### What the server says of a PDF

The reader draws a PDF itself, from ranges of the file ([Qvt-Client](../ui/Qvt-Client.md#a-pdf)). For a library `read#PdfInfo` answers its title, author and
language, as whoever made it wrote them, its count of pages, and a `structureTag` of that count, by which a page tells that a place was kept in another edition.
The title is often that of a draft or of the program, so what a file is called may be better. It is read by the browser that makes PDFs of
screens ([Run-Deploy](../Run-Deploy.md)), in an isolated page that asks for nothing: without one the answer is `notAvailable`, and a file over
`screen-facade/pdf@preview-max-size` (25 MB) is `refused`. `get#DerivedPicture` makes a picture of its first page the same way.

## What is not read


A book with a password (`encrypted`) or whose pages are locked by copy protection (`protected`); fonts hidden by the ways of IDPF and Adobe
are no such lock and are given as they were. Sound, films, spoken text (media overlays) and scripts of a book are not
given. `<?xml-stylesheet?>` is not followed. MOBI and AZW are no EPUB.

## Measured

On 24 books of several makers (0.2 to 147 MB, 8 to 152 pages), a release build:

| | Time |
| --- | --- |
| The first `read#BookPackage`, two to five processes included | 11 to 20 ms; 15 ms for the book of 147 MB |
| Another | up to 3 ms |
| A page, a process included | 4 to 7 ms on average, at most 12 (a page of 250 KB) |
| A cover | 1 to 4 ms, one 11 |
| The search of a whole book | 5 to 67 ms (152 pages) |

592 pages of them and 34 broken or refused fragments were compared in Chrome, clean and as they came, each parsed by Chrome:
every element had its steps and every text its length.

## Code and tests

`archive.rs` the zip, `package.rs` the book as it is kept, `away.rs` what goes to the process, `opf.rs` and `contents.rs` the lists of the
package, `tree.rs` markup as a tree and written, `clean.rs` with `lists.rs`, `css.rs`, `bounds.rs` the limits with `selectors.rs` and
`looks.rs`, `sheets.rs` the imports, `refs.rs` the addresses, `search.rs`,
`limits.rs`. Tests on fragments and books made there: `cargo test -p moqui-core --lib service::book`; the access of the services:
`./moq test framework --spec BookReading`. The reader's page alone: `moqui test-client webroot --spec WebrootBookPage`; the whole reader:
`./moq test-client example --serve --spec BookReader`, and `BookReaderPdf` over a PDF.
