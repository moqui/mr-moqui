sri.pushSingleFormMapContext(fieldValues);
try {
    const $hidden = [];
    const $hiddenMap = sri.getFormHiddenParameters({"name":"form-single","attrs":{"name":"LinkForm"},"children":[{"name":"field","attrs":{"name":"a"},"children":[{"name":"default-field","attrs":{},"children":[{"name":"link","attrs":{"url":"go","text":"Go ${a}","link-type":"anchor"}}]}]},{"name":"field","attrs":{"name":"b"},"children":[{"name":"default-field","attrs":{},"children":[{"name":"link","attrs":{"url":"go","text":"Hidden ${b}","link-type":"hidden-form-link","condition":"b != null"}}]}]},{"name":"field","attrs":{"name":"c"},"children":[{"name":"default-field","attrs":{},"children":[{"name":"link","attrs":{"url":"go","text":"Plain","link-type":"auto"}}]}]},{"name":"field","attrs":{"name":"d"},"children":[{"name":"default-field","attrs":{},"children":[{"name":"link","attrs":{"url":"go","entity-name":"moqui.basic.Enumeration","link-type":"anchor","text":"${description}"}}]}]},{"name":"field","attrs":{"name":"e"},"children":[{"name":"default-field","attrs":{},"children":[{"name":"link","attrs":{"url":"go","text":"Mapped ${v}","text-map":"{v: 1}","link-type":"anchor"}}]}]}],"parent":{"name":"widgets","attrs":{}}}) || {};
    const $hiddenKeys = Object.keys($hiddenMap);
    for (let $hi = 0; $hi < $hiddenKeys.length; $hi++) {
        const $key = $hiddenKeys[$hi];
        const $value = $hiddenMap[$key];
        if ($value == null || $value === "") continue;
        if ($secret.has(String($key).toLowerCase()) || $hidden.some(($h) => $h.name === $key)) continue;
        $hidden.push({name:String($key),value:String($value)});
    }
    let $transitionUrl = "";
    let $formWrites = false;
    // for the others who have this form of this record open (docs/logic/Entity-Watch.md, Editing a form together)
    const $shared = "" === "post" && $made && !$made.getDisableLink() ? sri.coEditForm("LinkForm", "") : null;
    const $coEdit = $shared ? [] : null;
    $openChildren({t:"form",id:$uid("LinkForm"),name:"LinkForm",kind:"single",excludeEmptyFields:false,transitionUrl:$transitionUrl,domId:(String("LinkForm" ?? "") + $sec()),writes:$formWrites,method:"",hidden:$hidden,submitMessage:"",backgroundReloadId:"",backgroundHideId:"",...($shared ? {coEdit:$shared} : {})});
    {
    const $l = (() => {
            let $text = ec.resource.expand("Go ${a}");
            if ($text == null || $text === "null") $text = "";
            
            const $made = sri.makeUrlByType("go", "transition", {"name":"link","attrs":{"url":"go","text":"Go ${a}","link-type":"anchor"},"parent":{"name":"default-field","attrs":{},"parent":{"name":"field","attrs":{"name":"a"},"parent":{"name":"form-single","attrs":{"name":"LinkForm"},"parent":{"name":"widgets","attrs":{}}}}}}, "true");
            const $link = {t:"link",id:$uid("LinkForm.a"),text:String($text),url:$made ? ($made.getUrlWithParams() || "") : ""};
            
            if ($made && $made.getDisableLink()) $link.disabled = true;
            // asked once: whether the URL is a transition decides writes and the method
            const $isTransition = !!$made && $made.isTransition();
            if ($isTransition && !$made.isReadOnly()) $link.writes = true;
            $link.kind = "anchor";
            
            
            
            
            
            
            
            
            
            return $link;
        })();
    if ($l.text || $l.icon || $l.tooltip) $emit($l);
}
if (b != null) {
{
    const $l = (() => {
            let $text = ec.resource.expand("Hidden ${b}");
            if ($text == null || $text === "null") $text = "";
            
            const $made = sri.makeUrlByType("go", "transition", {"name":"link","attrs":{"url":"go","text":"Hidden ${b}","link-type":"hidden-form-link","condition":"b != null"},"parent":{"name":"default-field","attrs":{},"parent":{"name":"field","attrs":{"name":"b"},"parent":{"name":"form-single","attrs":{"name":"LinkForm"},"parent":{"name":"widgets","attrs":{}}}}}}, "true");
            const $link = {t:"link",id:$uid("LinkForm.b"),text:String($text),url:$made ? ($made.getUrlWithParams() || "") : ""};
            
            if ($made && $made.getDisableLink()) $link.disabled = true;
            // asked once: whether the URL is a transition decides writes and the method
            const $isTransition = !!$made && $made.isTransition();
            if ($isTransition && !$made.isReadOnly()) $link.writes = true;
            $link.kind = "hidden-form-link";
            
            
            
            
            
            $link.method = "post";
            if ($isTransition && !$link.method && !sri.isAnchorLink({"name":"link","attrs":{"url":"go","text":"Hidden ${b}","link-type":"hidden-form-link","condition":"b != null"},"parent":{"name":"default-field","attrs":{},"parent":{"name":"field","attrs":{"name":"b"},"parent":{"name":"form-single","attrs":{"name":"LinkForm"},"parent":{"name":"widgets","attrs":{}}}}}}, $made)
                && $made.getTransitionMethod() !== "get") $link.method = "post";
            // in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
            if ($isTransition) $link.url = $made.getPostUrlWithParams() || "";
            
            return $link;
        })();
    if ($l.text || $l.icon || $l.tooltip) $emit($l);
}
}
{
    const $l = (() => {
            let $text = $xc("Plain");
            if ($text == null || $text === "null") $text = "";
            
            const $made = sri.makeUrlByType("go", "transition", {"name":"link","attrs":{"url":"go","text":"Plain","link-type":"auto"},"parent":{"name":"default-field","attrs":{},"parent":{"name":"field","attrs":{"name":"c"},"parent":{"name":"form-single","attrs":{"name":"LinkForm"},"parent":{"name":"widgets","attrs":{}}}}}}, "true");
            const $link = {t:"link",id:$uid("LinkForm.c"),text:String($text),url:$made ? ($made.getUrlWithParams() || "") : ""};
            
            if ($made && $made.getDisableLink()) $link.disabled = true;
            // asked once: whether the URL is a transition decides writes and the method
            const $isTransition = !!$made && $made.isTransition();
            if ($isTransition && !$made.isReadOnly()) $link.writes = true;
            $link.kind = "auto";
            
            
            
            
            
            
            if ($isTransition && !$link.method && !sri.isAnchorLink({"name":"link","attrs":{"url":"go","text":"Plain","link-type":"auto"},"parent":{"name":"default-field","attrs":{},"parent":{"name":"field","attrs":{"name":"c"},"parent":{"name":"form-single","attrs":{"name":"LinkForm"},"parent":{"name":"widgets","attrs":{}}}}}}, $made)
                && $made.getTransitionMethod() !== "get") $link.method = "post";
            // in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
            if ($isTransition && $link.method === "post") $link.url = $made.getPostUrlWithParams() || "";
            
            return $link;
        })();
    if ($l.text || $l.icon || $l.tooltip) $emit($l);
}
{
    const $l = (() => {
            let $text = sri.getFieldEntityValue({"name":"link","attrs":{"url":"go","entity-name":"moqui.basic.Enumeration","link-type":"anchor","text":"${description}"},"parent":{"name":"default-field","attrs":{},"parent":{"name":"field","attrs":{"name":"d"},"parent":{"name":"form-single","attrs":{"name":"LinkForm"},"parent":{"name":"widgets","attrs":{}}}}}});
            if ($text == null || $text === "null") $text = "";
            
            const $made = sri.makeUrlByType("go", "transition", {"name":"link","attrs":{"url":"go","entity-name":"moqui.basic.Enumeration","link-type":"anchor","text":"${description}"},"parent":{"name":"default-field","attrs":{},"parent":{"name":"field","attrs":{"name":"d"},"parent":{"name":"form-single","attrs":{"name":"LinkForm"},"parent":{"name":"widgets","attrs":{}}}}}}, "true");
            const $link = {t:"link",id:$uid("LinkForm.d"),text:String($text),url:$made ? ($made.getUrlWithParams() || "") : ""};
            
            if ($made && $made.getDisableLink()) $link.disabled = true;
            // asked once: whether the URL is a transition decides writes and the method
            const $isTransition = !!$made && $made.isTransition();
            if ($isTransition && !$made.isReadOnly()) $link.writes = true;
            $link.kind = "anchor";
            
            
            
            
            
            
            
            
            
            return $link;
        })();
    if ($l.text || $l.icon || $l.tooltip) $emit($l);
}
{
    const $l = (() => {
            let $text = ec.resource.expand("Mapped ${v}", "", {v: 1});
            if ($text == null || $text === "null") $text = "";
            
            const $made = sri.makeUrlByType("go", "transition", {"name":"link","attrs":{"url":"go","text":"Mapped ${v}","text-map":"{v: 1}","link-type":"anchor"},"parent":{"name":"default-field","attrs":{},"parent":{"name":"field","attrs":{"name":"e"},"parent":{"name":"form-single","attrs":{"name":"LinkForm"},"parent":{"name":"widgets","attrs":{}}}}}}, "true");
            const $link = {t:"link",id:$uid("LinkForm.e"),text:String($text),url:$made ? ($made.getUrlWithParams() || "") : ""};
            
            if ($made && $made.getDisableLink()) $link.disabled = true;
            // asked once: whether the URL is a transition decides writes and the method
            const $isTransition = !!$made && $made.isTransition();
            if ($isTransition && !$made.isReadOnly()) $link.writes = true;
            $link.kind = "anchor";
            
            
            
            
            
            
            
            
            
            return $link;
        })();
    if ($l.text || $l.icon || $l.tooltip) $emit($l);
}
$closeChildren();
    // a form that names no record of its own shares the fields of the record its map is
    if ($shared) sri.coEditFields($shared, true, $coEdit);
} finally {
    sri.popContext();
}
{
    const $l = (() => {
            let $text = $xc("Standalone");
            if ($text == null || $text === "null") $text = "";
            
            const $made = sri.makeUrlByType("go", "transition", {"name":"link","attrs":{"url":"go","text":"Standalone"},"parent":{"name":"widgets","attrs":{}}}, "true");
            const $link = {t:"link",id:$uid("widgets/link"),text:String($text),url:$made ? ($made.getUrlWithParams() || "") : ""};
            
            if ($made && $made.getDisableLink()) $link.disabled = true;
            // asked once: whether the URL is a transition decides writes and the method
            const $isTransition = !!$made && $made.isTransition();
            if ($isTransition && !$made.isReadOnly()) $link.writes = true;
            
            
            
            
            
            
            
            if ($isTransition && !$link.method && !sri.isAnchorLink({"name":"link","attrs":{"url":"go","text":"Standalone"},"parent":{"name":"widgets","attrs":{}}}, $made)
                && $made.getTransitionMethod() !== "get") $link.method = "post";
            // in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
            if ($isTransition && $link.method === "post") $link.url = $made.getPostUrlWithParams() || "";
            
            return $link;
        })();
    if ($l.text || $l.icon || $l.tooltip) $emit($l);
}
if (name) {
$emit({t:"text",id:$uid("widgets/label[0]"),text:ec.resource.expand("Cond ${name}")});
}
$emit({t:"text",id:$uid("widgets/label[1]"),text:ec.resource.expand("Mapped ${v}", "", {v: 2})});
$emit({t:"image",id:$uid("widgets/image"),alt:String(ec.resource.expand("An image") || ""),url:String(ec.resource.expandNoL10n("/img.png") || "")});
