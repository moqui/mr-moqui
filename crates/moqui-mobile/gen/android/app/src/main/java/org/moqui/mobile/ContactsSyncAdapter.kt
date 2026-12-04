// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.accounts.Account
import android.content.AbstractThreadedSyncAdapter
import android.content.ContentProviderClient
import android.content.Context
import android.content.SyncResult
import android.os.Bundle
import android.util.Log

/**
 * The contacts sync adapter (`res/xml/syncadapter.xml`: com.android.contacts, the app's account type, uploads), in
 * [ContactsSyncService]: Android runs [onPerformSync] on a thread of its own, one sync at a time, and the sync itself is
 * [ContactsSync.perform] (plans/archive/Comms-Messaging2.md §4).
 */
class ContactsSyncAdapter(context: Context) : AbstractThreadedSyncAdapter(context, true, false) {
    override fun onPerformSync(
        account: Account,
        extras: Bundle,
        authority: String,
        provider: ContentProviderClient,
        syncResult: SyncResult,
    ) {
        try {
            ContactsSync.perform(context, account, provider, syncResult)
        } catch (err: Exception) {
            Log.e("moqui-contacts", "The contacts sync failed", err)
            syncResult.databaseError = true
        }
    }
}
