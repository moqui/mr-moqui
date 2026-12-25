// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.ContactsContract
import android.telecom.Call
import android.telecom.CallAudioState
import android.telecom.CallEndpoint
import android.telecom.InCallService
import android.telecom.VideoProfile
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.Executors

/**
 * The default phone app's in-call service (plans/archive/Comms-Messaging2.md §3): Telecom binds it for the app as the default
 * dialer (`IN_CALL_SERVICE_UI`, the manifest) and hands it every managed call: the SIM's carrier calls, an emergency
 * call too when Telecom gives it one. Not the app's own self-managed Moqui and provider calls (no
 * `INCLUDE_SELF_MANAGED_CALLS`), so those never show twice. `IN_CALL_SERVICE_RINGING` is false: Telecom rings, so do
 * not disturb, a contact's ringtone and the screening's silence hold with nothing of the app's.
 *
 * The calls are [SimCallStore]'s, shown on [SimCallActivity] and in a notification ([SimCallNotifications]): the ring
 * as `NotificationCompat.CallStyle` with a full-screen intent, a call in progress as an ongoing one. None of it needs an
 * account, the network or the app's library.
 */
class SimInCallService : InCallService() {
    override fun onCreate() {
        super.onCreate()
        SimCallStore.service = this
    }

    override fun onDestroy() {
        if (SimCallStore.service === this) SimCallStore.service = null
        super.onDestroy()
    }

    override fun onCallAdded(call: Call) {
        SimCallStore.added(this, call)
    }

    override fun onCallRemoved(call: Call) {
        SimCallStore.removed(this, call)
    }

    override fun onAvailableCallEndpointsChanged(availableEndpoints: List<CallEndpoint>) {
        SimAudio.endpointsChanged(availableEndpoints)
    }

    override fun onCallEndpointChanged(callEndpoint: CallEndpoint) {
        SimAudio.endpointChanged(callEndpoint)
    }

    override fun onMuteStateChanged(isMuted: Boolean) {
        SimAudio.muteChanged(isMuted)
    }

    @Deprecated("Android 14+ uses onCallEndpointChanged")
    override fun onCallAudioStateChanged(audioState: CallAudioState) {
        if (Build.VERSION.SDK_INT < 34) SimAudio.audioStateChanged(audioState)
    }
}

/**
 * The carrier calls Telecom gave [SimInCallService], on the main thread: their state for [SimCallActivity] (which
 * listens), the notification, and the shell's call bar (Rust's `simCall`, told off the main thread and never for an
 * emergency call, which needs nothing of the app's library).
 */
object SimCallStore {
    private const val TAG = "moqui-phone"
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()

    val calls = ArrayList<Call>()
    var service: SimInCallService? = null
    /** The application context, from the first call (for the emergency window's record). */
    private var app: Context? = null
    private val callbacks = HashMap<Call, Call.Callback>()
    /**
     * What names each of [calls] in an Answer's or a Decline's intent, new for each call, so one kept from an earlier call
     * is for none.
     */
    private val ids = HashMap<Call, String>()
    private val listeners = LinkedHashSet<() -> Unit>()
    private val names = HashMap<String, String>()

