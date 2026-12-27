# The status chips written by hand (Big-Reviews1 5.1, C2-1): each render-mode whose qvt text is a q-chip, its shape (the qvt
# text with each ${} as ${}), the empty tui texts, and the input of the scripted sweep that replaces them by status-chip.
#
#   python3 plans/archive/big-reviews1/scan/chips.py                  the counts and the commonest shapes
#   python3 plans/archive/big-reviews1/scan/chips.py --out DIR        also DIR/chips-sweep.tsv (the chips of exactly the one shape,
#                                                             each with its status-chip) and DIR/chips-relatives.tsv (the
#                                                             close relatives, with a status-chip where one is derived, to
#                                                             read by hand)
#   python3 plans/archive/big-reviews1/scan/chips.py --keys           the chips of a record's key (a grey chip before its name, KEY),
#                                                             each with its status-chip look="filled"; with --write also
#                                                             replaced in the files, each file checked to have changed there
#                                                             and nowhere else
#
# Run from the repository root. A site is the render-mode element: its file, its first and last line, the shape, whether
# the whole render-mode can go (its other texts show the same text, so the element's own output for those modes is the
# same) and the element that replaces it. Text and color expressions are unwrapped from WebUtilities.encodeHtml and the
# screens' html() (status-chip encodes), and written as XML attribute values.
import re, os, collections, sys
import xml.etree.ElementTree as ET

root = os.path.abspath('runtime/components')  # run from the repository root
args = sys.argv[1:]
out_dir = args[args.index('--out') + 1] if '--out' in args else None

rm = re.compile(r'<render-mode\b[^>]*>(.*?)</render-mode>', re.S)
tx = re.compile(r'<text\b([^>]*?)(?:/>|>(.*?)</text>)', re.S)
tot = collections.Counter(); files = collections.defaultdict(set); shapes = collections.Counter(); nohtml = collections.Counter(); notui = collections.Counter(); many = collections.Counter()
empt = collections.Counter(); ef = collections.defaultdict(set)
colorsrc = collections.Counter()
samples = collections.defaultdict(list)
KEY = re.compile(r'<q-chip dense square class="q-ma-none (q-mr-sm(?: text-mono)?)">\$\{\}</q-chip>')
ONE = '<q-chip dense square class="q-ma-none m-tonal text-${}">${}</q-chip>'


def unwrap_cdata(text):
    return text.replace('<![CDATA[', '').replace(']]>', '')


def exprs(text):
    """The text split into ('lit', text) and ('expr', inner) parts, a ${} read to its balanced closing brace."""
    out, at = [], 0
    while True:
        start = text.find('${', at)
        if start < 0:
            out.append(('lit', text[at:])); return out
        out.append(('lit', text[at:start]))
        depth, j, quote = 0, start + 2, None
        while j < len(text):
            ch = text[j]
            if quote:
                if ch == '\\': j += 1
                elif ch == quote: quote = None
            elif ch in '\'"`': quote = ch
            elif ch == '{': depth += 1
            elif ch == '}':
                if depth == 0: break
                depth -= 1
            j += 1
        if j >= len(text): out.append(('lit', text[start:])); return out
        out.append(('expr', text[start + 2:j])); at = j + 1


def shape_of(text):
    return ''.join('${}' if kind == 'expr' else part for kind, part in exprs(text))


ENCODERS = re.compile(r'^\s*(?:WebUtilities\.encodeHtml|html|enc|esc|escapeHtml)\((.*)\)\s*$', re.S)


def bare(expr):
    """An expression without the encoder around it, spaces condensed."""
    expr = re.sub(r'\s+', ' ', expr).strip()
    m = ENCODERS.match(expr)
    while m and balanced(m.group(1)):
        expr = m.group(1).strip(); m = ENCODERS.match(expr)
    return expr


def balanced(expr):
    depth = 0
    for ch in expr:
        depth += ch == '('; depth -= ch == ')'
        if depth < 0: return False
    return depth == 0


def xattr(value):
    return value.replace('&', '&amp;').replace('"', '&quot;').replace('<', '&lt;')


def norm(text):
    return re.sub(r'\s+', '', unwrap_cdata(text or ''))


