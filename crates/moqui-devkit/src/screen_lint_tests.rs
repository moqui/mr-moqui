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

use super::*;

fn names(text: &str) -> Vec<&'static str> {
    classify(text).into_iter().map(|(idiom, _)| idiom.name()).collect()
}

/// BOSS PR-UI-041: a form field named `tagName` replaced the form element's `tagName`, which Vue reads, so the Release
/// dialog never opened. A form's field of such a name fails; a `skip-form` list's column and an ordinary name do not.
#[test]
fn a_form_field_named_for_an_element_property_fails() {
    let text = r#"<screen><widgets>
    <form-single name="Tag" transition="t">
        <field name="tagName"><default-field><text-line/></default-field></field>
        <field name="releaseTagName"><default-field><text-line/></default-field></field>
    </form-single>
    <form-list name="Rows" list="rows" skip-form="true">
        <field name="style"><default-field><display/></default-field></field>
    </form-list>
    <form-list name="Edit" list="rows" transition="t">
        <field name="className"><default-field><display/></default-field></field>
    </form-list>
</widgets></screen>"#;
    let file = super::lint_screen_text(std::path::Path::new("Fields.xml"), text)
        .unwrap()
        .unwrap();
    assert_eq!(
        file.shadowing_fields,
        [(3, "tagName".to_string()), (10, "className".to_string())]
    );
}

#[test]
fn unnamed_containers_are_listed_as_anchors_a_screen_extend_cannot_use() {
    let text = r#"<screen><widgets>
    <container name="Named"><container><label text="x"/></container></container>
    <section name="S"><widgets/></section>
    <container-box id="Box"/>
    <container-row/>
</widgets></screen>"#;
    let file = super::lint_screen_text(std::path::Path::new("Anchors.xml"), text)
        .unwrap()
        .unwrap();
    assert_eq!(
        file.unnamed_anchors,
        [(2, "container".to_string()), (5, "container-row".to_string())]
    );
}

/// BOSS PPL-UI-001: `plain-screen-link` lists a plain url that is a screen path (a literal `//Name`, or an expression
/// reading sharedLinks, appLinks or linkBase), which the browser reads as a host; a protocol-relative host, another
/// plain url, and a screen path with the default or `screen` url type are not listed.
#[test]
fn a_plain_url_that_is_a_screen_path_is_listed() {
    let text = r#"<screen><widgets>
    <link url="//People/Person" url-type="plain" text="Person"/>
    <link url="${sharedLinks['Customers/Customer360']}?partyId=${partyId}" url-type="plain" text="Customer"/>
    <image url="${appLinks.logo}" url-type="plain"/>
    <link url="${linkBase}/Detail" url-type="plain" text="Detail"/>
    <link url="//cdn.example.test/file.pdf" url-type="plain" text="Host"/>
    <link url="//localhost/x" url-type="plain" text="Local"/>
    <link url="https://example.test/x" url-type="plain" text="Full"/>
    <link url="${printUrl}" url-type="plain" text="Print"/>
    <link url="${sharedLinksText}" url-type="plain" text="Not the map"/>
    <link url="${sharedLinks['Stores/StoreGroups']}" text="Default type"/>
    <link url="//People/Person" url-type="screen" text="Screen type"/>
</widgets>
<transition name="go">
    <conditional-response url="//People/Person" url-type="plain"><condition><expression>a</expression></condition></conditional-response>
    <default-response url="${sharedLinks['People/Person']}" url-type="plain"/>
    <error-response url="//Marketing/Lists" url-type="plain"/>
</transition>
<transition name="away">
    <default-response url="https://example.test/done" url-type="plain"/>
    <error-response url="//People/Person"/>
</transition>
</screen>"#;
    let file = super::lint_screen_text(std::path::Path::new("Links.xml"), text)
        .unwrap()
        .unwrap();
    let lines: Vec<u32> = file.plain_screen_links.iter().map(|(line, _)| *line).collect();
    // a transition's responses with a plain screen path, as the widgets'; another plain url and a screen-path one are not
    assert_eq!(lines, [2, 3, 4, 5, 15, 16, 17], "{:?}", file.plain_screen_links);
    assert!(
        file.plain_screen_links[1].1.contains("reads sharedLinks"),
        "{:?}",
        file.plain_screen_links
    );
    assert!(
        file.plain_screen_links[0].1.contains("is a screen path"),
        "{:?}",
        file.plain_screen_links
    );
}

