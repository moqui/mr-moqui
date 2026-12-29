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

use super::{action, action_script, artwork, artwork_to_ask, fetch_artwork, state, MediaInfo, TEXT_MAX};

#[test]
fn actions_are_start_update_stop_only() {
    assert_eq!(action("start"), Ok("start"));
    assert_eq!(action("update"), Ok("update"));
    assert_eq!(action("stop"), Ok("stop"));
    assert!(action("play").is_err());
    assert!(action("").is_err());
}

#[test]
fn artwork_is_https_with_a_host_only() {
    assert_eq!(
        artwork(Some("https://img.example.com/a.jpg")).as_deref(),
        Some("https://img.example.com/a.jpg")
    );
    assert_eq!(artwork(Some("http://img.example.com/a.jpg")), None);
    assert_eq!(artwork(Some("https://user:pw@img.example.com/a.jpg")), None);
    assert_eq!(artwork(Some("file:///data/a.jpg")), None);
    assert_eq!(artwork(Some("javascript:alert(1)")), None);
    assert_eq!(artwork(Some("")), None);
    assert_eq!(artwork(None), None);
    assert_eq!(
        artwork(Some(&format!("https://example.com/{}", "a".repeat(3000)))),
        None
    );
}

/// A picture of the account's server is named by its path, whether the page wrote that or the whole address.
#[test]
fn artwork_of_the_account_s_server_is_a_path() {
    let own = Some("/apps/mediaFile?mediaFileId=1&size=960");
    assert_eq!(artwork(own).as_deref(), own);
    let whole = "http://moqui-app.localhost/apps/mediaFile?mediaFileId=1&size=960#x";
    assert_eq!(artwork(Some(whole)).as_deref(), own);
    for other in [
        "//img.example.com/a.jpg",
        "/__moqui-app/page",
        "http://moqui-shell.localhost/a.jpg",
    ] {
        assert_eq!(artwork(Some(other)), None, "{other}");
    }

    let playing = |path: &str| {
        state(&MediaInfo {
            artwork_url: Some(path.to_string()),
            ..Default::default()
        })
    };
    let mut last = None;
    let mut asks = |action: &str, path: &str| artwork_to_ask(&mut last, action, &playing(path)).is_some();
    assert!(asks("start", "/a") && !asks("update", "/a") && asks("update", "/b"));
    assert!(asks("start", "/b") && !asks("stop", "/b") && !asks("start", "https://img.example.com/a.jpg"));
}

/// It is asked for with the account's key, again while the server draws it, and only a picture is taken.
#[test]
fn artwork_comes_with_the_account_s_key() {
    use std::io::{BufRead as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let answers = [
            "503 Busy\r\nContent-Type: application/json",
            "200 OK\r\nContent-Type: image/jpeg",
            "200 OK\r\nContent-Type: text/html",
        ];
        answers.map(|answer| {
            let (mut stream, _) = listener.accept().unwrap();
            let head: Vec<String> = std::io::BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .map(|line| line.to_ascii_lowercase())
                .collect();
            let whole = format!("HTTP/1.1 {answer}\r\nContent-Length: 4\r\nConnection: close\r\n\r\nJPEG");
            stream.write_all(whole.as_bytes()).unwrap();
            head.contains(&"login_key: the-key".to_string())
        })
    });
    let proxy = moqui_client::proxy::Proxy::new().unwrap();
    let ask = || fetch_artwork(&proxy, &base, Some("the-key"), "/a?size=960", std::time::Duration::ZERO);
    assert_eq!(ask().unwrap(), b"JPEG");
    assert!(ask().is_err());
    assert_eq!(server.join().unwrap(), [true; 3]);
}

#[test]
fn state_clips_texts_and_drops_bad_numbers() {
    let info = MediaInfo {
        title: Some(format!("A\ntitle {}", "x".repeat(400))),
        artist: Some("   ".to_string()),
        artwork_url: Some("http://example.com/a.jpg".to_string()),
        playing: Some(true),
        position: Some(f64::NAN),
        duration: Some(-3.0),
        rate: Some(2.5),
        ..Default::default()
    };
    let checked = state(&info);
    let title = checked.title.unwrap();
    assert!(title.starts_with("A title"));
    assert_eq!(title.chars().count(), TEXT_MAX);
    assert_eq!(checked.artist, None);
    assert_eq!(checked.artwork_url, None);
    assert_eq!(checked.playing, Some(true));
    assert_eq!(checked.position, None);
    assert_eq!(checked.duration, None);
    assert_eq!(checked.rate, Some(2.5));
    assert_eq!(
        state(&MediaInfo {
            rate: Some(0.0),
            ..Default::default()
        })
        .rate,
        None
    );
    assert_eq!(
        state(&MediaInfo {
            rate: Some(99.0),
            ..Default::default()
        })
        .rate,
        Some(16.0)
    );
}

