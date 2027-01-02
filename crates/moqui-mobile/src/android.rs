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

//! What the app asks of Android through JNI, on the JVM and the application context tao records in `ndk-context`:
//! rustls-platform-verifier's init, the Keystore's sealing of the device keys (`KeyVault.kt` in `gen/android`, loaded
//! through the app's class loader, as a thread of Rust's has only the system's), and a `VIEW` intent for the system
//! browser or a `mailto:`/`tel:` handler. A push can start the process with no activity, so no tao: the native code
//! then hands Rust the context itself (`Native.init`, [`init_from_native`]), which is used before tao's; tao's
//! `ndk-context` is never set here, since tao sets it once and would fail if it were set.
//!
//! The call path's call into the native code: the page's call state to `CallManager` ([`page_call_state`]); the
//! phone's contacts (`PhoneBook`, [`contacts_search`], [`contact_names`], [`contact_photos`]), the contacts sync's
//! permissions and Android account (`ContactsSync`, [`contacts_sync_ask`] and the rest, plans/archive/Comms-Messaging2.md §4)
//! and the calling account of the phone's dialer (`DialAccount`, [`dial_account`]). The mesh radio's device I/O (`MeshRadio`, [`mesh_open`] and the rest,
//! plans/archive/Chat-Mesh.md §4.7, CM10; `src/radio.rs`), and multicast held open for the LAN path's DNS-SD browse
//! (`LanMulticast`, [`lan_multicast_hold`], §4.8). What the pages download goes to `Downloads` ([`PhoneDownloads`]).

use std::collections::HashMap;
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use jni::errors::Error;
use jni::objects::{JByteArray, JClass, JClassLoader, JObject};
use jni::refs::{Global, LoaderContext};
use jni::strings::JNIStr;
use jni::{jni_sig, jni_str, Env, JValue, JavaVM};

use crate::download::{Place, Started, Why};
use crate::download_ask::Answer;
use crate::keystore::Sealer;

/// The JVM and the application context the native code handed over (`Native.init`).
static NATIVE: OnceLock<(JavaVM, Global<JObject<'static>>)> = OnceLock::new();

/// The TLS verifier is set up.
static VERIFIER: AtomicBool = AtomicBool::new(false);

/// The JVM and the application context: the native code's, else tao's.
fn vm_and_context() -> (JavaVM, *mut std::ffi::c_void) {
    if let Some((vm, context)) = NATIVE.get() {
        return (vm.clone(), context.as_obj().as_raw().cast());
    }
    let context = ndk_context::android_context();
    // SAFETY: tao sets both from the live JVM and a global reference to the application context, kept for the life of
    // the process.
    (unsafe { JavaVM::from_raw(context.vm().cast()) }, context.context())
}

/// `Native.init(context)`: keep the JVM and the application context, and set up the TLS verifier; whether requests may
/// be made.
pub(crate) fn init_from_native(env: &mut Env<'_>, context: &JObject<'_>) -> bool {
    if NATIVE.get().is_none() {
        let kept = (|| -> Result<(JavaVM, Global<JObject<'static>>), Error> {
            let app = env
                .call_method(
                    context,
                    jni_str!("getApplicationContext"),
                    jni_sig!("()Landroid/content/Context;"),
                    &[],
                )?
                .l()?;
            Ok((env.get_java_vm()?, env.new_global_ref(&app)?))
        })();
        match kept {
            Ok(kept) => {
                let _ = NATIVE.set(kept);
            }
            Err(err) => {
                if env.exception_check() {
                    env.exception_clear();
                }
                log::error!("The app's context was not kept: {err}");
                return false;
            }
        }
    }
    if !VERIFIER.load(Ordering::SeqCst) {
        if let Err(err) = init_verifier() {
            log::error!("The TLS verifier did not start; the native code makes no requests: {err}");
        }
    }
    VERIFIER.load(Ordering::SeqCst)
}

/// Whether the TLS verifier is set up.
pub(crate) fn verifier_ready() -> bool {
    VERIFIER.load(Ordering::SeqCst)
}

/// `work` with the JVM attached to this thread and the application context; a Java exception is cleared and an error.
fn with_context<T>(work: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> Result<T, Error>) -> Result<T, String> {
    let (vm, context) = vm_and_context();
    vm.attach_current_thread(|env| -> Result<T, Error> {
        // SAFETY: a global reference to the application context, kept for the life of the process, so it outlives this
        // frame.
        let app = unsafe { JObject::from_raw(env, context.cast()) };
        let done = work(env, &app);
        if done.is_err() && env.exception_check() {
            env.exception_clear();
        }
        done
    })
    .map_err(|err| err.to_string())
}

/// rustls-platform-verifier's JVM init, before the first request.
pub(crate) fn init_verifier() -> Result<(), String> {
    if VERIFIER.load(Ordering::SeqCst) {
        return Ok(());
    }
    let (vm, context) = vm_and_context();
    vm.attach_current_thread(|env| -> Result<(), Error> {
        // SAFETY: as in with_context.
        let app = unsafe { JObject::from_raw(env, context.cast()) };
        rustls_platform_verifier::android::init_with_env(env, app)
    })
    .map_err(|err| err.to_string())?;
    VERIFIER.store(true, Ordering::SeqCst);
    log::info!("TLS verifier initialized");
    Ok(())
}

/// Whether the app's activity ended for good (`ActivityEnd.endedForGood`): it finished, and is not made again for a
/// configuration change. When it cannot be asked, it did, as before.
pub(crate) fn activity_ended_for_good() -> bool {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ActivityEnd"))?;
        env.call_static_method(&class, jni_str!("endedForGood"), jni_sig!("()Z"), &[])?
            .z()
    })
    .unwrap_or_else(|err| {
        log::warn!("Whether the activity finished was not read: {err}");
        true
    })
}

/// The process ended at once, as the activity ended for good (`Process.killProcess` of its own pid): no C or C++
/// static destructors run, as they did in an `exit` while the WebView's render threads (libhwui's pool, its
/// RenderThread) still used what they destroy; a swipe from the recent apps then ended in a native crash about one
/// time in three (SIGABRT "pthread_mutex_lock called on a destroyed mutex", or SIGSEGV), Mobile-Desktop-Exit-Checks
/// MD6 on the emulator. What is unsent is in the store already (`shut_down`). Returns only when it fails.
pub(crate) fn end_process() -> Result<(), String> {
    with_context(|env, _app| {
        let process = env.find_class(jni_str!("android/os/Process"))?;
        let pid = env
            .call_static_method(&process, jni_str!("myPid"), jni_sig!("()I"), &[])?
            .i()?;
        env.call_static_method(&process, jni_str!("killProcess"), jni_sig!("(I)V"), &[JValue::Int(pid)])?;
        Ok(())
    })
}

