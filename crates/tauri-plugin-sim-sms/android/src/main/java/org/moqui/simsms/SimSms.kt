// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.app.Activity
import android.app.Application
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.telephony.PhoneNumberUtils
import android.telephony.SmsManager
import android.telephony.SubscriptionInfo
import android.telephony.SubscriptionManager
import android.telephony.TelephonyManager
import android.util.Log
import androidx.core.content.FileProvider
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * What the crate's Rust asks of Android (crates/tauri-plugin-sim-sms/src/android.rs, its `Phone`): two entry points,
 * [call] (JSON in and out, `{error}` for a failure) and [bytes]. The SIMs and their numbers, `SmsManager` for each SIM
 * (`createForSubscriptionId` from Android 12, `getSmsManagerForSubscriptionId` below), the sends (SMS by
 * `sendMultipartTextMessage`, MMS by `sendMultimediaMessage` with a [SimFileProvider] URI), the MMS fetch, the
 * carrier's MMS limits, a picture scaled to fit, and the take's scheduling ([SimTakeWorker]).
 */
object SimSms {
    private const val TAG = SimSmsNative.TAG

    /** The crate's PendingIntents' actions (to [SimSentReceiver]). */
    const val ACTION_SENT = "org.moqui.simsms.SENT"
    const val ACTION_DELIVERED = "org.moqui.simsms.DELIVERED"
    const val ACTION_MMS_SENT = "org.moqui.simsms.MMS_SENT"
    const val ACTION_MMS_DOWNLOADED = "org.moqui.simsms.MMS_DOWNLOADED"
    const val ACTION_MMS_ACKED = "org.moqui.simsms.MMS_ACKED"

    private val requests = AtomicInteger((System.currentTimeMillis() and 0xFFFFF).toInt())
    private val watching = AtomicBoolean(false)

    /** A JSON call from Rust: `method` with its `json` arguments; the answer's JSON, `{error}` when it failed. */
    @JvmStatic
    fun call(context: Context, method: String, json: String): String {
        return try {
            val args = JSONObject(json)
            when (method) {
                "roleHeld" -> JSONObject().put("held", SimRole.held(context))
                "roleRequest" -> {
                    SimRole.request(context)
                    JSONObject()
                }
                "roleSettings" -> {
                    SimRole.settings(context)
                    JSONObject()
                }
                "otherAppInstalled" -> JSONObject().put("installed", otherAppInstalled(context))
                "lines" -> JSONObject().put("lines", lines(context))
                "e164" -> JSONObject().put(
                    "e164",
                    PhoneNumberUtils.formatNumberToE164(args.optString("number"), countryOf(context, intOrNull(args, "subId")).uppercase(Locale.ROOT))
                        ?: JSONObject.NULL,
                )
                "download" -> {
                    downloadByHand(context, args.getLong("rowId"), args.getLong("threadId"))
                    JSONObject()
                }
                "phoneName" -> JSONObject().put("name", phoneName(context))
                "threads" -> JSONObject().put(
                    "threads", SimProvider.threads(context, longOrNull(args, "before"), args.optInt("limit", 200)),
                )
                "messages" -> JSONObject().put(
                    "rows",
                    SimProvider.messages(context, args.getLong("threadId"), longOrNull(args, "before"), args.optInt("limit", 50)),
                )
                "importThreads" -> JSONObject().put("threads", SimProvider.importThreads(context))
                "importRows" -> SimProvider.importRows(
                    context, args.getLong("threadId"), args.optJSONObject("after"), args.optInt("limit", 100),
                )
                "mmsConfig" -> mmsConfig(context, intOrNull(args, "subId"))
                "sendText" -> sendText(context, args)
                "sendMms" -> sendMms(context, args)
                "threadOf" -> JSONObject().put("threadId", SimProvider.threadOf(context, strings(args.optJSONArray("numbers"))))
                "markRead" -> {
                    val threadId = args.getLong("threadId")
                    SimProvider.markRead(context, threadId)
                    SimNotifications.cancel(context, threadId)
                    JSONObject()
                }
                "markReadUntil" -> {
                    val threadId = args.getLong("threadId")
                    val unread = SimProvider.markReadUntil(context, threadId, args.getLong("until"))
                    // the notification goes only when nothing newer than the read is unread (a code that came since stays)
                    if (unread == 0) SimNotifications.cancel(context, threadId)
                    JSONObject().put("unread", unread)
                }
                "deleteThread" -> {
                    val threadId = args.getLong("threadId")
                    SimProvider.deleteThread(context, threadId)
                    SimNotifications.cancel(context, threadId)
                    JSONObject()
                }
                "schedule" -> {
                    val periodic = args.optBoolean("periodic")
                    SimTakeWorker.schedule(context, args.optBoolean("expedited"), periodic)
                    if (periodic) watchFront(context)
                    SimScreeningWorker.schedule(context)
                    JSONObject()
                }
                else -> JSONObject().put("error", "No call $method")
            }.toString()
        } catch (err: Throwable) {
            Log.w(TAG, "SIM texts: $method failed", err)
            JSONObject().put("error", err.message ?: err.javaClass.simpleName).toString()
        }
    }

