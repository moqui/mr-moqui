// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.accounts.AbstractAccountAuthenticator
import android.accounts.Account
import android.accounts.AccountAuthenticatorResponse
import android.accounts.AccountManager
import android.content.Context
import android.content.Intent
import android.os.Bundle

/**
 * The authenticator of the app's account type (`res/xml/authenticator.xml`), which Android needs for the contacts sync's
 * accounts ([ContactsSync], plans/archive/Comms-Messaging2.md §4). It makes no account and holds no credential: Add account in
 * Android's settings opens the app, where the sync is turned on from an MR Moqui account; the app password is in the
 * app's key store, never in AccountManager, and no auth token is given out.
 */
class ContactsAuthenticator(private val context: Context) : AbstractAccountAuthenticator(context) {
    private fun refused(): Bundle = Bundle().apply {
        putInt(AccountManager.KEY_ERROR_CODE, AccountManager.ERROR_CODE_UNSUPPORTED_OPERATION)
        putString(AccountManager.KEY_ERROR_MESSAGE, context.getString(R.string.account_in_app))
    }

    override fun editProperties(response: AccountAuthenticatorResponse?, accountType: String?): Bundle = refused()

    /** Android's Add account: the app opens; the sync is turned on there. */
    override fun addAccount(
        response: AccountAuthenticatorResponse?,
        accountType: String?,
        authTokenType: String?,
        requiredFeatures: Array<out String>?,
        options: Bundle?,
    ): Bundle {
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return refused()
        return Bundle().apply { putParcelable(AccountManager.KEY_INTENT, open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
    }

    override fun confirmCredentials(response: AccountAuthenticatorResponse?, account: Account?, options: Bundle?): Bundle =
        refused()

    /** Refused: the app gives no token out. */
    override fun getAuthToken(
        response: AccountAuthenticatorResponse?,
        account: Account?,
        authTokenType: String?,
        options: Bundle?,
    ): Bundle = refused()

    override fun getAuthTokenLabel(authTokenType: String?): String? = null

    override fun updateCredentials(
        response: AccountAuthenticatorResponse?,
        account: Account?,
        authTokenType: String?,
        options: Bundle?,
    ): Bundle = refused()

    override fun hasFeatures(response: AccountAuthenticatorResponse?, account: Account?, features: Array<out String>?): Bundle =
        Bundle().apply { putBoolean(AccountManager.KEY_BOOLEAN_RESULT, false) }
}
