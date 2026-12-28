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
use crate::test_client::cdp::{server_timing_ms, Traffic};
use crate::test_client::outline::{self, Normalizer, Volatile};

fn sample_ax_tree(include_qualify_button: bool) -> Value {
    let mut header_children = vec![json!("b1")];
    if include_qualify_button {
        header_children.push(json!("b2"));
    }
    json!({
        "nodes": [
            { "nodeId": "root", "role": { "value": "RootWebArea" }, "childIds": ["hdr", "main"] },
            { "nodeId": "hdr", "role": { "value": "banner" }, "backendDOMNodeId": 10, "childIds": header_children },
            { "nodeId": "b1", "role": { "value": "button" }, "name": { "value": "More" }, "backendDOMNodeId": 11 },
            { "nodeId": "b2", "role": { "value": "button" }, "name": { "value": "Change stage" }, "backendDOMNodeId": 12 },
            { "nodeId": "main", "role": { "value": "main" }, "backendDOMNodeId": 20, "childIds": ["h1", "t1", "f1", "st", "tbl"] },
            { "nodeId": "h1", "role": { "value": "heading" }, "name": { "value": "Walk: shelving enquiry 445566" },
              "properties": [{ "name": "level", "value": { "value": 1 } }] },
            { "nodeId": "t1", "role": { "value": "tab" }, "name": { "value": "Overview" }, "backendDOMNodeId": 21,
              "properties": [{ "name": "selected", "value": { "value": true } }] },
            { "nodeId": "f1", "role": { "value": "textbox" }, "name": { "value": "Account" },
              "value": { "value": "Wingtip Traders" }, "backendDOMNodeId": 22,
              "properties": [{ "name": "readonly", "value": { "value": true } }] },
            { "nodeId": "st", "role": { "value": "status" }, "name": { "value": "Updated 2026-12-19 14:30:00 (today)" } },
            { "nodeId": "tbl", "role": { "value": "table" }, "name": { "value": "Items" }, "childIds": ["r1", "r2"] },
            { "nodeId": "r1", "role": { "value": "row" }, "childIds": ["c1", "c2"] },
            { "nodeId": "c1", "role": { "value": "cell" }, "childIds": ["s1"] },
            { "nodeId": "s1", "role": { "value": "StaticText" }, "name": { "value": "Row A" } },
            { "nodeId": "c2", "role": { "value": "cell" }, "childIds": ["s2"] },
            { "nodeId": "s2", "role": { "value": "StaticText" }, "name": { "value": "12345.67" } },
            { "nodeId": "r2", "role": { "value": "row" }, "childIds": ["c3", "c4"] },
            { "nodeId": "c3", "role": { "value": "cell" }, "childIds": ["s3"] },
            { "nodeId": "s3", "role": { "value": "StaticText" }, "name": { "value": "Row B" } },
            { "nodeId": "c4", "role": { "value": "cell" }, "childIds": ["s4"] },
            { "nodeId": "s4", "role": { "value": "StaticText" }, "name": { "value": "99.00" } }
        ]
    })
}

#[test]
fn outline_and_normalizer_produce_deterministic_normalized_transcript() {
    let nodes = outline::parse_ax_tree(&sample_ax_tree(true));
    let out = outline::outline(&nodes);
    let capture = PageCapture {
        path: "/qapps/Sales/Opportunities/100420".to_string(),
        title: "Opportunity: Walk: shelving enquiry 445566".to_string(),
        outline: out,
        measured: Value::Null,
        traffic: Traffic::default(),
        problems: Vec::new(),
    };
    let mut norm = Normalizer::default();
    norm.name("Walk: shelving enquiry 445566");
    norm.volatile(Volatile::Text("99.00".to_string()));
    let block1 = build_transcript_block(1, "open opportunity", &capture, &[], &mut norm);

    // Same run with a different record id, generated name and timestamp yields the EXACT same transcript.
    let mut norm2 = Normalizer::default();
    norm2.name("Walk: shelving enquiry 999888");
    norm2.volatile(Volatile::Text("142.50".to_string()));
    let tree2 = sample_ax_tree(true)
        .to_string()
        .replace("445566", "999888")
        .replace("2026-12-19 14:30:00", "2027-01-05 09:15:22")
        .replace("99.00", "142.50");
    let out2 = outline::outline(&outline::parse_ax_tree(&serde_json::from_str(&tree2).unwrap()));
    let capture2 = PageCapture {
        path: "/qapps/Sales/Opportunities/555111".to_string(),
        title: "Opportunity: Walk: shelving enquiry 999888".to_string(),
        outline: out2,
        measured: Value::Null,
        traffic: Traffic::default(),
        problems: Vec::new(),
    };
    let block2 = build_transcript_block(1, "open opportunity", &capture2, &[], &mut norm2);

    assert_eq!(block1, block2);
    assert!(transcript::compare(std::slice::from_ref(&block1), &[block2]).is_empty());

    let text = transcript::format(std::slice::from_ref(&block1));
    assert!(text.contains("path /qapps/Sales/Opportunities/<id1>"), "{text}");
    assert!(text.contains("title Opportunity: <name1>"), "{text}");
    assert!(text.contains("heading 1 \"<name1>\""), "{text}");
    assert!(
        text.contains("region header: button \"More\", button \"Change stage\""),
        "{text}"
    );
    assert!(text.contains("region main: tab \"Overview\" selected"), "{text}");
    assert!(
        text.contains("field \"Account\" value \"Wingtip Traders\" readonly"),
        "{text}"
    );
    assert!(text.contains("status \"Updated <datetime> (today)\""), "{text}");
    assert!(text.contains("table \"Items\" rows 2"), "{text}");
    assert!(text.contains("row \"Row A | 12345.67\""), "{text}");
    assert!(text.contains("row \"Row B | <value>\""), "{text}");
    assert!(text.contains("console none"), "{text}");

    // Round-trip format -> parse -> format is byte-identical.
    assert_eq!(transcript::format(&transcript::parse(&text)), text);
}