/// Whether the native code has a call or a decline under way (`CallManager.busyNow`); not when it cannot be asked.
pub(crate) fn call_busy() -> bool {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.CallManager"))?;
        env.call_static_method(&class, jni_str!("busyNow"), jni_sig!("()Z"), &[])?
            .z()
    })
    .unwrap_or(false)
}

/// The page's call `id` is in `state` (`crate::commands::CALL_STATES`; an empty id with `offScreen` for the shell
/// leaving for a server page): the native code keeps or ends its call (`CallManager.pageCallState`).
pub(crate) fn page_call_state(id: &str, state: &str, name: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.CallManager"))?;
        let id = env.new_string(id)?;
        let state = env.new_string(state)?;
        let name = env.new_string(name)?;
        env.call_static_method(
            &class,
            jni_str!("pageCallState"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
            &[JValue::Object(&id), JValue::Object(&state), JValue::Object(&name)],
        )?;
        Ok(())
    })
}

/// The call's notification shows `notice` (`mute`, `unmute` or `none`) for its microphone (`CallManager.pageCallMute`,
/// AT7).
pub(crate) fn page_call_mute(id: &str, notice: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.CallManager"))?;
        let id = env.new_string(id)?;
        let notice = env.new_string(notice)?;
        env.call_static_method(
            &class,
            jni_str!("pageCallMute"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
            &[JValue::Object(&id), JValue::Object(&notice)],
        )?;
        Ok(())
    })
}

/// The page that had the calls goes (another page, a reload, an account switch): the native calls it joined end
/// (`CallManager.pageGone`); a ring, or a call answered on the phone and not joined yet, stays.
pub(crate) fn calls_page_gone() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.CallManager"))?;
        env.call_static_method(&class, jni_str!("pageGone"), jni_sig!("()V"), &[])?;
        Ok(())
    })
}

/// The call's audio route and routes (`CallAudio.state()`, JSON `{route, routes}`).
pub(crate) fn call_audio_state() -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.CallAudio"))?;
        let state = env
            .call_static_method(&class, jni_str!("state"), jni_sig!("()Ljava/lang/String;"), &[])?
            .l()?;
        let state = env.cast_local::<jni::objects::JString>(state)?;
        state.try_to_string(env)
    })
}

/// The call's audio to `route` (`CallAudio.request(route)`): whether Telecom was asked.
pub(crate) fn call_audio_route(route: &str) -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.CallAudio"))?;
        let route = env.new_string(route)?;
        let asked = env
            .call_static_method(
                &class,
                jni_str!("request"),
                jni_sig!("(Ljava/lang/String;)Z"),
                &[JValue::Object(&route)],
            )?
            .z()?;
        Ok(asked)
    })
}

/// Screen security for `reason` on or off (`ScreenSecurity.set(reason, on)`): whether the flag is on now.
pub(crate) fn secure_screen(reason: &str, on: bool) -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ScreenSecurity"))?;
        let reason = env.new_string(reason)?;
        let held = env
            .call_static_method(
                &class,
                jni_str!("set"),
                jni_sig!("(Ljava/lang/String;Z)Z"),
                &[JValue::Object(&reason), JValue::Bool(on)],
            )?
            .z()?;
        Ok(held)
    })
}

/// The page went (`ScreenSecurity.pageGone`): the screenshots it blocked for what it showed are blocked until the next
/// page is drawn.
pub(crate) fn screen_security_page_gone() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ScreenSecurity"))?;
        env.call_static_method(&class, jni_str!("pageGone"), jni_sig!("()V"), &[])?;
        Ok(())
    })
}

/// The phone's calendar app on a new event (`CalendarIntent.insert`): whether one took it.
pub(crate) fn calendar_insert(
    title: &str,
    start: i64,
    end: i64,
    all_day: bool,
    zone: &str,
    place: &str,
    description: &str,
) -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.CalendarIntent"))?;
        let title = env.new_string(title)?;
        let zone = env.new_string(zone)?;
        let place = env.new_string(place)?;
        let description = env.new_string(description)?;
        let opened = env
            .call_static_method(
                &class,
                jni_str!("insert"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;JJZLjava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z"),
                &[
                    JValue::Object(app),
                    JValue::Object(&title),
                    JValue::Long(start),
                    JValue::Long(end),
                    JValue::Bool(all_day),
                    JValue::Object(&zone),
                    JValue::Object(&place),
                    JValue::Object(&description),
                ],
            )?
            .z()?;
        Ok(opened)
    })
}

/// The phone's notification state, as the check screen shows it (`PushCheck.state(context)`, JSON: notifications
/// allowed, channels on, battery optimization, the last push received).
pub(crate) fn push_check_state() -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.PushCheck"))?;
        let state = env
            .call_static_method(
                &class,
                jni_str!("state"),
                jni_sig!("(Landroid/content/Context;)Ljava/lang/String;"),
                &[JValue::Object(app)],
            )?
            .l()?;
        let state = env.cast_local::<jni::objects::JString>(state)?;
        state.try_to_string(env)
    })
}

/// Open the system's screen that fixes `what` (`notifications`, `channels`, `battery`, `fullScreen`:
/// `PushCheck.fix(context, what)`).
pub(crate) fn push_check_fix(what: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.PushCheck"))?;
        let what = env.new_string(what)?;
        env.call_static_method(
            &class,
            jni_str!("fix"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&what)],
        )?;
        Ok(())
    })
}

/// The phone's contacts whose name or number has `term` (`PhoneBook.search`, JSON `[{name, number}]`); a first search
/// asks for the permission and waits for the answer, so never on the main thread.
pub(crate) fn contacts_search(term: &str, limit: i32) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.PhoneBook"))?;
        let term = env.new_string(term)?;
        let found = env
            .call_static_method(
                &class,
                jni_str!("search"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;I)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&term), JValue::Int(limit)],
            )?
            .l()?;
        let found = env.cast_local::<jni::objects::JString>(found)?;
        found.try_to_string(env)
    })
}

