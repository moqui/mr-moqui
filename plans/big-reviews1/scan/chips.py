import re,os,collections
import sys
root=os.path.abspath('runtime/components')  # run from the repository root
rm=re.compile(r'<render-mode\b[^>]*>(.*?)</render-mode>',re.S)
tx=re.compile(r'<text\b([^>]*?)(?:/>|>(.*?)</text>)',re.S)
tot=collections.Counter();files=collections.defaultdict(set);shapes=collections.Counter();nohtml=collections.Counter();notui=collections.Counter();many=collections.Counter()
empt=collections.Counter();ef=collections.defaultdict(set)
ex=[];colorsrc=collections.Counter();rich=collections.Counter();htmlv=collections.Counter()
samples=collections.defaultdict(list)
for d,ds,fs in os.walk(root):
    ds[:]=[x for x in ds if x not in('target','node_modules','libs','.git','test','dist')]
    for f in fs:
        if not f.endswith('.xml'):continue
        p=os.path.join(d,f);s=open(p,encoding='utf8',errors='replace').read();r=os.path.relpath(p,root);c=(r.split('/')+['x'])[1]
        for m in rm.finditer(s):
            t={}
            for a,b in tx.findall(m.group(1)):
                ty=re.search(r'type="([^"]*)"',a)
                for k in (ty.group(1) if ty else 'any').split(','): t[k.strip()]=b or ''
            q=t.get('qvt','')
            ln=s[:m.start()].count('\n')+1
            tu=t.get('tui')
            if tu is not None and re.sub(r'\s|<!\[CDATA\[|\]\]>','',tu) in('','[]'): empt[c]+=1;ef[c].add(r)
            if 'q-chip' in q or 'm-chip' in q:
                tot[c]+=1;files[c].add(r)
                n=q.count('<q-chip')
                if n>1: many[c]+=1
                body=re.sub(r'\$\{.*?\}','${}',re.sub(r'\s+',' ',q.replace('<![CDATA[','').replace(']]>',''))).strip()
                shapes[body]+=1
                if len(samples[body])<2: samples[body].append(r+':'+str(ln))
                if 'html' not in t and 'any' not in t: nohtml[c]+=1
                if 'tui' not in t: notui[c]+=1
                cm=re.search(r'text-\$\{([^}]*)\}',q)
                colorsrc[cm.group(1)[:70] if cm else 'fixed/none']+=1
print('chips',sum(tot.values()),dict(tot),'files',sum(len(v) for v in files.values()),'nohtml',dict(nohtml),sum(nohtml.values()),'notui',dict(notui),'multi',dict(many))
print('empty tui',sum(empt.values()),dict(empt),'files',{k:len(v) for k,v in ef.items()})
print(len(shapes))
for b,n in shapes.most_common(22): print(n,b[:300],samples[b])
print(colorsrc.most_common(30))
