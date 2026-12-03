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

//! Rust to the crate's Kotlin (`org.moqui.simsms.*`, its Android library), by JNI as moqui-mobile's `android.rs` is: the
//! JVM and the application context the app's `Native.init` hands over ([`keep_context`]), else tao's (`ndk-context`),
//! and the crate's classes loaded through the app's class loader ([`app_class`]; a library's classes are in the app's
//! dex, and a thread of Rust's has only the system's loader). The crate's Kotlin names no `org.moqui.mobile` class and
//! the app's none of these (each builds without the other).
//!
//! The calls are M1's (`SimSms`, `SimProvider`, `SimRole` and the rest); a class named here by a string is kept by the
//! crate's `android/consumer-rules.pro` (android_settings checks it).

// The calls into the Kotlin are M1's.
#![allow(dead_code)]

use std::sync::OnceLock;

use jni::errors::Error;
use jni::objects::{JClass, JClassLoader, JObject};
use jni::refs::{Global, LoaderContext};
use jni::strings::JNIStr;
use jni::{jni_sig, jni_str, Env, JavaVM};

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

/// A class of the crate's (`org.moqui.simsms.SimSms`), through the application context's class loader.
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