/// The names the phone's contacts have for `numbers` (`PhoneBook.names`, JSON `{number: name}`); never asks.
pub(crate) fn contact_names(numbers: &[String]) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.PhoneBook"))?;
        let numbers = env.new_string(numbers.join("\n"))?;
        let named = env
            .call_static_method(
                &class,
                jni_str!("names"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&numbers)],
            )?
            .l()?;
        let named = env.cast_local::<jni::objects::JString>(named)?;
        named.try_to_string(env)
    })
}

/// The thumbnails the phone's contacts have for `numbers` (`PhoneBook.photos`, JSON `{number: data URL}`); never asks.
pub(crate) fn contact_photos(numbers: &[String]) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.PhoneBook"))?;
        let numbers = env.new_string(numbers.join("\n"))?;
        let photos = env
            .call_static_method(
                &class,
                jni_str!("photos"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&numbers)],
            )?
            .l()?;
        let photos = env.cast_local::<jni::objects::JString>(photos)?;
        photos.try_to_string(env)
    })
}

/// The contacts permissions for the contacts sync, asked after the app's dialog that says why when they are not given
/// (`ContactsSync.ask`, plans/archive/Comms-Messaging2.md §4): whether both are given. Waits for the answer, so never on the main
/// thread.
pub(crate) fn contacts_sync_ask() -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ContactsSync"))?;
        env.call_static_method(
            &class,
            jni_str!("ask"),
            jni_sig!("(Landroid/content/Context;)Z"),
            &[JValue::Object(app)],
        )?
        .z()
    })
}

/// The Android account of the MR Moqui account `account`, named `name`, made with its automatic and periodic syncs
/// (every `period` seconds) and a first sync (`ContactsSync.addAccount`): whether Android took it.
pub(crate) fn contacts_add_account(account: &str, name: &str, period: u32) -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ContactsSync"))?;
        let (account, name) = (env.new_string(account)?, env.new_string(name)?);
        env.call_static_method(
            &class,
            jni_str!("addAccount"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;J)Z"),
            &[
                JValue::Object(app),
                JValue::Object(&account),
                JValue::Object(&name),
                JValue::Long(i64::from(period)),
            ],
        )?
        .z()
    })
}

/// The Android account of `account` removed, with its raw contacts and groups (`ContactsSync.removeAccount`).
pub(crate) fn contacts_remove_account(account: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ContactsSync"))?;
        let account = env.new_string(account)?;
        env.call_static_method(
            &class,
            jni_str!("removeAccount"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&account)],
        )?;
        Ok(())
    })
}

/// The phone's side of the sync's state of `account` (`ContactsSync.state`, JSON `{exists, lastSync, error, message}`).
pub(crate) fn contacts_state(account: &str) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ContactsSync"))?;
        let account = env.new_string(account)?;
        let state = env
            .call_static_method(
                &class,
                jni_str!("state"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&account)],
            )?
            .l()?;
        let state = env.cast_local::<jni::objects::JString>(state)?;
        state.try_to_string(env)
    })
}

/// The app's calling account for the phone's dialer registered (`on`) or taken away (`DialAccount.set`): whether
/// Telecom took it.
pub(crate) fn dial_account(on: bool) -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.DialAccount"))?;
        env.call_static_method(
            &class,
            jni_str!("set"),
            jni_sig!("(Landroid/content/Context;Z)Z"),
            &[JValue::Object(app), JValue::Bool(on)],
        )?
        .z()
    })
}

/// A room of `account` read in the app or on another device, up to `up_to` (0: not known): its notification from a
/// push goes unless it shows a newer message (`ChatNotifications.clearRoom`). `known` is the newest message of the room in
/// the account's store (0: none).
pub(crate) fn chat_clear(account: &str, room: &str, up_to: i64, known: i64) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ChatNotifications"))?;
        let (account, room) = (env.new_string(account)?, env.new_string(room)?);
        env.call_static_method(
            &class,
            jni_str!("clearRoom"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;JJ)V"),
            &[
                JValue::Object(app),
                JValue::Object(&account),
                JValue::Object(&room),
                JValue::Long(up_to),
                JValue::Long(known),
            ],
        )?;
        Ok(())
    })
}

/// The room of `account` the shell shows now (empty: none): its pushes show nothing while the app is in front
/// (`ChatNotifications.roomShown`).
pub(crate) fn chat_room_shown(account: &str, room: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ChatNotifications"))?;
        let (account, room) = (env.new_string(account)?, env.new_string(room)?);
        env.call_static_method(
            &class,
            jni_str!("roomShown"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&account), JValue::Object(&room)],
        )?;
        Ok(())
    })
}

/// `account` is signed out here: its chat notifications, their summary, its conversation shortcuts and a room of it
/// shown go (`ChatNotifications.forgetAccount`, SEC-CLI-100).
pub(crate) fn forget_account(account: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ChatNotifications"))?;
        let account = env.new_string(account)?;
        env.call_static_method(
            &class,
            jni_str!("forgetAccount"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&account)],
        )?;
        Ok(())
    })
}

/// The location permission before a share is sent from this phone (`LocationShare.allow`, plans/archive/Location-Sharing.md
/// §3.4): asked after the app's dialog that says why when it is not given yet, waiting for the answer, so never on the
/// main thread; whether the app may read the location (fine for `exact`, coarse at least otherwise).
pub(crate) fn location_allow(exact: bool) -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocationShare"))?;
        env.call_static_method(
            &class,
            jni_str!("allow"),
            jni_sig!("(Landroid/content/Context;Z)Z"),
            &[JValue::Object(app), JValue::Bool(exact)],
        )?
        .z()
    })
}

/// The app's own question before the vault's device memory keeps the open key on the phone for `minutes` (`remember`)
/// or opens it from there (`restore`) (`VaultConfirm.confirm`, plans/archive/Vault-Instances.md V5), naming `account`
/// (`moqui_client_tauri::vault::account_text`, the app's record): whether the person confirmed. Waits for the answer,
/// so never on the main thread.
pub(crate) fn vault_confirm(action: &str, minutes: u32, account: &str) -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.VaultConfirm"))?;
        let action = env.new_string(action)?;
        let account = env.new_string(account)?;
        env.call_static_method(
            &class,
            jni_str!("confirm"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;ILjava/lang/String;)Z"),
            &[
                JValue::Object(app),
                JValue::Object(&action),
                JValue::Int(i32::try_from(minutes).unwrap_or(i32::MAX)),
                JValue::Object(&account),
            ],
        )?
        .z()
    })
}

