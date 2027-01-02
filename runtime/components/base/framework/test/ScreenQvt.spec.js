// QVT screen rendering. Moved from template/screen/ScreenQvt.test.js; no database, the module text comes from the component resources.
spec({ database: false });

function readModule(file) {
    const location = file === "../TemplateSupport.js"
        ? "component://framework/template/TemplateSupport.js"
        : "component://framework/template/screen/" + file;
    return runInContext(ec.resource.getLocationText(location), {});
}

// The ScreenSupport helpers a runtime takes as source (parseOrder, stepLinks, formDefaultsSource); the macro tables are not compiled here.
function support() {
    const S = readModule('ScreenSupport.js')({});
    return { anyMacros: () => ({}), allElements: [], opaqueElements: [], parseOrder: S.parseOrder, stepLinks: S.stepLinks, formDefaultsSource: S.formDefaultsSource };
}

function renderList({ saved = true, header = true, denied = false, hideNav = false, noSearch = false, finds = [], active = null, scheduled = null, fields = [], hidden = {}, headerColumns = null, headerFields = [] } = {}) {
    const factory = readModule('ScreenQvt.js');
    const module = factory({ stmt: fn => fn, noops: () => ({}) }, support());
    let html = '';
    const url = () => ({
        path: '/qapps/FindThing', getDisableLink: () => denied,
        cloneUrlInstance: url, removeParameter() { return this; },
        getParameterMap: () => ({ statusId: 'PmntProposed' }), getPageParameterMap: () => ({}), getFormPageValues: () => null,
        addParameter(name, value) { this.pathWithParams = this.path + '?' + name + '=' + value; return this; }
    });
    const context = {
        sri: {
            write: text => { html += text; }, buildUrl: url, makeUrlByType: url,
            getScreenUrlInstance: url, getCurrentScreenUrl: url,
            getFormHiddenParameters: () => hidden, getListRows: () => null, formListKeyFields: () => [], getFormListHeaderValues: () => ({}),
            getUserFormListFinds: () => finds, getUserDefaultFormListFindId: () => '', getFormListFindScreenScheduled: () => scheduled,
            getSavedFindFullLocation: (name) => '/qapps/FindThing.xml.form_list$' + name,
            pushSingleFormMapContext() {}, popContext() {}, safeCloseList() {}
        },
        ec: {
            context: {
                get: key => key === 'hideNav' && hideNav ? 'true' : key === 'formListFindId' ? active : null,
                sharedMap: { _entityListNoSearchParms: noSearch }
            },
            l10n: { localize: text => text }, resource: { expand: text => text }
        }
    };
    runInContext(module.runtime, context);
    if (headerColumns) {
        context.$mqQvt.headerCell(headerColumns, { headerDialog: true });
        return html;
    }
    context.$mqQvt.formList({ count: 0 }, { attrs: {
        name: 'PaymentList', list: 'payments', 'saved-finds': String(saved), 'header-dialog': String(header)
    } }, [], { headerForm: header, valueDescs: { h: [] }, allFields: fields, summaryFields: fields, headerFields });
    return html;
}

feature('empty entity displays preserve a line in list cells, not single-form inputs', { expect() { (function () {
    const factory = readModule('ScreenQvt.js');
    const module = factory({ stmt: fn => fn, noops: () => ({}) }, support());
    for (const kind of ['form-list', 'form-single']) {
        for (const value of ['', 'Asset <Good>']) {
            let html = '';
            const field = { attrs: { name: 'productClassEnumId' }, parent: { name: kind, attrs: { name: 'ProductsForm' } } };
            const widget = { attrs: {}, parent: { attrs: {}, parent: field } };
            const context = {
                sri: { write: text => { html += text; }, getFieldEntityValue: () => value, getFieldValuePlainString: () => '' },
                ec: { context: { get: () => null }, resource: { expand: text => text }, l10n: { localize: text => text } }
            };
            runInContext(module.runtime, context);
            context.$mqQvt.displayEntity(widget);
            if (kind === 'form-list') assert.ok(html.includes('<template v-slot:default>' + (value ? 'Asset &lt;Good&gt;' : '&nbsp;') + '</template>'));
            else assert.doesNotMatch(html, /&nbsp;|v-slot:default/);
        }
    }
})(); } });

function dialog(html, id) {
    return html.match(new RegExp('<m-container-dialog id="' + id + '"[^>]*>([\\s\\S]*?)</m-container-dialog>'))?.[1];
}

