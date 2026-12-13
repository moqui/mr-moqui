// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.content.Context
import android.util.Log

/**
 * The crate's Rust (crates/tauri-plugin-sim-dialer/src/android.rs, `Java_org_moqui_simdialer_SimDialerNative_*`), in
 * the app's one library. A library cannot name the app's classes, so the library is loaded through
 * `org.moqui.mobile.Native.ensure` by reflection ([ensure]), which also installs the crate's host. Each call is made
 * only after [ensure], and a failure is an answer that changes nothing (the screening lets the call ring): a carrier
 * call, and above all an emergency call, never waits on the library.
 */
object SimDialerNative {
    private const val TAG = "moqui-phone"

    @Volatile private var loaded = false

    /**
     * The app's library loaded and given the context (`org.moqui.mobile.Native.ensure`, by reflection): whether the
     * crate's calls may be made. Not on the main thread when it may be the first load.
     */
    fun ensure(context: Context): Boolean {
        if (loaded) return true
        synchronized(this) {
            if (loaded) return true
            loaded = try {
                val native = Class.forName("org.moqui.mobile.Native")
                val ensure = native.getMethod("ensure", Context::class.java)
                val instance = native.getField("INSTANCE").get(null)
                ensure.invoke(instance, context.applicationContext) as? Boolean ?: false
            } catch (err: Throwable) {
                Log.e(TAG, "The app's library did not load", err)
                false
            }
            return loaded
        }
    }

    /**
     * The screening's first look at an incoming call ([SimScreeningService.LOOK_ALLOW] and the rest); [emergency] (a
     * callback, the window after an emergency call) always rings.
     */
    @JvmStatic external fun screen(number: String, emergency: Boolean): Int

    /** A carrier call's state, for the shell's call bar (`simCall`). */
    @JvmStatic external fun callChanged(json: String)

    /** The nonce of the shell Dialer's link for [number], or null (no account signed in, or not a number). */
    @JvmStatic external fun dialLink(number: String): String?

    /** Whether an account is signed in here. */
    @JvmStatic external fun signedIn(): Boolean

    /** The Blocked list's copy fetched again from each account's server (on the worker's thread). */
    @JvmStatic external fun refreshScreening()

    /** [screen], or let it ring ([SimScreeningService.LOOK_ALLOW]) without the library. */
    fun screenOr(context: Context, number: String, emergency: Boolean): Int = try {
        if (emergency) SimScreeningService.LOOK_ALLOW else if (ensure(context)) screen(number, false) else SimScreeningService.LOOK_ALLOW
    } catch (err: Throwable) {
        Log.e(TAG, "The screening did not answer", err)
        SimScreeningService.LOOK_ALLOW
    }

    /** [dialLink], or null without the library. */
    fun dialLinkOr(context: Context, number: String): String? = try {
        if (ensure(context)) dialLink(number)?.takeIf { it.isNotEmpty() } else null
    } catch (err: Throwable) {
        Log.e(TAG, "The dial link was not made", err)
        null
    }

    /** [signedIn], or false without the library. */
    fun signedInOr(context: Context): Boolean = try {
        ensure(context) && signedIn()
    } catch (err: Throwable) {
        Log.e(TAG, "Whether an account is signed in was not read", err)
        false
    }

    /** [callChanged] when the library loads; nothing otherwise. */
    fun tellOr(context: Context, json: String) {
        try {
            if (ensure(context)) callChanged(json)
        } catch (err: Throwable) {
            Log.w(TAG, "The page was not told of the call", err)
        }
    }

    /** [refreshScreening] when the library loads; nothing otherwise. */
    fun refreshOr(context: Context) {
        try {
            if (ensure(context)) refreshScreening()
        } catch (err: Throwable) {
            Log.w(TAG, "The Blocked list's copy was not refreshed", err)
        }
    }
}