#[test]
fn state_serializes_only_what_is_given() {
    let json = serde_json::to_string(&state(&MediaInfo {
        playing: Some(false),
        position: Some(12.5),
        ..Default::default()
    }))
    .unwrap();
    assert_eq!(json, r#"{"playing":false,"position":12.5}"#);
}

#[test]
fn page_actions_are_known_ones_with_json_arguments() {
    assert_eq!(
        action_script("pause", None).unwrap(),
        r#"window.__moquiMediaAction && window.__moquiMediaAction({"action":"pause","position":null})"#
    );
    assert!(action_script("seekto", Some(42.0))
        .unwrap()
        .contains(r#""position":42.0"#));
    assert!(action_script("seekto", Some(f64::INFINITY))
        .unwrap()
        .contains(r#""position":null"#));
    assert_eq!(action_script("alert(1)", None), None);
    // a list's Next and Previous (the notification's buttons when the page has a next or a previous item)
    assert!(action_script("nexttrack", None)
        .unwrap()
        .contains(r#""action":"nexttrack""#));
    assert!(action_script("previoustrack", None)
        .unwrap()
        .contains(r#""action":"previoustrack""#));
}

#[test]
fn a_list_gives_next_and_previous_only_when_the_page_says_so() {
    let json = serde_json::to_string(&state(&MediaInfo {
        has_next: Some(true),
        has_previous: Some(false),
        ..Default::default()
    }))
    .unwrap();
    assert_eq!(json, r#"{"hasNext":true}"#);
    let given: MediaInfo = serde_json::from_str(r#"{"hasNext":true,"hasPrevious":true}"#).unwrap();
    let checked = state(&given);
    assert!(checked.has_next && checked.has_previous);
    assert!(!state(&MediaInfo::default()).has_next);
}

#[test]
fn a_video_gives_its_aspect_clamped_and_only_with_video() {
    let wide = state(&MediaInfo {
        video: Some(true),
        aspect: Some(16.0 / 9.0),
        ..Default::default()
    });
    assert!(wide.video);
    assert_eq!(wide.aspect, Some(16.0 / 9.0));
    let json = serde_json::to_string(&wide).unwrap();
    assert!(json.contains(r#""video":true"#) && json.contains(r#""aspect":1.7"#));
    // a Short: 9:16 is in the limits; a strip is clamped; a bad number is dropped
    let narrow = |a: f64| {
        state(&MediaInfo {
            video: Some(true),
            aspect: Some(a),
            ..Default::default()
        })
        .aspect
    };
    assert_eq!(narrow(9.0 / 16.0), Some(9.0 / 16.0));
    assert_eq!(narrow(10.0), Some(super::ASPECT_MAX));
    assert_eq!(narrow(0.1), Some(super::ASPECT_MIN));
    assert_eq!(narrow(f64::NAN), None);
    // sound only: no aspect, and nothing in the JSON
    let sound = state(&MediaInfo {
        aspect: Some(1.5),
        ..Default::default()
    });
    assert!(!sound.video && sound.aspect.is_none());
    assert_eq!(serde_json::to_string(&sound).unwrap(), "{}");
    // the page hears the small window come and go
    assert!(action_script("pipenter", None)
        .unwrap()
        .contains(r#""action":"pipenter""#));
    assert!(action_script("pipexit", None).is_some());
}

#[test]
fn relay_ranges_are_bounded() {
    use super::{bounded_range, Range, RELAY_CHUNK};
    let start = Range::From(0, RELAY_CHUNK - 1);
    assert_eq!(bounded_range(None), start);
    assert_eq!(
        bounded_range(Some("bytes=100-")),
        Range::From(100, 100 + RELAY_CHUNK - 1)
    );
    assert_eq!(bounded_range(Some("bytes=100-199")), Range::From(100, 199));
    assert_eq!(bounded_range(Some("bytes=0-99999999")), start);
    // a suffix range (the end of a file, where an MP4 can keep its index) asks for the end, bounded
    assert_eq!(bounded_range(Some("bytes=-500")), Range::Last(500));
    assert_eq!(bounded_range(Some("bytes=-99999999")), Range::Last(RELAY_CHUNK));
    assert_eq!(bounded_range(Some("bytes=-0")), start);
    assert_eq!(bounded_range(Some("bytes=0-1,5-9")), start);
    assert_eq!(bounded_range(Some("bytes=9-3")), start);
    assert_eq!(bounded_range(Some("items=1-2")), start);
    assert_eq!(Range::From(100, 199).header(), "bytes=100-199");
    assert_eq!(Range::From(100, 199).most(), 100);
    assert_eq!(Range::Last(500).header(), "bytes=-500");
    assert_eq!(Range::Last(500).most(), 500);
}

#[test]
fn the_relay_hands_on_media_only() {
    use super::media_type;
    for given in [
        "audio/mpeg",
        "video/mp4; codecs=avc1",
        "Video/MP2T",
        "application/vnd.apple.mpegurl",
        "application/dash+xml",
    ] {
        assert!(media_type(Some(given)), "{given}");
    }
    for given in [
        "text/html",
        "application/json",
        "application/octet-stream",
        "image/png",
        "",
    ] {
        assert!(!media_type(Some(given)), "{given}");
    }
    assert!(!media_type(None));
}

#[test]
fn relay_targets_are_on_the_accounts_media_hosts() {
    use super::relay_target;
    let url = "https%3A%2F%2Frr1.media.example.com%2Fplay%3Fid%3D1";
    let account = vec!["*.example.com".to_string()];
    let target = relay_target(&format!("url={url}"), &account).unwrap();
    assert_eq!(target.as_str(), "https://rr1.media.example.com/play?id=1");
    assert!(relay_target(&format!("url={url}"), &["other.org".to_string()]).is_err());
    // a host the page names goes nowhere: the list is the account's
    assert!(relay_target(
        &format!("url={url}&hosts=rr1.media.example.com"),
        &["other.org".to_string()]
    )
    .is_err());
    assert!(relay_target("url=http%3A%2F%2Frr1.example.com%2F", &account).is_err());
    assert!(relay_target("url=https%3A%2F%2F10.0.0.1%2F", &account).is_err());
    assert!(relay_target("hosts=*.example.com", &account).is_err());
}