feature('server-static remote choices preserve the current description before searching', { expect() { (function () {
    const T = readModule('../TemplateSupport.js');
    const module = readModule('ScreenQvtStatic.js')(T, readModule('ScreenSupport.js')(T));
    const optionsFor = (value, fixed, multiple) => {
        let html = '';
        const form = { name: 'form-single', attrs: { name: 'QuickTask' }, children: [] };
        const field = { name: 'field', attrs: { name: 'assignToPartyId', from: 'myPartyId' }, parent: form, children: [] };
        const sub = { name: 'default-field', attrs: { title: 'Assignee' }, parent: field, children: [] };
        const widget = { name: 'drop-down', attrs: { 'current-description': '${myName}', 'allow-multiple': String(!!multiple) },
            parent: sub, children: [] };
        if (fixed) widget.children.push({ name: 'option', attrs: { key: 'EX_JOHN_DOE', text: 'Existing authorized name' }, children: [], parent: widget });
        widget.children.push({ name: 'dynamic-options', attrs: { transition: 'searchPeople', 'server-search': 'true', 'min-length': '1' }, children: [], parent: widget });
        sub.children.push(widget);
        field.children.push(sub);
        form.children.push(field);
        const context = { sri: { write: text => { html += text; }, staticCheck() {},
            staticUrl: () => ({ path: '/qapps/Commons/QuickCreate/searchPeople', parameters: [] }) } };
        runInContext(module.runtime, context);
        context.$mqQvtS.widgetFns['drop-down'](widget);
        const encoded = html.match(/:options="([^"]*)"/)[1];
        const expression = encoded.replace(/&quot;/g, '"').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');
        return runInContext('(' + expression + ')', {
            $scope: {}, myPartyId: value, myName: 'John Doe',
            $mq: { cur: (current, many, fallback) => current || fallback, str: current => current == null ? '' : String(current) },
            ec: { l10n: { localize: text => text }, resource: {
                expandNoL10n: (pattern, expressions) => pattern.replace(/\$\{([^}]+)\}/g, (_, key) => expressions[key]())
            } }
        });
    };
    assert.deepEqual(optionsFor('EX_JOHN_DOE', false, false), [{ value: 'EX_JOHN_DOE', label: 'John Doe' }]);
    assert.deepEqual(optionsFor('EX_JOHN_DOE', true, false), [{ value: 'EX_JOHN_DOE', label: 'Existing authorized name' }]);
    assert.deepEqual(optionsFor('', false, false), []);
    assert.deepEqual(optionsFor('EX_JOHN_DOE', false, true), []);
})(); } });