/// SEC-RTE-02: a `client-context` name that its actions never set is listed; one they set, or that a script names, is
/// not, and actions that may set any name (a service call into the context) are not checked.
#[test]
fn client_context_names_their_actions_never_set_are_listed() {
    let text = r#"<screen><always-actions client-context="kept, typo"><set field="kept.part" value="x"/></always-actions>
    <actions client-context="found"><entity-find entity-name="A" list="found"/><script>const other = 1</script></actions>
    <widgets><section name="S"><actions client-context="byScript"><script>context.byScript = 2</script></actions><widgets/></section>
    <form-list name="L" list="l"><row-actions client-context="missing"><set field="present" value="y"/></row-actions></form-list>
    <section name="T"><actions client-context="anything"><service-call name="a.b"/></actions><widgets/></section>
    </widgets></screen>"#;
    let file = super::lint_screen_text(std::path::Path::new("Client.xml"), text)
        .unwrap()
        .unwrap();
    let gaps: Vec<&str> = file
        .client_context_gaps
        .iter()
        .map(|(_, detail)| detail.as_str())
        .collect();
    assert_eq!(
        gaps,
        [
            "<always-actions client-context> names typo, which these actions never set",
            "<row-actions client-context> names missing, which these actions never set",
        ]
    );
    assert!(file.unknown_attributes.is_empty(), "{:?}", file.unknown_attributes);
}

/// An attribute the XSD does not define on its element is listed as a warning, as `moqui check`'s
/// schema.unknown-attribute: `<container condition>` is ignored by every renderer (a section has the condition).
#[test]
fn an_attribute_the_xsd_does_not_define_is_listed_and_is_not_a_failure() {
    let text = r#"<screen><widgets>
    <container id="Narrowed" condition="!!narrowed"><label text="x"/></container>
    <section name="Shown" condition="!!narrowed"><widgets><label text="y"/></widgets></section>
</widgets></screen>"#;
    let file = super::lint_screen_text(std::path::Path::new("Attributes.xml"), text)
        .unwrap()
        .unwrap();
    assert_eq!(
        file.unknown_attributes,
        [(2, "<container> has no attribute condition".to_string())]
    );
    let report = ScreenLintReport {
        files: vec![file],
        ..ScreenLintReport::default()
    };
    assert!(report.failures().is_empty());
    assert!(
        report
            .render()
            .contains("Attributes the XSD does not define: 1 in 1 file(s)"),
        "{}",
        report.render()
    );
}

#[test]
fn a_comment_left_open_before_the_next_is_a_failure() {
    let text =
        "<!--\nlicense\n<!-- note -->\n<screen><widgets><!-- see --screens --><label text=\"x\"/></widgets></screen>";
    let file = super::lint_screen_text(std::path::Path::new("Comments.xml"), text)
        .unwrap()
        .unwrap();
    assert_eq!(file.malformed_comments, [3, 4]);
    let report = ScreenLintReport {
        files: vec![file],
        ..ScreenLintReport::default()
    };
    let failures = report.failures();
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].starts_with("Comments.xml:3 a comment holds `--`"),
        "{failures:?}"
    );
}

#[test]
fn context_plus_is_its_own_idiom() {
    assert!(names("context + [a: 1]").contains(&"context-plus"));
    assert!(names("context+[a:b]").contains(&"context-plus"));
    assert!(!names("mycontext + [a: 1]").contains(&"context-plus"));
    assert!(!names("Object.assign({}, context, {a: 1})").contains(&"context-plus"));
}

#[test]
fn elvis_and_safe_navigation_are_told_apart() {
    assert_eq!(names("a ?: 'x'"), vec!["elvis"]);
    assert_eq!(names("a?.b"), vec!["safe-navigation"]);
    assert!(names("a ? b : c").is_empty());
}

