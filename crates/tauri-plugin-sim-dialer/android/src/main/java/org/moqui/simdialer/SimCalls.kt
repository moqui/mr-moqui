// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.Manifest
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.CallLog
import android.telecom.PhoneAccount
import android.telecom.PhoneAccountHandle
import android.telecom.TelecomManager
import android.telephony.PhoneNumberUtils
import android.telephony.SubscriptionManager
import android.telephony.TelephonyManager
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

/**
 * The phone's own calls through Telecom (plans/archive/Comms-Messaging2.md §3): placing a call ([place], the only code of the
 * crate that calls `placeCall`), the SIMs ([lines]) and the phone's call log ([log], [markSeen]). Rust calls these by
 * name (src/android.rs), on its own thread.
 *
 * Emergency numbers: [place] asks [isEmergency] before anything else (`TelephonyManager.isEmergencyNumber` from
 * Android 10, `PhoneNumberUtils.isEmergencyNumber` below), and an emergency number goes to `placeCall` at once with no
 * account handle, whatever line was picked: Telecom gives it to the carrier. It never reaches the server, the page or
 * a wait, and needs no account or network. When Android does not place it (the role not held, so no `CALL_PHONE`; no
 * Telecom; anything else), the phone's own dialer (not this app) opens with the number filled in ([openEmergencyDialer]), which needs
 * no permission, and the person presses Call there. Each emergency call is noted ([noteEmergency]): for the next 30
 * minutes every incoming call rings and the emergency centre's callback is answered only (the screening, the screen).
 */
object SimCalls {
    private const val TAG = "moqui-phone"

    /** The most rows [log] reads. */
    private const val LOG_MAX = 100

