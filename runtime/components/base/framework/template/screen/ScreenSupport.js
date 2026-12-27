/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

// Helpers shared by the screen macro modules (ScreenText.js, ScreenCsv.js, ScreenXml.js, and the
// modes after them). This file is a function of the support object from TemplateSupport.js and
// returns the helper object S. A mode file is a function of (T, S) and returns
//   { macros, opaque, prelude }
// where macros has one function per element, opaque lists elements the walker does not descend into
// and prelude is the runtime code every generated unit starts with.
//
// A screen unit is one section's widgets (or fail-widgets). The generated code is a statement list
// that runs per request on the server runtime. It writes with sri.write and reads the request with
// sri, ec and bare names. Nothing here sees a request. Names the generated code declares start with $
// so they cannot hide a screen field.
(function (T) {
    "use strict";

    const { attr, has, jsString, child, childrenNamed, js, raw, stmt, noop } = T;

    // Every element a macro table must name, so an element that is missing is an error and an element
    // a mode does not render is a decision in that mode's file. The Java macros fall back to a no-op
    // for any element they do not define, so nothing is dropped by accident.
    const widgetElements = [
        "screen", "widgets", "fail-widgets", "subscreens-menu", "subscreens-active", "subscreens-panel",
        "section", "section-iterate", "section-include", "include-screen", "include-content", "render-mode", "text",
        "container", "container-box", "box-header", "box-toolbar", "box-body", "box-body-nopad",
        "container-row", "row-col", "container-panel", "panel-header", "panel-left", "panel-center",
        "panel-right", "panel-footer", "container-dialog", "dynamic-container", "dynamic-dialog", "button-menu",
        "tree", "tree-node", "tree-sub-node", "label", "link", "image", "parameter", "dialog",
        "render-dynamic-form", "dynamic-form", "form-for-user", "context", "dashboard", "number-card", "nav-card", "status-chip",
        "chatter", "record-files", "container-split", "split-side", "split-main", "html-view", "status-bar", "markdown-view",
        "code-view", "map-view", "report-panel", "report-dashboard", "report-embed"
    ];
    const formElements = [
        "form-single", "form-list", "row-actions", "field", "header-field", "first-row-field", "second-row-field",
        "last-row-field", "default-field", "conditional-field", "check", "date-find", "date-period", "time-range", "date-time",
        "display", "display-entity", "drop-down", "dynamic-options", "editable", "file", "hidden", "ignored",
        "lookup", "password", "radio", "range-find", "reset", "submit", "text-area", "text-find", "text-line", "scan-input",
        "entity-options", "list-options", "option", "depends-on", "field-layout", "field-group", "field-accordion",
        "field-row", "field-row-big", "field-col-row", "field-col", "field-ref", "fields-not-referenced",
        "form-list-column", "columns", "column", "auto-fields-entity", "auto-fields-service", "auto-fields-custom", "auto-widget-entity",
        "auto-widget-service", "exclude", "entity-find", "set", "hidden-parameters", "row-selection",
        "visible-when", "require-when", "editable-load", "action", "first-row", "second-row", "last-row", "entity-find-one", "view-board", "view-calendar", "view-tree",
        "view-lanes"
    ];
    const allElements = widgetElements.concat(formElements);

    // Elements whose subtree a macro reads for itself, so the walker does not generate code for it.
    const opaqueElements = [
        "section", "section-iterate", "section-include", "entity-find", "row-actions", "entity-options",
        "list-options", "dynamic-options", "option", "depends-on", "set", "hidden-parameters", "field-layout",
        "columns", "form-list-column", "row-selection", "auto-fields-entity", "auto-fields-service", "auto-fields-custom",
        "auto-widget-entity", "auto-widget-service", "visible-when", "require-when", "editable-load", "action", "tree",
        "dynamic-container", "dynamic-dialog", "button-menu", "include-content", "parameter"
    ];

    // The children of a button-menu that are no item of it: they stand for the widgets they write, each an item of its own.
    const menuSectionNames = ["section", "section-iterate", "section-include"];

    // The text of an html-view for the text and print modes, as an expression of (text, html): the text, else the HTML's
    // text (tags out, line breaks at blocks, the common entities read).
    const htmlViewTextFn = String.raw`((t, h) => { const v = t && t !== "null" ? String(t) : (h && h !== "null" ? String(h).replace(/<(style|script)[^>]*>[\s\S]*?<\/\1>/gi, " ").replace(/<br\s*\/?>/gi, "\n").replace(/<\/(p|div|li|tr|h[1-6]|blockquote)>/gi, "\n").replace(/<[^>]*>/g, "").replace(/&nbsp;/g, " ").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&") : ""); return v.replace(/[ \t]+\n/g, "\n").replace(/\n{3,}/g, "\n\n").trim(); })`;
    // The text of a markdown-view for the html, text and print modes: the markdown as it is.
    const markdownTextExpr = (node) => `((t) => (t && t !== "null" ? String(t).trim() : ""))(ec.resource.expandNoL10n(${jsString(attr(node, "text") || "")}))`;
    const htmlViewTextExpr = (node) => `${htmlViewTextFn}(ec.resource.expandNoL10n(${jsString(attr(node, "text") || "")}), ec.resource.expandNoL10n(${jsString(attr(node, "html") || "")}))`;

    // The description of the current status of a status-bar for the text and print modes, as an expression: its title in the
    // labels (labelsFn, the code of a function giving the status-bar's labels object, else one of statusLabelsCode(node), called
    // only when there is a status), else the StatusItem's description, else the id; empty without a status.
    const statusTextExpr = (node, labelsFn) => `((id, $lf) => { const v = String(id === null || id === undefined ? "" : id).trim(); if (!v || v === "null") return ""; ` +
        `const $lb = $lf ? $lf() : null; ` +
        `if ($lb && Object.prototype.hasOwnProperty.call($lb, v)) return String($lb[v]); ` +
        `const find = ec.entity.find("moqui.basic.StatusItem").condition("statusId", v).useCache(true); ` +
        `const item = (ec.artifactExecution.authzLocked() ? find : find.disableAuthz()).one(); ` +
        `return item && item.description ? String(item.description) : v; })(ec.resource.expandNoL10n(${jsString(attr(node, "status-id") || "")}), ${labelsFn || (attr(node, "labels") ? `() => (${statusLabelsCode(node)})` : "null")})`;

    // A map-view's attributes, checked, for every mode (plans/archive/Maps.md §3.2): `config`, what m-map takes (WGS84, longitude first:
    // center [lon, lat], extent [west, south, east, north], points [{id, lon, lat, label, precisionEnumId, precision, source}],
    // and only the keys given), the height, and for the text modes `places` ({label, coordinates, precision, source}, the
    // coordinates as "latitude, longitude"), `center` and `area` (texts of the view when there is no place) and, with
    // withAttribution, `attribution`: the profile's basemap layer's and its provider's, or the outline's (Natural Earth) when the
    // profile, layer or provider is missing or disabled. A point that is not WGS84 degrees is left out and logged; a zero is a
    // coordinate. The effective configuration service of the Maps screens replaces the attribution lookup.
    const mapViewFn = String(function (ec, a, withAttribution) {
        const blank = (v) => v === null || v === undefined || (typeof v === "string" && (v.trim() === "" || v.trim() === "null"));
        const text = (v) => (blank(v) ? "" : String(v).trim());
        const num = (v) => {
            if (blank(v)) return null;
            const n = typeof v === "number" ? v : Number(String(v).trim());
            return Number.isFinite(n) ? n : null;
        };
        const nums = (v, count) => {
            if (blank(v)) return null;
            const parts = String(v).split(",").map(num);
            return parts.length === count && parts.every((n) => n !== null) ? parts : null;
        };
        const lonOk = (lon) => lon !== null && lon >= -180 && lon <= 180;
        const latOk = (lat) => lat !== null && lat >= -90 && lat <= 90;
        const PRECISION = { GPP_USER_CONFIRMED: "User-confirmed point", GPP_ADDRESS_MATCH: "Address match",
            GPP_STREET_RANGE: "Street-range interpolation", GPP_POSTAL_AREA: "Postal-area representative point", GPP_PLACE_ESTIMATE: "Place estimate" };
        const coordinates = (lon, lat) => lat.toFixed(5) + ", " + lon.toFixed(5);
        const field = (p, ...names) => { for (const name of names) if (!blank(p[name])) return p[name]; return null; };
        const point = (p, index) => {
            if (!p || typeof p !== "object") return null;
            const lon = num(field(p, "lon", "longitude")), lat = num(field(p, "lat", "latitude"));
            if (!lonOk(lon) || !latOk(lat)) {
                ec.logger.warn("map-view: place #" + index + " is left out, its longitude and latitude are not WGS84 degrees");
                return null;
            }
            const given = text(field(p, "precisionEnumId", "precision"));
            const out = { id: text(p.id) || "p" + index, lon, lat };
            if (text(p.label)) out.label = text(p.label);
            if (PRECISION[given]) out.precisionEnumId = given;
            if (given) out.precision = PRECISION[given] ? ec.l10n.localize(PRECISION[given]) : given;
            const source = text(field(p, "sourceText", "source"));
            if (source) out.source = source;
            return out;
        };
        const listOf = (v) => (v === null || v === undefined || typeof v === "string" ? [] : Array.isArray(v) ? v :
            typeof v[Symbol.iterator] === "function" ? Array.from(v) : [v]);
        const given = [];
        if (!blank(a.longitude) || !blank(a.latitude)) given.push({ lon: a.longitude, lat: a.latitude, label: a.label, precision: a.precision, source: a.source });
        listOf(a.points).forEach((p) => given.push(p));
        const points = given.map(point).filter((p) => p);

        const config = {};
        if (text(a.profile)) config.profileId = text(a.profile);
        const layers = text(a.layers).split(",").map((id) => id.trim()).filter((id) => id);
        if (layers.length) config.layers = layers;
        const center = nums(a.center, 2);
        if (center && lonOk(center[0]) && latOk(center[1])) config.center = center;
        else if (center || !blank(a.center)) ec.logger.warn("map-view: center is not longitude,latitude in WGS84 degrees: " + text(a.center));
        const zoom = num(a.zoom);
        if (zoom !== null && zoom >= 0 && zoom <= 22) config.zoom = zoom;
        const extent = nums(a.extent, 4);
        if (extent && lonOk(extent[0]) && lonOk(extent[2]) && latOk(extent[1]) && latOk(extent[3]) && extent[1] <= extent[3]) config.extent = extent;
        else if (!blank(a.extent)) ec.logger.warn("map-view: extent is not west,south,east,north in WGS84 degrees: " + text(a.extent));
        const projection = text(a.projection).toUpperCase();
        if (projection === "EPSG:4326" || projection === "EPSG:3857") config.projection = projection;
        else if (projection) ec.logger.warn("map-view: projection " + projection + " is not EPSG:3857 or EPSG:4326; drawn in EPSG:3857");
        if (text(a.adapter)) {
            config.adapter = text(a.adapter);
            if (a.recordKey && typeof a.recordKey === "object") config.recordKey = a.recordKey;
            if (text(a.addressPurpose)) config.addressPurpose = text(a.addressPurpose);
        }
        config.points = points;
        const features = a.features && typeof a.features === "object" && a.features.type === "FeatureCollection" ? listOf(a.features.features) : null;
        if (features && features.length) config.features = { type: "FeatureCollection", features: features.slice(0, 1000) };
        if (text(a.pick) === "true") config.pick = true;
        if (config.pick && text(a.pickForm)) config.pickForm = text(a.pickForm);

        const out = { config, height: text(a.height) || null,
            places: points.map((p) => ({ label: p.label || "", coordinates: coordinates(p.lon, p.lat), precision: p.precision || "", source: p.source || "" })),
            center: !points.length && config.center ? coordinates(config.center[0], config.center[1]) : "",
            area: !points.length && config.extent ? coordinates(config.extent[0], config.extent[1]) + " – " + coordinates(config.extent[2], config.extent[3]) : "",
            attribution: "" };
        if (withAttribution) {
            const outline = "Natural Earth";
            const profileId = config.profileId || "";
            try {
                const one = (entity, key, value) => {
                    if (blank(value)) return null;
                    const find = ec.entity.find(entity).condition(key, value).useCache(true);
                    return (ec.artifactExecution.authzLocked() ? find : find.disableAuthz()).one();
                };
                const permitted = (row) => row && row.disabled !== "Y" && (!row.viewPermission || ec.user.hasPermission(row.viewPermission));
                const profile = one("moqui.maps.MapProfile", "mapProfileId", profileId || ec.user.getPreference("maps.profile") || "OUTLINE");
                const layer = permitted(profile) ? one("moqui.maps.MapLayer", "layerId", profile.basemapLayerId) : null;
                const provider = layer && layer.providerId ? one("moqui.maps.MapProvider", "providerId", layer.providerId) : null;
                // the profile the qvt map would draw: with outside requests off (maps@external-requests), one that asks another
                // host is drawn as the outline, so its provider is not named
                const outside = profile && (profile.externalAccess === "Y" || /^https?:/i.test(text(provider ? provider.endpointUrl : "")) ||
                    /^https?:/i.test(text(layer ? layer.sourceUrl : "")) || /^https?:/i.test(text(layer ? layer.styleLocation : "")));
                const offline = String(ec.factory.getConfValue("maps@external-requests")) === "false";
                const usable = permitted(layer) && (!layer.providerId || (provider && provider.disabled !== "Y")) && !(outside && offline);
                const parts = usable ? [provider ? provider.attribution : null, layer.attribution].map(text).join("\n").split("\n").map((part) => part.trim()).filter((part) => part) : [];
                out.attribution = parts.length ? parts.join("; ") : outline;
            } catch (error) {
                ec.logger.error("map-view: the attribution of map profile " + (profileId || "(the default)") + " was not read, the outline's is shown: " + error);
                out.attribution = outline;
            }
        }
        return out;
    });
    const mapViewExpr = (node, withAttribution) => `(${mapViewFn})(ec,{profile:${expandNoL10nExpr(attr(node, "profile") || "")},` +
        `layers:${expandNoL10nExpr(attr(node, "layers") || "")},center:${expandNoL10nExpr(attr(node, "center") || "")},` +
        `zoom:${expandNoL10nExpr(attr(node, "zoom") || "")},extent:${expandNoL10nExpr(attr(node, "extent") || "")},` +
        `projection:${expandNoL10nExpr(attr(node, "projection") || "")},adapter:${expandNoL10nExpr(attr(node, "adapter") || "")},` +
        `recordKey:${attr(node, "record-key") ? `(${attr(node, "record-key")})` : "null"},addressPurpose:${expandNoL10nExpr(attr(node, "address-purpose") || "")},` +
        `longitude:${expandNoL10nExpr(attr(node, "longitude") || "")},latitude:${expandNoL10nExpr(attr(node, "latitude") || "")},` +
        `label:${expandNoL10nExpr(attr(node, "label") || "")},precision:${expandNoL10nExpr(attr(node, "precision") || "")},` +
        `source:${expandNoL10nExpr(attr(node, "source") || "")},points:${attr(node, "points") ? `(${attr(node, "points")})` : "null"},` +
        `features:${attr(node, "features") ? `(${attr(node, "features")})` : "null"},` +
        `height:${expandNoL10nExpr(attr(node, "height") || "")},pick:${expandNoL10nExpr(attr(node, "pick") || "")},` +
        `pickForm:${expandNoL10nExpr(attr(node, "pick-form") || "")}},${withAttribution ? "true" : "false"})`;
    // A map-view as HTML for the html and print modes, as an expression of (the mapViewExpr value, an escape function, l10n, id,
    // class): a div of the places as a list (each its label, coordinates, precision and source in spans), the center or area
    // when there is no place, and the attribution.
    const mapViewHtmlFn = String(function (map, e, l10n, id, style) {
        const span = (cls, text) => (text ? ' <span class="' + cls + '">' + e(text) + "</span>" : "");
        let out = "<div" + (id ? ' id="' + e(id) + '"' : "") + ' class="map-view' + (style ? " " + e(style) : "") + '">';
        if (map.places.length) out += '<ul class="map-view-places">' + map.places.map((p) => "<li>" + (p.label ? '<strong class="map-view-label">' + e(p.label) + "</strong>" : "") +
            span("map-view-coordinates", p.coordinates) + span("map-view-precision", p.precision) + span("map-view-source", p.source) + "</li>").join("") + "</ul>";
        if (map.center) out += '<div class="map-view-center">' + e(l10n.localize("Center")) + ": " + e(map.center) + "</div>";
        if (map.area) out += '<div class="map-view-area">' + e(l10n.localize("Area")) + ": " + e(map.area) + "</div>";
        return out + '<div class="map-view-attribution">' + e(l10n.localize("Map data")) + ": " + e(map.attribution) + "</div></div>\n";
    });
    // The text lines of a map-view's places for the text modes, as an expression of the mapViewExpr value: "label: latitude,
    // longitude (precision; source)", the center or area when there is no place, then "Map data: attribution".
    const mapViewLinesFn = String(function (map, l10n) {
        const lines = map.places.map((p) => (p.label ? p.label + ": " : "") + p.coordinates +
            (p.precision || p.source ? " (" + [p.precision, p.source].filter((part) => part).join("; ") + ")" : ""));
        if (map.center) lines.push(l10n.localize("Center") + ": " + map.center);
        if (map.area) lines.push(l10n.localize("Area") + ": " + map.area);
        if (map.attribution) lines.push(l10n.localize("Map data") + ": " + map.attribution);
        return lines;
    });

    // A status-chip's {text, color, statusId} for every mode, from the expanded text, color and status-id (Big-Reviews1 5.1): with a
    // status id the text is the StatusItem's description (localized by the entity) when no text is given, and the color
    // org.moqui.ui.StatusServices.get#StatusColors (the item's statusColor, else the framework's guess from its words) when no color
    // is given. A color is a Quasar color name (grey-7, primary, positive, deep-orange-8); anything else is grey-7, so it cannot
    // break out of a class attribute. Null when there is no text, so the chip is left out.
    const statusChipFn = String(function (ec, text, color, statusId) {
        const blank = (v) => v === null || v === undefined || String(v).trim() === "" || String(v).trim() === "null";
        const id = blank(statusId) ? "" : String(statusId).trim();
        let shown = blank(text) ? "" : String(text).trim();
        let tone = blank(color) ? "" : String(color).trim();
        if (id && !shown) {
            const find = ec.entity.find("moqui.basic.StatusItem").condition("statusId", id).useCache(true);
            const item = (ec.artifactExecution.authzLocked() ? find : find.disableAuthz()).one();
            shown = item && !blank(item.description) ? String(item.description) : id;
        }
        if (id && !tone) {
            const out = ec.service.sync().name("org.moqui.ui.StatusServices.get#StatusColors").parameter("statusIdList", [id]).call();
            const colors = out && out.colors ? out.colors : {};
            tone = String((colors instanceof Map ? colors.get(id) : colors[id]) || "");
        }
        if (!/^[a-z]+(?:-[a-z]+)*(?:-\d{1,2})?$/.test(tone)) tone = "grey-7";
        return shown ? { text: shown, color: tone, statusId: id } : null;
    });
    // Whether a status-chip is the grey chip of a record's key (look="filled"), which has no color.
    const statusChipFilled = (node) => attr(node, "look") === "filled";
    // The expression of a status-chip's {text, color, statusId}, or null: the text expanded and localized as a label's (the
    // template, not the value of a ${}, so an id is never translated), the color and status id expanded without localization; a
    // filled chip's color is not read. statusChipCode adds the condition.
    const statusChipExpr = (node) => `(${statusChipFn})(ec, ${has(node, "text") ? expandExpr(attr(node, "text")) : "null"}, ` +
        `${statusChipFilled(node) ? '"grey-7"' : has(node, "color") ? expandNoL10nExpr(attr(node, "color")) : "null"}, ${has(node, "status-id") ? expandNoL10nExpr(attr(node, "status-id")) : "null"})`;
    // A status-chip's chip under its condition, or null: a condition that fails to evaluate is logged and leaves the chip out.
    const statusChipValue = (node) => {
        const condition = attr(node, "condition");
        return condition ? `(${heldCode(condition, `status-chip ${attr(node, "id") || ""}`.trim())} ? ${statusChipExpr(node)} : null)` : statusChipExpr(node);
    };
    // The code of a status-chip: body, statements that read $chip, run when the condition holds and the chip has a text.
    const statusChipCode = (node, body) => `{\n    const $chip = ${statusChipValue(node)};\n    if ($chip) {\n${indent(body, 8)}\n    }\n}\n`;
    // A status-chip in a field of a form-list, the field's cell (csv, text, xlsx); elsewhere the csv and xlsx modes write nothing.
    const statusChipInField = (node) => !!node.parent && ["default-field", "conditional-field", "header-field", "first-row-field",
        "second-row-field", "last-row-field"].includes(node.parent.name);

    const expandExpr = (text) => `ec.resource.expand(${jsString(text)})`;
    const expandNoL10nExpr = (text) => `ec.resource.expandNoL10n(${jsString(text)})`;
    // An attribute every renderer reads alike, whether it holds ${} or not (Big-Reviews1 4.5, Framework B1-1): the code of its
    // text, the literal (else dflt) or, with ${}, its expansion without localization when it renders.
    const attrText = (node, name, dflt = "") => {
        const text = attr(node, name) || dflt;
        return text.includes("${") ? `String(${expandNoL10nExpr(text)} ?? "")` : jsString(text);
    };
    // The code of a boolean attribute: with dflt false it holds only for "true", with dflt true unless "false"; a value with
    // ${} is expanded when it renders and compared then.
    const attrFlag = (node, name, dflt = false) => {
        const text = attr(node, name);
        if (!text) return String(dflt);
        if (!text.includes("${")) return String(dflt ? text !== "false" : text === "true");
        return `(String(${expandNoL10nExpr(text)} ?? "") ${dflt ? '!== "false"' : '=== "true"'})`;
    };

    // The form attributes whose default Big-Reviews1 4.3 changes, one rule each, as moqui_lib::form_defaults has them:
    // a function of whether the new answers are in force (its FORM_DEFAULTS_V2, which the generator passes as
    // options.formDefaultsV2), so a mode's runtime is given it as source (formDefaultsSource) and the macros call it here
    // (formDefaults). A rule takes the written text, expanded first where it may hold ${}, and the node literals of the
    // macros and the runtimes alike.
    const formDefaultsFn = function (v2) {
        const flag = (written, dflt) => (written == null || written === "" ? dflt : dflt ? String(written) !== "false" : String(written) === "true");
        const text = (node, name) => (node && node.attrs && node.attrs[name] != null ? String(node.attrs[name]) : "");
        // a number pattern (#,##0.00, 0.0%), not a date's: a # or 0 and no letter but an exponent's E
        const numberFormat = (format) => /[#0]/.test(format) && !/[A-DF-Za-z]/.test(format);
        // a display of a currency amount or with a number format; a number text-line in a list is left by practice
        const numberDisplay = (widget) => !!widget && widget.name === "display" && (text(widget, "currency-unit-field") !== "" || numberFormat(text(widget, "format")));
        return {
            v2,
            // form-list: no row form; unset is true for a list with no transition, and an explicit false still asks for one
            skipForm: (written, transition) => flag(written, v2 && !transition),
            // form-list: the find fields in a dialog, for a list with find widgets in its header fields
            headerDialog: (written) => flag(written, v2),
            // dynamic-options: the term goes to the server, and the length it starts at, always a number
            serverSearch: (written) => flag(written, v2),
            minLength: (written) => (/^\s*\d+\s*$/.test(String(written ?? "")) ? Number(written) : v2 ? 0 : 1),
            // drop-down: empty allowed, unset true in a find field (a header-field)
            allowEmpty: (written, find) => flag(written, v2 && !!find),
            // a form-list column's head and cells: unset is right for a number column
            align: (written, numbers) => (written ? String(written) : v2 && numbers ? "right" : ""),
            numberDisplay,
            numberField: (field) => ((field && field.children) || []).some((sub) => sub.name === "default-field" && (sub.children || []).some(numberDisplay))
        };
    };
    const formDefaultsV2 = () => !!(T.options && T.options.formDefaultsV2);
    const formDefaults = () => formDefaultsFn(formDefaultsV2());
    const formDefaultsSource = () => "(" + formDefaultsFn.toString() + ")(" + formDefaultsV2() + ")";
    // The alignment of a field's column, its head and its cells, by formDefaults().align: a form-list field's written
    // align, else right for a number column (with the new answers); a form-single's field as written.
    const columnAlign = (field) => {
        const list = !!field.parent && field.parent.name === "form-list";
        const defaults = formDefaults();
        return defaults.align(attr(field, "align"), list && defaults.numberField(field));
    };

    // Report attributes holding data are expressions, just like a form's list. The server computes and authorizes
    // frames before a widget renders; no renderer queries a dataset or executes transformations itself.
    // A report-embed: the saved dashboard or library panel definition-id, rendered for the viewer as report-dashboard props, or
    // null. Nothing renders without a signed-in viewer (an anonymous visitor of a public site sees nothing), and a definition
    // or query the viewer may not read logs a warning and renders nothing, so the rest of the screen is unaffected.
    const reportEmbedFn = String(function (ec, definitionId, panelId, from, thru, variables) {
        if (!definitionId || !ec.user.userId) return null;
        try {
            const rendered = ec.service.sync().name("org.moqui.report.ReportServices.render#Dashboard").throwOnError(true).parameters({definitionId,
                panelId: panelId || undefined, from: from || "now-7d", thru: thru || "now", variables: variables || {}, filters: []}).call().dashboard;
            const dashboard = rendered;
            const frames = {};
            for (const [id, panel] of Object.entries(dashboard.panels || {})) frames[id] = panel.frames || [];
            Object.assign(dashboard, {definitionId, embedded: true, absoluteTime: dashboard.range, requestedTime: {from: from || "now-7d", thru: thru || "now"},
                viewerId: ec.user.userId, screenUrl: "/apps/dashboards/Dashboard", panelId: panelId || null});
            return {dashboard, frames};
        } catch (error) {
            ec.logger.warn("report-embed " + definitionId + " is not shown: " + error);
            return null;
        }
    });
    const reportEmbedExpr = (node) => `(${reportEmbedFn})(ec,${expandNoL10nExpr(attr(node, "definition-id") || "")},${expandNoL10nExpr(attr(node, "panel-id") || "")},` +
        `${expandNoL10nExpr(attr(node, "from") || "")},${expandNoL10nExpr(attr(node, "thru") || "")},(${attr(node, "variables") || "{}"}))`;
    const reportPropsExpr = (node) => node.name === "report-embed" ? reportEmbedExpr(node) : node.name === "report-dashboard" ?
        `{dashboard:(${attr(node, "dashboard") || "{}"}),frames:(${attr(node, "frames") || "{}"})}` :
        `{frame:(${attr(node, "frame") || "{fields:[]}"}),panel:(${attr(node, "panel") || "{}"}),title:${expandExpr(attr(node, "title") || "")}}`;
    const reportDataFn = String(function (props, mode, l10n) {
        if (!props) return "";
        const escape = (value) => String(value == null ? "" : value).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
        const cell = (value) => value == null ? "—" : typeof value === "object" && typeof value.toNumber !== "function" ? JSON.stringify(value) : String(value);
        const csv = (value, field) => {
            let text = value == null ? "" : cell(value);
            const numeric = field && field.type === "number" && /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i.test(text);
            if (typeof value === "string" && !numeric && /^[\t\r\0]|^\s*[=+\-@]/.test(text)) text = "'" + text;
            return '"' + text.replace(/"/g, '""') + '"';
        };
        // Only typed presentation values are formatted. Data exports below keep the original frame cells.
        const configured = (field, definition) => {
            const settings = definition && definition.fieldConfig || {};
            let result = Object.assign({}, settings.defaults || {}, field);
            for (const override of settings.overrides || []) {
                const match = override.match || {};
                let matches = match.name ? field.name === match.name : match.type ? field.type === match.type : false;
                if (match.regex && String(match.regex).length <= 256) {
                    try { matches = StringUtilities.regexTest(String(match.regex), field.name, false); } catch (_) { matches = false; }
                }
                if (matches) result = Object.assign(result, override.config || {});
            }
            return Object.assign(result, result.config || {});
        };
        const shown = (value, config, row) => {
            if (value == null) return config.noValue || "—";
            const raw = cell(value);
            const numeric = typeof value !== "boolean" && raw.trim() !== "" && Number.isFinite(Number(raw));
            for (const mapping of config.mappings || []) {
                if ((mapping.value !== undefined && String(mapping.value) === raw) ||
                        (numeric && mapping.from !== undefined && Number(raw) >= mapping.from && Number(raw) <= mapping.to)) return mapping.text;
            }
            try {
                if (config.type === "time" || config.kind === "time") {
                    // Passing a Date retains the instant across the script bridge; l10n uses the viewer's zone.
                    const date = new Date(/^[+-]?\d+$/.test(raw) ? Number(raw) : value);
                    return Number.isNaN(date.getTime()) ? raw : l10n.format(date, "yyyy-MM-dd HH:mm:ss.SSS z");
                }
                if (!numeric || !["number", "integer"].includes(config.type || config.kind)) return raw;
                const unit = Array.isArray(config.units) && config.units[row] || config.unit || "";
                let number = Number(raw), suffix = "";
                if (unit === "duration" || unit === "ns") { number /= 1e6; suffix = " ms"; }
                else if (unit === "ms" || unit === "s") suffix = " " + unit;
                else if (unit === "percent" || unit === "%") suffix = "%";
                else if (unit === "bytes") {
                    const units = [" B", " KiB", " MiB", " GiB", " TiB"];
                    let at = 0;
                    while (Math.abs(number) >= 1024 && at < units.length - 1) { number /= 1024; at++; }
                    suffix = units[at];
                }
                const supplied = Number(config.decimals);
                const decimals = config.decimals == null || !Number.isFinite(supplied)
                    ? (Number.isInteger(number) ? 0 : 2) : Math.min(12, Math.max(0, Math.trunc(supplied)));
                if (/^(currency:)?[A-Z]{3}$/.test(unit)) {
                    return l10n.formatCurrency(value, unit.replace(/^currency:/, ""), config.decimals == null ? 2 : decimals);
                }
                return l10n.format(number, "#,##0" + (decimals ? "." + "0".repeat(decimals) : "")) + suffix;
            } catch (_) { return raw; }
        };
        const panel = (frame, definition, title) => {
            const fields = frame && frame.fields || [];
            const length = fields.reduce((n, field) => Math.max(n, (field.values || []).length), 0);
            const rows = Array.from({length}, (_, at) => fields.map(field => (field.values || [])[at] ?? null));
            title = title || definition && definition.title || "Report";
            if (mode === "csv") return [fields.map(field => csv(field.name)).join(","), ...rows.map(row => row.map((value, at) => csv(value, fields[at])).join(","))].join("\r\n") + "\r\n";
            if (mode === "xml") return "<report title=\"" + escape(title) + "\">" + rows.map(row => "<row>" + row.map((value, at) => "<field name=\"" + escape(fields[at].name) + "\">" + escape(cell(value)) + "</field>").join("") + "</row>").join("") + "</report>";
            if (mode === "text") return title + "\n" + (length ? [fields.map(field => field.name), ...rows.map(row => row.map(cell))].map(row => row.join("\t")).join("\n") : "No data in this time range") + "\n";
            const displayFields = fields.map(field => configured(field, definition));
            return "<section class=\"report-panel\"><h3>" + escape(title) + "</h3>" + (length ? "<table><thead><tr>" + fields.map(field => "<th>" + escape(field.name) + "</th>").join("") + "</tr></thead><tbody>" + rows.map((row, index) => "<tr>" + row.map((value, at) => "<td>" + escape(shown(value, displayFields[at], index)) + "</td>").join("") + "</tr>").join("") + "</tbody></table>" : "<p>No data in this time range</p>") + "</section>";
        };
        if (!props.dashboard) return panel(props.frame, props.panel, props.title);
        const panels = props.dashboard.panels || {};
        const entries = Array.isArray(panels) ? panels.map((value, at) => [value.id || String(at), value]) : Object.entries(panels);
        return entries.map(([id, definition]) => panel((props.frames[id] || [])[0], definition)).join(mode === "csv" ? "\r\n" : "\n");
    });
    const reportRenderExpr = (node, mode) => `(${reportDataFn})(${reportPropsExpr(node)},${jsString(mode)},ec.l10n)`;

    // The literals of the unit being generated, while the host has asked for them (beginLits). Each distinct literal is
    // made once, when the unit is compiled, as $lits[i]: the host converts it once (sri.holdNodeLit) and it is frozen,
    // where an inline literal was made and converted again on every call and every form-list row.
    let lits = null;
    const hoist = (text) => {
        if (!lits) return text;
        let index = lits.index.get(text);
        if (index === undefined) {
            index = lits.list.length;
            lits.list.push(text);
            lits.index.set(text, index);
        }
        return `$lits[${index}]`;
    };
    const beginLits = () => { lits = { list: [], index: new Map() }; };
    const endLits = () => { const list = lits ? lits.list : []; lits = null; return list; };

    // The element as a JavaScript object literal: its name and attributes, text, children when asked and the chain of
    // parents with attributes only. The host reads these to find the field of a widget, a link's parameters
    // or the options under a drop-down.
    const nodeLit = (node, withChildren, withParent) => hoist(nodeLitText(node, withChildren, withParent));
    const nodeLitText = (node, withChildren, withParent) => {
        const parts = [`"name":${jsString(node.name)}`, `"attrs":${JSON.stringify(node.attrs || {})}`];
        if (node.text) parts.push(`"text":${jsString(node.text)}`);
        if (withChildren && node.children.length) parts.push(`"children":[${node.children.map((kid) => nodeLitText(kid, true, false)).join(",")}]`);
        if (node.parent && withParent !== false) parts.push(`"parent":${parentLit(node.parent)}`);
        return `{${parts.join(",")}}`;
    };
    const parentLit = (node) => {
        const parts = [`"name":${jsString(node.name)}`, `"attrs":${JSON.stringify(node.attrs || {})}`];
        if (node.parent) parts.push(`"parent":${parentLit(node.parent)}`);
        return `{${parts.join(",")}}`;
    };

    // A literal with no parent chain, for an element the host reads as a unit such as a section-include or set.
    const bareLit = (node) => {
        const parts = [`"name":${jsString(node.name)}`, `"attrs":${JSON.stringify(node.attrs || {})}`];
        if (node.text) parts.push(`"text":${jsString(node.text)}`);
        return hoist(`{${parts.join(",")}}`);
    };

    const write = (expression) => `sri.write(${expression});\n`;

    // The code of a widget with a condition attribute (a container-box), run only when the condition holds. The host
    // evaluates it as a section's condition (sri.checkCondition): in the same context, and one that fails is logged and its
    // error written where the widget would have been. A JSON render (tui) gets the error text back to emit as a node.
    const conditionGuard = (node, code) => {
        if (!attr(node, "condition") || !code) return code;
        return `if (sri.checkCondition(${bareLit(node)}) === true) {\n${code}}\n`;
    };

    const indent = (text, spaces) => {
        const pad = " ".repeat(spaces == null ? 4 : spaces);
        return text.split("\n").map((line) => line === "" ? line : pad + line).join("\n");
    };

    // The widgets of a field sub-node (default-field and so on): the child elements' code.
    const widgetsSource = (sub) => sub.children.map((kid) => kid.source || "").join("");

    // Code that runs the set elements of a field sub-node before its widgets.
    const setCode = (sub) => childrenNamed(sub, "set").map((setNode) => `sri.setInContext(${bareLit(setNode)});\n`).join("");

    // Whether a field sub-node renders nothing in the text modes: it holds an ignored, hidden or
    // submit widget, or its field has hide="true".
    // A hidden widget beside a visible one (a link and the hidden value its row form posts) leaves the sub-node shown.
    const hasShownWidget = (sub) => sub.children.some((kid) => kid.name && !["hidden", "ignored", "submit", "set"].includes(kid.name));
    const widgetless = (sub) => ["ignored", "submit"].some((name) => child(sub, name)) ||
        (child(sub, "hidden") && !hasShownWidget(sub)) || (sub.parent && attr(sub.parent, "hide") === "true");

    // The code of a field: a conditional-field whose condition holds, else the default-field.
    // emit(sub) returns the code for one sub-node.
    const fieldChain = (field, emit) => {
        const conds = childrenNamed(field, "conditional-field");
        const dflt = child(field, "default-field");
        const dfltCode = dflt ? emit(dflt) : "";
        if (!conds.length) return dfltCode;
        let code = "";
        conds.forEach((sub, index) => {
            const head = index === 0 ? "if" : "} else if";
            code += js`
                ${head} (${raw(attr(sub, "condition") || "false")}) {
                    ${emit(sub)}
            `;
        });
        if (dfltCode) {
            code += js`
                } else {
                    ${dfltCode}
            `;
        }
        return code + "}\n";
    };

    // Code for a list field that its hide attribute may remove: the condition is checked when the code runs.
    const hideGuard = (field, code) => {
        const hide = attr(field, "hide");
        if (!hide || !code) return code;
        return js`
            if (!(${raw(hide)})) {
                ${code}
            }
        `;
    };

    // The title of a field sub-node: its title attribute, else the field name split into capitalized words.
    // Static text, localized when the code runs.
    const titleText = (sub) => {
        if (attr(sub, "title")) return attr(sub, "title");
        const name = sub.parent ? attr(sub.parent, "name") : "";
        return name.split(/(?=[A-Z])/).map((word) => (word.charAt(0).toUpperCase() + word.slice(1)).replace("Id", "ID")).join(" ");
    };

    // a title with ${} (a list header like "0 - ${periodDays} days") is expanded, as ScreenHtml does; expand localizes the
    // text before it expands it
    const localizedTitle = (sub) => {
        const text = titleText(sub);
        return text.includes("${") ? expandExpr(text) : `ec.l10n.localize(${jsString(text)})`;
    };

    // A literal for a field and its form, for sri.getFieldValueString and the other field methods.
    const fieldLit = (widget) => nodeLit(widget.parent.parent, false);

    // The statements that render a text element: a file or inline text, with boundary comments when the
    // screen facade asks for them. Inline text with template true is a trusted fancy template, compiled once
    // and cached by its text. A text file is rendered by the renderer registered for its extension. A template
    // writes as it renders (renderText, writeInlineText), so a screen it renders keeps its place in its text and
    // the page streams; one to encode is rendered for its value and encoded.
    // A screen that stands at a preview's proposed text (sri.isOverlaid(): a dev-aide change set, a screen-xml canvas)
    // writes a placeholder for its render-mode text, a qvt or a template: model-written client code would run in the
    // application's origin (plans/archive/Security-Review-Medium.md SEC-AI-82)
    const PREVIEW_PLACEHOLDER = '<div class="m-preview-placeholder text-caption">(text, scripts and templates are not shown in a preview)</div>';
    // encoder is the function that encodes a text with encode="true" for the mode.
    const renderTextCode = (node, encoder = "sri.encodeHtml") => {
        const code = renderTextCodeOf(node, encoder);
        return code ? js`
            if (sri.isOverlaid()) sri.write(${jsString(PREVIEW_PLACEHOLDER)});
            else {
                ${code}
            }
        ` : "";
    };
    const renderTextCodeOf = (node, encoder) => {
        const template = attr(node, "template");
        const label = template || "true";
        const encode = attr(node, "encode") === "true";
        const boundary = attr(node, "no-boundary-comment") !== "true";
        let code = "";
        if (attr(node, "location")) {
            const call = `sri.${encode ? "renderTextValue" : "renderText"}($location, ${jsString(template)})`;
            const comment = (word) => `if (sri.doBoundaryComments()) sri.write(${jsString(`<!-- ${word} render-mode.text[@location=`)} + $location + ${jsString(`][@template=${label}] -->`)});`;
            const begin = boundary ? comment("BEGIN") : "";
            const end = boundary ? comment("END  ") : "";
            code += js`
                {
                    const $location = ${expandNoL10nExpr(attr(node, "location"))};
                    ${begin}
                    sri.write(${encode ? `${encoder}(${call})` : call});
                    ${end}
                }
            `;
        }
        const inline = node.text || "";
        if (inline.trim() !== "") {
            const marker = `render-mode.text[inline][@template=${label}]`;
            const isTemplate = !template || template === "true";
            const value = encode && !isTemplate ? `${encoder}(${jsString(inline)})` : jsString(inline);
            const written = isTemplate ? `sri.writeInlineText(${jsString(inline)});` : `sri.write(${value});`;
            const begin = boundary ? `if (sri.doBoundaryComments()) sri.write(${jsString(`<!-- BEGIN ${marker} -->`)});` : "";
            const end = boundary ? `if (sri.doBoundaryComments()) sri.write(${jsString(`<!-- END   ${marker} -->`)});` : "";
            code += js`
                ${begin}
                ${written}
                ${end}
            `;
        }
        return code;
    };

    // The expression of a text element's whole text, as renderTextCode writes it, for a mode that writes it as one value (a
    // csv cell, which guards and quotes it); empty in a preview, where renderTextCode writes a placeholder.
    const renderTextValueExpr = (node) => {
        const template = attr(node, "template");
        const parts = [];
        if (attr(node, "location")) parts.push(`sri.renderTextValue(${expandNoL10nExpr(attr(node, "location"))}, ${jsString(template)})`);
        const inline = node.text || "";
        if (inline.trim() !== "") parts.push(!template || template === "true" ? `sri.renderInlineText(${jsString(inline)})` : jsString(inline));
        return parts.length ? `(sri.isOverlaid() ? "" : String(${parts.join(") + String(")}))` : '""';
    };

    // Self-contained so the static renderer can embed the same chooser in its isolated runtime.
    const renderModeHelpers = function () {
        const renderModeTypeMatches = (type, mode) => {
            const canonical = (name) => name === "xsl-fo" ? "html-print" : name;
            return String(type || "").split(",").map((name) => canonical(name.trim())).includes(canonical(mode));
        };
        // A print-only screen: its widgets are render-mode elements alone, as SimpleScreens' Facility/PrintBoxTypes. A screen
        // with other widgets keeps its html-print blocks (a print header, a page style) out of its html render.
        const printOnlyScreen = (node) => {
            const widgets = node.parent;
            return !!widgets && widgets.name === "widgets" && !!widgets.parent && widgets.parent.name === "screen"
                && (widgets.children || []).every((child) => child.name === "render-mode");
        };
        // An html-print text html can show: inline, or from a location that is an HTML template (not a FO one such as a
        // configured .xsl-fo.ftl, nor an expression whose file is not known here). xsl-fo texts are FO and never qualify.
        const HTML_LOCATION = /\.html?(\.|#|$)/i;
        const htmlPrintText = (text) => {
            const attrs = text.attrs || {};
            if (!String(attrs.type || "").split(",").some((name) => name.trim() === "html-print")) return false;
            const location = String(attrs.location || "");
            return !location || (!location.includes("${") && HTML_LOCATION.test(location));
        };
        // Last explicit match wins over the last fallback, regardless of their document order. An html render of a
        // print-only screen with neither takes the last html-print HTML text, so the screen opened in a browser shows its
        // content rather than a blank page (Java renders nothing there). Other modes do not: in qvt the print page's
        // styles would reach the whole app, and the browser apps open a print screen through /fop or renderMode=html-print.
        const chooseRenderModeText = (node, mode) => {
            let fallback = null;
            let matching = null;
            let print = null;
            (node.children || []).filter((text) => text.name === "text").forEach((text) => {
                const type = (text.attrs || {}).type;
                if (!type || type === "any") fallback = text;
                else if (renderModeTypeMatches(type, mode)) matching = text;
                else if (mode === "html" && htmlPrintText(text)) print = text;
            });
            return matching || fallback || (print && printOnlyScreen(node) ? print : null);
        };
        // Where the ${...} expression that starts at `from` ends: the index of its closing } outside brackets, strings, template literals,
        // comments and regular expressions, or -1. A / starts a regular expression where an operand may come (at the start, after a
        // punctuator other than ) and ], or after a keyword such as return; a word after . or ?. is a property name) and divides everywhere
        // else, as after a postfix ++ or --. As the host's scan_expression.
        const OPERAND_KEYWORDS = new Set(["return", "typeof", "instanceof", "in", "of", "new", "delete", "void", "throw", "case", "do", "else", "yield", "await"]);
        // The patterns are made once: a regular expression literal in a function is a new object at each evaluation, and
        // these are tested at each character.
        const WORD = /[A-Za-z0-9_$\u0080-\uffff]/, SPACE = /\s/, FLAG = /[A-Za-z]/;
        const regexEnd = (text, start) => {
            let j = start + 1;
            let inClass = false;
            for (; j < text.length; j++) {
                const ch = text.charAt(j);
                if (ch === "\n" || ch === "\r") return -1;
                if (ch === "\\") j++;
                else if (ch === "[") inClass = true;
                else if (ch === "]") inClass = false;
                else if (ch === "/" && !inClass) break;
            }
            if (j >= text.length) return -1;
            j++;
            while (j < text.length && FLAG.test(text.charAt(j))) j++;
            return j;
        };
        const exprEnd = (text, from) => {
            let depth = 0;
            let operandNext = true;
            let propertyNext = false;
            let regex = -1;
            let j = from;
            while (j < text.length) {
                const ch = text.charAt(j);
                const next = text.charAt(j + 1);
                const property = propertyNext;
                const space = SPACE.test(ch);
                if (!space) propertyNext = ch === ".";
                if (ch === "'" || ch === '"') {
                    for (j++; j < text.length && text.charAt(j) !== ch; j++) if (text.charAt(j) === "\\") j++;
                    operandNext = false;
                } else if (ch === "`") {
                    for (j++; j < text.length && text.charAt(j) !== "`"; j++) {
                        if (text.charAt(j) === "\\") j++;
                        else if (text.charAt(j) === "$" && text.charAt(j + 1) === "{") {
                            j = exprEnd(text, j + 2);
                            if (j < 0) return -1;
                        }
                    }
                    operandNext = false;
                } else if (ch === "/" && next === "/") {
                    const nl = text.indexOf("\n", j);
                    j = nl < 0 ? text.length : nl;
                    continue;
                } else if (ch === "/" && next === "*") {
                    const close = text.indexOf("*/", j + 2);
                    if (close < 0) return -1;
                    j = close + 2;
                    continue;
                } else if (ch === "/" && operandNext && (regex = regexEnd(text, j)) >= 0) {
                    j = regex;
                    operandNext = false;
                    continue;
                } else if (WORD.test(ch)) {
                    const start = j;
                    while (j < text.length && WORD.test(text.charAt(j))) j++;
                    operandNext = !property && OPERAND_KEYWORDS.has(text.slice(start, j));
                    continue;
                } else if (space) {
                    // whitespace leaves what may come next as it was
                } else if ((ch === "+" || ch === "-") && next === ch) {
                    // a postfix ++ or -- leaves an operand, a prefix one an operator: what may come next is as it was
                    j += 2;
                    continue;
                } else if (ch === "(" || ch === "[" || ch === "{") {
                    depth++;
                    operandNext = true;
                } else if (ch === ")" || ch === "]") {
                    depth = Math.max(0, depth - 1);
                    operandNext = false;
                } else if (ch === "}") {
                    if (depth === 0) return j;
                    depth--;
                    operandNext = true;
                } else operandNext = true;
                j++;
            }
            return -1;
        };

        return { renderModeTypeMatches, chooseRenderModeText, exprEnd };
    };
    const { renderModeTypeMatches, chooseRenderModeText, exprEnd } = renderModeHelpers();

    // The macros every mode shares: include-screen, render-mode, text and the subscreen and section calls.
    // fieldValue, for a mode that writes a field's value as text (csv, text), gives the statements that write the value of
    // the field a render-mode is a widget of: a render-mode in a field with no text for the mode writes that, so an
    // html-only status chip exports its value rather than an empty cell. cellText, for a mode whose cell is one value
    // (csv), gives the statements that write the chosen text of a render-mode in a field as that value.
    const anyMacros = (mode, fieldValue, cellText) => {
        // A text type list names the mode; xsl-fo is the older name of html-print.
        const typeMatches = (type) => renderModeTypeMatches(type, mode);
        // A qvt page is a Vue template: its encoder writes an opening brace as a character reference too (ScreenQvt.js, t).
        const textCode = (node) => renderTextCode(node, mode === "qvt" ? "$v.t" : undefined);
        return {
            "include-screen": stmt((node) =>
                `sri.renderIncludeScreen(${jsString(attr(node, "location"))}, ${jsString(attr(node, "share-scope"))});`),
            "render-mode": stmt((node) => {
                const chosen = chooseRenderModeText(node, mode);
                const inField = !!node.parent && ["default-field", "conditional-field"].includes(node.parent.name);
                if (chosen) return cellText && inField ? cellText(chosen) : textCode(chosen);
                return fieldValue && inField ? fieldValue(node) : "";
            }),
            "text": stmt((node) => {
                const type = attr(node, "type");
                return !type || typeMatches(type) ? textCode(node) : "";
            }),
            // A dynamic form is assembled when it renders: the call runs it, and its code is made then with the
            // dynamic-form element around the assembled form.
            "render-dynamic-form": stmt((node) => `sri.renderDynamicForm(${jsString(attr(node, "name"))});`),
            // A form with custom fields, or a form-list whose columns the user may choose: for a user who has either the
            // render assembles it with them, and the code inside is the form as defined.
            "form-for-user": stmt((node, children) =>
                `if (!sri.renderFormForUser(${jsString(attr(node, "name"))})) {\n${children}}\n`),
            "subscreens-menu": noop,
            "subscreens-active": stmt(() => "sri.renderSubscreen();"),
            "subscreens-panel": stmt(() => "sri.renderSubscreen();"),
            "section": stmt((node) => `sri.renderSection(${jsString(attr(node, "name"))});`),
            "section-iterate": stmt((node) => `sri.renderSection(${jsString(attr(node, "name"))});`),
            // An element no macro names, Java's @element: the walker logs it and renders this instead of failing, and the
            // element's children are not rendered. html and qvt show Java's placeholder, xml writes it as a comment, and the
            // other modes write nothing.
            "@element": stmt((node) => unknownElementCode(mode, node.name)),
        };
    };

    // The placeholder of an element no macro names, as the Java macros' @element writes it.
    const unknownElementCode = (mode, name) => {
        const text = "Doing nothing for element " + name + ", not yet implemented.";
        if (mode === "html" || mode === "qvt") return `sri.write(${jsString("<p>=== " + text + " ===</p>")});`;
        if (mode === "xml") return `sri.write(${jsString("<!-- " + text + " -->")});`;
        return "";
    };

    // The text of a display widget: the expanded text, or the field value, with currency when asked.
    // Shared by the text, csv and xml modes, which differ in how they present the result. The result is
    // the code of an expression.
    const displayValueExpr = (widget) => {
        const field = nodeLit(widget.parent.parent, false);
        const textMap = attr(widget, "text-map");
        const currency = attr(widget, "currency-unit-field");
        const hide = attr(widget, "currency-hide-symbol") === "true";
        const format = hide ? "formatCurrencyNoSymbol" : "formatCurrency";
        let base;
        if (attr(widget, "text")) {
            base = textMap ? `ec.resource.expand(${jsString(attr(widget, "text"))}, "", ${raw(textMap)})` : expandExpr(attr(widget, "text"));
        } else if (currency) {
            return `ec.l10n.${format}(sri.getFieldValue(${field}, ""), ${raw(currency)})`;
        } else {
            return `sri.getFieldValueString(${nodeLit(widget, false)})`;
        }
        if (currency) return `ec.l10n.${format}(${base}, ${raw(currency)})`;
        return base;
    };

    // Code for the text a link shows: an entity value, or the text with its text-map. A link whose
    // condition fails, or that is not an anchor in a field, shows nothing.
    const linkTextExpr = (node) => {
        if (attr(node, "entity-name")) return `sri.getFieldEntityValue(${nodeLit(node, false)})`;
        const textMap = attr(node, "text-map");
        if (textMap) return `ec.resource.expand(${jsString(attr(node, "text"))}, "", ${raw(textMap)})`;
        return expandExpr(attr(node, "text"));
    };

    // Code for the text a label shows: its text expanded with the text-map, when it has one, over the context.
    const labelTextExpr = (node) => {
        const textMap = attr(node, "text-map");
        if (textMap) return `ec.resource.expand(${jsString(attr(node, "text") || "")}, "", ${raw(textMap)})`;
        return expandExpr(attr(node, "text") || "");
    };

    // The default pattern of a date-time widget by type.
    const dateTimeFormat = (widget) => {
        if (attr(widget, "format")) return attr(widget, "format");
        if (attr(widget, "type") === "time") return "HH:mm";
        if (attr(widget, "type") === "date") return "yyyy-MM-dd";
        return "yyyy-MM-dd HH:mm";
    };

    // Whether a list field never renders: its default-field and each conditional-field hold only hidden or ignored widgets.
    const listFieldHiddenWidget = (field) => {
        const dflt = child(field, "default-field");
        // as widgetless: an ignored sub-node never renders, a hidden one only when no other widget is beside it
        const shown = (sub) => !child(sub, "ignored") && (!child(sub, "hidden") || hasShownWidget(sub));
        if (dflt && shown(dflt)) return false;
        return !childrenNamed(field, "conditional-field").some(shown);
    };

    // Whether a form-list's rows may be written once a row (a mode's bufferRows): each field's row parts hold only widgets
    // whose macros write through the mode's own writer and render nothing through the server (no section, include, dialog
    // or template), so nothing reaches the output in between.
    const BUFFERED_WIDGETS = new Set(["display", "display-entity", "link", "hidden", "ignored", "label", "image", "status-chip", "set"]);
    // Whether a list cell's field part needs a context of its own: Java pushes one for each cell so the part's set elements
    // stay in it, and a part with no set whose widgets put nothing in the context (as BUFFERED_WIDGETS's do) needs none.
    const cellNeedsContext = (sub) => (sub.children || []).some((widget) => widget.name === "set" || !BUFFERED_WIDGETS.has(widget.name));
    const bufferedListRows = (fields) => fields.every((field) => (field.children || [])
        .filter((sub) => sub.name === "default-field" || sub.name === "conditional-field")
        .every((sub) => (sub.children || []).every((widget) => BUFFERED_WIDGETS.has(widget.name))));

    // The columns of a form-list as arrays of field nodes: the columns element of the type (a _uiType such as mobile) when
    // one is asked and the form has it, else the untyped columns element, else the form-list-column elements, else one
    // column for each field that is not hidden.
    const formListColumns = (form, type) => {
        const fields = {};
        childrenNamed(form, "field").forEach((field) => { fields[attr(field, "name")] = field; });
        let columnNodes = null;
        const columns = (type ? childrenNamed(form, "columns").find((node) => attr(node, "type") === type) : null) ||
            childrenNamed(form, "columns").find((node) => !attr(node, "type"));
        if (columns) columnNodes = childrenNamed(columns, "column");
        if (!columnNodes) columnNodes = childrenNamed(form, "form-list-column");
        if (columnNodes.length) {
            const out = [];
            columnNodes.forEach((column) => {
                const list = [];
                childrenNamed(column, "field-ref").forEach((ref) => {
                    const field = fields[attr(ref, "name")];
                    if (!field) throw new Error(`field ${attr(ref, "name")} in form-list-column is not a field of form ${attr(form, "name")}`);
                    if (!listFieldHiddenWidget(field)) list.push(field);
                });
                if (list.length) out.push(list);
            });
            return out;
        }
        return childrenNamed(form, "field").filter((field) => !listFieldHiddenWidget(field)).map((field) => [field]);
    };

    // Whether a field's row widgets (default-field, conditional-field; or the sub-node named) take input: a form-list's focus-field
    // goes to the first row that draws it so (plans/archive/MR-Upgrade-Framework.md, Round 2).
    const INPUT_WIDGETS = ["text-line", "lookup", "scan-input", "text-area", "drop-down", "check", "radio", "date-time", "date-find", "date-period",
        "time-range", "range-find", "text-find", "password", "file"];
    const takesInput = (field, tag) => (tag ? [child(field, tag)] : [child(field, "default-field")].concat(childrenNamed(field, "conditional-field")))
        .some((sub) => !!sub && sub.children.some((widget) => INPUT_WIDGETS.includes(widget.name)));

    // The form of a row-selection action, also one that is made for its user or for the render: its element is then the call
    // that does so.
    const actionForm = (action) => ["form-single", "form-for-user", "render-dynamic-form"].map((name) => child(action, name)).find((form) => form);
    // The sub-node that gives a list field its header: header-field, else default-field, else the first conditional-field.
    const headerSub = (field) => child(field, "header-field") || child(field, "default-field") || childrenNamed(field, "conditional-field")[0];

    // Whether a list field's header-field is one the user fills in to find (a text-find, a drop-down, a date range...): not a
    // hidden, ignored or submit one, and with a widget other than a label, link, image or display. A Find Options dialog
    // with such a field and no header-field submit gets a Find submit of its own (plans/Parity-Diffs.md).
    const NOT_FIND_WIDGETS = new Set(["set", "hidden", "ignored", "submit", "reset", "label", "link", "image", "display", "display-entity"]);
    const headerFindField = (field) => {
        const sub = child(field, "header-field");
        return !!sub && !child(sub, "hidden") && !child(sub, "ignored") && !child(sub, "submit") &&
            sub.children.some((widget) => !NOT_FIND_WIDGETS.has(widget.name));
    };

    // The code of a condition that turns a part of a form-list off for a render (row-selection condition, a view's move-condition):
    // true when it holds. A condition that fails to evaluate is logged naming the part and does not hold, so the part is left out.
    const heldCode = (expr, what) => `(() => {\ntry {\nreturn !!(${raw(expr)});\n} catch ($err) {\nec.logger.error(${jsString(`Leaving the ${what} out, its condition failed: `)} + $err);\nreturn false;\n}\n})()`;

    // The code of a board's column-labels (view-board): an object from a column's value to its title, each an own property (so
    // a value such as constructor is looked up with hasOwnProperty). The text is a comma list of value:title pairs (a value up to
    // its first colon, each title localized; ${} in it expanded, as column-order's list is), or one ${} expression of a map, a
    // Map, a list of value:title texts or [value, title] pairs, or a value:title text, evaluated as column-order's is
    // (ec.resource.expression, its text a string, not code of the unit). A value whose title is empty is left out, so its
    // column keeps its description; an expression that fails is logged as an error naming the screen and the board and gives
    // no titles. attrName and parts name the attribute and what keeps its descriptions in that message (a status-bar's labels,
    // its stages).
    const columnLabelsCode = (text, what, attrName = "column-labels", parts = "columns") => {
        const whole = /^\s*\$\{([\s\S]*)\}\s*$/.exec(text || "");
        const failed = (call) => `(() => {
try {
return ${call};
} catch ($err) {
const $where = (() => { try { const $s = sri.getActiveScreenDef(); return String(($s && $s.location) || ""); } catch ($e) { return ""; } })();
ec.logger.error(${jsString(`The ${attrName} of the ${what} in screen `)} + $where + ${jsString(` failed, its ${parts} keep their descriptions: `)} + $err);
return null;
}
})()`;
        const value = whole ? failed(`ec.resource.expression(${jsString(whole[1])}, "")`) :
            String(text || "").includes("${") ? failed(`ec.resource.expandNoL10n(${jsString(text)})`) : jsString(text || "");
        return `(($l, $loc) => {
const $out = {};
const $put = ($k, $v) => {
const $key = $k == null ? "" : String($k).trim();
const $title = $v == null ? "" : String($v).trim();
if ($key && $title) Object.defineProperty($out, $key, {value: $loc ? ec.l10n.localize($title) : $title, enumerable: true, writable: true, configurable: true});
};
const $pair = ($p) => {
if (Array.isArray($p)) { $put($p[0], $p[1]); return; }
const $t = $p == null ? "" : String($p);
const $c = $t.indexOf(":");
if ($c > 0) $put($t.slice(0, $c), $t.slice($c + 1));
};
if ($l == null) return $out;
if (typeof $l === "string") $l.split(",").forEach($pair);
else if (Array.isArray($l)) $l.forEach($pair);
else if ($l instanceof Map) { for (const [$k, $v] of $l) $put($k, $v); }
else if (typeof $l === "object") { for (const $k of Object.keys($l)) $put($k, $l[$k]); }
return $out;
})(${value}, ${whole ? "false" : "true"})`;
    };

    // The steps a row of a view-lanes leads to (its next-field's value) or comes after (its previous-field's): a comma list of keys, a
    // list of keys, or a list of maps with the other step's key as id and, when they have one, a label and the style dotted. Always a
    // list of {id, label, style}, each step once. The qvt runtime takes it as source, so it uses nothing outside itself.
    const stepLinks = (value) => {
        const text = (part) => (part === null || part === undefined ? "" : String(part).trim());
        const entries = value === null || value === undefined ? [] : typeof value === "string" ? value.split(",")
            : typeof value === "object" && typeof value[Symbol.iterator] === "function" ? Array.from(value) : [value];
        const out = [];
        entries.forEach((entry) => {
            const map = entry !== null && typeof entry === "object";
            const id = text(map ? entry.id : entry);
            if (!id || out.some((link) => link.id === id)) return;
            const link = { id };
            if (map && text(entry.label)) link.label = text(entry.label);
            if (map && text(entry.style) === "dotted") link.style = "dotted";
            out.push(link);
        });
        return out;
    };

    // The code of a status-bar's labels, its stages' titles by status id as columnLabelsCode gives a board's (the same text and
    // values), or null without labels.
    const statusLabelsCode = (node) => (attr(node, "labels") ?
        columnLabelsCode(attr(node, "labels"), `status-bar ${attr(node, "id") || ""}`.trim(), "labels", "stages") : "null");

    // One entry of an orderByField list as OrderBy::parse (moqui-db sql/condition.rs) reads it: signs and the case prefix,
    // an optional direction and null placement, then UPPER/LOWER. The html and qvt runtimes mark the active sort with it,
    // and take it as source, so it uses nothing outside itself.
    const parseOrder = (value) => {
        let name = String(value).trimStart(), descending = false;
        while (name && "-+^ ".includes(name.charAt(0))) {
            if (name.charAt(0) === "-") descending = true;
            else if (name.charAt(0) === "+") descending = false;
            name = name.slice(1);
        }
        name = name.trimEnd().replace(/ NULLS (FIRST|LAST)$/i, "");
        const direction = / (ASC|DESC)$/i.exec(name);
        if (direction) {
            descending = direction[1].toUpperCase() === "DESC";
            name = name.slice(0, -direction[0].length);
        }
        if (name.includes("(")) {
            if (/^(UPPER|LOWER)\(/i.test(name)) name = name.slice(6);
            if (name.endsWith(")")) name = name.slice(0, -1);
        }
        name = name.trim();
        return name ? {name, descending} : null;
    };

    const noops = (names) => T.noops(names);

    // The key of a screen action (shortcut on a link, a container-dialog, a dynamic-dialog or a submit; docs/ui/TUI.md,
    // Keys): one character that is not a space, as moqui_lib::shortcut::parse reads it, else "". The text is fixed: a key
    // that changed with the data could not be learned.
    const shortcutOf = (node) => {
        const chars = Array.from(String(attr(node, "shortcut") || "").trim());
        return chars.length === 1 && !/[\s\x00-\x1f\x7f-\x9f]/.test(chars[0]) ? chars[0] : "";
    };
    // The keys of a status-bar's buttons (its shortcuts attribute, "OrderApproved:a, OrderCompleted:F"): {statusId: key}, each
    // key read as shortcutOf reads one, the text fixed as there; moqui_lib::shortcut::pairs reads it for the lint.
    const statusShortcutsOf = (node) => {
        const out = {};
        String(attr(node, "shortcuts") || "").split(",").forEach((pair) => {
            const at = pair.indexOf(":");
            if (at <= 0) return;
            const chars = Array.from(pair.slice(at + 1).trim());
            if (chars.length === 1 && !/[\s\x00-\x1f\x7f-\x9f]/.test(chars[0])) out[pair.slice(0, at).trim()] = chars[0];
        });
        return out;
    };

    return {
        beginLits, endLits, hoist, allElements, opaqueElements, menuSectionNames, unknownElementCode, expandExpr, expandNoL10nExpr, attrText, attrFlag, reportPropsExpr, reportRenderExpr, htmlViewTextFn, htmlViewTextExpr, markdownTextExpr, statusTextExpr, statusChipFn, statusChipFilled, statusChipExpr, statusChipValue, statusChipCode, statusChipInField, mapViewExpr, mapViewHtmlFn, mapViewLinesFn, nodeLit, bareLit, conditionGuard, write, indent, widgetsSource, formDefaults, formDefaultsSource, columnAlign,
        setCode, widgetless, fieldChain, hideGuard, titleText, localizedTitle, fieldLit, renderTextCode, renderTextValueExpr, renderModeHelpers, renderModeTypeMatches, chooseRenderModeText, anyMacros,
        displayValueExpr, linkTextExpr, labelTextExpr, dateTimeFormat, listFieldHiddenWidget, takesInput, bufferedListRows, cellNeedsContext, formListColumns, actionForm, headerSub, headerFindField, heldCode, columnLabelsCode, statusLabelsCode, stepLinks, parseOrder, exprEnd, noops, shortcutOf, statusShortcutsOf, showsOnly: T.showsOnly
    };
})