/// A share sent from this phone by the location service (`LocationShare.start`, the share's JSON with its account,
/// the server's words): `started` once the person said Send in the app's own dialog, `declined` on Not now, or
/// `unavailable` (the app not in front, the permission or notifications off). Waits for the person's answer.
pub(crate) fn location_start(share: &str) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocationShare"))?;
        let share = env.new_string(share)?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("start"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&share)],
            )?
            .l()?;
        let answer = env.cast_local::<jni::objects::JString>(answer)?;
        answer.try_to_string(env)
    })
}

/// A share sent from this phone that the person extended here (`LocationShare.extendedHere`, the share's JSON as its
/// server says it now): whether its new end was taken with no question.
pub(crate) fn location_extended(share: &str) -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocationShare"))?;
        let share = env.new_string(share)?;
        env.call_static_method(
            &class,
            jni_str!("extendedHere"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Z"),
            &[JValue::Object(app), JValue::Object(&share)],
        )?
        .z()
    })
}

/// A share of `account` no longer sent from this phone (`LocationShare.stop`): the page stopped it.
pub(crate) fn location_stop(account: &str, share_id: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocationShare"))?;
        let account = env.new_string(account)?;
        let share_id = env.new_string(share_id)?;
        env.call_static_method(
            &class,
            jni_str!("stop"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&account), JValue::Object(&share_id)],
        )?;
        Ok(())
    })
}

/// The shares of `account` whose stop on the server still waits (`LocationStops.pendingFor`), each with whether it is only
/// while sent from here: posted at its sign-out.
pub(crate) fn location_pending_stops(account: &str) -> Result<HashMap<String, bool>, String> {
    let list = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocationStops"))?;
        let account = env.new_string(account)?;
        let list = env
            .call_static_method(
                &class,
                jni_str!("pendingFor"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&account)],
            )?
            .l()?;
        let list = env.cast_local::<jni::objects::JString>(list)?;
        list.try_to_string(env)
    })?;
    serde_json::from_str(&list).map_err(|err| err.to_string())
}

/// What a stop of `account`'s share came to at its sign-out (`LocationStops.settledFor`): a settled one waits no more.
pub(crate) fn location_stop_settled(account: &str, share_id: &str, state: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocationStops"))?;
        let account = env.new_string(account)?;
        let share_id = env.new_string(share_id)?;
        let state = env.new_string(state)?;
        env.call_static_method(
            &class,
            jni_str!("settledFor"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
            &[
                JValue::Object(app),
                JValue::Object(&account),
                JValue::Object(&share_id),
                JValue::Object(&state),
            ],
        )?;
        Ok(())
    })
}

/// The shares of `account` the location service sends now (`LocationShare.sending`, a JSON list of ids).
pub(crate) fn location_sending(account: &str) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocationShare"))?;
        let account = env.new_string(account)?;
        let list = env
            .call_static_method(
                &class,
                jni_str!("sending"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(&account)],
            )?
            .l()?;
        let list = env.cast_local::<jni::objects::JString>(list)?;
        list.try_to_string(env)
    })
}

/// `account` is signed out or removed: none of its shares is sent from this phone any more
/// (`LocationShare.forgetAccount`).
pub(crate) fn location_forget_account(account: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocationShare"))?;
        let account = env.new_string(account)?;
        env.call_static_method(
            &class,
            jni_str!("forgetAccount"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&account)],
        )?;
        Ok(())
    })
}

/// A push registration failed: the native code's worker tries again (`RegisterWorker.start`).
pub(crate) fn register_worker_start() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.RegisterWorker"))?;
        env.call_static_method(
            &class,
            jni_str!("start"),
            jni_sig!("(Landroid/content/Context;)V"),
            &[JValue::Object(app)],
        )?;
        Ok(())
    })
}

/// An offline map package's download handed to the worker (`PackageDownloadWorker.start`, plans/archive/Maps-Offline.md §2.4):
/// the id of the work enqueued.
pub(crate) fn package_worker_start(
    account: &str,
    package_id: &str,
    revision: i64,
    wifi_only: bool,
) -> Result<String, String> {
    let started = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.PackageDownloadWorker"))?;
        let account = env.new_string(account)?;
        let package_id = env.new_string(package_id)?;
        let id = env
            .call_static_method(
                &class,
                jni_str!("start"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;JZ)Ljava/lang/String;"),
                &[
                    JValue::Object(app),
                    JValue::Object(&account),
                    JValue::Object(&package_id),
                    JValue::Long(revision),
                    JValue::Bool(wifi_only),
                ],
            )?
            .l()?;
        if id.is_null() {
            return Ok(None);
        }
        let id = env.cast_local::<jni::objects::JString>(id)?;
        Ok(Some(id.try_to_string(env)?))
    })?;
    started.ok_or_else(|| "The download was not scheduled".to_string())
}

/// A package's worker cancelled (`PackageDownloadWorker.cancel`), or every one of an account's when `package_id` is none
/// (`cancelAccount`).
pub(crate) fn package_worker_cancel(package_id: Option<&str>, account: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.PackageDownloadWorker"))?;
        let account = env.new_string(account)?;
        match package_id {
            Some(package_id) => {
                let package_id = env.new_string(package_id)?;
                env.call_static_method(
                    &class,
                    jni_str!("cancel"),
                    jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)V"),
                    &[
                        JValue::Object(app),
                        JValue::Object(&account),
                        JValue::Object(&package_id),
                    ],
                )?;
            }
            None => {
                env.call_static_method(
                    &class,
                    jni_str!("cancelAccount"),
                    jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
                    &[JValue::Object(app), JValue::Object(&account)],
                )?;
            }
        }
        Ok(())
    })
}

/// An account signed in: what calls need (notifications, the microphone) asked now in the app's activity
/// (`CallManager.accountSignedIn`), once, rather than at its next resume.
pub(crate) fn ask_for_calls() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.CallManager"))?;
        env.call_static_method(&class, jni_str!("accountSignedIn"), jni_sig!("()V"), &[])?;
        Ok(())
    })
}

/// The UnifiedPush instances registered for the accounts signed in here (`UnifiedPushes.registerAll`).
pub(crate) fn unified_register_all() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.UnifiedPushes"))?;
        env.call_static_method(
            &class,
            jni_str!("registerAll"),
            jni_sig!("(Landroid/content/Context;)V"),
            &[JValue::Object(app)],
        )?;
        Ok(())
    })
}

