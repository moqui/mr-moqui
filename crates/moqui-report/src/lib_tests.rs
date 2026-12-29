use super::*;

/// HL-016: a child's frames taken out of its result are the frames the copy gave, and comparing them with the
/// previous period gives the same result; the rest of the child's result is left for the parent.
#[test]
fn taking_a_childs_frames_gives_what_copying_them_did() {
    let rows = |offset: i64| {
        (0..50)
            .map(|n| {
                BTreeMap::from([
                    ("time".to_string(), json!(1_700_000_000_000_i64 + n * 60_000 + offset)),
                    ("service".to_string(), json!(format!("svc-{}", n % 4))),
                    ("value".to_string(), json!(n as f64 * 1.5)),
                ])
            })
            .collect::<Vec<_>>()
    };
    let child = |offset: i64| {
        let frames = vec![
            frame::Frame::from_rows(&rows(offset)),
            frame::Frame::from_rows(&rows(offset + 7)),
        ];
        json!({"frames":frames,"notices":[{"level":"info","message":"kept"}],"inspection":[],"range":{}})
    };
    let copied = |result: &Json| {
        result["frames"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|frame| serde_json::from_value::<frame::Frame>(frame.clone()).map_err(fail))
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    let (mut current, mut previous) = (child(0), child(-3_600_000));
    let (current_copy, previous_copy) = (copied(&current), copied(&previous));
    let (current_taken, previous_taken) = (take_frames(&mut current).unwrap(), take_frames(&mut previous).unwrap());
    assert_eq!(current_taken, current_copy);
    assert_eq!(previous_taken, previous_copy);
    assert_eq!(current["notices"][0]["message"], "kept", "the rest of the result stays");
    let keys = ["time".to_string()];
    assert_eq!(
        frame::compare_previous(current_taken, previous_taken, 3_600_000, Some(&keys)).unwrap(),
        frame::compare_previous(current_copy, previous_copy, 3_600_000, Some(&keys)).unwrap()
    );
    // a result with no frames, or not an object, gives none
    assert!(take_frames(&mut json!({"notices":[]})).unwrap().is_empty());
    assert!(take_frames(&mut json!(5)).unwrap().is_empty());
}

#[test]
fn unit_fields_take_the_unit_from_the_row_or_the_documents() {
    let field = |name: &str, values: Json, config: Json| frame::Field {
        name: name.into(),
        kind: "number".into(),
        unit: config["unit"].as_str().map(str::to_string),
        labels: BTreeMap::new(),
        config: config.as_object().unwrap().clone().into_iter().collect(),
        values: values.as_array().unwrap().clone(),
    };
    let amount = || json!({"unit":"USD","unitField":"currencyUomId","decimals":2});
    // One currency in the column: the field's unit.
    let mut one = frame::Frame {
        fields: vec![
            field("total", json!([1, 2]), amount()),
            field("currencyUomId", json!(["EUR", "EUR"]), json!({})),
        ],
    };
    apply_unit_fields(&mut one, |_| panic!("the column is in the frame"));
    assert_eq!(one.fields[0].unit.as_deref(), Some("EUR"));
    assert_eq!(one.fields[0].config["unit"], "EUR");
    // Several: one unit per row.
    let mut mixed = frame::Frame {
        fields: vec![
            field("total", json!([1, 2]), amount()),
            field("currencyUomId", json!(["EUR", "JPY"]), json!({})),
        ],
    };
    apply_unit_fields(&mut mixed, |_| None);
    assert_eq!(mixed.fields[0].config["units"], json!(["EUR", "JPY"]));
    // An aggregation without the column asks once per unit field.
    let mut asked = 0;
    let mut summed = frame::Frame {
        fields: vec![
            field("sales", json!([3]), amount()),
            field("cost", json!([1]), amount()),
        ],
    };
    apply_unit_fields(&mut summed, |name| {
        asked += 1;
        assert_eq!(name, "currencyUomId");
        Some(vec!["GBP".into()])
    });
    assert_eq!(asked, 1);
    assert_eq!(summed.fields[1].unit.as_deref(), Some("GBP"));
    // Several currencies summed: no unit, rather than a wrong one.
    let mut across = frame::Frame {
        fields: vec![field("sales", json!([3]), amount())],
    };
    apply_unit_fields(&mut across, |_| Some(vec!["EUR".into(), "USD".into()]));
    assert!(across.fields[0].unit.is_none() && !across.fields[0].config.contains_key("unit"));
    assert_eq!(across.fields[0].config["unitMixed"], json!(["EUR", "USD"]));
    // Nothing known: the fallback stays.
    let mut unknown = frame::Frame {
        fields: vec![field("sales", json!([3]), amount())],
    };
    apply_unit_fields(&mut unknown, |_| None);
    assert_eq!(unknown.fields[0].unit.as_deref(), Some("USD"));
}
#[test]
fn footer_totals_cover_rows_a_limit_hides() {
    let frame = frame::Frame::from_rows(&[
        BTreeMap::from([("name".into(), json!("a")), ("hits".into(), json!(5))]),
        BTreeMap::from([("name".into(), json!("b")), ("hits".into(), json!(3))]),
        BTreeMap::from([("name".into(), json!("c")), ("hits".into(), json!(2))]),
    ]);
    let options = json!({"totals":["sum","max","bogus","sum"],"transformations":[{"type":"sort","field":"hits","descending":true},{"type":"limit","count":1}]});
    assert_eq!(total_calculations(&options), vec!["sum".to_owned(), "max".to_owned()]);
    let (frames, _) = apply_transformations(vec![frame.clone()], &options).unwrap();
    let hits = frames[0].fields.iter().find(|field| field.name == "hits").unwrap();
    assert_eq!(hits.values, vec![json!(5)]);
    assert_eq!(hits.config["totals"], json!({"sum":10.0,"max":5.0}));
    assert!(!frames[0]
        .fields
        .iter()
        .find(|field| field.name == "name")
        .unwrap()
        .config
        .contains_key("totals"));
    let (plain, _) = apply_transformations(vec![frame], &json!({})).unwrap();
    assert!(plain[0].fields.iter().all(|field| !field.config.contains_key("totals")));
}
#[test]
fn subtotals_preserve_filter_scope_and_native_metric_calculation() {
    let mut aggs = json!({"region":{"terms":{"field":"region"},"aggs":{"paid":{"filter":{"term":{"status":"paid"}},"aggs":{"product":{"terms":{"field":"product"},"aggs":{"average":{"avg":{"field":"amount"}}}}}}}}});
    add_subtotal_metrics(&mut aggs).unwrap();
    assert_eq!(
        aggs["region"]["aggs"]["paid"]["aggs"]["average"]["avg"]["field"],
        "amount"
    );
    assert_eq!(aggs["paid"]["filter"]["term"]["status"], "paid");
    assert!(aggs["paid"]["aggs"].get("product").is_none());
    assert!(
        aggs.get("average").is_none(),
        "a filtered metric may not become an unfiltered total"
    );
}
#[test]
fn malformed_query_json_is_an_error_not_a_panic() {
    let ec = moqui_core::context::ExecutionContextFactory::test_context();
    let _entered = ec.enter();
    let result = execute_query(&ec, &json!({"queries":[1,"text",null]})).unwrap();
    let notices = result["notices"].as_array().unwrap();
    assert_eq!(notices.len(), 3, "{result}");
    assert!(notices
        .iter()
        .all(|notice| notice["level"] == "error" && notice["complete"] == false));
    assert!(execute_query(&ec, &json!(5)).is_err());
    if let Ok(result) = execute_query(&ec, &json!({"comparePrevious":true,"queries":[1]})) {
        assert!(
            result["notices"].as_array().is_some_and(|notices| !notices.is_empty()),
            "{result}"
        );
    }
    assert!(documents(&ec, &json!([1])).is_err());
    let range = json!({"from":"2026-01-01T00:00:00Z","thru":"2026-01-02T00:00:00Z"});
    for mut query in [
        json!({"aggregations":[{"id":"time","type":"date_histogram","role":"x-axis","params":5}]}),
        json!({"aggs":{"time":{"date_histogram":"5m"}}}),
    ] {
        assert!(
            normalize_intervals(&mut query, &range, &mut Vec::new()).is_err(),
            "{query}"
        );
    }
    let mut absent = json!({"aggregations":[{"id":"time","type":"date_histogram","role":"x-axis"}]});
    normalize_intervals(&mut absent, &range, &mut Vec::new()).unwrap();
    assert_eq!(absent["aggregations"][0]["params"]["drop_partial"], true);
    let service = ServiceInfo {
        name: "org.moqui.report.ReportServices.import#Definitions",
        service_type: "rust",
        location: "test",
        method: "",
    };
    let bundle = output(json!({"bundle":{"definitions":[1]}}));
    assert!(definitions::import_definitions(&ec, &service, &bundle)
        .unwrap_err()
        .message()
        .contains("must be an object"));
}
#[test]
fn one_bad_panel_or_variable_leaves_the_others_rendered() {
    let ec = moqui_core::context::ExecutionContextFactory::test_context();
    let _entered = ec.enter();
    let definition = json!({"id":"tolerant","title":"Tolerant","body":{
        "variables":[{"name":"service","kind":"query","datasetId":"otel_spans","field":"service.name"}],
        "panels":{
            "notes":{"visualization":"text","text":"Still here"},
            "scalar":5,
            "shifted":{"visualization":"table","time":{"shift":"sideways"},"queries":[{"datasetId":"otel_spans"}]},
            "window":{"visualization":"table","time":{"from":"yesterday-ish"},"queries":[{"datasetId":"otel_spans"}]},
            "library":{"panelRef":"no-such-library-panel"},
            "pill":{"visualization":"table","queries":[{"datasetId":"otel_spans"}]}
        },
        "layout":{"type":"autoGrid","items":[{"panelId":"notes"},{"panelId":"pill"}]}}});
    let rendered = dashboard_frames_filtered(
        &ec,
        &definition,
        &json!({}),
        "now-1h",
        "now",
        &json!([{"field":{"name":"service.name","op":"no-such-op"}}]),
    )
    .unwrap();
    let panels = rendered["panels"].as_object().unwrap();
    assert_eq!(panels.len(), 6, "{rendered}");
    assert_eq!(panels["notes"]["text"], "Still here");
    assert!(panels["notes"]["notices"].as_array().unwrap().is_empty());
    for id in ["scalar", "shifted", "window", "library", "pill"] {
        assert_eq!(panels[id]["notices"][0]["level"], "error", "{id}: {}", panels[id]);
        assert_eq!(panels[id]["notices"][0]["complete"], false, "{id}");
    }
    assert!(
        rendered["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|notice| notice["code"] == "variable_error" && notice["variable"] == "service"),
        "{rendered}"
    );
    assert!(rendered["variableValues"]["service"].is_null());
}
#[test]
fn native_boundary_preserves_nanoseconds_as_decimal_text() {
    let result = output(json!({"hits":[{"start_nano":1_800_000_000_000_000_001_i64,"count":3}]}));
    let result = input(&result);
    assert_eq!(result["hits"][0]["start_nano"], "1800000000000000001");
    assert_eq!(result["hits"][0]["count"], 3);
}

/// The native services register at the report, schedule and monitor locations the service files name, and at no
/// other.
#[test]
fn the_services_register_at_the_locations_the_service_files_name() {
    let mut registry = moqui_core::native::NativeRegistry::default();
    register(&mut registry).unwrap();
    crate::monitor::register(&mut registry).unwrap();
    crate::browser::register(&mut registry).unwrap();
    crate::regression::register(&mut registry).unwrap();
    crate::incident::register(&mut registry).unwrap();
    crate::recovery::register(&mut registry).unwrap();
    crate::settings::register(&mut registry).unwrap();
    crate::schedule::register(&mut registry).unwrap();
    crate::delivery::register(&mut registry).unwrap();
    crate::alert_delivery::register(&mut registry).unwrap();
    let registered = registry.service_locations();
    let dir = moqui_core::context::framework_dir().join("service/org/moqui");
    let mut named = Vec::new();
    for file in ["report/ReportServices.xml", "monitor/MonitorServices.xml"] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        named.extend(
            text.split("location=\"")
                .skip(1)
                .filter_map(|rest| rest.split_once('"').map(|(location, _)| location.to_string()))
                .filter(|location| {
                    [
                        "moqui_core::report::",
                        "moqui_core::report_schedule::",
                        "moqui_core::report_delivery::",
                        "moqui_core::report_alert::",
                        "moqui_core::monitor::",
                    ]
                    .iter()
                    .any(|prefix| location.starts_with(prefix))
                }),
        );
    }
    named.sort_unstable();
    named.dedup();
    assert_eq!(registered, named);
}

/// PR-8: a dataset with minGroupCount returns each group of fewer people suppressed, at every level, with its key and no
/// count or value under it; the larger groups and their own small groups are kept. Many records of one person are a small
/// group, and so are those of nobody (no count of people).
#[test]
fn groups_below_min_group_count_are_suppressed() {
    let mut result = match moqui_lib::json::from_json(&json!({
        "task": {"buckets": [
            {"key": "FindRoute", "doc_count": 120, PEOPLE: 9, "ok": {"doc_count": 114, PEOPLE: 9},
             "reason": {"buckets": [{"key": "no_route", "doc_count": 40, PEOPLE: 4, "attempts": {"value": 40}},
                                    {"key": "offline", "doc_count": 6, PEOPLE: 5, "attempts": {"value": 6}}]}},
            {"key": "Lookup", "doc_count": 300, PEOPLE: 1, "ok": {"doc_count": 3, PEOPLE: 1},
             "reason": {"buckets": [{"key": "", "doc_count": 3, PEOPLE: 1}]}}
        ]},
        "failed": {"doc_count": 20, "attempts": {"value": 20}}
    })) {
        Value::Map(map) => map,
        _ => unreachable!(),
    };
    assert_eq!(suppress_small_groups(&mut result, 5), 3);
    let result = moqui_lib::json::to_json(&Value::Map(result));
    let tasks = &result["task"]["buckets"];
    assert_eq!(tasks[0]["doc_count"], 120);
    assert_eq!(tasks[0]["ok"], json!({"doc_count": 114}), "the count of people is taken out");
    assert_eq!(
        tasks[0]["reason"]["buckets"][0],
        json!({"key": "no_route", "doc_count": null, "suppressed": true})
    );
    assert_eq!(tasks[0]["reason"]["buckets"][1]["attempts"]["value"], 6);
    assert_eq!(
        tasks[1],
        json!({"key": "Lookup", "doc_count": null, "suppressed": true})
    );
    assert_eq!(result["failed"], json!({"doc_count": null, "suppressed": true}));
}

/// Each group of a query counts its people, at every level; a group for each person, visit or browser is refused.
#[test]
fn each_group_counts_its_people_and_none_is_a_persons() {
    let aggs = |field: &str| {
        search::Agg::map_from_value(&moqui_lib::json::from_json(&json!({
            "task": {"terms": {"field": "moqui.attempt.task"},
                     "aggs": {"by": {"terms": {"field": field}}, "median": {"avg": {"field": "duration_nano"}}}}
        })))
        .unwrap()
    };
    let mut counted = aggs("service.version");
    count_people(&mut counted, USER);
    let task = counted["task"].sub_aggs().unwrap();
    for group in [task, task["by"].sub_aggs().unwrap()] {
        assert_eq!(group[PEOPLE], search::Agg::CountDistinct { field: USER.into() });
    }
    assert!(!groups_by_person(&aggs("service.version"), USER));
    for field in [USER, "moqui.visit.id", "moqui.deletion.id"] {
        assert!(groups_by_person(&aggs(field), USER), "{field}");
    }
    assert!(groups_by_person(&aggs("actorKey"), "actorKey"));
}

#[test]
fn min_group_count_is_a_whole_number_or_the_client_setting() {
    let read = |body: serde_json::Value, setting: u64| min_group_count(&body, &|| setting);
    assert_eq!(read(json!({}), 20).unwrap(), 0);
    assert_eq!(read(json!({"minGroupCount": 5}), 20).unwrap(), 5);
    assert_eq!(
        read(json!({"minGroupCount": SMALL_GROUP}), 20).unwrap(),
        20,
        "the conf's"
    );
    assert!(read(json!({"minGroupCount": "five"}), 20).is_err());
    assert!(read(json!({"minGroupCount": -1}), 20).is_err());
}
