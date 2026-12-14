"""Build target/data-model/java (source.dump, source.json), the empty Java schema, from the entity definitions of a
Java Moqui checkout: JavaSchema.py ../moqui"""
import glob,hashlib,json,os,re,shutil,socket,subprocess,sys,tempfile,time
import xml.etree.ElementTree as ET
from pathlib import Path
R=Path.cwd(); J=str(Path(sys.argv[1]).resolve())+'/'
os.umask(0o077)
pg,=(R/'runtime/install/postgres').glob('*/bin/initdb'); pg=pg.parent
T={'id':'varchar(40)','id-long':'varchar(255)','date':'date','time':'time','date-time':'timestamp','number-integer':'numeric(20,0)','number-decimal':'numeric(26,6)','number-float':'float8','currency-amount':'numeric(24,4)','currency-precise':'numeric(25,5)','text-indicator':'char(1)','text-short':'varchar(63)','text-medium':'text','text-intermediate':'text','text-long':'text','text-very-long':'text','text-fts':'text','binary-very-long':'bytea'}
E={}; X=[]
us=lambda n:re.sub(r'(?<!^)([A-Z])',r'_\1',n).lower()
JR=Path(J)/'runtime'
for root in [J+'framework/entity',str(JR/'-'.join(('base','component')))]+[str(JR/'component'/name) for name in ('mantle-udm','mantle-usl')]:
    for f in sorted(glob.glob(root+'/**/*.xml',recursive=True)):
        if f.endswith('.eecas.xml') or '/build/' in f: continue
        try: r=ET.parse(f).getroot()
        except Exception: continue
        if r.tag!='entities': continue
        for e in r:
            n=(e.get('package') or e.get('package-name') or '')+'.'+(e.get('entity-name') or '')
            if e.tag=='entity': E[n]=e
            elif e.tag=='extend-entity': X.append((n,e))
for n,e in X:
    if n in E: E[n].extend(e.findall('field'))
ddl=[]
for n,e in sorted(E.items()):
    t=e.get('table-name') or us(e.get('entity-name')); cols={}; pk=[]
    for f in e.findall('field'):
        c=(f.get('column-name') or us(f.get('name'))); p=f.get('is-pk')=='true'
        if c in cols: continue
        cols[c]=T[f.get('type')]+(' NOT NULL' if p else '')
        if p: pk.append(c)
    if e.get('no-update-stamp')!='true': cols.setdefault('last_updated_stamp','timestamp')
    if pk: ddl.append(f'CREATE TABLE "{t}" ('+','.join(f'"{c}" {d}' for c,d in cols.items())+f', PRIMARY KEY ({",".join(chr(34)+c+chr(34) for c in pk)}))')
work=Path(tempfile.mkdtemp(prefix='mkjava-',dir=R/'target'))
try:
    db=work/'db'
    subprocess.run([pg/'initdb','-D',db,'-A','trust','--locale=C','-E','UTF8','-U','postgres'],stdout=subprocess.DEVNULL,check=True)
    r=subprocess.run([pg/'postgres','--single','-j','-D',db,'postgres'],input=''.join(q+';\n\n' for q in ddl),capture_output=True,text=True,check=True)
    assert 'ERROR:' not in r.stderr, [l for l in r.stderr.splitlines() if 'ERROR' in l][:5]
    with socket.socket() as s: s.bind(('127.0.0.1',0)); port=s.getsockname()[1]
    p=subprocess.Popen([pg/'postgres','-D',db,'-p',str(port),'-h','127.0.0.1','-k',''],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL); time.sleep(2)
    out=R/'target/data-model/java'; out.mkdir(parents=True,exist_ok=True)
    try: subprocess.run([pg/'pg_dump','-Fc','-h','127.0.0.1','-p',str(port),'-U','postgres','-f',out/'source.dump','postgres'],check=True)
    finally: p.terminate(); p.wait()
    (out/'source.json').write_text(json.dumps({'snapshot':hashlib.sha256((out/'source.dump').read_bytes()).hexdigest()}))
    print(len(ddl),'tables',out)
finally: shutil.rmtree(work)
