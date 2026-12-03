// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.content.Context
import android.util.Log

/**
 * The crate's Rust (crates/tauri-plugin-sim-sms/src/android.rs, `Java_org_moqui_simsms_SimSmsNative_*`), in the app's
 * one library. A receiver may start the process with no activity, so each caller first calls [ensure], which loads the
 * library through the app's `org.moqui.mobile.Native.ensure` (by reflection: a library names no class of the app's), and
 * that hands Rust its host. None of these on the main thread but [compose].
 */
object SimSmsNative {
    const val TAG = "moqui-sim"

    @Volatile private var loaded = false

    /** The app's library loaded, with the crate's host; false (logged) when it did not load. */
    @Synchronized
    fun ensure(context: Context): Boolean {
        if (loaded) return true
        loaded = try {
            val ensure = Class.forName("org.moqui.mobile.Native").getMethod("ensure", Context::class.java)
            val instance = ensure.declaringClass.getField("INSTANCE").get(null)
            // its answer is whether requests may be made; the library is loaded either way
            ensure.invoke(instance, context.applicationContext)
            true
        } catch (err: Throwable) {
            Log.e(TAG, "The app's library did not load", err)
            false
        }
        return loaded
    }

    /** A text received and written (its row's JSON): `{notify, blocked, senderKey}`. */
    @JvmStatic external fun received(row: String): String?

    /** A text the phone sent, its row set sent. */
    @JvmStatic external fun outgoing(row: String)

    /** A part of a send answered (Android's result code): `{done, ok}`. */
    @JvmStatic external fun sent(tag: String, count: Int, resultCode: Int): String?

    /** A part of an SMS send delivered, or not. */
    @JvmStatic external fun delivered(tag: String, ok: Boolean)

    /** An MMS send answered, with the MMSC's m-send-conf when there is one: `{done, ok, messageId}`. */
    @JvmStatic external fun mmsSent(tag: String, resultCode: Int, conf: ByteArray?): String?

    /** A WAP push's MMS PDU: `{type: notification | delivered | read | other | error, ...}`. */
    @JvmStatic external fun mmsPush(pdu: ByteArray): String?

    /** A fetched MMS (an m-retrieve-conf): `{ok, from, to, cc, subject, date, parts, ...}`. */
    @JvmStatic external fun mmsDownloaded(pdu: ByteArray): String?

    /** The m-notifyresp-ind of a fetched (or deferred) notification. */
    @JvmStatic external fun notifyResp(transactionId: String, retrieved: Boolean): ByteArray?

    /** The m-acknowledge-ind of a message fetched later by hand. */
    @JvmStatic external fun acknowledge(transactionId: String): ByteArray?

    /** The role's question answered: `held`, `refused` or `cancelled`. */
    @JvmStatic external fun roleAnswered(state: String)

    /** The take: the server's deliveries sent and the queue fed; whether to try again. */
    @JvmStatic external fun take(): Boolean

    /** The Blocked list's copy fetched again from each account's server (makes requests). */
    @JvmStatic external fun refreshScreening()

    /** A reply (`{threadId, numbers, text, subId}`): `{id, threadId}` or `{reasonCode}`. */
    @JvmStatic external fun reply(json: String): String?

    /** A compose (`{numbers, text}`): the nonce of its `/sim` link, or null. */
    @JvmStatic external fun compose(json: String): String?
}