/// An account signed in: Firebase asked for its token (`Push.startFcm`; nothing in a build without Firebase), which the
/// app's start asks only when an account is signed in already (SEC-CLI-121).
pub(crate) fn fcm_start() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.Push"))?;
        env.call_static_method(
            &class,
            jni_str!("startFcm"),
            jni_sig!("(Landroid/content/Context;)V"),
            &[JValue::Object(app)],
        )?;
        Ok(())
    })
}

/// The last account here signed out: Firebase's token and installation deleted (`Push.stopFcm`; nothing in a build
/// without Firebase), so the phone stays registered with Google for no account; the next sign-in's [`fcm_start`] asks
/// for a new token (SEC-CLI-121).
pub(crate) fn fcm_stop() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.Push"))?;
        env.call_static_method(
            &class,
            jni_str!("stopFcm"),
            jni_sig!("(Landroid/content/Context;)V"),
            &[JValue::Object(app)],
        )?;
        Ok(())
    })
}

/// A server page's media (`MediaPlayback.fromPage`): `action` is `start`, `update` or `stop`, `json` the checked
/// [`crate::media::MediaState`].
pub(crate) fn media_session(action: &str, json: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.MediaPlayback"))?;
        let action = env.new_string(action)?;
        let json = env.new_string(json)?;
        env.call_static_method(
            &class,
            jni_str!("fromPage"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&action), JValue::Object(&json)],
        )?;
        Ok(())
    })
}

/// The picture at `path` of the account's server for what plays (`MediaPlayback.artwork`).
pub(crate) fn media_artwork(path: &str, bytes: &[u8]) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.MediaPlayback"))?;
        let path = env.new_string(path)?;
        let bytes = env.byte_array_from_slice(bytes)?;
        env.call_static_method(
            &class,
            jni_str!("artwork"),
            jni_sig!("(Ljava/lang/String;[B)V"),
            &[JValue::Object(&path), JValue::Object(&bytes)],
        )?;
        Ok(())
    })
}

/// Open the sign-in screen of a known site (SiteSignIn.kt), which says that `server` gets the session; it answers by
/// `Native.siteSignInDone`.
pub(crate) fn site_sign_in(site: &str, server: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.SiteSignIn"))?;
        let site = env.new_string(site)?;
        let server = env.new_string(server)?;
        env.call_static_method(
            &class,
            jni_str!("start"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&site), JValue::Object(&server)],
        )?;
        Ok(())
    })
}

/// Prepare the shared origin before handing the next shell its nonce (SEC-CLI-81).
pub(crate) fn prepare_page_storage(account: &str, generation: u64) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.PageStorage"))?;
        let account = env.new_string(account)?;
        env.call_static_method(
            &class,
            jni_str!("prepare"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;ZJ)V"),
            &[
                JValue::Object(app),
                JValue::Object(&account),
                JValue::Bool(generation != 0),
                JValue::Long(generation as i64),
            ],
        )?;
        Ok(())
    })
}

/// Whether the phone has a secure lock screen (`DeviceLock.isSecure`: `KeyguardManager.isDeviceSecure()`), which the
/// shell warns of when it has not (SEC-CLI-113).
pub(crate) fn device_secure() -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.DeviceLock"))?;
        let secure = env
            .call_static_method(
                &class,
                jni_str!("isSecure"),
                jni_sig!("(Landroid/content/Context;)Z"),
                &[JValue::Object(app)],
            )?
            .z()?;
        Ok(secure)
    })
}

/// The host of the server whose pages the app origin shows (`MobileHost::open_remote`), or none as they close: the
/// title of their alert and confirm dialogs, since every account's pages share the one origin
/// (`RustWebChromeClient.pageServer`, wry's patch; SEC-CLI-119).
pub(crate) fn page_server(host: Option<&str>) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.RustWebChromeClient"))?;
        let host: JObject<'_> = match host {
            Some(host) => env.new_string(host)?.into(),
            None => JObject::null(),
        };
        env.call_static_method(
            &class,
            jni_str!("pageServer"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&host)],
        )?;
        Ok(())
    })
}

/// The orientation of the page's next fullscreen (`RustWebChromeClient.fullscreenOrientation`, wry's patch):
/// `portrait`, `landscape` or `auto`.
pub(crate) fn fullscreen_orientation(orientation: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.RustWebChromeClient"))?;
        let orientation = env.new_string(orientation)?;
        env.call_static_method(
            &class,
            jni_str!("fullscreenOrientation"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&orientation)],
        )?;
        Ok(())
    })
}

/// The phone's model (`android.os.Build.MODEL`), for its name in the user's device list.
pub(crate) fn device_model() -> Result<String, String> {
    with_context(|env, _| {
        let build = env.find_class(jni_str!("android/os/Build"))?;
        let model = env
            .get_static_field(&build, jni_str!("MODEL"), jni_sig!("Ljava/lang/String;"))?
            .l()?;
        let model = env.cast_local::<jni::objects::JString>(model)?;
        let text = model.try_to_string(env)?;
        Ok(text)
    })
}

/// Whether the network now is metered, or there is none (`ConnectivityManager.isActiveNetworkMetered`, under the
/// `ACCESS_NETWORK_STATE` permission the app's manifest declares): a speech model's download the person kept to
/// unmetered networks waits while it is (plans/archive/Machine-Learning.md §2.10, src/speech.rs).
#[cfg_attr(not(feature = "speech"), allow(dead_code))]
pub(crate) fn network_metered() -> Result<bool, String> {
    with_context(|env, app| {
        let name = env.new_string("connectivity")?;
        let manager = env
            .call_method(
                app,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&name)],
            )?
            .l()?;
        if manager.is_null() {
            return Ok(true);
        }
        let metered = env
            .call_method(&manager, jni_str!("isActiveNetworkMetered"), jni_sig!("()Z"), &[])?
            .z()?;
        Ok(metered)
    })
}

/// Open `url` with an external handler on Android, excluding this app so builds claiming web hosts never loop back.
pub(crate) fn open_url(url: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ExternalLinks"))?;
        let text = env.new_string(url)?;
        env.call_static_method(
            &class,
            jni_str!("openExternal"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
            &[JValue::Object(app), JValue::Object(&text)],
        )?;
        Ok(())
    })
}

