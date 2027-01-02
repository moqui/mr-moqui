// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.hardware.Sensor
import android.hardware.SensorManager
import android.hardware.TriggerEvent
import android.hardware.TriggerEventListener
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.location.LocationRequest
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.provider.Settings
import android.util.Log
import android.view.MotionEvent
import android.view.View
import android.view.ViewTreeObserver
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * An app's own rule for each fix before it is kept for a share sent from this phone, privacy zones for one: the class
 * the string `location_fix_filter` names (empty, so none, by default), made once with no arguments. It gets the share's
 * account and id and the fix as [LocationShareService] makes it (latitude, longitude, time, accuracy, heading, speed,
 * battery), and answers the fix to keep, changed or not, or null to keep none for that share. It runs on the storage
 * thread for every fix: keep it quick and quiet (no position in a log).
 */
interface LocationFixFilter {
    fun filter(context: Context, account: String, shareId: String, fix: JSONObject): JSONObject?
}

/**
 * Live location sent from this phone (plans/archive/Location-Sharing.md §3.4): a share the person started, or took over with
 * Send from this device, on the Maps page, sent by [LocationShareService], a foreground service of type location, also
 * while the app is in the background, with its notification ("Sharing your location with Sam until 15:30", Stop) for as
 * long as it runs. It is started from the page's Share while the app is in front ([start], the host command
 * `location_share_start`), and again for the same shares after a phone restart only when the person allowed location
 * all the time ([booted]), and only once the person said Send in the
 * app's own dialog, whose words (whom with, until when) are the server's: that dialog, not the page, is the control. The page asks [allow] first, which gives
 * the reason before Android's question. Each fix goes to Rust (`Native.reportLocation`, the host command
 * `report_location`) on this object's own thread ([work]), never the native code's shared one, which pushes and a
 * call's hang-up use; Rust sends each batch with the account's device key within 15 seconds. A share
 * stops at its end, on a 410 or 404, when another device sends it, at a sign-out or removal of its account
 * ([forgetAccount]), on Stop, when notifications are turned off and when the location permission is taken away; Stop
 * and notifications off stop it on the server too, durably ([LocationStops]). No position is logged.
 */
object LocationShare {
    internal const val TAG = "moqui-location"
    internal const val CHANNEL = "location-sharing"
    /** Not a call's (7301) nor the screen share's (7302): each shows while it runs. */
    internal const val NOTIFICATION_ID = 7303
    internal const val ACTION_STOP = "org.moqui.mobile.LOCATION_STOP"
    /** The notification was dismissed (Android 14+ lets the person): it is shown again while the shares are sent. */
    internal const val ACTION_REPOST = "org.moqui.mobile.LOCATION_REPOST"
    const val ASK_LOCATION = 4
    /** "Allow all the time", asked after a share starts ([keepOn]): its answer needs nothing more. */
    const val ASK_BACKGROUND = 41
    private const val PREFS = "moqui-location"
    /** The shares sent from here, kept for a phone restart ([save]). */
    private const val SAVED = "active"
    /** The paused shares, kept beside them ([keepPaused]). */
    private const val PAUSED = "paused"
    /** Only one Resume dialog, even if the app briefly loses focus. */
    private var resuming = false
    internal const val RESTART_ID = 7308
    /**
     * The intent action of the notification's extra button: an app built from this code names it with the string
     * `location_notification_action` (empty, so none, by default). The button opens the app's activity with this
     * action, and the app's own code (a shell extension) acts on it, so the person acts in the app, never in the
     * notification alone.
     */
    const val ACTION_EXTRA = "org.moqui.mobile.LOCATION_EXTRA"
    private val held = LocationRules.Consent()
    // A pending confirmation cannot resurrect a share after Stop or sign-out.
    private var revision = 0L
    /** The longest [allow] waits for the person's answer. */
    private const val ASK_WAIT_S = 60L

    /** The reports and stops of the shares, on a thread of their own: a slow server holds up nothing else. */
    private val worker = Executors.newSingleThreadExecutor { task -> Thread(task, "moqui-location") }

    /** A share sent from here. */
    data class Sent(
        val account: String,
        val shareId: String,
        val thruMs: Long,
        val approximate: Boolean,
        val intervalMs: Long,
        val audience: String,
        /** The end as the server words it in the owner's zone: "15:30", or "Fri 09:00" when not today. */
        val untilText: String,
        /** It runs until its owner stops it: its server moves its end forward, so the phone does not end it at [thruMs]. */
        val ongoing: Boolean = false,
        /** The share as Rust gave it ([of]), kept so a phone restart sends it again ([LocationShare.restore]). */
        val json: String = "",
        val keepTrail: Boolean = false,
        val audienceVersion: Long = 0,
        val fromMs: Long = 0,
        val generation: Any = Any(),
        /** A later end its server answered for a share with an end, which the person has not confirmed here (0: none). */
        val laterMs: Long = 0,
        /** The later end the person said Not now to: the share stops on its server at the end they confirmed. */
        val refusedMs: Long = 0,
    ) {
        val scope get() = LocationRules.Scope(account, shareId, audience, audienceVersion, approximate, keepTrail, ongoing, thruMs)
        val stopDeadline get() = if (ongoing) Long.MAX_VALUE else thruMs
        /** The last end known of it, the one its server moved on to too: a stop of it is tried until then. */
        val lastEnd get() = LocationRules.lastEnd(ongoing, thruMs, laterMs)
        /** The last end its server named, an ongoing one's too, which the server moves on only while it is sent. */
        val heardEnd get() = maxOf(thruMs, laterMs)
        val key: String get() = LocationRules.stopKey(account, shareId)

        /** The share as it is kept on the phone: as Rust gave it, with its server's later end and what was said to it. */
        fun kept(): String =
            runCatching { JSONObject(json).put("laterMs", laterMs).put("refusedMs", refusedMs).toString() }.getOrDefault(json)

        companion object {
            /** A share as it was [kept]; null when not one. */
            fun ofKept(text: String): Sent? {
                val o = runCatching { JSONObject(text) }.getOrNull() ?: return null
                return of(text)?.copy(laterMs = o.optLong("laterMs"), refusedMs = o.optLong("refusedMs"))
            }

            /** A share as Rust gives it, all of it the server's (`read_share`), with its account; null when not one. */
            fun of(json: String): Sent? = try {
                val o = JSONObject(json)
                Sent(
                    o.getString("account"), o.getString("shareId"), o.getLong("thruDate"), o.optBoolean("approximate"),
                    o.getLong("intervalSeconds") * 1000L, o.optString("audience"), o.optString("untilText"),
                    o.optBoolean("ongoing"), json, o.optBoolean("keepTrail"), o.optLong("audienceVersion"), o.optLong("fromDate")
                )
            } catch (err: Exception) {
                Log.w(TAG, "Not a share to send: ${err.message}")
                null
            }
        }
    }

    private val shares = LinkedHashMap<String, Sent>()

    @Volatile private var fixFilter: LocationFixFilter? = null
    @Volatile private var fixFilterNamed: Boolean? = null

    /**
     * The fix (JSON text) as it is kept for `share`: through the app's [LocationFixFilter] when its build names one
     * ([LocationRules.filtered]); null keeps none. A named filter that does not load keeps no fix at all.
     */
    internal fun filtered(context: Context, share: Sent, fix: String, original: Long): LocationQueue.Kept? {
        val named = fixFilterNamed ?: synchronized(this) {
            fixFilterNamed ?: context.getString(R.string.location_fix_filter).trim().let { name ->
                if (name.isNotEmpty()) fixFilter = try {
                    Class.forName(name).getDeclaredConstructor().newInstance() as LocationFixFilter
                } catch (err: Throwable) {
                    Log.e(TAG, "The fix filter $name did not load: no fix is kept", err)
                    null
                }
                (name.isNotEmpty()).also { fixFilterNamed = it }
            }
        }
        val filter = fixFilter
        val result = LocationRules.filtered(named, filter?.let { f -> { text: String ->
            f.filter(context, share.account, share.shareId, JSONObject(text))?.toString()
        } }, fix) ?: return null
        // Rebuild a fresh record. A filter cannot change the timestamp, add private fields,
        // or bypass the share's precision even if Android supplied a precise position.
        return runCatching {
            val answer = JSONObject(result)
            fun number(name: String) = (answer.get(name) as Number).toDouble()
            val lat = number("latitude")
            val lon = number("longitude")
            if (original < share.fromMs || !LocationRules.validFix(lat, lon, number("time"), original, System.currentTimeMillis())) return null
            val (latitude, longitude) = if (share.approximate) LocationRules.cell(lat, lon) else lat to lon
            val time = if (share.approximate) maxOf(share.fromMs, original / 60_000 * 60_000) else original
            val out = JSONObject().put("latitude", latitude).put("longitude", longitude).put("time", time)
            for ((name, max) in mapOf("accuracy" to 1e7, "heading" to 360.0, "speed" to 1000.0, "battery" to 100.0)) {
                if (!answer.has(name)) continue
                val value = number(name)
                if (value !in 0.0..max) return null
                when {
                    name == "battery" -> if (value % 1.0 == 0.0) out.put(name, value.toInt()) else return null
                    !share.approximate -> out.put(name, value)
                    name == "accuracy" -> out.put(name, maxOf(1_000.0, kotlin.math.ceil(value / 1_000) * 1_000))
                }
            }
            LocationQueue.Kept(time, out.toString())
        }.getOrNull()
    }