#[test]
fn transcript_compare_catches_planted_missing_button_and_row_changes() {
    let capture_ok = PageCapture {
        path: "/qapps/Sales".to_string(),
        title: "Sales".to_string(),
        outline: outline::outline(&outline::parse_ax_tree(&sample_ax_tree(true))),
        measured: Value::Null,
        traffic: Traffic::default(),
        problems: Vec::new(),
    };
    let capture_broken = PageCapture {
        path: "/qapps/Sales".to_string(),
        title: "Sales".to_string(),
        outline: outline::outline(&outline::parse_ax_tree(&sample_ax_tree(false))),
        measured: Value::Null,
        traffic: Traffic::default(),
        problems: Vec::new(),
    };
    let b_ok = build_transcript_block(1, "open", &capture_ok, &[], &mut Normalizer::default());
    let b_broken = build_transcript_block(1, "open", &capture_broken, &[], &mut Normalizer::default());
    let diffs = transcript::compare(&[b_ok], &[b_broken]);
    assert!(!diffs.is_empty(), "hiding a button must fail transcript comparison");
    assert!(
        diffs.iter().any(|line| line.contains("Change stage")),
        "diff must name the missing control: {diffs:?}"
    );
}

#[test]
fn normalizer_handles_dates_times_ids_amounts_and_regex_volatile() {
    let mut norm = Normalizer::default();
    norm.volatile(Volatile::Pattern(regex::Regex::new(r"interest \$\d+\.\d{2}").unwrap()));
    assert_eq!(
        norm.line("id 100001 and 200002 and again 100001 amount 12345.67 and 1,234,567"),
        "id <id1> and <id2> and again <id1> amount 12345.67 and 1,234,567"
    );
    assert_eq!(norm.line("on 2026-12-19"), "on <date>");
    assert_eq!(norm.line("starts at 2:30 PM"), "starts at <time>");
    assert_eq!(norm.line("on 2026-12-19 at 2:30 PM"), "on <datetime>");
    assert_eq!(norm.line("on Dec 19, 2026 09:05:11"), "on <datetime>");
    assert_eq!(norm.line("due today or 3 days ago"), "due today or 3 days ago");
    assert_eq!(norm.line("accrued interest $14.25"), "accrued <value>");
}

fn clean_layout_page() -> layout::Page {
    layout::Page {
        inner_width: 390.0,
        inner_height: 844.0,
        scroll_width: 390.0,
        scroll_height: 1200.0,
        cls: 0.01,
    }
}

fn clean_button(key: &str, x: f64, y: f64, w: f64, h: f64) -> layout::Measured {
    layout::Measured {
        key: key.to_string(),
        role: "button".to_string(),
        region: false,
        control: true,
        rect: layout::Rect { x, y, w, h },
        visible: true,
        overflow_hidden: false,
        scroll_w: w,
        client_w: w,
        ellipsis: false,
        has_text: true,
        inline: false,
        in_scroller: false,
        ancestors: Vec::new(),
    }
}