def plain(expr):
    """An expression as compared: no spaces, double quotes, and no String() or empty fallback around it."""
    e = re.sub(r'\s+', '', expr).replace("'", '"')
    changed = True
    while changed:
        changed = False
        m = re.fullmatch(r'String\((.*)\)', e)
        if m and balanced(m.group(1)): e = m.group(1); changed = True
        m = re.fullmatch(r'(.*?)(?:\?\?|\|\|)""', e)
        if m and balanced(m.group(1)): e = m.group(1); changed = True
        if e.startswith('(') and e.endswith(')') and balanced(e[1:-1]): e = e[1:-1]; changed = True
    return e


def props(obj):
    """The top-level key: value parts of an object literal's text (no braces), or None when it is not one."""
    out, depth, quote, start, escaped = {}, 0, None, 0, False
    parts = []
    for j, ch in enumerate(obj):
        if quote:
            if escaped: escaped = False
            elif ch == '\\': escaped = True
            elif ch == quote: quote = None
        elif ch in '\'"`': quote = ch
        elif ch in '([{': depth += 1
        elif ch in ')]}': depth -= 1
        elif ch == ',' and depth == 0: parts.append(obj[start:j]); start = j + 1
    parts.append(obj[start:])
    for part in parts:
        m = re.match(r'^\s*([A-Za-z_$][\w$]*)\s*:(.*)$', part, re.S)
        if not m: return None
        out[m.group(1)] = m.group(2).strip()
    return out


def tui_parts(body):
    """The keys of a tui text that is one JSON.stringify of a text node, or None."""
    b = unwrap_cdata(body).strip()
    m = re.fullmatch(r'\$\{\s*JSON\.stringify\(\s*\{(.*)\}\s*\)\s*\}', b, re.S)
    return props(m.group(1)) if m else None


def same_text(kind, body, text_expr):
    """Whether a render-mode's other text shows the chip's text: ${text} for html and the text modes; for tui one text node
    whose text is the qvt text, with only an id and a style beside it."""
    if kind == 'tui':
        p = tui_parts(body)
        return (p is not None and p.get('t', '').strip('"\'') == 'text' and 'text' in p and set(p) <= {'t', 'id', 'style', 'text'}
                and plain(p['text']) == plain(text_expr))
    parts = [p for p in exprs(unwrap_cdata(body).strip()) if p != ('lit', '')]
    return len(parts) == 1 and parts[0][0] == 'expr' and plain(bare(parts[0][1])) == plain(text_expr)


def element(attrs):
    return '<status-chip ' + ' '.join(f'{k}="{xattr(v)}"' for k, v in attrs) + '/>'


def key_chip(texts):
    """The attributes of the status-chip look="filled" for a render-mode's texts by mode, when it is a chip of a record's key and
    every other text shows the same text (the tui one as a strong text, all that the element writes there), or None."""
    flat = re.sub(r'\s+', ' ', unwrap_cdata(texts.get('qvt', ''))).strip()
    shape = KEY.fullmatch(shape_of(flat))
    if not shape: return None
    expr = bare([x for kind, x in exprs(flat) if kind == 'expr'][0])
    others = {k: v for k, v in texts.items() if k != 'qvt'}
    if not all(same_text(k, v, expr) for k, v in others.items()): return None
    tui = tui_parts(others.get('tui', '')) or {}
    tid = re.fullmatch(r'"([\w-]+)"', tui.get('id', '""'))
    if tui.get('style') != '"strong"' or ('id' in tui and not tid): return None
    m = re.fullmatch(r'String\((.*)\)', expr)
    if m and balanced(m.group(1)): expr = m.group(1)
    return ([('id', tid.group(1))] if tid else []) + [('text', '${' + expr + '}'), ('look', 'filled'), ('style', shape.group(1))]


def render_mode_texts(node):
    """A parsed render-mode's texts by mode, as the scan below reads them."""
    return {k.strip(): child.text or '' for child in node if child.tag == 'text' for k in child.get('type', 'any').split(',')}


def only_keys_changed(old, new):
    """How many key chips of the old tree are their status-chip in the new one; an error at any other difference."""
    if old.tag == 'render-mode' and new.tag == 'status-chip':
        assert list(new.items()) == key_chip(render_mode_texts(old)) and not len(new) and not new.text and old.tail == new.tail, ET.tostring(new)
        return 1
    assert (old.tag, old.items(), old.text, old.tail, len(old)) == (new.tag, new.items(), new.text, new.tail, len(new)), ET.tostring(new)[:300]
    return sum(only_keys_changed(a, b) for a, b in zip(old, new))


def tree(text):
    return ET.fromstring(text.encode('utf8'), ET.XMLParser(target=ET.TreeBuilder(insert_comments=True, insert_pis=True)))