#[test]
fn comments_and_template_text_do_not_trigger_idioms_but_template_code_does() {
    assert!(names("// Java's list.size() as BigDecimal 1.5 ..\nx").is_empty());
    assert!(names("/* x as String; a..b */ y").is_empty());
    assert!(names("`as many as ${n}`").is_empty());
    assert!(names("`n: ${list.size()}`").contains(&"collection-method"));
    assert!(names("f('it\\'s') // don't\nlist.size()").contains(&"collection-method"));
    assert_eq!(mask_strings("a /* é */ b").len(), "a /* é */ b".len());
}

#[test]
fn valid_javascript_idioms_are_not_flagged_by_default() {
    let site = |text: &str| Site {
        line: 1,
        element: "script".into(),
        attribute: "text".into(),
        kind: SiteKind::Script,
        text: text.into(),
        error: None,
        unchecked: None,
        idioms: classify(text),
    };
    assert!(!site("const s = new Set(); s.add(1); a?.b; try { f() } catch (e) {}").flagged(false));
    assert!(site("const s = new Set(); s.add(1)").flagged(true));
    assert!(site("list.size()").flagged(false));
    assert_eq!(Idiom::DecimalOperator.severity(), Severity::Hazard);
}

#[test]
fn strings_do_not_trigger_idioms() {
    assert!(names("'a ?: b => [x:1] new Foo()'").is_empty());
}

#[test]
fn ranges_closures_and_maps() {
    assert_eq!(names("list[1..size-1]"), vec!["range"]);
    assert!(names("[...a, ...b]").is_empty());
    assert!(names("items.each { it }").contains(&"closure"));
    assert!(names("items.map(x => x.id)").is_empty());
    assert_eq!(names("[a:1, b:2]"), vec!["map-literal"]);
    assert!(names("rows[ok ? 1 : 2]").is_empty());
    assert!(names("rows[0]").is_empty());
}

#[test]
fn gstrings_regex_decimals_and_types() {
    assert!(names("\"Hi ${name}\"").contains(&"gstring"));
    assert!(names("'Hi ${name}'").is_empty());
    // an apostrophe in a comment, or a quote in a regular expression, opens no string: the quotes after it are read as
    // they are, so a single-quoted text holding "${b}" is no GString
    assert!(!names("// don't\nconst x = 'a \"${b}\" c'").contains(&"gstring"));
    assert!(!names("/* it's */ const x = 'a \"${b}\" c'").contains(&"gstring"));
    assert!(!names("const q = /\"/g; const t = '${a}'; const u = \"b\"").contains(&"gstring"));
    assert!(!names("if (/['\"]/.test(s)) t = '${a} \"'").contains(&"gstring"));
    // a `/` after an operand divides, and the GString after it is still found
    assert!(names("const r = a / 2; const t = \"${c}\"").contains(&"gstring"));
    assert!(names("// a note\nconst t = \"Hi ${name}\"").contains(&"gstring"));
    assert_eq!(names("a =~ /x/"), vec!["regex-operator"]);
    assert!(names("price * 10g").contains(&"decimal-literal"));
    assert!(names("price * 1.5").contains(&"decimal-point-literal"));
    assert!(names("x.setScale(2)").contains(&"set-scale"));
    assert!(names("new BigDecimal(a)").contains(&"bigdecimal"));
    let new_type = classify("new TreeSet(a)");
    assert_eq!(new_type, vec![(Idiom::NewType, "TreeSet".to_string())]);
    assert_eq!(names("new Date(a)"), vec!["new-js-type"]);
    assert!(names("StringUtilities.camelCaseToPretty(x)").contains(&"static-class"));
    assert_eq!(names("ResourceReference.isTextFilename(x)"), vec!["host-static"]);
    assert!(names("Math.max(1, 2)").is_empty());
    // with the package it is a Java name the script does not have; a service name in a string is not
    assert!(names("org.moqui.resource.ResourceReference.isTextFilename(x)").contains(&"static-class"));
    assert!(names("new java.util.Date()").contains(&"static-class"));
    assert!(
        !names("ec.service.sync().name('org.moqui.impl.UserServices.update#UserAccount')").contains(&"static-class")
    );
}

