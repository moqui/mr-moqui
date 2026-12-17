// The advance widths of the board's fonts, for the server, which sizes the shapes an agent draws where there may be no
// browser to measure their text (WikiBoardDraw.js reads excalidraw/widths.json). Each font's WOFF2 files are read for
// their cmap and hmtx alone.
import { brotliDecompressSync } from 'node:zlib';

// Excalidraw's fontFamily number, the files of its font and its line height (FONT_METADATA of @excalidraw/excalidraw).
// Helvetica and Liberation Sans are drawn with Arimo (build.mjs).
const FONTS = [
  { family: [1], name: 'Virgil', dir: 'Virgil', lineHeight: 1.25 },
  { family: [2, 9], name: 'Helvetica', dir: 'Arimo', lineHeight: 1.15 },
  { family: [3], name: 'Cascadia', dir: 'Cascadia', lineHeight: 1.2 },
  { family: [5], name: 'Excalifont', dir: 'Excalifont', lineHeight: 1.25 },
  { family: [6], name: 'Nunito', dir: 'Nunito', lineHeight: 1.35 },
  { family: [7], name: 'Lilita One', dir: 'Lilita', lineHeight: 1.15 },
  { family: [8], name: 'Comic Shanns', dir: 'ComicShanns', lineHeight: 1.25 }
];
// The table tags a WOFF2 directory names by number.
const TAGS = ('cmap head hhea hmtx maxp name OS/2 post cvt_ fpgm glyf loca prep CFF_ VORG EBDT EBLC gasp hdmx kern LTSH PCLT ' +
  'VDMX vhea vmtx BASE GDEF GPOS GSUB EBSC JSTF MATH CBDT CBLC COLR CPAL SVG_ sbix acnt avar bdat bloc bsln cvar fdsc ' +
  'feat fmtx fvar gvar hsty just lcar mort morx opbd prop trak Zapf Silf Glat Gloc Feat Sill').split(' ');

function tables(file) {
  if (file.toString('latin1', 0, 4) !== 'wOF2') throw new Error('Not a WOFF2 font');
  let at = 48;
  const base128 = () => {
    for (let value = 0, i = 0; i < 5; i++) {
      const byte = file[at++];
      value = value * 128 + (byte & 127);
      if (!(byte & 128)) return value;
    }
    throw new Error('A WOFF2 table length does not read');
  };
  const directory = [];
  for (let i = 0; i < file.readUInt16BE(12); i++) {
    const flags = file[at++];
    const tag = (flags & 63) === 63 ? file.toString('latin1', at, at += 4) : TAGS[flags & 63];
    const size = base128();
    // glyf and loca are transformed unless the version is 3, the others when it is not 0
    const transformed = ['glyf', 'loca'].includes(tag) ? flags >> 6 !== 3 : flags >> 6 !== 0;
    directory.push({ tag, transformed, size: transformed ? base128() : size });
  }
  const data = brotliDecompressSync(file.subarray(at, at + file.readUInt32BE(20)));
  const found = {};
  let start = 0;
  for (const { tag, transformed, size } of directory) {
    found[tag] = { transformed, data: data.subarray(start, start + size) };
    start += size;
  }
  return found;
}

// Each character of a font's Unicode cmap with its glyph.
function glyphs(cmap) {
  const found = new Map();
  for (let i = 0; i < cmap.readUInt16BE(2); i++) {
    const platform = cmap.readUInt16BE(4 + i * 8), table = cmap.subarray(cmap.readUInt32BE(8 + i * 8));
    if (platform !== 0 && platform !== 3) continue;
    if (table.readUInt16BE(0) === 12) {
      for (let g = 0; g < table.readUInt32BE(12); g++) {
        const [from, to, glyph] = [0, 4, 8].map(o => table.readUInt32BE(16 + g * 12 + o));
        for (let code = from; code <= to; code++) found.set(code, glyph + code - from);
      }
    } else if (table.readUInt16BE(0) === 4) {
      const count = table.readUInt16BE(6);
      for (let s = 0; s < count; s += 2) {
        const end = table.readUInt16BE(14 + s), from = table.readUInt16BE(16 + count + s);
        const delta = table.readUInt16BE(16 + count * 2 + s), at = 16 + count * 3 + s, range = table.readUInt16BE(at);
        for (let code = from; code <= end && code < 0xffff; code++) {
          const glyph = range ? table.readUInt16BE(at + range + (code - from) * 2) : code;
          if (range && !glyph) continue;
          found.set(code, (glyph + delta) & 0xffff);
        }
      }
    }
  }
  return found;
}

// The width of each character of a font file, in thousandths of the font size.
function widths(file) {
  const { cmap, head, hhea, hmtx } = tables(file);
  const unit = head.data.readUInt16BE(18), count = hhea.data.readUInt16BE(34);
  // a transformed hmtx has its flags, then the same advances without the bearings between them
  const advance = glyph => {
    const i = Math.min(glyph, count - 1);
    return hmtx.transformed ? hmtx.data.readUInt16BE(1 + i * 2) : hmtx.data.readUInt16BE(i * 4);
  };
  return [...glyphs(cmap.data)].map(([code, glyph]) => [code, Math.round(advance(glyph) * 1000 / unit)]);
}

/** The widths.json of the board's font files (path: bytes): for each font runs of characters, each `[first, widths]`. */
export function widthTable(outputs) {
  const fonts = FONTS.map(({ dir, ...font }) => {
    const all = new Map();
    for (const [path, data] of outputs) {
      // a later file has no say on a character an earlier one has: its range is its own
      if (path.startsWith(`excalidraw/fonts/${dir}/`)) for (const [code, width] of widths(data)) if (!all.has(code)) all.set(code, width);
    }
    if (!all.size) throw new Error('No font files for ' + font.name);
    const runs = [];
    for (const [code, width] of [...all].sort((a, b) => a[0] - b[0])) {
      const run = runs.at(-1);
      if (run && run[0] + run[1].length === code) run[1].push(width); else runs.push([code, [width]]);
    }
    return { ...font, runs };
  });
  return Buffer.from('[\n' + fonts.map(font => JSON.stringify(font)).join(',\n') + '\n]\n');
}
