# The status colors (Big-Reviews1 5.1, C2-2): the StatusItem rows of the components, the color maps that name their ids
# in code, which statuses have two or more colors today, and where the framework's word guess differs from them.
#
#   python3 plans/archive/big-reviews1/scan/colors.py                 the counts
#   python3 plans/archive/big-reviews1/scan/colors.py --out DIR       also DIR/status-colors.tsv, the seed table
#   python3 plans/archive/big-reviews1/scan/colors.py --apply         also write statusColor into the StatusItem rows of the table
#
# Run from the repository root. The seed is: a status with one color everywhere takes it (shades of grey are grey-7), the
# 22 with two or more take the Q8 rule (SETTLED below), and every cancelled status in those and in Mantle is grey-7. A
# row's statusColor before is the table's seeded column; --apply changes it only where the seed differs. Run --out before
# --apply: after it the seeded column holds the seed.
import re, os, collections, sys

root = os.path.abspath('runtime/components')  # run from the repository root
args = sys.argv[1:]
out_dir = args[args.index('--out') + 1] if '--out' in args else None
apply = '--apply' in args

# statusId: (description, statusColor or None, component, file, line)
ids = {}
files = []
for d, ds, fs in os.walk(root):
    ds[:] = [x for x in ds if x not in ('target', 'node_modules', 'libs', '.git', 'test', 'dist')]
    for f in fs:
        if f.endswith(('.xml', '.js', '.qvue')): files.append(os.path.join(d, f))
files.sort()
ITEM = re.compile(r'<(?:moqui\.basic\.StatusItem|statuses)\b([^>]*)')
for p in files:
    if p.endswith('.xml') and ('/data/' in p or '/entity/' in p):
        s = open(p, errors='replace').read()
        for m in ITEM.finditer(s):
            i = re.search(r'statusId="([^"]+)"', m.group(1)); de = re.search(r'description="([^"]+)"', m.group(1)); c = re.search(r'statusColor="([^"]+)"', m.group(1))
            r = os.path.relpath(p, root)
            if i: ids[i.group(1)] = (de.group(1) if de else '', c.group(1) if c else None, r.split('/')[1] if '/' in r else '', r, s[:m.start()].count('\n') + 1)
print('status items', len(ids), collections.Counter(v[2] for v in ids.values()), 'colored', collections.Counter(v[2] for v in ids.values() if v[1]))

cols = 'grey-7|grey-8|grey-6|grey|primary|warning|positive|negative|info|secondary|accent'
pr = re.compile(r'\b([A-Z][A-Za-z0-9]+)\s*:\s*["\'](%s)["\']' % cols)
by = collections.defaultdict(lambda: collections.defaultdict(list)); fset = collections.defaultdict(int)
maps = 0; mapf = collections.Counter()
for p in files:
    s = open(p, errors='replace').read(); r = os.path.relpath(p, root); last = -1000
    for m in pr.finditer(s):
        if m.group(1) in ids:
            ln = s[:m.start()].count('\n') + 1
            by[m.group(1)][m.group(2)].append(f'{r}:{ln}')
            fset[r] += 1
            if m.start() - last > 300: maps += 1; mapf[r.split('/')[1]] += 1
            last = m.start()
print('maps', maps, dict(mapf), 'files', len(fset), 'ids', len(by))

# the framework's guess from words (framework/service/org/moqui/ui/StatusServices.xml get#StatusColors)
W = [('negative', r'(cancel|reject|void|lost|fail|error|declin|denied|abort|refus)'), ('positive', r'(complete|paid|shipped|deliver|won|resolved|closed|finish|done|confirm|consumed|accepted|success)'), ('warning', r'(hold|pending|overdue|backorder|wait|paus|suspend|expir)'), ('grey-7', r'(draft|propos|creat|request|planning|notstart|not started|unassign|inactive|produced|^new|\snew)'), ('info', r'(sent|received|viewed|scheduled|invoiced|submitted|ready)'), ('primary', r'(approv|progress|open|active|picking|assigned|placed|process|running|sending|consuming|started)')]
def guess(t):
    for c, x in W:
        if re.search(x, t or '', re.I): return c
word = lambda i: guess(i) or guess(ids[i][0]) or 'grey-7'
g = lambda i: ids[i][1] or word(i)
n8 = lambda c: 'grey-7' if c.startswith('grey') else c
conf = {i: v for i, v in by.items() if len({n8(c) for c in v}) > 1}
print('ids with >1 color (grey shades merged)', len(conf), 'strict', sum(len(v) > 1 for v in by.values()))
single = [i for i, v in by.items() if len({n8(c) for c in v}) == 1]
sd = [i for i in single if n8(list(by[i])[0]) != n8(g(i))]
print('single-color ids', len(single), 'that the word guess gets wrong', len(sd))
for i, v in sorted(conf.items()): print(i, 'guess', g(i), {c: [x.replace('service/ironstone/', '') for x in l][:3] for c, l in v.items()})
print('wrong guess', [(i, list(by[i])[0], g(i)) for i in sd][:60])

