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
//! The calls go through two of `org.moqui.simsms.SimSms`'s methods: `call(context, method, json): String` (JSON in and
//! out, `{error}` for a failure) and `bytes(context, method, json, input): byte[]` (an MMS part's bytes, a picture
//! scaled). The Kotlin hands things over by the `Java_org_moqui_simsms_SimSmsNative_*` exports below. A class named
//! here by a string is kept by the crate's `android/consumer-rules.pro` (android_settings checks it).

use std::sync::OnceLock;

use jni::errors::Error;
use jni::objects::{JByteArray, JClass, JClassLoader, JObject, JString, JValue};
use jni::refs::{Global, LoaderContext};
use jni::strings::JNIStr;
use jni::{jni_sig, jni_str, Env, JavaVM};
use serde_json::{json, Value};

use crate::phone::{ImportPage, MmsConfig, MmsSend, Phone, Row, Started, TextSend, ThreadInfo};
use crate::state::{Cursor, Line};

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

/// `SimSms.call(context, method, json)`: the Kotlin's JSON answer; an error for `{error}` or a failed call.
fn call(method: &str, args: &Value) -> Result<Value, String> {
    let answer = with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simsms.SimSms"))?;
        let method = env.new_string(method)?;
        let args = env.new_string(args.to_string())?;
        let answer = env
            .call_static_method(
                &class,
                jni_str!("call"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(app), JValue::Object(&method), JValue::Object(&args)],
            )?
            .l()?;
        if answer.is_null() {
            return Ok(String::new());
        }
        let answer = env.cast_local::<JString>(answer)?;
        answer.try_to_string(env)
    })?;
    let answer: Value = serde_json::from_str(&answer).unwrap_or(Value::Null);
    match answer["error"].as_str() {
        Some(error) => Err(error.to_string()),
        None => Ok(answer),
    }
}

