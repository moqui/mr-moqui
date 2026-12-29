import re,os,collections,sys,json
import sys
root=os.path.abspath('runtime/components')  # run from the repository root
names='text blank nowMs L enumText find dec statusText one likeText zero unique now yes quantityText t partyName stamp number truthy dayText unavailable flag dateText rows isInternal revisionOf ms given call refused denied toMillis isAdmin money iso json page dayNum dayNumber stampOf fill bytes probe active map bool string millis noStore say done escapeHtml esc systemAdmin dayOf todayOf hash optional trimmed clean'.split()
rx={n:re.compile(r'(?:\b(?:const|let|var)\s+'+n+r'\s*=\s*(?=[(\w]*[\w,\s={}\[\]"\']*\)?\s*=>|function)|\bfunction\s+'+n+r'\s*\()([^\n]*(?:\n[^\n]*){0,6})') for n in names}
res=collections.defaultdict(lambda: collections.defaultdict(list))
files=0
def comp(p):
    r=os.path.relpath(p,root).split('/')
    return r[1]
for d,ds,fs in os.walk(root):
    ds[:]=[x for x in ds if x not in('target','node_modules','libs','.git','test','dist')]
    for f in fs:
        if not f.endswith(('.js','.xml','.qvue','.fancy')) : continue
        p=os.path.join(d,f)
        try:s=open(p,encoding='utf8').read()
        except: continue
        files+=1
        for n,r in rx.items():
            for m in r.finditer(s):
                body=m.group(1)
                # normalise one-liner
                ln=s[:m.start()].count('\n')+1
                kind=f.rsplit('.',1)[1]
                res[n][comp(p)].append((os.path.relpath(p,root),ln,kind,body))
json.dump(res,open(sys.argv[1],'w'))
print(files)
for n in sorted(names,key=lambda n:-sum(len({x[0] for x in v}) for v in res[n].values())):
    print(n,'files',sum(len({x[0] for x in v}) for v in res[n].values()),'defs',sum(len(v) for v in res[n].values()),{c:len({x[0] for x in v}) for c,v in res[n].items()})
