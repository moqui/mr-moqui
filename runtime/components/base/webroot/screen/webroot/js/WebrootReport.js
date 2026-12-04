/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/* Reporting widgets use server-computed frames. Render functions also run on the compiler-free Vue build. */
(function (root) {
    "use strict";
    const moqui = root.moqui;
    const report = moqui.report = {};
    // The route of System › Monitor, where a trace opens.
    const MONITOR_PATH = "/apps/system/Monitor";
    const finite = (v) => v !== null && v !== undefined && v !== "" && Number.isFinite(Number(v));
    // Opt in only the native elements created by this renderer. Embedded Quasar/Markdown controls keep their own styles.
    const nativeTags = new Set(["button", "input", "select", "textarea", "summary"]);
    function reportElement(tag, props, children) {
        const marker = nativeTags.has(tag) ? "m-report-native" : tag === "label" ? "m-report-label" : null;
        if (!marker) return root.Vue.h(...arguments);
        if (arguments.length === 2 && (typeof props !== "object" || Array.isArray(props) || root.Vue.isVNode(props))) {
            children = props; props = null;
        }
        return root.Vue.h(tag, Object.assign({}, props, { class: [props && props.class, marker] }), children);
    }
    // Text in the viewer's language from the loaded catalog (MoquiL10n.js), else as written; looked up when drawn, since the
    // catalog may load after this file. `{0}`, `{1}` are filled from the arguments.
    const T = report.t = (text, ...args) => {
        const localized = moqui.l10n && typeof moqui.l10n.localize === "function" ? moqui.l10n.localize(String(text)) : String(text);
        return args.reduce((out, arg, at) => out.split("{" + at + "}").join(String(arg)), localized);
    };
    report.fields = (frame) => (frame && Array.isArray(frame.fields) ? frame.fields : []);
    report.numericField = field => ["number", "integer"].includes(field.type || field.kind);
    report.configuredFields = (frame, panel) => report.fields(frame).map((field) => {
        let result = Object.assign({}, panel && panel.fieldConfig && panel.fieldConfig.defaults || {}, field);
        for (const override of panel && panel.fieldConfig && panel.fieldConfig.overrides || []) {
            const match = override.match || {};
            let matches = match.name ? field.name === match.name : match.type ? field.type === match.type : false;
            if (match.regex && String(match.regex).length <= 256) { try { matches = new RegExp(match.regex).test(field.name); } catch (_) { matches = false; } }
            if (matches) result = Object.assign(result, override.config || {});
        }
        return result;
    });
    report.rows = (frame) => {
        const fields = report.fields(frame);
        const count = fields.reduce((n, field) => Math.max(n, (field.values || []).length), 0);
        return Array.from({ length: count }, (_, at) => fields.map((field) => (field.values || [])[at] ?? null));
    };
    // The value mapping of a field's config (a panel's mappings) that `value` matches: an exact value, or a range.
    report.mapping = (value, config) => (config.mappings || []).find((mapping) => (mapping.value !== undefined && String(mapping.value) === String(value)) ||
        (finite(value) && mapping.from !== undefined && Number(value) >= mapping.from && Number(value) <= mapping.to));
    report.format = (value, field) => {
        const config = Object.assign({}, field || {}, field && field.config || {});
        if (value === null || value === undefined) return config.noValue || "—";
        const mapping = report.mapping(value, config);
        if (mapping) return mapping.text;
        if (config.type === "time" || config.kind === "time") {
            const date = new Date(/^\d+$/.test(String(value)) ? Number(value) : value);
            return Number.isNaN(date.getTime()) ? String(value) : date.toLocaleString();
        }
        if (!finite(value) || (config.type && !["number", "integer"].includes(config.type))) return String(value);
        let n = Number(value), suffix = "";
        if (config.unit === "duration" || config.unit === "ns") { n /= 1e6; suffix = " ms"; }
        else if (config.unit === "s") suffix = " s";
        else if (config.unit === "ms") suffix = " ms";
        else if (config.unit === "percent" || config.unit === "%") suffix = "%";
        else if (config.unit === "percentunit") { n *= 100; suffix = "%"; }
        else if (config.unit === "bytes") {
            const units = [" B", " KiB", " MiB", " GiB", " TiB"];
            let at = 0;
            while (Math.abs(n) >= 1024 && at < units.length - 1) { n /= 1024; at++; }
            suffix = units[at];
        }
        if (/^(currency:)?[A-Z]{3}$/.test(config.unit || "")) {
            const currency = config.unit.replace(/^currency:/, "");
            try { return n.toLocaleString(undefined, { style: "currency", currency, maximumFractionDigits: config.decimals ?? 2 }); } catch (_) { /* unknown unit remains a number */ }
        }
        const decimals = Math.min(12, Math.max(0, config.decimals ?? (Number.isInteger(n) ? 0 : 2)));
        return n.toLocaleString(undefined, { minimumFractionDigits: decimals, maximumFractionDigits: decimals }) + suffix;
    };
    report.csv = (frame) => {
        // Spreadsheet programs interpret these prefixes even in quoted CSV cells.
        const cell = (value, field) => {
            let text = value === null || value === undefined ? "" : String(value);
            const numeric = field && field.type === "number" && /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i.test(text);
            if (typeof value === "string" && !numeric && /^[=+@\-\t\r]/.test(text)) text = "'" + text;
            return '"' + text.replace(/"/g, '""') + '"';
        };
        const fields = report.fields(frame);
        return [fields.map((field) => cell(field.name)).join(","), ...report.rows(frame).map((row) => row.map((value, at) => cell(value, fields[at])).join(","))].join("\r\n");
    };
    report.color = (at) => {
        const names = ["primary", "positive", "warning", "info", "negative", "secondary", "accent"];
        const name = names[at % names.length];
        return root.getComputedStyle && root.document ? root.getComputedStyle(root.document.body || root.document.documentElement).getPropertyValue("--q-" + name).trim() || name : name;
    };
    report.annotationPositions = (frame, annotations) => {
        const field = report.fields(frame).find((item) => item.type === "time" || ["time", "timestamp", "bucket_start", "start"].includes(item.name));
        if (!field) return [];
        const stamp = (value) => /^\d+$/.test(String(value)) ? Number(value) : Date.parse(value);
        const times = (field.values || []).map(stamp);
        const index = (at) => {
            if (!Number.isFinite(at) || !times.length || at < times[0] || at > times[times.length - 1]) return null;
            let low = 0, high = times.length - 1;
            while (low < high) { const mid = Math.floor((low + high) / 2); if (times[mid] < at) low = mid + 1; else high = mid; }
            return low;
        };
        return (annotations || []).slice(0, 200).map((annotation) => ({ annotation, start: index(stamp(annotation.time)), end: annotation.time_end ? index(stamp(annotation.time_end)) : null }))
            .filter((item) => item.start !== null);
    };
    const syncCharts=new Map();
    report.shiftRange=(range,key)=>{
        const from=Date.parse(range && range.from),thru=Date.parse(range && range.thru),width=thru-from;
        if (!Number.isFinite(width) || width<=0)return null;
        const offsets=key==='-'?[-width/2,width/2]:key==='ArrowLeft'?[-width,-width]:key==='ArrowRight'?[width,width]:null;
        return offsets?{from:new Date(from+offsets[0]).toISOString(),thru:new Date(thru+offsets[1]).toISOString()}:null;
    };
    report.chartSync = {
        group(name){if(!syncCharts.has(name))syncCharts.set(name,new Set());return syncCharts.get(name);},
        clear(name){for(const chart of this.group(name)){chart.$reportCursor=null;chart.setActiveElements([]);if(chart.tooltip)chart.tooltip.setActiveElements([],{x:0,y:0});chart.draw();}},
        zoom(name,from,thru,origin){for(const chart of this.group(name)){const values=chart.$reportValues || [];if(!values.length)continue;const a=report.nearest(values,from),b=report.nearest(values,thru);chart.options.scales.x.min=Math.min(a,b);chart.options.scales.x.max=Math.max(a,b);chart.update('none');}
            if(origin && Number.isFinite(from) && Number.isFinite(thru) && thru>from)root.document.dispatchEvent(new root.CustomEvent('moqui-report-range',{detail:{group:name,from:new Date(from).toISOString(),thru:new Date(thru).toISOString()}}));},
        reset(name){for(const chart of this.group(name)){delete chart.options.scales.x.min;delete chart.options.scales.x.max;chart.update('none');}}
    };
    report.timeValue=value=>typeof value==='number'||/^\d+$/.test(String(value))?Number(value):Date.parse(value);
    report.nearest=(values,value)=>{let best=0,distance=Infinity;values.forEach((item,at)=>{const d=typeof item==='number' && typeof value==='number'?Math.abs(item-value):String(item)===String(value)?0:Infinity;if(d<distance){best=at;distance=d;}});return best;};
    report.syncPlugin=(frame,group)=>{
        const fields=report.fields(frame),field=fields.find(item=>item.type==='time') || fields.find(item=>!report.isMetadata(item) && item.type!=='number') || fields[0];
        const isTime=field && (field.type==='time'||['time','timestamp','bucket_start'].includes(field.name));
        const values=(field && field.values || []).map(value=>isTime?report.timeValue(value):value);
        return {id:'moquiReportSync',afterInit(chart){chart.$reportValues=values;report.chartSync.group(group).add(chart);},afterDestroy(chart){report.chartSync.group(group).delete(chart);if(!report.chartSync.group(group).size)syncCharts.delete(group);},
            afterEvent(chart,args){const event=args.event,scale=chart.scales.x;if(!scale || !values.length)return;const at=Math.max(0,Math.min(values.length-1,Math.round(scale.getValueForPixel(event.x))));
                if(event.type==='mouseout'){report.chartSync.clear(group);return;}
                if(event.type==='mousedown'||event.type==='touchstart'){chart.$reportDrag={at,x:event.x};return;}
                if(event.type==='dblclick'){report.chartSync.reset(group);return;}
                if(event.type==='mouseup'||event.type==='touchend'){const start=chart.$reportDrag;chart.$reportDrag=null;if(isTime && start && Math.abs(start.x-event.x)>4){const from=Math.min(values[start.at],values[at]),thru=Math.max(values[start.at],values[at]);if(thru>from){chart.$reportSuppressClick=true;report.chartSync.zoom(group,from,thru,chart);}}return;}
                if(event.type!=='mousemove'&&event.type!=='touchmove')return;
                for(const other of report.chartSync.group(group)){const index=report.nearest(other.$reportValues || [],values[at]),active=other.data.datasets.map((_,datasetIndex)=>({datasetIndex,index}));other.$reportCursor=index;other.setActiveElements(active);if(other.tooltip)other.tooltip.setActiveElements(active,{x:other.scales.x.getPixelForValue(index),y:other.chartArea.top});if(other!==chart)other.draw();}args.changed=true;
            },afterDraw(chart){if(chart.$reportCursor==null||!chart.scales.x||!chart.chartArea)return;const x=chart.scales.x.getPixelForValue(chart.$reportCursor),area=chart.chartArea;if(x<area.left||x>area.right)return;const ctx=chart.ctx;ctx.save();ctx.strokeStyle=report.color(3);ctx.setLineDash([4,3]);ctx.beginPath();ctx.moveTo(x,area.top);ctx.lineTo(x,area.bottom);ctx.stroke();ctx.restore();}
        };
    };

    report.isMetadata=(field,role)=>["partial","__subtotal","__level"].includes(field.name) || !role && !field.role && !field.config?.role && !field.config?.bucket && (field.type || field.kind)==='boolean' && /^(?:missing|other)(?:\.\d+)?$/.test(field.name);
    // A cell's text: a bucket's label, else the row's own text when the field has one per row (the server's `texts`, a
    // CalcGrid range's cells as their number formats show them) and the panel neither maps the value nor sets the field's
    // unit or decimals, else the value formatted, in its row's own unit when the field has one per row (the server's
    // `units`, from a dataset field's unitField such as currencyUomId).
    report.cellText=(value,field,row)=>{const config=field && field.config || {},bucket=config.bucket;if(bucket && bucket.labels && bucket.labels[row]!=null)return String(bucket.labels[row]);
        const texts=config.texts,own=field && (field.unit ?? config.unit)===config.unit && (field.decimals ?? config.decimals)===config.decimals;
        if(own && value!=null && Array.isArray(texts) && typeof texts[row]==='string' && !report.mapping(value,Object.assign({},config,field)))return texts[row];
        const units=config.units || field && field.units,unit=Array.isArray(units)?units[row]:null;
        return report.format(value,unit?Object.assign({},field,{unit,config:Object.assign({},config,{unit})}):field);};
    report.bucketPill=(frame,panel,fieldIndex,rowIndex,negated)=>{
        const field=report.fields(frame)[fieldIndex];if(!field || report.isMetadata(field))return null;
        const bucket=field.config && field.config.bucket;
        if(bucket && bucket.filters && bucket.filters[rowIndex])return {datasetId:bucket.datasetId,query:JSON.parse(JSON.stringify(bucket.filters[rowIndex])),label:(bucket.labels && bucket.labels[rowIndex]) || field.name+': '+report.format((field.values || [])[rowIndex],field),negated:!!negated,disabled:false,pinned:false};
        const queries=panel && panel.queries || [],query=queries.length===1?queries[0]:null,value=(field.values || [])[rowIndex];
        if(!query || query.mode!=='documents' || value && typeof value==='object')return null;
        const name=field.name==='_type'?'_document':field.name;
        return {datasetId:query.datasetId,query:{field:{name,op:value==null?'exists':'eq',...(value==null?{}:{value})}},label:field.name+': '+report.format(value,field),negated:value==null?!negated:!!negated,disabled:false,pinned:false};
    };
    // The shell the page is in (/qapps or /apps). Pages open in it; transition requests keep the server's /apps path.
    report.appRoot=href=>/^\/qapps(?=\/|$)/.test(new root.URL(href || root.location.href).pathname)?'/qapps':'/apps';
    report.appPath=(path,href)=>/^\/apps(?=[/?]|$)/.test(String(path || ''))?report.appRoot(href)+String(path).slice(5):String(path || '');
    // A report screen where the app that renders the dashboard mounts it: its appLinks (Dashboard.xml, on a dashboard or a standalone
    // panel) map definition, panel, explore, alertRule and dashboard to server paths, and a link it leaves out or sets to null is not
    // offered (""). Without appLinks it is Tools' Dashboards screen. serverLink keeps the server path for transition requests;
    // appLink is the page to open, in the shell the page is in.
    report.serverLink=(links,key,tools)=>{if(!links || typeof links!=='object')return '/apps/dashboards/'+tools;const path=links[key];return typeof path==='string' && /^\/(?!\/)[^?#]*$/.test(path)?path:'';};
    report.appLink=(links,key,tools,href)=>{const path=report.serverLink(links,key,tools);return path?report.appPath(path,href):'';};
    // The dashboard of a single-panel view (panelId) with all its panels.
    report.allPanelsUrl=href=>{const url=new root.URL(href || root.location.href);url.searchParams.delete('panelId');return url.href;};
    report.filterUrl=(pill,options,href)=>{const url=new root.URL(href || root.location.href),pills=report.parsePills(options && options.filters || url.searchParams.get('filtersJson'));
        if(pills.length>=32)throw new Error('At most 32 filters');
        if(!pills.some(item=>JSON.stringify([item.datasetId,item.query,!!item.negated])===JSON.stringify([pill.datasetId,pill.query,!!pill.negated])))pills.push(pill);
        // outside a dashboard the filter opens Explore: the app's (appLinks), or the Explore page it is on
        if(!(options && options.dashboardId)){const explore=options && options.appLinks?report.appLink(options.appLinks,'explore','Explore',url.href):/\/Explore$/.test(url.pathname)?url.pathname:report.appLink(null,'explore','Explore',url.href);
            if(!explore)throw new Error('Explore is not available here');url.pathname=explore;url.searchParams.set('datasetId',pill.datasetId);}
        url.searchParams.set('filtersJson',JSON.stringify(pills));url.searchParams.delete('cursor');url.searchParams.delete('pageIndex');
        if(options && options.range){for(const key of ['from','thru'])if(options.range[key])url.searchParams.set(key,options.range[key]);}
        return url.href;
    };
    report.aggregationRoles=panel=>{const roles={};const visit=query=>{for(const aggregation of query.aggregations || [])roles[aggregation.id]=aggregation.role;for(const child of query.queries || [])visit(child);};for(const query of panel && panel.queries || [])visit(query);return roles;};
    report.seriesIndexes=(fields,panel,x)=>{const roles=report.aggregationRoles(panel),documents=(panel && panel.queries || []).some(query=>query.mode==='documents');return fields.map((field,at)=>({field,at})).filter(({field,at})=>at!==x && !report.isMetadata(field,roles[field.name]) && (['series','split-series','splitSeries','splitRows','splitChart'].includes(field.role || field.config && field.config.role || roles[field.name]) || field.config && field.config.bucket || !documents && !report.numericField(field))).map(item=>item.at);};
    // Only the axis is abbreviated: full labels remain the tooltip titles and values keep their exact filter/zoom meaning.
    // Bucket display labels carry the server's zone; ordinary time fields already display in the browser's local zone.
    const timeAxis = (coordinates, field) => {
        if ((field?.type || field?.kind) !== 'time' || !coordinates.length) return {};
        const bucketLabels = Array.isArray(field.config?.bucket?.labels), pad = value => String(value).padStart(2, '0');
        if (!bucketLabels && (field.config?.mappings || field.mappings || []).length) return {};
        const parts = coordinates.map(point => {
            if (bucketLabels) {
                const match = /^(\d{4})-(\d\d)-(\d\d)[T ](\d\d):(\d\d):(\d\d)(?:\.(\d+))?(Z|[+-]\d\d:?\d\d)$/.exec(point.label);
                const at = Date.parse(point.label);
                // Explicit custom bucket labels are already presentation, not timestamps to reinterpret.
                if (!match || !Number.isFinite(at)) return null;
                const zone = match[8] === 'Z' ? 'UTC' : 'UTC' + match[8].replace(/^([+-]\d\d)(\d\d)$/, '$1:$2');
                return {date:match[1]+'-'+match[2]+'-'+match[3], year:match[1], clock:match[4]+':'+match[5],
                    seconds:match[6], fraction:(match[7] || '').replace(/0+$/, ''), zone, at};
            }
            const date = new Date(/^\d+$/.test(String(point.value)) ? Number(point.value) : point.value), at = date.getTime();
            if (point.value == null || !Number.isFinite(at)) return null;
            const offset = -date.getTimezoneOffset(), zone = offset === 0 ? 'UTC' : 'UTC'+(offset<0?'-':'+')+pad(Math.floor(Math.abs(offset)/60))+':'+pad(Math.abs(offset)%60);
            return {date:date.getFullYear()+'-'+pad(date.getMonth()+1)+'-'+pad(date.getDate()), year:String(date.getFullYear()),
                clock:pad(date.getHours())+':'+pad(date.getMinutes()), seconds:pad(date.getSeconds()),
                fraction:String(date.getMilliseconds()).padStart(3,'0').replace(/0+$/, ''), zone, at};
        });
        if (parts.some(part => !part)) return {};
        const days = new Set(parts.map(part=>part.date)), years = new Set(parts.map(part=>part.year)), zones = new Set(parts.map(part=>part.zone));
        const times = Array.from(new Set(parts.map(part=>part.at))).sort((a,b)=>a-b);
        let step = Infinity;
        for (let at=1;at<times.length;at++) step = Math.min(step,times[at]-times[at-1]);
        const showDate = days.size>1, showTime = !showDate || step<86400000;
        const showSeconds = step<60000 || parts.some(part=>part.seconds!=='00' || part.fraction);
        const fractions = Math.max(...parts.map(part=>part.fraction.length));
        const labels = parts.map(part => {
            const date = years.size>1 ? part.date : part.date.slice(5);
            const clock = part.clock+(showSeconds?':'+part.seconds:'')+(fractions?'.'+part.fraction.padEnd(fractions,'0'):'');
            const zone = zones.size>1 ? ' '+part.zone.replace(/^UTC(?=[+-])/, '') : '';
            return showDate ? (showTime ? [date,clock+zone] : date+zone) : clock+zone;
        });
        const context = !showDate ? parts[0].date : years.size===1 ? parts[0].year : '';
        return {ticks:{maxRotation:0,autoSkip:true,callback:value=>labels[value] ?? coordinates[value]?.label ?? ''},
            title:{display:true,text:[context,zones.size===1?parts[0].zone:T('UTC offsets')].filter(Boolean).join(' · ')}};
    };
    report.chart = (frame, panel, onFilter) => {
        panel=panel || {};
        const fields=report.configuredFields(frame,panel),rows=report.rows(frame),roles=report.aggregationRoles(panel);
        let x=fields.findIndex(field=>(field.type || field.kind)==='time');
        if(x<0)x=fields.findIndex(field=>!report.isMetadata(field,roles[field.name]) && ((field.role || field.config && field.config.role || roles[field.name])==='x-axis' || field.config && field.config.bucket && !['series','split-series','splitSeries','splitRows','splitChart'].includes(roles[field.name])));
        if(x<0)x=fields.findIndex(field=>!report.isMetadata(field,roles[field.name]) && !report.numericField(field));
        const split=report.seriesIndexes(fields,panel,x),numeric=fields.map((field,at)=>({field,at})).filter(({field,at})=>at!==x && !split.includes(at) && !report.isMetadata(field,roles[field.name]) && !field.hidden && report.numericField(field));
        const coordinates=[],coordinateKeys=new Map(),groups=new Map();
        rows.forEach((row,rowIndex)=>{
            const groupKey=JSON.stringify(split.map(at=>row[at])),rawKey=x<0?String(rowIndex):JSON.stringify(row[x]);let group=groups.get(groupKey);
            const hasSeries=split.every(at=>!fields[at].config?.bucket) || split.some(at=>row[at]!=null || fields[at].config && fields[at].config.bucket && fields[at].config.bucket.filters && fields[at].config.bucket.filters[rowIndex]);
            if(!group){group={label:split.map(at=>(fields[at].displayName || fields[at].name)+'='+report.cellText(row[at],fields[at],rowIndex)).join(' · '),points:[],occurrences:new Map()};if(!split.length || hasSeries)groups.set(groupKey,group);}
            const occurrence=group.occurrences.get(rawKey) || 0;group.occurrences.set(rawKey,occurrence+1);const key=split.length?rawKey+'#'+occurrence:String(rowIndex);
            if(!coordinateKeys.has(key)){coordinateKeys.set(key,coordinates.length);coordinates.push({key,value:x<0?rowIndex+1:row[x],label:x<0?String(rowIndex+1):report.cellText(row[x],fields[x],rowIndex)});}
            if(!split.length || hasSeries)group.points.push({key,rowIndex});
        });
        if((fields[x]?.type || fields[x]?.kind)==='time' && split.length)coordinates.sort((a,b)=>report.timeValue(a.value)-report.timeValue(b.value));
        const positions=new Map(coordinates.map((point,at)=>[point.key,at])),datasets=[];
        const visual=panel.visualization || panel.type || 'timeSeries',type=['pie','donut'].includes(visual)?(visual==='donut'?'doughnut':'pie'):visual==='bar'?'bar':'line';
        // a bar panel's bars across (horizontal: a CalcGrid bar chart's), its categories down the side and its values along the bottom
        const across=visual==='bar' && panel.horizontal===true;
        numeric.forEach(({field,at},metricIndex)=>{for(const group of groups.values()){
            const values=coordinates.map(()=>null),sourceRows=coordinates.map(()=>null);for(const point of group.points){const position=positions.get(point.key);values[position]=finite(rows[point.rowIndex][at])?Number(rows[point.rowIndex][at]):null;sourceRows[position]=point.rowIndex;}
            const index=datasets.length;datasets.push({label:(field.displayName || field.name)+(group.label?' · '+group.label:''),data:values,_reportRows:sourceRows,_reportField:field,borderColor:report.color(index),backgroundColor:['pie','donut'].includes(visual)?coordinates.map((_,at)=>report.color(at)):field.thresholds?values.map(value=>report.thresholdColor(value,field) || report.color(index)):report.color(index),fill:visual==='area',spanGaps:false,tension:0,pointRadius:1,yAxisID:metricIndex>0 && panel.secondAxis && !across?'y1':'y'});
        }});
        const plotFrame={fields:[Object.assign({},fields[x] || {name:'row',type:'number'},{values:coordinates.map(point=>point.value)})]},annotations=report.annotationPositions(plotFrame,panel.annotations),sync=panel.syncGroup && !['pie','donut'].includes(visual)?[report.syncPlugin(plotFrame,panel.syncGroup)]:[];
        return { type, plugins: annotations.length ? [{ id: "moquiAnnotations", afterDraw(chart) {
            const scale = chart.scales.x, area = chart.chartArea, ctx = chart.ctx;
            if (!scale || !area) return;
            ctx.save(); ctx.beginPath(); ctx.rect(area.left, area.top, area.right - area.left, area.bottom - area.top); ctx.clip();
            for (const marker of annotations) {
                const left = scale.getPixelForValue(marker.start), right = marker.end === null ? null : scale.getPixelForValue(marker.end);
                ctx.fillStyle = report.color(2); ctx.strokeStyle = report.color(2);
                if (right !== null) { ctx.globalAlpha = 0.12; ctx.fillRect(left, area.top, Math.max(1, right - left), area.bottom - area.top); }
                ctx.globalAlpha = 0.8; ctx.beginPath(); ctx.moveTo(left, area.top); ctx.lineTo(left, area.bottom); ctx.stroke();
            }
            ctx.restore();
        } },...sync] : sync, data:{labels:coordinates.map(point=>point.label),datasets},options:{animation:false,responsive:true,maintainAspectRatio:false,
            onClick(event,elements,chart){if(event.type && event.type!=='click' && event.type!=='contextmenu')return;if(chart && chart.$reportSuppressClick){chart.$reportSuppressClick=false;return;}if(!onFilter || !elements.length)return;const hit=elements[0],row=datasets[hit.datasetIndex || 0]?._reportRows[hit.index];if(row==null)return;const pills=[x,...split].map(at=>report.bucketPill(frame,panel,at,row,false)).filter(Boolean);if(!pills.length)return;const pill=pills[0],queries=[];for(const item of pills)if(item.datasetId===pill.datasetId && !queries.some(query=>JSON.stringify(query)===JSON.stringify(item.query)))queries.push(item.query);pill.query=queries.length===1?queries[0]:{bool:{all:queries}};pill.negated=!!((event.native || event).shiftKey);onFilter(pill);},
            events:['click','mousemove','mouseout','mousedown','mouseup','touchstart','touchmove','touchend','dblclick'],interaction:{mode:'index',intersect:false},
            plugins:{tooltip:{callbacks:{label:context=>context.dataset.label+': '+report.format(context.raw,context.dataset._reportField || {})}}},
            ...(across?{indexAxis:'y'}:{}),
            scales:['pie','donut'].includes(visual)?undefined:across?{y:{stacked:!!panel.stacked,...timeAxis(coordinates,fields[x])},x:{stacked:!!panel.stacked,ticks:{callback:value=>report.format(value,numeric[0] && numeric[0].field || {})}}}:
                {x:{stacked:!!panel.stacked,...timeAxis(coordinates,fields[x])},y:{stacked:!!panel.stacked,ticks:{callback:value=>report.format(value,numeric[0] && numeric[0].field || {})}},...(panel.secondAxis?{y1:{position:'right',grid:{drawOnChartArea:false},ticks:{callback:value=>report.format(value,numeric[1] && numeric[1].field || {})}}}:{})}}};
    };
    // An LLM call's model and token use from its OTel gen_ai.* attributes, for the waterfall and the AI screen.
    report.genAiLabel = (span) => {
        const value = (key) => span[key] !== undefined ? span[key] : (span.attributes || {})[key];
        const input = value("gen_ai.usage.input_tokens"), output = value("gen_ai.usage.output_tokens");
        if (input == null && output == null) return "";
        const model = value("gen_ai.response.model") || value("gen_ai.request.model") || "";
        return (model ? model + " · " : "") + (input == null ? "?" : input) + " → " + (output == null ? "?" : output) + " tokens";
    };
    // Searchable attributes may also be retained in the original OTel attributes object. Read either shape without
    // changing the source span; the raw disclosure remains an exact view of the document supplied to this widget.
    report.spanSummary = (span) => {
        const value = (key) => span[key] !== undefined ? span[key] : (span.attributes || {})[key];
        const first = (...keys) => keys.map(value).find((item) => item !== undefined && item !== null && item !== "");
        let start = value("start");
        if (value("start_nano") !== undefined && value("start_nano") !== null) {
            try { start = Number(BigInt(String(value("start_nano"))) / 1000000n); } catch (_) { /* use start when nanos are malformed */ }
        }
        return { status: first("status_code") || "UNSET", httpStatus: first("http.response.status_code", "http.status_code"),
            method: first("http.request.method", "http.method"), route: first("url.path", "http.route"), start,
            error: first("exception.message", "status_message") };
    };
    report.waterfall = (spans) => {
        spans = (spans || []).map((span) => span.body || span);
        if (!spans.length) return [];
        // Subtract epoch nanoseconds before converting to a plotting coordinate. Decimal strings retain ns precision.
        const ns = (v) => { try { return BigInt(String(v || 0).split(".")[0]); } catch (_) { return 0n; } };
        const start = (span) => span.start_nano !== undefined ? ns(span.start_nano) : ns(span.start) * 1000000n;
        const first = spans.reduce((a, span) => start(span) < a ? start(span) : a, start(spans[0]));
        const last = spans.reduce((a, span) => start(span) + ns(span.duration_nano) > a ? start(span) + ns(span.duration_nano) : a, first);
        const duration = Number(last - first) || 1;
        const byId = new Map(spans.map((span) => [span.span_id, span]));
        const depth = (span) => {
            const seen = new Set([span.span_id]); let n = 0, parent = span.parent_span_id;
            while (parent && byId.has(parent) && !seen.has(parent) && n < 64) { seen.add(parent); n++; parent = byId.get(parent).parent_span_id; }
            return n;
        };
        return spans.slice().sort((a, b) => start(a) < start(b) ? -1 : start(a) > start(b) ? 1 : String(a.span_id).localeCompare(String(b.span_id))).map((span) => ({
            span, depth: depth(span), left: 100 * Number(start(span) - first) / duration,
            width: Math.min(100, Math.max(0.3, 100 * Number(ns(span.duration_nano)) / duration)), duration: Number(ns(span.duration_nano)) / 1e6,
            missingParent: !!span.parent_span_id && !/^0+$/.test(span.parent_span_id) && !byId.has(span.parent_span_id) }));
    };
    report.safeLink = (url) => typeof url === "string" && (url.startsWith("/") && !url.startsWith("//") || /^https?:\/\//i.test(url)) ? url : "";
    // ${value}, ${field} of the row, and ${__from} / ${__thru}, the panel's time range, so a drill-down keeps it.
    report.dataLink = (url, value, row, range) => report.safeLink(String(url || "").replace(/\$\{([^}]+)\}/g, (_, name) => encodeURIComponent(
        name === "value" ? value ?? "" : name === "__from" ? (range && range.from) ?? "" : name === "__thru" ? (range && range.thru) ?? "" : row[name] ?? "")));
    report.thresholdColor = (value, field) => {
        if (!finite(value)) return "";
        let color = "";
        let n = Number(value);
        if (field.thresholdMode === "percent") n = 100 * (n - (field.min ?? 0)) / ((field.max ?? 100) - (field.min ?? 0) || 1);
        for (const threshold of field.thresholds || []) if (threshold.value == null || n >= threshold.value) {
            color = /^(primary|secondary|accent|positive|negative|warning|info)$/.test(threshold.color) ? "var(--q-" + threshold.color + ")" : /^#[0-9a-f]{3,8}$/i.test(threshold.color || "") ? threshold.color : "";
        }
        return color;
    };
    // the path of a sparkline, in a 100 by 24 box: MoquiLib.js has it, for the number card too
    report.sparkline = (values) => moqui.sparklinePath(values);
    // A calculation over a field's values, as the server's reduce does: sum, mean, min, max, count, first, last, delta, pNN.
    report.reduce = (values, calculation) => {
        const all = values || [], nums = all.filter(finite).map(Number);
        if (calculation === "count") return all.filter((value) => value != null).length;
        if (calculation === "last") { for (let at = all.length - 1; at >= 0; at--) if (all[at] != null) return all[at]; return null; }
        if (calculation === "first") return all.find((value) => value != null) ?? null;
        if (!nums.length) return null;
        if (calculation === "sum") return nums.reduce((a, b) => a + b, 0);
        if (calculation === "mean" || calculation === "avg") return nums.reduce((a, b) => a + b, 0) / nums.length;
        if (calculation === "min") return Math.min(...nums);
        if (calculation === "max") return Math.max(...nums);
        if (calculation === "delta") return nums[nums.length - 1] - nums[0];
        const p = /^p(\d+(?:\.\d+)?)$/.exec(calculation || "");
        if (!p || Number(p[1]) > 100) return null;
        const sorted = nums.slice().sort((a, b) => a - b), position = Number(p[1]) / 100 * (sorted.length - 1), low = Math.floor(position), high = Math.ceil(position);
        return sorted[low] + (sorted[high] - sorted[low]) * (position - low);
    };
    report.calculationLabel = (name) => T(({ sum: "Total", mean: "Mean", avg: "Mean", min: "Minimum", max: "Maximum", count: "Count", first: "First", last: "Last", delta: "Change" })[name] || String(name || "").toUpperCase());
    // The footer of a table: one row per calculation, from the server's totals over all the rows (config.totals), else from the
    // frame's values. A panel's legacy totals map, by field name, still works.
    report.footerRows = (fields, panel) => {
        const calculations = Array.isArray(panel && panel.footer && panel.footer.calculations) ? panel.footer.calculations.slice(0, 8) : [];
        if (!calculations.length && panel && panel.totals && typeof panel.totals === "object") return [{ calculation: "sum", label: T("Total"), values: fields.map((field) => panel.totals[field.name] ?? null) }];
        return calculations.map((calculation) => ({ calculation, label: report.calculationLabel(calculation), values: fields.map((field) => {
            if (!report.numericField(field) || report.isMetadata(field)) return null;
            const totals = field.config && field.config.totals || field.totals;
            return totals && totals[calculation] !== undefined ? totals[calculation] : report.reduce(field.values, calculation);
        }) }));
    };
    // The values of a sparkline cell: an array, or the JSON text of one (the server's timeSeriesToTable writes that).
    report.sparklineValues = (value) => {
        let values = value;
        if (typeof value === "string" && /^\s*\[/.test(value)) { try { values = JSON.parse(value); } catch (_) { return null; } }
        return Array.isArray(values) && values.length <= 10000 && values.every((item) => item == null || finite(item)) ? values : null;
    };
    report.sparklineCell = (field, value) => field.cellDisplay === "sparkline" || (!field.cellDisplay && field.name === "sparkline") ? report.sparklineValues(value) : null;
    // Markdown punctuation and line breaks of a variable value, escaped, so a value is text and never markup or a link.
    report.markdownText = (value) => String(value ?? "").replace(/[\r\n]+/g, " ").replace(/[\\`*_{}[\]()#+\-.!|<>~&"'$:=/@%]/g, (c) => "\\" + c);
    // ${name} and $name in a text panel, from the dashboard's variables and __from / __thru (the absolute range), each value
    // escaped as text. A name that is not a variable stays as written; a list is joined with commas.
    report.substituteVariables = (text, values, range) => {
        const all = Object.assign({}, values || {}, range && range.from ? { __from: range.from } : {}, range && range.thru ? { __thru: range.thru } : {});
        const value = (name) => { const item = all[name]; return Array.isArray(item) ? item.join(", ") : item === "$__all" ? "All" : item; };
        return String(text || "").replace(/\$\{([A-Za-z_][\w.-]*)\}|\$([A-Za-z_]\w*)/g, (match, braced, bare) => {
            const name = braced || bare;
            return Object.prototype.hasOwnProperty.call(all, name) ? report.markdownText(value(name)) : match;
        });
    };
    // ---- visualization suggestions ----
    report.visualizationLabels = { timeSeries: "Time series", line: "Line chart", area: "Area chart", bar: "Bar chart", stat: "Stat", gauge: "Gauge", barGauge: "Bar gauge", table: "Table",
        pie: "Pie chart", donut: "Donut chart", heatmap: "Heatmap", stateTimeline: "State timeline", logs: "Logs", traceWaterfall: "Trace waterfall", text: "Text",
        funnel: "Funnel", nodeGraph: "Node graph", flameGraph: "Flame graph", geomap: "Geomap" };
    // What a frame holds, for the suggestions: time fields, numbers, categories, histogram buckets and rows.
    report.frameShape = (frame) => {
        const fields = report.fields(frame).filter((field) => !report.isMetadata(field)), names = fields.map((field) => field.name);
        return { time: fields.filter((field) => (field.type || field.kind) === "time").length,
            numbers: fields.filter((field) => report.numericField(field) && !/\.bucket\.\d+$/.test(field.name)).length,
            categories: fields.filter((field) => !["time", "number", "integer"].includes(field.type || field.kind)).length,
            buckets: names.filter((name) => /\.bucket\.\d+$/.test(name)).length, rows: report.rows(frame).length,
            logs: names.includes("body") && (names.includes("severity_text") || names.includes("severity_number")),
            spans: names.includes("span_id") && names.includes("duration_nano"),
            edges: names.includes("source") && names.includes("target"), paths: names.includes("path") && fields.some(report.numericField),
            geo: names.some((name) => /^(?:lat|latitude)$|[._](?:lat|latitude)$|Latitude$/i.test(name)) && names.some((name) => /^(?:lon|lng|long|longitude)$|[._](?:lon|lng|longitude)$|Longitude$/i.test(name)) ||
                fields.some((field) => /country/i.test(field.name) && !report.numericField(field)) };
    };
    // The same from a panel's queries before any data: bucket aggregations give time or categories, metrics give numbers.
    report.queryShape = (panel) => {
        const shape = { time: 0, numbers: 0, categories: 0, buckets: 0, rows: null, logs: false, spans: false, edges: false, paths: false, geo: false };
        const visit = (query) => {
            if (!query || typeof query !== "object") return;
            for (const child of query.queries || []) visit(child);
            if (query.mode === "serviceMap") { shape.edges = true; return; }
            if (query.mode === "flame") { shape.paths = true; return; }
            if (query.mode === "documents") { if (query.datasetId === "otel_logs") shape.logs = true; else if (query.datasetId === "otel_spans") shape.spans = true; else shape.categories++; return; }
            for (const aggregation of query.aggregations || []) {
                const type = aggregation.type || "", role = aggregation.role || "metric";
                if (type === "date_histogram") shape.time++;
                else if (type === "histogram_merge") { shape.buckets += (aggregation.params && aggregation.params.bounds || []).length + 1; shape.numbers += 3; }
                else if (type === "percentiles") shape.numbers += (aggregation.params && aggregation.params.percents || [50, 95, 99]).length;
                else if (role !== "metric" || ["terms", "histogram", "range", "date_range", "filters"].includes(type)) shape.categories++;
                else shape.numbers++;
            }
        };
        for (const query of panel && panel.queries || []) visit(query);
        if (!shape.time && !shape.categories && shape.numbers) shape.rows = 1;
        return shape;
    };
    // Visualizations ranked for a shape, best first, each with why: after OSD Explore's rules and Grafana's suggestions.
    report.suggestVisualizations = (shape) => {
        const out = [], add = (visualization, score, reason) => { if (!out.some((item) => item.visualization === visualization)) out.push({ visualization, score, reason: T(reason), label: T(report.visualizationLabels[visualization]) }); };
        if (shape.edges) add("nodeGraph", 100, "Calls between services");
        if (shape.paths) add("flameGraph", 100, "Paths with their time");
        if (shape.geo) add("geomap", 90, "Places or countries");
        if (shape.spans) add("traceWaterfall", 100, "Trace spans");
        if (shape.logs) add("logs", 100, "Log lines");
        if (shape.time && shape.buckets) { add("heatmap", 98, "Histogram buckets over time"); add("timeSeries", 80, "Time and numbers"); }
        if (shape.time && shape.numbers) { add("timeSeries", 95, "Time and a number"); add("area", 75, "Time and a number"); add("bar", 65, "Time and a number"); add("stat", 55, "Latest value of each series"); }
        if (shape.time && !shape.numbers && shape.categories) add("stateTimeline", 70, "States over time");
        if (!shape.time && shape.categories && shape.numbers) {
            add("bar", 95, "A category and a number");
            if (shape.numbers === 1 && (shape.rows == null || shape.rows <= 12)) { add("pie", 75, "Parts of a whole"); add("donut", 70, "Parts of a whole"); }
            add("barGauge", 60, "A category and a number");
            add("funnel", 45, "Steps of a process");
        }
        if (!shape.time && !shape.categories && shape.numbers) {
            const one = shape.numbers === 1 && (shape.rows == null || shape.rows <= 1);
            add("stat", one ? 100 : 90, one ? "One number" : "A few numbers"); add("gauge", 80, "A number against its range"); add("barGauge", 70, "Numbers side by side");
        }
        add("table", shape.categories > 1 || (shape.rows || 0) > 50 ? 85 : 40, "Rows of values");
        return out.sort((a, b) => b.score - a.score);
    };
    // ---- latency heatmap ----
    // The histogram bucket fields of a frame (name.bucket.N, from histogram_merge), with the upper bound of each from the panel's
    // query or panel.heatmap.bounds; the last bucket is the overflow above the last bound.
    report.histogramBuckets = (frame, panel) => {
        const fields = report.fields(frame), groups = new Map();
        fields.forEach((field, at) => { const match = /^(.*)\.bucket\.(\d+)$/.exec(field.name); if (!match) return; if (!groups.has(match[1])) groups.set(match[1], []); groups.get(match[1]).push({ at, index: Number(match[2]) }); });
        if (!groups.size) return null;
        const wanted = panel && panel.heatmap && panel.heatmap.field, prefix = groups.has(wanted) ? wanted : groups.keys().next().value;
        let bounds = panel && panel.heatmap && Array.isArray(panel.heatmap.bounds) ? panel.heatmap.bounds : null;
        const visit = (query) => { for (const child of query && query.queries || []) visit(child); for (const aggregation of query && query.aggregations || []) if (!bounds && aggregation.type === "histogram_merge" && aggregation.id === prefix) bounds = aggregation.params && aggregation.params.bounds; };
        for (const query of panel && panel.queries || []) visit(query);
        return { prefix, bounds: (bounds || []).map(Number), buckets: groups.get(prefix).sort((a, b) => a.index - b.index) };
    };
    // Rows of a heatmap: one column per time (counts of rows at the same time added up), one row per bucket, highest first.
    report.heatmap = (frame, panel) => {
        const found = report.histogramBuckets(frame, panel);
        if (!found) return null;
        const fields = report.fields(frame), time = fields.findIndex((field) => (field.type || field.kind) === "time"), rows = report.rows(frame);
        const columns = [], byTime = new Map();
        rows.forEach((row, rowAt) => {
            const key = time < 0 ? String(rowAt) : String(report.timeValue(row[time]));
            let column = byTime.get(key);
            if (!column) { column = { time: time < 0 ? rowAt + 1 : row[time], counts: found.buckets.map(() => 0) }; byTime.set(key, column); columns.push(column); }
            found.buckets.forEach((bucket, at) => { if (finite(row[bucket.at])) column.counts[at] += Number(row[bucket.at]); });
        });
        if (time >= 0) columns.sort((a, b) => report.timeValue(a.time) - report.timeValue(b.time));
        const unit = panel && panel.heatmap && panel.heatmap.unit, bound = (value) => report.format(value, { type: "number", unit, decimals: panel && panel.heatmap && panel.heatmap.decimals });
        const labels = found.buckets.map((bucket) => bucket.index < found.bounds.length ? "≤ " + bound(found.bounds[bucket.index]) : found.bounds.length ? "> " + bound(found.bounds[found.bounds.length - 1]) : "Bucket " + (bucket.index + 1));
        const max = columns.reduce((n, column) => Math.max(n, ...column.counts), 0);
        return { prefix: found.prefix, columns, labels, max, timeField: time >= 0 ? fields[time] : null };
    };
    // ---- funnel, node graph, flame graph and geomap ----
    // The label field (first non-numeric) and the value field (first numeric, or panel option) of a frame.
    const visible = (frame, panel) => report.configuredFields(frame, panel).map((field, at) => ({ field, at })).filter(({ field }) => !report.isMetadata(field));
    const pick = (fields, name, test) => fields.find(({ field }) => name ? field.name === name : test(field));
    // Funnel steps: one per row (a label and a number), or one per numeric field of a single-row frame. Each step has its
    // share of the first step and of the one before it.
    report.funnel = (frame, panel) => {
        const options = panel && panel.funnel || {}, fields = visible(frame, panel), rows = report.rows(frame);
        const value = pick(fields, options.value, report.numericField), label = pick(fields, options.label, (field) => !report.numericField(field) && (field.type || field.kind) !== "time");
        let steps;
        if (label && value) steps = rows.map((row, at) => ({ label: report.cellText(row[label.at], label.field, at), value: Number(row[value.at]), field: value.field }));
        else if (rows.length === 1) steps = fields.filter(({ field }) => report.numericField(field)).map(({ field, at }) => ({ label: field.displayName || field.name, value: Number(rows[0][at]), field }));
        else return null;
        steps = steps.filter((step) => Number.isFinite(step.value)).slice(0, 50);
        if (!steps.length) return null;
        const first = steps[0].value, max = Math.max(...steps.map((step) => step.value), 0);
        return steps.map((step, at) => Object.assign(step, { width: max > 0 ? Math.max(0, step.value) / max * 100 : 0,
            ofFirst: first ? step.value / first * 100 : null, ofPrevious: at && steps[at - 1].value ? step.value / steps[at - 1].value * 100 : null }));
    };
    // A node graph from edge rows (source, target, count, errors, duration): nodes placed in layers by the longest path
    // from a node no edge enters, with edges that close a cycle drawn back. At most 200 edges.
    report.nodeGraph = (frame, panel) => {
        const options = panel && panel.nodeGraph || {}, fields = visible(frame, panel), rows = report.rows(frame);
        const at = (name, fallback) => { const found = pick(fields, options[name] || fallback); return found ? found.at : -1; };
        const source = at("source", "source"), target = at("target", "target"), count = at("value", "count"), errors = at("errors", "errors"), duration = at("duration", "duration");
        if (source < 0 || target < 0) return null;
        const nodes = new Map(), edges = [];
        const node = (id) => { if (!nodes.has(id)) nodes.set(id, { id, calls: 0, errors: 0, out: [], into: [], layer: 0 }); return nodes.get(id); };
        for (const row of rows.slice(0, 200)) {
            if (row[source] == null || row[target] == null) continue;
            const edge = { from: String(row[source]), to: String(row[target]), count: finite(row[count]) ? Number(row[count]) : 1, errors: finite(row[errors]) ? Number(row[errors]) : 0,
                duration: finite(row[duration]) ? Number(row[duration]) : null };
            edges.push(edge); node(edge.from).out.push(edge); node(edge.to).into.push(edge);
            node(edge.to).calls += edge.count; node(edge.to).errors += edge.errors;
        }
        if (!edges.length) return null;
        // Depth-first from each start node marks the edges that close a cycle; the rest form a DAG for the layers.
        const state = new Map(), visit = (item) => {
            state.set(item.id, 1);
            for (const edge of item.out) { const next = nodes.get(edge.to), seen = state.get(next.id); if (seen === 1) edge.back = true; else if (!seen) visit(next); }
            state.set(item.id, 2);
        };
        for (const item of nodes.values()) if (!item.into.length && !state.get(item.id)) visit(item);
        for (const item of nodes.values()) if (!state.get(item.id)) visit(item);
        for (let pass = 0, changed = true; changed && pass < nodes.size; pass++) {
            changed = false;
            for (const edge of edges) { if (edge.back) continue; const from = nodes.get(edge.from), to = nodes.get(edge.to); if (to.layer < from.layer + 1) { to.layer = from.layer + 1; changed = true; } }
        }
        for (const item of nodes.values()) if (!item.into.length) item.calls = item.out.reduce((n, edge) => n + edge.count, 0);
        const layers = [];
        for (const item of nodes.values()) (layers[item.layer] = layers[item.layer] || []).push(item);
        const columnWidth = 220, rowHeight = 90, radius = 26;
        layers.forEach((column, layer) => column.sort((a, b) => b.calls - a.calls || a.id.localeCompare(b.id)).forEach((item, index) => { item.x = 110 + layer * columnWidth; item.y = 50 + index * rowHeight; }));
        const height = Math.max(...layers.map((column) => column.length)) * rowHeight + 20, width = layers.length * columnWidth;
        const max = Math.max(...edges.map((edge) => edge.count), 1);
        for (const edge of edges) {
            const from = nodes.get(edge.from), to = nodes.get(edge.to), bend = edge.back || from === to ? -60 : 0;
            const x1 = from.x + radius, x2 = to.x - radius, mid = (x1 + x2) / 2;
            edge.path = from === to ? "M" + (from.x + radius) + " " + from.y + " C" + (from.x + 70) + " " + (from.y - 70) + " " + (from.x - 70) + " " + (from.y - 70) + " " + (from.x - radius) + " " + from.y
                : "M" + x1 + " " + from.y + " C" + mid + " " + (from.y + bend) + " " + mid + " " + (to.y + bend) + " " + x2 + " " + to.y;
            edge.width = 1 + 5 * edge.count / max;
        }
        return { nodes: Array.from(nodes.values()).map(({ out, into, ...item }) => Object.assign(item, { errorRate: item.calls ? item.errors / item.calls * 100 : 0 })), edges, width, height, radius };
    };
    // A flame graph (icicle) from path rows (a;b;c) and a value: rectangles from the focused path down, each with its
    // share of the focus as x and w (0 to 1). Rectangles under 0.2% are left out, and at most 2000 are drawn.
    report.flame = (frame, panel, focus) => {
        const options = panel && panel.flame || {}, fields = visible(frame, panel), rows = report.rows(frame), separator = options.separator || ";";
        const path = pick(fields, options.path || "path") || pick(fields, null, (field) => !report.numericField(field)), value = pick(fields, options.value, report.numericField);
        if (!path || !value) return null;
        const root = { name: "all", children: new Map(), self: 0, total: 0 };
        for (const row of rows) {
            const amount = Number(row[value.at]);
            if (row[path.at] == null || !Number.isFinite(amount) || amount <= 0) continue;
            let at = root;
            for (const name of String(row[path.at]).split(separator).slice(0, 64)) {
                if (!at.children.has(name)) at.children.set(name, { name, children: new Map(), self: 0, total: 0 });
                at = at.children.get(name);
            }
            at.self += amount;
        }
        const total = (item) => { item.total = item.self; for (const child of item.children.values()) item.total += total(child); return item.total; };
        if (!total(root)) return null;
        let top = root;
        const trail = [];
        for (const name of focus || []) { const next = top.children.get(name); if (!next) break; top = next; trail.push(name); }
        const rects = [];
        let depth = 0;
        const place = (item, names, level, x) => {
            const w = item.total / top.total;
            if (w < 0.002 || rects.length >= 2000) return;
            rects.push({ name: item.name, path: names, depth: level, x, w, total: item.total, self: item.self, share: w * 100 });
            depth = Math.max(depth, level);
            let offset = x;
            for (const child of Array.from(item.children.values()).sort((a, b) => a.name.localeCompare(b.name))) { place(child, [...names, child.name], level + 1, offset); offset += child.total / top.total; }
        };
        place(top, trail, 0, 0);
        return { rects, depth, total: top.total, focus: trail, field: value.field };
    };
    // ISO 3166 countries as alpha-3 (the Moqui geoId), alpha-2 and numeric, 8 characters each, from GeoCountryData.xml.
    const ISO_CODES = "AFGAF004ALBAL008DZADZ012ASMAS016ANDAD020AGOAO024AIAAI660ATAAQ010ATGAG028ARGAR032ARMAM051ABWAW533AUSAU036AUTAT040AZEAZ031BHSBS044BHRBH048BGDBD050BRBBB052BLRBY112BELBE056BLZBZ084BENBJ204BMUBM060BTNBT064BOLBO068BIHBA070BWABW072BVTBV074BRABR076IOTIO086BRNBN096BGRBG100BFABF854BDIBI108KHMKH116CMRCM120CANCA124CPVCV132CYMKY136CAFCF140TCDTD148CHLCL152CHNCN156CXRCX162CCKCC166COLCO170COMKM174COGCG178CODCD180COKCK184CRICR188CIVCI384HRVHR191CUBCU192CYPCY196CZECZ203DNKDK208DJIDJ262DMADM212DOMDO214TLSTL626ECUEC218EGYEG818SLVSV222GNQGQ226ERIER232ESTEE233ETHET231FLKFK238FROFO234FJIFJ242FINFI246FXXFX249FRAFR250GUFGF254PYFPF258ATFTF260GABGA266GMBGM270GEOGE268DEUDE276GHAGH288GIBGI292GRCGR300GRLGL304GRDGD308GLPGP312GUMGU316GTMGT320GINGN324GNBGW624GUYGY328HTIHT332HMDHM334VATVA336HNDHN340HKGHK344HUNHU348ISLIS352INDIN356IDNID360IRNIR364IRQIQ368IRLIE372ISRIL376ITAIT380JAMJM388JPNJP392JORJO400KAZKZ398KENKE404KIRKI296PRKKP408KORKR410KWTKW414KGZKG417LAOLA418LVALV428LBNLB422LSOLS426LBRLR430LBYLY434LIELI438LTULT440LUXLU442MACMO446MKDMK807MDGMG450MWIMW454MYSMY458MDVMV462MLIML466MLTMT470MHLMH584MTQMQ474MRTMR478MUSMU480MYTYT175MEXMX484FSMFM583MDAMD498MCOMC492MNGMN496MNEME499MSRMS500MARMA504MOZMZ508MMRMM104NAMNA516NRUNR520NPLNP524NLDNL528ANTAN530NCLNC540NZLNZ554NICNI558NERNE562NGANG566NIUNU570NFKNF574MNPMP580NORNO578OMNOM512PAKPK586PLWPW585PSEPS275PANPA591PNGPG598PRYPY600PERPE604PHLPH608PCNPN612POLPL616PRTPT620PRIPR630QATQA634REURE638ROURO642RUSRU643RWARW646KNAKN659LCALC662VCTVC670WSMWS882SMRSM674STPST678SAUSA682SENSN686SRBRS688SYCSC690SLESL694SGPSG702SVKSK703SVNSI705SLBSB090SOMSO706SGSGS239ZAFZA710ESPES724LKALK144SHNSH654SPMPM666SDNSD736SURSR740SJMSJ744SWZSZ748SWESE752CHECH756SYRSY760TWNTW158TJKTJ762TZATZ834THATH764TGOTG768TKLTK772TONTO776TTOTT780TUNTN788TURTR792TKMTM795TCATC796TUVTV798UGAUG800UKRUA804USAUS840UMIUM581AREAE784GBRGB826URYUY858UZBUZ860VUTVU548VENVE862VNMVN704VGBVG092VIRVI850WLFWF876ESHEH732YEMYE887YUGYU891ZMBZM894ZWEZW716";
    report.countryNumeric = (code) => {
        if (!report.countryCodes) {
            report.countryCodes = new Map();
            for (let at = 0; at < ISO_CODES.length; at += 8) { const item = ISO_CODES.slice(at, at + 8), numeric = item.slice(5); report.countryCodes.set(item.slice(0, 3), numeric); report.countryCodes.set(item.slice(3, 5), numeric); report.countryCodes.set(numeric, numeric); }
        }
        const text = String(code ?? "").trim().toUpperCase();
        return report.countryCodes.get(/^\d{1,3}$/.test(text) ? text.padStart(3, "0") : text) || null;
    };
    // The bundled outline (Natural Earth 110m countries as TopoJSON, from world-atlas), loaded once; the print document
    // inlines it as moquiReportGeo.
    report.outlinePath = "/libs/naturalearth/countries-110m.json";
    // The outline when it is already at hand (loaded, or inlined by the print document), else null. It is marked raw so
    // a panel holding it in its data does not make its geometries reactive.
    report.currentOutline = () => {
        if (root.moquiReportGeo && !report.outline) report.outline = report.rawOutline(report.topoCountries(root.moquiReportGeo));
        return report.outline || null;
    };
    report.rawOutline = (outline) => root.Vue && root.Vue.markRaw ? root.Vue.markRaw(outline) : outline;
    report.loadOutline = () => {
        if (report.currentOutline()) return Promise.resolve(report.outline);
        if (!report.outlineLoading) report.outlineLoading = root.fetch(report.outlinePath, { credentials: "same-origin" }).then((response) => {
            if (!response.ok) throw new Error("Map outline unavailable (" + response.status + ")");
            return response.json();
        }).then((topology) => (report.outline = report.rawOutline(report.topoCountries(topology)))).catch((error) => { report.outlineLoading = null; throw error; });
        return report.outlineLoading;
    };
    // Countries of a TopoJSON topology: {id (ISO numeric), name, polygons of [lon, lat] rings, centroid}.
    report.topoCountries = (topology) => {
        const object = topology && topology.objects && (topology.objects.countries || Object.values(topology.objects)[0]);
        if (!object || !Array.isArray(topology.arcs)) return [];
        const transform = topology.transform;
        const arcs = topology.arcs.map((arc) => {
            let x = 0, y = 0;
            return arc.map((point) => transform ? (x += point[0], y += point[1], [x * transform.scale[0] + transform.translate[0], y * transform.scale[1] + transform.translate[1]]) : point);
        });
        const ring = (indexes) => indexes.reduce((points, index) => { const arc = index >= 0 ? arcs[index] : arcs[~index].slice().reverse(); return points.concat(points.length ? arc.slice(1) : arc); }, []);
        const area = (points) => points.reduce((sum, point, at) => { const next = points[(at + 1) % points.length]; return sum + point[0] * next[1] - next[0] * point[1]; }, 0) / 2;
        return (object.geometries || []).map((geometry) => {
            const polygons = geometry.type === "Polygon" ? [geometry.arcs.map(ring)] : geometry.type === "MultiPolygon" ? geometry.arcs.map((polygon) => polygon.map(ring)) : [];
            const outer = polygons.map((polygon) => polygon[0]).filter(Boolean).sort((a, b) => Math.abs(area(b)) - Math.abs(area(a)))[0] || [];
            const a = area(outer), centroid = a ? outer.reduce((sum, point, at) => { const next = outer[(at + 1) % outer.length], cross = point[0] * next[1] - next[0] * point[1];
                return [sum[0] + (point[0] + next[0]) * cross, sum[1] + (point[1] + next[1]) * cross]; }, [0, 0]).map((n) => n / (6 * a)) : outer[0] || [0, 0];
            return { id: geometry.id == null ? null : String(geometry.id).padStart(3, "0"), name: geometry.properties && geometry.properties.name || "", polygons, centroid };
        }).filter((country) => country.polygons.length);
    };
    // Equirectangular in a 360 by 150 box, latitude 90 at the top to -60 at the bottom (Antarctica is left out).
    report.project = (lon, lat) => [Math.round((Number(lon) + 180) * 10) / 10, Math.round((90 - Math.max(-60, Math.min(90, Number(lat)))) * 10) / 10];
    report.countryPath = (country) => country.polygons.map((polygon) => polygon.map((points) => "M" + points.map(([lon, lat]) => report.project(lon, lat).join(" ")).join("L") + "Z").join("")).join("");
    // A geomap: points from latitude and longitude fields, sized by a value, or countries shaded by a value from a country
    // field (alpha-3 geoId, alpha-2 or numeric). Without the outline, countries are drawn as points at no position and
    // listed instead.
    report.geomap = (frame, panel, outline) => {
        const options = panel && panel.geomap || {}, fields = visible(frame, panel), rows = report.rows(frame);
        const named = (name, pattern) => name ? pick(fields, name) : fields.find(({ field }) => pattern.test(field.name));
        const lat = named(options.latitude, /^(?:lat|latitude)$|[._](?:lat|latitude)$|Latitude$/i), lon = named(options.longitude, /^(?:lon|lng|long|longitude)$|[._](?:lon|lng|longitude)$|Longitude$/i);
        const country = named(options.country, /country|geo(?:Id)?$/i);
        const value = pick(fields, options.value, (field) => report.numericField(field) && field !== (lat && lat.field) && field !== (lon && lon.field));
        const label = pick(fields, options.label, (field) => !report.numericField(field) && (field.type || field.kind) !== "time");
        if (lat && lon) {
            const points = rows.map((row, at) => ({ lat: Number(row[lat.at]), lon: Number(row[lon.at]), value: value ? Number(row[value.at]) : 1, label: label ? report.cellText(row[label.at], label.field, at) : "" }))
                .filter((point) => Number.isFinite(point.lat) && Number.isFinite(point.lon) && Math.abs(point.lat) <= 90 && Math.abs(point.lon) <= 180).slice(0, 5000);
            const max = Math.max(...points.map((point) => Number.isFinite(point.value) ? point.value : 0), 0);
            for (const point of points) { [point.x, point.y] = report.project(point.lon, point.lat); point.r = 1.2 + 4 * Math.sqrt(max > 0 && point.value > 0 ? point.value / max : 0); }
            return { mode: "points", points, countries: outline || [], max, field: value && value.field };
        }
        if (!country) return null;
        const values = new Map(), unmatched = [];
        rows.forEach((row) => {
            const code = report.countryNumeric(row[country.at]), amount = value ? Number(row[value.at]) : 1;
            if (!code) { if (row[country.at] != null) unmatched.push(String(row[country.at])); return; }
            if (Number.isFinite(amount)) values.set(code, (values.get(code) || 0) + amount);
        });
        const max = Math.max(...values.values(), 0);
        const countries = (outline || []).map((item) => Object.assign({}, item, { value: values.has(item.id) ? values.get(item.id) : null }))
            .map((item) => Object.assign(item, { shade: item.value != null && max > 0 ? 0.15 + 0.85 * Math.max(0, item.value) / max : 0 }));
        const drawn = new Set(countries.filter((item) => item.value != null).map((item) => item.id));
        const listed = Array.from(values.entries()).map(([id, amount]) => { const item = (outline || []).find((entry) => entry.id === id); return { id, name: item ? item.name : id, value: amount, drawn: drawn.has(id) }; })
            .sort((a, b) => b.value - a.value);
        return { mode: "countries", countries, listed, unmatched: unmatched.slice(0, 20), max, field: value && value.field };
    };
    // A geomap's drill-down into Maps (plans/archive/Maps.md §2, the Dashboard geomap row): Browse centered on a country's largest
    // land area (its extent, so an overseas territory does not widen it) or on a point, a plain extent or point and nothing
    // else of the panel's rows. Offered only where the dashboard's screen names the maps link (appLinks.maps: a viewer whose
    // own grants open the Maps app); "" otherwise. Each outer ring across the antimeridian (Russia, Fiji) is unwrapped
    // first, before its area is taken and its largest picked, so its area and extent are its own and not the world's: west
    // greater than east, as Browse and m-map take an extent across it. A ring still wider than 180° unwrapped (one around a
    // pole) keeps its plain longitudes.
    report.countryExtent = (country) => {
        const unwrap = (ring) => {
            const lons = ring.map((point) => point[0]);
            if (Math.max(...lons) - Math.min(...lons) <= 180) return ring;
            const shifted = ring.map(([lon, lat]) => [lon < 0 ? lon + 360 : lon, lat]), across = shifted.map((point) => point[0]);
            return Math.max(...across) - Math.min(...across) <= 180 ? shifted : ring;
        };
        const area = (points) => Math.abs(points.reduce((sum, point, at) => { const next = points[(at + 1) % points.length]; return sum + point[0] * next[1] - next[0] * point[1]; }, 0));
        const outer = (country && country.polygons || []).map((polygon) => polygon[0]).filter((ring) => ring && ring.length).map(unwrap)
            .sort((a, b) => area(b) - area(a))[0];
        if (!outer) return null;
        const lons = outer.map((point) => point[0]), lats = outer.map((point) => point[1]);
        const wrap = (lon) => lon > 180 ? lon - 360 : lon;
        return [wrap(Math.min(...lons)), Math.min(...lats), wrap(Math.max(...lons)), Math.max(...lats)].map((value) => Math.round(value * 1e4) / 1e4);
    };
    report.mapsUrl = (maps, place) => {
        if (!maps || !place) return "";
        const url = new root.URL(maps, root.location.href);
        if (Array.isArray(place.extent)) url.searchParams.set("extent", place.extent.join(","));
        else if (Number.isFinite(place.lon) && Number.isFinite(place.lat)) { url.searchParams.set("longitude", String(place.lon)); url.searchParams.set("latitude", String(place.lat)); }
        else return "";
        return url.pathname + url.search;
    };
    // ---- time ranges ----
    // Hours, days, and minutes stay separate templates: Spanish gender follows the unit. Last 1 hour stays singular.
    report.quickRanges = [
        ["now-5m", "now", "Last {0} minutes", 5], ["now-15m", "now", "Last {0} minutes", 15], ["now-30m", "now", "Last {0} minutes", 30], ["now-1h", "now", "Last 1 hour"],
        ["now-3h", "now", "Last {0} hours", 3], ["now-6h", "now", "Last {0} hours", 6], ["now-12h", "now", "Last {0} hours", 12], ["now-24h", "now", "Last {0} hours", 24],
        ["now-2d", "now", "Last {0} days", 2], ["now-7d", "now", "Last {0} days", 7], ["now-30d", "now", "Last {0} days", 30], ["now-90d", "now", "Last {0} days", 90],
        ["now/d", "now/d", "Today"], ["now/d", "now", "Today so far"], ["now-1d/d", "now-1d/d", "Yesterday"], ["now/w", "now/w", "This week"],
        ["now/w", "now", "This week so far"], ["now-1w/w", "now-1w/w", "Previous week"], ["now/M", "now/M", "This month"], ["now-1M/M", "now-1M/M", "Previous month"],
        ["now/y", "now/y", "This year"], ["now-1y/y", "now-1y/y", "Previous year"],
    ].map(([from, thru, label, count]) => ({ from, thru, label, count }));
    report.rangeLabel = (range) => {
        if (!range || !range.from) return "";
        const quick = report.quickRanges.find((item) => item.from === range.from && item.thru === (range.thru || "now"));
        if (quick) return quick.count == null ? T(quick.label) : T(quick.label, quick.count);
        const text = (value) => /^now/.test(String(value || "")) ? String(value) : report.format(value, { type: "time" });
        return T("{0} to {1}", text(range.from), text(range.thru || "now"));
    };
    // An ISO time as a datetime-local value in the browser's zone, and back.
    report.localInput = (value) => {
        const date = new Date(report.timeValue(value));
        if (!Number.isFinite(date.getTime())) return "";
        const pad = (n) => String(n).padStart(2, "0");
        return date.getFullYear() + "-" + pad(date.getMonth() + 1) + "-" + pad(date.getDate()) + "T" + pad(date.getHours()) + ":" + pad(date.getMinutes());
    };
    report.fromLocalInput = (value) => { const date = new Date(value); return value && Number.isFinite(date.getTime()) ? date.toISOString() : null; };
    report.recentRanges = {
        key: (viewer) => report.storageKey(viewer, "time-ranges"),
        read(viewer) { const items = report.storage.read(this.key(viewer), []); return Array.isArray(items) ? items.filter((item) => item && typeof item.from === "string" && typeof item.thru === "string").slice(0, 5) : []; },
        add(viewer, range) { const items = [{ from: range.from, thru: range.thru }, ...this.read(viewer).filter((item) => item.from !== range.from || item.thru !== range.thru)].slice(0, 5); report.storage.write(this.key(viewer), items); return items; },
        clear(viewer) { report.storage.write(this.key(viewer), []); return []; }
    };
    // ---- panel links ----
    // The first query of a panel that reads a dataset (a nested query list is searched in order).
    // The message of a panel's first error notice that left it incomplete (Dashboard.xml's render#Dashboard), or "".
    report.unavailable = (panel) => { const notice = (panel && panel.notices || []).find((item) => item && item.level === "error" && item.complete === false); return notice ? String(notice.message || "this panel could not be read") : ""; };
    report.firstQuery = (panel) => { const visit = (queries) => { for (const query of queries || []) { if (query && query.datasetId && !query.queries) return query; const found = query && visit(query.queries); if (found) return found; } return null; }; return visit(panel && panel.queries); };
    // Explore on the panel's first query: its dataset, query string and filters, the dashboard's filters for that dataset, and
    // the absolute range.
    report.exploreUrl = (panel, options, href) => {
        const query = report.firstQuery(panel), explore = report.appLink(options && options.appLinks, "explore", "Explore", href);
        if (!query || !explore) return "";
        const url = new root.URL(explore, href || root.location.href);
        url.searchParams.set("datasetId", query.datasetId);
        if (query.queryString) url.searchParams.set("queryString", query.queryString);
        const pills = [...(query.filters || []).map((item) => item && item.query ? Object.assign({ datasetId: query.datasetId }, item) : { datasetId: query.datasetId, query: item, label: "", negated: false, disabled: false, pinned: false }),
            ...report.parsePills(options && options.filters).filter((pill) => !pill.datasetId || pill.datasetId === query.datasetId)].slice(0, 32);
        url.searchParams.set("filtersJson", JSON.stringify(pills));
        const range = options && options.range || {};
        if (range.from) url.searchParams.set("from", range.from);
        if (range.thru) url.searchParams.set("thru", range.thru);
        return url.pathname + url.search;
    };
    // The current page with the absolute range, and a panel alone when panelId is given: a link that shows what the viewer sees.
    report.shareUrl = (range, panelId, href) => {
        const url = new root.URL(href || root.location.href);
        if (range && range.from) url.searchParams.set("from", range.from);
        if (range && range.thru) url.searchParams.set("thru", range.thru);
        if (panelId) url.searchParams.set("panelId", panelId);
        for (const key of ["cursor", "pageIndex", "kiosk"]) url.searchParams.delete(key);
        return url.href;
    };
    // Leaving the page for another view, in one place so a test can watch it.
    report.navigate = (href) => root.location.assign(href);
    // Back from Maps to the geomap place that opened it (plans/ui-review-maps.md MAP-UI-001): the page loads again and its
    // outline after it, so leaving keeps the page, the panel and the place ({country} or {point}) in the tab's
    // sessionStorage, and the panel focuses that place once it has drawn it on the page Back brought.
    report.geomapReturnKey = "moqui.report.geomapReturn";
    const pageOf = (href) => { const url = new root.URL(href, root.location.href); return url.pathname + url.search; };
    let geomapReturn = null;
    report.leaveGeomap = (href, panelId, place) => {
        try { root.sessionStorage.setItem(report.geomapReturnKey, JSON.stringify(Object.assign({ page: pageOf(root.location.href), panel: panelId || "" }, place))); }
        catch (error) { /* no storage: Back lands on the page without the focus */ }
        report.navigate(href);
    };
    // How this page came: "back_forward" for Back or Forward, "navigate" for a link, "" when the browser does not say.
    report.navigationType = () => {
        try { const entry = root.performance.getEntriesByType("navigation")[0]; return entry && entry.type || ""; } catch (error) { return ""; }
    };
    const savedReturn = () => {
        try { const saved = JSON.parse(root.sessionStorage.getItem(report.geomapReturnKey) || "null"); return saved && saved.page === pageOf(root.location.href) ? saved : null; }
        catch (error) { return null; }
    };
    const dropSavedReturn = () => { try { root.sessionStorage.removeItem(report.geomapReturnKey); } catch (error) { /* no storage */ } };
    // Read once as the page loads. A place left from this page leaves storage either way, and is held for its panel only
    // when Back or Forward brought the page (a later visit by a link is no return); one left from another page (Maps loads
    // this script too) stays for that page. Once the viewer acts, the return is past, so a panel drawn later takes no focus.
    report.takeGeomapReturn = () => {
        geomapReturn = null;
        const saved = savedReturn();
        if (!saved) return;
        dropSavedReturn();
        if (report.navigationType() !== "back_forward") return;
        geomapReturn = saved;
        const drop = () => { geomapReturn = null; };
        for (const type of ["keydown", "pointerdown"]) root.addEventListener(type, drop, { capture: true, once: true });
    };
    // The place held for this page's panel, or null; it is held until the panel has drawn and focused it.
    report.geomapReturn = (panelId) => geomapReturn && geomapReturn.page === pageOf(root.location.href) && geomapReturn.panel === (panelId || "") ? geomapReturn : null;
    report.clearGeomapReturn = () => { geomapReturn = null; };
    // takeGeomapReturn and the saved-place helpers catch storage errors; reading root.sessionStorage here could throw where storage is blocked
    if (root.addEventListener) {
        report.takeGeomapReturn();
        // a page the back-forward cache restored was not loaded again: its own focus stands, and the place it saved is dropped
        root.addEventListener("pageshow", (event) => { if (event.persisted) { geomapReturn = null; if (savedReturn()) dropSavedReturn(); } });
    }
    // Whether the text went to the clipboard; a browser that refuses, or does not answer within a second, leaves it to the viewer.
    report.copyText = async (text) => { try { if (!root.navigator.clipboard) return false; return await Promise.race([root.navigator.clipboard.writeText(text).then(() => true), new Promise((resolve) => root.setTimeout(() => resolve(false), 1000))]); } catch (_) { return false; } };
    report.mergeLogHits = (previous, incoming, limit) => {
        const byId = new Map();
        for (const hit of [...previous, ...incoming]) byId.set(hit.documentId + ":" + hit.id, hit);
        const hits = Array.from(byId.values());
        const removed = Math.max(0, hits.length - limit);
        return { hits: hits.slice(-limit), removed };
    };
    const components = moqui.qvtComponents = moqui.qvtComponents || {};
    report.parsePills = (value) => {
        try { const items=typeof value==='string'?JSON.parse(value || '[]'):value;return Array.isArray(items)?items.slice(0,32).filter(item=>item && typeof item==='object' && !Array.isArray(item)):[]; } catch (_) {return [];}
    };
    // A display summary only: never rewrite the predicate, typed values or an authored pill label.
    // Unrecognized queries retain their JSON so a future operator cannot acquire a misleading meaning here.
    function filterQueryLabel(query, depth = 0) {
        const object = value => value && typeof value === "object" && !Array.isArray(value);
        const only = (value, keys) => object(value) && Object.keys(value).every(key => keys.includes(key));
        const scalar = value => value === null || typeof value === "string" || typeof value === "boolean" ||
            typeof value === "number" && Number.isFinite(value) ? JSON.stringify(value) : null;
        if (depth > 8 || !object(query) || Object.keys(query).length !== 1) return null;
        if (query.field) {
            const field = query.field;
            if (!only(field, ["name", "op", "value", "values", "gt", "gte", "lt", "lte", "negate"]) ||
                    typeof field.name !== "string" || !field.name) return null;
            const value = scalar(field.value === undefined ? null : field.value);
            let text;
            switch (field.op == null ? "eq" : field.op) {
            case "eq": case "equals":
                if (value === null) return null;
                text = T("{0} = {1}", field.name, value); break;
            case "in": {
                if (!Array.isArray(field.values) || !field.values.length) return null;
                const values = field.values.map(scalar);
                if (values.includes(null)) return null;
                text = T("{0} is one of [{1}]", field.name, values.join(", ")); break;
            }
            case "exists": text = T("{0} exists", field.name); break;
            case "prefix": case "wildcard":
                if (typeof field.value !== "string") return null;
                text = T(field.op === "prefix" ? "{0} starts with {1}" : "{0} matches wildcard {1}", field.name, value); break;
            case "range": {
                // The server accepts null as an absent bound. Keep exclusive/inclusive bounds distinct, including zero.
                if (field.gt != null && field.gte != null || field.lt != null && field.lte != null) return null;
                const bounds = [["gt", ">"], ["gte", "≥"], ["lt", "<"], ["lte", "≤"]].filter(([key]) => field[key] != null);
                if (!bounds.length || bounds.some(([key]) => scalar(field[key]) === null)) return null;
                text = field.name + " " + bounds.map(([key, operator]) => operator + " " + scalar(field[key])).join(T(" and ")); break;
            }
            default: return null;
            }
            return field.negate === true ? T("NOT ({0})", text) : text;
        }
        if (query.bool) {
            const bool = query.bool;
            if (!only(bool, ["all", "any", "none", "min_any"])) return null;
            const all = bool.all == null ? [] : bool.all, any = bool.any == null ? [] : bool.any, none = bool.none == null ? [] : bool.none;
            if (![all, any, none].every(Array.isArray)) return null;
            // An `any` beside `all` is optional by default. Leave that and minimum-count queries in their exact JSON form.
            if (any.length && all.length || bool.min_any != null && bool.min_any !== (any.length ? 1 : 0)) return null;
            const describe = items => items.map(item => filterQueryLabel(item, depth + 1));
            const required = describe(all), alternatives = describe(any), excluded = describe(none);
            if ([...required, ...alternatives, ...excluded].includes(null)) return null;
            const clauses = [...required];
            if (alternatives.length) clauses.push(alternatives.length === 1 ? alternatives[0] : "(" + alternatives.join(T(" OR ")) + ")");
            clauses.push(...excluded.map(text => T("NOT ({0})", text)));
            return clauses.length > 1 ? "(" + clauses.join(T(" AND ")) + ")" : clauses[0] || null;
        }
        return null;
    }
    report.filterLabel = pill => {
        let text = pill.label || filterQueryLabel(pill.query);
        if (!text) {
            try { text = JSON.stringify(pill.query) || T("Structured filter"); }
            catch (_) { text = T("Structured filter"); }
        }
        if (pill.negated) text = T(pill.label ? "NOT {0}" : "NOT ({0})", text);
        return String(text) + (pill.disabled ? T(" (disabled)") : "");
    };
    report.storage = {
        read(key,fallback) {try {return JSON.parse(root.localStorage.getItem(key)) ?? fallback;} catch (_) {return fallback;}},
        write(key,value) {try {root.localStorage.setItem(key,JSON.stringify(value));} catch (_) {/* Private browsing may disable storage. */}}
    };
    report.storageKey=(viewer,dataset)=>"moqui.report."+encodeURIComponent(JSON.stringify([String(viewer || "anonymous"),String(dataset || "dataset")]));
    report.suggestions = (query, fields, values) => {
        const token=String(query || '').match(/(?:^|\s)([^\s]*)$/),last=token?token[1]:'',colon=last.indexOf(':');
        if (colon>=0) {
            const name=last.slice(0,colon),prefix=last.slice(colon+1).replace(/^"/,'').toLowerCase();
            return (values && values[name] || []).filter(value=>String(value).toLowerCase().startsWith(prefix)).slice(0,12).map(value=>({text:name+':'+String(value),value:name+':'+JSON.stringify(value)}));
        }
        return [...(fields || []).filter(field=>field.searchable!==false).map(field=>({text:field.name+' ('+(field.type || 'string')+')',value:field.name+':'})),...['AND','OR','NOT'].map(value=>({text:value,value}))]
            .filter(item=>item.value.toLowerCase().startsWith(last.toLowerCase())).slice(0,12);
    };
    report.replaceQueryToken = (query,value) => String(query || '').replace(/(?:^|\s)[^\s]*$/,match=>(match.startsWith(' ')?' ':'')+value);
    components['m-report-querybar'] = {
        inject:{mForm:{default:null}},
        props:{fields:{type:Array,default:()=>[]},values:{type:Object,default:()=>({})},datasetId:String,viewerId:String,filterOnly:Boolean},
        data:()=>({field:'',operation:'eq',value:'',label:'',editAt:-1,editJson:'',error:'',history:[],suggesting:false,choice:0}),
        computed:{
            formFields(){return this.mForm && this.mForm.fields || {};},
            query:{get(){return String(this.formFields.queryString || '');},set(value){this.formFields.queryString=value;}},
            pills(){return report.parsePills(this.formFields.filtersJson);},
            storageKey(){return report.storageKey(this.viewerId,this.datasetId);},
            suggestions(){return report.suggestions(this.query,this.fields,this.values);}
        },
        mounted(){this.restore();this.remember();},
        watch:{storageKey(){this.restore();}},
        methods:{
            restore(){this.history=report.storage.read(this.storageKey+'.history',[]);if(!Array.isArray(this.history))this.history=[];const pinned=report.parsePills(report.storage.read(this.storageKey+'.pins',[]));if(!this.pills.length && (!this.formFields.filtersJson || this.formFields.filtersJson==='[]') && pinned.length)this.write(pinned);},
            write(pills){this.formFields.filtersJson=JSON.stringify(pills.slice(0,32));report.storage.write(this.storageKey+'.pins',pills.filter(pill=>pill.pinned));},
            remember(){if(!this.query.trim())return;this.history=[this.query,...this.history.filter(query=>query!==this.query)].slice(0,20);report.storage.write(this.storageKey+'.history',this.history);},
            change(at,key){const pills=this.pills;if(pills[at]){pills[at][key]=!pills[at][key];this.write(pills);}},
            remove(at){const pills=this.pills;pills.splice(at,1);this.write(pills);},
            typed(value){const field=this.fields.find(field=>field.name===this.field);if(field && field.type==='number'){const number=Number(value);if(!String(value).trim() || !Number.isFinite(number))throw new Error('Enter a number');return number;}if(field && field.type==='boolean'){if(!['true','false'].includes(value))throw new Error('Enter true or false');return value==='true';}return value;},
            add(){try {if(!this.field)throw new Error('Choose a field');if(this.pills.length>=32)throw new Error('At most 32 filters');const field={name:this.field,op:this.operation};
                if(this.operation==='in')field.values=this.value.split(',').map(value=>this.typed(value.trim()));else if(this.operation==='range'){const values=this.value.split(',');if(values.length!==2)throw new Error('Enter lower,upper bounds');if(values[0].trim())field.gte=this.typed(values[0].trim());if(values[1].trim())field.lte=this.typed(values[1].trim());}else if(this.operation!=='exists')field.value=this.typed(this.value);
                this.write([...this.pills,{datasetId:this.datasetId,query:{field},label:this.label || '',disabled:false,negated:false,pinned:false}]);this.error='';this.value='';this.label='';
            }catch(error){this.error=String(error.message || error);}},
            edit(at){this.editAt=at;this.editJson=JSON.stringify(this.pills[at].query || {},null,2);this.label=this.pills[at].label || '';},
            saveEdit(){try {const query=JSON.parse(this.editJson);if(!query || Array.isArray(query) || typeof query!=='object' || Object.keys(query).length!==1)throw new Error('Enter one structured query object');const pills=this.pills;pills[this.editAt].query=query;pills[this.editAt].label=this.label;this.write(pills);this.editAt=-1;this.label='';this.error='';}catch(error){this.error=String(error.message || error);}},
            choose(item){this.query=report.replaceQueryToken(this.query,item.value);this.suggesting=false;this.choice=0;},
            key(event){if(event.key==='ArrowDown'){event.preventDefault();this.suggesting=true;this.choice=(this.choice+1)%Math.max(1,this.suggestions.length);}else if(event.key==='ArrowUp'){event.preventDefault();this.choice=(this.choice+this.suggestions.length-1)%Math.max(1,this.suggestions.length);}else if(event.key==='Escape'){this.suggesting=false;}else if(event.key==='Enter' && this.suggesting && this.suggestions[this.choice]){event.preventDefault();this.choose(this.suggestions[this.choice]);}else if(event.key==='Enter'){this.remember();}}
        },
        render(){const h=reportElement;return h('section',{class:'q-pa-sm',onSubmit:this.remember},[
            this.filterOnly?null:h('div',{class:'m-report-query-tools'},[
                h('label',{class:'m-report-query-text'},['Query ',h('input',{type:'text',value:this.query,'aria-label':'Search query','aria-autocomplete':'list','aria-expanded':this.suggesting,onInput:event=>{this.query=event.target.value;this.suggesting=true;this.choice=0;},onKeydown:this.key,onFocus:()=>{this.suggesting=true;},onBlur:()=>{root.setTimeout(()=>{this.suggesting=false;},150);this.remember();}})]),
                h('label',{class:'m-report-query-history'},['Recent queries ',h('select',{'aria-label':'Query history',value:'',onChange:event=>{this.query=event.target.value;}},[h('option',{value:''},'Choose a query'),...this.history.map(query=>h('option',{value:query},query))])]),
                h('button',{type:'button',onClick:()=>{this.history=[];report.storage.write(this.storageKey+'.history',[]);}},'Clear query history')]),
            this.suggesting && this.suggestions.length?h('ul',{role:'listbox',class:'q-pa-xs'},this.suggestions.map((item,at)=>h('li',{role:'option','aria-selected':at===this.choice},[h('button',{type:'button',onClick:()=>this.choose(item)},item.text)]))):null,
            h('div',{class:'m-report-query-pills','aria-label':'Query filters'},this.pills.map((pill,at)=>h('div',{class:'q-pa-xs',style:{border:'1px solid var(--q-secondary)',opacity:pill.disabled?0.6:1}},[
                h('span',report.filterLabel(pill)),
                h('button',{type:'button','aria-pressed':!!pill.pinned,onClick:()=>this.change(at,'pinned')},pill.pinned?'Unpin':'Pin'),
                h('button',{type:'button','aria-pressed':!!pill.negated,onClick:()=>this.change(at,'negated')},'Negate'),
                h('button',{type:'button','aria-pressed':!!pill.disabled,onClick:()=>this.change(at,'disabled')},pill.disabled?'Enable':'Disable'),
                h('button',{type:'button',onClick:()=>this.edit(at)},'Edit query / label'),h('button',{type:'button',onClick:()=>this.remove(at)},'Remove')]))),
            this.editAt>=0?h('div',[h('label',['Filter label ',h('input',{value:this.label,onInput:event=>{this.label=event.target.value;}})]),h('label',['Structured query ',h('textarea',{value:this.editJson,rows:5,cols:70,onInput:event=>{this.editJson=event.target.value;}})]),h('button',{type:'button',onClick:this.saveEdit},'Apply filter edit'),h('button',{type:'button',onClick:()=>{this.editAt=-1;this.label='';}},'Cancel edit')]):null,
            h('details',[h('summary','Add filter'),h('div',{class:'m-report-query-tools q-mt-sm'},[h('label',['Field ',h('select',{value:this.field,onChange:event=>{this.field=event.target.value;}},[h('option',{value:''},'Choose field'),...this.fields.filter(field=>field.searchable!==false).map(field=>h('option',{value:field.name},field.name))])]),
                h('label',['Operation ',h('select',{value:this.operation,onChange:event=>{this.operation=event.target.value;}},['eq','in','exists','prefix','wildcard','range'].map(value=>h('option',{value},value)))]),
                h('label',['Value ',h('input',{value:this.value,disabled:this.operation==='exists',placeholder:this.operation==='range'?'lower,upper':this.operation==='in'?'value,value':'value',onInput:event=>{this.value=event.target.value;}})]),
                h('label',['Label ',h('input',{value:this.label,onInput:event=>{this.label=event.target.value;}})]),h('button',{type:'button',onClick:this.add},'Add filter')])]),
            h('p','Pinned filters and query history are stored in this browser for this user and dataset. Search applies the filters.'),
            this.error?h('p',{role:'alert',class:'text-negative'},this.error):null]);}
    };

    const E=report.editor={
        clone:value=>JSON.parse(JSON.stringify(value)),
        get:(value,path)=>String(path).split('.').reduce((value,key)=>value==null?undefined:value[key],value),
        set(value,path,next){const parts=String(path).split('.');let target=value;for(let at=0;at<parts.length-1;at++){const key=parts[at];target=target[key] || (target[key]=/^\d+$/.test(parts[at+1])?[]:{});}if(next===undefined)delete target[parts[parts.length-1]];else target[parts[parts.length-1]]=next;},
        list:value=>String(value || '').split(',').map(value=>value.trim()).filter(Boolean),
        move(items,at,delta){const to=at+delta;if(to<0 || to>=items.length)return;[items[at],items[to]]=[items[to],items[at]];},
        button(text,click,disabled){return reportElement('button',{type:'button',disabled:!!disabled,onClick:click,class:'q-btn q-btn--flat q-btn--rectangle q-px-sm q-py-xs text-primary'},T(text));},
        control(label,value,change,type,choices,disabled,classes){const h=reportElement;let input;
            if(choices)input=h('select',{value:value??'',disabled:!!disabled,onChange:event=>change(event.target.value)},choices.map(choice=>h('option',{value:typeof choice==='object'?choice.value:choice},typeof choice==='object'?choice.text || choice.value:choice)));
            else if(type==='textarea')input=h('textarea',{value:value??'',rows:3,disabled:!!disabled,onChange:event=>change(event.target.value)});
            else input=h('input',{type:type==='list'?'text':type || 'text',value:type==='list'?(value || []).join(','):value??'',checked:type==='checkbox'?!!value:undefined,disabled:!!disabled,onChange:event=>change(type==='checkbox'?event.target.checked:type==='number'?(event.target.value===''?undefined:Number(event.target.value)):type==='list'?E.list(event.target.value):event.target.value)});
            return h('label',{class:'m-report-editor-control'+(classes?' '+classes:'')},[h('span',T(label)),input]);
        },
        listControls(items,at,change,disabled){return [E.button('Move up',()=>{const copy=E.clone(items);E.move(copy,at,-1);change(copy);},disabled || at===0),E.button('Move down',()=>{const copy=E.clone(items);E.move(copy,at,1);change(copy);},disabled || at===items.length-1),E.button('Remove',()=>{const copy=E.clone(items);copy.splice(at,1);change(copy);},disabled)];},
        panelIds(node){if(!node)return[];if(typeof node==='string')return[node];if(node.panelId)return[node.panelId];return (node.items || node.children || []).flatMap(item=>E.panelIds(item.layout || item));},
        layout(type,ids){const items=ids.map(panelId=>({panelId}));return type==='rows'||type==='tabs'?{type,items:[{title:type==='rows'?'Row':'Tab',layout:{type:'autoGrid',items}}]}:{type,items:type==='grid'?items.map((item,at)=>Object.assign(item,{x:at%2*12,y:Math.floor(at/2),w:12,h:1})):items};}
    };
    components['m-report-transform-editor']={
        props:{value:{type:Array,default:()=>[]},disabled:Boolean},emits:['change'],
        methods:{change(at,path,value){const copy=E.clone(this.value);E.set(copy[at],path,value);this.$emit('change',copy);}},
        render(){const h=reportElement,disabled=this.disabled;
            const fields=this.value.map((step,at)=>{const controls=[],put=(label,path,type,choices)=>controls.push(E.control(label,E.get(step,path),value=>this.change(at,path,value),type,choices,disabled));
                put('Transformation type','type','select',['limit','sort','reduce','filter','calculate','organize','join','joinByTime','merge','pivot','partitionByValues','longToWide','wideToLong','timeSeriesToTable','groupBy','runningTotal','movingAverage','delta','percentOfTotal','timeShift','patterns']);put('Disabled','disabled','checkbox');
                if(['sort','filter','runningTotal','movingAverage','delta','percentOfTotal','timeShift'].includes(step.type))put('Field','field');
                if(step.type==='limit')put('Row limit','count','number');
                if(step.type==='patterns'){put('Message field','field');put('Patterns shown','limit','number');put('Sparkline buckets','buckets','number');}
                if(step.type==='sort')put('Descending','descending','checkbox');
                if(['reduce','groupBy'].includes(step.type)){if(!Array.isArray(step.calculations))put('Calculation','calculation','select',['sum','mean','min','max','count','first','last','delta','p50','p95','p99']);put('Calculations (comma separated)','calculations','list');}
                if(step.type==='reduce')put('Reduce mode','mode','select',[{value:'',text:'One value per field'},{value:'rows',text:'A row per series'}]);
                if(['join','joinByTime','partitionByValues','groupBy'].includes(step.type))put('Key fields (comma separated)','fields','list');
                if(step.type==='filter'){const typed=value=>/^-?\d+(?:\.\d+)?$/.test(String(value).trim())?Number(value):value;
                    if(Array.isArray(step.conditions)){put('Match','match','select',[{value:'all',text:'All conditions'},{value:'any',text:'Any condition'}]);controls.push(h('p',step.conditions.length+' conditions; edit them in the definition JSON.'));}
                    else {put('Operator','operator','select',['eq','ne','gt','gte','lt','lte','range','regex','exists','missing']);
                        if(step.operator==='range'){controls.push(E.control('Range from',step.from,value=>this.change(at,'from',value===''?undefined:typed(value)),null,null,disabled));controls.push(E.control('Range through',step.to,value=>this.change(at,'to',value===''?undefined:typed(value)),null,null,disabled));}
                        else if(!['exists','missing'].includes(step.operator)){controls.push(E.control('Value type',step.value===null?'null':typeof step.value,value=>this.change(at,'value',value==='number'?0:value==='boolean'?false:value==='null'?null:''),'select',['string','number','boolean','null'],disabled));if(step.value!==null)put('Value','value',typeof step.value==='number'?'number':typeof step.value==='boolean'?'checkbox':'text');}}
                    put('Exclude matching rows','exclude','checkbox');}
                if(step.type==='calculate'){if(Array.isArray(step.calculations))controls.push(h('p',step.calculations.length+' calculations; edit them in the definition JSON.'));
                    else {put('Calculation mode','mode','select',[{value:'binary',text:'Binary operation'},{value:'runningTotal',text:'Running total'},{value:'movingAverage',text:'Moving average'},{value:'delta',text:'Change from the previous row'},{value:'percentOfTotal',text:'Percent of total'}]);put('Output field','name');
                        if(!step.mode || step.mode==='binary'){put('Left field','left');put('Right field (or use constant)','right');put('Constant','value','number');put('Operator','operator','select',['+','-','*','/']);}
                        else {put('Field','field');if(step.mode==='movingAverage')put('Window','window','number');}}}
                if(['runningTotal','movingAverage','delta','percentOfTotal'].includes(step.type))put('Output field','name');
                if(step.type==='movingAverage')put('Window','window','number');if(step.type==='timeShift')put('Shift milliseconds','millis','number');
                if(step.type==='pivot'){put('Row field','row');put('Column field','column');put('Value field','cell');put('Row totals','rowTotals','checkbox');put('Column totals','columnTotals','checkbox');}
                if(['longToWide','wideToLong'].includes(step.type))put('Time field','timeField');
                if(step.type==='longToWide'){put('Series field','seriesField');put('Value field','valueField');}
                if(step.type==='organize'){put('Hidden fields','hide','list');put('Field order','order','list');const pairs=Object.entries(step.rename || {});
                    pairs.forEach(([from,to],index)=>controls.push(h('div',{class:'row q-gutter-sm'},[E.control('Original field',from,value=>{const rename=Object.assign({},step.rename);delete rename[from];rename[value]=to;this.change(at,'rename',rename);},null,null,disabled),E.control('Rename to',to,value=>{const rename=Object.assign({},step.rename);rename[from]=value;this.change(at,'rename',rename);},null,null,disabled),E.button('Remove rename',()=>{const rename=Object.assign({},step.rename);delete rename[from];this.change(at,'rename',rename);},disabled)])));
                    controls.push(E.button('Add field rename',()=>{const rename=Object.assign({},step.rename);let name='field';while(name in rename)name+='-new';rename[name]='New name';this.change(at,'rename',rename);},disabled));
                }
                return h('fieldset',{class:'m-report-editor-group',key:at},[h('legend','Transformation '+(at+1)),...controls,...E.listControls(this.value,at,value=>this.$emit('change',value),disabled)]);
            });
            return h('section',[...fields,E.button('Add transformation',()=>this.$emit('change',[...E.clone(this.value),{type:'limit',count:100}]),disabled)]);
        }
    };
    components['m-report-field-editor']={
        props:{value:{type:Object,default:()=>({})},disabled:Boolean},emits:['change'],
        methods:{change(path,value){const copy=E.clone(this.value);E.set(copy,path,value);this.$emit('change',copy);}},
        render(){const h=reportElement,disabled=this.disabled,config=this.value;
            const settings=(value,change,title)=>{const rows=[],put=(label,path,type,choices)=>rows.push(E.control(label,E.get(value,path),next=>{const copy=E.clone(value);E.set(copy,path,next);change(copy);},type,choices,disabled));
                put('Display name','displayName');put('Field unit','unit');put('Decimal places','decimals','number');put('Field minimum','min','number');put('Field maximum','max','number');put('No-value text','noValue');put('Hidden','hidden','checkbox');put('Frozen column','frozen','checkbox');put('Cell display','cellDisplay','select',[{value:'',text:'Automatic'},{value:'text',text:'Text'},{value:'sparkline',text:'Sparkline'}]);put('Data link URL (${value} or ${field})','link');put('Threshold mode','thresholdMode','select',['absolute','percent']);
                const mappings=value.mappings || [];mappings.forEach((mapping,at)=>rows.push(h('fieldset',{class:'m-report-editor-group'},[h('legend','Value mapping '+(at+1)),E.control('Exact value',mapping.value,next=>{const copy=E.clone(value);copy.mappings[at].value=next;delete copy.mappings[at].from;delete copy.mappings[at].to;change(copy);},null,null,disabled),E.control('Range from',mapping.from,next=>{const copy=E.clone(value);copy.mappings[at].from=next;delete copy.mappings[at].value;change(copy);},'number',null,disabled),E.control('Range through',mapping.to,next=>{const copy=E.clone(value);copy.mappings[at].to=next;delete copy.mappings[at].value;change(copy);},'number',null,disabled),E.control('Display text',mapping.text,next=>{const copy=E.clone(value);copy.mappings[at].text=next;change(copy);},null,null,disabled),...E.listControls(mappings,at,next=>{const copy=E.clone(value);copy.mappings=next;change(copy);},disabled)])));
                rows.push(E.button('Add value mapping',()=>change(Object.assign({},value,{mappings:[...E.clone(mappings),{value:'',text:''}]})),disabled));
                const thresholds=value.thresholds || [];thresholds.forEach((threshold,at)=>rows.push(h('div',{class:'row q-gutter-sm'},[E.control('Threshold value',threshold.value,next=>{const copy=E.clone(value);copy.thresholds[at].value=next;change(copy);},'number',null,disabled),E.control('Threshold color',threshold.color,next=>{const copy=E.clone(value);copy.thresholds[at].color=next;change(copy);},'select',['positive','warning','negative','primary','secondary','info','accent'],disabled),...E.listControls(thresholds,at,next=>{const copy=E.clone(value);copy.thresholds=next;change(copy);},disabled)])));
                rows.push(E.button('Add threshold',()=>change(Object.assign({},value,{thresholds:[...E.clone(thresholds),{value:0,color:'warning'}]})),disabled));
                return h('fieldset',{class:'m-report-editor-group'},[h('legend',title),...rows]);
            };
            const overrides=config.overrides || [];
            return h('section',[settings(config.defaults || {},value=>this.change('defaults',value),'Field defaults'),...overrides.map((override,at)=>h('fieldset',{class:'m-report-editor-group'},[h('legend','Field override '+(at+1)),E.control('Match field name',override.match && override.match.name,value=>this.change('overrides.'+at+'.match',{name:value}),null,null,disabled),E.control('Match regular expression',override.match && override.match.regex,value=>this.change('overrides.'+at+'.match',{regex:value}),null,null,disabled),E.control('Match field type',override.match && override.match.type,value=>this.change('overrides.'+at+'.match',{type:value}),'select',['','number','string','time','boolean'],disabled),settings(override.config || {},value=>this.change('overrides.'+at+'.config',value),'Override values'),...E.listControls(overrides,at,value=>this.change('overrides',value),disabled)])),E.button('Add field override',()=>this.change('overrides',[...E.clone(overrides),{match:{name:''},config:{}}]),disabled)]);
        }
    };
    components['m-report-variable-editor']={
        props:{value:{type:Array,default:()=>[]},datasets:{type:Array,default:()=>[]},disabled:Boolean},emits:['change'],
        methods:{change(at,path,value){const copy=E.clone(this.value);E.set(copy[at],path,value);this.$emit('change',copy);}},
        render(){const h=reportElement,disabled=this.disabled;
            return h('section',[...this.value.map((variable,at)=>{const controls=[],put=(label,path,type,choices)=>controls.push(E.control(label,E.get(variable,path),value=>this.change(at,path,value),type,choices,disabled));
                put('Variable name','name');put('Label','label');put('Kind','kind','select',['query','custom','constant','interval','text','groupBy']);put('Dataset','datasetId','select',[{value:'',text:'All query datasets'},...this.datasets.map(item=>({value:item.id,text:item.title || item.id}))]);put('Field','field');put('Multiple values','multi','checkbox');put('Include All','includeAll','checkbox');
                controls.push(E.control('Default value',Array.isArray(variable.default)?variable.default.join(','):variable.default,value=>this.change(at,'default',variable.multi?E.list(value):value),null,null,disabled));
                const options=variable.options || [];options.forEach((option,index)=>{const item=typeof option==='object'?option:{value:option,text:String(option)};controls.push(h('div',{class:'row q-gutter-sm'},[E.control('Option value',item.value,value=>{const copy=E.clone(options);copy[index]={value,text:item.text};this.change(at,'options',copy);},null,null,disabled),E.control('Option label',item.text,value=>{const copy=E.clone(options);copy[index]={value:item.value,text:value};this.change(at,'options',copy);},null,null,disabled),...E.listControls(options,index,value=>this.change(at,'options',value),disabled)]));});
                controls.push(E.button('Add variable option',()=>this.change(at,'options',[...E.clone(options),{value:'',text:''}]),disabled));
                return h('fieldset',{class:'m-report-editor-group'},[h('legend','Variable '+(at+1)),...controls,...E.listControls(this.value,at,value=>this.$emit('change',value),disabled)]);
            }),E.button('Add variable',()=>this.$emit('change',[...E.clone(this.value),{name:'variable'+(this.value.length+1),kind:'custom',options:[],default:''}]),disabled)]);
        }
    };
    components['m-report-layout-editor']={
        props:{value:{type:Object,default:()=>({type:'autoGrid',items:[]})},panelIds:{type:Array,default:()=>[]},variableNames:{type:Array,default:()=>[]},disabled:Boolean},emits:['change'],
        render(){const h=reportElement,disabled=this.disabled;
            const render=(node,change,depth)=>{if(depth>12)return h('p',{role:'alert'},'Layout nesting exceeds 12 levels');const items=node.items || node.children || [],type=node.type || 'autoGrid';
                const setItems=next=>change(Object.assign({},node,{items:next}));
                return h('fieldset',{class:'m-report-editor-group'},[h('legend','Layout level '+(depth+1)),E.control('Layout type',type,value=>change(E.layout(value,E.panelIds(node))), 'select',['autoGrid','grid','rows','tabs'],disabled),
                    ...items.map((item,at)=>{const update=value=>{const next=E.clone(items);next[at]=value;setItems(next);};return h('div',{class:'m-report-editor-layout-item'},[
                        type==='rows'||type==='tabs'?h('div',[E.control(type==='rows'?'Row title':'Tab title',item.title,value=>update(Object.assign({},item,{title:value})),null,null,disabled),type==='rows'?E.control('Initially collapsed',item.collapsed,value=>update(Object.assign({},item,{collapsed:value})),'checkbox',null,disabled):null,
                            this.variableNames.length?E.control('Repeat for each value of',item.repeat && item.repeat.variable || '',value=>{const next=Object.assign({},item);if(value)next.repeat={variable:value};else delete next.repeat;update(next);},'select',[{value:'',text:'No repeat'},...this.variableNames],disabled):null,render(item.layout || {type:'autoGrid',items:[]},value=>update(Object.assign({},item,{layout:value})),depth+1)]):
                        h('div',[E.control('Panel',typeof item==='string'?item:item.panelId,value=>update(Object.assign({},typeof item==='object'?item:{},{panelId:value})),'select',this.panelIds,disabled),...(type==='grid'?['x','y','w','h'].map(key=>E.control({x:'Column (0–23)',y:'Row',w:'Width (1–24)',h:'Height'}[key],item[key],value=>update(Object.assign({},item,{[key]:value})),'number',null,disabled)):[])]),...E.listControls(items,at,setItems,disabled)]);}),
                    E.button(type==='rows'?'Add row':type==='tabs'?'Add tab':'Add panel placement',()=>setItems([...E.clone(items),type==='rows'||type==='tabs'?{title:type==='rows'?'Row':'Tab',layout:{type:'autoGrid',items:[]}}:{panelId:this.panelIds[0] || '',...(type==='grid'?{x:0,y:0,w:12,h:1}:{})}]),disabled)]);
            };return render(this.value,value=>this.$emit('change',value),0);
        }
    };
    components['m-report-composition-editor']={
        inject:{mForm:{default:null}},props:{name:{type:String,default:'definitionJson'},dashboards:{type:Array,default:()=>[]},readOnly:Boolean},
        computed:{body(){try{return JSON.parse(this.mForm.fields[this.name] || '{}');}catch(_){return null;}}},
        methods:{write(body){if(!this.readOnly)this.mForm.fields[this.name]=JSON.stringify(body,null,2);},change(path,value){const copy=E.clone(this.body);E.set(copy,path,value);this.write(copy);}},
        render(){const h=reportElement,body=this.body,disabled=this.readOnly;if(!body || typeof body!=='object')return h('p',{role:'alert'},'Correct the JSON to use the report editor');const rows=body.dashboards || [];
            if(body.kind==='playlist'){const items=body.playlist || [];return h('section',{class:'m-report-editor'},[h('h4','Playlist options'),E.control('Seconds per dashboard',body.seconds || 30,value=>this.change('seconds',value),'number',null,disabled),...items.map((entry,at)=>h('fieldset',{class:'m-report-editor-group'},[h('legend','Playlist item '+(at+1)),E.control('Dashboard',entry.definitionId,value=>this.change('playlist.'+at+'.definitionId',value),'select',this.dashboards.map(item=>({value:item.id,text:item.title || item.id})),disabled),...E.listControls(items,at,value=>this.change('playlist',value),disabled)])),E.button('Add playlist dashboard',()=>this.change('playlist',[...E.clone(items),{definitionId:this.dashboards[0] && this.dashboards[0].id || ''}]),disabled)]);}
            return h('section',{class:'m-report-editor'},[h('h4','Report composition'),E.control('Orientation',body.orientation || 'portrait',value=>this.change('orientation',value),'select',['portrait','landscape'],disabled),E.control('Paper',body.paper || 'letter',value=>this.change('paper',value),'select',[{value:'letter',text:'Letter'},{value:'a4',text:'A4'}],disabled),E.control('Report layout',body.layout || 'grid',value=>this.change('layout',value),'select',['grid','rows'],disabled),E.control('Appendix',body.appendix,value=>this.change('appendix',value),'checkbox',null,disabled),
                ...rows.map((entry,at)=>h('fieldset',{class:'m-report-editor-group'},[h('legend','Dashboard '+(at+1)),E.control('Dashboard',entry.dashboardRef,value=>this.change('dashboards.'+at+'.dashboardRef',value),'select',this.dashboards.map(item=>({value:item.id,text:item.title || item.id})),disabled),E.control('From',entry.from,value=>this.change('dashboards.'+at+'.from',value),null,null,disabled),E.control('Through',entry.thru,value=>this.change('dashboards.'+at+'.thru',value),null,null,disabled),
                    ...Object.entries(entry.variables || {}).map(([name,value])=>h('div',{class:'row q-gutter-sm'},[E.control('Variable name',name,next=>{const variables=Object.assign({},entry.variables);delete variables[name];variables[next]=value;this.change('dashboards.'+at+'.variables',variables);},null,null,disabled),E.control('Value',Array.isArray(value)?value.join(','):value,next=>{const variables=Object.assign({},entry.variables);variables[name]=next;this.change('dashboards.'+at+'.variables',variables);},null,null,disabled),E.button('Remove variable',()=>{const variables=Object.assign({},entry.variables);delete variables[name];this.change('dashboards.'+at+'.variables',variables);},disabled)])),
                    E.button('Add dashboard variable',()=>{const variables=Object.assign({},entry.variables);let name='variable';while(name in variables)name+='-new';variables[name]='';this.change('dashboards.'+at+'.variables',variables);},disabled),...E.listControls(rows,at,value=>this.change('dashboards',value),disabled)])),
                E.button('Add dashboard to report',()=>this.change('dashboards',[...E.clone(rows),{dashboardRef:this.dashboards[0] && this.dashboards[0].id || '',variables:{},from:'now-7d',thru:'now'}]),disabled)]);
        }
    };

    components['m-report-value-filter']={
        props:{datasetId:String,field:String,value:null,label:String,link:String,filters:{type:Array,default:()=>[]},range:Object,hideValue:Boolean},
        data:()=>({open:false,error:''}),
        methods:{apply(negated){try{const pill={datasetId:this.datasetId,query:{field:{name:this.field,op:this.value==null?'exists':'eq',...(this.value==null?{}:{value:this.value})}},negated:this.value==null?!negated:negated,label:this.field+': '+report.format(this.value,{}),disabled:false,pinned:false};root.location.assign(report.filterUrl(pill,{filters:this.filters,range:this.range}));}catch(error){this.error=String(error.message || error);}}},
        render(){const h=reportElement,text=this.label ?? report.format(this.value,{});return h('span',{class:'m-report-value-filter','data-report-filter-field':this.field},[this.hideValue?null:this.link?h('a',{href:report.safeLink(this.link)},text):h('span',text),E.button('Filter',()=>{this.open=!this.open;}),this.open?h('span',{role:'menu'},[E.button('Filter for',()=>this.apply(false)),E.button('Filter out',()=>this.apply(true)),E.button('Cancel',()=>{this.open=false;})]):null,this.error?h('span',{role:'alert'},this.error):null]);}
    };
    components["m-report-definition-editor"] = {
        inject: { mForm: { default: null } },
        props: { name: { type: String, default: "definitionJson" }, libraries: { type: Array, default: () => [] }, datasets: { type: Array, default: () => [] }, readOnly: Boolean, panelOnly: Boolean, queryOnly:Boolean, heading:String, saveHint:String,
            // the library panel editor where the app mounts it (Definition.xml), at its server path
            panelEditor: { type: String, default: "/apps/dashboards/Definition" } },
        // The panel chosen first is the one the URL names (panelId, from a panel's Edit menu item).
        data: () => ({ selected: (() => { try { return new root.URL(root.location.href).searchParams.get("panelId") || ""; } catch (_) { return ""; } })(), optionSearch: "", libraryId: "", error: "",queryAt:0,transformScope:"panel",
            previewFrame: null, previewError: "", previewing: false }),
        computed: {
            body() { try { const value = JSON.parse(this.mForm && this.mForm.fields[this.name] || "{}"); return !value || Array.isArray(value) || typeof value !== "object" ? null : this.queryOnly ? {panels:{panel:{queries:value.queries || [value],transformations:value.queries?value.transformations || []:[]}},queryEnvelope:value.queries?value:{}} : this.panelOnly ? { panels: { panel: value } } : value; } catch (_) { return null; } },
            panels() { return this.body && this.body.panels || {}; },
            selectedId() { return this.selected && this.panels[this.selected] ? this.selected : Object.keys(this.panels)[0]; }
        },
        methods: {
            write(body) { if (!this.readOnly && this.mForm) this.mForm.fields[this.name] = JSON.stringify(this.queryOnly ? Object.assign({},body.queryEnvelope,{queries:body.panels.panel.queries,transformations:body.panels.panel.transformations}) : this.panelOnly ? body.panels.panel : body, null, 2); },
            update(path, value) {
                const body = this.body, id = this.selectedId;
                if (!body || !id || this.panels[id].panelRef) return;
                let target = body.panels[id];
                const parts = path.split(".");
                for (let at=0;at<parts.length-1;at++) { const key=parts[at];target=target[key] || (target[key]=/^\d+$/.test(parts[at+1])?[]:{}); }
                if (value === undefined) delete target[parts[parts.length - 1]];
                else target[parts[parts.length - 1]] = value;
                this.write(body);
            },
            add(copy) {
                const body = this.body;
                if (!body) return;
                body.panels = body.panels || {};
                let id = copy ? this.selectedId + "-copy" : "panel-" + Date.now().toString(36);
                while (body.panels[id]) id += "-copy";
                body.panels[id] = copy ? JSON.parse(JSON.stringify(body.panels[this.selectedId])) : { title: "New panel", visualization: "table", queries: [{ datasetId: "otel_metrics", mode: "documents", pageSize: 100 }] };
                this.selected = id; this.write(body);
            },
            remove() { const body = this.body; if (body && this.selectedId) { delete body.panels[this.selectedId]; this.write(body); } },
            library(unlink) {
                const body = this.body;
                if (!body) return;
                const reference = unlink ? this.panels[this.selectedId].panelRef : this.libraryId;
                const definition = this.libraries.find((item) => item.id === reference);
                if (!definition) return;
                body.panels = body.panels || {};
                const id = unlink ? this.selectedId : "library-" + Date.now().toString(36);
                body.panels[id] = unlink ? JSON.parse(JSON.stringify(definition.body)) : { panelRef: definition.id };
                this.selected = id; this.write(body);
            },
            layout(type) {
                const body = this.body;
                if (!body) return;
                const ids = Object.keys(body.panels || {});
                const auto = { type: "autoGrid", items: ids.map((panelId) => ({ panelId })) };
                body.layout = type === "grid" ? { type, items: ids.map((panelId, at) => ({ panelId, x: at % 2 * 12, y: Math.floor(at / 2), w: 12, h: 1 })) } :
                    type === "rows" ? { type, items: [{ title: "Row", layout: auto }] } : type === "tabs" ? { type, items: [{ title: "Tab", layout: auto }] } : auto;
                this.write(body);
            },
            updateBody(path,value){const body=this.body;if(!body)return;E.set(body,path,value);this.write(body);},
            // Run the selected panel's queries (the report query REST service, as the viewer) for suggestions from the real frame.
            async preview(){const panel=this.panels[this.selectedId];if(!panel || panel.panelRef)return;this.previewing=true;this.previewError='';
                try {const response=await root.fetch('/rest/s1/moqui/reports/query',{method:'POST',credentials:'same-origin',headers:{'Content-Type':'application/json',Accept:'application/json','X-CSRF-Token':moqui.sessionToken || ''},
                        body:JSON.stringify({query:{queries:panel.queries || [],transformations:panel.transformations || [],from:panel.time && panel.time.from || 'now-1h',thru:panel.time && panel.time.thru || 'now'}})});
                    const result=await response.json().catch(()=>null);
                    if(!response.ok || !result || result.errors || result.error)throw new Error(result && (result.errors || result.error) || 'Request failed ('+response.status+')');
                    this.previewFrame=(result.frames || [])[0] || {fields:[]};
                } catch(error){this.previewError='The data could not be checked: '+String(error && error.message || error);}
                finally{this.previewing=false;}
            },
            queries(action){const body=this.body,panel=body && body.panels[this.selectedId];if(!panel || panel.panelRef)return;const queries=panel.queries=panel.queries || [];
                if(action==='add'||action==='duplicate'){queries.push(action==='duplicate' && queries[this.queryAt]?E.clone(queries[this.queryAt]):{datasetId:this.datasets[0] && this.datasets[0].id || 'otel_logs',mode:'documents',pageSize:100});this.queryAt=queries.length-1;}
                if(action==='remove'){queries.splice(this.queryAt,1);this.queryAt=Math.max(0,this.queryAt-1);}
                if(action==='up' && this.queryAt>0){E.move(queries,this.queryAt,-1);this.queryAt--;}
                if(action==='down' && this.queryAt<queries.length-1){E.move(queries,this.queryAt,1);this.queryAt++;}
                this.write(body);
            },
            aggregation(add, at) {
                const body=this.body,panel=body && body.panels[this.selectedId];if (!panel || panel.panelRef) return;
                panel.queries=panel.queries || [{}];const query=panel.queries[Math.min(this.queryAt,panel.queries.length-1)],items=query.aggregations=query.aggregations || [];
                if (add) { query.mode='aggregations';items.push({id:'metric'+(items.length+1),type:'sum',role:'metric',params:{field:'sum'}}); }
                else items.splice(at,1);this.write(body);
            },
            transformation(add, at) {
                const body=this.body,panel=body && body.panels[this.selectedId];if (!panel || panel.panelRef) return;
                const items=panel.transformations=panel.transformations || [];
                if (add) items.push({type:'limit',count:100});else items.splice(at,1);this.write(body);
            },
            position(key, value) {
                const body = this.body;
                if (!body || !body.layout || body.layout.type !== "grid") return;
                const item = (body.layout.items || []).find((item) => item.panelId === this.selectedId);
                if (item) { item[key] = Number(value); this.write(body); }
            }
        },
        render() {
            const h = reportElement;
            if (!this.body) return h("p", { role: "alert" }, "Correct the JSON below to use the panel options.");
            const panel = this.panels[this.selectedId] || {}, options = [];
            const read = (path) => path.split(".").reduce((value, key) => value && value[key], panel);
            const input = (label, path, type, choices) => {
                if (this.optionSearch && !label.toLowerCase().includes(this.optionSearch.toLowerCase())) return;
                options.push(E.control(label, read(path), value => this.update(path, value), type, choices, this.readOnly,
                    "col-12 col-sm-6 col-lg-4"));
            };
            const queryAt=Math.min(this.queryAt,Math.max(0,(panel.queries || []).length-1)),queryPrefix='queries.'+queryAt+'.';
            if(!this.queryOnly)input("Panel title", "title");
            if(!this.queryOnly)input("Visualization", "visualization", "select", ["timeSeries", "line", "area", "bar", "stat", "gauge", "barGauge", "table", "pie", "donut", "heatmap", "stateTimeline", "logs", "traceWaterfall", "text", "funnel", "nodeGraph", "flameGraph", "geomap"].map((value) => ({ value, text: T(report.visualizationLabels[value] || value) })));
            if(!this.queryOnly && !this.optionSearch && !panel.panelRef){const suggested=report.suggestVisualizations(this.previewFrame?report.frameShape(this.previewFrame):report.queryShape(panel)).slice(0,4);
                options.push(h('div',{class:'m-report-suggestions col-12 row items-center q-gutter-xs',role:'group','aria-label':'Suggested visualizations'},[h('span',this.previewFrame?'Suggested from the data:':'Suggested from the query:'),
                    ...suggested.map(item=>h('button',{type:'button',class:'q-btn q-pa-xs',disabled:this.readOnly,'aria-pressed':(panel.visualization || 'table')===item.visualization?'true':'false','data-visualization':item.visualization,onClick:()=>this.update('visualization',item.visualization)},item.label+' ('+item.reason+')')),
                    E.button(this.previewing?'Checking the data…':'Check with the data',this.preview,this.previewing || !(panel.queries || []).length),this.previewError?h('span',{role:'alert',class:'text-negative'},this.previewError):null]));}
            if(!this.queryOnly && panel.visualization==='text'){options.push(E.control('Markdown text',panel.text || '',value=>this.update('text',value),'textarea',null,this.readOnly,'col-12'));options.push(h('p',{class:'col-12 text-caption'},'Variables: ${name} or $name, and ${__from} and ${__thru} for the time range. Values show as text.'));}
            if(!this.queryOnly && panel.visualization==='bar')input('Bars across (categories down the side)','horizontal','checkbox');
            if(!this.queryOnly && (panel.visualization || 'table')==='table')options.push(E.control('Table footer calculations (comma separated: sum, mean, min, max, count, last)',panel.footer && panel.footer.calculations || [],value=>this.update('footer',value.length?{calculations:value}:undefined),'list',null,this.readOnly,'col-12'));
            if(!this.queryOnly && !this.panelOnly && !this.optionSearch){const names=(this.body.variables || []).map(variable=>variable.name).filter(Boolean);
                options.push(E.control('Repeat for each value of',panel.repeat && panel.repeat.variable || '',value=>this.update('repeat',value?Object.assign({},panel.repeat,{variable:value}):undefined),'select',[{value:'',text:'No repeat'},...names],this.readOnly));
                if(panel.repeat && panel.repeat.variable){input('Repeat direction','repeat.direction','select',[{value:'h',text:'Across'},{value:'v',text:'Down'}]);input('Most copies per row','repeat.maxPerRow','number');}}
            if(!this.queryOnly && panel.visualization==='heatmap'){input('Heatmap histogram field','heatmap.field');input('Heatmap bucket bound unit','heatmap.unit');}
            options.push(h('h3',{class:'col-12 text-subtitle1 q-mb-none'},'Data queries'));
            options.push(h('div',{class:'col-12 row items-end q-gutter-sm'},[E.control('Selected query',queryAt,value=>{this.queryAt=Number(value);},'select',(panel.queries || []).map((query,at)=>({value:at,text:'Query '+(at+1)+' · '+(query.datasetId || 'choose dataset')}))),E.button('Add query',()=>this.queries('add'),this.readOnly),E.button('Duplicate query',()=>this.queries('duplicate'),this.readOnly || !(panel.queries || []).length),E.button('Remove query',()=>this.queries('remove'),this.readOnly || !(panel.queries || []).length),E.button('Move query up',()=>this.queries('up'),this.readOnly || !queryAt),E.button('Move query down',()=>this.queries('down'),this.readOnly || queryAt>=(panel.queries || []).length-1)]));
            input("Dataset", queryPrefix+"datasetId", "select", this.datasets.map((dataset) => ({ value: dataset.id, text: dataset.title || dataset.id })));
            // the parameters the query's dataset declares (list#Datasets with parameterChoices), a field each and a select
            // where it has choices; one left empty is taken out of the query (docs/tools/Monitoring.md, A dataset's parameters)
            const queryDataset=this.datasets.find(dataset=>dataset.id===((panel.queries || [])[queryAt] || {}).datasetId);
            for(const parameter of (queryDataset && Array.isArray(queryDataset.parameters) ? queryDataset.parameters : [])){
                const label=(parameter.label || parameter.name)+(parameter.optional?' (optional)':''),path=queryPrefix+'parameters.'+parameter.name,current=read(path);
                if(this.optionSearch && !label.toLowerCase().includes(this.optionSearch.toLowerCase()))continue;
                let choices=null;
                if(Array.isArray(parameter.choices)){choices=[{value:'',text:parameter.optional?T('None'):T('Choose')},...parameter.choices.map(choice=>({value:choice.value,text:choice.label || choice.value}))];
                    if(current!=null && current!=='' && !choices.some(choice=>choice.value===String(current)))choices.push({value:String(current),text:String(current)});}
                options.push(E.control(label,current==null?'':current,value=>this.update(path,value===''||value==null?undefined:parameter.kind==='number'?Number(value):value),
                    choices?'select':parameter.kind==='number'?'number':undefined,choices,this.readOnly,'col-12 col-sm-6 col-lg-4 m-report-dataset-parameter'));
            }
            input("Query string", queryPrefix+"queryString");
            input("Query mode", queryPrefix+"mode", "select", ["aggregations", "documents", { value: "serviceMap", text: "service map (spans)" }, { value: "flame", text: "flame graph (spans)" }]);
            const aggregationRows=((panel.queries || [])[queryAt] || {}).aggregations || [];
            aggregationRows.forEach((aggregation,at)=>{
                const firstOption=options.length;
                const prefix=queryPrefix+'aggregations.'+at+'.';
                input('Aggregation '+(at+1)+' ID',prefix+'id');
                input('Aggregation '+(at+1)+' type',prefix+'type','select',['value_count','sum','min','max','avg','terms','date_histogram','cardinality','percentiles','histogram_merge']);
                input('Aggregation '+(at+1)+' role',prefix+'role','select',['metric','x-axis','series']);
                input('Aggregation '+(at+1)+' field',prefix+'params.field');
                if (aggregation.type==='terms') {input('Aggregation '+(at+1)+' top values',prefix+'params.size','number');input('Aggregation '+(at+1)+' Missing label',prefix+'params.missing');input('Aggregation '+(at+1)+' Other bucket',prefix+'params.other_bucket','checkbox');input('Aggregation '+(at+1)+' Other label',prefix+'params.other_bucket_key');input('Aggregation '+(at+1)+' Minimum count',prefix+'params.min_doc_count','number');}
                if (aggregation.type==='percentiles') options.push(E.control('Percentiles',aggregation.params && aggregation.params.percents || [50,95,99],value=>this.update(prefix+'params.percents',value.map(Number)),'list',null,this.readOnly));
                if (aggregation.type==='histogram_merge') options.push(E.control('Stored histogram bounds',aggregation.params && aggregation.params.bounds || [],value=>this.update(prefix+'params.bounds',value.map(Number)),'list',null,this.readOnly));
                if (aggregation.type==='date_histogram') input('Aggregation '+(at+1)+' interval',prefix+'params.interval');
                options.push(h('div',{class:'col-12'},[E.button('Remove aggregation '+(at+1),()=>this.aggregation(false,at),this.readOnly)]));
                options.push(h('fieldset',{class:'col-12 m-report-editor-group'},[h('legend','Aggregation '+(at+1)),h('div',{class:'row q-col-gutter-sm'},options.splice(firstOption))]));
            });
            options.push(h('div',{class:'col-12'},[E.button('Add aggregation',()=>this.aggregation(true),this.readOnly)]));
            input('Query time from',queryPrefix+'from');input('Query time through',queryPrefix+'thru');input('Document page size',queryPrefix+'pageSize','number');
            options.push(E.control('Transformations apply to',this.transformScope,value=>{this.transformScope=value;},'select',[{value:'panel',text:'Combined query frames'},{value:'query',text:'Selected query'}],this.readOnly));
            const transformPrefix=this.transformScope==='query'?queryPrefix+'transformations':'transformations';
            options.push(h(components['m-report-transform-editor'],{class:'col-12',value:read(transformPrefix) || [],disabled:this.readOnly,onChange:value=>this.update(transformPrefix,value)}));
            if(!this.queryOnly){
            options.push(h('h3',{class:'col-12 text-subtitle1 q-mb-none'},'Display and time overrides'));
            input("Field unit", "fieldConfig.defaults.unit");
            input("Decimal places", "fieldConfig.defaults.decimals", "number");
            input("Field minimum", "fieldConfig.defaults.min", "number");
            input("Field maximum", "fieldConfig.defaults.max", "number");
            input("No-value text", "fieldConfig.defaults.noValue");
            input("Compare previous period", "comparePrevious", "checkbox");
            input("Panel time from override", "time.from"); input("Panel time through override", "time.thru");
            }else input("Compare previous period",queryPrefix+"comparePrevious","checkbox");
            const layout = this.body.layout || {};
            if (layout.type === "grid") {
                const item = (layout.items || []).find((item) => item.panelId === this.selectedId) || {};
                for (const [key, label] of [["x", "Grid column (0–23)"], ["y", "Grid row"], ["w", "Width in columns (1–24)"], ["h", "Height in rows"]]) {
                    if (!this.optionSearch || label.toLowerCase().includes(this.optionSearch.toLowerCase())) options.push(
                        E.control(label, item[key], value => this.position(key, value), "number", null, this.readOnly, "col-12 col-sm-6 col-lg-4"));
                }
            }
            return h("section", { class: "m-report-editor q-pa-md", style: { border: "1px solid var(--m-border)", borderRadius: "4px" } }, [h("h2", {class:"text-h6 q-mt-none q-mb-sm"}, T(this.heading || (this.queryOnly ? "Query options" : "Panel options"))),
                (this.panelOnly || this.queryOnly) ? null : h("div", { class: "row items-end q-gutter-sm" }, [
                    E.control("Selected panel", this.selectedId || "", value => { this.selected = value; }, "select", Object.keys(this.panels).map(id => ({value:id,text:this.panels[id].title || id}))),
                    E.button("Add panel", () => this.add(false), this.readOnly),
                    E.button("Duplicate", () => this.add(true), this.readOnly || !this.selectedId),
                    E.button("Remove", this.remove, this.readOnly || !this.selectedId),
                    E.control("Layout", layout.type || "autoGrid", value => this.layout(value), "select", [
                        {value:"autoGrid",text:"Automatic grid"},{value:"grid",text:"Custom grid"},{value:"rows",text:"Rows"},{value:"tabs",text:"Tabs"}
                    ], this.readOnly)]),
                (this.panelOnly || this.queryOnly) ? null : h("div", { class: "row items-end q-gutter-sm q-py-sm" }, [
                    E.control("Library panel", this.libraryId, value => { this.libraryId = value; }, "select", [{value:"",text:"Choose a panel"}, ...this.libraries.map(item => ({value:item.id,text:item.title}))], this.readOnly),
                    E.button("Add library reference", () => this.library(false), this.readOnly || !this.libraryId)]),
                panel.panelRef ? h("p", ["Library panel: " + panel.panelRef + " ", h("a", { href: report.appPath(this.panelEditor + "?definitionId=" + encodeURIComponent(panel.panelRef)) }, "Edit library panel"), " ",
                    E.button("Unlink as copy", () => this.library(true), this.readOnly)]) :
                    h("div", [h("label", {class:"m-report-editor-control full-width q-my-sm"}, [h("span", T(this.queryOnly ? "Search query options" : "Search panel options")),
                        h("input", { type: "search", placeholder: T(this.queryOnly ? "Search query options" : "Search panel options"), value: this.optionSearch, onInput: (event) => { this.optionSearch = event.target.value; } })]),
                        h("div", {class:"row q-col-gutter-sm"}, options)]),
                !this.queryOnly && !panel.panelRef && !this.optionSearch ? h('details',[h('summary','Field overrides, mappings and thresholds'),h(components['m-report-field-editor'],{value:panel.fieldConfig || {},disabled:this.readOnly,onChange:value=>this.update('fieldConfig',value)})]):null,
                !this.panelOnly && !this.queryOnly ? h('details',[h('summary','Dashboard variables'),h(components['m-report-variable-editor'],{value:this.body.variables || [],datasets:this.datasets,disabled:this.readOnly,onChange:value=>this.updateBody('variables',value)})]):null,
                !this.panelOnly && !this.queryOnly ? h('details',[h('summary','Nested rows, tabs and panel placements'),h(components['m-report-layout-editor'],{value:this.body.layout || E.layout('autoGrid',Object.keys(this.panels)),panelIds:Object.keys(this.panels),variableNames:(this.body.variables || []).map(variable=>variable.name).filter(Boolean),disabled:this.readOnly,onChange:value=>this.updateBody('layout',value)})]):null,
                h("p", {class:"text-caption q-mt-md q-mb-none"}, T(this.readOnly ? "This definition is read only. Save a copy above to make changes." : this.saveHint || (this.queryOnly ? "Options update the query below. Save the form to keep the changes." : "Options update the definition below. Save a version to keep the changes.")))]);
        }
    };
    components["m-log-tail"] = {
        props: { url: { type: String, required: true }, params: { type: Object, default: () => ({}) } },
        data: () => ({ active: false, hits: [], cursor: null, error: "", removed: 0, timer: null, loading: false }),
        beforeUnmount() { root.clearInterval(this.timer); },
        methods: {
            toggle() {
                this.active = !this.active; root.clearInterval(this.timer);
                if (this.active) { this.poll(); this.timer = root.setInterval(() => { if (!root.document.hidden) this.poll(); }, 2000); }
            },
            async poll() {
                if (this.loading) return;
                this.loading = true;
                try {
                    const result = await moqui.request(this.url, { params: Object.assign({}, this.params, this.cursor ? { cursor: JSON.stringify(this.cursor) } : {}) });
                    if (!result.json || result.status >= 400) throw new Error(result.json && result.json.error || "Telemetry request failed");
                    const merged = report.mergeLogHits(this.hits, result.json.hits || [], 500);
                    this.hits = merged.hits; this.removed += merged.removed;
                    this.cursor = result.json.nextCursor || this.cursor; this.error = "";
                } catch (error) { this.error = String(error); }
                finally { this.loading = false; }
            }
        },
        render() {
            const h = reportElement;
            return h("section", { class: "q-pa-sm" }, [h("button", { type: "button", class: "q-btn q-pa-xs", "aria-pressed": this.active, onClick: this.toggle }, this.active ? "Pause live tail" : "Start live tail"),
                this.error ? h("p", { role: "alert", class: "text-negative" }, this.error + " — telemetry is unavailable") : null,
                this.removed ? h("p", this.removed + " older entries removed from this view; search or export to read them") : null,
                this.active || this.hits.length ? h("div", { role: "log", "aria-live": "off", style: { maxHeight: "420px", overflow: "auto", fontFamily: "monospace" } },
                    this.hits.length ? this.hits.map((hit) => {
                        const doc = hit.body || {}, trace = doc.trace_id;
                        return h("details", { key: hit.documentId + ":" + hit.id, class: "q-py-xs" }, [
                            h("summary", { style: { color: Number(doc.severity_number) >= 17 ? "var(--q-negative)" : undefined } },
                                report.format(doc.timestamp || doc.start, { type: "time" }) + " " + (doc.severity_text || "") + " " + String(doc.body || doc.name || "").slice(0, 500)),
                            trace ? h("a", { href: report.appPath(MONITOR_PATH + "/TraceDetail?traceId=" + encodeURIComponent(trace)) }, "Open trace") : null,
                            h("pre", { style: { whiteSpace: "pre-wrap", overflowWrap: "anywhere" } }, JSON.stringify(doc, null, 2)) ]);
                    }) : [h("p", "No new telemetry. This does not establish health.")]) : null ]);
        }
    };
    components["m-trace-waterfall"] = {
        props: { spans: { type: Array, default: () => [] } }, emits: ["select"],
        data: () => ({ selected: null }),
        render() {
            const h = reportElement, rows = report.waterfall(this.spans);
            if (!rows.length) return h("p", { role: "status" }, "No spans in this time range. Telemetry may be missing.");
            const statusClass = (status) => status === "ERROR" ? "text-negative" : status === "OK" ? "text-positive" : "m-muted";
            const selected = this.selected && rows.find((row) => row.span === this.selected || row.span.span_id === this.selected.span_id);
            const summary = selected && report.spanSummary(selected.span);
            const metadata = summary ? [[T("Duration"), selected.duration.toFixed(2) + " ms"], [T("HTTP status"), summary.httpStatus],
                [T("Method"), summary.method], [T("Route"), summary.route], [T("Started"), report.format(summary.start, { type: "time" })]] : [];
            return h("div", { class: "m-trace-waterfall" }, [
                h("div", { class: "m-trace-columns m-muted", "aria-hidden": "true" }, [h("span", T("Span")), h("span", T("Timeline")), h("span", T("Duration"))]),
                ...rows.map((row) => {
                    const info = report.spanSummary(row.span), ai = report.genAiLabel(row.span);
                    const name = row.span.name || T("Unnamed span");
                    return h("button", { type: "button", class: "m-trace-row", key: row.span.span_id,
                        onClick: () => { this.selected = row.span; this.$emit("select", row.span); },
                        "aria-pressed": !!selected && selected.span.span_id === row.span.span_id,
                        "aria-label": name + (info.status === "ERROR" ? ", ERROR" : "") + ", " + row.duration.toFixed(2) + " milliseconds" }, [
                        h("span", { class: "m-trace-name", style: { "--m-trace-indent": Math.min(row.depth, 8) * 12 + "px" } }, [
                            h("span", { class: "m-trace-name-label", title: name }, name + (row.missingParent ? " (parent unavailable)" : "")),
                            info.status === "ERROR" ? h("span", { class: "m-trace-status text-negative" }, "ERROR") : null,
                            ai ? h("span", { class: "m-trace-context m-muted" }, ai) : null]),
                        h("span", { class: "m-trace-track", "aria-hidden": "true" }, [
                            h("span", { class: ["m-trace-bar", info.status === "ERROR" ? "m-trace-bar-error" : ""],
                                style: { left: row.left + "%", width: row.width + "%" } })]),
                        h("span", { class: "m-trace-duration", "aria-hidden": "true" }, row.duration.toFixed(2) + " ms")]);
                }),
                selected ? h("section", { class: "m-trace-detail", "aria-label": T("Selected span") }, [
                    h("div", { class: "m-trace-detail-heading" }, [h("h3", selected.span.name || T("Unnamed span")),
                        h("span", { class: ["m-trace-status", statusClass(summary.status)] }, String(summary.status))]),
                    summary.status === "ERROR" || (summary.error !== undefined && summary.error !== null && summary.error !== "") ? h("p", { class: "m-trace-error text-negative" },
                        [h("strong", T("Error") + ": "), summary.error !== undefined && summary.error !== null && summary.error !== ""
                            ? String(summary.error) : T("No error message was recorded.")]) : null,
                    h("dl", { class: "m-trace-metadata" }, metadata.filter((entry) => entry[1] !== undefined && entry[1] !== null && entry[1] !== "").map(([label, value]) =>
                        h("div", [h("dt", { class: "m-muted" }, label), h("dd", String(value))]))),
                    h("details", { key: selected.span.span_id, class: "m-trace-raw" }, [h("summary", T("Raw span data")),
                        h("pre", JSON.stringify(selected.span, null, 2))])]) : null ]);
        }
    };
    // A browser session replay (Monitor › Replays): rrweb's Replayer over the events `url` answers, with play, pause and a
    // seek bar. The recording was masked in the browser; the Replayer draws it in a sandboxed frame that runs no script.
    components["m-session-replay"] = {
        props: { url: { type: String, default: "" } },
        data: () => ({ state: "loading", message: "", playing: false, at: 0, total: 0 }),
        mounted() {
            moqui.loadStylesheet("/libs/rrweb/style.min.css");
            // The supplied URL is a JSON transition, not a screen link to remount under /qapps.
            Promise.all([moqui.loadScript("/libs/rrweb/rrweb.umd.min.js", null, () => !!root.rrweb), moqui.request(this.url)])
                .then(([, result]) => {
                    const events = (result.json && result.json.events) || [];
                    if (events.length < 2) { this.state = "empty"; return; }
                    this.replayer = new root.rrweb.Replayer(events, { root: this.$refs.stage, mouseTail: false, skipInactive: true, showWarning: false });
                    this.total = this.replayer.getMetaData().totalTime;
                    this.replayer.on("finish", () => { this.playing = false; });
                    this.timer = root.setInterval(() => { if (this.replayer && this.playing) this.at = Math.min(this.total, this.replayer.getCurrentTime()); }, 250);
                    this.state = "ready";
                }, (error) => { this.state = "failed"; this.message = (error && (error.text || error.message)) || String(error); });
        },
        beforeUnmount() {
            if (this.timer) root.clearInterval(this.timer);
            if (this.replayer) { try { this.replayer.pause(); this.replayer.destroy && this.replayer.destroy(); } catch (_) { /* gone */ } }
        },
        methods: {
            toggle() {
                if (!this.replayer) return;
                if (this.playing) this.replayer.pause(); else this.replayer.play(this.at >= this.total ? 0 : this.at);
                this.playing = !this.playing;
            },
            seek(event) {
                this.at = Number(event.target.value);
                if (!this.replayer) return;
                if (this.playing) this.replayer.play(this.at); else this.replayer.pause(this.at);
            }
        },
        render() {
            const h = reportElement, seconds = (ms) => (ms / 1000).toFixed(1) + " s";
            const status = this.state === "loading" ? T("Loading the replay") : this.state === "empty" ? T("This replay has no events.")
                : this.state === "failed" ? T("The replay could not be loaded: {0}", this.message) : null;
            return h("div", { class: "m-session-replay" }, [
                status ? h("p", { role: "status" }, status) : null,
                this.state === "ready" ? h("div", { class: "row items-center q-gutter-sm" }, [
                    h("button", { type: "button", class: "q-btn q-pa-xs", onClick: this.toggle }, this.playing ? T("Pause") : T("Play")),
                    h("input", { type: "range", min: 0, max: this.total, step: 100, value: this.at, onInput: this.seek, "aria-label": T("Position"), style: { flex: "1" } }),
                    h("span", seconds(this.at) + " / " + seconds(this.total)) ]) : null,
                h("div", { ref: "stage", class: "m-session-replay-stage", style: { overflow: "auto", maxWidth: "100%" } }) ]);
        }
    };
    // the page loaded again (a kiosk playlist whose request was refused or whose playlist changed), apart so a test can stand
    // in for it; at most once a minute (the time kept in the tab's sessionStorage), so an answer the page cannot get past
    // (a refused data request under a page that still renders) is tried at the next turns instead of reloading in a loop.
    // False when it did not reload.
    report.reloadPage = () => {
        try {
            const last = Number(root.sessionStorage.getItem("moqui.playlistReload")) || 0;
            if (Date.now() - last < 60000) return false;
            root.sessionStorage.setItem("moqui.playlistReload", String(Date.now()));
        } catch (error) { /* no storage: reload; the server's answer decides */ }
        root.location.reload();
        return true;
    };
    // kiosk: a wall display with no one at it (a shared device's page, BOSS Insights WallDisplay): no link out, a failed load
    // retried at the next turn rather than paused, and a refused one (401, 403: the device revoked or stopped) or a changed
    // playlist reloads the page, whose answer is then the server's plain refusal page or the playlist as it is now.
    components["m-report-playlist"] = {
        props: { source: String, items: {type:Array,default:()=>[]}, seconds: {type:Number,default:30}, kiosk: Boolean },
        data: () => ({ at:0, paused:false, pausedForError:false, timer:null, loading:false, error:"", changed:false, dashboard:null, frames:{}, requestId:0, controller:null }),
        computed: { selected() { return this.items[this.at]; } },
        watch: { selected:"load", source:"load" },
        mounted() { this.load(); this.restartTimer(); },
        beforeUnmount() { root.clearInterval(this.timer); this.requestId++; if (this.controller) this.controller.abort(); },
        methods: {
            move(delta) { if (this.items.length) this.at=(this.at+this.items.length+delta)%this.items.length; },
            // a dashboard chosen by hand gets its full time before the playlist advances again
            moveByHand(delta) { this.move(delta); this.restartTimer(); },
            restartTimer() {
                root.clearInterval(this.timer);
                // the next dashboard at each turn; a playlist of one loads its dashboard again, so its panels stay current
                this.timer=root.setInterval(()=>{ if (!this.paused && !this.loading && !root.document.hidden) { if (this.items.length>1) this.move(1); else this.load(true); } }, Math.min(86400,Math.max(5,Number(this.seconds) || 30))*1000);
            },
            togglePause() { this.paused=!this.paused;this.pausedForError=false; if (!this.paused) this.restartTimer(); },
            // refresh (true only from the turn of a playlist of one): the dashboard shown stays until its new frames come
            async load(refresh) {
                const requestId=++this.requestId,item=this.selected;
                if (this.controller) this.controller.abort();
                this.controller=null;this.error="";this.changed=false;this.loading=!!item;
                if (refresh!==true) { this.dashboard=null;this.frames={}; }
                if (!item) return;
                try {
                    if (!this.source) throw new Error("Playlist data source is unavailable");
                    // This is a JSON transition URL; only navigation links use the browser shell's /qapps mount.
                    const url=new root.URL(this.source,root.location.href);
                    if (url.origin!==root.location.origin) throw new Error("Playlist data source must be same-origin");
                    // Entries may omit an inaccessible dashboard. Keep its original playlist index for the authorized transition.
                    url.searchParams.set("index",String(item.index == null ? this.at : item.index));
                    this.controller=new root.AbortController();
                    const result=await moqui.request(url.href,{signal:this.controller.signal});
                    if (requestId!==this.requestId) return;
                    const json=result.json;
                    if (!json || json.errors || json.error || !json.dashboard) throw new Error("Playlist dashboard is unavailable");
                    // The owning screen URL is also used for JSON inspect/export transitions; retain its server mount.
                    const link=new root.URL(item.url,root.location.href);
                    // The saved playlist may have been reordered since this page loaded. Never mislabel another dashboard's frames.
                    const expectedId=link.searchParams.get("definitionId");
                    if (!expectedId || json.dashboard.definitionId!==expectedId) {
                        // a wall display has no one to press Reload: it loads the page again (or tries at the next turn)
                        if (this.kiosk && report.reloadPage() !== false) return;
                        this.changed=true;this.paused=!this.kiosk;
                        this.error=T("This playlist has changed. Reload the playlist to continue, or open the selected dashboard directly.");
                        return;
                    }
                    // Reuse the in-page embed; the application's frame-ancestors policy continues to prohibit iframe embedding.
                    // display: a kiosk's panels are shown with no controls (export, inspect, menu, open), which a wall display has no use for
                    this.dashboard=Object.assign({},json.dashboard,{embedded:true,kiosk:false,display:!!this.kiosk,refreshSeconds:0,title:item.title,
                        screenUrl:link.pathname,requestedTime:{from:link.searchParams.get("from") || "now-7d",thru:link.searchParams.get("thru") || "now"}});
                    this.frames=json.frames || {};
                    // A pause the load failure made ends once a dashboard loads again (Retry); a pause by hand stays.
                    if (this.pausedForError) { this.paused=false;this.pausedForError=false;this.restartTimer(); }
                } catch (error) {
                    if (requestId===this.requestId && this.kiosk && error && (error.status===401 || error.status===403) && report.reloadPage() !== false) return;
                    if (requestId===this.requestId) {
                        this.error=T(this.kiosk ? "Could not load this dashboard. It is tried again at the next turn." : "Could not load this dashboard. Retry or open it directly.");
                        if (!this.paused && !this.kiosk) { this.paused=true;this.pausedForError=true; }
                    }
                } finally { if (requestId===this.requestId) { this.loading=false;this.controller=null; } }
            }
        },
        render() {
            const h=reportElement,item=this.selected;
            if (!item) return h("p",{role:"status"},T("No accessible dashboards in this playlist."));
            return h("section",[h("div",{class:"row items-center q-gutter-sm"},[
                h("button",{type:"button","aria-label":T("Previous dashboard"),onClick:()=>this.moveByHand(-1)},T("Previous")),
                h("button",{type:"button","aria-pressed":this.paused,onClick:this.togglePause},this.paused?T("Resume"):T("Pause")),
                h("button",{type:"button","aria-label":T("Next dashboard"),onClick:()=>this.moveByHand(1)},T("Next")),
                this.kiosk ? h("strong",item.title) : h("a",{href:report.safeLink(report.appPath(item.url))},item.title),h("span",{"aria-label":T("Dashboard {0} of {1}",this.at+1,this.items.length)},(this.at+1)+" / "+this.items.length)]),
                this.loading ? h("p",{role:"status"},T("Loading {0}…",item.title)) : null,
                this.error ? h("div",[h("p",{role:"alert"},this.error),this.changed
                    ? h("button",{type:"button",onClick:()=>root.location.reload()},T("Reload playlist"))
                    : h("button",{type:"button",onClick:this.load},T("Retry"))]) : null,
                this.dashboard ? h(components["m-dashboard"],{key:this.at,dashboard:this.dashboard,frames:this.frames}) : null]);
        }
    };
    components["m-report-panel"] = {
        props: { frame: { type: Object, default: () => ({ fields: [] }) }, frames: Array, panel: { type: Object, default: () => ({}) },
            title: String, height: { type: String, default: "300px" }, dashboardId: String, panelId: String, screenUrl: String, range: Object, variables: Object, syncGroup:String,filters:{type:Array,default:()=>[]},
            editable:Boolean, embedded:Boolean, single:Boolean, appLinks:Object, display:Boolean },
        emits:["filter"],
        data: () => ({ sortField: -1, descending: false, inspector: false, inspection: null, busy: false, actionError: "", menu: false, shared: "", status: "", flameFocus: null, outline: report.currentOutline(), outlineError: "" }),
        computed: {
            themeDark() { return !!(this.$q && this.$q.dark && this.$q.dark.isActive); },
            // counted up by a change of color scheme, accent or token within the same mode (moqui.appearanceState)
            appearanceRevision() { return moqui.appearanceState ? moqui.appearanceState.revision : 0; }
        },
        mounted() { this.needOutline(); this.colorFlameLabels(); this.focusGeomapReturn(); },
        updated() { this.needOutline(); this.colorFlameLabels(); this.focusGeomapReturn(); },
        watch: {
            themeDark() { this.redrawTheme(); },
            appearanceRevision() { this.redrawTheme(); }
        },
        methods: {
            redrawTheme() {
                // Resolve the palette and translucent fills after Quasar has changed the body theme or the scheme's sheet has loaded.
                if ((this.panel.visualization || this.panel.type) === "flameGraph") this.$nextTick(() => { if (this.$el && this.$el.isConnected) this.$forceUpdate(); });
            },
            colorFlameLabels() {
                const svg = this.$el && this.$el.querySelector("svg.m-report-flame");
                if (!svg) return;
                // Other updates (a menu, a status line) leave the drawing as it was: recolor only for new frames, a zoom or a theme.
                const drawn = [this.frame, JSON.stringify(this.flameFocus || null), this.themeDark, this.appearanceRevision, svg.childElementCount];
                if (svg === this.flameSvg && this.flameDrawn && drawn.every((value, at) => value === this.flameDrawn[at])) return;
                this.flameSvg = svg; this.flameDrawn = drawn;
                const chosen = new Map();
                const canvas = root.document.createElement("canvas"); canvas.width = canvas.height = 1;
                const context = canvas.getContext("2d", { willReadFrequently: true });
                if (!context) return;
                // SVG fills include self-time opacity. Composite over the actual inherited surfaces, not just a theme name.
                const surfaces = [];
                for (let element = svg; element; element = element.parentElement) surfaces.unshift(root.getComputedStyle(element).backgroundColor);
                context.fillStyle = "#fff"; context.fillRect(0, 0, 1, 1);
                for (const color of surfaces) { context.fillStyle = color; context.fillRect(0, 0, 1, 1); }
                const background = context.getImageData(0, 0, 1, 1);
                for (const label of svg.querySelectorAll(".m-report-flame-label")) {
                    const rectangle = label.parentElement.querySelector("rect"), style = root.getComputedStyle(rectangle);
                    // Frames share a few fills at a few self-time opacities: decide each composite once.
                    const key = style.fill + "|" + (Number(style.opacity) * Number(style.fillOpacity)).toFixed(2);
                    if (chosen.has(key)) { label.setAttribute("fill", chosen.get(key)); continue; }
                    context.putImageData(background, 0, 0);
                    context.globalAlpha = Number(style.opacity) * Number(style.fillOpacity);
                    context.fillStyle = style.fill; context.fillRect(0, 0, 1, 1);
                    const channels = Array.from(context.getImageData(0, 0, 1, 1).data).slice(0, 3).map(value => {
                        const channel = value / 255; return channel <= 0.04045 ? channel / 12.92 : Math.pow((channel + 0.055) / 1.055, 2.4);
                    });
                    const luminance = channels[0] * 0.2126 + channels[1] * 0.7152 + channels[2] * 0.0722;
                    // Black or white always reaches 4.5:1. A presentation attribute leaves authored CSS overrides intact.
                    chosen.set(key, luminance > 0.1791287847 ? "#000" : "#fff");
                    label.setAttribute("fill", chosen.get(key));
                }
            },
            // A geomap waits for the bundled outline. The render reads it from this panel's data, not from moqui.report
            // (which Vue does not track), so setting it there when the load finishes draws the countries
            // (plans/ui-review-dashboards.md DASH-UI-006).
            needOutline() {
                if ((this.panel.visualization || this.panel.type) !== "geomap" || this.outline || this.outlineError || this.outlineRequested) return;
                this.outlineRequested = true;
                report.loadOutline().then((outline) => { this.outline = outline; }).catch((error) => { this.outlineError = String(error && error.message || error); });
            },
            // Back from Maps: the country or point that opened it is focused again once drawn (report.leaveGeomap).
            focusGeomapReturn() {
                if ((this.panel.visualization || this.panel.type) !== "geomap" || !this.outline || !this.$el || !this.$el.querySelectorAll) return;
                const saved = report.geomapReturn(this.panelId);
                if (!saved) return;
                const mark = saved.country != null ? "data-country" : "data-point", value = String(saved.country != null ? saved.country : saved.point);
                const place = Array.from(this.$el.querySelectorAll("svg [" + mark + "][data-maps-url]")).find((node) => node.getAttribute(mark) === value);
                if (!place) return;
                report.clearGeomapReturn();
                place.focus();
            },
            // The app's links: the dashboard's, or a standalone panel's own (Explore's histogram).
            links(){return this.appLinks || this.panel.appLinks;},
            // The app's view of this dashboard, for an embed whose page is another screen.
            dashboardUrl(panelId){const url=new root.URL(report.appLink(this.links(),'dashboard','Dashboard') || root.location.pathname,root.location.href);url.searchParams.set('definitionId',this.dashboardId);if(panelId)url.searchParams.set('panelId',panelId);if(this.range && this.range.from)url.searchParams.set('from',this.range.from);if(this.range && this.range.thru)url.searchParams.set('thru',this.range.thru);return url.href;},
            viewPanel(){this.menu=false;if(this.embedded){report.navigate(this.dashboardUrl(this.panelId));return;}const url=new root.URL(root.location.href);url.searchParams.set('panelId',this.panelId);report.navigate(url.href);},
            // A repeated copy is edited, duplicated and removed as the panel it repeats.
            sourcePanelId(){return this.panel.repeatOf || this.panelId;},
            editPanel(){this.menu=false;const editor=report.appLink(this.links(),'definition','Definition');if(editor)report.navigate(editor+'?definitionId='+encodeURIComponent(this.dashboardId)+'&panelId='+encodeURIComponent(this.sourcePanelId()));},
            async sharePanel(){this.menu=false;this.shared=report.shareUrl(this.range,this.panelId,this.embedded?this.dashboardUrl():undefined);this.status=await report.copyText(this.shared)?'Link copied, with the time range made absolute.':'Copy this link to share the panel:';},
            explorePanel(){this.menu=false;const url=report.exploreUrl(this.panel,{filters:this.filters,range:this.range,appLinks:this.links()});if(url)report.navigate(url);},
            // The drill screen the dashboard's screen sends (appLinks.drill: Tools' own, or a mounting app's): the panel, the range and
            // the variable values as shown. The server reads the saved panel again and takes no query from here.
            drillLink(){const links=this.links();return links && typeof links==='object' && links.drill?report.appLink(links,'drill',''):'';},
            drillPanel(){this.menu=false;const path=this.drillLink();if(!path)return;const url=new root.URL(path,root.location.href);url.searchParams.set('definitionId',this.dashboardId);url.searchParams.set('panelId',this.sourcePanelId());if(this.range && this.range.from)url.searchParams.set('from',this.range.from);if(this.range && this.range.thru)url.searchParams.set('thru',this.range.thru);if(this.variables && Object.keys(this.variables).length)url.searchParams.set('variablesJson',JSON.stringify(this.variables));report.navigate(url.href);},
            async changePanel(action){
                this.menu=false;
                if(action==='removePanel'){
                    const message='Remove the panel '+(this.title || this.panel.title || this.panelId)+' from this dashboard? A new version is saved; an earlier version can be restored.';
                    // the shell's in-app confirmation where there is one (qvt), else the browser's
                    const confirmed=moqui.confirmAction ? await moqui.confirmAction(message) : (!root.confirm || root.confirm(message));
                    if(!confirmed)return;
                }
                this.busy=true;this.actionError='';
                try {
                    // the app's Dashboard screen, whose transitions save the changed dashboard, at its server path
                    const screen=report.serverLink(this.links(),'dashboard','Dashboard');if(!screen)throw new Error('The dashboard cannot be changed here');
                    const result=await moqui.request(screen+'/'+action,{method:'POST',params:{definitionId:this.dashboardId,panelId:this.sourcePanelId(),moquiSessionToken:moqui.sessionToken || ''}});
                    if(!result.json || result.json.errors || result.json.error)throw new Error(result.json && (result.json.errors || result.json.error) || 'The dashboard was not changed');
                    const url=new root.URL(root.location.href);if(action==='removePanel' && url.searchParams.get('panelId')===this.panelId)url.searchParams.delete('panelId');report.navigate(url.href);
                } catch(error){this.actionError=String(error && (error.message || (error.json && (error.json.errors || error.json.error)) || error.statusText) || error);}
                finally{this.busy=false;}
            },
            async panelRequest(action, extra) {
                this.busy = true; this.actionError = "";
                try {
                    const parameters = new root.URLSearchParams(Object.assign({ definitionId: this.dashboardId, panelId: this.panelId,
                        from: this.range && this.range.from || "now-7d", thru: this.range && this.range.thru || "now", variables: JSON.stringify(this.variables || {}),filtersJson:JSON.stringify(this.filters || []) }, extra || {}));
                    // The transitions of the screen that renders the dashboard (the Monitor screens include them), at its server path.
                    const response = await root.fetch((this.screenUrl || "/apps/dashboards/Dashboard") + "/" + action + "?" + parameters.toString(), { credentials: "same-origin", headers: { Accept: "application/json" } });
                    if (!response.ok) throw new Error("Request failed (" + response.status + ")");
                    const result = await response.json();
                    if (result.errors || result.error) throw new Error(result.errors || result.error);
                    return result;
                } catch (error) { this.actionError = String(error.message || error); return null; }
                finally { this.busy = false; }
            },
            filter(pill){if(!pill)return;if(this.dashboardId)this.$emit('filter',pill);else root.location.assign(report.filterUrl(pill,{range:this.range,appLinks:this.links()}));},
            async inspect() {
                this.inspector = !this.inspector;
                if (this.inspector && this.dashboardId && !this.inspection) this.inspection = await this.panelRequest("inspectPanel");
            },
            async exportPanel(renderMode) {
                const result = await this.panelRequest("exportPanel", { renderMode });
                if (!result) return;
                if (!["text/csv", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"].some(type => String(result.contentType).startsWith(type))) { this.actionError = "Unsupported export response"; return; }
                const bytes = root.atob(result.contentBase64 || ""), data = new Uint8Array(bytes.length);
                for (let at = 0; at < bytes.length; at++) data[at] = bytes.charCodeAt(at);
                moqui.saveBlob(result.filename || "panel." + renderMode, new root.Blob([data], { type: result.contentType }));
            },
            csv() { const blob = new root.Blob([report.csv(this.frames && this.frames[0] || this.frame)], { type: "text/csv;charset=utf-8" });
                moqui.saveBlob((this.title || this.panel.title || "report") + ".csv", blob); }
        },
        render() {
            const h = reportElement, frame = this.frames && this.frames[0] || this.frame;
            const fields = report.configuredFields(frame, this.panel), rows = report.rows(frame), visual = this.panel.visualization || this.panel.type || "table";
            const title = this.title || this.panel.title;
            const named = title || T("Report");
            const header = this.display ? h("div", { class: "row items-center q-gutter-sm" }, [h("strong", { class: "col" }, named)]) : h("div", { class: "row items-center q-gutter-sm" }, [h("strong", { class: "col" }, named),
                h("button", { type: "button", onClick: this.dashboardId ? () => this.exportPanel("csv") : this.csv, disabled: this.busy, class: "q-btn q-pa-xs", "aria-label": T("Export {0} as CSV", named) }, "CSV"),
                this.dashboardId ? h("button", { type: "button", onClick: () => this.exportPanel("xlsx"), disabled: this.busy, class: "q-btn q-pa-xs", "aria-label": T("Export {0} as XLSX", named) }, "XLSX") : null,
                h("button", { type: "button", onClick: this.inspect, disabled: this.busy, class: "q-btn q-pa-xs", "aria-label": T("Inspect {0}", named), "aria-pressed": this.inspector }, T("Inspect")),
                this.dashboardId && this.panelId ? h("button", { type: "button", class: "q-btn q-pa-xs", "aria-haspopup": "menu", "aria-expanded": this.menu ? "true" : "false", "aria-label": T("Panel menu for {0}", named), onClick: () => { this.menu = !this.menu; } }, T("Menu")) : null]);
            const item = (text, click, show) => show === false ? null : h("button", { type: "button", role: "menuitem", class: "q-btn q-pa-xs", disabled: this.busy, onClick: click }, T(text));
            const alerting = (this.panel.queries || []).some((query) => (query.aggregations || []).some((agg) => agg.role === "metric")), alertRule = report.appLink(this.links(), "alertRule", "AlertRule");
            const menu = this.menu ? h("div", { role: "menu", "aria-label": T("Panel menu for {0}", named), class: "row q-gutter-xs q-py-xs", onKeydown: (event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); this.menu = false; } } }, [
                item(this.embedded ? "Open in Dashboards" : "View", this.viewPanel, this.embedded || !this.single), item("Edit", this.editPanel, !!report.serverLink(this.links(), "definition", "Definition")), item("Share", this.sharePanel),
                item("Explore", this.explorePanel, !!report.firstQuery(this.panel) && !!report.serverLink(this.links(), "explore", "Explore")), item("Inspect", () => { this.menu = false; this.inspect(); }), item("Drill", this.drillPanel, !!this.drillLink()),
                item("Duplicate", () => this.changePanel("duplicatePanel"), this.editable && !!report.serverLink(this.links(), "dashboard", "Dashboard")), item("Remove", () => this.changePanel("removePanel"), this.editable && !!report.serverLink(this.links(), "dashboard", "Dashboard")),
                alerting && alertRule ? h("a", { role: "menuitem", class: "m-report-native q-btn q-pa-xs", href: alertRule + "?dashboardId=" + encodeURIComponent(this.dashboardId) + "&panelId=" + encodeURIComponent(this.panelId) }, T("New alert rule")) : null]) : null;
            const shared = this.status ? h("p", { role: "status", class: "q-my-xs" }, [this.status, " ", this.shared ? h("input", { type: "text", readonly: true, value: this.shared, "aria-label": T("Panel link"), style: { width: "min(100%,40rem)" }, onFocus: (event) => event.target.select() }) : null,
                E.button("Close", () => { this.status = ""; this.shared = ""; })]) : null;
            let content;
            if (visual === "text") content = h(root.Vue.resolveComponent("m-markdown"), { text: report.substituteVariables(this.panel.text || "", Object.assign({}, this.variables, this.panel.repeatValues), this.range) });
            // a panel that could not be read (a dataset the viewer may not read, a failed query) says so, never "no data"
            else if (!rows.length && report.unavailable(this.panel)) content = h("p", { role: "alert", class: "text-negative" }, T("Not available: {0}", report.unavailable(this.panel)));
            else if (!rows.length) content = h("p", { role: "status", class: "text-grey" }, T("No data in this time range."));
            else if (visual === "stat" || visual === "gauge" || visual === "barGauge") {
                const series=report.chart(frame,this.panel).data.datasets,previousAt=this.panel.compareField?fields.findIndex(field=>field.name===this.panel.compareField):-1;
                content = h("div", { class: "q-pa-md" }, [!series.length?h('p',{role:'status'},'No numeric metrics in this frame.'):null,...series.slice(0,50).map((dataset,index)=>{
                    let latest=dataset._reportRows.length-1;while(latest>=0 && dataset._reportRows[latest]==null)latest--;
                    const sourceRow=latest>=0?dataset._reportRows[latest]:null,value=latest>=0?dataset.data[latest]:null,field=Object.assign({},dataset._reportField,dataset._reportField.config || {}),previous=sourceRow!=null && previousAt>=0?rows[sourceRow][previousAt]:null;
                    return h('div',{class:'m-report-stat-series q-mb-md',key:index,'data-report-series':dataset.label},[h('div',{class:'text-subtitle2'},dataset.label),h('div',{class:'text-h4',style:{color:report.thresholdColor(value,field)}},report.cellText(value,dataset._reportField,sourceRow)),
                        finite(previous) && Number(previous)!==0 && finite(value)?h('p',((Number(value)-Number(previous))/Math.abs(Number(previous))*100).toFixed(1)+'% from previous period'):null,
                        visual!=='stat'?(finite(value)?h('meter',{min:field.min??0,max:field.max??100,value:field.unit==='percentunit'?Number(value)*100:value,style:{width:'100%'},'aria-label':dataset.label}):null):
                            h('svg',{viewBox:'0 0 100 24',height:'36',width:'100%',role:'img','aria-label':'Recent values for '+dataset.label},[h('path',{d:report.sparkline(dataset.data),fill:'none',stroke:'var(--q-primary)','stroke-width':'1'})])]);
                }),series.length>50?h('p',{role:'status'},'Showing 50 of '+series.length+' series. Narrow the query to inspect the remaining series.'):null]);
            } else if (["timeSeries", "timeseries", "line", "area", "bar", "pie", "donut"].includes(visual)) {
                content = h(root.Vue.resolveComponent("m-chart"), { config: report.chart(frame, Object.assign({},this.panel,{syncGroup:this.syncGroup}),this.filter), height: this.height });
            } else if (visual === "traceWaterfall" || visual === "trace") {
                content = h(components["m-trace-waterfall"], { spans: rows.map((row) => Object.fromEntries(fields.map((field, at) => [field.name, row[at]]))) });
            } else if (visual === "heatmap" && report.heatmap(frame, this.panel)) {
                const map = report.heatmap(frame, this.panel), columns = map.columns.slice(-500), timeText = (value) => map.timeField ? report.format(value, { type: "time" }) : String(value);
                const shade = (count) => count > 0 && map.max > 0 ? 0.12 + 0.88 * Math.log1p(count) / Math.log1p(map.max) : 0;
                const cells = [];
                for (let bucket = map.labels.length - 1; bucket >= 0; bucket--) {
                    cells.push(h("div", { key: "label:" + bucket, class: "m-report-heatmap-label", style: { paddingRight: "4px", whiteSpace: "nowrap", textAlign: "right" } }, map.labels[bucket]));
                    columns.forEach((column, at) => { const count = column.counts[bucket];
                        cells.push(h("div", { key: bucket + ":" + at, title: timeText(column.time) + " · " + map.labels[bucket] + ": " + report.format(count, { type: "number" }), "data-count": count,
                            style: { minHeight: "14px", background: count > 0 ? "var(--q-primary)" : "transparent", opacity: count > 0 ? shade(count) : 1, outline: count > 0 ? "none" : "1px solid rgba(127,127,127,0.12)" } })); });
                }
                content = h("figure", { class: "m-report-heatmap q-ma-none", role: "img", "aria-label": T("Heatmap of {0}: {1} times, {2} buckets, highest count {3}", map.prefix, columns.length, map.labels.length, report.format(map.max, { type: "number" })) }, [
                    h("div", { style: { display: "grid", gridTemplateColumns: "max-content repeat(" + Math.max(1, columns.length) + ",minmax(1px,1fr))", gap: "1px", fontSize: "11px", height: this.height, alignContent: "stretch" } }, cells),
                    h("figcaption", { class: "row justify-between text-caption" }, [h("span", columns.length ? timeText(columns[0].time) : ""), h("span", T("Count per bucket: 0 to {0}", report.format(map.max, { type: "number" }))), h("span", columns.length ? timeText(columns[columns.length - 1].time) : "")])]);
            } else if (visual === "heatmap") {
                const values = rows.map((row) => row.filter(finite).map(Number));
                const max = Math.max(1, ...values.flat());
                content = h("div", { style: { display: "grid", gridTemplateColumns: "repeat(" + Math.max(1, fields.length) + ",1fr)", gap: "2px" } },
                    rows.flatMap((row, at) => row.map((value, index) => h("div", { key: at + ":" + index, title: fields[index].name + ": " + report.format(value, fields[index]),
                        style: { padding: "4px", background: finite(value) ? "var(--q-primary)" : "transparent", opacity: finite(value) ? Math.max(0.15, Number(value) / max) : 1 } }, report.format(value, fields[index])))));
            } else if (visual === "funnel" && report.funnel(frame, this.panel)) {
                const steps = report.funnel(frame, this.panel), percent = (value) => value == null ? "" : report.format(value, { type: "number", unit: "percent", decimals: 1 });
                content = h("ol", { class: "m-report-funnel q-pa-none q-ma-none", style: { listStyle: "none" }, "aria-label": "Funnel of " + steps.length + " steps" }, steps.map((step, at) => h("li", { key: at, class: "q-mb-xs", "data-step": step.label }, [
                    h("div", { class: "row justify-between text-caption" }, [h("span", step.label), h("span", report.format(step.value, step.field) + (at ? " · " + percent(step.ofFirst) + " of first · " + percent(step.ofPrevious) + " of previous" : ""))]),
                    h("div", { style: { margin: "0 auto", width: Math.max(0.5, step.width) + "%", height: "22px", background: report.thresholdColor(step.value, step.field) || report.color(0), borderRadius: "2px" } })])));
            } else if (visual === "nodeGraph" && report.nodeGraph(frame, this.panel)) {
                const graph = report.nodeGraph(frame, this.panel), ms = (value) => report.format(value, { type: "number", unit: "ns" });
                const open = (item) => { const query = report.firstQuery(this.panel); if (query) report.navigate(report.filterUrl({ datasetId: query.datasetId, query: { field: { name: "service.name", op: "eq", value: item.id } }, label: "service.name: " + item.id, negated: false, disabled: false, pinned: false }, { range: this.range, appLinks: this.links() })); };
                content = h("div", { class: "scroll" }, [h("svg", { class: "m-report-node-graph", viewBox: "0 0 " + graph.width + " " + graph.height, width: graph.width, height: graph.height, role: "img", "aria-label": "Node graph of " + graph.nodes.length + " nodes and " + graph.edges.length + " edges" }, [
                    h("defs", [h("marker", { id: "m-report-arrow", viewBox: "0 0 10 10", refX: "9", refY: "5", markerWidth: "6", markerHeight: "6", orient: "auto-start-reverse" }, [h("path", { d: "M0 0L10 5L0 10z", fill: "var(--q-secondary)" })])]),
                    ...graph.edges.map((edge, at) => h("path", { key: "e" + at, d: edge.path, fill: "none", stroke: edge.errors ? "var(--q-negative)" : "var(--q-secondary)", "stroke-width": edge.width, "marker-end": "url(#m-report-arrow)", "data-edge": edge.from + "→" + edge.to },
                        [h("title", edge.from + " → " + edge.to + ": " + report.format(edge.count, { type: "number" }) + " calls" + (edge.errors ? ", " + edge.errors + " errors" : "") + (edge.duration != null ? ", mean " + ms(edge.duration) : ""))])),
                    ...graph.nodes.map((item) => h("g", { key: item.id, "data-node": item.id, transform: "translate(" + item.x + " " + item.y + ")", tabindex: "0", role: "button", style: { cursor: "pointer" },
                        "aria-label": item.id + ": " + item.calls + " calls, " + item.errorRate.toFixed(1) + "% errors", onClick: () => open(item), onKeydown: (event) => { if (event.key === "Enter") open(item); } }, [
                        h("circle", { r: graph.radius, fill: "var(--m-panel-bg, white)", stroke: item.errorRate > 5 ? "var(--q-negative)" : item.errorRate > 0 ? "var(--q-warning)" : "var(--q-primary)", "stroke-width": "3" }),
                        h("text", { "text-anchor": "middle", dy: "4", "font-size": "11", fill: "currentColor" }, report.format(item.calls, { type: "number" })),
                        h("text", { "text-anchor": "middle", y: graph.radius + 14, "font-size": "12", fill: "currentColor" }, item.id.length > 28 ? item.id.slice(0, 27) + "…" : item.id)]))])]);
            } else if (visual === "flameGraph" && report.flame(frame, this.panel, this.flameFocus)) {
                const flame = report.flame(frame, this.panel, this.flameFocus), rowHeight = 20, colors = [0, 2, 3, 6, 1];
                content = h("div", [flame.focus.length ? h("p", { class: "row items-center q-gutter-sm q-my-xs" }, [h("span", "Focused on " + flame.focus.join(" › ")), E.button("Reset zoom", () => { this.flameFocus = null; })]) : null,
                    // Percentage frame viewports retain the time shares without scaling or spilling the label text.
                    h("svg", { class: "m-report-flame", width: "100%", height: (flame.depth + 1) * rowHeight, role: "img",
                        "aria-label": "Flame graph, total " + report.format(flame.total, flame.field) }, flame.rects.map((rect, at) => h("svg", {
                            key: at, "data-frame": rect.path.join(";"), x: rect.x * 100 + "%", y: rect.depth * rowHeight, width: rect.w * 100 + "%", height: rowHeight,
                            style: { cursor: "pointer", overflow: "hidden" }, onClick: () => { this.flameFocus = rect.path; } }, [
                        h("title", (rect.path.join(" › ") || "all") + ": " + report.format(rect.total, flame.field) + " (" + rect.share.toFixed(1) + "%), self " + report.format(rect.self, flame.field)),
                        h("rect", { width: "100%", height: rowHeight - 1, style: { width: "max(0.5px, calc(100% - 1px))" }, fill: report.color(colors[rect.depth % colors.length]), opacity: 0.35 + 0.65 * (rect.self / rect.total || 0) }),
                        // a frame narrower than 1% of the graph keeps its title tooltip but draws no label
                        rect.w >= 0.01 ? h("text", { class: "m-report-flame-label", x: 3, y: 14, "font-size": "12", fill: "currentColor" }, rect.name) : null])))]);
            } else if (visual === "geomap" && report.geomap(frame, this.panel, this.outline)) {
                const map = report.geomap(frame, this.panel, this.outline), formatted = (value) => report.format(value, map.field || { type: "number" });
                // a country or a point opens Maps there, where the dashboard's screen offers it (appLinks.maps); else nothing changes
                const maps = (this.links() || {}).maps, opens = (place, name, mark) => {
                    const url = report.mapsUrl(maps, place), leave = () => report.leaveGeomap(url, this.panelId, mark);
                    return url ? { tabindex: 0, role: "link", "aria-label": T("Open in Maps") + ": " + name, "data-maps-url": url, style: { cursor: "pointer" },
                        onClick: leave, onKeydown: (event) => { if (event.key === "Enter") leave(); } } : {};
                };
                const base = map.countries.map((country, at) => h("path", Object.assign({ key: "c" + at, d: report.countryPath(country), fill: country.value != null ? "var(--q-primary)" : "rgba(127,127,127,0.18)", "fill-opacity": country.value != null ? country.shade : 1,
                    stroke: "var(--m-panel-bg, white)", "stroke-width": "0.2", "data-country": country.id }, opens({ extent: report.countryExtent(country) }, country.name, { country: country.id })), [h("title", country.name + (country.value != null ? ": " + formatted(country.value) : ""))]));
                const points = (map.points || []).map((point, at) => h("circle", Object.assign({ key: "p" + at, cx: point.x, cy: point.y, r: point.r, fill: "var(--q-negative)", "fill-opacity": "0.6", "data-point": point.label || at },
                    opens({ lon: point.lon, lat: point.lat }, point.label || report.format(point.lat, { type: "number" }) + ", " + report.format(point.lon, { type: "number" }), { point: String(point.label || at) })), [h("title", (point.label ? point.label + ": " : "") + formatted(point.value))]));
                content = h("figure", { class: "m-report-geomap q-ma-none" }, [
                    h("svg", { viewBox: "0 0 360 150", width: "100%", style: { maxHeight: this.height }, role: "img", "aria-label": map.mode === "points" ? "Map of " + map.points.length + " places" : "Map of " + map.listed.length + " countries" }, [...base, ...points]),
                    !this.outline ? h("p", { role: "status", class: "text-caption" }, this.outlineError || "Loading the map outline…") : null,
                    map.mode === "countries" ? h("details", [h("summary", "Values by country"), h("table", { class: "q-table" }, [h("tbody", map.listed.slice(0, 50).map((item) => h("tr", { key: item.id }, [h("td", item.name), h("td", formatted(item.value))])))]),
                        map.unmatched.length ? h("p", { class: "text-caption" }, "Not a known country code: " + map.unmatched.join(", ")) : null]) : null]);
            } else if (visual === "stateTimeline") {
                content = h("div", rows.map((row, at) => h("div", { key: at, class: "row no-wrap" }, row.map((value, index) => h("span", {
                    style: { padding: "8px", flex: index ? 1 : undefined, background: index ? report.thresholdColor(value, fields[index]) || "var(--q-secondary)" : "transparent" },
                    title: fields[index].name + ": " + String(value ?? "Missing") }, report.format(value, fields[index]))))));
            } else {
                const visible = fields.map((field, index) => ({ field, index })).filter(({ field }) => !field.hidden && !(field.config && field.config.hidden));
                const sorted = rows.map((row,sourceRow) => Object.assign(row.slice(),{sourceRow}));
                if (this.sortField >= 0) sorted.sort((a, b) => {
                    const av = a[this.sortField], bv = b[this.sortField];
                    const n = av == null ? (bv == null ? 0 : 1) : bv == null ? -1 : finite(av) && finite(bv) ? Number(av) - Number(bv) : String(av).localeCompare(String(bv));
                    return this.descending ? -n : n;
                });
                const footer = report.footerRows(fields, this.panel);
                content = h("div", { class: "scroll" }, [h("table", { class: "q-table full-width" }, [
                    h("thead", [h("tr", visible.map(({ field, index }) => h("th", { style: { textAlign: "left" }, "aria-sort": this.sortField === index ? (this.descending ? "descending" : "ascending") : "none" }, [
                        h("button", { type: "button", class: "m-report-sort", onClick: () => { this.descending = this.sortField === index ? !this.descending : false; this.sortField = index; } }, field.displayName || field.name) ])))]),
                    h("tbody", sorted.map((row, at) => h("tr", { key: at }, visible.map(({ field, index }) => {
                        const value = row[index], text = report.cellText(value, field,row.sourceRow), record = Object.fromEntries(fields.map((item, i) => [item.name, row[i]]));
                        const link = field.link ? report.dataLink(field.link, value, record, this.range) : "", spark = report.sparklineCell(field, value);
                        return h("td", { style: { color: report.thresholdColor(value, field), ...(field.frozen ? { position: "sticky", left: "0", background: "var(--m-panel-bg)" } : {}) } },
                            spark ? h("svg", { viewBox: "0 0 100 24", height: "24", width: "120", role: "img", class: "m-report-sparkline", "aria-label": (field.displayName || field.name) + ": " + spark.filter(finite).length + " values, last " + report.format(report.reduce(spark, "last"), {}) },
                                [h("path", { d: report.sparkline(spark), fill: "none", stroke: "var(--q-primary)", "stroke-width": "1.5" })]) :
                            link ? h("a", { href: report.appPath(link) }, text) : report.bucketPill(frame,this.panel,index,row.sourceRow,false) ? h('button',{type:'button',class:'m-report-cell-filter',title:'Filter for this value; Shift-click filters out',onClick:event=>this.filter(report.bucketPill(frame,this.panel,index,row.sourceRow,event.shiftKey))},text) : text.length > 240 ? h("details", [h("summary", text.slice(0, 200) + "…"), h("pre", { style: { whiteSpace: "pre-wrap" } }, text)]) : text);
                    })))),
                    footer.length ? h("tfoot", footer.map((total) => h("tr", { key: total.calculation, class: "m-report-footer" }, visible.map(({ field, index }, at) => {
                        const value = total.values[index], label = at === 0 && value == null;
                        return h(label ? "th" : "td", { scope: label ? "row" : undefined, style: { textAlign: "left", fontWeight: "bold" } }, label ? total.label : value == null ? "" : (at === 0 ? total.label + ": " : "") + report.format(value, field));
                    })))) : null ]) ]);
            }
            const annotations = (this.panel.annotations || []).slice(0, 200);
            return h("section", { class: "m-report-panel q-pa-sm q-mb-sm", style: { border: "1px solid var(--q-secondary)", borderRadius: "4px" } },
                [header, menu, shared, this.actionError ? h("p", { role: "alert", class: "text-negative" }, this.actionError) : null, content, annotations.length ? h("details", [h("summary", annotations.length === 1 ? T("1 annotation") : T("{0} annotations", annotations.length)), h("ul", annotations.map((annotation) => h("li", report.format(annotation.time, { type: "time" }) + " · " + annotation.text)))]) : null,
                this.inspector ? h("pre", { style: { whiteSpace: "pre-wrap", overflowWrap: "anywhere" } }, JSON.stringify(this.inspection || { panel: this.panel, frame }, null, 2)) : null]);
        }
    };
    // The dashboard time picker: quick ranges, the viewer's recent ranges (kept in this browser), an absolute from and through,
    // and earlier, zoom out and later on the resolved range. It emits apply with {from, thru}; the dashboard puts them in the URL.
    components['m-report-time-picker']={
        props:{value:{type:Object,default:()=>({})},absolute:{type:Object,default:()=>({})},viewerId:String},emits:['apply'],
        data(){return {open:false,recent:[],from:'',thru:'',error:''};},
        mounted(){this.recent=report.recentRanges.read(this.viewerId);this.reset();},
        methods:{
            reset(){this.from=report.localInput(this.absolute.from);this.thru=report.localInput(this.absolute.thru);this.error='';},
            apply(range){if(!range || !range.from)return;this.recent=report.recentRanges.add(this.viewerId,range);this.open=false;this.$emit('apply',{from:range.from,thru:range.thru || 'now'});},
            applyAbsolute(){const from=report.fromLocalInput(this.from),thru=report.fromLocalInput(this.thru);
                if(!from || !thru){this.error=T('Enter a from and a through time');return;}
                if(Date.parse(thru)<=Date.parse(from)){this.error=T('The through time must be after the from time');return;}
                this.error='';this.apply({from,thru});},
            shift(key){const range=report.shiftRange(this.absolute,key);if(range)this.apply(range);},
            key(event){if(event.key==='Escape' && this.open){event.preventDefault();event.stopPropagation();this.open=false;}}
        },
        render(){const h=reportElement,label=report.rangeLabel(this.value && this.value.from?this.value:this.absolute) || T('Choose a time range');
            const choice=(range,text)=>h('li',{key:range.from+'|'+range.thru},[h('button',{type:'button',class:'q-btn q-pa-xs','aria-current':range.from===this.value.from && (range.thru || 'now')===(this.value.thru || 'now')?'true':undefined,onClick:()=>this.apply(range)},text || report.rangeLabel(range))]);
            return h('div',{class:'m-report-time-picker',onKeydown:this.key},[
                h('div',{class:'row items-center q-gutter-xs'},[
                    E.button('Earlier',()=>this.shift('ArrowLeft'),!this.absolute.from),
                    h('button',{type:'button',class:'q-btn q-pa-xs','aria-expanded':this.open?'true':'false','aria-haspopup':'dialog','aria-label':T('Time range: {0}',label),onClick:()=>{this.open=!this.open;if(this.open)this.reset();}},label),
                    E.button('Later',()=>this.shift('ArrowRight'),!this.absolute.from),E.button('Zoom out',()=>this.shift('-'),!this.absolute.from)]),
                this.open?h('div',{role:'dialog','aria-label':T('Choose a time range'),class:'m-report-time-ranges q-pa-sm',style:{border:'1px solid var(--q-secondary)',background:'var(--m-panel-bg,white)',display:'flex',flexWrap:'wrap',gap:'16px'}},[
                    h('section',[h('h5',{class:'q-my-xs'},T('Absolute range')),
                        h('label',{class:'m-report-editor-control'},[h('span',T('From')),h('input',{type:'datetime-local',value:this.from,onInput:event=>{this.from=event.target.value;}})]),
                        h('label',{class:'m-report-editor-control'},[h('span',T('Through')),h('input',{type:'datetime-local',value:this.thru,onInput:event=>{this.thru=event.target.value;}})]),
                        E.button('Apply time range',this.applyAbsolute),this.error?h('p',{role:'alert',class:'text-negative'},this.error):null,
                        h('h5',{class:'q-my-xs'},T('Recent ranges')),this.recent.length?h('ul',{class:'q-pl-none',style:{listStyle:'none'}},this.recent.map(range=>choice(range))):h('p',T('No recent ranges yet.')),
                        this.recent.length?E.button('Clear recent ranges',()=>{this.recent=report.recentRanges.clear(this.viewerId);}):null]),
                    h('section',[h('h5',{class:'q-my-xs'},T('Quick ranges')),h('ul',{class:'q-pl-none',style:{listStyle:'none',columns:'2'}},report.quickRanges.map(range=>choice(range)))])]):null]);
        }
    };
    components['m-dashboard-filters']={
        props:{dashboard:{type:Object,required:true}},emits:['apply'],
        data(){return {dataset:Object.keys(this.dashboard.datasetFields || {})[0] || '',form:{fields:{queryString:'',filtersJson:JSON.stringify(this.dashboard.filters || [])}}};},
        provide(){return {mForm:this.form};},
        render(){const h=reportElement,fields=this.dashboard.datasetFields || {};return h('details',[h('summary','Dashboard filters ('+report.parsePills(this.form.fields.filtersJson).length+')'),E.control('Filter dataset',this.dataset,value=>{this.dataset=value;},'select',Object.keys(fields)),h(components['m-report-querybar'],{filterOnly:true,fields:fields[this.dataset] || [],datasetId:this.dataset,viewerId:this.dashboard.viewerId}),E.button('Apply dashboard filters',()=>this.$emit('apply',report.parsePills(this.form.fields.filtersJson))),h('p','Filters are enforced by the server for matching datasets and included in inspection and exports.')]);}
    };
    components["m-dashboard"] = {
        props: { dashboard: { type: Object, default: () => ({ panels: {} }) }, frames: { type: Object, default: () => ({}) } },
        data() { return { syncGroup:"report-dashboard-"+Math.random().toString(36).slice(2), keyPrefix:"", keyAt:0, panelRefs:{}, selectedPanel:"", activeTabs: {}, kiosk: !!(this.dashboard && this.dashboard.kiosk), refreshSeconds: 0, timer: null, shareStatus: "", shareLink: "", livePanels: {} }; },
        mounted() {
            this.refreshSeconds = Number(this.dashboard.refreshSeconds) || 0;
            this.setRefresh();
            this.follow();
            // An embed is one part of another screen: it takes no page keys and leaves the page's URL alone.
            if (this.dashboard.embedded) return;
            this.onKey = (event) => {
                if (event.key === "Escape" && this.kiosk) { event.preventDefault(); this.kiosk = false; return; }
                if (/INPUT|TEXTAREA|SELECT/.test(event.target.tagName) || event.target.isContentEditable) return;
                // Esc in an open dialog closes the dialog only.
                if (event.key === "Escape" && this.dashboard.panelId && !event.defaultPrevented && !root.document.querySelector(".q-dialog")) { event.preventDefault(); this.allPanels(); return; }
                if (event.key === "k" && event.altKey) { event.preventDefault(); this.kiosk = !this.kiosk;return; }
                const prefix=Date.now()-this.keyAt<2000?this.keyPrefix:"";this.keyPrefix="";
                if (prefix==='t') {const range=report.shiftRange(this.dashboard.absoluteTime,event.key);if(range){event.preventDefault();this.timeRange(range);return;}}
                if (prefix==='d' && event.key==='k') {event.preventDefault();this.kiosk=!this.kiosk;return;}
                if (event.ctrlKey || event.metaKey || event.altKey)return;
                if (event.key==='t'||event.key==='d') {this.keyPrefix=event.key;this.keyAt=Date.now();event.preventDefault();return;}
                const panels=this.dashboard.panels || {},id=this.selectedPanel || Object.keys(panels)[0];
                if (event.key==='i' && this.panelRefs[id]) {event.preventDefault();this.panelRefs[id].inspect();}
                if (event.key==='v' && id && this.dashboard.definitionId) {event.preventDefault();const url=new root.URL(root.location.href);url.searchParams.set('panelId',id);root.location.assign(url.href);}
                const editor=report.appLink(this.dashboard.appLinks,'definition','Definition');
                if (event.key==='e' && this.dashboard.definitionId && editor) {event.preventDefault();root.location.assign(editor+'?definitionId='+encodeURIComponent(this.dashboard.definitionId));}
            };
            root.document.addEventListener("keydown", this.onKey);
            this.onRange=(event)=>{if(event.detail.group!==this.syncGroup)return;const url=new root.URL(root.location.href);url.searchParams.set('from',event.detail.from);url.searchParams.set('thru',event.detail.thru);url.searchParams.delete('cursor');url.searchParams.delete('pageIndex');root.location.assign(url.href);};
            root.document.addEventListener('moqui-report-range',this.onRange);
        },
        beforeUnmount() { root.clearInterval(this.timer); root.clearTimeout(this.liveTimer); for (const room of Object.keys(this.watches || {})) this.unwatch(room); root.document.removeEventListener("keydown", this.onKey);root.document.removeEventListener("moqui-report-range",this.onRange); },
        methods: {
            // A panel whose source says when it changed (a CalcGrid range: the room its frame was read from, whose topic
            // this view joins as a watcher) is read again then, in place: an edit shows, and a share taken away reads as
            // the panel's refusal, its values gone, without a reload (DASH-UI-008).
            follow() {
                const client = this.$root && this.$root.notificationClient;
                if (!client || !client.registerListener) return;
                this.watches = this.watches || {};
                const panels = Object.assign({}, this.dashboard.panels || {}, this.livePanels), wanted = {};
                for (const [id, panel] of Object.entries(panels)) for (const live of (panel && Array.isArray(panel.live) ? panel.live : []))
                    if (live && live.kind === "calc" && live.room) (wanted[live.room] = wanted[live.room] || []).push(id);
                for (const room of Object.keys(this.watches)) if (!wanted[room]) this.unwatch(room);
                for (const [room, ids] of Object.entries(wanted)) {
                    if (this.watches[room]) { this.watches[room].ids = ids; continue; }
                    const clientId = "dashboard-" + Math.random().toString(36).slice(2), join = () => client.send({ calc: "join", room, client: clientId, watch: true });
                    const watch = { ids, clientId, client };
                    watch.off = client.registerListener("calc:" + room, (frame) => { if (frame && (frame.type === "changed" || frame.reopen)) this.panelsChanged(watch.ids); });
                    watch.offState = client.onState ? client.onState((state) => { if (state === "open") join(); }) : () => {};
                    this.watches[room] = watch;
                    join();
                }
            },
            unwatch(room) {
                const watch = this.watches && this.watches[room];
                if (!watch) return;
                delete this.watches[room];
                try { watch.client.send({ calc: "leave", room, client: watch.clientId }); } catch (_) { /* the socket is gone */ }
                watch.off(); watch.offState();
            },
            // a burst of edits is read once
            panelsChanged(ids) {
                this.changedPanels = this.changedPanels || new Set();
                for (const id of ids) this.changedPanels.add(id);
                root.clearTimeout(this.liveTimer);
                this.liveTimer = root.setTimeout(() => {
                    const changed = Array.from(this.changedPanels); this.changedPanels.clear();
                    Promise.all(changed.map((id) => this.readPanel(id))).then(() => this.follow());
                }, 250);
            },
            // the panel as the server renders it now, through the dashboard screen's inspectPanel transition
            async readPanel(id) {
                const time = this.dashboard.absoluteTime || {};
                const parameters = new root.URLSearchParams({ definitionId: this.dashboard.definitionId || "", panelId: id, from: time.from || "now-7d", thru: time.thru || "now",
                    variables: JSON.stringify(this.dashboard.variableValues || {}), filtersJson: JSON.stringify(this.dashboard.filters || []) });
                try {
                    const response = await root.fetch((this.dashboard.screenUrl || "/apps/dashboards/Dashboard") + "/inspectPanel?" + parameters.toString(), { credentials: "same-origin", headers: { Accept: "application/json" } });
                    const result = response.ok ? await response.json() : null;
                    const panel = result && result.dashboard && result.dashboard.panels && result.dashboard.panels[id];
                    // the dashboard itself no longer read (not shared, or gone): the panel says so, with no values
                    const read = panel || { title: (this.livePanels[id] || (this.dashboard.panels || {})[id] || {}).title || id, frames: [], live: [],
                        notices: [{ level: "error", complete: false, message: (result && (result.errors || result.error)) || "This panel is not available to you now" }] };
                    this.livePanels = Object.assign({}, this.livePanels, { [id]: read });
                } catch (_) { /* read again at the next change */ }
            },
            allPanels(){root.location.assign(report.allPanelsUrl());},
            applyFilters(pills){const url=new root.URL(root.location.href);url.searchParams.set('filtersJson',JSON.stringify(pills));url.searchParams.delete('cursor');url.searchParams.delete('pageIndex');root.location.assign(url.href);},
            addFilter(pill){
                // An embed belongs to another page (including Playlist); apply its filter in the owning dashboard.
                const href=this.dashboard.embedded?new root.URL(this.openUrl(),root.location.href).href:undefined;
                const url=report.filterUrl(pill,{dashboardId:this.dashboard.definitionId,filters:this.dashboard.filters,range:this.dashboard.absoluteTime},href);
                if(this.dashboard.embedded)report.navigate(url);else root.location.assign(url);
            },
            timeRange(range) {const url=new root.URL(root.location.href);url.searchParams.set('from',range.from);url.searchParams.set('thru',range.thru);url.searchParams.delete('cursor');url.searchParams.delete('pageIndex');report.navigate(url.href);},
            setRefresh() {
                root.clearInterval(this.timer);
                if (this.refreshSeconds >= 5) this.timer = root.setInterval(() => {
                    if (!root.document.hidden) root.location.reload();
                }, this.refreshSeconds * 1000);
            },
            variable(variable, value) {
                const url = new root.URL(root.location.href), name = "var-" + variable.name;
                url.searchParams.delete(name);
                for (const item of Array.isArray(value) ? value : [value]) url.searchParams.append(name, item);
                root.location.assign(url.href);
            },
            async share() {
                this.shareLink = report.shareUrl(this.dashboard.absoluteTime || {}, null);
                this.shareStatus = await report.copyText(this.shareLink) ? "Link copied, with the time range made absolute." : "Copy this link to share the dashboard:";
            },
            openUrl() {
                const url = new root.URL(report.appLink(this.dashboard.appLinks, "dashboard", "Dashboard") || root.location.pathname, root.location.href), time = this.dashboard.absoluteTime || {};
                url.searchParams.set("definitionId", this.dashboard.definitionId || "");
                if (this.dashboard.panelId) url.searchParams.set("panelId", this.dashboard.panelId);
                if (time.from) url.searchParams.set("from", time.from);
                if (time.thru) url.searchParams.set("thru", time.thru);
                return url.pathname + url.search;
            }
        },
        render() {
            const h = reportElement, panels = this.dashboard.panels || {};
            // a panel read again since the page was drawn (follow) is shown as read
            const entries = (Array.isArray(panels) ? panels.map((panel, at) => [panel.id || String(at), panel]) : Object.entries(panels)).map(([id, item]) => [id, this.livePanels[id] || item]);
            const byId = Object.fromEntries(entries);
            const panel = (id, position) => byId[id] ? h("div", { key: id, style: Object.assign({minWidth:"0"},position),onFocusin:()=>{this.selectedPanel=id;},onMouseenter:()=>{this.selectedPanel=id;} }, [h(components["m-report-panel"], { ref:instance=>{this.panelRefs[id]=instance;},panel: byId[id], frames: this.livePanels[id] ? this.livePanels[id].frames || [] : this.frames[id] || byId[id].frames,
                frame: byId[id].frame || { fields: [] }, dashboardId: this.dashboard.definitionId, panelId: id, screenUrl: this.dashboard.screenUrl, appLinks: this.dashboard.appLinks, range: this.dashboard.absoluteTime, variables: this.dashboard.variableValues, syncGroup:this.syncGroup,filters:this.dashboard.filters || [],onFilter:this.addFilter,
                editable: !!this.dashboard.editable && !this.dashboard.embedded, embedded: !!this.dashboard.embedded, single: !!this.dashboard.panelId, display: !!this.dashboard.display })]) : h("p", { role: "alert" }, "Panel " + id + " is unavailable");
            const auto = (items) => h("div", { style: { display: "grid", gridTemplateColumns: "repeat(auto-fit,minmax(min(100%,640px),1fr))", gap: "12px" } }, items);
            const layout = (node, path) => {
                if (!node) return auto(entries.map(([id]) => panel(id)));
                if (node.panelId) return panel(node.panelId);
                const children = node.items || node.children || [];
                if (node.type === "grid") return h("div", { style: { display: "grid", gridTemplateColumns: "repeat(24,minmax(0,1fr))", gap: "12px" } }, children.map((item) => panel(item.panelId,
                    { gridColumn: (Math.max(0, Math.min(23, item.x || 0)) + 1) + "/span " + Math.max(1, Math.min(24, item.w || 12)), gridRow: (Math.max(0, item.y || 0) + 1) + "/span " + Math.max(1, item.h || 1), minWidth: "0" })));
                if (node.type === "tabs") {
                    const at = this.activeTabs[path] || 0;
                    return h("section", [h("div", { role: "tablist" }, children.map((item, index) => h("button", { type: "button", role: "tab", "aria-selected": at === index,
                        onClick: () => { this.activeTabs[path] = index; }, class: "q-btn q-pa-sm" }, item.title || "Tab " + (index + 1)))),
                    children[at] ? h("div", { role: "tabpanel" }, [layout(children[at].layout || children[at], path + ":" + at)]) : null]);
                }
                if (node.type === "rows" || node.type === "row") return h("div", children.map((item, index) => h("details", { open: item.collapsed !== true }, [
                    h("summary", { class: "q-pa-sm text-weight-bold" }, item.title || "Row " + (index + 1)), layout(item.layout || { type: "autoGrid", items: item.items || [] }, path + ":" + index) ])));
                return auto(children.length ? children.map((item, index) => typeof item === "string" ? panel(item) : layout(item, path + ":" + index)) : entries.map(([id]) => panel(id)));
            };
            const variables = (this.dashboard.variables || []).filter((variable) => variable.kind !== "constant").map((variable) => {
                const value = this.dashboard.variableValues && this.dashboard.variableValues[variable.name] || variable.default || "";
                const options = variable.options || [];
                return h("label", { class: "q-pa-xs" }, [h("span", variable.label || variable.name), options.length ? h("select", { multiple: !!variable.multi,
                    value, onChange: (event) => this.variable(variable, variable.multi ? Array.from(event.target.selectedOptions).map((option) => option.value) : event.target.value) },
                    [...(variable.includeAll ? [h("option", { value: "$__all" }, "All")] : []), ...options.map((item) => h("option", { value: typeof item === "object" ? item.value : item }, typeof item === "object" ? item.text || item.value : item))]) :
                    h("input", { value: Array.isArray(value) ? value.join(",") : value, onChange: (event) => this.variable(variable, event.target.value) })]);
            });
            const picker = h(components["m-report-time-picker"], { value: this.dashboard.requestedTime || {}, absolute: this.dashboard.absoluteTime || {}, viewerId: this.dashboard.viewerId, onApply: this.timeRange });
            const shared = this.shareStatus ? h("p", { role: "status", class: "q-my-xs" }, [this.shareStatus, " ", h("input", { type: "text", readonly: true, value: this.shareLink, "aria-label": "Dashboard link", style: { width: "min(100%,40rem)" }, onFocus: (event) => event.target.select() }),
                E.button("Close", () => { this.shareStatus = ""; })]) : null;
            if (this.dashboard.embedded) return h("div", { class: "m-report-dashboard m-report-embed" }, [h("div", { class: "row items-center q-gutter-sm q-py-xs" }, [
                h("strong", this.dashboard.title || this.dashboard.definitionId), h("span", { class: "text-caption" }, report.rangeLabel(this.dashboard.requestedTime || this.dashboard.absoluteTime)),
                this.dashboard.display ? null : h("a", { href: this.openUrl() }, "Open in Dashboards")]), ...entries.flatMap(([id, item]) => (item.notices || []).filter((notice) => notice && notice.level === "error").map((notice) => h("p", { role: "status", class: "text-caption text-negative" }, (item.title || id) + ": " + (notice.message || "")))), layout(this.dashboard.layout, "root")]);
            const toolbar = this.kiosk ? null : h("div", { class: "row items-center q-gutter-sm q-py-sm" }, [...variables, picker,
                h("label", ["Refresh ", h("select", { value: this.refreshSeconds, onChange: (event) => { this.refreshSeconds = Number(event.target.value); this.setRefresh(); } },
                    [0, 5, 15, 30, 60, 300].map((seconds) => h("option", { value: seconds }, seconds ? seconds + "s" : "Off")))]),
                h("button", { type: "button", class: "q-btn q-pa-xs", onClick: () => root.location.reload() }, "Refresh now"),
                h("span", "Charts share a cursor. Drag a time range to zoom all panels; double click to reset chart zoom."),
                h("button", { type: "button", class: "q-btn q-pa-xs", onClick: this.share }, "Copy absolute-time link"),
                h("button", { type: "button", class: "q-btn q-pa-xs", onClick: () => { this.kiosk = true; } }, "Kiosk (Alt+K)") ]);
            const single = !this.kiosk && this.dashboard.panelId ? h("p", { class: "row items-center q-gutter-sm" }, [h("span", "Showing panel " + ((byId[this.dashboard.panelId] || {}).title || this.dashboard.panelId) + "."),
                h("button", { type: "button", class: "q-btn q-pa-xs", onClick: this.allPanels }, "All panels (Esc)")]) : null;
            return h("div", { class: "m-report-dashboard", style: this.kiosk ? { position: "fixed", inset: "0", zIndex: "10000", overflow: "auto", background: "var(--m-panel-bg,white)", padding: "12px" } : {} },
                [toolbar, shared, single, !this.kiosk && Object.keys(this.dashboard.datasetFields || {}).length ? h(components["m-dashboard-filters"],{dashboard:this.dashboard,onApply:this.applyFilters}):null, this.kiosk ? h("button", { type: "button", onClick: () => { this.kiosk = false; } }, "Exit kiosk (Esc)") : null, layout(this.dashboard.layout, "root")]);
        }
    };
    if (moqui.qvt && moqui.qvt.registerLate) Object.entries(components).filter(([name]) => ["m-report-value-filter","m-dashboard-filters","m-report-time-picker","m-report-transform-editor","m-report-field-editor","m-report-variable-editor","m-report-layout-editor","m-report-composition-editor","m-report-querybar", "m-report-playlist", "m-report-panel", "m-dashboard", "m-trace-waterfall", "m-session-replay", "m-log-tail", "m-report-definition-editor"].includes(name))
        .forEach(([name, component]) => moqui.qvt.registerLate(name, component));
})(typeof window !== "undefined" ? window : globalThis);