/// `SimSms.bytes(context, method, json, input)`: the Kotlin's bytes, or none (null).
fn call_bytes(method: &str, args: &Value, input: &[u8]) -> Result<Option<Vec<u8>>, String> {
    with_context(|env, app| {
        let class = app_class(env, app, jni_str!("org.moqui.simsms.SimSms"))?;
        let method = env.new_string(method)?;
        let args = env.new_string(args.to_string())?;
        let input = env.byte_array_from_slice(input)?;
        let output = env
            .call_static_method(
                &class,
                jni_str!("bytes"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;[B)[B"),
                &[
                    JValue::Object(app),
                    JValue::Object(&method),
                    JValue::Object(&args),
                    JValue::Object(&input),
                ],
            )?
            .l()?;
        if output.is_null() {
            return Ok(None);
        }
        let output = env.cast_local::<JByteArray>(output)?;
        env.convert_byte_array(&output).map(Some)
    })
}

/// A Kotlin answer read as `T`.
fn answer_as<T: serde::de::DeserializeOwned>(answer: Value) -> Result<T, String> {
    serde_json::from_value(answer).map_err(|err| format!("the Kotlin's answer does not read: {err}"))
}

/// The crate's Kotlin on Android, by JNI.
pub struct AndroidPhone;

impl Phone for AndroidPhone {
    fn role_held(&self) -> bool {
        call("roleHeld", &json!({})).is_ok_and(|answer| answer["held"].as_bool() == Some(true))
    }

    fn role_request(&self) -> Result<(), String> {
        call("roleRequest", &json!({})).map(|_| ())
    }

    fn role_settings(&self) -> Result<(), String> {
        call("roleSettings", &json!({})).map(|_| ())
    }

    fn other_app_installed(&self) -> bool {
        call("otherAppInstalled", &json!({})).is_ok_and(|answer| answer["installed"].as_bool() == Some(true))
    }

    fn e164(&self, number: &str, sub_id: Option<i64>) -> Option<String> {
        call("e164", &json!({ "number": number, "subId": sub_id }))
            .ok()
            .and_then(|answer| answer["e164"].as_str().map(str::to_string))
    }

    fn lines(&self) -> Vec<Line> {
        call("lines", &json!({}))
            .and_then(|answer| answer_as::<Vec<Line>>(answer["lines"].clone()))
            .unwrap_or_else(|err| {
                log::warn!("SIM texts: the SIMs were not read: {err}");
                Vec::new()
            })
    }

    fn phone_name(&self) -> String {
        call("phoneName", &json!({}))
            .ok()
            .and_then(|answer| answer["name"].as_str().map(str::to_string))
            .unwrap_or_default()
    }

    fn threads(&self, before: Option<i64>, limit: usize) -> Result<Vec<ThreadInfo>, String> {
        let answer = call("threads", &json!({ "before": before, "limit": limit }))?;
        answer_as(answer["threads"].clone())
    }

    fn messages(&self, thread_id: i64, before: Option<i64>, limit: usize) -> Result<Vec<Row>, String> {
        let answer = call(
            "messages",
            &json!({ "threadId": thread_id, "before": before, "limit": limit }),
        )?;
        answer_as(answer["rows"].clone())
    }

    fn import_threads(&self) -> Result<Vec<i64>, String> {
        let answer = call("importThreads", &json!({}))?;
        answer_as(answer["threads"].clone())
    }

    fn import_rows(&self, thread_id: i64, after: Option<&Cursor>, limit: usize) -> Result<ImportPage, String> {
        let answer = call(
            "importRows",
            &json!({ "threadId": thread_id, "after": after, "limit": limit }),
        )?;
        answer_as(answer)
    }

    fn part_bytes(&self, part_id: i64) -> Option<Vec<u8>> {
        call_bytes("partBytes", &json!({ "partId": part_id }), &[]).unwrap_or_else(|err| {
            log::warn!("SIM texts: an MMS part was not read: {err}");
            None
        })
    }

    fn scale_picture(&self, bytes: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
        call_bytes("scalePicture", &json!({ "maxBytes": max_bytes }), bytes).unwrap_or_else(|err| {
            log::warn!("SIM texts: a picture was not scaled: {err}");
            None
        })
    }

    fn mms_config(&self, sub_id: Option<i64>) -> MmsConfig {
        call("mmsConfig", &json!({ "subId": sub_id }))
            .and_then(answer_as)
            .unwrap_or_default()
    }

    fn send_text(&self, send: &TextSend) -> Result<Started, String> {
        let args = serde_json::to_value(send).map_err(|err| err.to_string())?;
        call("sendText", &args).and_then(answer_as)
    }

    fn send_mms(&self, send: &MmsSend) -> Result<Started, String> {
        let args = serde_json::to_value(send).map_err(|err| err.to_string())?;
        call("sendMms", &args).and_then(answer_as)
    }

    fn thread_of(&self, numbers: &[String]) -> Option<i64> {
        call("threadOf", &json!({ "numbers": numbers }))
            .ok()
            .and_then(|answer| answer["threadId"].as_i64())
    }

    fn mark_read(&self, thread_id: i64) -> Result<(), String> {
        call("markRead", &json!({ "threadId": thread_id })).map(|_| ())
    }

    fn download(&self, row_id: i64, thread_id: i64) -> Result<(), String> {
        call("download", &json!({ "rowId": row_id, "threadId": thread_id })).map(|_| ())
    }

    fn mark_read_until(&self, thread_id: i64, until: i64) -> Result<i64, String> {
        call("markReadUntil", &json!({ "threadId": thread_id, "until": until }))
            .map(|answer| answer["unread"].as_i64().unwrap_or(0))
    }

    fn delete_thread(&self, thread_id: i64) -> Result<(), String> {
        call("deleteThread", &json!({ "threadId": thread_id })).map(|_| ())
    }

    fn schedule(&self, expedited: bool, periodic: bool) {
        if let Err(err) = call("schedule", &json!({ "expedited": expedited, "periodic": periodic })) {
            log::warn!("SIM texts: the take was not scheduled: {err}");
        }
    }
}

/// The Kotlin's hand-overs: `org.moqui.simsms.SimSmsNative`'s native methods, each on a thread of the Kotlin's (a
/// receiver's `goAsync`, a worker's), never the main one.
mod exports {
    use jni::errors::LogErrorAndDefault;
    use jni::objects::{JByteArray, JClass, JString};
    use jni::sys::{jboolean, jint};
    use jni::EnvUnowned;
    use serde_json::Value;

    use crate::phone::Row;

    /// A row handed over as JSON; none (logged) for one that does not read.
    fn row_of(text: &str) -> Option<Row> {
        serde_json::from_str(text)
            .map_err(|err| log::error!("SIM texts: a row from the Kotlin does not read: {err}"))
            .ok()
    }

    /// `SimSmsNative.received(rowJson)`: `{notify, blocked, senderKey}`.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_received<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        row: JString<'caller>,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            let answer = row_of(&row.try_to_string(env)?)
                .map_or_else(|| serde_json::json!({ "notify": true }), |row| crate::on_received(&row));
            env.new_string(answer.to_string())
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.outgoing(rowJson)`: a text the phone sent, set sent.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_outgoing<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        row: JString<'caller>,
    ) {
        env.with_env(|env| -> Result<(), jni::errors::Error> {
            if let Some(row) = row_of(&row.try_to_string(env)?) {
                crate::on_outgoing(&row);
            }
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }

    /// `SimSmsNative.sent(tag, count, resultCode)`: `{done, ok}`.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_sent<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        tag: JString<'caller>,
        count: jint,
        result_code: jint,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            let tag = tag.try_to_string(env)?;
            let answer = crate::on_sent(&tag, u32::try_from(count).unwrap_or(1), i64::from(result_code));
            env.new_string(answer.to_string())
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.delivered(tag, ok)`.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_delivered<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        tag: JString<'caller>,
        ok: jboolean,
    ) {
        env.with_env(|env| -> Result<(), jni::errors::Error> {
            crate::on_delivered(&tag.try_to_string(env)?, ok);
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }

    /// `SimSmsNative.mmsSent(tag, resultCode, conf)`: `{done, ok, messageId}`.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_mmsSent<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        tag: JString<'caller>,
        result_code: jint,
        conf: JByteArray<'caller>,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            let tag = tag.try_to_string(env)?;
            let conf = if conf.is_null() {
                None
            } else {
                Some(env.convert_byte_array(&conf)?)
            };
            let answer = crate::on_mms_sent(&tag, i64::from(result_code), conf.as_deref());
            env.new_string(answer.to_string())
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.mmsPush(pdu)`: what a WAP push's PDU is.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_mmsPush<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        pdu: JByteArray<'caller>,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            let pdu = env.convert_byte_array(&pdu)?;
            env.new_string(crate::on_mms_push(&pdu).to_string())
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.mmsDownloaded(pdu)`: a fetched MMS's parts.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_mmsDownloaded<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        pdu: JByteArray<'caller>,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            let pdu = env.convert_byte_array(&pdu)?;
            env.new_string(crate::on_mms_downloaded(&pdu).to_string())
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.notifyResp(transactionId, retrieved)`: an m-notifyresp-ind.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_notifyResp<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        transaction_id: JString<'caller>,
        retrieved: jboolean,
    ) -> JByteArray<'caller> {
        env.with_env(|env| -> Result<JByteArray<'caller>, jni::errors::Error> {
            let transaction_id = transaction_id.try_to_string(env)?;
            env.byte_array_from_slice(&crate::notify_resp(&transaction_id, retrieved))
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.acknowledge(transactionId)`: an m-acknowledge-ind.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_acknowledge<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        transaction_id: JString<'caller>,
    ) -> JByteArray<'caller> {
        env.with_env(|env| -> Result<JByteArray<'caller>, jni::errors::Error> {
            let transaction_id = transaction_id.try_to_string(env)?;
            env.byte_array_from_slice(&crate::acknowledge(&transaction_id))
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.roleAnswered(state)`: the role's question answered (`held`, `refused`, `cancelled`).
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_roleAnswered<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        state: JString<'caller>,
    ) {
        env.with_env(|env| -> Result<(), jni::errors::Error> {
            crate::role_answered(&state.try_to_string(env)?);
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }

    /// `SimSmsNative.take()`: the take (`SimTakeWorker`); whether to try again.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_take<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
    ) -> jboolean {
        env.with_env(|_env| -> Result<bool, jni::errors::Error> { Ok(crate::on_take()) })
            .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.refreshScreening()`: the Blocked list's copy fetched again (`SimScreeningWorker`).
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_refreshScreening<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
    ) {
        env.with_env(|_env| -> Result<(), jni::errors::Error> {
            crate::on_refresh_screening();
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }

    /// `SimSmsNative.reply(json)`: a reply from a notification or `RESPOND_VIA_MESSAGE`: `{id, threadId}` or
    /// `{reasonCode}`.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_reply<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        json: JString<'caller>,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            let json: Value = serde_json::from_str(&json.try_to_string(env)?).unwrap_or(Value::Null);
            env.new_string(crate::on_reply(&json).to_string())
        })
        .resolve::<LogErrorAndDefault>()
    }

    /// `SimSmsNative.compose(json)`: a compose's nonce for the `/sim` link, or null.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_simsms_SimSmsNative_compose<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        json: JString<'caller>,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            let json: Value = serde_json::from_str(&json.try_to_string(env)?).unwrap_or(Value::Null);
            match crate::on_compose(&json) {
                Some(nonce) => env.new_string(nonce),
                None => Ok(JString::default()),
            }
        })
        .resolve::<LogErrorAndDefault>()
    }
}
