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

//! Rust to the crate's Kotlin (`org.moqui.simdialer.*`, its Android library), by JNI as moqui-mobile's `android.rs`
//! is: the JVM and the application context the app's `Native.init` hands over ([`keep_context`]), else tao's
//! (`ndk-context`), and the crate's classes loaded through the app's class loader ([`app_class`]; a library's classes
//! are in the app's dex, and a thread of Rust's has only the system's loader). The crate's Kotlin names no
//! `org.moqui.mobile` class and the app's none of these (each builds without the other).
//!
//! The calls: `SimRole` (the role's state and its request), `SimCalls` (the SIMs, placing a call, the call log). The
//! exports (`Java_org_moqui_simdialer_SimDialerNative_*`): the screening's look, a carrier call's change for the page,
//! the `DIAL` intent's link, whether an account is signed in, and the screening's refresh. A class named here by a
//! string, and `SimDialerNative`'s native methods, are kept by the crate's `android/consumer-rules.pro`
//! (android_settings checks it).

use std::sync::OnceLock;

use jni::errors::Error;
use jni::objects::{JClass, JClassLoader, JObject, JString};
use jni::refs::{Global, LoaderContext};
use jni::strings::JNIStr;
use jni::{jni_sig, jni_str, Env, JValue, JavaVM};

/// The JVM and the application context the app's native code handed over ([`keep_context`]).
static NATIVE: OnceLock<(JavaVM, Global<JObject<'static>>)> = OnceLock::new();

/// Keep the JVM and the application context of `context` (moqui-mobile's `Native.init`, before the host is installed):
/// the crate's calls use them before tao's, so a receiver that started the process with no activity has them.
///
/// # Errors
///
/// A JNI call failed (its exception cleared).
pub fn keep_context(env: &mut Env<'_>, context: &JObject<'_>) -> Result<(), Error> {
    if NATIVE.get().is_some() {
        return Ok(());
    }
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
            Ok(())
        }
        Err(err) => {
            if env.exception_check() {
                env.exception_clear();
            }
            Err(err)
        }
    }
}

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

/// `work` with the JVM attached to this thread and the application context; a Java exception is cleared and an error.
pub(crate) fn with_context<T>(work: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> Result<T, Error>) -> Result<T, String> {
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

/// A class of the crate's (`org.moqui.simdialer.SimCalls`), through the application context's class loader.
pub(crate) fn app_class<'local>(
    env: &mut Env<'local>,
    app: &JObject<'_>,
    name: &JNIStr,
) -> Result<JClass<'local>, Error> {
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

/// A `String` a Kotlin call answered (`null` read as empty).
fn text_of(env: &mut Env<'_>, answer: JObject<'_>) -> Result<String, Error> {
    if answer.is_null() {
        return Ok(String::new());
    }
    let answer = env.cast_local::<JString>(answer)?;
    answer.try_to_string(env)
}

/// `SimRole.state(context)`: `{held, missing}`, the role held and its permissions not granted.
pub(crate) fn role_state() -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simdialer.SimRole"))?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("state"),
                jni_sig!("(Landroid/content/Context;)Ljava/lang/String;"),
                &[JValue::Object(app)],
            )?
            .l()?;
        text_of(env, answer)
    })
}

/// `SimRole.request(context)`: the app's dialog, Android's role dialog, then the role's permissions; waits for the
/// person (so never on the main thread): `held`, `refused` or `cancelled`.
pub(crate) fn role_request() -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simdialer.SimRole"))?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("request"),
                jni_sig!("(Landroid/content/Context;)Ljava/lang/String;"),
                &[JValue::Object(app)],
            )?
            .l()?;
        text_of(env, answer)
    })
}

/// `SimCalls.lines(context)`: the SIMs as JSON, `[{subId, slot, carrier, number, countryIso, handle}]`.
pub(crate) fn sims() -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simdialer.SimCalls"))?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("lines"),
                jni_sig!("(Landroid/content/Context;)Ljava/lang/String;"),
                &[JValue::Object(app)],
            )?
            .l()?;
        text_of(env, answer)
    })
}