    /** The state of [call] (`Call.Details.getState` from Android 12, `Call.getState` below). */
    fun state(call: Call): Int = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        call.details.state
    } else {
        @Suppress("DEPRECATION")
        call.state
    }

    /**
     * Whether [call] is a part of a conference that is still here: its parent is one of [calls] and not ended (a part
     * left after its conference ended is a call of its own again).
     */
    private fun isPart(call: Call): Boolean {
        val parent = call.parent ?: return false
        return calls.any { it === parent } && !SimCallRules.ended(state(parent))
    }

    /** The calls as [SimCallRules.current] weighs them; whether one is an emergency call is asked only while it dials. */
    private fun shown(): List<SimCallRules.Shown> = calls.map { call ->
        val state = state(call)
        val context = app
        SimCallRules.Shown(state, isPart(call), SimCallRules.dialing(state) && context != null && emergency(context, call))
    }

    /**
     * The call the screen shows ([SimCallRules.current]): a ringing one, else an emergency call being placed, else the
     * live one, else any not ended; after Merge the conference Telecom made, never one of its parts.
     */
    fun current(): Call? = calls.getOrNull(SimCallRules.current(shown()))

    /** How many calls there are, a conference once ([SimCallRules.count]). */
    fun count(): Int = SimCallRules.count(shown())

    /** The other call than [call], when there are two; never a part of a conference. */
    fun other(call: Call?): Call? = calls.firstOrNull { it !== call && !isPart(it) && !SimCallRules.ended(state(it)) }

    /** Whether [call] is a conference: Telecom's parent of the calls merged (`PROPERTY_CONFERENCE`, or its parts). */
    fun conference(call: Call): Boolean =
        call.details?.hasProperty(Call.Details.PROPERTY_CONFERENCE) == true || call.children.isNotEmpty()

    /** The parts of the conference [call] that are not ended, in the order Telecom has them. */
    fun parts(call: Call): List<Call> = call.children.filter { !SimCallRules.ended(state(it)) }

    /**
     * Who [call] is with, as the notification and the shell's bar show it ([SimCallRules.who]); for a conference, its
     * parts' (`Ana, +18015550142`), else [conference].
     */
    fun who(context: Context, call: Call): String {
        val withheld = context.getString(R.string.simdialer_withheld)
        if (conference(call)) {
            val names = parts(call).map { one(context, it, withheld) }
            return if (names.isEmpty()) context.getString(R.string.simdialer_conference) else names.joinToString(", ")
        }
        return one(context, call, withheld)
    }

    private fun one(context: Context, call: Call, withheld: String): String =
        SimCallRules.who(name(context, call), networkName(call), number(call), withheld) {
            context.getString(R.string.simdialer_network_name, it)
        }

    /** The other side's number of [call]; empty when withheld. */
    fun number(call: Call): String {
        val handle = call.details?.handle ?: return ""
        return if (handle.scheme == "tel") handle.schemeSpecificPart.orEmpty() else ""
    }

    /**
     * Whether [call] is an emergency call: Telecom's emergency callback mode, the network's word, or its number; a
     * conference is one when any of its parts is (an emergency callback merged with another call).
     */
    fun emergency(context: Context, call: Call): Boolean =
        emergencyOne(context, call) || parts(call).any { emergencyOne(context, it) }

    /** Whether [call] alone is an emergency call (for a conference, [emergency] asks each of its parts too). */
    private fun emergencyOne(context: Context, call: Call): Boolean {
        val details = call.details ?: return false
        if (details.hasProperty(Call.Details.PROPERTY_EMERGENCY_CALLBACK_MODE)) return true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
            details.hasProperty(Call.Details.PROPERTY_NETWORK_IDENTIFIED_EMERGENCY_CALL)
        ) return true
        return SimCalls.isEmergency(context, number(call))
    }

    /**
     * Whether [call] is an incoming emergency callback, answered only and never declined: a ring while Telecom is in
     * emergency callback mode, or any ring within 30 minutes of an emergency call (the centre calling back).
     */
    fun emergencyCallback(call: Call): Boolean {
        if (!SimCallRules.ringing(state(call))) return false
        if (call.details?.hasProperty(Call.Details.PROPERTY_EMERGENCY_CALLBACK_MODE) == true) return true
        return app?.let { SimCalls.inEmergencyWindow(it) } == true
    }

    /** The name the network gave for [call] ([SimCallRules.networkName]), shown only where no contact has the number. */
    fun networkName(call: Call): String? = call.details?.let {
        SimCallRules.networkName(it.callerDisplayName, it.callerDisplayNamePresentation, number(call))
    }

    /** The other side's name in the phone's contacts: Telecom's look-up, else ours (cached per number); null for none. */
    fun name(context: Context, call: Call): String? {
        val details = call.details ?: return null
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) details.contactDisplayName?.takeIf { it.isNotBlank() }?.let { return it }
        val number = number(call)
        if (number.isEmpty()) return null
        names[number]?.let { return it.ifEmpty { null } }
        val found = lookUp(context, number)
        names[number] = found ?: ""
        return found
    }

    /** The phone's contact name of [number], or null (no contact, or no permission to read them). */
    fun lookUp(context: Context, number: String): String? {
        if (context.checkSelfPermission(Manifest.permission.READ_CONTACTS) != PackageManager.PERMISSION_GRANTED) return null
        return try {
            val uri = Uri.withAppendedPath(ContactsContract.PhoneLookup.CONTENT_FILTER_URI, Uri.encode(number))
            context.contentResolver.query(uri, arrayOf(ContactsContract.PhoneLookup.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            }
        } catch (err: Exception) {
            null
        }
    }

    fun listen(listener: () -> Unit) {
        listeners.add(listener)
    }

    fun unlisten(listener: () -> Unit) {
        listeners.remove(listener)
    }

    fun added(context: Context, call: Call) {
        val app = context.applicationContext
        this.app = app
        calls.add(call)
        ids[call] = UUID.randomUUID().toString()
        // an emergency call made (here, or by the phone's own dialer): the window of its callback begins
        if (!SimCallRules.ringing(state(call)) && emergency(app, call)) SimCalls.noteEmergency(app)
        val callback = object : Call.Callback() {
            override fun onStateChanged(call: Call, state: Int) = changed(app)
            override fun onDetailsChanged(call: Call, details: Call.Details) = changed(app)
            override fun onConferenceableCallsChanged(call: Call, conferenceableCalls: List<Call>) = changed(app)
            // Merge: the calls merged become the conference's parts, and a part left alone a call again
            override fun onParentChanged(call: Call, parent: Call?) = changed(app)
            override fun onChildrenChanged(call: Call, children: List<Call>) = changed(app)
        }
        call.registerCallback(callback, main)
        callbacks[call] = callback
        changed(app)
        // a call placed here shows its screen at once; a ring shows by its notification's full-screen intent, or here
        // when notifications are off
        if (!SimCallRules.ringing(state(call)) || !SimCallNotifications.canNotify(app)) SimCallActivity.open(app)
    }

    fun removed(context: Context, call: Call) {
        val app = context.applicationContext
        callbacks.remove(call)?.let { call.unregisterCallback(it) }
        calls.remove(call)
        ids.remove(call)
        if (calls.isEmpty()) SimAudio.reset()
        changed(app)
    }

    /** The route or mute changed: the screen reads them again. */
    fun audioChanged() {
        for (listener in listeners.toList()) listener()
    }

    private fun changed(context: Context) {
        val call = current()
        SimCallNotifications.show(context, call)
        tell(context, call)
        for (listener in listeners.toList()) listener()
    }

    /** The shell's call bar, through Rust, off the main thread; never for an emergency call. */
    private fun tell(context: Context, call: Call?) {
        if (call != null && emergency(context, call)) return
        val json = JSONObject()
        if (call == null) {
            json.put("state", "none")
        } else {
            json.put("state", SimCallRules.stateWord(state(call)))
                .put("startedMs", call.details?.connectTimeMillis ?: 0L)
                .put("name", if (conference(call) || networkName(call) != null) who(context, call) else name(context, call) ?: "")
                .put("number", number(call))
                .put("count", count())
                .put("emergency", false)
        }
        val text = json.toString()
        worker.execute { SimDialerNative.tellOr(context, text) }
    }

    /** What names [call] to [answer] and [decline]. */
    fun id(call: Call): String? = ids[call]

    /** The call [id] while it rings. */
    private fun ringing(id: String?): Call? =
        calls.getOrNull(SimCallRules.ringingNamed(calls.map { ids[it] }, calls.map { state(it) }, id))

    /** Answer the call [id] while it rings (the screen's Answer, the notification's), audio only. */
    fun answer(id: String?) {
        ringing(id)?.answer(VideoProfile.STATE_AUDIO_ONLY)
    }

    /**
     * Decline the call [id] while it rings, or answer it with [text] (`Call.reject(true, text)`); never an emergency
     * callback.
     */
    fun decline(id: String?, text: String?) {
        val call = ringing(id) ?: return
        if (emergencyCallback(call)) return
        call.reject(text != null, text)
    }

    /** End the call shown: a conference whole, with all its parts. */
    fun end() {
        val call = current() ?: return
        if (SimCallRules.ringing(state(call))) decline(id(call), null) else call.disconnect()
    }

    fun log(message: String) = Log.i(TAG, message)
}