#[test]
fn layout_always_failures_catch_every_planted_break() {
    let page = clean_layout_page();
    let b1 = clean_button("button \"Save\"", 16.0, 16.0, 120.0, 40.0);
    let b2 = clean_button("button \"Cancel\"", 150.0, 16.0, 120.0, 40.0);
    assert!(layout::always_failures(&page, &[b1.clone(), b2.clone()], true).is_empty());

    // 1. Horizontal scroll
    let mut wide = page;
    wide.scroll_width = 430.0;
    let fails = layout::always_failures(&wide, std::slice::from_ref(&b1), true);
    assert!(fails.iter().any(|f| f.contains("horizontal scroll")), "{fails:?}");

    // 2. Clipped text (without ellipsis fails; with ellipsis passes)
    let mut clipped = b1.clone();
    clipped.overflow_hidden = true;
    clipped.client_w = 80.0;
    clipped.scroll_w = 140.0;
    let fails = layout::always_failures(&page, &[clipped.clone()], true);
    assert!(fails.iter().any(|f| f.contains("clipped text")), "{fails:?}");
    clipped.ellipsis = true;
    assert!(layout::always_failures(&page, &[clipped], true).is_empty());

    // 3. Overlap (> 2px fails; nested ancestor passes)
    let overlapping = clean_button("button \"Cancel\"", 100.0, 20.0, 120.0, 40.0);
    let fails = layout::always_failures(&page, &[b1.clone(), overlapping.clone()], true);
    assert!(fails.iter().any(|f| f.contains("overlap")), "{fails:?}");
    let mut nested = overlapping;
    nested.ancestors = vec![0];
    assert!(layout::always_failures(&page, &[b1.clone(), nested], true).is_empty());

    // 4. Off-screen (outside viewport and not in scroller fails; inside scroller passes)
    let mut off = clean_button("button \"Hidden\"", -100.0, 16.0, 80.0, 40.0);
    let fails = layout::always_failures(&page, &[off.clone()], true);
    assert!(fails.iter().any(|f| f.contains("off screen")), "{fails:?}");
    off.in_scroller = true;
    assert!(layout::always_failures(&page, &[off], true).is_empty());

    // 5. Too small to tap on phone (< 24x24 fails on phone, allowed on desktop)
    let tiny = clean_button("button \"x\"", 16.0, 16.0, 18.0, 18.0);
    let phone_fails = layout::always_failures(&page, std::slice::from_ref(&tiny), true);
    assert!(
        phone_fails.iter().any(|f| f.contains("too small to tap")),
        "{phone_fails:?}"
    );
    assert!(layout::always_failures(&page, &[tiny], false).is_empty());

    // 6. Cumulative layout shift (> 0.05 fails)
    let mut shifted = page;
    shifted.cls = 0.12;
    let fails = layout::always_failures(&shifted, &[b1], true);
    assert!(fails.iter().any(|f| f.contains("layout shift")), "{fails:?}");
}

#[test]
fn layout_grade_distinguishes_same_minor_and_significant_changes() {
    let base = layout::Step {
        number: 1,
        viewport: "desktop".to_string(),
        regions: vec![
            (
                "header".to_string(),
                layout::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 1280.0,
                    h: 64.0,
                },
            ),
            (
                "main".to_string(),
                layout::Rect {
                    x: 0.0,
                    y: 64.0,
                    w: 1000.0,
                    h: 900.0,
                },
            ),
        ],
        elements: vec![
            layout::Element {
                key: "button \"Save\"".to_string(),
                region: "header".to_string(),
                rect: layout::Rect {
                    x: 900.0,
                    y: 12.0,
                    w: 100.0,
                    h: 36.0,
                },
            },
            layout::Element {
                key: "textbox \"Account\"".to_string(),
                region: "main".to_string(),
                rect: layout::Rect {
                    x: 20.0,
                    y: 40.0,
                    w: 400.0,
                    h: 40.0,
                },
            },
        ],
    };

    // <= 8px or <= 5% of region => Same
    let mut tiny_shift = base.clone();
    tiny_shift.elements[0].rect.x += 6.0;
    assert!(layout::grade(&base, &tiny_shift).is_empty());

    // > 8px and > 5% inside same region => Minor
    let mut minor_move = base.clone();
    minor_move.elements[1].rect.x += 120.0;
    let graded = layout::grade(&base, &minor_move);
    assert_eq!(graded.len(), 1);
    assert_eq!(graded[0].0, Grade::Minor);

    // Element moved to another region => Significant
    let mut cross_region = base.clone();
    cross_region.elements[0].region = "main".to_string();
    let graded = layout::grade(&base, &cross_region);
    assert!(graded
        .iter()
        .any(|(g, msg)| *g == Grade::Significant && msg.contains("moved from region header to region main")));

    // Region resized > 10% => Significant
    let mut big_region = base.clone();
    big_region.regions[0].1.h = 90.0;
    let graded = layout::grade(&base, &big_region);
    assert!(graded
        .iter()
        .any(|(g, msg)| *g == Grade::Significant && msg.contains("region header changed size")));

    // Region reordered => Significant
    let mut reordered = base.clone();
    reordered.regions.reverse();
    let graded = layout::grade(&base, &reordered);
    assert!(graded
        .iter()
        .any(|(g, msg)| *g == Grade::Significant && msg.contains("changed order")));

    // Format / parse / merge round-trip
    let text = layout::format(std::slice::from_ref(&base));
    assert_eq!(layout::parse(&text), vec![base.clone()]);
    let phone = layout::Step {
        number: 1,
        viewport: "phone".to_string(),
        ..base.clone()
    };
    let merged = layout::merge(vec![base.clone()], "phone", &[phone]);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].viewport, "desktop");
    assert_eq!(merged[1].viewport, "phone");
}