    private fun granted(context: Context, permission: String) =
        context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    /**
     * Whether [number] is an emergency number where the phone is: Telephony's check (Android 10+), else the older
     * one, deprecated at 29 and there on 26 to 28. One that cannot be read is asked of the older check.
     */
    fun isEmergency(context: Context, number: String): Boolean {
        val plain = number.trim()
        if (plain.isEmpty()) return false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                val telephony = context.getSystemService(TelephonyManager::class.java)
                if (telephony != null) return telephony.isEmergencyNumber(plain)
            } catch (err: Exception) {
                Log.w(TAG, "Telephony did not say whether a number is an emergency number: ${err.message}")
            }
        }
        return try {
            @Suppress("DEPRECATION")
            PhoneNumberUtils.isEmergencyNumber(plain)
        } catch (err: Exception) {
            Log.w(TAG, "The emergency check failed: ${err.message}")
            false
        }
    }

    /**
     * A call of the Dialer (Rust's `sim_dial`, the no-account keypad): an emergency number to the carrier at once with
     * no account handle; else, on the SIM of [subId] (-1: no SIM line, so the page places its provider or Moqui call:
     * `goOn`). Answers `{state: placed | goOn | refused | dialer, emergency, reason}` as JSON: `dialer` when an
     * emergency number was not placed and the phone's own dialer opened with it instead, for the person to call.
     */
    @JvmStatic
    fun place(context: Context, number: String, subId: Long): String {
        val emergency = isEmergency(context, number)
        if (!emergency && subId < 0) return answer("goOn", false, null)
        val app = context.applicationContext
        val telecom = app.getSystemService(TelecomManager::class.java)
            ?: return if (emergency) toEmergencyDialer(app, number, "noTelecom") else answer("refused", false, "noTelecom")
        val extras = Bundle()
        if (!emergency) {
            val handle = handleOf(app, subId) ?: return answer("refused", false, "noSim")
            extras.putParcelable(TelecomManager.EXTRA_PHONE_ACCOUNT_HANDLE, handle)
        }
        return try {
            telecom.placeCall(Uri.fromParts(PhoneAccount.SCHEME_TEL, number.trim(), null), extras)
            Log.i(TAG, if (emergency) "An emergency call went to the carrier" else "A call went on a SIM")
            if (emergency) noteEmergency(app)
            answer("placed", emergency, null)
        } catch (err: SecurityException) {
            Log.w(TAG, "Telecom refused the call: ${err.message}")
            if (emergency) toEmergencyDialer(app, number, "permission") else answer("refused", false, "permission")
        } catch (err: Exception) {
            Log.w(TAG, "The call was not placed: ${err.message}")
            if (emergency) toEmergencyDialer(app, number, "failed") else answer("refused", false, "failed")
        }
    }

    /** An emergency number Android did not place: another dialer opened with it, or refused when none opens. */
    private fun toEmergencyDialer(context: Context, number: String, reason: String): String {
        noteEmergency(context)
        return if (openEmergencyDialer(context, number)) answer("dialer", true, reason) else answer("refused", true, reason)
    }

    /**
     * The phone's own dialer (not this app) opened with [number] filled in, by `ACTION_DIAL`, which needs no permission;
     * the person presses Call there, and that dialer places the emergency call. This app places nothing here. The
     * dialers are tried in [SimCallRules.dialerCandidates]' order (the system's dialer first) until one starts. Whether
     * one opened. (Telecom's `createLaunchEmergencyDialerIntent` is a system API: no app outside the system image can
     * call it.)
     */
    fun openEmergencyDialer(context: Context, number: String): Boolean {
        val dial = Intent(Intent.ACTION_DIAL, Uri.fromParts(PhoneAccount.SCHEME_TEL, number.trim(), null))
        val telecom = context.getSystemService(TelecomManager::class.java)
        val others = try {
            context.packageManager.queryIntentActivities(dial, 0).map { it.activityInfo.packageName }
        } catch (err: Exception) {
            emptyList()
        }
        val candidates = SimCallRules.dialerCandidates(
            context.packageName,
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) telecom?.systemDialerPackage else null,
            telecom?.defaultDialerPackage,
            others,
        )
        for (dialer in candidates) {
            try {
                context.startActivity(Intent(dial).setPackage(dialer).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                Log.i(TAG, "An emergency number handed to the dialer $dialer, filled in for the person to call")
                return true
            } catch (err: Exception) {
                Log.w(TAG, "The dialer $dialer did not open: ${err.message}")
            }
        }
        Log.e(TAG, "No dialer but this app opened with the emergency number")
        return false
    }

    private const val PREFS = "org.moqui.simdialer"
    private const val LAST_EMERGENCY = "lastEmergencyMs"

    /** An emergency call was made now (placed here, handed to another dialer, or shown on the call screen). */
    fun noteEmergency(context: Context) {
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putLong(LAST_EMERGENCY, System.currentTimeMillis()).apply()
    }

    /** When the last emergency call was made, ms since the epoch; 0 for none. */
    fun lastEmergencyMs(context: Context): Long =
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getLong(LAST_EMERGENCY, 0L)

    /** Whether now is within [SimCallRules.EMERGENCY_WINDOW_MS] of the last emergency call. */
    fun inEmergencyWindow(context: Context): Boolean =
        SimCallRules.inEmergencyWindow(lastEmergencyMs(context), System.currentTimeMillis())

    private fun answer(state: String, emergency: Boolean, reason: String?): String =
        JSONObject().put("state", state).put("emergency", emergency).put("reason", reason ?: JSONObject.NULL).toString()

    /** The SIM accounts: the call-capable accounts that are a SIM's (not the app's own calling account). */
    fun simHandles(context: Context): List<PhoneAccountHandle> {
        if (!granted(context, Manifest.permission.READ_PHONE_STATE)) return emptyList()
        val telecom = context.getSystemService(TelecomManager::class.java) ?: return emptyList()
        return try {
            telecom.callCapablePhoneAccounts.filter { handle ->
                telecom.getPhoneAccount(handle)?.hasCapabilities(PhoneAccount.CAPABILITY_SIM_SUBSCRIPTION) == true
            }
        } catch (err: SecurityException) {
            Log.w(TAG, "The SIM accounts were not read: ${err.message}")
            emptyList()
        }
    }

    /**
     * The subscription of a SIM account: Telephony's answer from Android 11; below, the subscription whose ICC id (or
     * id) the handle's id is, else the only one.
     */
    private fun subIdOf(context: Context, handle: PhoneAccountHandle, infos: List<android.telephony.SubscriptionInfo>): Int {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            try {
                val telephony = context.getSystemService(TelephonyManager::class.java)
                val id = telephony?.getSubscriptionId(handle) ?: SubscriptionManager.INVALID_SUBSCRIPTION_ID
                if (id != SubscriptionManager.INVALID_SUBSCRIPTION_ID) return id
            } catch (err: Exception) {
                Log.w(TAG, "Telephony did not say a SIM account's subscription: ${err.message}")
            }
        }
        val match = infos.firstOrNull { info ->
            @Suppress("DEPRECATION")
            val icc = try { info.iccId } catch (err: Exception) { null }
            handle.id == info.subscriptionId.toString() || (!icc.isNullOrEmpty() && handle.id.startsWith(icc))
        }
        return match?.subscriptionId ?: if (infos.size == 1) infos[0].subscriptionId else SubscriptionManager.INVALID_SUBSCRIPTION_ID
    }

    private fun subscriptions(context: Context): List<android.telephony.SubscriptionInfo> {
        if (!granted(context, Manifest.permission.READ_PHONE_STATE)) return emptyList()
        return try {
            context.getSystemService(SubscriptionManager::class.java)?.activeSubscriptionInfoList ?: emptyList()
        } catch (err: SecurityException) {
            emptyList()
        }
    }

    /** The SIM account of the subscription [subId], or null. */
    private fun handleOf(context: Context, subId: Long): PhoneAccountHandle? {
        val infos = subscriptions(context)
        return simHandles(context).firstOrNull { subIdOf(context, it, infos).toLong() == subId }
    }

    /** The SIMs as JSON, `[{subId, slot, carrier, number, countryIso, handle}]`; `[]` without READ_PHONE_STATE. */
    @JvmStatic
    fun lines(context: Context): String {
        val app = context.applicationContext
        val infos = subscriptions(app)
        val telecom = app.getSystemService(TelecomManager::class.java)
        val list = JSONArray()
        for (handle in simHandles(app)) {
            val subId = subIdOf(app, handle, infos)
            val info = infos.firstOrNull { it.subscriptionId == subId }
            val label = try { telecom?.getPhoneAccount(handle)?.label?.toString() } catch (err: SecurityException) { null }
            list.put(
                JSONObject()
                    .put("subId", subId)
                    .put("slot", (info?.simSlotIndex ?: list.length()) + 1)
                    .put("carrier", info?.carrierName?.toString() ?: label ?: "")
                    .put("number", ownNumber(app, subId, info))
                    .put("countryIso", info?.countryIso ?: "")
                    .put("handle", handle.id)
            )
        }
        return list.toString()
    }

    /** The SIM's own number when it reports one and the app may read it; empty otherwise. */
    private fun ownNumber(context: Context, subId: Int, info: android.telephony.SubscriptionInfo?): String = try {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.getSystemService(SubscriptionManager::class.java)?.getPhoneNumber(subId) ?: ""
        } else {
            @Suppress("DEPRECATION")
            info?.number ?: ""
        }
    } catch (err: Exception) {
        ""
    }

    /** The phone's country for numbers made E.164 (the network's, else the SIM's, else the locale's), upper case. */
    fun countryIso(context: Context): String {
        val telephony = context.getSystemService(TelephonyManager::class.java)
        val iso = listOfNotNull(telephony?.networkCountryIso, telephony?.simCountryIso, Locale.getDefault().country)
            .firstOrNull { it.isNotBlank() } ?: ""
        return iso.uppercase(Locale.ROOT)
    }

    /** [number] made E.164 with the phone's country when it can be; else as it was. */
    fun e164(context: Context, number: String): String {
        val plain = number.trim()
        if (plain.isEmpty()) return ""
        return try {
            PhoneNumberUtils.formatNumberToE164(plain, countryIso(context)) ?: plain
        } catch (err: Exception) {
            plain
        }
    }

    private fun typeOf(type: Int): String = when (type) {
        CallLog.Calls.OUTGOING_TYPE -> "out"
        CallLog.Calls.MISSED_TYPE -> "missed"
        CallLog.Calls.VOICEMAIL_TYPE -> "voicemail"
        CallLog.Calls.REJECTED_TYPE -> "rejected"
        CallLog.Calls.BLOCKED_TYPE -> "blocked"
        CallLog.Calls.ANSWERED_EXTERNALLY_TYPE -> "elsewhere"
        else -> "in"
    }

    /**
     * The phone's call log rows before [before] (ms; -1: from now), newest first, at most [limit] (up to 100), as JSON
     * `[{id, number, date, duration, type, accountId, new, name}]`, numbers made E.164; `[]` without READ_CALL_LOG.
     * Never sent to the server: Rust merges them with the server's calls for the Dialer's Recents.
     */
    @JvmStatic
    fun log(context: Context, before: Long, limit: Int): String {
        val app = context.applicationContext
        val list = JSONArray()
        if (!granted(app, Manifest.permission.READ_CALL_LOG)) return list.toString()
        val max = limit.coerceIn(1, LOG_MAX)
        val uri = CallLog.Calls.CONTENT_URI.buildUpon().appendQueryParameter(CallLog.Calls.LIMIT_PARAM_KEY, max.toString()).build()
        val projection = arrayOf(
            CallLog.Calls._ID, CallLog.Calls.NUMBER, CallLog.Calls.DATE, CallLog.Calls.DURATION, CallLog.Calls.TYPE,
            CallLog.Calls.PHONE_ACCOUNT_ID, CallLog.Calls.NEW, CallLog.Calls.CACHED_NAME
        )
        val (selection, args) = if (before > 0) "${CallLog.Calls.DATE} < ?" to arrayOf(before.toString()) else null to null
        try {
            app.contentResolver.query(uri, projection, selection, args, "${CallLog.Calls.DATE} DESC")?.use { cursor ->
                while (cursor.moveToNext() && list.length() < max) {
                    val number = cursor.getString(1) ?: ""
                    list.put(
                        JSONObject()
                            .put("id", cursor.getLong(0))
                            .put("number", e164(app, number))
                            .put("date", cursor.getLong(2))
                            .put("duration", cursor.getLong(3))
                            .put("type", typeOf(cursor.getInt(4)))
                            .put("accountId", cursor.getString(5) ?: "")
                            .put("new", cursor.getInt(6) != 0)
                            .put("name", cursor.getString(7) ?: JSONObject.NULL)
                    )
                }
            }
        } catch (err: Exception) {
            Log.w(TAG, "The call log was not read: ${err.message}")
        }
        return list.toString()
    }

    /** The phone's missed calls marked seen and read, as the Dialer's Recents opens; nothing without WRITE_CALL_LOG. */
    @JvmStatic
    fun markSeen(context: Context) {
        val app = context.applicationContext
        if (!granted(app, Manifest.permission.WRITE_CALL_LOG)) return
        val values = ContentValues().apply {
            put(CallLog.Calls.NEW, 0)
            put(CallLog.Calls.IS_READ, 1)
        }
        try {
            app.contentResolver.update(
                CallLog.Calls.CONTENT_URI, values,
                "${CallLog.Calls.TYPE} = ? AND ${CallLog.Calls.NEW} = 1", arrayOf(CallLog.Calls.MISSED_TYPE.toString())
            )
        } catch (err: Exception) {
            Log.w(TAG, "The missed calls were not marked seen: ${err.message}")
        }
    }

    /**
     * Whether [number] (E.164) called or was called in the last [days] days (the screening's known caller), by the
     * call log; null when it cannot be read.
     */
    fun inLog(context: Context, number: String, days: Int): Boolean? {
        if (number.isEmpty() || !granted(context, Manifest.permission.READ_CALL_LOG)) return null
        val since = System.currentTimeMillis() - days * 86_400_000L
        val digits = number.filter { it.isDigit() }.takeLast(10)
        if (digits.length < 3) return false
        return try {
            context.contentResolver.query(
                CallLog.Calls.CONTENT_URI, arrayOf(CallLog.Calls.NUMBER),
                "${CallLog.Calls.DATE} >= ? AND ${CallLog.Calls.TYPE} != ? AND ${CallLog.Calls.NUMBER} LIKE ?",
                arrayOf(since.toString(), CallLog.Calls.BLOCKED_TYPE.toString(), "%$digits"), null
            )?.use { cursor ->
                var found = false
                while (!found && cursor.moveToNext()) found = PhoneNumberUtils.compare(cursor.getString(0) ?: "", number)
                found
            } ?: false
        } catch (err: Exception) {
            null
        }
    }

    /** The voicemail number of the SIM of [subId], or null (none, or no permission to read it). */
    fun voicemailNumber(context: Context, subId: Long): String? {
        if (!granted(context, Manifest.permission.READ_PHONE_STATE)) return null
        return try {
            val telephony = context.getSystemService(TelephonyManager::class.java) ?: return null
            telephony.createForSubscriptionId(subId.toInt()).voiceMailNumber?.takeIf { it.isNotBlank() }
        } catch (err: Exception) {
            Log.w(TAG, "The SIM's voicemail number was not read: ${err.message}")
            null
        }
    }

    /**
     * Voicemail, the Dialer's long 1 (the keypad's, and the shell Dialer's through Rust's `sim_dial` with
     * `{voicemail: true}`): the voicemail number of the SIM of [subId] (-1: the default voice SIM's) placed on that SIM
     * by [place], which asks whether it is an emergency number first, as for every call. Answers as [place] does, or
     * `{state: refused, reason: noSim | noVoicemail}`.
     */
    @JvmStatic
    fun voicemail(context: Context, subId: Long): String {
        val app = context.applicationContext
        val sim = if (subId >= 0) subId else defaultSubId(app)
        if (sim < 0) return answer("refused", false, "noSim")
        val number = voicemailNumber(app, sim) ?: return answer("refused", false, "noVoicemail")
        return place(app, number, sim)
    }

    /** The default voice SIM's subscription, else the first SIM's, else -1. */
    fun defaultSubId(context: Context): Long {
        val id = SubscriptionManager.getDefaultVoiceSubscriptionId()
        if (id != SubscriptionManager.INVALID_SUBSCRIPTION_ID) return id.toLong()
        return subscriptions(context).firstOrNull()?.subscriptionId?.toLong() ?: -1L
    }
}
