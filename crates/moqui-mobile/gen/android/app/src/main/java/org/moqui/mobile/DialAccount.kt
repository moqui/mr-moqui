// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.Manifest
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.telecom.Connection
import android.telecom.ConnectionRequest
import android.telecom.DisconnectCause
import android.telecom.PhoneAccount
import android.telecom.PhoneAccountHandle
import android.telecom.TelecomManager
import android.util.Log
import androidx.core.app.NotificationCompat

/**
 * The app as a calling account of the phone (plans/archive/Comms-Messaging.md §9.1): a managed `tel:` PhoneAccount
 * (CAPABILITY_CALL_PROVIDER, android.telecom: androidx.core.telecom has no managed account), so the phone's dialer and
 * Contacts can call a number through the app. It is registered while an account signed in here has a number to call from
 * (the shell says so, `call_dial_account` in src/commands.rs), and Android lists it under Calling accounts, where the
 * user turns it on (the app cannot): the notification check says whether it is on ([state]) and opens that screen
 * ([fix]). Telecom tells the app whether it is on with no permission before Android 12 and from Android 15, but on 12
 * to 14 only with READ_PHONE_NUMBERS, which only the check's fix asks, after a dialog that says why; until then a number
 * that came through it says it is on.
 *
 * A number dialed with it is handed to the app, never called by Telecom: Telecom's call is cancelled at once, and the app
 * opens at its Dialer with the number filled in; the user presses Call, which places it through the server
 * (`place#PhoneCall`, with its caller ID, fraud limits and emergency path). The link carries only a nonce Rust made for
 * the number ([Native.dialLink]), so a link sent to the app by itself opens nothing; but any app may place a call with
 * this account (`placeCall`, `ACTION_CALL`) and so choose the number, which is why nothing is called without the user's
 * tap. Numbers Android treats as emergency numbers never come here: Telecom places them on the SIM.
 */
object DialAccount {
    const val ACCOUNT_ID = "moqui-dial"
    private const val TAG = "moqui-calls"
    /** The notification that hands a number over when Android did not let the app open by itself. */
    private const val HANDOFF_ID = 4_101
    private const val HANDOFF_WAIT_MS = 3_000L
    private const val PREFS = "moqui-dial"
    /** The request code of READ_PHONE_NUMBERS, asked by the check's fix on Android 12 to 14 ([fix]). */
    const val ASK_NUMBERS = 6

    /** How the app is opened with a number's link (a test stands in for it). */
    @Volatile var opener: (Context, Intent) -> Unit = { context, intent -> context.startActivity(intent) }

    fun handle(context: Context): PhoneAccountHandle =
        PhoneAccountHandle(ComponentName(context, CallConnectionService::class.java), ACCOUNT_ID)

    fun isDial(handle: PhoneAccountHandle?): Boolean = handle?.id == ACCOUNT_ID

    /**
     * The calling account registered (`on`: an account here has a number to call from) or taken away (none has); Rust
     * calls it through JNI. Registering again keeps the user's choice of turning it on. Whether Telecom took it.
     */
    @JvmStatic
    fun set(context: Context, on: Boolean): Boolean {
        val telecom = context.getSystemService(TelecomManager::class.java) ?: return false
        val handle = handle(context)
        return try {
            if (on) {
                telecom.registerPhoneAccount(
                    PhoneAccount.builder(handle, context.getString(R.string.dial_account_label))
                        .setCapabilities(PhoneAccount.CAPABILITY_CALL_PROVIDER)
                        .addSupportedUriScheme(PhoneAccount.SCHEME_TEL)
                        .setShortDescription(context.getString(R.string.dial_account_about))
                        .setIcon(Icon.createWithResource(context, R.mipmap.ic_launcher))
                        .build()
                )
            } else {
                telecom.unregisterPhoneAccount(handle)
            }
            // where Telecom does not tell the app whether it is turned on (Android 12 to 14 without READ_PHONE_NUMBERS), a
            // number that came through it says it is; a new registration is not known to be on until then
            val kept = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val prefs = kept.edit().putBoolean("registered", on)
            if (!on || !kept.getBoolean("registered", false)) prefs.putBoolean("used", false)
            prefs.apply()
            Log.i(TAG, if (on) "The calling account is registered" else "The calling account is taken away")
            true
        } catch (err: Exception) {
            Log.w(TAG, "The calling account was not ${if (on) "registered" else "taken away"}: ${err.message}")
            false
        }
    }

    /**
     * The check's state of the account ([CallRules.dialAccountState]): `off` (not registered), `on` (turned on), `disabled`
     * (Telecom says it is not turned on) or `registered` (whether it is on is not known: Android 12 to 14 without
     * READ_PHONE_NUMBERS, and no number came through it yet).
     */
    fun state(context: Context): String {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val registered = prefs.getBoolean("registered", false)
        return CallRules.dialAccountState(registered, prefs.getBoolean("used", false), if (registered) enabled(context) else null)
    }

    private fun numbersGranted(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.READ_PHONE_NUMBERS) == PackageManager.PERMISSION_GRANTED