#[test]
fn extract_layout_computes_region_relative_coordinates() {
    let nodes = outline::parse_ax_tree(&sample_ax_tree(true));
    let out = outline::outline(&nodes);
    let targets = layout_targets(&out);
    // 2 regions (header, main) + 4 interactive items (More, Change stage, Overview, Account)
    assert_eq!(targets.len(), 6);
    let capture = PageCapture {
        path: "/qapps/Sales".to_string(),
        title: "Sales".to_string(),
        outline: out,
        measured: json!({
            "innerWidth": 1280, "innerHeight": 1000, "scrollWidth": 1280, "scrollHeight": 1000, "cls": 0.0,
            "items": [
                { "x": 0, "y": 0, "w": 1280, "h": 64, "visible": true },
                { "x": 240, "y": 64, "w": 1040, "h": 936, "visible": true },
                { "x": 980, "y": 14, "w": 80, "h": 36, "visible": true },
                { "x": 1080, "y": 14, "w": 132, "h": 36, "visible": true },
                { "x": 272, "y": 80, "w": 100, "h": 32, "visible": true },
                { "x": 272, "y": 180, "w": 480, "h": 56, "visible": true }
            ]
        }),
        traffic: Traffic::default(),
        problems: Vec::new(),
    };
    let (step, _, _) = extract_layout(&capture, 1, "desktop", &mut Normalizer::default());
    let account = step
        .elements
        .iter()
        .find(|el| el.key == "textbox \"Account\"")
        .expect("Account field");
    // 272 - 240 = 32, 180 - 64 = 116
    assert_eq!(account.region, "main");
    assert_eq!(account.rect.x, 32.0);
    assert_eq!(account.rect.y, 116.0);
}

#[test]
fn loading_checks_catch_extra_request_byte_bloat_and_timing_regression() {
    let mut kinds = BTreeMap::new();
    kinds.insert("document".to_string(), 1);
    kinds.insert("fetch".to_string(), 2);
    let limit = loading::Step {
        number: 1,
        viewport: "desktop".to_string(),
        kinds,
        bytes: 100_000,
    };

    // Within limits (+10% bytes ok)
    let mut ok = limit.clone();
    ok.bytes = 110_000;
    assert!(loading::check(&limit, &ok).is_empty());

    // Planted break 1: one extra fetch request
    let mut extra_req = limit.clone();
    *extra_req.kinds.entry("fetch".to_string()).or_insert(0) += 1;
    let fails = loading::check(&limit, &extra_req);
    assert!(
        fails
            .iter()
            .any(|f| f.contains("3 fetch requests, over the limit of 2")),
        "{fails:?}"
    );

    // Planted break 2: bytes > +10%
    let mut bloated = limit.clone();
    bloated.bytes = 110_001;
    let fails = loading::check(&limit, &bloated);
    assert!(
        fails.iter().any(|f| f.contains("110001 bytes, over the limit")),
        "{fails:?}"
    );

    // Timing baseline & regression above noise floor (>20%, >3x spread, >100ms)
    let mut base_runs = BTreeMap::new();
    base_runs.insert(
        "app/Flow desktop 1".to_string(),
        vec![
            loading::Times {
                settle_ms: 480.0,
                long_tasks: 0.0,
                server_ms: 40.0,
            },
            loading::Times {
                settle_ms: 500.0,
                long_tasks: 0.0,
                server_ms: 42.0,
            },
            loading::Times {
                settle_ms: 510.0,
                long_tasks: 0.0,
                server_ms: 41.0,
            },
            loading::Times {
                settle_ms: 495.0,
                long_tasks: 0.0,
                server_ms: 39.0,
            },
            loading::Times {
                settle_ms: 505.0,
                long_tasks: 0.0,
                server_ms: 40.0,
            },
        ],
    );
    let base = loading::baseline(&base_runs);

    // Within noise floor (550ms is +10%, < 20% and < 100ms) -> passes
    let mut small = BTreeMap::new();
    small.insert(
        "app/Flow desktop 1".to_string(),
        vec![
            loading::Times {
                settle_ms: 545.0,
                long_tasks: 0.0,
                server_ms: 41.0,
            },
            loading::Times {
                settle_ms: 550.0,
                long_tasks: 0.0,
                server_ms: 42.0,
            },
            loading::Times {
                settle_ms: 555.0,
                long_tasks: 0.0,
                server_ms: 40.0,
            },
        ],
    );
    let (fails, _) = loading::compare_times(&base, &small);
    assert!(fails.is_empty(), "{fails:?}");

    // Planted break 3: 700ms (+40%, +200ms > 3*30ms=90ms, > 100ms) -> fails!
    let mut slow = BTreeMap::new();
    slow.insert(
        "app/Flow desktop 1".to_string(),
        vec![
            loading::Times {
                settle_ms: 690.0,
                long_tasks: 0.0,
                server_ms: 41.0,
            },
            loading::Times {
                settle_ms: 700.0,
                long_tasks: 0.0,
                server_ms: 42.0,
            },
            loading::Times {
                settle_ms: 710.0,
                long_tasks: 0.0,
                server_ms: 40.0,
            },
        ],
    );
    let (fails, moved) = loading::compare_times(&base, &slow);
    assert!(
        fails
            .iter()
            .any(|f| f.contains("settleMs: 700") && f.contains("needs approval")),
        "{fails:?}"
    );
    assert!(moved.iter().any(|m| m.contains("settleMs: 500 to 700")), "{moved:?}");

    // Server-Timing parser
    assert!((server_timing_ms("db;dur=12.5, app;dur=30.0") - 42.5).abs() < 1e-6);

    // Format / parse round-trip
    let text = loading::format(std::slice::from_ref(&limit));
    assert_eq!(loading::parse(&text), vec![limit]);
}

