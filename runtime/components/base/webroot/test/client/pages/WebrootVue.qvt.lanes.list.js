/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Four steps in three lanes, the last one empty, and a form above them; a save waits for held[n](ok), and the list, read again, for
// load(ids, more): the steps in that order, with a new version and other values of the page; load(null) is a list that does not load.
// asked has what was read: the list's rows, or the page. With vm.merged the list is as the server writes it into a page: its rows are read
// from the page's address and then the page loads, which has a container with a form of the same name; and as the server does it gives what
// a refused form posted to the next request, so the form of a page that is that request has the old version again. With vm.only the lanes
// are the one view of that list, which loads with the page alone. begin("levels") is a page of two levels, a frame and a record in it, and
// begin("dialog") a dialog with the form and the list in it; both load at once. begin("beside") has the form on the page and the list in a
// container of it. vm.drawn has the steps in the order the page was drawn
// with, a dialog of its own for each, named by the row's number, in a list that names its key field. begin("alone") is a dialog with the lanes as its only view.
// written(more) is a page as the server writes it: made anew at each load with the rows of that moment, each with a form and a dialog named by
// its number, and a menu with a dialog that loads a screen. It has a tree (up is a row's parent) for each of vm.lists, or lanes with view: "lanes"; with deep the children of a row are
// asked for as it opens, under(id).
// The specs of the lanes and of the tree (WebrootVue.qvt.lanes, WebrootVue.qvt.tree) load this into their page after the client.
// Dialogs open at once, and the queue says that it saves at its first look, and waits 250 ms for the user to do nothing, not a second.
Quasar.QDialog.props.transitionDuration.default=0;
Object.assign(moqui.laneTimes,{SLOW:400,PAUSE:250,SOON:50});
const text='<m-text-line v-model="form.fields.note" name="note" label="Note"></m-text-line></m-form>';
const form=(name,values)=>'<m-form name="'+name+'" action="/apps/x/'+name.toLowerCase()+'" :fields-initial="'+values+'" v-slot="form">'+text;
const note=form('Note','{version:String($root.given||$root.version),note:&quot;&quot;}');
const list=(attributes)=>'<m-list-views id="Steps_views" form-name="Steps" form-location="/Items#Steps" :rows="$root.rows" :lanes="$root.lanes" '+attributes+' shown="lanes" chosen="lanes"></m-list-views>';
const views=':views="[&quot;lanes&quot;,&quot;list&quot;]" ';
const templates={
    written:'<component :is="made" :key="page"></component>',alone:'<m-dynamic-dialog id="Dialog" url="/x/Alone" open-dialog></m-dynamic-dialog>','':'<div :key="page">'+note+'<m-dynamic-container v-if="merged" id="Box" url="/x/Box"></m-dynamic-container>'+
        '<p class="drawn" data-key-fields="id"><m-dynamic-dialog v-for="(step,at) in drawn" :key="step" :id="&quot;Edit_&quot;+at" :url="&quot;/x/Edit?version=&quot;+version+&quot;&amp;id=&quot;+step" button-text="Edit"></m-dynamic-dialog></p>'+
        list(':views="only?[&quot;lanes&quot;]:[&quot;lanes&quot;,&quot;list&quot;]" :rows-url="merged&&!only?&quot;/x/Items&quot;:undefined" :reload="merged?null:reload"')+'</div>',
    levels:'<m-subscreens-active></m-subscreens-active>',dialog:'<m-dynamic-dialog id="Dialog" url="/x/Dialog" open-dialog></m-dynamic-dialog>',
    beside:'<div :key="page">'+note+'<m-dynamic-container id="Side" url="/x/Side"></m-dynamic-container></div>'};
const parts={'/x/Box':form('Note','{note:&quot;&quot;}'),'/x/Edit':form('Edit','{version:String($root.version),note:&quot;&quot;}'),'/x/Dialog':note+list(views+'rows-url="/x/Dialog"'),'/x/Side':list(views+'rows-url="/x/Side"'),'/x/Alone':list(':views="[&quot;lanes&quot;]"'),
    '/x/Frame':form('Above','{note:&quot;&quot;}')+'<m-dynamic-container id="Box" url="/x/Box?id=1&_dynamic_container_id=Box"></m-dynamic-container><m-subscreens-active></m-subscreens-active>',
    '/x/Frame/Items':note+form('Other','{note:&quot;&quot;}')+list(views+'rows-url="/x/Frame/Items"')};