/// Open Android's native share chooser for plain text and/or URL, excluding this app.
pub(crate) fn share_text(title: &str, text: &str, url: &str) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ExternalLinks"))?;
        let j_title = env.new_string(title)?;
        let j_text = env.new_string(text)?;
        let j_url = env.new_string(url)?;
        env.call_static_method(
            &class,
            jni_str!("shareText"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
            &[
                JValue::Object(app),
                JValue::Object(&j_title),
                JValue::Object(&j_text),
                JValue::Object(&j_url),
            ],
        )?;
        Ok(())
    })
}

/// Open Android's "Open by default" link settings for this app (API 31+), falling back to App Details.
pub(crate) fn open_link_settings() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ExternalLinks"))?;
        env.call_static_method(
            &class,
            jni_str!("openLinkSettings"),
            jni_sig!("(Landroid/content/Context;)V"),
            &[JValue::Object(app)],
        )?;
        Ok(())
    })
}

/// An Android Keystore AES-GCM key of the app's (`org.moqui.mobile.KeyVault`): the device keys' (`unlocked` false), or
/// the one that opens only while the phone is unlocked, for what no background work reads (SEC-CLI-113,
/// `crate::keystore`).
pub(crate) struct KeyVault {
    unlocked: bool,
}

impl KeyVault {
    /// The device keys' vault, once its Keystore key is made or found.
    pub(crate) fn ready() -> Result<Self, String> {
        with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.KeyVault"))?;
            env.call_static_method(&class, jni_str!("ready"), jni_sig!("()V"), &[])?;
            Ok(())
        })?;
        Ok(Self { unlocked: false })
    }

    /// The vault of an unlocked phone, once its Keystore key is made or found; an error before Android 9, which has no
    /// such key.
    pub(crate) fn ready_unlocked() -> Result<Self, String> {
        with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.KeyVault"))?;
            env.call_static_method(&class, jni_str!("readyUnlocked"), jni_sig!("()V"), &[])?;
            Ok(())
        })?;
        Ok(Self { unlocked: true })
    }

    /// `bytes` through `KeyVault.<method>(byte[]): byte[]` (`seal`, `open`, or for the unlocked phone's key
    /// `sealUnlocked`, `openUnlocked`).
    fn call(&self, method: &'static str, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let unlocked = self.unlocked;
        with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.KeyVault"))?;
            let input = env.byte_array_from_slice(bytes)?;
            let name = match (method, unlocked) {
                ("seal", false) => jni_str!("seal"),
                ("seal", true) => jni_str!("sealUnlocked"),
                (_, false) => jni_str!("open"),
                (_, true) => jni_str!("openUnlocked"),
            };
            let output = env
                .call_static_method(&class, name, jni_sig!("([B)[B"), &[JValue::Object(&input)])?
                .l()?;
            let output = env.cast_local::<JByteArray>(output)?;
            env.convert_byte_array(&output)
        })
    }
}

impl Sealer for KeyVault {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        self.call("seal", plain)
    }

    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        self.call("open", sealed)
    }
}

/// The Keystore key of the vault's device memory (`KeyVault.sealAuth`, `openAuth`; plans/archive/Vault-Instances.md §3.5, V5):
/// each use asks the user for the phone's lock screen or a strong biometric (BiometricPrompt with the cipher), so these
/// calls block until they answer: never on the main thread.
pub(crate) struct AuthVault;

impl AuthVault {
    /// The key, once made or found; an error on a phone with no secure lock screen, which cannot have one.
    pub(crate) fn ready() -> Result<Self, String> {
        with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.KeyVault"))?;
            env.call_static_method(&class, jni_str!("readyAuth"), jni_sig!("()V"), &[])?;
            Ok(())
        })?;
        Ok(Self)
    }
}

impl crate::keystore::AuthSealer for AuthVault {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.KeyVault"))?;
            let input = env.byte_array_from_slice(plain)?;
            let output = env
                .call_static_method(
                    &class,
                    jni_str!("sealAuth"),
                    jni_sig!("([B)[B"),
                    &[JValue::Object(&input)],
                )?
                .l()?;
            let output = env.cast_local::<JByteArray>(output)?;
            env.convert_byte_array(&output)
        })
    }

    fn open(&self, sealed: &[u8]) -> Result<Option<Vec<u8>>, String> {
        with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.KeyVault"))?;
            let input = env.byte_array_from_slice(sealed)?;
            let output = env
                .call_static_method(
                    &class,
                    jni_str!("openAuth"),
                    jni_sig!("([B)[B"),
                    &[JValue::Object(&input)],
                )?
                .l()?;
            // null: the user has not confirmed lately
            if output.as_raw().is_null() {
                return Ok(None);
            }
            let output = env.cast_local::<JByteArray>(output)?;
            env.convert_byte_array(&output).map(Some)
        })
    }
}

/// A class of the app's (`KeyVault`, `CallManager`), through the application context's class loader (`getClassLoader`,
/// the app's; the context's own class is the framework's, and a thread of Rust's has only the system's).
fn app_class<'local>(env: &mut Env<'local>, app: &JObject<'_>, name: &JNIStr) -> Result<JClass<'local>, Error> {
    let loader = env
        .call_method(
            app,
            jni_str!("getClassLoader"),
            jni_sig!("()Ljava/lang/ClassLoader;"),
            &[],
        )?
        .l()?;
    let loader = env.cast_local::<JClassLoader>(loader)?;
    LoaderContext::Loader(&loader).load_class(env, name, true)
}

/// The screen share's encoder makes a keyframe now (`ScreenShare.keyframe`): a new subscriber, a PLI or FIR.
pub(crate) fn screen_keyframe() {
    if let Err(err) = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ScreenShare"))?;
        env.call_static_method(&class, jni_str!("keyframe"), jni_sig!("()V"), &[])?;
        Ok(())
    }) {
        log::warn!("Screen leg: no keyframe was asked: {err}");
    }
}

/// The screen share's encoder to `bps` (`ScreenShare.bitrate`), from the leg's bandwidth estimate.
pub(crate) fn screen_bitrate(bps: u64) {
    let bps = i32::try_from(bps).unwrap_or(i32::MAX);
    if let Err(err) = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ScreenShare"))?;
        env.call_static_method(&class, jni_str!("bitrate"), jni_sig!("(I)V"), &[JValue::Int(bps)])?;
        Ok(())
    }) {
        log::warn!("Screen leg: the bitrate was not set: {err}");
    }
}

