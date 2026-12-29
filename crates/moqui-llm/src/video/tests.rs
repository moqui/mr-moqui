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

//! Making videos: what may be asked for, the file the frames go to, and the call kept, with the fake engine.

use super::*;
use crate::imagine::tests::{finishes, user};

const CONF: &str = r#"<moqui-conf><llm-facade enabled="true" default-timeout="30">
    <endpoint id="local" protocol="local" url="" local="true"/>
    <endpoint id="away" protocol="chat-completions" url="http://127.0.0.1:9/v1" allow-insecure="true"/>
    <model id="small" endpoint="local" name="fake:video"/>
    <model id="large" endpoint="local" name="fake:video"><api-config>{"max_pixels": 901120}</api-config></model>
    <model id="broken" endpoint="local" name="fake:video"><api-config>{"fail": true}</api-config></model>
    <model id="away-video" endpoint="away" name="m"/>
    BINDING
    <limits user-daily-tokens="5000"/>
</llm-facade></moqui-conf>"#;

pub(super) fn media_is_there(_parameters: &Parameters, _facade: &EntityFacade) -> Result<Parameters, Error> {
    let yes = ["found", "tags"].map(|name| (name.to_string(), Value::Bool(true)));
    let status = Value::Map(yes.into_iter().collect());
    Ok(BTreeMap::from([("status".to_string(), status)]))
}