const lit=(value)=>JSON.stringify(value).replace(/"/g,'&quot;');
const slot=(name)=>(row,at)=>'<template v-slot:'+(vm.view==='tree'?'tree_':'lane_')+at+'="tree">'+form(name+'_t'+at,lit({id:row.id,place:at,hash:String(vm.version),note:''})).replace(text,
    '<div class="td"><m-tree-lead :t="tree.t"></m-tree-lead>'+row.name+'<m-container-dialog id="More_t'+at+'" button-text="More"><p class="more">'+row.name+'</p></m-container-dialog><q-btn-dropdown label="Menu"><m-dynamic-dialog id="Edit_t'+at+
    '" url="/x/Edit?hash='+vm.version+'&amp;id='+row.id+'" button-text="Edit"></m-dynamic-dialog></q-btn-dropdown></div>'+
    '<div class="td">'+text.replace('</m-form>','</div></m-form>'))+'</template>';
const rowsOf=(tag,attributes,name)=>{const {rows,deep,version,view}=vm,shown=rows.filter((row)=>!deep||!row.up).map((row)=>Object.assign({kids:rows.filter((kid)=>kid.up===row.id).length},row));
    const settings={parentField:'up',keyFields:['id'],titleField:'name',laneField:'actor',columns:view==='tree'?[{fields:['name'],label:'Name'}]:[],transition:'/apps/x/move',parameters:{hash:String(version)},
        childrenUrl:deep?'/x/under':null,childCountField:deep?'kids':null};
    return '<'+tag+' '+attributes+' :rows="'+lit(shown)+'" :'+view+'="'+lit(settings)+'">'+shown.map(slot(name)).join('')+'</'+tag+'>';};
const pageNow=()=>Vue.markRaw({template:'<div>'+note+vm.lists.map((name)=>rowsOf('m-list-views','id="'+name+'_views" form-name="'+name+'" form-location="/Items#'+name+'" rows-form="'+name+
    '" :views="[&quot;'+vm.view+'&quot;,&quot;list&quot;]" rows-url="/x/Items" shown="'+vm.view+'"',name)).join('')+'</div>'});
const json={'Content-Type':'application/json'},html={'Content-Type':'text/html','X-Moqui-Qvt':'merged-fragment'};
// the descriptions of the lanes, which a list the server gave none of asks for; every other request waits
const columns=['Buyer','Seller','Bank'].map((value)=>({value,label:value==='Bank'?'The bank':value}));
const answer=(body,status,headers)=>new Response(body,{status,headers});
window.fetch=(url,init)=>{const [path,query]=String(url).split('?');
    if(path==='/listViewColumns'){if(!query){asked.push('kept');refused='';}return Promise.resolve(answer(JSON.stringify({columns}),200,json));}
    const part=parts[path.replace('.qvt','')];
    if(path==='/x/under'){const up=new URLSearchParams(query).get('up');asked.push('under '+up);return new Promise((done)=>loads.push(()=>
        done(answer(JSON.stringify(vm.rows.filter((row)=>row.up===up)),200,json))));}
    if(part&&!/moquiListRows/.test(query))return Promise.resolve(answer(part,200,html));
    if(part||path==='/x/Items.qvt'){asked.push('rows');refused='';return new Promise((done)=>loads.push(()=>
        done(answer(vm.made?rowsOf('m-list-view-rows','view="'+vm.view+'"',new URLSearchParams(query).get('moquiListRows').split('.')[0]):'<m-list-view-rows view="lanes" :rows="$root.rows" :lanes="$root.lanes"></m-list-view-rows>',200,html))));}
    const params=Object.fromEntries(new URLSearchParams(query||init&&init.body||''));sent.push({path,params});
    return new Promise((done)=>held.push((ok)=>{if(!ok&&path==='/apps/x/note')refused=params.version;
        done(ok?answer(JSON.stringify(ok===true?{}:{screenUrl:ok}),200,json):answer(JSON.stringify({errorCode:400,errors:'Not there'}),400,json));}));};
window.load=(ids,more)=>{if(ids){vm.version++;Object.assign(vm,more);vm.rows=ids.map((id)=>vm.rows.find((row)=>row.id===id));}loads.splice(0).forEach((done)=>done(!!ids));return true;};
window.look=()=>({steps:Array.from(document.querySelectorAll('[data-lane-step]'),(card)=>card.dataset.laneStep+':'+card.dataset.lane),
    lanes:Array.from(document.querySelectorAll('.m-lanes-head .m-lanes-title'),(lane)=>lane.textContent),arrows:document.querySelectorAll('.m-lanes-arrow').length,
    said:document.querySelector('.m-list-lanes [role=status]').textContent,focus:document.activeElement.dataset.laneStep||'',reloads:asked.length});
window.drag=(from,to,kind)=>{const at=(el)=>{const box=el.getBoundingClientRect();return {clientX:box.left+box.width/2,clientY:box.top+box.height/2};};
    const fire=(el,type,where)=>el.dispatchEvent(new PointerEvent(type,Object.assign({bubbles:true,cancelable:true,button:0,pointerId:1,pointerType:kind||'mouse'},where)));
    fire(from,'pointerdown',at(from));return {move:(where)=>fire(window,'pointermove',where||at(to)),up:()=>fire(window,'pointerup',at(to))};};
let app=null,apps=0,refused='';
window.begin=(kind)=>{
    if(app)app.unmount();
    Object.assign(window,{sent:[],held:[],loads:[],asked:[]});refused='';sessionStorage.clear();moqui.formsSending.clear();
    document.querySelectorAll('.q-notification').forEach((note)=>note.remove());
    // another address for each, so that none has the changes of the one before
    const at='/x/Items'+(++apps);
    app=Vue.createApp({template:templates[kind||''],data(){return {rows:[{id:'a',actor:'Buyer',name:'Asks',next:'b'},{id:'b',actor:'Seller',name:'Offers',next:'c'},
            {id:'c',actor:'Buyer',name:'Orders',next:'a,d'},{id:'d',actor:'Seller',name:'Ships',next:''}],
        appRootPath:'',moquiSessionToken:'t',loading:0,activeContainers:{},page:0,version:1,given:'',label:null,screen:null,merged:false,only:false,drawn:[],deep:false,view:'tree',lists:['Tree'],made:null,order:'Buyer,Seller,Bank',currentParameters:kind?{id:'1'}:{},currentPath:kind&&kind!=='written'?'/x/Frame/Items':at,
            currentPathList:['Frame','Items'],basePath:'/x',basePathSize:0,navMenuList:[],activeSubscreens:[]};},
        computed:{currentLinkUrl(){return '/qapps'+at;},currentSearch(){return moqui.objToSearch(this.currentParameters);},lanes(){const {version,label,screen,order}=this;return {laneField:'actor',laneOrder:order,titleField:'name',keyFields:['id'],nextField:'next',
            parameterName:'lane',transition:'/apps/x/move',linkTransition:'/apps/x/link',linkParameters:{version},linkLabelName:label,linkScreen:screen,linkScreenParameters:{version},
            createTransition:'/apps/x/create',parameters:{version},createParameters:{version}};}},
        methods:{getCsrfToken(){},addNotify(){},reload(){asked.push('list');return new Promise((done)=>loads.push(done));},addContainer(id,box){this.activeContainers[id]=box;},removeContainer(id){delete this.activeContainers[id];},
            reloadContainer(id){asked.push(id);this.activeContainers[id].reload();},addSubscreen(level){level.pathIndex=this.activeSubscreens.push(level)-1;level.loadActive();},
            setUrl(url){this.currentParameters=moqui.searchToObj(url.split('?')[1]);this.activeSubscreens.splice(1);this.activeSubscreens[0].loadActive();},
            reloadSubscreens(){asked.push('page');const given=refused;refused='';loads.push(()=>{moqui.watch.draws(this);this.given=given;this.drawn=this.drawn.length?this.rows.map((row)=>row.id):[];if(this.made)this.made=pageNow();this.page++;});}}});
    app.use(Quasar);app.config.globalProperties.moqui=moqui;Object.keys(moqui.qvt.components).forEach((name)=>app.component(name,moqui.qvt.components[name]));
    window.vm=moqui.webrootVue=app.mount('#app');return true;};
window.written=(more)=>{begin('written');Object.assign(vm,more);vm.made=pageNow();return true;};
// the rows of a list as the user sees them, each with its level, and a row that says more come
window.tree=(name)=>Array.from(document.querySelectorAll('#'+(name||'Tree')+'_views .tbody > .tr'),(row)=>(row.dataset.treeKey||row.dataset.extra)+(row.getAttribute('aria-level')||'')).join(' ');