    /**
     * The shares whose audience grew after the person's Send (a script, or another device, adding people or a group):
     * not sent until the person confirms the new audience in the app ([confirmPaused]); and those at the end the person
     * agreed to while their server says a later one. Reached by [paused], which reads those kept first.
     */
    private val pausedShares = LinkedHashMap<String, Sent>()
    private var pausedRead = false
    internal const val PAUSED_ID = 7306
    /** How long a page of this app has to say that the person extended a share in it, before they are asked. */
    private const val EXTENDED_HERE_MS = 5_000L

    /** The app is in front (MainActivity's resume and pause): the service starts only then. */
    @Volatile var foreground = false

    @Volatile private var answer: CountDownLatch? = null

    @Synchronized
    fun sent(): List<Sent> = shares.values.toList()

    /**
     * A share no longer sent from here: Rust's reporter goes with it (`Native.forgetLocation`), so the page's status
     * and Rust agree. Whether it was sent.
     */
    @Synchronized
    internal fun remove(key: String, context: Context? = app): Boolean {
        revision++
        LocationRules.parseStopKey(key)?.let { held.revoke(it.first) }
        val gone = shares.remove(key)
        if (context == null) pausedShares.remove(key) else if (paused(context).remove(key) != null) keepPaused(context)
        context?.let {
            save(it, key)
            LocationQueue.drop(it.applicationContext, key)
            quiet(it)
        }
        if (gone == null) return false
        try {
            Native.forgetLocation(gone.account, gone.shareId)
        } catch (err: Throwable) {
            Log.w(TAG, "Rust was not told share ${gone.shareId} is no longer sent: ${err.message}")
        }
        return true
    }

    /** The application, once a share was started or restored: where the shares and their fixes are kept. */
    @Volatile private var app: Context? = null

    /**
     * The shares sent from here kept in the app's preferences, so a phone restart, or a process Android ended, sends
     * them again ([restore]). Only what the server said of each (`read_share`), never a position.
     */
    @Synchronized
    private fun save(context: Context, removed: String? = null) {
        keep(context, SAVED, (stored(context) + sent()).associateBy { it.key }.values.filter { it.key != removed })
    }

    /**
     * The shares kept by [save] that have not ended on the phone at `nowMs`. One that ended while its server says a later
     * end is dealt with as the service does at the end: stopped on its server after a Not now, else paused and asked about.
     */
    @Synchronized
    internal fun saved(context: Context, nowMs: Long = System.currentTimeMillis()): List<Sent> {
        val (expired, live) = stored(context).partition { LocationRules.endsHere(it.ongoing, it.thruMs, nowMs) }
        for (share in expired) {
            remove(share.key, context)
            if (LocationRules.stopsAtEnd(share.ongoing, share.thruMs, share.laterMs, nowMs, share.refusedMs))
                LocationStops.add(context, share.account, share.shareId, share.laterMs, onlySentHere = true)
            else if (LocationRules.asksAtEnd(share.ongoing, share.thruMs, share.laterMs, nowMs, share.refusedMs))
                hold(context, share, extended = true)
        }
        return live
    }

    private fun stored(context: Context): List<Sent> = kept(context, SAVED)

    /** The shares kept under the preference `name`. */
    private fun kept(context: Context, name: String): List<Sent> {
        val text = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(name, null) ?: return emptyList()
        val list = runCatching { JSONArray(text) }.getOrNull() ?: return emptyList()
        return (0 until list.length()).mapNotNull { Sent.ofKept(list.optString(it)) }
    }

    private fun keep(context: Context, name: String, shares: Collection<Sent>) {
        val list = JSONArray()
        shares.forEach { if (it.json.isNotEmpty()) list.put(it.kept()) }
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(name, list.toString()).apply()
        LocationWatchWorker.keep(context, allKept(context).isNotEmpty())
    }

    /** The shares kept on the phone, sent from here (or to be sent again) and paused. */
    private fun allKept(context: Context): List<Sent> = kept(context, SAVED) + kept(context, PAUSED)

    /**
     * The shares kept on the phone looked at from outside the service, by [LocationWatchWorker] and as the app or its
     * service starts: with the location permission gone each is stopped on its server, durably ([stopAll]); with it there
     * they stay as they are, and the next app open asks to resume one not sent ([appOpened]). One that ended while no
     * process was there is let go, as the service would have ([saved]); a paused one only once its server says so
     * ([readEnded], [confirmPaused]), as this runs on the main thread too. What it came to ([LocationRules.keptCheck]).
     */
    @Synchronized
    internal fun checkKept(context: Context): String {
        val app = context.applicationContext
        // while the service sends, a share's end is its own to see
        if (shares.isEmpty()) saved(app)
        val kept = allKept(app)
        val check = LocationRules.keptCheck(kept.size, permitted(app))
        if (check == "stop") {
            val sending = shares.isNotEmpty()
            Log.i(TAG, "The location permission is gone: the shares kept here stop")
            stopAll(app, onlySentHere = true)
            app.getSystemService(NotificationManager::class.java)?.cancel(RESTART_ID)
            if (sending) changed(app)
        } else LocationWatchWorker.keep(app, check == "keep")
        return check
    }

    /**
     * The paused shares whose last end heard has passed, read from their servers by [LocationWatchWorker], so its look ends
     * with the last: one that ended, or is another device's now, is let go; one extended meanwhile takes its later end and
     * goes on waiting for the person ([confirmPaused]), as does one not read (no network), but not for ever
     * ([LocationRules.pausedOver]). Not on the main thread.
     */
    internal fun readEnded(context: Context) {
        val app = context.applicationContext
        val now = System.currentTimeMillis()
        val ended = synchronized(this) { paused(app).values.filter { now >= it.heardEnd } }
        if (ended.isEmpty() || !Native.ensure(app)) return
        for (was in ended) {
            val (outcome, share) = readAgain(app, was)
            if (LocationRules.pausedOver(outcome, was.heardEnd, now)) letGo(app, was)
            else if (share != null && share.thruMs > was.heardEnd) synchronized(this) {
                if (paused(app)[was.key]?.generation === was.generation) {
                    paused(app)[was.key] = was.copy(laterMs = share.thruMs)
                    keepPaused(app)
                }
            }
        }
    }

    /** `was` read again from its server: what it came to ([LocationRules.readOutcome]), and the share when it is `ok`. */
    private fun readAgain(app: Context, was: Sent): Pair<String, Sent?> {
        val read = try {
            JSONObject(Native.readLocationShare(Native.dataDir(app), was.account, was.shareId) ?: "{}")
        } catch (err: Throwable) {
            JSONObject()
        }
        val share = read.optJSONObject("share")?.toString()?.let { Sent.of(it) }
        return LocationRules.readOutcome(read.optString("state"), share != null) to share
    }

    /** A paused share that is no longer this device's to send: kept no more. */
    @Synchronized
    private fun letGo(app: Context, was: Sent) {
        if (paused(app)[was.key]?.generation === was.generation) {
            paused(app).remove(was.key)
            keepPaused(app)
        }
        Log.i(TAG, "Share ${was.shareId} is over, or no longer this device's to send: let go")
    }

    /** The paused shares, those kept before Android ended the process too. */
    @Synchronized
    private fun paused(context: Context): LinkedHashMap<String, Sent> {
        if (!pausedRead) {
            pausedRead = true
            for (share in kept(context, PAUSED)) pausedShares.putIfAbsent(share.key, share)
        }
        return pausedShares
    }

    /** [paused] written to the preferences, after each change of it. */
    @Synchronized
    private fun keepPaused(context: Context) = keep(context, PAUSED, paused(context).values)