#[test]
fn record_is_refused_in_ci_and_timed_waits_are_rejected() {
    assert!(refuse_record_in_ci(Some("true")).is_err());
    assert!(refuse_record_in_ci(Some("1")).is_err());
    assert!(refuse_record_in_ci(None).is_ok());
    assert!(refuse_record_in_ci(Some("")).is_ok());

    assert!(check_no_timed_waits("step('go', (p) => { p.goto('/a'); })").is_ok());
    assert!(check_no_timed_waits("// setTimeout(fn, 100)\nconst s = 'sleep(50)';").is_ok());
    assert!(check_no_timed_waits("step('bad', () => { setTimeout(() => {}, 100); })").is_err());
    assert!(check_no_timed_waits("step('bad', (p) => { p.waitForTimeout(500); })").is_err());
    assert!(check_no_timed_waits("step('bad', () => { sleep(50); })").is_err());
    assert!(check_no_timed_waits("step('bad', (p) => { p.waitFor(500); })").is_err());
}

#[test]
fn changed_selection_maps_components_dependents_and_fails_open() {
    let dirs = vec![
        (
            "mr-mantle".to_string(),
            "runtime/components/addon/mr-mantle".to_string(),
        ),
        ("mr-boss".to_string(), "runtime/components/addon/mr-boss".to_string()),
        ("mr-pass".to_string(), "runtime/components/addon/mr-pass".to_string()),
    ];
    let mut deps = BTreeMap::new();
    deps.insert("mr-mantle".to_string(), vec![]);
    deps.insert("mr-boss".to_string(), vec!["mr-mantle".to_string()]);
    deps.insert("mr-pass".to_string(), vec!["mr-boss".to_string()]);

    // Docs only -> runs nothing
    let docs = vec!["docs/Build-Test.md".to_string(), "README.md".to_string()];
    assert_eq!(
        changed::select(Some(&docs), &dirs, None, &deps),
        changed::Selection::Components(BTreeSet::new())
    );

    // Mantle change -> mantle + transitive dependents boss and pass
    let mantle = vec!["runtime/components/addon/mr-mantle/entity/OrderEntities.xml".to_string()];
    let expected: BTreeSet<String> = ["mr-mantle", "mr-boss", "mr-pass"]
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(
        changed::select(Some(&mantle), &dirs, None, &deps),
        changed::Selection::Components(expected)
    );

    // Framework crate change -> All
    let fw = vec!["crates/moqui-host/src/lib.rs".to_string()];
    assert!(matches!(
        changed::select(Some(&fw), &dirs, None, &deps),
        changed::Selection::All(_)
    ));

    // A component of its own repository is that repository's root; one elsewhere takes no path
    let root = std::path::Path::new("/work/mr-boss");
    assert_eq!(changed::relative_dir(root, root).as_deref(), Some(""));
    let framework = std::path::Path::new("/work/moqui");
    assert_eq!(
        changed::relative_dir(framework, &framework.join("runtime/components/addon/mr-boss")).as_deref(),
        Some("runtime/components/addon/mr-boss")
    );
    assert_eq!(changed::relative_dir(root, &framework.join("runtime")), None);

    // Missing base (None) -> fails open to All
    assert!(matches!(
        changed::select(None, &dirs, None, &deps),
        changed::Selection::All(_)
    ));
}