#[test]
fn in_operator_collection_methods_and_casts() {
    assert!(names("x in ['A', 'B']").contains(&"in-operator"));
    assert!(names("'k' in obj").is_empty());
    assert!(names("list.size() > 0").contains(&"collection-method"));
    assert_eq!(names("total.add(x)"), vec!["add-call"]);
    assert_eq!(names("try { a() } catch (e) { b() }"), vec!["catch-bare"]);
    assert_eq!(names("try { a() } catch (Exception e) { b() }"), vec!["catch"]);
    assert!(names("x as String").contains(&"as-cast"));
    assert!(names("def x = 1").contains(&"def"));
}

#[test]
fn embedded_expressions_respect_braces_and_strings() {
    assert_eq!(embedded_expressions("a ${b} c ${d.e('}')}"), vec!["b", "d.e('}')"]);
    assert!(embedded_expressions("\\${literal}").is_empty());
    assert_eq!(dollar_name("cost $price"), Some(5));
    assert_eq!(dollar_name("cost $5 ${x}"), None);
}

#[test]
fn truthiness_candidates_are_bare_collection_names() {
    assert!(truthiness_candidate("condition", "itemList").is_some());
    assert!(truthiness_candidate("condition", "!itemList && x == 1").is_some());
    assert!(truthiness_candidate("condition", "itemList.length > 0").is_none());
    assert!(truthiness_candidate("from", "itemList").is_none());
}

fn workspace(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
}

fn write_screen(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-screen-lint-{}-{name}", std::process::id()));
    std::fs::create_dir_all(dir.join("screen")).unwrap();
    let path = dir.join("screen").join("Test.xml");
    std::fs::write(&path, format!("<screen>{body}</screen>")).unwrap();
    dir
}

#[test]
fn screen_trees_have_no_parse_failures() {
    let roots = [
        workspace("runtime/components/base"),
        workspace("runtime/components/dev/example"),
    ];
    let report = lint_screens(&roots).unwrap();
    assert!(report.files.len() > 100, "{} files", report.files.len());
    assert!(report.site_count() > 1000, "{} sites", report.site_count());
    assert_eq!(report.failures(), Vec::<String>::new());
    assert_eq!(report.excluded.len(), KNOWN_EXCLUSIONS.len());
    // The widget templates are scanned, and every template body in the trees compiles in the dialect.
    assert!(
        report.files.iter().any(
            |file| file.path.ends_with("webroot/template/screen/BasicWidgetTemplates.xml") && file.sites.len() > 30
        ),
        "BasicWidgetTemplates.xml was not scanned"
    );
    let bodies: usize = report.files.iter().map(|file| file.dialect_bodies).sum();
    assert!(bodies >= 30, "{bodies} template bodies");
}

/// The page shell, the login pages and the menu templates are files in the dialect. Each one compiles.
#[test]
fn every_fancy_file_compiles() {
    fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect(&path, out);
            } else if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".fancy"))
            {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    // not all of runtime: the servers of tests that run beside this one make and delete files in runtime/tmp
    collect(&workspace("runtime/components"), &mut files);
    assert!(files.len() >= 7, "{files:?}");
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        moqui_core::script::template::check_template(&source)
            .unwrap_or_else(|err| panic!("{}: {}", file.display(), err.message()));
    }
}

