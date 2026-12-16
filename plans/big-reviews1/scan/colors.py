import re,os,collections
import sys
root=os.path.abspath('runtime/components')  # run from the repository root
ids={}
files=[]
for d,ds,fs in os.walk(root):
    ds[:]=[x for x in ds if x not in('target','node_modules','libs','.git','test','dist')]
    for f in fs:
        if f.endswith(('.xml','.js','.qvue')): files.append(os.path.join(d,f))
for p in files:
    if p.endswith('.xml') and ('/data/' in p or '/entity/' in p):
        s=open(p,errors='replace').read()
        for m in re.finditer(r'<(?:moqui\.basic\.StatusItem|statuses)\b([^>]*)',s):
            i=re.search(r'statusId="([^"]+)"',m.group(1)); de=re.search(r'description="([^"]+)"',m.group(1)); c=re.search(r'statusColor="([^"]+)"',m.group(1))
            if i: ids[i.group(1)]=(de.group(1) if de else '',c.group(1) if c else None,os.path.relpath(p,root).split('/')[1] if '/' in os.path.relpath(p,root) else '')
print('status items',len(ids),collections.Counter(v[2] for v in ids.values()),'colored',collections.Counter(v[2] for v in ids.values() if v[1]))
cols='grey-7|grey-8|grey-6|grey|primary|warning|positive|negative|info|secondary|accent'
pr=re.compile(r'\b([A-Z][A-Za-z0-9]+)\s*:\s*["\'](%s)["\']'%cols)
by=collections.defaultdict(lambda:collections.defaultdict(list)); fset=collections.defaultdict(int)
maps=0;mapf=collections.Counter()
for p in files:
    s=open(p,errors='replace').read(); r=os.path.relpath(p,root); last=-1000
    for m in pr.finditer(s):
        if m.group(1) in ids:
            ln=s[:m.start()].count('\n')+1
            by[m.group(1)][m.group(2)].append(f'{r}:{ln}')
            fset[r]+=1
            if m.start()-last>300: maps+=1;mapf[r.split('/')[1]]+=1
            last=m.start()
print('maps',maps,dict(mapf),'files',len(fset),'ids',len(by))
W=[('negative',r'(cancel|reject|void|lost|fail|error|declin|denied|abort|refus)'),('positive',r'(complete|paid|shipped|deliver|won|resolved|closed|finish|done|confirm|consumed|accepted|success)'),('warning',r'(hold|pending|overdue|backorder|wait|paus|suspend|expir)'),('grey-7',r'(draft|propos|creat|request|planning|notstart|not started|unassign|inactive|produced|^new|\snew)'),('info',r'(sent|received|viewed|scheduled|invoiced|submitted|ready)'),('primary',r'(approv|progress|open|active|picking|assigned|placed|process|running|sending|consuming|started)')]
def guess(t):
    for c,x in W:
        if re.search(x,t or '',re.I): return c
g=lambda i: ids[i][1] or guess(i) or guess(ids[i][0]) or 'grey-7'
n8=lambda c:'grey' if c.startswith('grey') else c
conf={i:v for i,v in by.items() if len({n8(c) for c in v})>1}
print('ids with >1 color (grey shades merged)',len(conf),'strict',sum(len(v)>1 for v in by.values()))
dis=[i for i,v in by.items() if {n8(c) for c in v}!={n8(g(i))}]
single=[i for i,v in by.items() if len({n8(c) for c in v})==1]
sd=[i for i in single if n8(list(by[i])[0])!=n8(g(i))]
print('single-color ids',len(single),'that the word guess gets wrong',len(sd))
for i,v in sorted(conf.items()): print(i,'guess',g(i),{c:[x.replace('service/ironstone/','') for x in l][:3] for c,l in v.items()})
print('wrong guess',[(i,list(by[i])[0],g(i)) for i in sd][:60])
