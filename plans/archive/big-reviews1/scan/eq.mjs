// behavioural classes of the extracted one-line helpers over a table of inputs
import fs from 'fs';
const res=JSON.parse(fs.readFileSync('scan.json','utf8'));
class Dec{constructor(v){this.v=v}toString(){return String(this.v)}toNumber(){return Number(this.v)}valueOf(){throw Error('valueOf')}compare(o){return Number(this.v)-Number(o)}}
globalThis.toDecimal=v=>{if(v instanceof Dec)return v;if(typeof v==='number'&&!Number.isNaN(v)||(typeof v==='string'&&v.trim()!==''&&!isNaN(v)))return new Dec(String(v));throw Error('toDecimal')};
const D=new Date(1709647629123);
const inputs={null:null,undef:undefined,empty:'',space:' ',pad:' a ',nulltext:'null',zero:0,one:1,false:false,true:true,ttrue:'true',TRUE:'TRUE',Y:'Y',y:'y',yes:'yes',on:'on',t1:'1',epoch:'1709647629000',iso:'2026-01-02T03:04:05Z',day:'2026-01-02',local:'2026-01-02 03:04:05',bad:'xyz',neg:'-5',dec:new Dec('1.50'),date:D};
const sh=v=>v===null?'null':v===undefined?'undef':v instanceof Dec?'D'+v.v:v instanceof Date?'Date':typeof v==='string'?JSON.stringify(v):Number.isNaN(v)?'NaN':String(v);
for(const n of process.argv.slice(2)){
 const cls=new Map();let bad=0;
 for(const [c,l] of Object.entries(res[n])) for(const [p,ln,k,b] of l){
  let src=b,f=null;
  const lines=b.split('\n');
  for(let i=1;i<=lines.length&&!f;i++){const t=lines.slice(0,i).join('\n').trim().replace(/[;,]$/,'');
   try{f=new Function('blank','text','dec','number','ms','ec','policy','lib','return ('+t+')')
      (v=>v==null||String(v).trim()==='',v=>String(v??'').trim(),v=>toDecimal(v==null||v===''?0:v),v=>v==null||v===''?0:Number(String(v)),v=>v==null||v===''?null:v instanceof Date?v.getTime():/^-?\d+$/.test(String(v))?Number(v):Date.parse(String(v)),{user:{timestampMillis:v=>v==null||v===''?null:'TSM'}},{},{});
      if(i<lines.length&&/^\s*[?:.&|]/.test(lines[i])){f=null}}catch(e){f=null}}
  if(typeof f!=='function'){bad++;continue}
  const out=Object.entries(inputs).map(([k,v])=>{try{return k+'='+sh(f(v))}catch(e){return k+'=THROW'}}).join(' ');
  if(!cls.has(out))cls.set(out,[]);cls.get(out).push(p+':'+ln);
 }
 console.log('=====',n,'classes',cls.size,'unparsed',bad);
 for(const [o,l] of [...cls].sort((a,b)=>b[1].length-a[1].length).slice(0,9)) console.log(l.length,o,'|',l[0]);
}