/// The screen leg's connection ended: the projection and its notification go (`ScreenShare.legEnded`).
pub(crate) fn screen_leg_ended() {
    if let Err(err) = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ScreenShare"))?;
        env.call_static_method(&class, jni_str!("legEnded"), jni_sig!("()V"), &[])?;
        Ok(())
    }) {
        log::warn!("Screen leg: the projection was not told it ended: {err}");
    }
}

/// Ask for the system's consent to capture the screen, then start the share (`ScreenShare.request`): whether asked.
pub(crate) fn screen_request() -> Result<bool, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ScreenShare"))?;
        env.call_static_method(
            &class,
            jni_str!("request"),
            jni_sig!("(Landroid/content/Context;)Z"),
            &[JValue::Object(app)],
        )?
        .z()
    })
}

/// End the share from the page (`ScreenShare.stop`): the projection, the encoder and the notification.
pub(crate) fn screen_stop() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ScreenShare"))?;
        env.call_static_method(&class, jni_str!("stop"), jni_sig!("()V"), &[])?;
        Ok(())
    })
}

/// The share's state on the native side as JSON (`ScreenShare.state`): consent, capture size, frames encoded, times.
pub(crate) fn screen_state() -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.ScreenShare"))?;
        let state = env
            .call_static_method(&class, jni_str!("state"), jni_sig!("()Ljava/lang/String;"), &[])?
            .l()?;
        let state = env.cast_local::<jni::objects::JString>(state)?;
        state.try_to_string(env)
    })
}

/// A Kotlin answer of the mesh radio's (`MeshRadio`) as a string: empty (or null) for done, else what went wrong.
fn mesh_answer(env: &mut Env<'_>, answer: JObject<'_>) -> Result<String, Error> {
    if answer.is_null() {
        return Ok(String::new());
    }
    let answer = env.cast_local::<jni::objects::JString>(answer)?;
    answer.try_to_string(env)
}

/// Done for an empty answer, else the answer as the error.
fn mesh_done(answer: String) -> Result<(), String> {
    if answer.is_empty() {
        Ok(())
    } else {
        Err(answer)
    }
}

/// Opens the mesh radio `address` of `kind` (`usb`, `ble`) as connection `conn` (`MeshRadio.open`), returning once it
/// is connected or failed; what it reads comes back by `Native.meshData` and `Native.meshClosed`. Waits for the device
/// (a Bluetooth connection, its MTU and notifications), so never on the main thread.
pub(crate) fn mesh_open(conn: i64, kind: &str, address: &str) -> Result<(), String> {
    mesh_done(with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.MeshRadio"))?;
        let kind = env.new_string(kind)?;
        let address = env.new_string(address)?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("open"),
                jni_sig!("(Landroid/content/Context;JLjava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                &[
                    JValue::Object(app),
                    JValue::Long(conn),
                    JValue::Object(&kind),
                    JValue::Object(&address),
                ],
            )?
            .l()?;
        mesh_answer(env, answer)
    })?)
}

/// Writes to the radio of `conn` (`MeshRadio.write`): bytes on USB, one whole frame on Bluetooth (written with
/// response, so it returns once the radio took it).
pub(crate) fn mesh_write(conn: i64, data: &[u8]) -> Result<(), String> {
    mesh_done(with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.MeshRadio"))?;
        let data = env.byte_array_from_slice(data)?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("write"),
                jni_sig!("(J[B)Ljava/lang/String;"),
                &[JValue::Long(conn), JValue::Object(&data)],
            )?
            .l()?;
        mesh_answer(env, answer)
    })?)
}

/// Closes the radio of `conn` (`MeshRadio.close`); nothing more comes from it.
pub(crate) fn mesh_close(conn: i64) {
    if let Err(err) = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.MeshRadio"))?;
        env.call_static_method(&class, jni_str!("close"), jni_sig!("(J)V"), &[JValue::Long(conn)])?;
        Ok(())
    }) {
        log::warn!("Mesh radio: connection {conn} was not closed: {err}");
    }
}

/// The radios of `kind` there to choose (`MeshRadio.devices`), as JSON `{devices: [{address, name}]}` or `{error}`: the
/// USB serial devices attached, or the Bluetooth radios a short scan found, its permissions asked first with the
/// app's dialog that says why. Waits for the scan and the answer, so never on the main thread.
pub(crate) fn mesh_devices(kind: &str) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.MeshRadio"))?;
        let kind = env.new_string(kind)?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("devices"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&kind)],
            )?
            .l()?;
        mesh_answer(env, answer)
    })
}

/// What Android asks before a radio is added (`MeshRadio.prepare`): the USB device's permission, Bluetooth's
/// permissions. Waits for the person's answer, so never on the main thread.
pub(crate) fn mesh_prepare(kind: &str, address: &str) -> Result<(), String> {
    mesh_done(with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.MeshRadio"))?;
        let kind = env.new_string(kind)?;
        let address = env.new_string(address)?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("prepare"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&kind), JValue::Object(&address)],
            )?
            .l()?;
        mesh_answer(env, answer)
    })?)
}

/// Whether the app may use the local network, which Android 17 lets it do only once the person allowed it, asked first as
/// `need` says (`LocalNetwork.ask`, [`moqui_client::local_network`]). May wait for the person's answer, so never on the
/// main thread. A failure to ask is no refusal: the connection is tried, and fails by itself where it is not allowed.
pub(crate) fn local_network_ask(need: moqui_client::local_network::Need) -> bool {
    use moqui_client::local_network::Need;
    static ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // Android ends the app's process when the permission is taken away, so once given it holds for the run
    if ALLOWED.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    let need = match need {
        Need::Person => "person",
        Need::Server => "server",
        Need::Search => "search",
    };
    let allowed = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LocalNetwork"))?;
        let need = env.new_string(need)?;
        env.call_static_method(
            &class,
            jni_str!("ask"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Z"),
            &[JValue::Object(app), JValue::Object(&need)],
        )?
        .z()
    })
    .unwrap_or_else(|err| {
        log::warn!("The local network's permission was not asked for: {err}");
        true
    });
    ALLOWED.store(allowed, std::sync::atomic::Ordering::Relaxed);
    allowed
}