    /**
     * Whether Telecom has the app's account turned on, as each Android version lets the app read it
     * ([CallRules.dialAccountRead]); null where it may not (Telecom would refuse, and log the refusal), or the account is
     * not Telecom's (any more).
     */
    private fun enabled(context: Context): Boolean? {
        val telecom = context.getSystemService(TelecomManager::class.java) ?: return null
        val handle = handle(context)
        return try {
            val defaultDialer = telecom.defaultDialerPackage == context.packageName
            when (CallRules.dialAccountRead(Build.VERSION.SDK_INT, numbersGranted(context), defaultDialer)) {
                "registered" -> if (Build.VERSION.SDK_INT >= 35) {
                    telecom.registeredPhoneAccounts.firstOrNull { it.accountHandle == handle }?.isEnabled
                } else {
                    null
                }
                "account" -> telecom.getPhoneAccount(handle)?.isEnabled
                else -> null
            }
        } catch (err: Exception) {
            // a SecurityException where a maker's Telecom asks more, or Telecom not there
            Log.w(TAG, "Whether the calling account is on was not read: ${err.message}")
            null
        }
    }

    /**
     * The check's fix: on Android 12 to 14, while Android still asks and it is not granted, a dialog that says why the
     * app wants READ_PHONE_NUMBERS (to read whether its account is on), whose Continue asks it and whose other button
     * opens Calling accounts ([CallRules.askPhoneNumbers]); else Android's Calling accounts screen, where the user turns
     * the app's account on.
     */
    fun fix(context: Context) {
        val activity = CallManager.appActivity()
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (activity != null && CallRules.askPhoneNumbers(
                Build.VERSION.SDK_INT,
                numbersGranted(context),
                prefs.getBoolean("numbersAsked", false),
                activity.shouldShowRequestPermissionRationale(Manifest.permission.READ_PHONE_NUMBERS),
            )
        ) {
            val app = context.applicationContext
            Handler(Looper.getMainLooper()).post {
                if (activity.isFinishing || activity.isDestroyed) return@post
                ObscuredTouches.show(
                    android.app.AlertDialog.Builder(activity)
                        .setTitle(R.string.ask_phone_numbers_title)
                        .setMessage(R.string.ask_phone_numbers_reason)
                        .setPositiveButton(R.string.ask_continue) { _, _ ->
                            // asked only once Android's question is: the dialog left by its other button or Back asks
                            // again at the next tap (the rationale is true only after a real question refused)
                            prefs.edit().putBoolean("numbersAsked", true).apply()
                            activity.requestPermissions(arrayOf(Manifest.permission.READ_PHONE_NUMBERS), ASK_NUMBERS)
                        }
                        .setNegativeButton(R.string.ask_calling_accounts) { _, _ -> callingAccounts(app) }
                )
            }
            return
        }
        callingAccounts(context)
    }

    /** Android's Calling accounts screen (else its settings), where the user turns the app's account on. */
    private fun callingAccounts(context: Context) {
        val intents = listOf(
            Intent(TelecomManager.ACTION_CHANGE_PHONE_ACCOUNTS),
            Intent(android.provider.Settings.ACTION_SETTINGS),
        )
        for (intent in intents) {
            try {
                context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                return
            } catch (err: Exception) {
                Log.w(TAG, "The calling accounts screen did not open: ${err.message}")
            }
        }
    }

    /**
     * The phone's dialer or Contacts called a number with the app's account ([CallConnectionService]): the number goes
     * to the app's Dialer, and Telecom's own call is cancelled.
     */
    fun dialed(context: Context, request: ConnectionRequest?): Connection {
        val app = context.applicationContext
        CallManager.know(app)
        // the user turned the account on: a number came through it
        app.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean("used", true).apply()
        val number = request?.address?.schemeSpecificPart ?: ""
        val nonce = if (Native.ensure(app)) Native.dialLink(number) else null
        if (nonce.isNullOrEmpty()) {
            Log.w(TAG, "A number from the phone's dialer that the app does not call")
            return Connection.createFailedConnection(
                DisconnectCause(DisconnectCause.ERROR, app.getString(R.string.dial_not_called), app.getString(R.string.dial_not_called), "not a number")
            )
        }
        val open = Intent(app, MainActivity::class.java)
            .setAction(Intent.ACTION_VIEW)
            .setData(Uri.parse("org.moqui.mobile:/dial?nonce=$nonce"))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        try {
            opener(app, open)
        } catch (err: Exception) {
            Log.w(TAG, "The app did not open for the number: ${err.message}")
        }
        // Android may not let the app come to the front by itself: a notification then hands the number over on a tap
        Handler(Looper.getMainLooper()).postDelayed({ if (!ChatNotifications.foreground) handoff(app, open, number) }, HANDOFF_WAIT_MS)
        Log.i(TAG, "A number from the phone's dialer goes to the app's Dialer")
        return Connection.createCanceledConnection()
    }

    private fun handoff(context: Context, open: Intent, number: String) {
        ChatNotifications.ensureChannels(context)
        val tap = PendingIntent.getActivity(context, HANDOFF_ID, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val notification = NotificationCompat.Builder(context, ChatRules.MISSED)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(context.getString(R.string.dial_handoff_title))
            .setContentText(context.getString(R.string.dial_handoff_text, CallRules.dialShown(number)))
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setContentIntent(tap)
            .setAutoCancel(true)
            .setTimeoutAfter(CallRules.DIAL_LINK_MS)
            .build()
        try {
            context.getSystemService(NotificationManager::class.java)?.notify(HANDOFF_ID, notification)
        } catch (err: SecurityException) {
            Log.w(TAG, "The number's notification was not shown: ${err.message}")
        }
    }

    /**
     * Telecom did not let a number through the account (it is off, or another call is in the way): the account is not
     * known to be on any more, so the check says so again.
     */
    fun notTaken(context: Context) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean("used", false).apply()
    }

    /** The app opened for the number: its notification goes. */
    fun handedOver(context: Context) {
        context.getSystemService(NotificationManager::class.java)?.cancel(HANDOFF_ID)
    }
}