def replace_keys(path, text, found, write):
    """The file's text with its key chips replaced, checked against the text before."""
    out, at = [], 0
    for start, end, attrs in found:
        out += [text[at:start], element(attrs)]; at = end
    out = ''.join(out) + text[at:]
    assert only_keys_changed(tree(text), tree(out)) == len(found), path
    if write:
        with open(path, 'w', encoding='utf8', newline='') as f: f.write(out)


keys = []
sweep, relatives = [], []
CHIP = re.compile(r'^<q-chip(?P<attrs>(?:\s+[\w:-]+(?:="[^"]*")?)*)\s*>(?P<body>.*?)</q-chip>(?P<tail>.*)$', re.S)
for d, ds, fs in os.walk(root):
    ds[:] = sorted(x for x in ds if x not in ('target', 'node_modules', 'libs', '.git', 'test', 'dist'))
    for f in sorted(fs):
        if not f.endswith('.xml'): continue
        p = os.path.join(d, f); s = open(p, encoding='utf8', errors='replace', newline='').read(); r = os.path.relpath(p, root); c = (r.split('/') + ['x'])[1]
        file_keys = []
        for m in rm.finditer(s):
            t = {}
            for a, b in tx.findall(m.group(1)):
                ty = re.search(r'type="([^"]*)"', a)
                for k in (ty.group(1) if ty else 'any').split(','): t[k.strip()] = b or ''
            q = t.get('qvt', '')
            ln = s[:m.start()].count('\n') + 1
            key = key_chip(t)
            if key: file_keys.append((m.start(), m.end(), key)); keys.append((r, ln, element(key)))
            end = s[:m.end()].count('\n') + 1
            # the columns (1-based) where the render-mode starts on its first line and ends on its last, for a line it shares
            col = m.start() - (s.rfind('\n', 0, m.start()) + 1) + 1
            endcol = m.end() - (s.rfind('\n', 0, m.end()) + 1)
            tu = t.get('tui')
            if tu is not None and re.sub(r'\s|<!\[CDATA\[|\]\]>', '', tu) in ('', '[]'): empt[c] += 1; ef[c].add(r)
            if 'q-chip' in q or 'm-chip' in q:
                tot[c] += 1; files[c].add(r)
                if q.count('<q-chip') > 1: many[c] += 1
                flat = re.sub(r'\s+', ' ', unwrap_cdata(q)).strip()
                body = shape_of(flat)
                shapes[body] += 1
                if len(samples[body]) < 2: samples[body].append(r + ':' + str(ln))
                if 'html' not in t and 'any' not in t: nohtml[c] += 1
                if 'tui' not in t: notui[c] += 1
                cm = re.search(r'text-\$\{([^}]*)\}', q)
                colorsrc[cm.group(1)[:70] if cm else 'fixed/none'] += 1

                # the sweep's input: the one shape, and its close relatives (a single q-chip with optional data-status, icon,
                # a fixed color, a size, or a text after it)
                chip = CHIP.match(flat)
                if not chip or q.count('<q-chip') != 1: continue
                attrs = dict((k, v) for k, v in re.findall(r'([\w:-]+)(?:="([^"]*)")?', chip.group('attrs')))
                cls = attrs.get('class', '')
                cparts = exprs(cls)
                color = None
                if len(cparts) == 3 and cparts[0] == ('lit', 'q-ma-none m-tonal text-') and cparts[1][0] == 'expr' and cparts[2] == ('lit', ''):
                    color = '${' + bare(cparts[1][1]) + '}'
                elif re.fullmatch(r'q-ma-none m-tonal text-([a-z]+(?:-[a-z]+)*(?:-\d{1,2})?)', cls):
                    color = cls.rsplit('text-', 1)[1]
                tparts = [x for x in exprs(chip.group('body').strip()) if x != ('lit', '')]
                text_expr = bare(tparts[0][1]) if len(tparts) == 1 and tparts[0][0] == 'expr' else None
                others = {k: v for k, v in t.items() if k != 'qvt'}
                whole = all(same_text(k, v, text_expr) for k, v in others.items()) if text_expr else False
                # the tui text's id, which the terminal's node keeps (a literal one; an expression is left to the row's check)
                tp = tui_parts(others.get('tui', '')) or {}
                tid = re.fullmatch(r'"([^"]*)"|\'([^\']*)\'', tp.get('id', ''))
                tui_id = [('id', tid.group(1) if tid.group(1) is not None else tid.group(2))] if tid else []
                if 'id' in tp and not tid: whole = False
                if 'm-tonal' not in cls: continue  # a tag chip (text-mono and the like), not a state
                if body == ONE:
                    el = element(tui_id + [('text', '${' + text_expr + '}'), ('color', color)])
                    sweep.append((r, ln, col, end, endcol, 'one', 'yes' if whole else 'check', el, ','.join(sorted(others))))
                    continue
                # a relative: what differs, and a status-chip where every part is one the element has
                notes = []
                el_attrs = list(tui_id)
                if text_expr: el_attrs.append(('text', '${' + text_expr + '}'))
                else: notes.append('text: ' + chip.group('body').strip()[:80])
                if color: el_attrs.append(('color', color))
                else: notes.append('class: ' + cls[:80])
                if 'data-status' in attrs:
                    sid = [x for x in exprs(attrs['data-status']) if x != ('lit', '')]
                    el_attrs.append(('status-id', '${' + bare(sid[0][1]) + '}' if len(sid) == 1 and sid[0][0] == 'expr' else attrs['data-status']))
                if 'icon' in attrs: el_attrs.append(('icon', attrs['icon']))
                if 'dense' not in attrs: el_attrs.append(('size', 'md'))
                extra = set(attrs) - {'dense', 'square', 'class', 'data-status', 'icon'}
                if extra: notes.append('attributes: ' + ' '.join(sorted(extra)))
                if chip.group('tail').strip(): notes.append('after the chip: ' + chip.group('tail').strip()[:80])
                derived = not notes and text_expr and color
                relatives.append((r, ln, col, end, endcol, body[:160], 'yes' if derived and whole else 'check',
                                  element(el_attrs) if derived else '', '; '.join(notes) or ','.join(sorted(others))))
        if file_keys and '--keys' in args: replace_keys(p, s, file_keys, '--write' in args)