/// `SimCalls.log(context, before, limit)`: the phone's call log rows before `before` (-1: from now), newest first, as
/// JSON; `[]` without the permission.
pub(crate) fn call_log(before: i64, limit: i32) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simdialer.SimCalls"))?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("log"),
                jni_sig!("(Landroid/content/Context;JI)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Long(before), JValue::Int(limit)],
            )?
            .l()?;
        text_of(env, answer)
    })
}

/// `SimCalls.markSeen(context)`: the phone's missed calls marked seen (`CallLog.Calls.NEW`).
pub(crate) fn mark_seen() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simdialer.SimCalls"))?;
        env.call_static_method(
            &class,
            jni_str!("markSeen"),
            jni_sig!("(Landroid/content/Context;)V"),
            &[JValue::Object(app)],
        )?
        .v()
    })
}

/// `SimCalls.place(context, number, subId)`: an emergency number to the carrier at once with no account handle
/// (checked first), else on the SIM of `sub_id` (-1: none, so the page goes on): `{state, emergency, reason}` as JSON.
pub(crate) fn place(number: &str, sub_id: i64) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simdialer.SimCalls"))?;
        let number = env.new_string(number)?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("place"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;J)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&number), JValue::Long(sub_id)],
            )?
            .l()?;
        text_of(env, answer)
    })
}

/// `SimCalls.voicemail(context, subId)`: the voicemail number of the SIM of `sub_id` (-1: the default voice SIM's),
/// placed through `SimCalls.place`, whose emergency check comes first: `{state, emergency, reason}` as JSON.
pub(crate) fn voicemail(sub_id: i64) -> Result<String, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simdialer.SimCalls"))?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("voicemail"),
                jni_sig!("(Landroid/content/Context;J)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Long(sub_id)],
            )?
            .l()?;
        text_of(env, answer)
    })
}

/// `SimCallActivity.show(context)`: the carrier call's screen, for the shell's call bar.
pub(crate) fn show_call_screen() -> Result<(), String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simdialer.SimCallActivity"))?;
        env.call_static_method(
            &class,
            jni_str!("show"),
            jni_sig!("(Landroid/content/Context;)V"),
            &[JValue::Object(app)],
        )?
        .v()
    })
}

/// The Kotlin's calls into Rust (`org.moqui.simdialer.SimDialerNative`), in the app's one library.
#[allow(non_snake_case)]
mod exports {
    use jni::errors::LogErrorAndDefault;
    use jni::objects::{JClass, JString};
    use jni::sys::{jboolean, jint};
    use jni::EnvUnowned;

    /// `SimDialerNative.screen(number, emergency)`: the screening's first look at an incoming call
    /// (`crate::screen::Look`'s code); `number` empty when withheld (the Kotlin never passes null), `emergency` an
    /// emergency callback or the window after an emergency call (it rings, whatever the lists say).
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simdialer_SimDialerNative_screen<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        number: JString<'caller>,
        emergency: jboolean,
    ) -> jint {
        env.with_env(|env| -> Result<i32, jni::errors::Error> {
            Ok(crate::screen_number(&number.try_to_string(env)?, emergency).code())
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimDialerNative.callChanged(json)`: a carrier call's state, for the shell's call bar.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simdialer_SimDialerNative_callChanged<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        json: JString<'caller>,
    ) {
        env.with_env(|env| -> Result<(), jni::errors::Error> {
            crate::call_changed(&json.try_to_string(env)?);
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }

    /// `SimDialerNative.dialLink(number)`: the nonce of the shell Dialer's link for a number the `DIAL` intent handed
    /// over, or null (no account signed in, or not a number).
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simdialer_SimDialerNative_dialLink<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        number: JString<'caller>,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            match crate::dial_link(&number.try_to_string(env)?) {
                Some(nonce) => env.new_string(nonce),
                None => Ok(JString::default()),
            }
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimDialerNative.signedIn()`: whether an account is signed in here.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simdialer_SimDialerNative_signedIn<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
    ) -> jboolean {
        env.with_env(|_env| -> Result<bool, jni::errors::Error> { Ok(crate::signed_in()) })
            .resolve::<LogErrorAndDefault>()
    }

    /// `SimDialerNative.refreshScreening()`: the Blocked list's copy fetched again (on the worker's thread).
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simdialer_SimDialerNative_refreshScreening<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
    ) {
        env.with_env(|_env| -> Result<(), jni::errors::Error> {
            crate::refresh_screening();
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }
}