    /**
     * The shares the person had on before a phone restart or the end of the process (`why`): sent from here again, each
     * begun again in Rust with the audience the person confirmed, which the server checks on each report (a changed
     * audience pauses it, as any report does). The shares restored.
     */
    @Synchronized
    internal fun restore(context: Context, why: String): List<Sent> {
        val appContext = context.applicationContext
        app = appContext
        val kept = saved(appContext)
        if (kept.isEmpty()) return emptyList()
        if (!Native.ensure(appContext)) {
            Log.w(TAG, "The shares were not restored ($why): the native code did not start")
            return emptyList()
        }
        val restored = ArrayList<Sent>()
        for (share in kept) {
            if (synchronized(this) { shares.containsKey(share.key) }) continue
            val begun = try {
                Native.beginLocation(share.json)
            } catch (err: Throwable) {
                Log.w(TAG, "Rust did not take share ${share.shareId} again ($why): ${err.message}")
                false
            }
            if (!begun) continue
            synchronized(this) { shares[share.key] = share }
            restored.add(share)
        }
        if (restored.isNotEmpty()) Log.i(TAG, "${restored.size} shares are sent again ($why)")
        // a later end heard before the process ended and not answered yet
        for (share in restored) if (asksAhead(share)) laterHeard(appContext, share.key)
        return restored
    }

    /**
     * Android refused the service (started from the background with no "Allow all the time"): the shares are no longer
     * sent now, but stay kept, and the next app open asks to resume them ([appOpened]).
     */
    internal fun unload() {
        val gone = synchronized(this) { shares.values.toList().also { shares.clear() } }
        for (share in gone) runCatching { Native.forgetLocation(share.account, share.shareId) }
    }

    /**
     * The end of a share as its server last answered it: an ongoing share's moves forward; for one with an end the
     * person's Send named, a later one is asked about when it is first heard ([laterHeard]), and at that end when
     * nobody answered ([LocationRules.asksAtEnd]).
     */
    internal fun moved(key: String, thruMs: Long) {
        val ongoing = synchronized(this) {
            val share = shares[key] ?: return
            if (!share.ongoing) {
                val later = if (thruMs > share.thruMs) thruMs else 0L
                if (later == share.laterMs) return
                shares[key] = share.copy(laterMs = later)
            } else {
                if (thruMs <= share.thruMs) return
                shares[key] = share.copy(thruMs = thruMs, json = runCatching { JSONObject(share.json).put("thruDate", thruMs).toString() }.getOrDefault(share.json))
            }
            share.ongoing
        }
        val context = app ?: return
        save(context)
        if (!ongoing) laterHeard(context, key)
    }

    private fun asksAhead(share: Sent): Boolean =
        LocationRules.asksAhead(share.ongoing, share.thruMs, share.laterMs, System.currentTimeMillis(), share.refusedMs)

    /**
     * The end of the share `key` moved on its server: the person is asked now with the app in front, else a notice says
     * so, and the share is sent to the end they agreed to meanwhile. A moment later, as the person's own Extend in this
     * app says so itself ([extendedHere]) and is not asked about.
     */
    private fun laterHeard(context: Context, key: String) {
        quiet(context)
        Handler(Looper.getMainLooper()).postDelayed({
            if (current(key)?.let { asksAhead(it) } == true) {
                if (foreground) confirmPaused(context)
                else pausedNotice(context, R.string.location_extended_title, R.string.location_extended_ahead_text)
            }
        }, EXTENDED_HERE_MS)
    }

    /** With no share left to ask about, the notice that asks to open the app goes. */
    private fun quiet(context: Context) {
        if (synchronized(this) { paused(context).isEmpty() && shares.values.none { asksAhead(it) } })
            context.getSystemService(NotificationManager::class.java)?.cancel(PAUSED_ID)
    }

    /**
     * The person extended a share in a page of this app (`location_share_extended`, after their tap): `json` is the
     * share as its server says it now, sent on to its new end with no question, as they chose it here. One that differs
     * in anything else is asked about as ever. Whether it was taken.
     */
    @JvmStatic
    fun extendedHere(context: Context, json: String): Boolean {
        val app = context.applicationContext
        val share = Sent.of(json) ?: return false
        this.app = app
        val taken = synchronized(this) {
            val sent = shares[share.key]
            val stopped = paused(app)[share.key]
            when {
                sent != null && LocationRules.extends(sent.scope, share.scope) -> {
                    shares[share.key] = share.copy(generation = sent.generation)
                    true
                }
                stopped != null && LocationRules.extends(stopped.scope, share.scope) &&
                    runCatching { Native.beginLocation(json) }.getOrDefault(false) -> {
                    paused(app).remove(share.key)
                    keepPaused(app)
                    shares[share.key] = share
                    true
                }
                else -> false
            }
        }
        if (!taken) return false
        save(app)
        quiet(app)
        try {
            ContextCompat.startForegroundService(app, Intent(app, LocationShareService::class.java))
        } catch (err: Exception) {
            Log.w(TAG, "The location service did not start again: ${err.message}")
            remove(share.key)
            return false
        }
        return true
    }

    /** Whether the phone may read the location with the app in the background ("Allow all the time"). */
    fun background(context: Context): Boolean = permitted(context) &&
        (Build.VERSION.SDK_INT < 29 ||
            context.checkSelfPermission(Manifest.permission.ACCESS_BACKGROUND_LOCATION) == PackageManager.PERMISSION_GRANTED)

    /** The share sent from here by its key, as it is now; null once it is no longer sent. */
    @Synchronized
    fun current(key: String): Sent? = shares[key]

    /** The shares of `account` sent from here now, a JSON list of ids (`location_share_status`). */
    @JvmStatic
    fun sending(account: String): String = JSONArray(sent().filter { it.account == account }.map { it.shareId }).toString()

    /** The confirmations of paused shares, one at a time, waiting for the person: apart from the reports' thread. */
    private val confirmer = Executors.newSingleThreadExecutor { task -> Thread(task, "moqui-location-confirm") }

    private fun confirming(task: () -> Unit) {
        confirmer.execute {
            try {
                task()
            } catch (err: Throwable) {
                Log.e(TAG, "A paused share's confirmation failed", err)
            }
        }
    }

    /** `task` on the location thread; a failure is logged. */
    internal fun work(task: () -> Unit) {
        worker.execute {
            try {
                task()
            } catch (err: Throwable) {
                Log.e(TAG, "Location work failed", err)
            }
        }
    }