/** The carrier calls' notification: the ring (`CallStyle`, full screen) and a call in progress (ongoing). */
object SimCallNotifications {
    private const val RING = "sim-calls-ring"
    private const val ONGOING = "sim-calls"
    private const val ID = 7310

    /** Whether the app may post notifications (Android 13+ asks; the channel may be off). */
    fun canNotify(context: Context): Boolean {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return false
        if (Build.VERSION.SDK_INT >= 33 &&
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) return false
        return manager.areNotificationsEnabled()
    }

    private fun channels(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val ring = NotificationChannel(RING, context.getString(R.string.simdialer_channel_ring), NotificationManager.IMPORTANCE_HIGH).apply {
            // Telecom rings (IN_CALL_SERVICE_RINGING false): the notification is silent
            setSound(null, null)
            enableVibration(false)
        }
        val ongoing = NotificationChannel(ONGOING, context.getString(R.string.simdialer_channel_ongoing), NotificationManager.IMPORTANCE_LOW)
        manager.createNotificationChannels(listOf(ring, ongoing))
    }

    private fun activity(context: Context, code: Int, answer: String?): PendingIntent = PendingIntent.getActivity(
        context, code, SimCallActivity.intent(context, answer),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
    )

    private fun action(context: Context, code: Int, action: String, call: String? = null): PendingIntent = PendingIntent.getBroadcast(
        context, code,
        Intent(context, SimCallActionReceiver::class.java).setAction(action).putExtra(SimCallActionReceiver.EXTRA_CALL, call),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
    )