    /** A call from Rust with bytes: an MMS part's (`partBytes`), a picture scaled (`scalePicture`); null for none. */
    @JvmStatic
    fun bytes(context: Context, method: String, json: String, input: ByteArray): ByteArray? {
        return try {
            val args = JSONObject(json)
            when (method) {
                "partBytes" -> SimProvider.partBytes(context, args.getLong("partId"))
                "scalePicture" -> scalePicture(input, args.getInt("maxBytes"))
                else -> null
            }
        } catch (err: Throwable) {
            Log.w(TAG, "SIM texts: $method failed", err)
            null
        }
    }

    private fun longOrNull(args: JSONObject, name: String): Long? =
        if (args.has(name) && !args.isNull(name)) args.getLong(name) else null

    private fun intOrNull(args: JSONObject, name: String): Int? =
        if (args.has(name) && !args.isNull(name)) args.getInt(name) else null

    private fun strings(array: JSONArray?): List<String> =
        if (array == null) emptyList() else (0 until array.length()).map { array.getString(it) }

    /** The active SIMs; none without READ_PHONE_STATE. */
    private fun subscriptions(context: Context): List<SubscriptionInfo> {
        return try {
            context.getSystemService(SubscriptionManager::class.java)?.activeSubscriptionInfoList ?: emptyList()
        } catch (err: SecurityException) {
            emptyList()
        }
    }