    fun fine(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED

    fun coarse(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED

    /** Whether the app may read the location: precise for `exact`, at least approximate otherwise. */
    fun permitted(context: Context, exact: Boolean = false): Boolean =
        if (exact) fine(context) else fine(context) || coarse(context)

    internal fun notificationsShown(context: Context): Boolean {
        if (!NotificationManagerCompat.from(context).areNotificationsEnabled()) return false
        val channel = context.getSystemService(NotificationManager::class.java)?.getNotificationChannel(channelId(context))
        return channel == null || channel.importance != NotificationManager.IMPORTANCE_NONE
    }

    /**
     * Before a share from this phone: the location permission, asked after the app's dialog that says why. An exact
     * share asks for precise and approximate (the person may give either; given approximate only, it sends the phone's
     * approximate fixes), once; an approximate share asks for approximate alone, so where precise was never given the
     * phone itself gives approximate fixes (about 3 km² on Android 12+). Whether the app may read the location now: false
     * on Not now or a dismissed dialog. Waits for the answer, so never on the main thread.
     */
    @JvmStatic
    fun allow(context: Context, exact: Boolean): Boolean {
        val app = context.applicationContext
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val wanted = LocationRules.permissionsToAsk(exact, fine(app), coarse(app), prefs.getBoolean("askedFine", false))
        if (wanted.isEmpty()) return permitted(app)
        val activity = CallManager.appActivity() ?: return false
        val names = wanted.map { if (it == "fine") Manifest.permission.ACCESS_FINE_LOCATION else Manifest.permission.ACCESS_COARSE_LOCATION }
        val waiting = CountDownLatch(1)
        answer = waiting
        var asked = false
        Handler(Looper.getMainLooper()).post {
            if (activity.isFinishing || activity.isDestroyed) {
                waiting.countDown()
                return@post
            }
            ObscuredTouches.show(
                android.app.AlertDialog.Builder(activity)
                    .setTitle(R.string.ask_location_title)
                    .setMessage(if (exact) R.string.ask_location_reason else R.string.ask_location_reason_approximate)
                    .setPositiveButton(R.string.ask_continue) { _, _ ->
                        asked = true
                        // asked only now that Android's question is: a Not now asks again at the next share
                        prefs.edit().putBoolean("asked", true).apply { if ("fine" in wanted) putBoolean("askedFine", true) }.apply()
                        activity.requestPermissions(names.toTypedArray(), ASK_LOCATION)
                    }
                    .setNegativeButton(R.string.ask_not_now, null)
                    .setOnDismissListener { if (!asked) waiting.countDown() }
            )
        }
        waiting.await(ASK_WAIT_S, TimeUnit.SECONDS)
        answer = null
        // Not now, or the dialog dismissed: no share, whatever was given before
        return LocationRules.allowed(asked, permitted(app))
    }

    /** Android's question was answered ([MainActivity.onRequestPermissionsResult]). */
    fun answered() {
        answer?.countDown()
    }

    /**
     * The page's Share (`location_share_start`): the share in `json` ({account, shareId, thruDate, approximate,
     * intervalSeconds, audience}, all of it the server's: Rust read it with the account's device key, `get#AppShare`)
     * sent from here by the service from now on. Only with the app in front, the location permission and notifications
     * allowed (the notification is what shows it is sent), and once the person said Send in [confirm]: `started`,
     * `declined` (Not now) or `unavailable`. Waits for the answer, so never on the main thread.
     */
    @JvmStatic
    fun start(context: Context, json: String): String {
        val app = context.applicationContext
        val share = Sent.of(json) ?: return "unavailable"
        ensureChannel(app)
        val before = synchronized(this) { revision }
        val consented = held.take(share.scope, System.currentTimeMillis())
        if (!LocationRules.mayStart(foreground || consented, permitted(app), notificationsShown(app))) {
            Log.i(TAG, "Share ${share.shareId} is not sent by the service: the app is not in front, or location or notifications are off")
            return "unavailable"
        }
        if (!consented && confirm(app, share) != AppQuestion.Said.YES) {
            Log.i(TAG, "Share ${share.shareId} is not sent from this phone: the person said Not now")
            return "declined"
        }
        // sent from now on, no longer paused (a share whose audience changed, confirmed again from the page)
        this.app = app
        synchronized(this) {
            if (before != revision) return "declined"
            val previous = shares[share.key] ?: stored(app).find { it.key == share.key }
            if (previous != null && previous.scope != share.scope) LocationQueue.drop(app, share.key)
            shares[share.key] = share
            if (paused(app).remove(share.key) != null) keepPaused(app)
        }
        save(app)
        quiet(app)
        return try {
            ContextCompat.startForegroundService(app, Intent(app, LocationShareService::class.java))
            // after the share started: what keeps it on through a restart and the phone's battery saving, each said
            // first in the app's own words
            confirming { keepOn(app) }
            "started"
        } catch (err: Exception) {
            Log.w(TAG, "The location service did not start: ${err.message}")
            remove(share.key)
            "unavailable"
        }
    }

    /**
     * The app's own question before a share is sent from this phone: "Send your location from this phone to Sam until
     * 15:30?", Send or Not now, in a native dialog that refuses touches through another app's window
     * ([ObscuredTouches]), with the server's words. A page's script can ask the host to start a share; only the person's
     * Send here starts one. What they said: Send, Not now, or nothing (no activity, no answer in a minute, or the app
     * no longer in front).
     */
    private fun confirm(context: Context, share: Sent): AppQuestion.Said {
        val activity = CallManager.appActivity() ?: return AppQuestion.Said.NOT_SHOWN
        val whom = LocationRules.confirmWhom(share.audience) ?: context.getString(R.string.location_confirm_whom_default)
        val until = if (share.ongoing) context.getString(R.string.location_until_stopped)
            else LocationRules.untilFallback(share.thruMs, System.currentTimeMillis(), h24 = android.text.format.DateFormat.is24HourFormat(context))
        val text = context.getString(
            if (share.approximate) R.string.location_confirm_text_approximate else R.string.location_confirm_text, whom, until
        )
        val said = AppQuestion.ask(
            activity, R.string.location_confirm_title, text, R.string.location_confirm_send, R.string.ask_not_now, ASK_WAIT_S
        )
        return if (said == AppQuestion.Said.YES && !LocationRules.confirmed(true, foreground)) AppQuestion.Said.NONE else said
    }

    /**
     * The confirmation's window before it shows, against tapjacking: other apps' overlays hidden (Android 12+,
     * HIDE_OVERLAY_WINDOWS) and its text kept from accessibility services that are not tools for the person (14+); a
     * touch through another window is refused by the decor view's filter and by [guardSend]. The vault's device memory
     * question guards its window the same way ([VaultConfirm]).
     */
    internal fun guardWindow(dialog: android.app.AlertDialog) {
        val window = dialog.window ?: return
        if (Build.VERSION.SDK_INT >= 31) window.setHideOverlayWindows(true)
        if (Build.VERSION.SDK_INT >= 34) window.decorView.setAccessibilityDataSensitive(View.ACCESSIBILITY_DATA_SENSITIVE_YES)
    }

    /**
     * The shown dialog's Send: touches through another window refused, and enabled only [LocationRules.SEND_DELAY_MS]
     * after each time the dialog gains the window's focus, disabled again as soon as it loses it (another window over
     * it, a notification shade), so a tap meant for what was over it never lands on Send. Also the vault's Remember and
     * Open ([VaultConfirm]), the dialog's positive button too.
     */
    internal fun guardSend(dialog: android.app.AlertDialog) {
        val send = dialog.getButton(android.app.AlertDialog.BUTTON_POSITIVE) ?: return
        send.isEnabled = false
        send.setOnTouchListener { _, event -> LocationRules.obscured(event.flags) }
        val enable = Runnable { if (dialog.isShowing) send.isEnabled = true }
        val decor = dialog.window?.decorView
        val focus = { hasFocus: Boolean ->
            send.removeCallbacks(enable)
            send.isEnabled = false
            if (hasFocus) send.postDelayed(enable, LocationRules.SEND_DELAY_MS)
        }
        decor?.viewTreeObserver?.addOnWindowFocusChangeListener(ViewTreeObserver.OnWindowFocusChangeListener { focus(it) })
        focus(decor == null || decor.hasWindowFocus())
    }

    /**
     * A share whose audience grew after the person's Send (`audienceChanged`), or that goes on past the end they said
     * Send for (`extended`): no longer sent, kept to confirm, and a notification asks the person to open the app, where
     * [confirmPaused] asks again with the server's words.
     */
    @Synchronized
    internal fun pause(context: Context, share: Sent, extended: Boolean = false) {
        if (remove(share.key, context.applicationContext)) hold(context.applicationContext, share, extended)
    }

    /** `share`, no longer sent, kept to ask the person about, with the notice that says so. */
    @Synchronized
    private fun hold(context: Context, share: Sent, extended: Boolean) {
        paused(context)[share.key] = share
        keepPaused(context)
        if (extended) pausedNotice(context, R.string.location_extended_title, R.string.location_extended_text)
        else pausedNotice(context, R.string.location_paused_title, R.string.location_paused_text)
        // the app in front: asked at once, not at its next resume
        if (foreground) confirmPaused(context)
    }

    /** The notice that asks the person to open the app, where [confirmPaused] asks about the shares that wait. */
    private fun pausedNotice(context: Context, title: Int, words: Int) {
        ensureChannel(context)
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
            PendingIntent.getActivity(context, 2, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }
        val text = context.getString(words)
        val notification = NotificationCompat.Builder(context, channelId(context))
            .setSmallIcon(android.R.drawable.ic_menu_mylocation)
            .setContentTitle(context.getString(title))
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setAutoCancel(true)
            .apply { if (open != null) setContentIntent(open) }
            .build()
        try {
            context.getSystemService(NotificationManager::class.java)?.notify(PAUSED_ID, notification)
        } catch (err: SecurityException) {
            Log.i(TAG, "The paused share's notice is not shown: ${err.message}")
        }
    }

    /** The share as it is now, paused or sent, while it is still the one [was] was read of. */
    @Synchronized
    private fun still(context: Context, key: String, was: Sent): Sent? =
        (paused(context)[key] ?: shares[key])?.takeIf { it.generation === was.generation }

    /** A run of [confirmPaused] waits for the one before it to end: a second one would ask nothing more. */
    private var confirmWaits = false

    /**
     * The app in front ([MainActivity.onResume]) with shares paused for a grown audience or a later end, or with a later
     * end heard before the one agreed to: each read again from its server (`Native.readLocationShare`) and asked again in
     * the same native dialog with the server's words. Send sends it (`Native.beginLocation`, the audience confirmed); Not
     * now stops it on the server, one still sent at the end agreed to. With no answer it stays as it is, paused or sent to
     * that end, for the next resume, as does one not read (no network). A share the server no longer has as this
     * device's is let go. On a thread of its own, never the reports' location thread.
     */
    fun confirmPaused(context: Context) {
        val app = context.applicationContext
        this.app = app
        synchronized(this) {
            if (confirmWaits || paused(app).isEmpty() && shares.values.none { asksAhead(it) }) return
            confirmWaits = true
        }
        // on a thread of its own, which waits for the person's answer: never the location thread the reports use
        confirming {
            synchronized(this) { confirmWaits = false }
            // the first use of the native code when the app was started by a tap on the paused notice
            if (!Native.ensure(app)) {
                Log.w(TAG, "The paused shares were not read: the native code did not start")
                return@confirming
            }
            val keys = synchronized(this) { paused(app).keys + shares.values.filter { asksAhead(it) }.map { it.key } }
            for (key in keys) {
                val was = synchronized(this) { paused(app)[key] ?: shares[key]?.takeIf { asksAhead(it) } } ?: continue
                val (outcome, share) = readAgain(app, was)
                when (outcome) {
                    "gone" -> {
                        // one still sent learns it from its next report
                        letGo(app, was)
                        continue
                    }
                    "retry" -> {
                        // no network, no client or no answer: kept, asked again at the next resume
                        Log.i(TAG, "Share ${was.shareId} was not read again: kept as it is")
                        continue
                    }
                }
                if (share == null || share.key != key || still(app, key, was) == null) continue
                // its later end was taken back meanwhile
                if (synchronized(this) { paused(app)[key] == null } && !share.ongoing && share.thruMs <= was.thruMs) continue
                val said = if (notificationsShown(app) && permitted(app)) confirm(app, share) else AppQuestion.Said.NOT_SHOWN
                if (said == AppQuestion.Said.NO) {
                    val stops = synchronized(this) {
                        val now = still(app, key, was)
                        when {
                            now == null -> false
                            paused(app).remove(key) != null -> {
                                keepPaused(app)
                                true
                            }
                            else -> {
                                shares[key] = now.copy(laterMs = share.thruMs, refusedMs = share.thruMs)
                                save(app)
                                false
                            }
                        }
                    }
                    if (stops) {
                        Log.i(TAG, "Share ${share.shareId}: Not now, it stops")
                        LocationStops.add(app, share.account, share.shareId, share.lastEnd)
                    }
                    continue
                }
                if (said != AppQuestion.Said.YES) {
                    Log.i(TAG, "Share ${share.shareId} was not answered: kept as it is")
                    continue
                }
                val resumed = synchronized(this) {
                    if (still(app, key, was) == null || !runCatching { Native.beginLocation(share.json) }.getOrDefault(false)) false
                    else {
                        // positions kept for what was agreed to before are not sent to other people
                        if (shares[key]?.let { it.scope.copy(thru = share.thruMs) } != share.scope) LocationQueue.drop(app, key)
                        if (paused(app).remove(key) != null) keepPaused(app)
                        shares[key] = share
                        save(app)
                        true
                    }
                }
                if (!resumed) continue
                try {
                    ContextCompat.startForegroundService(app, Intent(app, LocationShareService::class.java))
                } catch (err: Exception) {
                    Log.w(TAG, "The location service did not start again: ${err.message}")
                    remove(share.key)
                }
            }
            quiet(app)
        }
    }

    /**
     * After a share starts, with the app in front: the two settings that keep it on, each explained in the app's own
     * dialog before Android's screen, and each asked only while it is not given. "Allow all the time" (location in the
     * background) lets a phone restart send the share again; leaving the app out of battery optimization keeps Android,
     * and the phone maker's own battery saving, from stopping it in the background. Not now leaves it as it is; the
     * share is sent either way while the phone stays on.
     */
    private fun keepOn(context: Context) {
        val app = context.applicationContext
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (!background(app) && Build.VERSION.SDK_INT >= 29) {
            if (ask(app, R.string.location_background_title, R.string.location_background_text)) {
                val bg = Manifest.permission.ACCESS_BACKGROUND_LOCATION
                val activity = CallManager.appActivity()
                Handler(Looper.getMainLooper()).post {
                    try {
                        // asked once by Android's own dialog (on Android 11+ it opens the app's location setting);
                        // after that, the app's settings, where the person chooses Allow all the time
                        if (activity != null && (!prefs.getBoolean("askedBackground", false) || activity.shouldShowRequestPermissionRationale(bg))) {
                            prefs.edit().putBoolean("askedBackground", true).apply()
                            activity.requestPermissions(arrayOf(bg), ASK_BACKGROUND)
                        } else fix(app)
                    } catch (err: Exception) {
                        Log.w(TAG, "The background location question did not open: ${err.message}")
                    }
                }
            }
        }
        val power = app.getSystemService(android.os.PowerManager::class.java)
        if (power != null && !power.isIgnoringBatteryOptimizations(app.packageName)) {
            if (ask(app, R.string.location_battery_title, R.string.location_battery_text)) {
                try {
                    app.startActivity(
                        Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${app.packageName}"))
                            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    )
                } catch (err: Exception) {
                    // a phone with no such screen: the list of apps, where the person finds this one
                    try {
                        app.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    } catch (_: Exception) {
                        Log.w(TAG, "The battery optimization setting did not open: ${err.message}")
                    }
                }
            }
        }
    }

    /** The app's own question, Continue or Not now, on the app in front; whether the person said Continue. */
    private fun ask(context: Context, title: Int, text: Int): Boolean {
        val activity = CallManager.appActivity() ?: return false
        val waiting = CountDownLatch(1)
        var yes = false
        Handler(Looper.getMainLooper()).post {
            if (activity.isFinishing || activity.isDestroyed) {
                waiting.countDown()
                return@post
            }
            val label = context.applicationInfo.loadLabel(context.packageManager).toString()
            ObscuredTouches.show(
                android.app.AlertDialog.Builder(activity)
                    .setTitle(title)
                    .setMessage(context.getString(text, label))
                    .setPositiveButton(R.string.ask_continue) { _, _ -> yes = true }
                    .setNegativeButton(R.string.ask_not_now, null)
                    .setOnDismissListener { waiting.countDown() }
            )
        }
        waiting.await(ASK_WAIT_S * 5, TimeUnit.SECONDS)
        return yes
    }

    /**
     * A phone restart ([LocationBoot]): the shares that were on are sent again when the app may read the location in
     * the background, with a notice that says so; else they wait, a notice says so, and the next app open asks to
     * resume them ([appOpened]).
     */
    internal fun booted(context: Context) {
        val app = context.applicationContext
        if (checkKept(app) == "stop") return
        val kept = saved(app)
        if (kept.isEmpty()) return
        ensureChannel(app)
        val resumed = background(app) && notificationsShown(app) && restore(app, "restart").isNotEmpty() && try {
            ContextCompat.startForegroundService(app, Intent(app, LocationShareService::class.java))
            true
        } catch (err: Exception) {
            Log.w(TAG, "The location service did not start after a restart: ${err.message}")
            unload()
            false
        }
        notice(
            app,
            if (resumed) R.string.location_restart_resumed_title else R.string.location_restart_paused_title,
            if (resumed) R.string.location_restart_resumed_text else R.string.location_restart_paused_text
        )
        Log.i(TAG, if (resumed) "Sharing resumed after a phone restart" else "Sharing waits for the app after a phone restart")
    }

    private fun notice(context: Context, title: Int, text: Int) {
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
            PendingIntent.getActivity(context, 3, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }
        val words = context.getString(text)
        val notification = NotificationCompat.Builder(context, channelId(context))
            .setSmallIcon(android.R.drawable.ic_menu_mylocation)
            .setContentTitle(context.getString(title))
            .setContentText(words)
            .setStyle(NotificationCompat.BigTextStyle().bigText(words))
            .setAutoCancel(true)
            .apply { if (open != null) setContentIntent(open) }
            .build()
        try {
            context.getSystemService(NotificationManager::class.java)?.notify(RESTART_ID, notification)
        } catch (err: SecurityException) {
            Log.i(TAG, "The restart notice is not shown: ${err.message}")
        }
    }

    /**
     * The app in front ([MainActivity.onResume]) after a phone restart that could not send the shares again: a dialog
     * says so, with Resume (sent again from now, the app in front) and the reason (Allow all the time). Once.
     */
    fun appOpened(activity: android.app.Activity) {
        val app = activity.applicationContext
        val kept = saved(app).filter { current(it.key) == null }
        if (kept.isEmpty() || resuming) return
        // Also cover process death without a boot broadcast or a sticky service restart.
        resuming = true
        app.getSystemService(NotificationManager::class.java)?.cancel(RESTART_ID)
        ObscuredTouches.show(
            android.app.AlertDialog.Builder(activity)
                .setOnDismissListener { resuming = false }
                .setTitle(R.string.location_restart_paused_title)
                .setMessage(R.string.location_restart_notice)
                .setPositiveButton(R.string.location_resume) { _, _ ->
                    if (permitted(app) && notificationsShown(app) && restore(app, "app open").isNotEmpty()) {
                        try {
                            ContextCompat.startForegroundService(app, Intent(app, LocationShareService::class.java))
                            confirming { keepOn(app) }
                        } catch (err: Exception) {
                            Log.w(TAG, "The location service did not start again: ${err.message}")
                            unload()
                        }
                    }
                }
                .setNegativeButton(R.string.location_stop) { _, _ ->
                    // the person chose Stop: each share stopped on its server, durably
                    for (share in kept) {
                        stop(app, share.account, share.shareId)
                        LocationStops.add(app, share.account, share.shareId, share.lastEnd)
                    }
                }
        )
    }

    /** How many fixes wait for a network, each share of `account` sent from here by its id (a page of the app asks). */
    @JvmStatic
    fun waiting(context: Context, account: String): JSONObject {
        val out = JSONObject()
        for (share in sent().filter { it.account == account }) out.put(share.shareId, LocationQueue.count(share.key))
        return out
    }

    /** Native code only, after the person has approved this exact share on a native screen. */
    @JvmStatic
    fun consentHeld(share: Sent, untilMs: Long) = held.hold(share.scope, untilMs, System.currentTimeMillis())

    @JvmStatic
    fun consentEnd(account: String) = held.revoke(account)

    /** The page stopped a share, or it is sent elsewhere now (`location_share_stop`): no longer sent from here. */
    @JvmStatic
    fun stop(context: Context, account: String, shareId: String) {
        if (remove(LocationRules.stopKey(account, shareId), context.applicationContext)) changed(context.applicationContext)
        if (sent().isEmpty()) context.applicationContext.getSystemService(NotificationManager::class.java)?.cancel(RESTART_ID)
    }

    /** `account` is signed out or removed: none of its shares is sent from here. */
    @JvmStatic
    @Synchronized
    fun forgetAccount(context: Context, account: String) {
        revision++
        held.revoke(account)
        val keys = (stored(context) + sent() + paused(context).values).distinctBy { it.key }.filter { it.account == account }.map { it.key }
        keys.forEach { remove(it, context.applicationContext) }
        if (keys.isNotEmpty()) changed(context.applicationContext)
    }

    /**
     * The person's Stop, notifications turned off, or the permission gone: every share sent
     * from here is no longer sent, and is stopped on its server, durably ([LocationStops]: tried until the server confirms,
     * with a "Stopping" notification until then). With `onlySentHere`, for the stops the person did not ask for, one that
     * another device sends by now goes on there.
     */
    @Synchronized
    internal fun stopAll(context: Context, onlySentHere: Boolean) {
        revision++
        held.revoke()
        app = context.applicationContext
        val sent = (sent() + paused(context).values + stored(context)).distinctBy { it.key }
        val now = System.currentTimeMillis()
        val paused = paused(context).keys.toSet()
        for (share in sent) {
            remove(share.key)
            val by = if (share.key in paused) LocationRules.stopBy(share.lastEnd, now) else share.lastEnd
            LocationStops.add(context, share.account, share.shareId, by, onlySentHere)
        }
        if (sent.isNotEmpty()) Log.i(TAG, "Stop: ${sent.size} shares are no longer sent, and are stopped on their servers")
    }

    /** The shares changed: the service updates its notification and what it asks of Android, or ends with none. */
    internal fun changed(context: Context) {
        try {
            context.startService(Intent(context, LocationShareService::class.java).setAction(LocationShareService.ACTION_CHANGED))
        } catch (err: Exception) {
            // not running, or not allowed to start from here: nothing to change
            Log.d(TAG, "The location service was not told of a change: ${err.message}")
        }
    }

    /** The notification check's items: the permission (`fine`, `coarse` or `none`) and how many shares are sent now. */
    fun state(context: Context): JSONObject {
        return JSONObject()
            .put("permission", if (fine(context)) "fine" else if (coarse(context)) "coarse" else "none")
            .put("asked", context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean("asked", false))
            .put("sharing", sent().size)
            .put("stopping", LocationStops.pending(context).size)
    }

    /** The check's fix: the app's settings, where the person allows the location. */
    fun fix(context: Context) {
        try {
            context.startActivity(
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${context.packageName}"))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            )
        } catch (err: Exception) {
            Log.w(TAG, "The app's settings did not open: ${err.message}")
        }
    }

    /**
     * The notifications' channel. An app whose build names an extra button ([ACTION_EXTRA]) uses a channel of default
     * importance with no sound or vibration: Android shows a low-importance notification nowhere on the lock screen,
     * and the button is for the person with a locked phone too.
     */
    internal fun channelId(context: Context): String =
        if (context.getString(R.string.location_notification_action).isBlank()) CHANNEL else LOCK_CHANNEL

    internal const val LOCK_CHANNEL = "location-sharing-lock"

    internal fun ensureChannel(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        if (channelId(context) == LOCK_CHANNEL) {
            if (manager.getNotificationChannel(LOCK_CHANNEL) == null) manager.createNotificationChannel(
                NotificationChannel(LOCK_CHANNEL, context.getString(R.string.channel_location), NotificationManager.IMPORTANCE_DEFAULT).apply {
                    description = context.getString(R.string.channel_location_about)
                    setSound(null, null)
                    enableVibration(false)
                    lockscreenVisibility = android.app.Notification.VISIBILITY_PRIVATE
                }
            )
            return
        }
        if (manager.getNotificationChannel(CHANNEL) == null) {
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, context.getString(R.string.channel_location), NotificationManager.IMPORTANCE_LOW).apply {
                    description = context.getString(R.string.channel_location_about)
                }
            )
        }
    }

    private fun serviceIntent(context: Context, action: String, code: Int): PendingIntent = PendingIntent.getService(
        context, code, Intent(context, LocationShareService::class.java).setAction(action),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
    )

    /**
     * The permanent notification while shares are sent: whom with and until when, with Stop. Dismissing it (Android
     * 14+ lets the person) posts it again (its delete intent), so it shows as long as the service sends.
     */
    internal fun notification(context: Context, sent: List<Sent>): Notification {
        ensureChannel(context)
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
            PendingIntent.getActivity(context, 0, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }
        val last = sent.maxByOrNull { it.thruMs }
        val until = if (sent.isNotEmpty() && sent.all { it.ongoing }) context.getString(R.string.location_until_stopped)
            else LocationRules.untilFallback(last?.thruMs ?: System.currentTimeMillis(), System.currentTimeMillis(),
                h24 = android.text.format.DateFormat.is24HourFormat(context))
        val waiting = LocationRules.waitingText(sent.sumOf { LocationQueue.count(it.key) })
        val text = LocationRules.notificationText(sent.map { it.audience }, until) + (waiting?.let { "\n$it" } ?: "")
        return NotificationCompat.Builder(context, channelId(context))
            .setSmallIcon(android.R.drawable.ic_menu_mylocation)
            .setContentTitle(context.getString(R.string.location_sharing_title))
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .apply { if (open != null) setContentIntent(open) }
            .setDeleteIntent(serviceIntent(context, ACTION_REPOST, 1))
            .addAction(0, context.getString(R.string.location_stop), serviceIntent(context, ACTION_STOP, 0))
            .apply { extraAction(context)?.let { addAction(0, context.getString(R.string.location_notification_action), it) } }
            .build()
    }

    /** The app's own button on the notification ([ACTION_EXTRA]), when its build names one. */
    private fun extraAction(context: Context): PendingIntent? {
        if (context.getString(R.string.location_notification_action).isBlank()) return null
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
        open.action = ACTION_EXTRA
        open.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        return PendingIntent.getActivity(context, 5, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }
}

/**
 * The foreground service of type location that sends the shares of [LocationShare] (plans/archive/Location-Sharing.md §3.4):
 * Android's LocationManager (no Google Play services), at the interval and accuracy [LocationRules] choose from the
 * shares: a fix every few seconds while the phone moves, one every few minutes at balanced accuracy once it was still
 * for two minutes, and fast again as soon as the significant motion sensor (where the phone has one) or a fix says it
 * moves. Each fix, with the battery level, is first kept in [LocationQueue] (encrypted, a week at most), then sent in
 * the order it was taken: one batch of what waits, or one at a time to a server with no batch transition, on the
 * location thread; a fix the server took is let go, none is sent twice, and a network that comes back sends what waits
 * at once. A check each half minute ends a share at its end (an ongoing share's end is the server's), every share when
 * the permission is gone, and every share (stopped on its server) when notifications are off, else posts the
 * notification again, with the number of positions waiting to send. Started by [LocationShare.start], by a phone
 * restart ([LocationBoot]) and by Android again after it ended the process (sticky), each time with the shares the
 * person had on.
 */
class LocationShareService : Service(), LocationListener {
    companion object {
        const val ACTION_CHANGED = "org.moqui.mobile.LOCATION_CHANGED"
        private const val CHECK_MS = 30_000L
        /** The most fixes of a share in one batch (`report#Positions` takes 500). */
        private const val BATCH = 500
    }

    private val main = Handler(Looper.getMainLooper())
    private var manager: LocationManager? = null
    private var asked: Triple<String, Long, String>? = null
    private var moving = true
    /** When a fix or the motion sensor last showed the phone moving. */
    private var movedAt = System.currentTimeMillis()
    private var last: Location? = null
    @Volatile private var inForeground = false
    /** The shares with a report under way. */
    private val inFlight = HashSet<String>()
    /** The shares whose next send is set for later (a wait the server or the interval asked). */
    private val scheduled = HashMap<String, Runnable>()
    /** The shares whose server has no batch transition: their fixes go one at a time. */
    private val single = HashSet<String>()
    private var network: ConnectivityManager.NetworkCallback? = null
    private var motion: TriggerEventListener? = null
    private val check = object : Runnable {
        override fun run() {
            checkShares()
            if (inForeground) main.postDelayed(this, CHECK_MS)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // the person's Stop first, before anything that could fail: each share stopped on its server, durably
        if (intent?.action == LocationShare.ACTION_STOP) {
            LocationShare.stopAll(this, onlySentHere = false)
            end()
            return START_NOT_STICKY
        }
        // started again by Android after it ended the process: with the location permission gone, which may be why it did,
        // the shares are stopped on their servers; else those the person had on, when the app may still read the location
        // in the background
        if (intent == null) LocationShare.checkKept(this)
        if (intent == null && LocationShare.sent().isEmpty() && LocationShare.background(this) && LocationShare.notificationsShown(this)) {
            LocationShare.restore(this, "service restart")
        }
        val sent = LocationShare.sent()
        if (sent.isNotEmpty() && (!LocationShare.permitted(this) || !LocationShare.notificationsShown(this))) {
            dropAll()
            return START_NOT_STICKY
        }
        if (!inForeground) {
            // in the foreground at once, as Android asks of a service started for the foreground, even to end
            try {
                val notification = LocationShare.notification(this, sent)
                if (Build.VERSION.SDK_INT >= 29) {
                    startForeground(LocationShare.NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION)
                } else {
                    startForeground(LocationShare.NOTIFICATION_ID, notification)
                }
                inForeground = true
            } catch (err: Exception) {
                // Android refused (not started from the app in front, or no permission): nothing is sent from here
                Log.w(LocationShare.TAG, "The location service could not run: ${err.message}")
                LocationShare.unload()
                end()
                return START_NOT_STICKY
            }
        }
        if (sent.isEmpty()) {
            end()
            return START_NOT_STICKY
        }
        // a change, a dismissed notification (ACTION_REPOST) or a new share: the notification again, and the fixes
        post(sent)
        listen()
        watchNetwork()
        for (share in sent) flush(share.key)
        main.removeCallbacks(check)
        main.postDelayed(check, CHECK_MS)
        return START_STICKY
    }

    private fun post(sent: List<LocationShare.Sent>) {
        getSystemService(NotificationManager::class.java)?.notify(LocationShare.NOTIFICATION_ID, LocationShare.notification(this, sent))
    }

    /** LocationManager asked for fixes at the shares' interval and accuracy, from the provider the rules choose. */
    private fun listen() {
        val lm = manager ?: getSystemService(LocationManager::class.java).also { manager = it } ?: return
        val sent = LocationShare.sent()
        val exact = sent.any { !it.approximate } && LocationShare.permitted(this, true)
        val provider = LocationRules.provider(
            exact,
            LocationShare.fine(this),
            Build.VERSION.SDK_INT >= 31 && lm.allProviders.contains(LocationManager.FUSED_PROVIDER),
            lm.isProviderEnabled(LocationManager.GPS_PROVIDER),
            lm.isProviderEnabled(LocationManager.NETWORK_PROVIDER)
        ) ?: run {
            Log.i(LocationShare.TAG, "No location provider is on: the shares wait for one")
            return
        }
        val interval = LocationRules.serviceIntervalMs(sent.map { it.approximate to it.intervalMs }, moving)
        // still: balanced accuracy (Wi-Fi and cell), the GPS off between fixes, when the motion sensor can wake it;
        // without the sensor a fix at the still interval is what shows the phone moving again
        val motionSensor = getSystemService(SensorManager::class.java)?.getDefaultSensor(Sensor.TYPE_SIGNIFICANT_MOTION) != null
        val quality = if (moving) LocationRules.quality(exact) else LocationRules.stillQuality(exact, motionSensor)
        if (asked == Triple(provider, interval, quality)) return
        try {
            lm.removeUpdates(this)
            if (Build.VERSION.SDK_INT >= 31) {
                val request = LocationRequest.Builder(interval)
                    .setQuality(if (quality == "high") LocationRequest.QUALITY_HIGH_ACCURACY else LocationRequest.QUALITY_BALANCED_POWER_ACCURACY)
                    .build()
                lm.requestLocationUpdates(provider, request, ContextCompat.getMainExecutor(this), this)
            } else {
                lm.requestLocationUpdates(provider, interval, 0f, this, Looper.getMainLooper())
            }
            asked = Triple(provider, interval, quality)
            Log.i(LocationShare.TAG, "Location asked every ${interval / 1000} s (${if (moving) "moving" else "still"})")
        } catch (err: SecurityException) {
            // a provider this permission does not reach: wait for one (a provider turned on), as with none; the
            // half-minute check stops the shares once the permission is gone
            Log.i(LocationShare.TAG, "The location provider $provider is not allowed: the shares wait for one")
            asked = null
        }
        if (!moving) armMotion() else disarmMotion()
    }

    /** Still: the significant motion sensor says when the phone moves again, and the fixes speed up at once. */
    private fun armMotion() {
        if (motion != null) return
        val sensors = getSystemService(SensorManager::class.java) ?: return
        val sensor = sensors.getDefaultSensor(Sensor.TYPE_SIGNIFICANT_MOTION) ?: return
        val listener = object : TriggerEventListener() {
            override fun onTrigger(event: TriggerEvent?) {
                main.post {
                    motion = null
                    movedAt = System.currentTimeMillis()
                    if (!moving) {
                        Log.i(LocationShare.TAG, "Significant motion: the fixes speed up")
                        moving = true
                        listen()
                    }
                }
            }
        }
        if (sensors.requestTriggerSensor(listener, sensor)) motion = listener
    }

    private fun disarmMotion() {
        val listener = motion ?: return
        motion = null
        getSystemService(SensorManager::class.java)?.getDefaultSensor(Sensor.TYPE_SIGNIFICANT_MOTION)?.let {
            getSystemService(SensorManager::class.java)?.cancelTriggerSensor(listener, it)
        }
    }

    /** A network that comes back sends at once what waits, rather than at the next retry. */
    private fun watchNetwork() {
        if (network != null) return
        val connectivity = getSystemService(ConnectivityManager::class.java) ?: return
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(net: Network) {
                main.post {
                    for (share in LocationShare.sent()) {
                        scheduled.remove(share.key)?.let { main.removeCallbacks(it) }
                        flush(share.key)
                    }
                }
            }
        }
        try {
            connectivity.registerDefaultNetworkCallback(callback)
            network = callback
        } catch (err: Exception) {
            Log.i(LocationShare.TAG, "The network is not watched: ${err.message}")
        }
    }

    /** The battery level now, a whole percent; null when the phone does not say. */
    private fun battery(): Int? {
        val level = getSystemService(BatteryManager::class.java)?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY) ?: return null
        return level.takeIf { it in 0..100 }
    }

    override fun onLocationChanged(location: Location) {
        val before = last
        last = location
        val now = System.currentTimeMillis()
        val movedNow = LocationRules.moving(
            if (location.hasSpeed()) location.speed.toDouble() else null,
            before?.let { LocationRules.metres(it.latitude, it.longitude, location.latitude, location.longitude) }
        )
        if (movedNow) movedAt = now
        val nowMoving = movedNow || !LocationRules.still(movedAt, now)
        if (nowMoving != moving) {
            moving = nowMoving
            listen()
        }
        val time = location.time
        if (!LocationRules.validFix(location.latitude, location.longitude, time.toDouble(), time, now)) return
        val fix = JSONObject().put("latitude", location.latitude).put("longitude", location.longitude).put("time", time)
        if (location.hasAccuracy() && location.accuracy.isFinite()) fix.put("accuracy", location.accuracy.toDouble())
        if (location.hasBearing() && location.bearing.isFinite()) fix.put("heading", location.bearing.toDouble())
        if (location.hasSpeed() && location.speed.isFinite()) fix.put("speed", location.speed.toDouble())
        battery()?.let { fix.put("battery", it) }
        val text = fix.toString()
        for (share in LocationShare.sent()) {
            LocationQueue.submit {
                if (!active(share)) return@submit
                val kept = LocationShare.filtered(applicationContext, share, text, time) ?: return@submit
                LocationQueue.store(applicationContext).add(share.key, kept, share.keepTrail)
                main.post {
                    if (active(share)) {
                        flush(share.key)
                        post(LocationShare.sent())
                    }
                }
            }
        }
    }

    private fun active(share: LocationShare.Sent): Boolean =
        inForeground && LocationShare.current(share.key)?.generation === share.generation &&
            System.currentTimeMillis() < share.stopDeadline

    @Deprecated("Android's own, before API 29")
    override fun onStatusChanged(provider: String?, status: Int, extras: Bundle?) {}

    override fun onProviderEnabled(provider: String) {
        asked = null
        listen()
    }

    override fun onProviderDisabled(provider: String) {
        asked = null
        listen()
    }

    /**
     * What waits for `key`'s share sent to Rust on the location thread: the oldest fixes as one batch, or the oldest
     * alone to a server with no batch transition; what the server took is let go, and the next send set for when the
     * interval or the server's wait is over. One report a share under way at most.
     */
    private fun flush(key: String) {
        if (key in inFlight || key in scheduled) return
        val share = LocationShare.current(key) ?: return
        val one = key in single
        val app = applicationContext
        inFlight.add(key)
        LocationQueue.submit {
            val kept = if (active(share)) LocationQueue.store(app).peek(key, if (one) 1 else BATCH, share.keepTrail) else emptyList()
            if (kept.isEmpty()) {
                main.post {
                    inFlight.remove(key)
                    if (inForeground && LocationQueue.count(key) > 0 && LocationShare.current(key)?.let { active(it) } == true) flush(key)
                }
                return@submit
            }
            val payload = if (one) kept.first().json else kept.joinToString(",", "[", "]") { it.json }
            LocationShare.work {
                val outcome = try {
                    if (!active(share) || !Native.ensure(app)) JSONObject()
                    else JSONObject(Native.reportLocation(Native.dataDir(app), share.account, share.shareId, payload) ?: "{}")
                } catch (err: Exception) {
                    JSONObject()
                }
                LocationQueue.submit {
                    if (active(share)) {
                        val first = kept.first().time
                        when (outcome.optString("state")) {
                            "sent" -> LocationQueue.store(app).taken(key, outcome.optLong("through", first).coerceAtMost(kept.last().time))
                            "dropped" -> LocationQueue.store(app).taken(key, first)
                        }
                    }
                    main.post {
                        inFlight.remove(key)
                        if (active(share)) took(share, outcome)
                        else if (inForeground && LocationShare.current(key)?.generation !== share.generation) flush(key)
                    }
                }
            }
        }
    }

    private fun took(share: LocationShare.Sent, outcome: JSONObject) {
        val key = share.key
        val state = outcome.optString("state")
        val thru = outcome.optLong("thruDate", 0L)
        if (thru > 0) LocationShare.moved(key, thru)
        val now = LocationShare.current(key) ?: share
        val reason = LocationRules.stopReason(
            if (now.ongoing) Long.MAX_VALUE else now.thruMs, System.currentTimeMillis(), true, true, state, outcome.optString("reason")
        )
        if (reason == "audienceChanged") {
            // the audience grew after the person's Send: not sent until they confirm it in the app
            Log.i(LocationShare.TAG, "Share ${share.shareId}'s audience grew: paused until the person confirms it")
            LocationShare.pause(this, share)
            changedHere()
            return
        }
        if (reason == "ended" && state != "stopped" && atEnd(now)) {
            changedHere()
            return
        }
        if (reason != null) {
            Log.i(LocationShare.TAG, "Share ${share.shareId} is no longer sent from here: $reason")
            if (LocationShare.remove(key)) changedHere()
            return
        }
        if (state == "unsupported") {
            Log.i(LocationShare.TAG, "Share ${share.shareId}'s server takes no batch: one position at a time")
            single.add(key)
            flush(key)
            return
        }
        val left = LocationQueue.count(key)
        post(LocationShare.sent())
        if (left == 0) return
        // what is left goes when the wait is over: the server's, or the share's interval
        val wait = if (state == "waiting") outcome.optLong("waitMs", 5_000L) else share.intervalMs
        later(key, wait.coerceIn(0L, 3_600_000L))
    }

    /**
     * A share at the end confirmed here while its server says a later one: paused until the person confirms it, or
     * stopped on its server when they said Not now to that one.
     */
    private fun atEnd(share: LocationShare.Sent): Boolean {
        val now = System.currentTimeMillis()
        if (LocationRules.stopsAtEnd(share.ongoing, share.thruMs, share.laterMs, now, share.refusedMs)) {
            Log.i(LocationShare.TAG, "Share ${share.shareId} ends where the person agreed to: it is stopped")
            LocationShare.remove(share.key)
            LocationStops.add(this, share.account, share.shareId, share.laterMs, onlySentHere = true)
            return true
        }
        if (!LocationRules.asksAtEnd(share.ongoing, share.thruMs, share.laterMs, now, share.refusedMs)) return false
        Log.i(LocationShare.TAG, "Share ${share.shareId} goes on past its confirmed end: paused until the person confirms it")
        LocationShare.pause(this, share, extended = true)
        return true
    }

    private fun later(key: String, waitMs: Long) {
        scheduled.remove(key)?.let { main.removeCallbacks(it) }
        val run = Runnable {
            scheduled.remove(key)
            flush(key)
        }
        scheduled[key] = run
        main.postDelayed(run, waitMs)
    }

    /**
     * Each share at its end (not an ongoing one: its server moves its end); every share once the permission is gone;
     * and the notification: with notifications off (Android 13+ lets the person turn them off during a share) every
     * share is stopped on its server, since none is sent without it showing; else it is posted again, so a dismissed
     * one comes back. Still or moving again, by the time since the phone last moved.
     */
    private fun checkShares() {
        val now = System.currentTimeMillis()
        if (!LocationShare.permitted(this)) {
            // the permission taken away while the process lives on (Android usually ends it): stopped on the servers
            Log.i(LocationShare.TAG, "The location permission is gone: the shares stop")
            dropAll()
            return
        }
        var gone = false
        for (share in LocationShare.sent()) {
            if (!LocationRules.endsHere(share.ongoing, share.thruMs, now)) continue
            if (atEnd(share)) {
                gone = true
                continue
            }
            Log.i(LocationShare.TAG, "Share ${share.shareId} is no longer sent from here: ended")
            gone = LocationShare.remove(share.key) || gone
        }
        if (LocationRules.notificationCheck(LocationShare.notificationsShown(this)) == "stop") {
            Log.i(LocationShare.TAG, "Notifications are off: the shares stop")
            LocationShare.stopAll(this, onlySentHere = true)
            end()
            return
        }
        if (moving && LocationRules.still(movedAt, now)) {
            moving = false
            listen()
        }
        if (gone) changedHere() else post(LocationShare.sent())
    }

    /** Every share no longer sent from here (the permission gone), each stopped on its server, durably. */
    private fun dropAll() {
        LocationShare.stopAll(this, onlySentHere = true)
        end()
    }

    /** The shares changed here: the notification again, or the end with none left. */
    private fun changedHere() {
        val sent = LocationShare.sent()
        if (sent.isEmpty()) {
            end()
            return
        }
        post(sent)
        asked = null
        listen()
    }

    private fun release() {
        inForeground = false
        main.removeCallbacksAndMessages(null)
        try {
            manager?.removeUpdates(this)
        } catch (_: Exception) {
        }
        disarmMotion()
        network?.let { callback -> runCatching { getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(callback) } }
        network = null
    }

    private fun end() {
        release()
        asked = null
        inFlight.clear()
        scheduled.clear()
        stopForeground(STOP_FOREGROUND_REMOVE)
        inForeground = false
        stopSelf()
        // and the restart's "Location sharing resumed" notice: it said the shares are sent, which they no longer are
        getSystemService(NotificationManager::class.java)?.cancel(LocationShare.NOTIFICATION_ID)
        getSystemService(NotificationManager::class.java)?.cancel(LocationShare.RESTART_ID)
    }

    override fun onDestroy() {
        release()
        getSystemService(NotificationManager::class.java)?.cancel(LocationShare.NOTIFICATION_ID)
        super.onDestroy()
    }
}

/**
 * A phone restart, or an update of the app (which ends its process): the shares the person had on are sent again
 * ([LocationShare.booted]), or wait for the next app open with a notice that says why.
 */
class LocationBoot : android.content.BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        if (intent.action == Intent.ACTION_MY_PACKAGE_REPLACED && LocationShare.sent().isNotEmpty()) return
        LocationShare.booted(context)
    }
}