# Q8 (plans/archive/Big-Reviews1.md 5.1): waiting on us warning, under way primary, in transit info, finished well positive, rejected
# or written off negative, cancelled or closed with nothing left to do grey-7
SETTLED = {
    'ApvPending': 'warning', 'InvoiceReceived': 'warning', 'ReqSubmitted': 'warning', 'ReqReviewed': 'warning',
    'ReturnRequested': 'warning', 'ReturnReceived': 'warning', 'ReturnManResp': 'warning',
    'ReqInProgress': 'primary', 'WeInProgress': 'primary', 'WeApproved': 'primary',
    'ReturnShipped': 'info', 'ShipPicked': 'info', 'ShipPacked': 'info', 'ShipShipped': 'info', 'TmshCompleted': 'info',
    'WeClosed': 'grey-7',
    'InvoiceWriteOff': 'negative', 'OrderRejected': 'negative',
    'InvoiceCancelled': 'grey-7', 'ReqCancelled': 'grey-7', 'ShipCancelled': 'grey-7', 'WeCancelled': 'grey-7',
}
missing = sorted(set(conf) - set(SETTLED)) + sorted(set(SETTLED) - set(conf))
if missing: print('WARNING: the settled table and the conflicts differ:', missing)
cancelled = lambda i: 'cancel' in i.lower()

# the seed: statusId -> (color, rule)
seed = {}
for i in single: seed[i] = (n8(list(by[i])[0]), 'single')
for i in conf: seed[i] = (SETTLED.get(i, n8(g(i))), 'Q8')
for i in list(seed):
    if cancelled(i) and seed[i][0] != 'grey-7': seed[i] = ('grey-7', 'cancelled')
# every cancelled status of Mantle, in a map or not
for i, v in ids.items():
    if i not in seed and cancelled(i) and v[2] == 'mr-mantle': seed[i] = ('grey-7', 'cancelled')
print('seed', len(seed), collections.Counter(r for c, r in seed.values()), 'by component', collections.Counter(ids[i][2] for i in seed))

if out_dir:
    os.makedirs(out_dir, exist_ok=True)
    path = os.path.join(out_dir, 'status-colors.tsv')
    with open(path, 'w') as f:
        f.write('# The statusColor seed of Big-Reviews1 5.1 (plans/archive/big-reviews1/scan/colors.py --out). rule: single (one color in\n'
                '# every map), Q8 (two or more colors, settled by the rule), cancelled (cancelled is grey-7). seeded: the statusColor\n'
                '# the row had before. guess: the framework\'s word guess. colors: the colors of the maps today, with their sites.\n')
        f.write('statusId\tcolor\trule\tseeded\tguess\tdefined\tcolors\n')
        for i in sorted(seed, key=lambda i: (ids[i][3], ids[i][4])):
            c, r = seed[i]
            today = '; '.join(f'{col} ' + ' '.join(sites[:3]) + (f' (+{len(sites) - 3})' if len(sites) > 3 else '') for col, sites in sorted(by.get(i, {}).items()))
            f.write(f'{i}\t{c}\t{r}\t{ids[i][1] or ""}\t{word(i)}\t{ids[i][3]}:{ids[i][4]}\t{today}\n')
    print('wrote', path)

if apply:
    changed = collections.Counter()
    byfile = collections.defaultdict(list)
    for i, (c, r) in seed.items(): byfile[os.path.join(root, ids[i][3])].append(i)
    for p, wanted in sorted(byfile.items()):
        s = open(p).read()
        want = set(wanted)
        def fix(m):
            body = m.group(1)
            i = re.search(r'statusId="([^"]+)"', body)
            if not i or i.group(1) not in want: return m.group(0)
            color = seed[i.group(1)][0]
            old = re.search(r'statusColor="([^"]*)"', body)
            if old:
                if old.group(1) == color: return m.group(0)
                body = body.replace(old.group(0), f'statusColor="{color}"')
            else:
                # after the last attribute, as the framework's rows have it
                end = len(body.rstrip().rstrip('/').rstrip())
                body = body[:end] + f' statusColor="{color}"' + body[end:]
            changed[os.path.relpath(p, root)] += 1
            return m.group(0)[:m.start(1) - m.start(0)] + body
        t = ITEM.sub(fix, s)
        if t != s: open(p, 'w').write(t)
    print('applied', sum(changed.values()), 'rows in', len(changed), 'files')