    /** A SIM's own number: `getPhoneNumber` from Android 13 (READ_SMS, which the default SMS app holds, is enough), else
     *  its `TelephonyManager`'s line 1 number; empty when it reports none. */
    private fun ownNumber(context: Context, info: SubscriptionInfo): String {
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                context.getSystemService(SubscriptionManager::class.java)?.getPhoneNumber(info.subscriptionId) ?: ""
            } else {
                val phone = context.getSystemService(TelephonyManager::class.java)?.createForSubscriptionId(info.subscriptionId)
                @Suppress("DEPRECATION")
                phone?.line1Number ?: ""
            }
        } catch (err: SecurityException) {
            ""
        }
    }

    /** The SIMs: `[{subId, slot, carrier, number, e164, countryIso}]`. */
    fun lines(context: Context): JSONArray {
        val out = JSONArray()
        for (info in subscriptions(context)) {
            val number = ownNumber(context, info)
            val country = info.countryIso ?: ""
            val e164 = if (number.isEmpty()) null else PhoneNumberUtils.formatNumberToE164(number, country.uppercase(Locale.ROOT))
            out.put(
                JSONObject()
                    .put("subId", info.subscriptionId)
                    .put("slot", info.simSlotIndex)
                    .put("carrier", info.carrierName?.toString() ?: "")
                    .put("number", number)
                    .put("e164", e164 ?: JSONObject.NULL)
                    .put("countryIso", country),
            )
        }
        return out
    }

    /** The SIMs' own numbers (as reported, and in E.164). */
    fun ownNumbers(context: Context): List<String> {
        val lines = lines(context)
        return (0 until lines.length()).flatMap { at ->
            val line = lines.getJSONObject(at)
            listOfNotNull(line.optString("number").takeIf { it.isNotEmpty() }, line.optString("e164").takeIf { it.isNotEmpty() && it != "null" })
        }
    }

    /** The countries of the SIMs as read (a SIM's does not change while it is in), by subscription (-1 for none). */
    private val countries = ConcurrentHashMap<Int, String>()

    /** The country of SIM `subId` (lower case), else the network's or the phone's. */
    fun countryOf(context: Context, subId: Int?): String =
        countries.getOrPut(subId ?: -1) { readCountry(context, subId) }

    private fun readCountry(context: Context, subId: Int?): String {
        val subs = subscriptions(context)
        val info = subs.firstOrNull { it.subscriptionId == subId } ?: subs.firstOrNull()
        info?.countryIso?.takeIf { it.isNotEmpty() }?.let { return it }
        val phone = context.getSystemService(TelephonyManager::class.java)
        return phone?.simCountryIso?.takeIf { it.isNotEmpty() }
            ?: phone?.networkCountryIso?.takeIf { it.isNotEmpty() }
            ?: Locale.getDefault().country.lowercase(Locale.ROOT)
    }

    /** The manifest's id of the default APK (`org.moqui.simsms.DEFAULT_APP_ID`, from `MOQUI_ANDROID_DEFAULT_APP_ID`). */
    private const val DEFAULT_APP_ID = "org.moqui.simsms.DEFAULT_APP_ID"

    /**
     * Whether the default APK is installed beside this phone APK (plans/archive/Comms-Messaging2.md §2, the phone APK): both
     * would notify, so the shell says to remove it. The manifest's `<queries>` names it, so Android 11 and later show it.
     */
    fun otherAppInstalled(context: Context): Boolean {
        return try {
            val manager = context.packageManager
            @Suppress("DEPRECATION")
            val info = manager.getApplicationInfo(context.packageName, android.content.pm.PackageManager.GET_META_DATA)
            val other = info.metaData?.getString(DEFAULT_APP_ID)?.takeIf { it.isNotEmpty() && it != context.packageName }
                ?: return false
            @Suppress("DEPRECATION")
            manager.getPackageInfo(other, 0)
            true
        } catch (err: android.content.pm.PackageManager.NameNotFoundException) {
            false
        }
    }

    /** Whether the phone is on mobile data now (not Wi-Fi or another unmetered network): an MMS may wait there. */
    fun onMobileData(context: Context): Boolean {
        return try {
            val manager = context.getSystemService(android.net.ConnectivityManager::class.java) ?: return false
            val caps = manager.getNetworkCapabilities(manager.activeNetwork) ?: return true
            caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_CELLULAR) &&
                !caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI)
        } catch (err: Exception) {
            false
        }
    }

    /** The phone's name: the one the user gave it, else its model. */
    private fun phoneName(context: Context): String =
        Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() }
            ?: Build.MODEL

    /** The SIM a send goes on: the one asked for, else the thread's last, else Android's default for texts. */
    private fun subFor(context: Context, asked: Int?, threadId: Long?): Int {
        if (asked != null && asked >= 0) return asked
        threadId?.let { SimProvider.threadSub(context, it) }?.let { return it }
        return SubscriptionManager.getDefaultSmsSubscriptionId()
    }

    /** `SmsManager` of SIM `subId` (Android's default for an invalid one). */
    fun smsManager(context: Context, subId: Int): SmsManager {
        if (subId == SubscriptionManager.INVALID_SUBSCRIPTION_ID) {
            return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                context.getSystemService(SmsManager::class.java)
            } else {
                @Suppress("DEPRECATION")
                SmsManager.getDefault()
            }
        }
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            context.getSystemService(SmsManager::class.java).createForSubscriptionId(subId)
        } else {
            @Suppress("DEPRECATION")
            SmsManager.getSmsManagerForSubscriptionId(subId)
        }
    }

    /** What the carrier of SIM `subId` allows an MMS (`getCarrierConfigValues`): `phone::MmsConfig`. */
    private fun mmsConfig(context: Context, subId: Int?): JSONObject {
        val values = try {
            smsManager(context, subFor(context, subId, null)).carrierConfigValues
        } catch (err: Exception) {
            null
        }
        return JSONObject()
            .put("maxMessageSize", values?.getInt(SmsManager.MMS_CONFIG_MAX_MESSAGE_SIZE, 300 * 1024) ?: 300 * 1024)
            .put("recipientLimit", values?.getInt(SmsManager.MMS_CONFIG_RECIPIENT_LIMIT, 20) ?: 20)
            .put("smsToMmsTextThreshold", values?.getInt(SmsManager.MMS_CONFIG_SMS_TO_MMS_TEXT_THRESHOLD, -1) ?: -1)
            .put("notifyWapMmsc", values?.getBoolean(SmsManager.MMS_CONFIG_NOTIFY_WAP_MMSC_ENABLED, true) ?: true)
    }

    /** The flags of a PendingIntent Android fills in (a result's extras): mutable from Android 12, as it must be. */
    fun fillInFlags(): Int =
        PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0)

    /** A broadcast to [SimSentReceiver] of `action`, unique by its `key`. */
    fun ownBroadcast(context: Context, action: String, key: String, extras: (Intent) -> Unit): PendingIntent {
        val intent = Intent(context, SimSentReceiver::class.java)
            .setAction(action)
            .setData(Uri.parse("simsms://$action/$key"))
        extras(intent)
        return PendingIntent.getBroadcast(context, requests.incrementAndGet(), intent, fillInFlags())
    }

    /** A text sent by SMS (`phone::TextSend`), its row written to the outbox first: `phone::Started`. */
    private fun sendText(context: Context, args: JSONObject): JSONObject {
        val tag = args.getString("tag")
        val number = args.getString("number")
        val text = args.getString("text")
        val threadHint = SimProvider.threadOf(context, listOf(number))
        val subId = subFor(context, intOrNull(args, "subId"), threadHint)
        val (rowId, date, threadId) = SimProvider.writeOutgoingSms(context, number, text, subId.takeIf { it >= 0 })
            ?: return JSONObject().put("error", "The text was not written to the provider")
        return try {
            val manager = smsManager(context, subId)
            val parts = manager.divideMessage(text)
            val sent = ArrayList<PendingIntent>()
            val delivered = ArrayList<PendingIntent>()
            for (part in parts.indices) {
                sent.add(
                    ownBroadcast(context, ACTION_SENT, "$rowId/$part") {
                        it.putExtra("tag", tag).putExtra("rowId", rowId).putExtra("part", part).putExtra("count", parts.size)
                    },
                )
                delivered.add(
                    ownBroadcast(context, ACTION_DELIVERED, "$rowId/$part") {
                        it.putExtra("tag", tag).putExtra("rowId", rowId).putExtra("part", part).putExtra("count", parts.size)
                    },
                )
            }
            manager.sendMultipartTextMessage(number, null, parts, sent, delivered)
            JSONObject().put("kind", "sms").put("rowId", rowId).put("date", date).put("threadId", threadId)
                .put("parts", parts.size)
        } catch (err: Exception) {
            Log.w(TAG, "SIM texts: a text was not sent", err)
            SimProvider.setSmsSent(context, rowId, false, -2)
            JSONObject().put("kind", "sms").put("rowId", rowId).put("date", date).put("threadId", threadId)
                .put("parts", 1).put("error", err.javaClass.simpleName)
        }
    }

    /** The crate's MMS files in the cache, which [SimFileProvider] serves. */
    fun mmsDir(context: Context): File = File(context.cacheDir, "sim-sms").apply { mkdirs() }

    /** An MMS sent (`phone::MmsSend`: its m-send-req made by Rust), its row and parts written first: `phone::Started`. */
    private fun sendMms(context: Context, args: JSONObject): JSONObject {
        val tag = args.getString("tag")
        val numbers = strings(args.optJSONArray("numbers"))
        val subId = subFor(context, intOrNull(args, "subId"), SimProvider.threadOf(context, numbers))
        val (rowId, date, threadId) = SimProvider.writeOutgoingMms(context, args, subId.takeIf { it >= 0 })
            ?: return JSONObject().put("error", "The MMS was not written to the provider")
        val source = File(args.getString("pduFile"))
        val file = File(mmsDir(context), "send-$rowId.pdu")
        return try {
            source.copyTo(file, overwrite = true)
            source.delete()
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.simsms", file)
            val sent = ownBroadcast(context, ACTION_MMS_SENT, "$rowId") {
                it.putExtra("tag", tag).putExtra("rowId", rowId).putExtra("file", file.absolutePath)
            }
            smsManager(context, subId).sendMultimediaMessage(context, uri, null, null, sent)
            JSONObject().put("kind", "mms").put("rowId", rowId).put("date", date).put("threadId", threadId).put("parts", 1)
        } catch (err: Exception) {
            Log.w(TAG, "SIM texts: an MMS was not sent", err)
            file.delete()
            SimProvider.setMmsSent(context, rowId, false, null)
            JSONObject().put("kind", "mms").put("rowId", rowId).put("date", date).put("threadId", threadId)
                .put("parts", 1).put("error", err.javaClass.simpleName)
        }
    }

    /** Whether a notification's `Content-Location` is one to fetch: an http(s) URL of at most 1024 characters. */
    fun fetchable(location: String): Boolean {
        if (location.isEmpty() || location.length > 1024) return false
        val uri = Uri.parse(location)
        return (uri.scheme == "http" || uri.scheme == "https") && !uri.host.isNullOrEmpty()
    }

    /**
     * A notification not fetched (row `rowId` of thread `threadId`: held, or failed) fetched now by hand, Download or
     * Retry: as [download], and the MMSC told by an m-acknowledge-ind once it is fetched.
     */
    private fun downloadByHand(context: Context, rowId: Long, threadId: Long) {
        val (notified, subId) = SimProvider.notificationOf(context, rowId, threadId)
            ?: throw IllegalArgumentException("No picture message waits in that conversation")
        download(context, subId, notified, rowId, byHand = true)
    }

    /**
     * An MMS's notification fetched from its `Content-Location` into a [SimFileProvider] file; `byHand` for a Download or
     * Retry of the user's, after which the MMSC gets an m-acknowledge-ind (else an m-notifyresp-ind).
     */
    fun download(context: Context, subId: Int?, notified: JSONObject, rowId: Long, byHand: Boolean = false) {
        val location = notified.optString("contentLocation")
        if (!fetchable(location)) {
            Log.w(TAG, "SIM texts: an MMS notification's location is not one to fetch")
            SimProvider.setNotificationFailed(context, rowId, 224)
            return
        }
        SimProvider.setDownloading(context, rowId)
        val file = File(mmsDir(context), "fetch-$rowId.pdu")
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.simsms", file)
        val done = ownBroadcast(context, ACTION_MMS_DOWNLOADED, "$rowId") {
            it.putExtra("rowId", rowId)
                .putExtra("file", file.absolutePath)
                .putExtra("transactionId", notified.optString("transactionId"))
                .putExtra("subId", subId ?: SubscriptionManager.INVALID_SUBSCRIPTION_ID)
                .putExtra("byHand", byHand)
        }
        try {
            val sub = subFor(context, subId, null)
            smsManager(context, sub).downloadMultimediaMessage(context, location, uri, null, done)
        } catch (err: Exception) {
            Log.w(TAG, "SIM texts: an MMS was not fetched", err)
            SimProvider.setNotificationFailed(context, rowId, 192)
        }
    }

    /**
     * The MMSC told of a notification, as AOSP's Messaging does, unless its carrier says not to: fetched (an
     * m-notifyresp-ind, Retrieved), fetched later by hand (`byHand`: an m-acknowledge-ind), or held for the user's
     * Download (`deferred`: an m-notifyresp-ind, Deferred).
     */
    fun acknowledge(context: Context, subId: Int?, transactionId: String, byHand: Boolean = false, deferred: Boolean = false) {
        if (transactionId.isEmpty()) return
        try {
            if (!mmsConfig(context, subId).optBoolean("notifyWapMmsc", true)) return
            val pdu = (if (byHand) SimSmsNative.acknowledge(transactionId) else SimSmsNative.notifyResp(transactionId, !deferred))
                ?: return
            val file = File(mmsDir(context), "ack-${requests.incrementAndGet()}.pdu")
            file.writeBytes(pdu)
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.simsms", file)
            val done = ownBroadcast(context, ACTION_MMS_ACKED, file.name) { it.putExtra("file", file.absolutePath) }
            smsManager(context, subFor(context, subId, null)).sendMultimediaMessage(context, uri, null, null, done)
        } catch (err: Exception) {
            Log.w(TAG, "SIM texts: the MMSC was not told a message was fetched", err)
        }
    }

    /** A picture as a JPEG of at most `maxBytes`, scaled down and its quality lowered until it fits; null if it does not. */
    private fun scalePicture(input: ByteArray, maxBytes: Int): ByteArray? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(input, 0, input.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (bounds.outWidth / sample > 1600 || bounds.outHeight / sample > 1600) sample *= 2
        var bitmap = BitmapFactory.decodeByteArray(input, 0, input.size, BitmapFactory.Options().apply { inSampleSize = sample })
            ?: return null
        try {
            repeat(6) {
                for (quality in intArrayOf(85, 70, 55, 40)) {
                    val out = ByteArrayOutputStream()
                    bitmap.compress(Bitmap.CompressFormat.JPEG, quality, out)
                    if (out.size() <= maxBytes) return out.toByteArray()
                }
                val smaller = Bitmap.createScaledBitmap(bitmap, (bitmap.width * 3 / 4).coerceAtLeast(1), (bitmap.height * 3 / 4).coerceAtLeast(1), true)
                if (smaller !== bitmap) bitmap.recycle()
                bitmap = smaller
            }
            return null
        } finally {
            bitmap.recycle()
        }
    }

    /** With the sync on, the take when the app comes to the front (an activity started while none was). */
    private fun watchFront(context: Context) {
        val app = context.applicationContext as? Application ?: return
        if (!watching.compareAndSet(false, true)) return
        app.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            private var started = 0

            override fun onActivityStarted(activity: Activity) {
                if (started++ == 0) SimTakeWorker.schedule(app, expedited = false, periodic = true, now = true)
            }

            override fun onActivityStopped(activity: Activity) {
                started = (started - 1).coerceAtLeast(0)
            }

            override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {}
            override fun onActivityResumed(activity: Activity) {}
            override fun onActivityPaused(activity: Activity) {}
            override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
            override fun onActivityDestroyed(activity: Activity) {}
        })
    }
}
