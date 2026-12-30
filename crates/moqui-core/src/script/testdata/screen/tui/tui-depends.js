sri.pushSingleFormMapContext(fieldValues);
try {
    const $hidden = [];
    const $hiddenMap = sri.getFormHiddenParameters({"name":"form-single","attrs":{"name":"Find","transition":"search"},"children":[{"name":"field","attrs":{"name":"countryGeoId"},"children":[{"name":"default-field","attrs":{"title":"Country"},"children":[{"name":"drop-down","attrs":{},"children":[{"name":"option","attrs":{"key":"US","text":"United States"}}]}]}]},{"name":"field","attrs":{"name":"stateGeoId"},"children":[{"name":"default-field","attrs":{"title":"State"},"children":[{"name":"drop-down","attrs":{},"children":[{"name":"dynamic-options","attrs":{"transition":"getGeoCountryStates","value-field":"geoId","label-field":"geoName","server-search":"false"},"children":[{"name":"depends-on","attrs":{"field":"countryGeoId"}}]}]}]}]}],"parent":{"name":"widgets","attrs":{}}}) || {};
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
    const $made = sri.makeUrlByType("search", "transition", {"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}, "true");
$transitionUrl = $made ? ($made.url || "") : "";
$formWrites = !!$made && (!$made.isScreenUrl() || $made.isTransition()) && !$made.isReadOnly();
if ($made && $made.isScreenUrl() && !$made.isTransition()) $formMethod = "get";
{
        // the transition's service in-parameters that are parameters of the current screen (EditBudget's budgetId for
        // update#Budget) go with the post, unless the form has a field of that name; another context value that only
        // shares a parameter's name (a statusId the form leaves out) is not posted over the record
        const $own = ["countryGeoId","stateGeoId"];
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
    // for the others who have this form of this record open (docs/logic/Entity-Watch.md, Editing a form together)
    const $shared = $formMethod === "post" && $made && !$made.getDisableLink() ? sri.coEditForm("Find", "") : null;
    const $coEdit = $shared ? [] : null;
    $openChildren({t:"form",id:$uid("Find"),name:"Find",kind:"single",excludeEmptyFields:false,transitionUrl:$transitionUrl,domId:(String("Find" ?? "") + $sec()),writes:$formWrites,method:$formMethod,hidden:$hidden,submitMessage:"",backgroundReloadId:"",backgroundHideId:"",...($shared ? {coEdit:$shared} : {})});
    {
    const $node = (() => {
            let $required = false;
            const $max = 0;
            const $hint = sri.getFieldValidation({"name":"default-field","attrs":{"title":"Country"},"parent":{"name":"field","attrs":{"name":"countryGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}});
            if ($hint && String($hint.classes || "").split(/\s+/).indexOf("required") >= 0) $required = true;
            const $rules = [];
            const $found = sri.getFieldValidationRules({"name":"default-field","attrs":{"title":"Country"},"parent":{"name":"field","attrs":{"name":"countryGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}}) || [];
            for (let $ri = 0; $ri < $found.length; $ri++) {
                if ($found[$ri].kind === "required") $required = true;
                else $rules.push($found[$ri]);
            }
            const $field = {t:"field",id:$uid("Find.countryGeoId"),name:"countryGeoId",title:String(ec.l10n.localize("Country") || ""),w:(() => {
        const $value = String(sri.getFieldValueString({"name":"drop-down","attrs":{},"parent":{"name":"default-field","attrs":{"title":"Country"},"parent":{"name":"field","attrs":{"name":"countryGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}}}) || "" || "");
        const $options = [];
        const $map = sri.getFieldOptions({"name":"drop-down","attrs":{},"children":[{"name":"option","attrs":{"key":"US","text":"United States"}}],"parent":{"name":"default-field","attrs":{"title":"Country"},"parent":{"name":"field","attrs":{"name":"countryGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}}});
        if ($map && $map.forEach) $map.forEach(($label, $key) => $options.push({value:String($key),label:String($label == null ? "" : $label)}));
        if ($value && !$options.some(($opt) => $opt.value === $value)) $options.push({value:$value,label:$value});
        return {kind:"dropDown",value:$value,options:$options};
    })()};
            if ($required) $field.required = true;
            if ($max > 0) $field.maxlength = $max;
            if ($rules.length) $field.rules = $rules;
            
            
            return $field;
        })();
    $emit($node);
    if ($coEdit && !$node.w.disabled) $coEdit.push(["countryGeoId", "choice"]);
}
{
    const $node = (() => {
            let $required = false;
            const $max = 0;
            const $hint = sri.getFieldValidation({"name":"default-field","attrs":{"title":"State"},"parent":{"name":"field","attrs":{"name":"stateGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}});
            if ($hint && String($hint.classes || "").split(/\s+/).indexOf("required") >= 0) $required = true;
            const $rules = [];
            const $found = sri.getFieldValidationRules({"name":"default-field","attrs":{"title":"State"},"parent":{"name":"field","attrs":{"name":"stateGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}}) || [];
            for (let $ri = 0; $ri < $found.length; $ri++) {
                if ($found[$ri].kind === "required") $required = true;
                else $rules.push($found[$ri]);
            }
            const $field = {t:"field",id:$uid("Find.stateGeoId"),name:"stateGeoId",title:String(ec.l10n.localize("State") || ""),w:(() => {
            const $value = String(sri.getFieldValueString({"name":"drop-down","attrs":{},"parent":{"name":"default-field","attrs":{"title":"State"},"parent":{"name":"field","attrs":{"name":"stateGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}}}) || "" || "");
            let $label = $value;
            if ($value) {
                const $found = sri.getFieldTransitionValue("getGeoCountryStates", {"name":"dynamic-options","attrs":{"transition":"getGeoCountryStates","value-field":"geoId","label-field":"geoName","server-search":"false"},"children":[{"name":"depends-on","attrs":{"field":"countryGeoId"}}],"parent":{"name":"drop-down","attrs":{},"parent":{"name":"default-field","attrs":{"title":"State"},"parent":{"name":"field","attrs":{"name":"stateGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}}}}, $value, "geoName", false);
                if ($found) $label = String($found);
            }
            const $w = $withRemote({kind:"dropDown",value:$value,options:$value ? [{value:$value,label:$label}] : []}, $remote(sri.makeUrlByType("getGeoCountryStates", "transition", {"name":"dynamic-options","attrs":{"transition":"getGeoCountryStates","value-field":"geoId","label-field":"geoName","server-search":"false"},"children":[{"name":"depends-on","attrs":{"field":"countryGeoId"}}],"parent":{"name":"drop-down","attrs":{},"parent":{"name":"default-field","attrs":{"title":"State"},"parent":{"name":"field","attrs":{"name":"stateGeoId"},"parent":{"name":"form-single","attrs":{"name":"Find","transition":"search"},"parent":{"name":"widgets","attrs":{}}}}}}}, "false"), {"countryGeoId":"countryGeoId"}), "optionsUrl", "optionsParameters");
            $w.optionsParameters = Object.assign({}, $w.optionsParameters || {}, {"_valueField":"geoId","_labelField":"geoName"});
            return $w;
        })()};
            if ($required) $field.required = true;
            if ($max > 0) $field.maxlength = $max;
            if ($rules.length) $field.rules = $rules;
            
            
            return $field;
        })();
    $emit($node);
    if ($coEdit && !$node.w.disabled) $coEdit.push(["stateGeoId", "choice"]);
}
$closeChildren();
    // a form that names no record of its own shares the fields of the record its map is
    if ($shared) sri.coEditFields($shared, true, $coEdit);
} finally {
    sri.popContext();
}
