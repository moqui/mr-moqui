// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.core.content.ContextCompat
import java.util.concurrent.Executors

/**
 * The app's Rust library for the native code (crates/moqui-mobile/src/native.rs), with or without the activity: a push
 * can start the process with none. [ensure] loads it and hands it the application context once; each call that makes
 * a request runs on [work]'s thread, never the main one.
 */
object Native {
    private const val TAG = "moqui-calls"
    private val worker = Executors.newSingleThreadExecutor { task -> Thread(task, "moqui-native") }
    /** Opening a push (no network): a thread of its own, so a ring never waits behind a registration's posts. */
    private val opener = Executors.newSingleThreadExecutor { task -> Thread(task, "moqui-push-open") }

    @Volatile private var ready: Boolean? = null

    /**
     * The application context for Rust's JNI calls and its TLS verifier, and the phone APK's plugins given their context
     * and their host on the client of [dataDir] (src/sim.rs), so a plugin's receiver that started the process (it calls
     * [ensure] by reflection, never naming this class) has them before its first call.
     */
    @JvmStatic external fun init(context: Context, dataDir: String): Boolean
    @JvmStatic external fun pushToken(dataDir: String, token: String)
    @JvmStatic external fun decline(dataDir: String, callSessionId: String, account: String): String?
    /** The person tapped the page ([MainActivity.dispatchTouchEvent]): it may save one file with no question. */
    @JvmStatic external fun pageTapped()
    /** The activity has a new WebView, which loads the shell ([MainActivity.onWebViewCreate]). */
    @JvmStatic external fun webViewMade()
    /** The page went with its renderer: whether it had a call, which [leaveLost] then leaves. */
    @JvmStatic external fun rendererGone(): Boolean
    /** Leave the calls of the page that went, on their account's server: what happened. */
    @JvmStatic external fun leaveLost(dataDir: String): String?
    @JvmStatic external fun ringAccount(dataDir: String, pushId: String): String?
    /** How far the clock of `account`'s server was ahead of the phone's at its last answer, ms; `Long.MIN_VALUE`: not known. */
    @JvmStatic external fun clockOffset(dataDir: String, account: String): Long
    @JvmStatic external fun callLink(callSessionId: String, account: String, video: Boolean, hangUp: Boolean): String?
    @JvmStatic external fun hangUp(callSessionId: String)
    /** A number the phone's dialer handed the app ([DialAccount]): the nonce of its link, or null for no number. */
    @JvmStatic external fun dialLink(number: String): String?
    @JvmStatic external fun hasAccount(dataDir: String): Boolean
    @JvmStatic external fun flush(dataDir: String, budgetMs: Long): Long
    @JvmStatic external fun unifiedEndpoint(dataDir: String, account: String, endpoint: String)
    @JvmStatic external fun registerPending(dataDir: String): Boolean
    @JvmStatic external fun openPush(dataDir: String, pushId: String, kind: String, enc: String): String?
    @JvmStatic external fun openFor(dataDir: String, account: String, body: ByteArray): ByteArray?
    @JvmStatic external fun pushPublic(dataDir: String, account: String, make: Boolean): String?
    /**
     * The UnifiedPush instance of `account` ([UnifiedPushes]: random, kept in `push.json`, made the first time), or
     * null for an account not signed in here. The distributor app knows the account only by it, never by its id.
     */
    @JvmStatic external fun instanceOf(dataDir: String, account: String): String?
    /** The account of a UnifiedPush `instance` made by [instanceOf], or null (an account id is no instance). */
    @JvmStatic external fun accountOf(dataDir: String, instance: String): String?
    @JvmStatic external fun accountIds(dataDir: String): String?
    /**
     * The shell's telemetry level and server as JSON (`{"level", "server", "account", "optedOut"}`): the current account's
     * id and server, the level its kept client config gives (get#BrowserSettings) and whether its user chose `off`; level
     * `off` with no account (Measure.kt).
     */
    @JvmStatic external fun telemetrySettings(dataDir: String): String?
    @JvmStatic external fun pushKnown(dataDir: String, pushId: String): Boolean
    @JvmStatic external fun roomLink(dataDir: String, account: String, chatRoomId: String, eventSeq: Long): String?
    @JvmStatic external fun chatReply(dataDir: String, account: String, chatRoomId: String, text: String): String?
    @JvmStatic external fun chatRead(dataDir: String, account: String, chatRoomId: String, eventSeq: Long): String?
    @JvmStatic external fun ackPush(dataDir: String, account: String, ackId: String)
    /**
     * A push of a plugin's kind (`simSend`, plans/archive/Comms-Messaging2.md §2), opened with the keys of `account`: its JSON to
     * the phone APK's plugin of that kind (src/sim.rs), dropped in a build without it. The app names no plugin class,
     * so what passes to one goes through Rust. On the native code's thread, never the main one.
     */
    @JvmStatic external fun pluginPush(dataDir: String, account: String, kind: String, json: String)
    /**
     * One contacts sync of `account` ([ContactsSync.perform], plans/archive/Comms-Messaging2.md §4): the phone's state as JSON in,
     * Rust's CardDAV requests made, and `{plan, period}` or `{error: unauthorized | failed | off, message, period}` out
     * (src/contacts.rs). On the sync adapter's thread, never the main one.
     */
    @JvmStatic external fun contactsSync(dataDir: String, account: String, localJson: String): String?
    /**
     * A fix of a live location share ([LocationShareService]; JSON, empty for none: a point that waited) to Rust, the
     * host command `report_location`, which keeps the newest point and sends it with the account's device key: what it
     * came to, as JSON (`{state: sent | waiting | dropped | idle | stopped, waitMs, reason}`). Not on the main thread.
     */
    @JvmStatic external fun reportLocation(dataDir: String, account: String, shareId: String, fix: String): String?
    /**
     * A share stopped on the account's server (the notification's Stop, notifications off; [LocationStops]), with
     * `onlySentHere` only while this phone sends it: `stopped`, `gone`, `signedOut`, or `retry` (no answer yet). Not on
     * the main thread.
     */
    @JvmStatic external fun stopLocation(dataDir: String, account: String, shareId: String, onlySentHere: Boolean): String?
    /**
     * A share read again from its server with the account's device key (`get#AppShare`), to confirm its changed
     * audience: `{state: ok, share}` (the share as `LocationShare.Sent.of` reads it, all of it the server's), `{state:
     * gone}` (let go) or `{state: retry}` (kept paused). Not on the main thread.
     */
    @JvmStatic external fun readLocationShare(dataDir: String, account: String, shareId: String): String?
    /** A share confirmed again (its JSON from [readLocationShare]): Rust reports it with that audience as the confirmed one. */
    @JvmStatic external fun beginLocation(json: String): Boolean
    /** A share no longer sent by the location service: Rust's reporter of it goes too. */
    @JvmStatic external fun forgetLocation(account: String, shareId: String)
    @JvmStatic external fun vaultLock()
    /**
     * What another app shared (src/share.rs): kept and told to the shell's Share to; `subject` "" for none, `files` the
     * copies [SharedFiles] made, JSON `[{path, name, contentType}]` ("[]" for none).
     */
    @JvmStatic external fun shared(text: String, subject: String, files: String)
    /**
     * The autofill service's call (src/autofill.rs): `op` matches, values, unlock, others or addApp, with the request's
     * JSON and an item; answers JSON, `{"error"}` when refused. Never on the main thread: it may ask the server.
     */
    @JvmStatic external fun autofill(dataDir: String, op: String, request: String, vaultId: String, itemId: String): String?
    /**
     * The Credential Manager provider's call (src/passkey.rs): `op` allowlist, unlock, passwords, passkeys,
     * createBegin, password, assert, register or saveRequest, with the caller's JSON and an item; answers JSON,
     * `{"error", "domError"}` when refused. Never on the main thread: it may ask the server.
     */
    @JvmStatic external fun passkey(dataDir: String, op: String, request: String, vaultId: String, itemId: String): String?
    /**
     * A sign-in the OS asked to save, saved on the person's pick (src/autofill.rs `save`): to `itemId`'s password, or
     * as a new one in `vaultId` when `itemId` is ""; the password apart from the JSON as UTF-8 bytes the caller clears.
     * Answers `{"saved": true}` or `{"error"}`. Never on the main thread.
     */
    @JvmStatic external fun autofillSave(
        dataDir: String, request: String, vaultId: String, itemId: String, name: String, username: String, password: ByteArray,
    ): String?
    /**
     * Download `revision` of an account's offline map package ([PackageDownloadWorker], plans/archive/Maps-Offline.md §2.4), on
     * the worker's thread: [PackageDownloadRules.DONE] when it ended (installed, refused, cancelled, stale), or
     * [PackageDownloadRules.RETRY] to be tried again from its kept part. `runner` is the work's id; on its `last` run a
     * failure is told as final.
     */
    @JvmStatic external fun packageDownload(
        dataDir: String,
        account: String,
        packageId: String,
        revision: Long,
        runner: String,
        last: Boolean,
    ): Int
    /** The worker's last run failed before Rust answered (an exception): the download's state is made final. */
    @JvmStatic external fun packageGiveUp(account: String, packageId: String, revision: Long, runner: String)
    /** WorkManager stopped the work `runner`: Rust stops its download at its next range and keeps its part. */
    @JvmStatic external fun packagePause(account: String, packageId: String, runner: String)

