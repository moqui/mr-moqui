// MR Moqui patch: the camera and the microphone asked of macOS by the browser process.
//
// Chromium captures in its sandboxed audio and video services, whose own access request cannot reach the user's
// permission daemon (tccd: "user tccd unavailable", then XPC_ERROR_CONNECTION_INVALID), so macOS never asked the person
// and the microphone gave only silence. Chrome asks in its browser process before it captures; so does this: a grant
// to a page waits for macOS's answer for the app, asked here when it has not been given.

use std::sync::Mutex;

use block2::RcBlock;
use objc2::msg_send;
use objc2::runtime::{AnyClass, Bool};
use objc2_foundation::NSString;

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
  static AVMediaTypeAudio: &'static NSString;
  static AVMediaTypeVideo: &'static NSString;
}

// AVAuthorizationStatus
const NOT_DETERMINED: isize = 0;
const AUTHORIZED: isize = 3;

/// The answer to one ask: whether macOS lets the app have the device.
type Answer = Box<dyn FnOnce(bool) + Send + 'static>;

/// macOS's answer for the microphone (`audio`) and the camera (`video`), each `true` when it was not asked for: `done`
/// gets them at once when both are known, else on the thread AVFoundation answers on, after the person answered its
/// prompt. Never blocks.
pub(crate) fn ask(audio: bool, video: bool, done: Box<dyn FnOnce(bool, bool) + Send + 'static>) {
  let after_audio = move |audio_allowed: bool| {
    if video {
      one(false, Box::new(move |video_allowed| done(audio_allowed, video_allowed)));
    } else {
      done(audio_allowed, true);
    }
  };
  if audio {
    one(true, Box::new(after_audio));
  } else {
    after_audio(true);
  }
}

/// macOS's answer for the microphone (`audio`) or the camera, asking the person when it has not been given.
fn one(audio: bool, answer: Answer) {
  let Some(device) = AnyClass::get(c"AVCaptureDevice") else {
    answer(true);
    return;
  };
  // SAFETY: AVFoundation's media type constants, linked above, live for the process.
  let media: &NSString = unsafe {
    if audio {
      AVMediaTypeAudio
    } else {
      AVMediaTypeVideo
    }
  };
  // SAFETY: `+[AVCaptureDevice authorizationStatusForMediaType:]` takes a media type and returns an NSInteger.
  let status: isize = unsafe { msg_send![device, authorizationStatusForMediaType: media] };
  match status {
    AUTHORIZED => answer(true),
    NOT_DETERMINED => {
      let answer = Mutex::new(Some(answer));
      let block = RcBlock::new(move |granted: Bool| {
        let taken = answer.lock().ok().and_then(|mut answer| answer.take());
        if let Some(answer) = taken {
          answer(granted.as_bool());
        }
      });
      // SAFETY: `+[AVCaptureDevice requestAccessForMediaType:completionHandler:]` copies the block, which it calls
      // once with the answer on a thread of its own.
      let () = unsafe { msg_send![device, requestAccessForMediaType: media, completionHandler: &*block] };
    }
    _ => {
      log::warn!(
        "macOS refuses the {} to this app: allow it in System Settings, Privacy & Security",
        if audio { "microphone" } else { "camera" }
      );
      answer(false);
    }
  }
}