    /** The notification of [call], or none without a call. */
    fun show(context: Context, call: Call?) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        if (call == null || SimCallRules.ended(SimCallStore.state(call))) {
            manager.cancel(ID)
            return
        }
        channels(context)
        val who = SimCallStore.who(context, call)
        val person = Person.Builder().setName(who).setImportant(true).build()
        val open = activity(context, 1, null)
        val state = SimCallStore.state(call)
        val builder = if (SimCallRules.ringing(state)) {
            val ring = NotificationCompat.Builder(context, RING)
                .setSmallIcon(android.R.drawable.sym_call_incoming)
                .setCategory(NotificationCompat.CATEGORY_CALL)
                .setPriority(NotificationCompat.PRIORITY_MAX)
                .setOngoing(true)
                .setContentIntent(open)
                .setFullScreenIntent(open, true)
            if (SimCallStore.emergencyCallback(call)) {
                // an emergency callback: Answer only
                ring.setContentTitle(who).setContentText(context.getString(R.string.simdialer_emergency_callback))
                    .addAction(0, context.getString(R.string.simdialer_answer), activity(context, 2, SimCallStore.id(call)))
            } else {
                ring.setStyle(NotificationCompat.CallStyle.forIncomingCall(person, action(context, 3, SimCallActionReceiver.DECLINE, SimCallStore.id(call)), activity(context, 2, SimCallStore.id(call))))
            }
        } else {
            val connect = call.details?.connectTimeMillis ?: 0L
            NotificationCompat.Builder(context, ONGOING)
                .setSmallIcon(android.R.drawable.sym_action_call)
                .setCategory(NotificationCompat.CATEGORY_CALL)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setContentTitle(who)
                .setContentText(context.getString(if (state == SimCallRules.STATE_HOLDING) R.string.simdialer_on_hold else R.string.simdialer_on_a_call))
                .setUsesChronometer(connect > 0)
                .setWhen(if (connect > 0) connect else System.currentTimeMillis())
                .setContentIntent(open)
                .addAction(0, context.getString(R.string.simdialer_end), action(context, 4, SimCallActionReceiver.END))
        }
        try {
            manager.notify(ID, builder.build())
        } catch (err: Exception) {
            SimCallStore.log("The call's notification was not shown: ${err.message}")
        }
    }
}