fn test_factory(model: &str) -> (ExecutionContext, EntityFacade) {
    moqui_core::script::clear_context_stack();
    let binding = if model.is_empty() {
        String::new()
    } else {
        format!(r#"<bind feature="video" model="{model}"/>"#)
    };
    let context = ExecutionContextFactory::test_context_with_conf(&CONF.replace("BINDING", &binding));
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    (context, facade)
}

fn asked(user_id: &str, size: Option<(u32, u32)>, seconds: Option<u32>) -> Asked {
    Asked {
        prompt: "A fox runs".to_string(),
        width: size.map(|size| size.0),
        height: size.map(|size| size.1),
        seconds,
        seed: Some(3),
        user_id: user_id.to_string(),
    }
}

const SMALL: VideoLimits = VideoLimits {
    max_pixels: 832 * 480,
    max_frames: 121,
};

#[test]
fn a_video_is_of_a_size_and_a_length_its_model_makes() {
    let large = VideoLimits {
        max_pixels: 1280 * 704,
        ..SMALL
    };
    let plan = |limits, size, seconds| {
        asked("U", size, seconds)
            .plan(limits)
            .map(|plan| (plan.width, plan.height, plan.seconds))
    };
    assert_eq!(plan(SMALL, None, None), Ok((832, 480, 5)));
    assert_eq!(plan(large, None, Some(2)), Ok((1280, 704, 2)));
    assert_eq!(plan(large, Some((480, 832)), Some(1)), Ok((480, 832, 1)));
    let refused = plan(SMALL, Some((1280, 704)), None).unwrap_err();
    assert!(refused.contains("832 by 480, 480 by 832"), "{refused}");
    assert!(plan(large, Some((640, 480)), None).is_err());
    assert!(plan(SMALL, None, Some(6)).is_err());
    assert!(plan(SMALL, None, Some(0)).is_err());
    let brief = VideoLimits {
        max_frames: 49,
        ..SMALL
    };
    assert_eq!(plan(brief, None, None), Ok((832, 480, 2)));
    let one_side = Asked {
        height: None,
        ..asked("U", Some((832, 480)), None)
    };
    assert!(one_side.plan(SMALL).is_err());
    assert!(check_prompt(" ").is_err());
    assert!(check_prompt(&"a".repeat(MAX_PROMPT_CHARS + 1)).is_err());
    assert_eq!(video_tokens(1280, 704, frames_of(5)), 27_280);
}

#[test]
fn a_video_is_written_as_it_comes_and_its_call_kept() {
    let (context, facade) = test_factory("small");
    let _entered = context.enter();
    user(&facade, "VID_FREE", &[PERMISSION]);
    let directory = std::env::temp_dir().join(format!("moqui-video-{}", std::process::id()));
    let location = directory.join("v.avi");
    let parameters = BTreeMap::from([("outputLocation".to_string(), Value::string(location.to_string_lossy()))]);
    let made = video_file(context.factory(), &asked("VID_FREE", None, Some(1)), &parameters).unwrap();
    assert_eq!(
        (&made["frames"], &made["seed"], &made["modelName"]),
        (&Value::I64(25), &Value::I64(3), &Value::string("fake:video"))
    );
    let bytes = std::fs::read(&location).unwrap();
    let starts: Vec<usize> = (0..bytes.len().saturating_sub(12))
        .filter(|at| &bytes[*at..*at + 4] == b"00dc" && bytes[*at + 8..*at + 10] == [0xff, 0xd8])
        .collect();
    assert_eq!(starts.len(), 25);
    let last = ::image::load_from_memory(&bytes[starts[24] + 8..]).unwrap().into_rgb8();
    assert_eq!(last.dimensions(), (832, 480));
    assert!(last.get_pixel(400, 200)[0].abs_diff(192) < 6, "its own frame, the 25th");
    let tokens = video_tokens(832, 480, 25);
    assert_eq!(finishes(&facade, "VID_FREE"), [("stop", tokens)]);
    // one who spent the day's tokens gets none
    let registry = crate::facade(context.factory()).registry(&facade);
    let mut spent = CallRecord::new(CallSource::Api, &registry.resolve_feature(FEATURE).unwrap());
    spent.user_id = Some("VID_SPENT".to_string());
    spent.usage.input = 5_001;
    crate::usage::record_call(&facade, &Default::default(), &Default::default(), &spent).unwrap();
    user(&facade, "VID_SPENT", &[PERMISSION]);
    let refused = video_file(context.factory(), &asked("VID_SPENT", None, Some(1)), &parameters);
    assert_eq!(refused.unwrap_err().code, "quota");
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_video_stopped_or_failed_leaves_no_file() {
    let (context, facade) = test_factory("broken");
    let _entered = context.enter();
    user(&facade, "VID_FREE", &[PERMISSION]);
    let target = |model: &str| {
        let registry = crate::facade(context.factory()).registry(&facade);
        registry.resolve_model(model, Default::default()).unwrap()
    };
    let path = std::env::temp_dir().join(format!("moqui-video-stopped-{}.avi", std::process::id()));
    let plan = asked("VID_FREE", None, Some(1)).plan(SMALL).unwrap();
    let mut told = Vec::new();
    let call = Call::new(None, None);
    let mut stop_at = |fraction: f64| {
        told.push(fraction);
        fraction <= STEPS_PART
    };
    let stopped = make(&target("small"), "A fox", plan, &path, &mut stop_at, &call);
    assert_eq!(stopped, Ok(None));
    assert!(told.len() == 5 && told.is_sorted(), "{told:?}");
    assert!(!path.exists(), "it was begun");
    assert!(make(&target("broken"), "A fox", plan, &path, &mut |_| true, &call).is_err());
    assert!(!path.exists());
}

#[test]
fn a_video_is_refused_without_a_permission_a_user_or_a_built_in_model() {
    let code = |model: &str, user_id: &str, size| {
        let (context, facade) = test_factory(model);
        let _entered = context.enter();
        user(&facade, "VID_FREE", &[PERMISSION]);
        user(&facade, "VID_NONE", &[crate::imagine::PERMISSION]);
        user(&facade, "VID_EXT", &[PERMISSION, "EXTERNAL_USER"]);
        user(&facade, "VID_SAM", &[PERMISSION, moqui_core::user::GUARDED_ACCOUNT]);
        admit(context.factory(), &asked(user_id, size, None), true)
            .map(|(_, _, plan)| plan.width)
            .map_err(|error| error.code)
    };
    assert_eq!(code("small", "VID_FREE", None), Ok(832));
    assert_eq!(code("large", "VID_FREE", None), Ok(1280));
    assert_eq!(code("small", "VID_FREE", Some((1280, 704))), Err("invalid"));
    for user_id in ["", "VID_NONE", "VID_EXT", "VID_SAM"] {
        assert_eq!(code("small", user_id, None), Err("refused"), "{user_id}");
    }
    assert_eq!(code("", "VID_FREE", None), Err("notConfigured"));
    assert_eq!(code("away-video", "VID_FREE", None), Err("notConfigured"));
}
