$openChildren({t:"dialog",id:$uid("New"),title:ec.resource.expand("Create"),button:ec.resource.expand("New ${kind}")});
$emit({t:"text",id:$uid("widgets/New/label"),text:ec.resource.expand("in dialog")});
sri.pushSingleFormMapContext(fieldValues);
try {
    const $hidden = [];
    const $hiddenMap = sri.getFormHiddenParameters({"name":"form-single","attrs":{"name":"NewForm","transition":"create","focus-field":"name","background-submit":"true","background-hide-id":"New","submit-message":"Saved"},"children":[{"name":"field","attrs":{"name":"name"},"children":[{"name":"default-field","attrs":{"title":"Name"},"children":[{"name":"text-line","attrs":{}}]}]}],"parent":{"name":"container-dialog","attrs":{"id":"New","button-text":"New ${kind}","title":"Create"},"parent":{"name":"widgets","attrs":{}}}}) || {};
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
    // a form that goes to a screen, not a transition, opens that screen with its fields as parameters
    let $formMethod = "post";
    const $made = sri.makeUrlByType("create", "transition", {"name":"form-single","attrs":{"name":"NewForm","transition":"create","focus-field":"name","background-submit":"true","background-hide-id":"New","submit-message":"Saved"},"parent":{"name":"container-dialog","attrs":{"id":"New","button-text":"New ${kind}","title":"Create"},"parent":{"name":"widgets","attrs":{}}}}, "true");
$transitionUrl = $made ? ($made.url || "") : "";
$formWrites = !!$made && (!$made.isScreenUrl() || $made.isTransition()) && !$made.isReadOnly();
if ($made && $made.isScreenUrl() && !$made.isTransition()) $formMethod = "get";
{
        // the transition's service in-parameters that are parameters of the current screen (EditBudget's budgetId for
        // update#Budget) go with the post, unless the form has a field of that name; another context value that only
        // shares a parameter's name (a statusId the form leaves out) is not posted over the record
        const $own = ["name"];
        const $given = $made ? ($made.getParameterMap() || {}) : {};
        const $screenKeys = sri.getScreenUrlInstance().getParameterMap() || {};
        for (const $key of Object.keys($given)) {
            const $value = $given[$key];
            if (!Object.prototype.hasOwnProperty.call($screenKeys, $key)) continue;
            if ($value == null || $value === "" || $own.includes($key) || $secret.has(String($key).toLowerCase()) || $hidden.some(($h) => $h.name === $key)) continue;
            $hidden.push({name:String($key),value:String($value)});
        }
        // in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
        const $said = $made ? $made.getFormPageValues($own.concat($hidden.map(($h) => $h.name)), false) : null;
        if ($said) $hidden.push({name:"moquiPageValues",value:$said});
    }
    const $focusName = ec.resource.expandNoL10n("name", "");
if ($focusName && $focusName !== "null" && !$stack.inDialog) sri.setFocusField("NewForm" + "." + $focusName);
// for the others who have this form of this record open (docs/logic/Entity-Watch.md, Editing a form together)
    const $shared = $formMethod === "post" && $made && !$made.getDisableLink() ? sri.coEditForm("NewForm", "") : null;
    const $coEdit = $shared ? [] : null;
    $openChildren({t:"form",id:$uid("NewForm"),name:"NewForm",kind:"single",excludeEmptyFields:false,transitionUrl:$transitionUrl,domId:(String("NewForm" ?? "") + $sec()),writes:$formWrites,method:$formMethod,hidden:$hidden,submitMessage:ec.resource.expand("Saved"),backgroundSubmit:true,backgroundReloadId:"",backgroundHideId:"New",focusField:($focusName && $focusName !== "null" ? $focusName : ""),...($shared ? {coEdit:$shared} : {})});
    {
    const $node = (() => {
            let $required = false;
            const $max = 0;
            const $hint = sri.getFieldValidation({"name":"default-field","attrs":{"title":"Name"},"parent":{"name":"field","attrs":{"name":"name"},"parent":{"name":"form-single","attrs":{"name":"NewForm","transition":"create","focus-field":"name","background-submit":"true","background-hide-id":"New","submit-message":"Saved"},"parent":{"name":"container-dialog","attrs":{"id":"New","button-text":"New ${kind}","title":"Create"},"parent":{"name":"widgets","attrs":{}}}}}});
            if ($hint && String($hint.classes || "").split(/\s+/).indexOf("required") >= 0) $required = true;
            const $rules = [];
            const $found = sri.getFieldValidationRules({"name":"default-field","attrs":{"title":"Name"},"parent":{"name":"field","attrs":{"name":"name"},"parent":{"name":"form-single","attrs":{"name":"NewForm","transition":"create","focus-field":"name","background-submit":"true","background-hide-id":"New","submit-message":"Saved"},"parent":{"name":"container-dialog","attrs":{"id":"New","button-text":"New ${kind}","title":"Create"},"parent":{"name":"widgets","attrs":{}}}}}}) || [];
            for (let $ri = 0; $ri < $found.length; $ri++) {
                if ($found[$ri].kind === "required") $required = true;
                else $rules.push($found[$ri]);
            }
            const $field = {t:"field",id:$uid("NewForm.name"),name:"name",title:String(ec.l10n.localize("Name") || ""),w:{kind:"textLine",value:String(sri.getFieldValueString({"name":"text-line","attrs":{},"parent":{"name":"default-field","attrs":{"title":"Name"},"parent":{"name":"field","attrs":{"name":"name"},"parent":{"name":"form-single","attrs":{"name":"NewForm","transition":"create","focus-field":"name","background-submit":"true","background-hide-id":"New","submit-message":"Saved"},"parent":{"name":"container-dialog","attrs":{"id":"New","button-text":"New ${kind}","title":"Create"},"parent":{"name":"widgets","attrs":{}}}}}}}) || "" || "")}};
            if ($required) $field.required = true;
            if ($max > 0) $field.maxlength = $max;
            if ($rules.length) $field.rules = $rules;
            
            
            return $field;
        })();
    $emit($node);
    if ($coEdit && !$node.w.disabled) $coEdit.push(["name", "text"]);
}
$closeChildren();
    // a form that names no record of its own shares the fields of the record its map is
    if ($shared) sri.coEditFields($shared, true, $coEdit);
} finally {
    sri.popContext();
}
$closeChildren();