    /**
     * The app's screen went (the phone locked, or another app came to the front): every vault session locks
     * (plans/archive/Vault-Instances.md V5). Nothing to lock before the library is loaded.
     */
    fun lockVault() {
        if (ready != true) return
        try {
            vaultLock()
        } catch (err: Throwable) {
            Log.e(TAG, "The vault was not locked", err)
        }
    }

    /** [pageTapped], once the library is loaded. */
    fun pageTappedSafe() {
        if (ready != true) return
        try {
            pageTapped()
        } catch (err: Throwable) {
            Log.w(TAG, "A tap was not told", err)
        }
    }

    /** The library loaded and given the context; whether it may make requests (its TLS verifier started). */
    @Synchronized
    fun ensure(context: Context): Boolean {
        ready?.let { return it }
        val done = try {
            System.loadLibrary("moqui_mobile")
            init(context.applicationContext, dataDir(context))
        } catch (err: Throwable) {
            Log.e(TAG, "The app's library did not load", err)
            false
        }
        ready = done
        watchScreenOff(context.applicationContext)
        return done
    }

    /**
     * Every vault session locks with the OS's lock (the screen off), in any process of the app: the app's screen locks
     * it at its onStop, but a process the OS started for the autofill or the Credential Manager provider has none, and
     * a vault opened there stayed open past the phone's lock. Registered once, with the library.
     */
    private fun watchScreenOff(context: Context) {
        if (screenOffWatched) return
        screenOffWatched = true
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                when (intent.action) {
                    Intent.ACTION_SCREEN_OFF -> lockVault()
                    // A screen-on locks too, then notes the wake. Android 14+ sends SCREEN_OFF and SCREEN_ON as one
                    // delivery group (one matching key, most recent only) held back while the process is cached: a
                    // process the OS started for the autofill or the provider, cached between requests, gets only the
                    // SCREEN_ON, the SCREEN_OFF replaced by it, so the lock rides on the screen-on. It never locks a
                    // session the person just opened: a screen-on comes before the lock screen is passed, and one
                    // held back reaches the process as it becomes active, before any unlock there.
                    Intent.ACTION_SCREEN_ON -> {
                        lockVault()
                        noteAwake()
                    }
                    // past the lock screen: the sleep before is counted no more (guardVault)
                    Intent.ACTION_USER_PRESENT -> noteAwake()
                }
            }
        }
        val filter = IntentFilter(Intent.ACTION_SCREEN_OFF).apply {
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_USER_PRESENT)
        }
        // a system broadcast reaches a receiver that is not exported
        ContextCompat.registerReceiver(context, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
    }

    /**
     * The device is awake now (the screen on, the person past the lock screen, a vault key opened by a biometric or
     * the lock screen): a sleep before this is not counted by the next [guardVault], which would lock a session the
     * person just opened. The screen-off before the sleep locked what was open then.
     */
    fun noteAwake() {
        synchronized(this) { asleepBefore = SystemClock.elapsedRealtime() - SystemClock.uptimeMillis() }
    }

    private var screenOffWatched = false

    /**
     * Before the autofill or the Credential Manager provider answers from a vault session: one the OS's lock should
     * have locked is locked now, not after a screen-off broadcast still queued (a process the OS unfroze for this
     * request gets it late). The screen off, the device locked, or the device asleep since the last check
     * (elapsedRealtime gains on uptime only in deep sleep, which comes with the screen off): every session locks.
     */
    fun guardVault(context: Context) {
        val power = context.getSystemService(PowerManager::class.java)
        val keyguard = context.getSystemService(KeyguardManager::class.java)
        val asleep = SystemClock.elapsedRealtime() - SystemClock.uptimeMillis()
        val slept = synchronized(this) {
            val before = asleepBefore
            asleepBefore = asleep
            before >= 0 && asleep - before > SLEPT_MS
        }
        if (power?.isInteractive == false || keyguard?.isDeviceLocked == true || slept) lockVault()
    }

    /** The device's time asleep at the last [guardVault] or [noteAwake] (-1 before the first). */
    private var asleepBefore = -1L

    /** More sleep than this since the last check is a sleep (the clocks' rounding stays well below). */
    private const val SLEPT_MS = 1_000L

    /** The app's data directory, whose `client` is the Rust client's (Tauri's app_data_dir). */
    fun dataDir(context: Context): String = context.applicationContext.dataDir.absolutePath

    /** `task` on the push opener's thread (never network work); a failure is logged. */
    fun open(task: () -> Unit) {
        opener.execute {
            try {
                task()
            } catch (err: Throwable) {
                Log.e(TAG, "Opening a push failed", err)
            }
        }
    }

    @JvmStatic external fun callTell(what: String, json: String)

    /** An encoded VP8 frame of the screen share for its leg (`ScreenShare`, Rust's `screen.rs`). */
    @JvmStatic external fun screenFrame(data: ByteArray, ptsUs: Long)

    /** The screen share's projection stopped: its leg goes. */
    @JvmStatic external fun screenEnded()

    /**
     * Tell the shell's call screen what the native call did (`audio`: its route and routes; `pip`: picture-in-picture
     * on or off; `hold`: Telecom holds or resumes the call), when the library is loaded; nothing otherwise.
     */
    fun tellPage(what: String, json: String) {
        if (ready != true) return
        try {
            callTell(what, json)
        } catch (err: Throwable) {
            Log.w(TAG, "The page was not told of $what", err)
        }
    }

    @JvmStatic external fun mediaAction(what: String, position: Double)

    /**
     * A button of the media notification ([MediaPlayback]): the server page that plays the media hears it; `position`
     * in seconds, or -1. Nothing before the library is loaded.
     */
    fun mediaActionSafe(what: String, position: Double) {
        if (ready != true) return
        try {
            mediaAction(what, position)
        } catch (err: Throwable) {
            Log.w(TAG, "The page was not told of the media's $what", err)
        }
    }

    /** What the mesh radio of connection `conn` read ([MeshRadio]): bytes from USB, or one Bluetooth notification. */
    @JvmStatic external fun meshData(conn: Long, data: ByteArray)

    /** The mesh radio of connection `conn` was lost: unplugged, out of range. */
    @JvmStatic external fun meshClosed(conn: Long, reason: String)

    /** The activity started or stopped: a mesh radio not kept in the background is open only while it is started. */
    @JvmStatic external fun meshForeground(inFront: Boolean)

    fun meshDataSafe(conn: Long, data: ByteArray) {
        if (ready != true) return
        try {
            meshData(conn, data)
        } catch (err: Throwable) {
            Log.w(MeshRadio.TAG, "The mesh radio's data was not passed on", err)
        }
    }

    fun meshClosedSafe(conn: Long, reason: String) {
        if (ready != true) return
        try {
            meshClosed(conn, reason)
        } catch (err: Throwable) {
            Log.w(MeshRadio.TAG, "The mesh radio's loss was not passed on", err)
        }
    }

    /** The activity started or stopped; nothing before the library is loaded (its setup opens the radios). */
    fun meshForegroundSafe(inFront: Boolean) {
        if (ready != true) return
        try {
            meshForeground(inFront)
        } catch (err: Throwable) {
            Log.w(MeshRadio.TAG, "The mesh radio was not told the app's ${if (inFront) "start" else "stop"}", err)
        }
    }

    @JvmStatic external fun siteSignInDone(site: String, cookie: String)

    /** The sign-in screen of a site closed ([SiteSignIn]): the page that asked hears the cookie, or none (""). */
    fun siteSignInDoneSafe(site: String, cookie: String) {
        if (ready != true) return
        try {
            siteSignInDone(site, cookie)
        } catch (err: Throwable) {
            Log.w(TAG, "The page was not told of the $site sign-in", err)
        }
    }

    /** The accounts signed in here. */
    fun accounts(context: Context): List<String> {
        if (!ensure(context)) return emptyList()
        return accountIds(dataDir(context))?.split('\n')?.filter { it.isNotBlank() } ?: emptyList()
    }

    /** `task` on the native code's own thread; a failure is logged. */
    fun work(task: () -> Unit) {
        worker.execute {
            try {
                task()
            } catch (err: Throwable) {
                Log.e(TAG, "Native work failed", err)
            }
        }
    }
}
