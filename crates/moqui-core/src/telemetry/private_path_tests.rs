use super::*;

fn paths() -> PrivatePaths {
    PrivatePaths::from_conf(
        r#"<moqui-conf><telemetry><private-path path="/apps/village"/><private-path path="/threestatic/"/>
        <private-path path=" / "/></telemetry></moqui-conf>"#,
    )
}

#[test]
fn a_private_path_is_matched_by_whole_segments_under_every_render_mount() {
    let paths = paths();
    assert_eq!(
        paths.list().collect::<Vec<_>>(),
        ["/apps/village", "/threestatic"],
        "a path that names nothing is left out"
    );
    for path in [
        "/apps/village",
        "/qapps/village",
        "/qapps/village/Town?room=store#x",
        "/apps/village.qvt",
        "/qapps//village/",
        "/apps/%76illage/Map",
        "/menuData/qapps/village/Town",
        "/threestatic/js/hud.mjs",
        "https://town.example/qapps/village/Town",
        "//town.example/apps/village",
    ] {
        assert!(paths.matches(path), "{path}");
        assert!(paths.names(path), "{path}");
    }
    for path in [
        "",
        "/",
        "/apps",
        "/apps/villages",
        "/apps/village-old",
        "/apps/orders/village",
        "/village",
        "/myapps/village",
        "/qapps/orders?back=/qapps/village",
        "https://village.example/apps",
        "/threestatics/a.js",
    ] {
        assert!(!paths.matches(path), "{path}");
    }
    assert!(!PrivatePaths::default().matches("/apps/village"));
    assert_eq!(PrivatePaths::from_conf("<moqui-conf/>"), PrivatePaths::default());
}

#[test]
fn a_private_path_is_found_in_a_message_and_a_stack() {
    let paths = paths();
    for text in [
        "TypeError: x is null\n    at walk (https://town.example/threestatic/js/town.mjs:12:5)",
        "GET /qapps/village",
        "could not load \"/apps/village.qvt\".",
        "asked for /menuData/qapps/village/Town?x=1",
    ] {
        assert!(paths.names(text), "{text}");
    }
    for text in [
        "at open (https://town.example/js/WebrootVue.qvt.js:1:2)",
        "GET /apps/villages",
        "the village is closed",
        "component://mr-three/screen/village.xml",
    ] {
        assert!(!paths.names(text), "{text}");
    }
    let nested = Value::List(vec![Value::I64(1), Value::string("/qapps/village/Town")]);
    assert!(paths.named_in(&nested));
    assert!(!paths.named_in(&Value::string("/qapps/orders")));
}

/// A component adds its own private paths beside those of the others; the same path twice is one.
#[test]
fn each_component_adds_its_private_paths() {
    let conf = |text: &str| MNode::parse_text("moqui-conf", text).unwrap();
    let base = conf(r#"<moqui-conf><telemetry enabled="true"/></moqui-conf>"#);
    for path in ["/apps/village", "/apps/diary", "/apps/village"] {
        let over = format!(r#"<moqui-conf><telemetry><private-path path="{path}"/></telemetry></moqui-conf>"#);
        crate::context::merge_conf(&base, &conf(&over));
    }
    let telemetry = base.first_named("telemetry").unwrap();
    assert_eq!(telemetry.attribute("enabled").as_deref(), Some("true"));
    assert_eq!(
        PrivatePaths::of(&base).list().collect::<Vec<_>>(),
        ["/apps/village", "/apps/diary"]
    );
}
