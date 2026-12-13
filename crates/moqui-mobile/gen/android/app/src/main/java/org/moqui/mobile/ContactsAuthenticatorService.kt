// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.accounts.AccountManager
import android.app.Service
import android.content.Intent
import android.os.IBinder

/** The service AccountManager binds for the app's account type ([ContactsAuthenticator]). */
class ContactsAuthenticatorService : Service() {
    private val authenticator by lazy { ContactsAuthenticator(this) }

    override fun onBind(intent: Intent?): IBinder? =
        if (intent?.action == AccountManager.ACTION_AUTHENTICATOR_INTENT) authenticator.iBinder else null
}