/// Multicast held open for the LAN path's DNS-SD browse (`LanMulticast.hold`, plans/archive/Chat-Mesh.md §4.8): Android
/// drops multicast to an app that holds no `WifiManager.MulticastLock`. The hold gives the lock back when dropped; none
/// when it was not taken (logged), and the browse then likely finds nothing, as before.
pub(crate) fn lan_multicast_hold() -> Option<Box<dyn Send>> {
    /// The lock taken for one browse.
    struct Held;

    impl Drop for Held {
        fn drop(&mut self) {
            if !lan_multicast(false) {
                log::warn!("LAN: the multicast lock was not given back");
            }
        }
    }

    if lan_multicast(true) {
        Some(Box::new(Held))
    } else {
        log::warn!("LAN: the multicast lock was not taken; DNS-SD may find nothing");
        None
    }
}

/// `LanMulticast.hold(context, on)`: whether the lock was taken or given back.
fn lan_multicast(on: bool) -> bool {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.LanMulticast"))?;
        env.call_static_method(
            &class,
            jni_str!("hold"),
            jni_sig!("(Landroid/content/Context;Z)Z"),
            &[JValue::Object(app), JValue::Bool(on)],
        )?
        .z()
    })
    .unwrap_or_else(|err| {
        log::warn!("LAN: the multicast lock was not reached: {err}");
        false
    })
}

/// A radio is (or none is any more) kept while the app is in the background (`MeshRadio.keepInBackground`): the
/// foreground service of type connectedDevice, with its notification, starts or stops.
pub(crate) fn mesh_keep_in_background(wanted: bool) {
    if let Err(err) = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.MeshRadio"))?;
        env.call_static_method(
            &class,
            jni_str!("keepInBackground"),
            jni_sig!("(Landroid/content/Context;Z)V"),
            &[JValue::Object(app), JValue::Bool(wanted)],
        )?;
        Ok(())
    }) {
        log::warn!("Mesh radio: the background service was not told: {err}");
    }
}

/// The phone's Downloads (`Downloads.kt`), for src/download.rs.
pub(crate) struct PhoneDownloads;

impl Place for PhoneDownloads {
    fn start(&self, name: &str, kind: &str) -> Result<Started, String> {
        let answer = with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.Downloads"))?;
            let (name, kind) = (env.new_string(name)?, env.new_string(kind)?);
            let started = env
                .call_static_method(
                    &class,
                    jni_str!("start"),
                    jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(app), JValue::Object(&name), JValue::Object(&kind)],
                )?
                .l()?;
            env.cast_local::<jni::objects::JString>(started)?.try_to_string(env)
        })?;
        let (descriptor, id) = answer.split_once('\n').ok_or("no file was opened")?;
        let descriptor: i32 = descriptor.parse().map_err(|_| "no file was opened".to_string())?;
        // SAFETY: Downloads.start detached this descriptor for Rust, so it is open and no one else closes it.
        let file = unsafe { std::fs::File::from_raw_fd(descriptor) };
        Ok(Started {
            out: Box::new(file),
            id: id.to_string(),
        })
    }

    fn done(&self, id: &str, name: &str, kind: &str) -> Result<(), String> {
        with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.Downloads"))?;
            let (id, name, kind) = (env.new_string(id)?, env.new_string(name)?, env.new_string(kind)?);
            env.call_static_method(
                &class,
                jni_str!("done"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
                &[
                    JValue::Object(app),
                    JValue::Object(&id),
                    JValue::Object(&name),
                    JValue::Object(&kind),
                ],
            )?;
            Ok(())
        })
    }

    fn failed(&self, id: Option<&str>, name: &str, why: Why) {
        if let Err(err) = with_context(|env, app| {
            let class = app_class(env, app, jni_str!("org.moqui.mobile.Downloads"))?;
            let id = env.new_string(id.unwrap_or(""))?;
            let (name, why) = (env.new_string(name)?, env.new_string(why.text())?);
            env.call_static_method(
                &class,
                jni_str!("failed"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
                &[
                    JValue::Object(app),
                    JValue::Object(&id),
                    JValue::Object(&name),
                    JValue::Object(&why),
                ],
            )?;
            Ok(())
        }) {
            log::error!("Downloads: a file not saved was not told: {err}");
        }
    }
}

/// Whether the person wants a file that a page saves with no tap of theirs (`DownloadQuestion.ask`): `name` of the
/// type `kind`, from the server `server`, for the page numbered `page`. Waits for the answer, so never on the main thread.
pub(crate) fn download_ask(name: &str, kind: &str, server: &str, page: u64) -> Result<Answer, String> {
    let answer = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.DownloadQuestion"))?;
        let (name, kind, server) = (env.new_string(name)?, env.new_string(kind)?, env.new_string(server)?);
        let answer = env
            .call_static_method(
                &class,
                jni_str!("ask"),
                jni_sig!(
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;J)Ljava/lang/String;"
                ),
                &[
                    JValue::Object(app),
                    JValue::Object(&name),
                    JValue::Object(&kind),
                    JValue::Object(&server),
                    JValue::Long(page.cast_signed()),
                ],
            )?
            .l()?;
        env.cast_local::<jni::objects::JString>(answer)?.try_to_string(env)
    })?;
    Ok(answer_of(&answer))
}

/// Whether the person wants `link` of a page of the server `server`, which followed no tap of theirs, opened in another app
/// (`DownloadQuestion.askLink`), for the page numbered `page`. Waits for the answer, so never on the main thread.
pub(crate) fn link_ask(link: &str, server: &str, page: u64) -> Result<Answer, String> {
    let answer = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.DownloadQuestion"))?;
        let (link, server) = (env.new_string(link)?, env.new_string(server)?);
        let answer = env
            .call_static_method(
                &class,
                jni_str!("askLink"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;J)Ljava/lang/String;"),
                &[
                    JValue::Object(app),
                    JValue::Object(&link),
                    JValue::Object(&server),
                    JValue::Long(page.cast_signed()),
                ],
            )?
            .l()?;
        env.cast_local::<jni::objects::JString>(answer)?.try_to_string(env)
    })?;
    Ok(answer_of(&answer))
}

/// The answer as `DownloadQuestion` says it.
fn answer_of(said: &str) -> Answer {
    match said {
        "yes" => Answer::Yes,
        "no" => Answer::No,
        _ => Answer::NotAsked,
    }
}

/// The page numbered `page` is the one shown now: a question of the one before goes (`DownloadQuestion.page`).
pub(crate) fn download_page(page: u64) -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.mobile.DownloadQuestion"))?;
        env.call_static_method(
            &class,
            jni_str!("page"),
            jni_sig!("(J)V"),
            &[JValue::Long(page.cast_signed())],
        )?;
        Ok(())
    })
}