feature('icon-only action links use their tooltip as an accessible name in both qvt renderers', { expect() { (function () {
    const T = readModule('../TemplateSupport.js');
    for (const file of ['ScreenQvt.js', 'ScreenQvtStatic.js']) {
        const module = readModule(file)(T, readModule('ScreenSupport.js')(T));
        const render = (text) => {
            let html = '';
            const url = { path: '/qapps/Commons/Panel/Today/markDone', getDisableLink: () => false,
                isTransition: () => true, getTransitionMethod: () => 'post', isReadOnly: () => false,
                getPostParameterMap: () => ({workEffortId: 'review-task'}) };
            const context = {
                sri: { write: value => { html += value; }, makeUrlByType: () => url, isAnchorLink: () => false,
                    staticUrl: () => ({ path: url.path, exists: true, isScreen: false, parameters: [] }), staticDisableKey: () => 'mqDisable_action' },
                ec: { context: { get: () => null }, l10n: { localize: value => value }, resource: { expand: value => value } }
            };
            runInContext(module.runtime, context);
            const node = { name: 'link', attrs: { id: 'TaskDone', url: 'markDone', 'link-type': 'hidden-form-link',
                icon: 'sym_o_check', text, tooltip: 'Complete review task' }, children: [] };
            const renderer = file === 'ScreenQvt.js' ? context.$mqQvt : context.$mqQvtS;
            renderer.link(node, false);
            return html;
        };
        assert.match(render(''), /aria-label="(?:ec\.l10n\.localize\(')?Complete review task/);
        assert.doesNotMatch(render('Complete'), /aria-label=/);
    }
})(); } });

feature('sortable headers separate title and sort links with whitespace like Java', { expect() { (function () {
    const html = renderList({ headerColumns: [
        { name: 'projectId', title: () => 'Project <ID>', orderBy: 'true' },
        { name: 'purpose', title: () => 'Purpose' }
    ] });
    assert.match(html, /Project &lt;ID&gt;\s+<span class="form-order-by">\s*<m-link/);
    assert.match(html, /<\/m-link>\s+<m-link/);
    assert.match(html, /href="\/qapps\/FindThing\?orderByField=projectId"/);
    assert.match(html, /href="\/qapps\/FindThing\?orderByField=-projectId"/);
    assert.match(html, />Purpose<\/div>/);
    assert.equal((html.match(/class="form-order-by"/g) || []).length, 1);
})(); } });

feature('Find Options includes header-only filters and sort choices in declaration order', { expect() { (function () {
    const rendered = [];
    const html = renderList({ headerFields: [
        { name: 'find', title: () => 'Find', dialogAction: true, dialogField: () => rendered.push('find') },
        { name: 'orderType', title: () => 'Order Type', dialogField: () => rendered.push('orderType') },
        { name: 'orderName', title: () => 'Name', orderBy: 'case-insensitive', dialogField: () => rendered.push('orderName') }
    ] });
    assert.deepEqual(rendered, ['orderType', 'orderName', 'find']);
    assert.match(html, /_hdialog" width="960"/);
    const find = dialog(html, 'PaymentList_hdialog');
    assert.match(find, /'value':'\^orderName'/);
    assert.match(find, /'value':'-\^orderName'/);
    assert.ok(find.indexOf('m-find-fields') < find.indexOf('m-find-sort'));
    assert.ok(find.indexOf('m-find-sort') < find.indexOf('m-dialog-actions'));
    assert.match(find, /type="button" name="clearParameters"/);
})(); } });

feature('compiled Find Options keeps header-only filters outside table columns', { expect() { (function () {
    const T = readModule('../TemplateSupport.js');
    const module = readModule('ScreenQvt.js')(T, readModule('ScreenSupport.js')(T));
    const node = (name, attrs = {}, children = []) => {
        const result = { name, attrs, children,
            source: name === 'radio' ? '$v.radio();' : name === 'text-find' ? '$v.textFind();' : '' };
        children.forEach(child => { child.parent = result; });
        return result;
    };
    const form = node('form-list', { name: 'OrderList' }, [
        node('field', { name: 'orderType' }, [node('header-field', {}, [node('radio')])]),
        node('field', { name: 'orderName' }, [node('header-field', { 'show-order-by': 'case-insensitive' }, [node('text-find')])])
    ]);
    let config;
    const rendered = [];
    const context = {
        sri: { doBoundaryComments: () => false, openFormList: () => ({}), pushContext() {}, popContext() {}, write() {} },
        $v: { formList: (info, form, columns, cfg) => { config = cfg; },
            fieldBox() {}, fieldBoxClose() {}, radio: () => rendered.push('radio'), textFind: () => rendered.push('text-find') }
    };
    runInContext(module.macros['form-list'](form, []), context);
    assert.equal(config.allFields.length, 0);
    assert.deepEqual(Array.from(config.headerFields, field => field.name), ['orderType', 'orderName']);
    assert.equal(config.headerFields[1].orderBy, 'case-insensitive');
    config.headerFields.forEach(field => field.dialogField());
    assert.deepEqual(rendered, ['radio', 'text-find']);
})(); } });

feature('empty-list warning reads the shared no-search-parameters marker', { expect() { (function () {
    const required = renderList({ noSearch: true });
    assert.match(required, /Find Options required to view results/);
    assert.doesNotMatch(required, /No results found/);
    const searched = renderList();
    assert.match(searched, /No results found/);
    assert.doesNotMatch(searched, /Find Options required to view results/);
})(); } });

feature('saved finds have a separate named dialog, not inside Find Options', { expect() { (function () {
    const html = renderList();
    const saved = dialog(html, 'PaymentList_sfdialog');
    assert.ok(saved);
    assert.match(saved, /icon="find_in_page" label="Saved Finds"/);
    assert.match(saved, /label="Save New Find"/);
    assert.match(saved, /\/qapps\/FindThing\.xml\.form_list\$PaymentList/);
    const find = dialog(html, 'PaymentList_hdialog');
    assert.match(find, /label="Find Options"/);
    assert.match(find, /label="Clear Parameters"/);
    assert.doesNotMatch(find, /Save New Find|_NewFind/);
})(); } });

feature('saved finds remain available without a header dialog', { expect() { (function () {
    const html = renderList({ header: false });
    assert.ok(dialog(html, 'PaymentList_sfdialog'));
    assert.equal(dialog(html, 'PaymentList_hdialog'), undefined);
})(); } });

feature('disabled, unauthorized and hidden navigation do not expose saved finds', { expect() { (function () {
    for (const options of [{ saved: false }, { denied: true }, { hideNav: true }]) {
        assert.equal(dialog(renderList(options), 'PaymentList_sfdialog'), undefined);
    }
})(); } });

feature('server-static forms also separate Saved Finds from Find Options', { expect() { (function () {
    const T = readModule('../TemplateSupport.js');
    const module = readModule('ScreenQvtStatic.js')(T, readModule('ScreenSupport.js')(T));
    let html = '';
    const context = { sri: { write: text => { html += text; }, staticUrl: () => ({ path: '/qapps/FindThing', exists: true }), staticDisableKey: () => 'mqDisable_test' } };
    runInContext(module.runtime, context);
    // a find field, as a list with none draws no Find Options dialog (Big-Reviews1 4.3)
    const node = (name, attrs = {}, children = []) => {
        const result = { name, attrs, children };
        children.forEach(child => { child.parent = result; });
        return result;
    };
    const find = node('field', { name: 'paymentId' }, [node('header-field', {}, [node('text-find')])]);
    context.$mqQvtS.formList(node('form-list', { name: 'PaymentList', list: 'payments', 'saved-finds': 'true', 'header-dialog': 'true' }, [find]), [], [find]);
    assert.match(dialog(html, 'PaymentList_hdialog'), /Find Options/);
    assert.match(dialog(html, 'PaymentList_sfdialog'), /icon="find_in_page"/);
    assert.match(dialog(html, 'PaymentList_sfdialog'), /Save New Find/);
    assert.match(dialog(html, 'PaymentList_sfdialog'), /nv\.findUrl\('_clear'\)/);
    assert.match(dialog(html, 'PaymentList_sfdialog'), /Clear Current Find/);
    assert.doesNotMatch(dialog(html, 'PaymentList_hdialog'), /Save New Find|_NewFind/);
    const saved = dialog(html, 'PaymentList_sfdialog');
    assert.match(saved, /<template v-if="nv\.activeFind">/);
    assert.match(saved, /v-if="nv\.activeScheduled"/);
    assert.match(saved, /<m-form[^>]*id="PaymentList_SCHED"[^>]*:fields-initial="nv\.scheduleFields\(\)"/);
    assert.match(saved, /name="ScheduleFind" value="Y"/);
    assert.match(saved, /:data-confirm="ec\.l10n\.localize\('Setup a schedule/);
    assert.ok(saved.indexOf('nv.findUrl(mqFind.formListFindId)') < saved.indexOf('PaymentList_NewFind'));
    assert.ok(saved.indexOf('PaymentList_NewFind') < saved.indexOf('PaymentList_SCHED'));
    assert.match(saved, /<details v-if="nv\.activeFind"[^>]*m-saved-find-schedule/);
    assert.match(saved, /name="DeleteFind"[^>]*:data-confirm="ec\.l10n\.localize\('Delete saved find'\)[^"]*mqFind\.description/);
})(); } });

feature('filter summary uses all fields, escapes labels and keeps hidden reset parameters only', { expect() { (function () {
    const html = renderList({
        fields: [
            { title: () => 'Type <&>', summary: () => 'Transfer <script>' },
            { title: () => 'Empty', summary: () => '' },
            { title: () => 'Ignored' }
        ],
        hidden: { organizationPartyId: 'ORG_TEST' }
    });
    assert.match(html, /<strong>Type &lt;&amp;&gt;:<\/strong> <span class="text-positive">Transfer &lt;script&gt;<\/span>/);
    assert.doesNotMatch(html, /<strong>Empty|<strong>Ignored/);
    const reset = html.match(/<m-form-link[^>]*id="PaymentList_header_clr"[^>]*>/)?.[0];
    assert.ok(reset);
    assert.match(reset, /organizationPartyId/);
    assert.doesNotMatch(reset, /statusId|PmntProposed/);
    assert.match(html, /aria-label="Reset filters to default"/);
    assert.match(html, /<q-tooltip>Reset filters to default<\/q-tooltip>/);
})(); } });

feature('empty filters have no reset control; inline headers and hidden navigation have no summary', { expect() { (function () {
    assert.doesNotMatch(renderList(), /PaymentList_header_clr/);
    for (const options of [{ header: false }, { hideNav: true }]) {
        assert.doesNotMatch(renderList({ ...options, fields: [{ title: () => 'Type', summary: () => 'Transfer' }] }), /form-list-filter-summary|PaymentList_header_clr/);
    }
})(); } });

feature('existing saved find actions stay in the Saved Finds dialog', { expect() { (function () {
    const html = renderList({ finds: [{
        formListFind: { formListFindId: 'mine' }, description: 'My payments', isByUserId: 'true'
    }] });
    const saved = dialog(html, 'PaymentList_sfdialog');
    assert.ok(saved);
    for (const label of ['My payments', 'Update to Current', 'Make Default', 'Delete', 'Clear Current Find']) {
        assert.ok(saved.includes(label), label);
    }
    assert.match(saved, /href="\/qapps\/FindThing\?formListFindId=_clear"/);
    assert.match(saved, /name="DeleteFind"[^>]*data-confirm="Delete saved find “My payments”\?"/);
})(); } });

feature('the active saved find can be scheduled, and a scheduled one shows its schedule', { expect() { (function () {
    const finds = [{ formListFind: { formListFindId: 'mine' }, description: 'My payments', isByUserId: 'true' }];
    assert.doesNotMatch(dialog(renderList({ finds }), 'PaymentList_sfdialog'), /_SCHED|Active Saved Find/);
    const open = dialog(renderList({ finds, active: 'mine' }), 'PaymentList_sfdialog');
    assert.match(open, /<strong>Active Saved Find:<\/strong> My payments/);
    const form = open.match(/<m-form[^>]*id="PaymentList_SCHED"[^>]*>[\s\S]*?<\/m-form>/)?.[0];
    assert.ok(form, open);
    assert.match(form, /'formListFindId':'mine'/);
    assert.match(form, /'screenPath':'\/qapps\/FindThing'/);
    assert.match(form, /name="renderMode"[\s\S]*'xsl-fo'/);
    assert.match(form, /name="cronSelected"[\s\S]*'0 0 6 \? \* MON-FRI'/);
    assert.match(form, /name="ScheduleFind" value="Y"/);
    assert.match(form, /data-confirm="Setup a schedule to send this saved find to you by email\?"/);
    assert.doesNotMatch(form, /onclick/);
    assert.ok(open.indexOf('formListFindId=mine') < open.indexOf('PaymentList_NewFind'));
    assert.ok(open.indexOf('PaymentList_NewFind') < open.indexOf('PaymentList_SCHED'));
    assert.match(open, /<details class="m-saved-find-section m-saved-find-schedule"><summary>Email schedule<\/summary>/);
    const scheduled = dialog(renderList({ finds, active: 'mine', scheduled: { renderMode: 'xsl-fo', cronDescription: 'at 06:00' } }), 'PaymentList_sfdialog');
    assert.match(scheduled, /<p>\(Scheduled for PDF at 06:00\)<\/p>/);
    assert.doesNotMatch(scheduled, /_SCHED/);
})(); } });

feature('the filter summary shows a display header field by its value and a display-entity by its entity text', { expect() { (function () {
    const factory = readModule('ScreenQvt.js');
    const module = factory({ stmt: fn => fn, noops: () => ({}) }, support());
    const calls = [];
    const context = {
        sri: {
            getFieldValueString: () => 'PMT_ID',
            getFieldEntityValue: () => 'Visa ending 1111',
            getFieldTransitionValue: (...args) => { calls.push(args); return 'Labelled'; }
        },
        ec: { context: { get: () => null }, l10n: { localize: text => text } }
    };
    runInContext(module.runtime, context);
    const widget = (name, attrs = {}) => ({ name, attrs, parent: { parent: { attrs: { name: 'eitherPaymentMethodId' } } } });
    assert.equal(context.$mqQvt.valueText(widget('display', { text: 'Static text' })), 'PMT_ID');
    assert.equal(context.$mqQvt.valueText(widget('display-entity', { 'entity-name': 'PaymentMethod' })), 'Visa ending 1111');
    assert.equal(context.$mqQvt.valueText(widget('display', { 'dynamic-transition': 'getLabel' })), 'Labelled');
    assert.equal(calls[0][0], 'getLabel');
    assert.equal(calls[0][2], 'PMT_ID');
    assert.equal(context.$mqQvt.valueText(widget('hidden')), '');
})(); } });

feature('dependent remote dropdowns load initial options with one dependency', { expect() { (function () {
    const factory = readModule('ScreenQvt.js');
    const module = factory({ stmt: fn => fn, noops: () => ({}) }, support());
    let html = '';
    const context = {
        sri: {
            write: text => { html += text; }, getFieldOptions: () => new Map(), getFieldValuePlainString: () => '',
            makeUrlByType: () => ({ url: '/qapps/getGeoCountryStates', getParameterMap: () => ({}) })
        },
        ec: { context: { get: () => null }, resource: { expand: text => text }, l10n: { localize: text => text } }
    };
    runInContext(module.runtime, context);
    const field = { attrs: { name: 'stateProvinceGeoId' }, parent: { attrs: { name: 'CreatePersonForm' } } };
    const sub = { attrs: { title: '' }, parent: field };
    const widget = { attrs: {}, parent: sub, children: [{ name: 'dynamic-options', attrs: { transition: 'getGeoCountryStates', 'value-field': 'geoId' }, children: [{ name: 'depends-on', attrs: { field: 'countryGeoId' } }] }] };
    context.$mqQvt.dropDown(widget);
    assert.match(html, /options-load-init/);
    assert.match(html, /countryGeoId/);
    assert.match(html, /value-field="geoId"/);
})(); } });

feature('a drop-down or a text area of a required field is required, while the field shows', { expect() { (function () {
    const module = readModule('ScreenQvt.js')({ stmt: fn => fn, noops: () => ({}) }, support());
    const draw = (attrs, whens = [], kind = 'dropDown') => {
        let html = '';
        const context = {
            sri: { write: text => { html += text; }, getFieldOptions: () => new Map([['A', 'Alpha']]), getFieldValuePlainString: () => '', getFieldValueString: () => '' },
            ec: { context: { get: () => null }, resource: { expand: text => text, expandNoL10n: text => text }, l10n: { localize: text => text } }
        };
        runInContext(module.runtime, context);
        const sub = { attrs, parent: { attrs: { name: 'unit' }, parent: { attrs: { name: 'Edit' } } }, children: [] };
        const widget = { name: kind === 'dropDown' ? 'drop-down' : 'text-area', attrs: { 'allow-empty': 'true' }, parent: sub, children: [] };
        sub.children = [widget, ...whens.map(name => ({ name, attrs: { field: 'kind', value: 'A' }, children: [], parent: sub }))];
        context.$mqQvt[kind](widget);
        return html;
    };
    assert.doesNotMatch(draw({}), /required/);
    assert.match(draw({ required: 'true' }), / required[ >]/);
    // hidden by its visible-when it asks for nothing, and a require-when is the rule while it holds
    assert.match(draw({ required: 'true' }, ['visible-when']), / :required="/);
    assert.match(draw({}, ['require-when']), / :required="/);
    assert.doesNotMatch(draw({}, [], 'textArea'), /required/);
    assert.match(draw({ required: 'true' }, [], 'textArea'), / required[ >]/);
})(); } });

feature('a field that its rule hides counts as empty for the rules that name it', { expect() { (function () {
    const T = readModule('../TemplateSupport.js');
    const S = readModule('ScreenSupport.js')(T);
    const node = (name, attrs = {}, children = []) => {
        const result = { name, attrs, children };
        children.forEach(child => { child.parent = result; });
        return result;
    };
    const field = (name, when) => node('field', { name }, [node('default-field', {}, [node('text-line'), ...(when ? [node('visible-when', when)] : [])])]);
    const form = node('form-single', { name: 'Chore' }, [field('kind'), field('repeat', { field: 'kind', value: 'days' }), field('weekdays', { field: 'repeat', value: 'week' }),
        field('other', { field: 'repeat', operator: 'not-equals', value: 'week' }), field('none', { field: 'repeat', operator: 'empty' })]);
    const module = readModule('ScreenQvt.js')(T, S);
    // the rule of each field's box, as the page's code has it
    const code = module.macros['form-single'](form, []);
    const whens = Object.fromEntries(['repeat', 'weekdays', 'other', 'none'].map((name, at) => [name, JSON.parse(Array.from(code.matchAll(/\$v\.fieldBox\((\{.*\}), "", false/g), found => found[1])[at])]));
    let html = '';
    const context = { sri: { write: text => { html += text; } }, ec: { context: { get: () => null }, resource: { expand: text => text, expandNoL10n: text => text }, l10n: { localize: text => text } } };
    runInContext(module.runtime, context);
    const shows = (name, fields) => {
        html = '';
        context.$mqQvt.fieldBox(whens[name], '', false);
        const style = html.match(/:style="([^"]*)"/)[1].replaceAll('&amp;', '&').replaceAll('&gt;', '>').replaceAll('&#39;', "'");
        return runInContext('(' + style + ')', { formProps: { fields } }).display !== 'none';
    };
    const told = fields => ['repeat', 'weekdays', 'other', 'none'].filter(name => shows(name, fields)).join();
    assert.equal(told({ kind: 'days', repeat: 'week' }), 'repeat,weekdays');
    assert.equal(told({ kind: 'days', repeat: 'month' }), 'repeat,other');
    assert.equal(told({ kind: 'any', repeat: 'week' }), 'other,none');
})(); } });

feature('a visible-when or require-when after a widget leaves the value the widget starts with', { expect() { (function () {
    const module = readModule('ScreenQvt.js')({ stmt: fn => fn, noops: () => ({}) }, support());
    let html = '';
    const context = {
        sri: {
            // no form of this is filled in by several people together
            coEditForm: () => null,
            write: text => { html += text; }, getFieldValuePlainString: field => ({ groups: '[ONE, TWO]', due: '1798000000000' })[field.attrs.name],
            getFieldValueString: () => '2026-12-23', getNamedValuePlain: () => null, getFormSavedErrors: () => null,
            makeUrlByType: () => ({ path: '/qapps/save', getPageParameterMap: () => ({}), getFormPageValues: () => null, getDisableLink: () => false, isScreenUrl: () => false, isTransition: () => true,
                getTransitionMethod: () => 'post', isReadOnly: () => false })
        },
        ec: { context: { get: () => null }, resource: { expand: text => text }, l10n: { localize: text => text } }
    };
    runInContext(module.runtime, context);
    const desc = (name, widget, attrs) => ({ name, field: { name: 'field', attrs: { name } }, subs: [{ cond: null, sets: [], widgets: [
        { name: widget, attrs }, { name: 'visible-when', attrs: { field: 'kind', value: 'A' } }, { name: 'require-when', attrs: { field: 'kind', value: 'A' } }] }] });
    context.$mqQvt.formOpen({ name: 'form-single', attrs: { name: 'Edit', transition: 'save' } },
        [desc('groups', 'drop-down', { 'allow-multiple': 'true' }), desc('due', 'date-time', { type: 'date' })]);
    const initial = html.match(/:fields-initial="([^"]*)"/)[1];
    assert.ok(initial.includes("'groups':['ONE','TWO']"), initial);
    assert.ok(initial.includes("'due':'2026-12-23'"), initial);
})(); } });

feature('compiled summaries retain header-only filters without adding table columns', { expect() { (function () {
    const T = readModule('../TemplateSupport.js');
    const module = readModule('ScreenQvt.js')(T, readModule('ScreenSupport.js')(T));
    const node = (name, attrs = {}, children = []) => {
        const result = { name, attrs, children };
        children.forEach(child => { child.parent = result; });
        return result;
    };
    const form = node('form-list', { name: 'OrderList' }, [
        node('field', { name: 'orderType' }, [node('header-field', {}, [node('radio')])]),
        node('field', { name: 'internal' }, [node('header-field', {}, [node('hidden')])]),
        node('field', { name: 'secret', hide: 'true' }, [node('header-field', {}, [node('text-find')])])
    ]);
    let config;
    const context = {
        sri: { doBoundaryComments: () => false, openFormList: () => ({}), pushContext() {}, popContext() {} },
        $v: { formList: (info, form, columns, cfg) => { config = cfg; }, valueText: () => 'Purchase' }
    };
    runInContext(module.macros['form-list'](form, []), context);
    assert.equal(config.allFields.length, 0);
    assert.deepEqual(Array.from(config.summaryFields, field => field.name), ['orderType', 'internal', 'secret']);
    assert.equal(config.summaryFields[0].summary(), 'Purchase');
    assert.equal(config.summaryFields[1].summary, null);
    assert.equal(config.summaryFields[2].summary(), '');
})(); } });