/// A render logs an element no macro names and writes a placeholder; the lint fails on it, as it is most often a
/// typo. A subtree a macro reads for itself and a widget-template-include are not looked into.
#[test]
fn an_element_no_screen_macro_names_is_a_failure() {
    let dir = write_screen(
        "unknown-element",
        r#"<widgets><container><lable text="typo"/></container>
            <form-single name="F"><field name="a"><default-field><display/></default-field></field>
            <field-layout><field-ref name="a"/></field-layout></form-single>
            <section name="S"><widgets><no-such-widget/></widgets></section></widgets>"#,
    );
    let report = lint_screens(std::slice::from_ref(&dir)).unwrap();
    let failures = report.failures();
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("lable: no screen macro names this element"),
        "{failures:?}"
    );
    assert!(failures[1].contains("no-such-widget"), "{failures:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn freemarker_left_in_a_text_body_is_a_failure() {
    let dir = write_screen(
        "freemarker",
        r#"<widgets><render-mode>
            <text type="html"><![CDATA[<#if x?has_content>${x!""}</#if>]]></text>
            <text type="html"><![CDATA[<#assign y = 1><@macro/>]]></text>
            <text type="vuet"><![CDATA[<#visit node>]]></text>
            <text type="html" template="false"><![CDATA[<#visit node>]]></text>
            <text type="html"><![CDATA[<#if x>${x}<#else>none</#if>]]></text>
            </render-mode></widgets>"#,
    );
    let report = lint_screens(std::slice::from_ref(&dir)).unwrap();
    let failures = report.failures();
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("text body") && failures[0].contains("not JavaScript"),
        "{failures:?}"
    );
    assert!(failures[1].contains("macro calls"), "{failures:?}");
    // The dropped vuet mode and the template="false" text are not compiled; the last one is.
    assert_eq!(report.files[0].dialect_bodies, 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn groovy_in_a_screen_is_a_failure() {
    let dir = write_screen(
        "groovy",
        r#"<widgets><label text="${a ?: 'x'}"/><link url="." parameter-map="[a:b]"/>
            <if condition="items"><label text="ok"/></if></widgets>
            <actions><script>def x = 1</script></actions>"#,
    );
    let report = lint_screens(std::slice::from_ref(&dir)).unwrap();
    let failures = report.failures();
    assert!(failures.iter().any(|line| line.contains("label@text")), "{failures:?}");
    assert!(
        failures.iter().any(|line| line.contains("link@parameter-map")),
        "{failures:?}"
    );
    assert!(failures.iter().any(|line| line.contains("script@text")), "{failures:?}");
    let totals = report.idiom_totals();
    assert!(totals.contains_key(&Idiom::Elvis));
    assert!(totals.contains_key(&Idiom::MapLiteral));
    assert!(totals.contains_key(&Idiom::Def));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn browser_only_parts_and_bare_expansions_in_tui_texts_are_listed() {
    let dir = write_screen(
        "tui",
        r#"<widgets>
            <render-mode><text type="qvt"><![CDATA[<m-chart/>]]></text></render-mode>
            <render-mode><text type="qvt">x</text><text type="tui"><![CDATA[{"t":"text","text":${JSON.stringify(a)}}]]></text></render-mode>
            <render-mode><text type="tui"><![CDATA[${JSON.stringify({t: 'text', text: `n ${a}`, // don't
                note: '${b}'})}]]></text></render-mode>
            <render-mode><text type="tui"><![CDATA[{"t":"text","text":"${a}"}]]></text></render-mode>
            </widgets>"#,
    );
    let report = lint_screens(std::slice::from_ref(&dir)).unwrap();
    let file = &report.files[0];
    assert_eq!(file.tui_missing.len(), 1, "{:?}", file.tui_missing);
    assert!(file.tui_missing[0].1.contains("qvt"), "{:?}", file.tui_missing);
    assert_eq!(file.tui_unsafe.len(), 1, "{:?}", file.tui_unsafe);
    assert!(report
        .render()
        .contains("TUI worklist: 1 browser-only part(s) in 1 screen(s)"));
    // information, not a failure
    assert_eq!(report.failures(), Vec::<String>::new());
    std::fs::remove_dir_all(dir).unwrap();
    let dir = write_screen("qvue", "<widgets/>");
    std::fs::write(
        dir.join("screen").join("Test.xml"),
        r#"<screen render-modes="vue,qvue"><widgets/></screen>"#,
    )
    .unwrap();
    let report = lint_screens(std::slice::from_ref(&dir)).unwrap();
    assert_eq!(report.files[0].tui_missing.len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
    // a file of screen parts under template/ (a section-include's target): its browser-only parts are on the worklist too
    let dir = std::env::temp_dir().join(format!("moqui-screen-lint-{}-template", std::process::id()));
    std::fs::create_dir_all(dir.join("template/order")).unwrap();
    std::fs::write(
        dir.join("template/order/Parts.xml"),
        r#"<screen><widgets><section name="Chart"><widgets>
            <render-mode><text type="qvt"><![CDATA[<m-chart/>]]></text></render-mode>
        </widgets></section></widgets></screen>"#,
    )
    .unwrap();
    let report = lint_screens(std::slice::from_ref(&dir)).unwrap();
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.files[0].tui_missing.len(), 1, "{:?}", report.files[0]);
    assert!(report
        .render()
        .contains("TUI worklist: 1 browser-only part(s) in 1 screen(s)"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn javascript_in_a_screen_passes_and_template_bodies_compile() {
    let dir = write_screen(
        "javascript",
        r#"<widgets><label text="${a || 'x'}" condition="a &amp;&amp; b.length"/>
            <link url="." parameter-map="{a: b}"/>
            <render-mode><text type="html"><![CDATA[<#if x>${y}</#if>]]></text></render-mode></widgets>
            <actions><set field="n" from="parseInt(m, 10)"/><script>const x = [1, 2].map(v => v * 2)</script></actions>"#,
    );
    let report = lint_screens(std::slice::from_ref(&dir)).unwrap();
    assert_eq!(report.failures(), Vec::<String>::new());
    assert_eq!(report.files[0].dialect_bodies, 1);
    assert!(report.files[0].ftl.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// The screen parts under a `template` directory (a section-include's target) and a screen-extend's widgets are
/// scanned: an attribute the XSD does not define there is listed too, a template lists no anchors of its own, and an
/// XML file there that is not a screen, or does not parse, is passed over.
#[test]
fn templates_and_screen_extends_are_scanned() {
    let dir = std::env::temp_dir().join(format!("moqui-screen-lint-{}-templates", std::process::id()));
    std::fs::create_dir_all(dir.join("template")).unwrap();
    std::fs::create_dir_all(dir.join("screen-extend/other/screen")).unwrap();
    std::fs::write(
        dir.join("template/Parts.xml"),
        r#"<screen><widgets><section name="Rows"><widgets>
    <container><form-list name="Rows" list="rows" condition="rows"><field name="a"><default-field><display/></default-field></field></form-list></container>
</widgets></section></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(dir.join("template/Data.xml"), "<entity-facade-xml/>").unwrap();
    std::fs::write(dir.join("template/Broken.xml"), "<screen><widgets>").unwrap();
    std::fs::write(
        dir.join("screen-extend/other/screen/Home.xml"),
        r#"<screen-extend><widgets-extend name="Main"><container><display text="x" align="right"/></container></widgets-extend></screen-extend>"#,
    )
    .unwrap();
    let report = lint_screens(std::slice::from_ref(&dir)).unwrap();
    let of = |suffix: &str| report.files.iter().find(|file| file.path.ends_with(suffix));
    let parts = of("template/Parts.xml").expect("the template was not scanned");
    assert_eq!(
        parts.unknown_attributes,
        [(2, "<form-list> has no attribute condition".to_string())]
    );
    assert!(parts.unnamed_anchors.is_empty(), "{:?}", parts.unnamed_anchors);
    assert!(of("template/Data.xml").is_none() && of("template/Broken.xml").is_none());
    let extend = of("screen-extend/other/screen/Home.xml").expect("the screen-extend was not scanned");
    assert_eq!(
        extend.unknown_attributes,
        [(1, "<display> has no attribute align".to_string())]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A large script with an error, nested deep in `if`s, is named after at most NARROW_CHECKS more checks, not one for each
/// level (each check generates and parses the subtree again).
#[test]
fn a_deep_block_is_narrowed_within_a_budget() {
    let levels = 100;
    let body = format!("{}let x = ;", "let a = 1;\n".repeat(10_000));
    let text = format!(
        "<screen>\n<actions>{}<script>{body}</script>{}</actions>\n</screen>\n",
        "<if condition=\"true\">".repeat(levels),
        "</if>".repeat(levels)
    );
    let started = std::time::Instant::now();
    let file = super::lint_screen_text(std::path::Path::new("Deep.xml"), &text)
        .unwrap()
        .expect("a screen");
    let took = started.elapsed();
    assert!(!file.generated_errors.is_empty(), "{:?}", file.unchecked);
    // unbounded, each level was checked again (250 levels of a 200 KB script took minutes)
    assert!(took < std::time::Duration::from_secs(10), "{took:?}");
}

/// A field's `priority` (columns chosen by width) is a form-list field's only, and a positive integer: one on a form-single field,
/// and one that is not a positive integer, are listed with the attributes the XSD does not define; a valid one is not.
#[test]
fn a_field_priority_is_a_form_list_fields_positive_integer() {
    let text = r#"<screen><widgets>
    <form-list name="L" list="l"><field name="a" priority="2"><default-field><display/></default-field></field>
        <field name="b" priority="0"><default-field><display/></default-field></field>
        <field name="c" priority="high"><default-field><display/></default-field></field></form-list>
    <form-single name="S"><field name="d" priority="3"><default-field><display/></default-field></field></form-single>
</widgets></screen>"#;
    let file = super::lint_screen_text(std::path::Path::new("Priorities.xml"), text)
        .unwrap()
        .unwrap();
    let mine: Vec<&(u32, String)> = file
        .unknown_attributes
        .iter()
        .filter(|(_, detail)| detail.contains("priority"))
        .collect();
    assert_eq!(
        mine,
        [
            &(3, "<field> priority 0 is not a positive integer".to_string()),
            &(4, "<field> priority high is not a positive integer".to_string()),
            &(
                5,
                "<field> priority is a form-list field's only, not a form-single's".to_string()
            ),
        ],
        "{:?}",
        file.unknown_attributes
    );
}

/// Big-Reviews1 A2-4: a read-only transition (`read-only="true"`, or `method="get"`, which implies it) whose single
/// service writes by its verb is a failure, and so is an anchor link to a transition of the file with actions that is
/// not read-only (answered 400 with its parameters on the URL). The service is a `service-call` or a script's
/// `ec.service.sync().name("literal")`, and an `entity-create`, `-update` or `-delete` is a write too. A read-only read,
/// a hidden-form-link to a write, an anchor to a read-only or redirect-only transition, a transition with two calls and
/// a service named at run time are not.
#[test]
fn a_read_only_write_and_an_anchor_to_a_write_are_failures() {
    let text = r#"<screen>
<transition name="getWrite" method="get"><service-call name="a.b.Services.update#Thing"/><default-response type="none"/></transition>
<transition name="markedWrite" read-only="true"><actions><service-call name="create#a.b.Thing"/></actions><default-response type="none"/></transition>
<transition name="read" read-only="true"><service-call name="a.b.Services.get#Thing"/><default-response type="none"/></transition>
<transition name="two" read-only="true"><actions><service-call name="a.b.Services.get#Thing"/><service-call name="a.b.Services.send#Thing"/></actions><default-response type="none"/></transition>
<transition name="write"><actions><service-call name="a.b.Services.check#Thing"/></actions><default-response url="."/></transition>
<transition name="go"><default-response url="."/></transition>
<widgets>
    <link url="write" link-type="anchor-button" text="Check"/>
    <link url="write" link-type="hidden-form-link" text="Check"/>
    <link url="read" link-type="anchor" text="Read"/>
    <link url="go" link-type="anchor" text="Go"/>
    <link url="write" text="Auto"/>
</widgets>
<transition name="scriptWrite" method="get"><actions><script>ec.service.sync().name("a.b.Services.delete#Thing").parameters({}).call()</script></actions><default-response type="none"/></transition>
<transition name="entityWrite" read-only="true"><actions><entity-make-value entity-name="a.b.Thing" value-field="made"/><entity-create value-field="made"/></actions><default-response type="none"/></transition>
<transition name="scriptRead" method="get"><actions><script>ec.service.sync().name('a.b.Services.get#Thing').call()</script></actions><default-response type="none"/></transition>
<transition name="scriptUnknown" method="get"><actions><script>ec.service.sync().name(serviceName).call()</script></actions><default-response type="none"/></transition>
</screen>"#;
    let file = super::lint_screen_text(std::path::Path::new("Reads.xml"), text)
        .unwrap()
        .unwrap();
    let lines: Vec<u32> = file.transition_reads.iter().map(|(line, _)| *line).collect();
    // a script's literal service and an entity write count as a write; a read and a name built at run time do not
    assert_eq!(lines, [2, 3, 15, 16, 9], "{:?}", file.transition_reads);
    assert!(
        file.transition_reads[2].1.contains("delete#Thing writes"),
        "{:?}",
        file.transition_reads
    );
    assert!(
        file.transition_reads[3].1.contains("entity-create made writes"),
        "{:?}",
        file.transition_reads
    );
    assert!(
        file.transition_reads[0].1.contains("update#Thing writes"),
        "{:?}",
        file.transition_reads
    );
    assert!(
        file.transition_reads[4].1.contains("hidden-form-link"),
        "{:?}",
        file.transition_reads
    );
}

/// Big-Reviews1 1.10: ten People lists set their page keys under the service's name (`payslipsPageMaxIndex`) while the list
/// shown is another (`slipRows`), so the page bar, which reads the list's own keys, was never drawn. That shape fails; keys
/// named for the list, an entity-find of the list, a file that sets no page keys at all, or one whose service results go
/// onto the context do not.
#[test]
fn page_keys_set_for_another_name_than_the_paged_list_fail() {
    let lint = |actions: &str| {
        let text = format!(
            r#"<screen><actions>{actions}</actions><widgets>
    <form-list name="SlipList" list="slipRows" skip-form="true" paginate="true">
        <field name="a"><default-field><display/></default-field></field></form-list>
    <form-list name="Other" list="other" skip-form="true" paginate="false">
        <field name="a"><default-field><display/></default-field></field></form-list>
</widgets></screen>"#
        );
        super::lint_screen_text(std::path::Path::new("PageKeys.xml"), &text)
            .unwrap()
            .unwrap()
            .page_keys
    };
    let found = lint(
        r#"<script>slipRows = Array.from(found?.payslips || [])
            payslipsCount = found?.payslipsCount || 0
            payslipsPageMaxIndex = found?.payslipsPageMaxIndex || 0</script>"#,
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, 4);
    assert!(
        found[0].1.contains("SlipList") && found[0].1.contains("payslipsPageMaxIndex"),
        "{found:?}"
    );
    for fine in [
        r#"<script>slipRows = Array.from(found?.payslips || [])
            slipRowsCount = found?.payslipsCount || 0
            slipRowsPageMaxIndex = found?.payslipsPageMaxIndex || 0</script>"#,
        r#"<set field="slipRowsPageMaxIndex" from="found.max"/><set field="otherPageMaxIndex" from="0"/>"#,
        r#"<entity-find entity-name="moqui.test.TestEntity" list="slipRows"/><script>xPageMaxIndex = 1</script>"#,
        r#"<script>slipRows = found.rows</script>"#,
        r#"<service-call name="a.b.find#Slips" out-map="context"/><script>xPageMaxIndex = 1</script>"#,
        r#"<script>ec.context.put('slipRowsCount', 2); xPageMaxIndex = 1</script>"#,
    ] {
        assert!(lint(fine).is_empty(), "{fine}: {:?}", lint(fine));
    }
}

/// A declared action the load would leave out fails here, by its line: an `app-root` that is no list of names would
/// otherwise only be a log line and an item nobody sees.
#[test]
fn a_declared_action_that_is_left_out_fails() {
    let text = r#"<screen-extend>
<ext-action name="a.good" slot="s" screen="One" app-root="Comms,BasicComms"/>
<ext-action name="a.roots" slot="s" screen="One" app-root="Comms BasicComms"/>
<ext-panel name="a.none" slot="s"/>
</screen-extend>"#;
    let file = super::lint_screen_text(std::path::Path::new("Extend.xml"), text)
        .unwrap()
        .unwrap();
    let lines: Vec<u32> = file.ext_items.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [3, 4], "{:?}", file.ext_items);
}