if '--keys' in args:
    for row in keys: print('\t'.join(str(x) for x in row))
    print('keys', len(keys), 'files', len({row[0] for row in keys}), 'replaced' if '--write' in args else 'not replaced')
    sys.exit()

print('chips', sum(tot.values()), dict(tot), 'files', sum(len(v) for v in files.values()), 'nohtml', dict(nohtml), sum(nohtml.values()), 'notui', dict(notui), 'multi', dict(many))
print('empty tui', sum(empt.values()), dict(empt), 'files', {k: len(v) for k, v in ef.items()})
print(len(shapes))
for b, n in shapes.most_common(22): print(n, b[:300], samples[b])
print(colorsrc.most_common(30))
print('sweep', len(sweep), collections.Counter(x[6] for x in sweep), 'relatives', len(relatives), collections.Counter(x[6] for x in relatives),
      'with an id', sum('status-chip id=' in x[7] for x in sweep + relatives))

if out_dir:
    os.makedirs(out_dir, exist_ok=True)
    head = ('# {what} (plans/archive/big-reviews1/scan/chips.py --out). file is under runtime/components; line, col, end and endcol are\n'
            '# the render-mode element\'s first and last line and the columns (1-based, inclusive) it starts and ends at, so a line\n'
            '# it shares with a field is replaced by column; whole is yes when its other texts ({modes}) show the chip\'s text\n'
            '# (the tui text exactly the qvt one), so status-chip replaces the whole render-mode, and check when one shows something\n'
            '# else (read it first); the tui text\'s id is carried as the element\'s id; others are the render-mode\'s other texts.\n')
    with open(os.path.join(out_dir, 'chips-sweep.tsv'), 'w') as f:
        f.write(head.format(what='The status chips of the one shape ' + ONE + ', for the scripted sweep of Big-Reviews1 5.1', modes='html, tui and the text modes'))
        f.write('file\tline\tcol\tend\tendcol\tshape\twhole\treplacement\tothers\n')
        for row in sweep: f.write('\t'.join(str(x) for x in row) + '\n')
    with open(os.path.join(out_dir, 'chips-relatives.tsv'), 'w') as f:
        f.write(head.format(what='The close relatives of the one chip shape, to read by hand before the sweep; replacement is given where every part maps to status-chip, else note says what does not', modes='html, tui and the text modes'))
        f.write('file\tline\tcol\tend\tendcol\tshape\twhole\treplacement\tnote\n')
        for row in relatives: f.write('\t'.join(str(x) for x in row) + '\n')
    print('wrote', os.path.join(out_dir, 'chips-sweep.tsv'), os.path.join(out_dir, 'chips-relatives.tsv'))