#[test]
fn gate_and_catalog_and_upgrade_checks_enforce_all_invariants() {
    let dir = std::env::temp_dir().join(format!("moqui-journey-gate-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let needs = dir.join("needs");
    let desktop_dir = needs.join("journeys/journey-results-desktop");
    let upgrade_dir = needs.join("upgrade/upgrade-results");
    std::fs::create_dir_all(&desktop_dir).unwrap();
    std::fs::create_dir_all(&upgrade_dir).unwrap();

    let mut pass_report = RunReport {
        kind: "run".to_string(),
        ok: true,
        viewport: "desktop".to_string(),
        journeys: vec![JourneyOutcome {
            component: "example".to_string(),
            name: "Main/Flow".to_string(),
            viewport: "desktop".to_string(),
            ok: true,
            ..JourneyOutcome::default()
        }],
        ..RunReport::default()
    };
    write_report(&desktop_dir, &pass_report).unwrap();
    write_report(&upgrade_dir, &pass_report).unwrap();

    // Gate passes when both required artifacts exist under <needs>/<job>/<artifact>/report.json
    let gate_ok = GateArgs {
        require: vec!["journey-results-desktop".to_string(), "upgrade-results".to_string()],
        artifacts: Some(needs.clone()),
        catalogs: Vec::new(),
    };
    let mut lines = Vec::new();
    run_gate(&gate_ok, &mut |line| lines.push(line.to_string())).unwrap();
    assert!(lines.iter().any(|l| l.contains("Gate PASSED")), "{lines:?}");

    // CI unpacks an artifact with its paths as uploaded: the report is below it
    let phone = needs.join("journeys/journey-results-nested/journey-results");
    write_report(&phone, &pass_report).unwrap();
    assert_eq!(
        gate::resolve_artifact_report(&needs, "journey-results-nested").unwrap(),
        phone.join("report.json")
    );
    // two reports in one artifact: which one counts is not known
    write_report(&needs.join("journeys/journey-results-nested/other"), &pass_report).unwrap();
    let several = gate::resolve_artifact_report(&needs, "journey-results-nested").unwrap_err();
    assert!(several.contains("several reports"), "{several}");
    // a name is one below the root
    assert!(gate::resolve_artifact_report(&needs, desktop_dir.to_str().unwrap()).is_err());
    assert!(gate::resolve_artifact_report(&needs.join("upgrade"), "../journeys/journey-results-desktop").is_err());

    // Missing artifact fails the gate
    let gate_missing = GateArgs {
        require: vec!["journey-results-phone".to_string()],
        artifacts: Some(needs.clone()),
        catalogs: Vec::new(),
    };
    assert!(run_gate(&gate_missing, &mut |_| {}).is_err());

    // Failing report fails the gate
    pass_report.journeys[0].ok = false;
    pass_report.journeys[0]
        .errors
        .push("step 1: console.error: boom".to_string());
    pass_report.compute_ok();
    write_report(&desktop_dir, &pass_report).unwrap();
    assert!(run_gate(&gate_ok, &mut |_| {}).is_err());

    // Catalog check: missing file fails the gate, present file passes
    let journeys_dir = dir.join("comp/test/journeys");
    std::fs::create_dir_all(journeys_dir.join("Sales")).unwrap();
    std::fs::write(journeys_dir.join("Sales/Lead.journey.js"), "journey(() => {})").unwrap();
    let catalog = journeys_dir.join("catalog.txt");
    std::fs::write(
        &catalog,
        "# Core journeys\nSales/Lead\nSales/Missing\nSales/Flaky quarantine: tracked in #1\n",
    )
    .unwrap();
    let parsed = parse_catalog(&std::fs::read_to_string(&catalog).unwrap());
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[2].quarantine.as_deref(), Some("tracked in #1"));
    let missing = gate::missing_catalog_files(&catalog).unwrap();
    assert_eq!(missing.len(), 2);

    // Upgrade table check: recorded table with rows becoming empty fails
    let rec = vec![transcript::Block {
        number: 1,
        name: "open list".to_string(),
        lines: vec!["table \"Orders\" rows 5".to_string()],
    }];
    let obs_ok = vec![transcript::Block {
        number: 1,
        name: "open list".to_string(),
        lines: vec!["table \"Orders\" rows 5".to_string()],
    }];
    let obs_empty = vec![transcript::Block {
        number: 1,
        name: "open list".to_string(),
        lines: vec!["table \"Orders\" rows 0".to_string()],
    }];
    assert!(check_upgrade_tables(&rec, &obs_ok).is_empty());
    let upg_fails = check_upgrade_tables(&rec, &obs_empty);
    assert!(
        upg_fails
            .iter()
            .any(|f| f.contains("had 5 row(s)") && f.contains("now empty")),
        "{upg_fails:?}"
    );

    // Snapshot lookup
    let rt = dir.join("rt");
    std::fs::create_dir_all(rt.join("save/release-0.1.0")).unwrap();
    std::fs::create_dir_all(rt.join("save/release-0.2.0")).unwrap();
    std::fs::write(rt.join("save/release-0.1.0/moqui.dump"), b"old").unwrap();
    std::fs::write(rt.join("save/release-0.2.0/moqui.dump"), b"new").unwrap();
    assert_eq!(
        find_release_snapshot(&rt, "latest").unwrap(),
        rt.join("save/release-0.2.0/moqui.dump")
    );
    assert_eq!(
        find_release_snapshot(&rt, "0.1.0").unwrap(),
        rt.join("save/release-0.1.0/moqui.dump")
    );

    // the versions are compared as versions
    for later in ["release-0.10.0-rc.1", "release-0.10.0", "release-of-spring"] {
        std::fs::create_dir_all(rt.join("save").join(later)).unwrap();
        std::fs::write(rt.join("save").join(later).join("moqui.dump"), b"later").unwrap();
    }
    assert_eq!(
        find_release_snapshot(&rt, "latest").unwrap(),
        rt.join("save/release-0.10.0/moqui.dump")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn evaluate_against_recorded_catches_unexpected_error_and_golden_mismatches() {
    let dir = std::env::temp_dir().join(format!("moqui-journey-eval-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let jdir = dir.join("comp/test/journeys/Sales");
    std::fs::create_dir_all(&jdir).unwrap();
    let jfile = JourneyFile {
        component: "comp".to_string(),
        component_dir: dir.join("comp"),
        id: "Sales/Lead".to_string(),
        path: jdir.join("Lead.journey.js"),
        quarantined: None,
    };
    let mut kinds = BTreeMap::new();
    kinds.insert("document".to_string(), 1);
    let captured = CapturedRun {
        transcript: vec![transcript::Block {
            number: 1,
            name: "open".to_string(),
            lines: vec![
                "path /qapps/Sales".to_string(),
                "title Sales".to_string(),
                "console none".to_string(),
            ],
        }],
        layout: vec![layout::Step {
            number: 1,
            viewport: "desktop".to_string(),
            regions: vec![(
                "main".to_string(),
                layout::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 1280.0,
                    h: 1000.0,
                },
            )],
            elements: vec![layout::Element {
                key: "button \"New\"".to_string(),
                region: "main".to_string(),
                rect: layout::Rect {
                    x: 20.0,
                    y: 20.0,
                    w: 100.0,
                    h: 36.0,
                },
            }],
        }],
        loading: vec![loading::Step {
            number: 1,
            viewport: "desktop".to_string(),
            kinds,
            bytes: 20_000,
        }],
        ..CapturedRun::default()
    };
    write_recorded_files(&jfile, Viewport::Desktop, &captured).unwrap();

    // Clean re-run passes
    let ok = evaluate_against_recorded(&jfile, Viewport::Desktop, &captured);
    assert!(ok.ok, "{ok:?}");

    // A step the layout and loading files do not have fails, and so does a file that is not there
    let mut unrecorded = captured.clone();
    unrecorded.layout[0].number = 2;
    unrecorded.loading[0].number = 2;
    let failed = evaluate_against_recorded(&jfile, Viewport::Desktop, &unrecorded);
    assert!(!failed.ok);
    let told = failed
        .errors
        .iter()
        .filter(|error| error.contains("step 2 (desktop) is not recorded"));
    assert_eq!(told.count(), 2, "{:?}", failed.errors);
    let elsewhere = JourneyFile {
        path: jdir.join("Other.journey.js"),
        ..jfile.clone()
    };
    std::fs::copy(
        jfile.transcript_path(Viewport::Desktop),
        elsewhere.transcript_path(Viewport::Desktop),
    )
    .unwrap();
    assert!(!evaluate_against_recorded(&elsewhere, Viewport::Desktop, &captured).ok);

    // Unexpected error fails
    let mut with_err = captured.clone();
    with_err
        .errors
        .push("step 1: response: 500 Internal Server Error".to_string());
    let failed = evaluate_against_recorded(&jfile, Viewport::Desktop, &with_err);
    assert!(!failed.ok);
    assert!(failed
        .failure_lines()
        .iter()
        .any(|l| l.contains("500 Internal Server Error")));

    // Transcript change fails
    let mut changed_tx = captured.clone();
    changed_tx.transcript[0].lines[1] = "title Broken".to_string();
    let failed_tx = evaluate_against_recorded(&jfile, Viewport::Desktop, &changed_tx);
    assert!(!failed_tx.ok);
    assert!(!failed_tx.transcript_diffs.is_empty());

    // Significant layout change (element moves region) fails; minor move inside same region passes with note
    let mut moved_region = captured.clone();
    moved_region.layout[0].elements[0].region = "header".to_string();
    let failed_layout = evaluate_against_recorded(&jfile, Viewport::Desktop, &moved_region);
    assert!(!failed_layout.ok);
    assert!(!failed_layout.layout_significant.is_empty());

    let mut minor_move = captured.clone();
    minor_move.layout[0].elements[0].rect.x = 200.0;
    let ok_minor = evaluate_against_recorded(&jfile, Viewport::Desktop, &minor_move);
    assert!(ok_minor.ok);
    assert!(!ok_minor.layout_minor.is_empty());

    // Extra request or >10% byte bloat fails
    let mut extra_req = captured.clone();
    *extra_req.loading[0].kinds.entry("fetch".to_string()).or_insert(0) += 1;
    let failed_req = evaluate_against_recorded(&jfile, Viewport::Desktop, &extra_req);
    assert!(!failed_req.ok);
    assert!(!failed_req.loading_failures.is_empty());

    let mut byte_bloat = captured.clone();
    byte_bloat.loading[0].bytes = 25_000;
    let failed_bytes = evaluate_against_recorded(&jfile, Viewport::Desktop, &byte_bloat);
    assert!(!failed_bytes.ok);
    assert!(!failed_bytes.loading_failures.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parse_journey_args_supports_all_subcommands_and_rejects_bad_flags() {
    let args = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

    match parse_journey_args(&args(&[
        "run",
        "example",
        "--viewport",
        "desktop",
        "--runs",
        "3",
        "--out",
        "journey-results",
        "--changed",
    ]))
    .unwrap()
    {
        JourneyCommand::Run(r) => {
            assert_eq!(r.targets, vec!["example"]);
            assert_eq!(r.viewports, vec![Viewport::Desktop]);
            assert_eq!(r.runs, 3);
            assert!(r.changed);
        }
        other => panic!("unexpected {other:?}"),
    }

    match parse_journey_args(&args(&["record", "example", "Sales/Lead", "--no-prove"])).unwrap() {
        JourneyCommand::Record(r) => {
            assert_eq!(r.targets, vec!["example", "Sales/Lead"]);
            assert!(!r.prove);
        }
        other => panic!("unexpected {other:?}"),
    }

    match parse_journey_args(&args(&["gate", "--require", "a,b", "--artifacts", "/tmp/needs"])).unwrap() {
        JourneyCommand::Gate(g) => {
            assert_eq!(g.require, vec!["a", "b"]);
            assert_eq!(g.artifacts, Some(PathBuf::from("/tmp/needs")));
        }
        other => panic!("unexpected {other:?}"),
    }

    match parse_journey_args(&args(&["upgrade", "--from-release", "latest", "--out", "upg"])).unwrap() {
        JourneyCommand::Upgrade(u) => {
            assert_eq!(u.from_release.as_deref(), Some("latest"));
            assert_eq!(u.out, Some(PathBuf::from("upg")));
        }
        other => panic!("unexpected {other:?}"),
    }

    assert!(parse_journey_args(&args(&[])).is_err());
    assert!(parse_journey_args(&args(&["bogus"])).is_err());
    assert!(parse_journey_args(&args(&["record"])).is_err());
    assert!(parse_journey_args(&args(&["run", "--viewport", "tablet"])).is_err());
    assert!(parse_journey_args(&args(&["run", "--runs", "0"])).is_err());
    assert!(crate::usage::command_help("journey").is_some());
}

#[test]
fn journeys_share_the_server_their_components_declare() {
    let dir = std::env::temp_dir().join(format!("moqui-journey-server-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let journey = |component: &str, suite: Option<&str>| {
        let component_dir = dir.join(component);
        std::fs::create_dir_all(component_dir.join("test/client")).unwrap();
        if let Some(suite) = suite {
            std::fs::write(component_dir.join("test/client/suite.js"), suite).unwrap();
        }
        JourneyFile {
            component: component.to_string(),
            path: component_dir.join("test/journeys/Main/Flow.journey.js"),
            component_dir,
            id: "Main/Flow".to_string(),
            quarantined: None,
        }
    };
    let one = journey("one", Some(r#"suite(["A"], { server: { specs: ["OneFixtures"] } })"#));
    let two = journey("two", Some(r#"suite(["A"], { server: { specs: ["TwoFixtures"] } })"#));
    let none = journey("none", None);
    let broken = journey("broken", Some("suite(["));
    assert!(find_declared_server(std::slice::from_ref(&none)).unwrap().is_none());
    let shared = find_declared_server(&[none, one, two]).unwrap().unwrap();
    assert_eq!(shared.components, ["one", "two"]);
    assert_eq!(shared.specs, ["OneFixtures", "TwoFixtures"]);
    // a suite that cannot be read is told, not passed over
    assert!(find_declared_server(&[broken]).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
