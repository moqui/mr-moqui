use super::*;

#[test]
fn endpoint_needs_a_ws_url_from_the_settings() {
    let none = |_: &str| String::new();
    assert_eq!(endpoint(&none), Err("notConfigured"));
    let https = |name: &str| {
        if name == "calls/agent@url" {
            "https://x/bridge".to_string()
        } else {
            String::new()
        }
    };
    assert_eq!(endpoint(&https), Err("badUrl"));
    let plain = |name: &str| match name {
        "calls/agent@url" => " ws://127.0.0.1:8096/bridge ".to_string(),
        "calls/agent@token" => "abc".to_string(),
        _ => String::new(),
    };
    assert_eq!(
        endpoint(&plain),
        Ok(("ws://127.0.0.1:8096/bridge".to_string(), Some("Bearer abc".to_string())))
    );
}

#[test]
fn endpoint_reads_the_token_file() {
    let dir = std::env::temp_dir().join(format!("moqui-agent-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("token");
    std::fs::write(&file, "secret\n").unwrap();
    let path = file.to_string_lossy().to_string();
    let settings = move |name: &str| match name {
        "calls/agent@url" => "ws://127.0.0.1:1/bridge".to_string(),
        "calls/agent@token-file" => path.clone(),
        _ => String::new(),
    };
    assert_eq!(endpoint(&settings).unwrap().1.as_deref(), Some("Bearer secret"));
    let missing = |name: &str| match name {
        "calls/agent@url" => "ws://127.0.0.1:1/bridge".to_string(),
        "calls/agent@token-file" => "/nonexistent/moqui-agent-token".to_string(),
        _ => String::new(),
    };
    assert_eq!(endpoint(&missing), Err("tokenUnreadable"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn pcm_messages_round_trip_with_the_leg_byte() {
    let pcm = [0i16, 1, -1, i16::MAX, i16::MIN];
    let bytes = pcm_message(&pcm);
    assert_eq!(bytes[0], 0);
    assert_eq!(bytes.len(), 1 + pcm.len() * 2);
    assert_eq!(message_pcm(&bytes), pcm);
    assert!(message_pcm(&[]).is_empty());
}

#[test]
fn a_clear_moves_the_worker_clock_to_what_was_played() {
    let mut clock = Clock {
        received: 100,
        pushed: 100,
        shift: 0,
    };
    assert_eq!(clock.played_ms(500.0), 500.0);
    // 40 frames held here and in the source are dropped: the worker's next frame (100) plays as frame 60
    clock.cleared(60);
    assert_eq!(clock.pushed, 60);
    assert_eq!(clock.shift, -40);
    assert_eq!(clock.played_ms(2000.0), 1200.0);
}

#[test]
fn mouth_shapes_move_to_the_played_clock() {
    let clock = Clock {
        received: 10,
        pushed: 12,
        shift: 2,
    };
    let mut event = json!({"type": "say.visemes", "from_ms": 100.0, "cues": [[100.0, "A"], [180.5, "B"]]});
    to_played(&mut event, &clock);
    assert_eq!(event["from_ms"], json!(140.0));
    assert_eq!(event["cues"], json!([[140.0, "A"], [220.5, "B"]]));
}
