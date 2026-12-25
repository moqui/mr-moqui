// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.accounts.Account
import android.accounts.AccountManager
import android.content.ContentProviderClient
import android.content.ContentProviderOperation
import android.content.ContentProviderResult
import android.content.ContentResolver
import android.content.ContentUris
import android.content.ContentValues
import android.content.OperationApplicationException
import android.content.Context
import android.content.SharedPreferences
import android.content.SyncResult
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.ContactsContract
import android.provider.ContactsContract.CommonDataKinds.Photo
import android.provider.ContactsContract.Data
import android.provider.ContactsContract.Groups
import android.provider.ContactsContract.RawContacts
import android.util.Base64
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.lang.ref.WeakReference
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The server's contact books in the phone's contacts, both ways (plans/archive/Comms-Messaging2.md §4): one Android account of
 * the app's type (`@string/account_type`, `<applicationId>.account`) per MR Moqui account that turned the sync on,
 * named `username@host`, its MR Moqui account id in its user data ([USER_ACCOUNT_ID]). Rust turns it on and off
 * (src/contacts.rs, through JNI: [ask], [addAccount], [removeAccount], [state]); the app password is in Rust's key
 * store, never in AccountManager.
 *
 * One sync ([perform], from [ContactsSyncAdapter]): the account's groups (one per book: `SOURCE_ID` the book's href,
 * `SYNC1` its ctag, `GROUP_IS_READ_ONLY`) and raw contacts (`SOURCE_ID` the card's href, `SYNC1` its etag, `SYNC2` its
 * book's href, `SYNC3` the card photo's id, `SYNC4` the SHA-256 of the thumbnail Android stored of it, `DIRTY`,
 * `DELETED`, and the data rows and photo of the dirty ones only) go to Rust as JSON (`Native.contactsSync`), which makes
 * the CardDAV requests and answers a plan. The plan is applied in this order, in `applyBatch` batches of at most
 * [ContactsRules.BATCH_MAX] operations as the sync adapter (`CALLER_IS_SYNCADAPTER`, so its writes leave `DIRTY` alone):
 * the uploaded cards' href, etag and book, and `DIRTY` 0 only where `VERSION` is still the one read (an edit made during
 * the sync goes next time, over the same card with its new etag); the groups; the raw contacts to delete; the cards (one
 * fetched back after its upload, for its photo's id, only where `VERSION` is still the one read); photos last, through
 * `RawContacts.DisplayPhoto`. A read-only book's group is `GROUP_IS_READ_ONLY` and its raw contacts `RAW_CONTACT_IS_READ_ONLY`, so Android's editor
 * offers no edit; the server wins a conflict.
 *
 * A server change comes by push ([Push]: `contactsChanged`, [requestSync], expedited); a periodic sync every hour while a
 * push service reaches the app, else every 15 minutes (Rust's `period`); and a sync as the app comes to the front when
 * the last try is over 15 minutes old ([onFront]).
 */
object ContactsSync {
    private const val TAG = "moqui-contacts"
    /** The request code of the contacts permissions asked for the sync ([ask]). */
    const val ASK_CONTACTS_SYNC = 7
    /** The longest [ask] waits for the person's answer. */
    private const val ASK_WAIT_S = 60L
    /** The user data of the Android account: its MR Moqui account id. */
    const val USER_ACCOUNT_ID = "accountId"
    private const val PREFS = "moqui-contacts-sync"
    /** How long a photo's thumbnail is waited for (Android makes it in the background), in steps of [PHOTO_STEP_MS]. */
    private const val PHOTO_STEPS = 15
    private const val PHOTO_STEP_MS = 100L
    private val AUTHORITY = ContactsContract.AUTHORITY

    @Volatile private var answer: CountDownLatch? = null

    fun accountType(context: Context): String = context.getString(R.string.account_type)

    private fun prefs(context: Context): SharedPreferences =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** Whether the app may read and write the contacts. */
    fun granted(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.READ_CONTACTS) == PackageManager.PERMISSION_GRANTED &&
            context.checkSelfPermission(Manifest.permission.WRITE_CONTACTS) == PackageManager.PERMISSION_GRANTED

    /**
     * The contacts permissions for the sync (read and write), asked when they are not given: the app's reason first, then
     * the system's question; waits for the answer. Whether both are given; false when the person said Not now or the
     * app is not in front. Not on the main thread (src/android.rs contacts_sync_ask).
     */
    @JvmStatic
    fun ask(context: Context): Boolean {
        val app = context.applicationContext
        if (granted(app)) return true
        val activity = CallManager.appActivity() ?: return false
        val waiting = CountDownLatch(1)
        answer = waiting
        Handler(Looper.getMainLooper()).post {
            if (activity.isFinishing || activity.isDestroyed) {
                waiting.countDown()
                return@post
            }
            var asked = false
            ObscuredTouches.show(
                android.app.AlertDialog.Builder(activity)
                    .setTitle(R.string.ask_contacts_sync_title)
                    .setMessage(R.string.ask_contacts_sync_reason)
                    .setPositiveButton(R.string.ask_continue) { _, _ ->
                        asked = true
                        activity.requestPermissions(
                            arrayOf(Manifest.permission.READ_CONTACTS, Manifest.permission.WRITE_CONTACTS),
                            ASK_CONTACTS_SYNC
                        )
                    }
                    .setNegativeButton(R.string.ask_not_now, null)
                    .setOnDismissListener { if (!asked) waiting.countDown() }
            )
        }
        waiting.await(ASK_WAIT_S, TimeUnit.SECONDS)
        answer = null
        return granted(app)
    }

    /** The system's question was answered ([MainActivity.onRequestPermissionsResult]). */
    fun answered(context: Context) {
        answer?.countDown()
        PhoneBook.check(context)
    }

    /** The Android account of the MR Moqui account [accountId], or null. */
    fun accountOf(context: Context, accountId: String): Account? {
        val manager = AccountManager.get(context)
        return manager.getAccountsByType(accountType(context))
            .firstOrNull { manager.getUserData(it, USER_ACCOUNT_ID) == accountId }
    }

    /** The MR Moqui account of an Android account of the app's type, or null for any other. */
    fun accountIdOf(context: Context, account: Account): String? {
        if (account.type != accountType(context)) return null
        return ChatRules.accountId(AccountManager.get(context).getUserData(account, USER_ACCOUNT_ID))
    }

    /**
     * The Android account of [accountId] named [name] made (or the one there kept), syncable, syncing automatically,
     * periodically every [periodSeconds] and once now. Whether Android took it (src/android.rs contacts_add_account).
     */
    @JvmStatic
    fun addAccount(context: Context, accountId: String, name: String, periodSeconds: Long): Boolean {
        val app = context.applicationContext
        if (ChatRules.accountId(accountId) == null || name.isBlank()) return false
        val manager = AccountManager.get(app)
        return try {
            val account = accountOf(app, accountId) ?: run {
                val extras = Bundle().apply { putString(USER_ACCOUNT_ID, accountId) }
                var made = Account(name.take(200), accountType(app))
                if (!manager.addAccountExplicitly(made, null, extras)) {
                    // the name is another MR Moqui account's (two servers on one host): this one's own name, apart
                    made = Account("${name.take(180)} · ${accountId.takeLast(6)}", accountType(app))
                    if (!manager.addAccountExplicitly(made, null, extras)) return false
                }
                made
            }
            ContentResolver.setIsSyncable(account, AUTHORITY, 1)
            ContentResolver.setSyncAutomatically(account, AUTHORITY, true)
            setPeriod(app, account, accountId, periodSeconds)
            prefs(app).edit().remove("error.$accountId").remove("message.$accountId").apply()
            requestSync(account, manual = true)
            Log.i(TAG, "The contacts sync is on for $accountId")
            true
        } catch (err: Exception) {
            Log.w(TAG, "The contacts account was not made: ${err.message}")
            false
        }
    }

    /**
     * The Android account of [accountId] removed (the sync turned off, the account signed out): Android takes its raw
     * contacts and groups with it. Its sync's record here goes too (src/android.rs contacts_remove_account).
     */
    @JvmStatic
    fun removeAccount(context: Context, accountId: String) {
        val app = context.applicationContext
        prefs(app).edit()
            .remove("lastSync.$accountId").remove("lastTry.$accountId").remove("error.$accountId")
            .remove("message.$accountId").remove("period.$accountId").remove("notSynced.$accountId")
            .remove("held.$accountId").remove("deletesApproved.$accountId").remove("deletesUndone.$accountId")
            .remove("deletesSent.$accountId")
            .apply()
        try {
            val account = accountOf(app, accountId) ?: return
            AccountManager.get(app).removeAccountExplicitly(account)
            Log.i(TAG, "The contacts account of $accountId is removed")
        } catch (err: Exception) {
            Log.w(TAG, "The contacts account was not removed: ${err.message}")
        }
    }

    /**
     * The phone's side of the sync's state of [accountId], as JSON: `exists` (its Android account is there), `lastSync`
     * (Unix ms, the last sync that went through), `error` (`unauthorized`: the password is revoked or ended, so the sync
     * is turned on again; `failed`; `permission`: the contacts are no longer allowed), `message` (an error's technical
     * detail) and `notSynced` (cards or writes of the last sync left for the next; src/android.rs contacts_state).
     */
    @JvmStatic
    fun state(context: Context, accountId: String): String {
        val app = context.applicationContext
        val prefs = prefs(app)
        val exists = try {
            accountOf(app, accountId) != null
        } catch (err: Exception) {
            false
        }
        val last = prefs.getLong("lastSync.$accountId", 0L)
        val error = if (exists && !granted(app)) "permission" else prefs.getString("error.$accountId", null)
        return JSONObject()
            .put("exists", exists)
            .put("lastSync", if (last > 0) last else JSONObject.NULL)
            .put("error", error ?: JSONObject.NULL)
            .put("message", prefs.getString("message.$accountId", null) ?: JSONObject.NULL)
            .put("notSynced", prefs.getInt("notSynced.$accountId", 0))
            .toString()
    }

    /** A sync of [accountId]'s contacts now (a push said its books changed): expedited; Android merges the requests. */
    fun requestSync(context: Context, accountId: String) {
        val account = try {
            accountOf(context.applicationContext, accountId)
        } catch (err: Exception) {
            null
        }
        if (account == null) {
            Log.i(TAG, "A contacts change of $accountId, whose sync is off here: nothing to sync")
            return
        }
        requestSync(account, manual = false)
    }

    /** A sync of every account with the sync on (a push with nothing sealed says only that some book changed). */
    fun requestSyncAll(context: Context) {
        try {
            for (account in AccountManager.get(context).getAccountsByType(accountType(context))) {
                requestSync(account, manual = false)
            }
        } catch (err: Exception) {
            Log.w(TAG, "The contacts syncs were not asked for: ${err.message}")
        }
    }

    /** The app came to the front ([MainActivity.onResume]): an account whose last try is stale syncs. */
    fun onFront(context: Context) {
        val app = context.applicationContext
        val now = System.currentTimeMillis()
        try {
            val manager = AccountManager.get(app)
            for (account in manager.getAccountsByType(accountType(app))) {
                val accountId = manager.getUserData(account, USER_ACCOUNT_ID) ?: continue
                if (ContactsRules.syncOnFront(prefs(app).getLong("lastTry.$accountId", 0L), now)) {
                    requestSync(account, manual = false)
                }
            }
        } catch (err: Exception) {
            Log.w(TAG, "The contacts were not synced as the app came to the front: ${err.message}")
        }
    }

    /** The question of [askHeld] that is open. */
    private var heldQuestion: WeakReference<AlertDialog>? = null

    /**
     * Many contacts deleted at once on the phone are not deleted on the server by themselves (Rust's `Plan.held`, kept
     * by the last sync): as the app comes to the front ([MainActivity.onResume]) the person says to delete them there
     * too or to bring them back, and a sync does it. Left without an answer, it is asked again the next time.
     */
    fun askHeld(activity: Activity) {
        if (heldQuestion?.get()?.isShowing == true) return
        val app = activity.applicationContext
        try {
            val manager = AccountManager.get(app)
            for (account in manager.getAccountsByType(accountType(app))) {
                val accountId = manager.getUserData(account, USER_ACCOUNT_ID) ?: continue
                val held = ContactsRules.idsOf(prefs(app).getString("held.$accountId", null))
                if (held.isEmpty()) continue
                val dialog = ObscuredTouches.show(
                    AlertDialog.Builder(activity)
                        .setTitle(R.string.ask_contacts_deleted_title)
                        .setMessage(activity.getString(R.string.ask_contacts_deleted, held.size, account.name))
                        .setPositiveButton(R.string.ask_contacts_deleted_send) { _, _ -> decideHeld(app, account, accountId, held, "deletesApproved") }
                        .setNegativeButton(R.string.ask_contacts_deleted_undo) { _, _ -> decideHeld(app, account, accountId, held, "deletesUndone") }
                ) { created -> LocationShare.guardWindow(created) }
                LocationShare.guardSend(dialog)
                heldQuestion = WeakReference(dialog)
                return
            }
        } catch (err: Exception) {
            Log.w(TAG, "The contacts deleted on the phone were not asked about: ${err.message}")
        }
    }

    /**
     * The person's word on the deletions [held], those asked about alone: kept as [decision] for the sync it asks for.
     * Delete on the server is said of the day's deletions, which are no longer counted; Bring them back leaves the count.
     */
    private fun decideHeld(context: Context, account: Account, accountId: String, held: List<Long>, decision: String) {
        val prefs = prefs(context)
        val ids = ContactsRules.idsOf(prefs.getString("$decision.$accountId", null)).toSet() + held
        val edit = prefs.edit().putString("$decision.$accountId", ContactsRules.idsText(ids)).remove("held.$accountId")
        if (decision == "deletesApproved") edit.remove("deletesSent.$accountId")
        edit.apply()
        requestSync(account, manual = true)
    }

    /** A sync now: expedited, and `manual` (the sync just turned on) even with Android's auto-sync off. */
    private fun requestSync(account: Account, manual: Boolean) {
        val extras = Bundle().apply {
            putBoolean(ContentResolver.SYNC_EXTRAS_EXPEDITED, true)
            if (manual) putBoolean(ContentResolver.SYNC_EXTRAS_MANUAL, true)
        }
        ContentResolver.requestSync(account, AUTHORITY, extras)
    }

    /** The periodic sync every [seconds] (at least Android's least), set again only when it changed. */
    private fun setPeriod(context: Context, account: Account, accountId: String, seconds: Long) {
        val period = ContactsRules.period(seconds)
        if (prefs(context).getLong("period.$accountId", 0L) == period &&
            ContentResolver.getPeriodicSyncs(account, AUTHORITY).any { it.period == period }
        ) return
        ContentResolver.addPeriodicSync(account, AUTHORITY, Bundle.EMPTY, period)
        prefs(context).edit().putLong("period.$accountId", period).apply()
    }

    /**
     * What the last sync of [accountId] came to, for [state]: an error (null: it went through), the technical detail of
     * one, and how many cards or writes did not go through and are tried again at the next sync.
     */
    private fun record(context: Context, accountId: String, error: String?, message: String?, notSynced: Int = 0) {
        val edit = prefs(context).edit()
        if (error == null) edit.putLong("lastSync.$accountId", System.currentTimeMillis()).remove("error.$accountId")
        else edit.putString("error.$accountId", error)
        if (message == null) edit.remove("message.$accountId") else edit.putString("message.$accountId", message.take(500))
        edit.putInt("notSynced.$accountId", notSynced)
        edit.apply()
    }

    // ---- one sync ----

    /** [uri] as the sync adapter of [account]'s: its writes leave `DIRTY` alone, and a delete is for good. */
    private fun syncUri(uri: Uri, account: Account): Uri = uri.buildUpon()
        .appendQueryParameter(ContactsContract.CALLER_IS_SYNCADAPTER, "true")
        .appendQueryParameter(RawContacts.ACCOUNT_NAME, account.name)
        .appendQueryParameter(RawContacts.ACCOUNT_TYPE, account.type)
        .build()

    private fun byId(base: Uri, id: Long, account: Account): Uri = syncUri(ContentUris.withAppendedId(base, id), account)

    private fun displayPhotoUri(id: Long, account: Account): Uri = syncUri(
        Uri.withAppendedPath(ContentUris.withAppendedId(RawContacts.CONTENT_URI, id), RawContacts.DisplayPhoto.CONTENT_DIRECTORY),
        account
    )

    private val ACCOUNT_SELECTION = "${RawContacts.ACCOUNT_NAME}=? AND ${RawContacts.ACCOUNT_TYPE}=?"

    private fun accountArgs(account: Account) = arrayOf(account.name, account.type)

    /** The account's state as read: its JSON for Rust, and what applying the plan needs of it. */
    private class Local(
        val json: JSONObject,
        /** Each group's source id (the book's href), by `_ID`. */
        val groupSources: Map<Long, String>,
        val groupReadOnly: Map<Long, Boolean>,
        /** Groups deleted on the phone: the books are the server's, so they stay. */
        val deletedGroups: List<Long>,
    )

    /**
     * One sync of [account] ([ContactsSyncAdapter.onPerformSync], on the sync's own thread): the state read, the plan
     * asked of Rust (which makes the requests) and applied. What it came to is kept for the phone check ([state]); a
     * network failure is an IO exception for Android, which tries again later, and a refused password an auth one.
     */
    fun perform(context: Context, account: Account, provider: ContentProviderClient, result: SyncResult) {
        val app = context.applicationContext
        val accountId = accountIdOf(app, account) ?: run {
            Log.w(TAG, "A contacts sync of an account that is not the app's: nothing done")
            return
        }
        prefs(app).edit().putLong("lastTry.$accountId", System.currentTimeMillis()).apply()
        if (!granted(app)) {
            record(app, accountId, "permission", null)
            return
        }
        if (!Native.ensure(app)) {
            record(app, accountId, "failed", null)
            result.stats.numIoExceptions++
            return
        }
        val local = try {
            readLocal(account, provider)
        } catch (err: Exception) {
            Log.e(TAG, "The phone's contacts were not read", err)
            record(app, accountId, "failed", err.message)
            result.databaseError = true
            return
        }
        // the person's word on the deletions a sync held ([askHeld])
        val approved = prefs(app).getString("deletesApproved.$accountId", null)
        val undone = prefs(app).getString("deletesUndone.$accountId", null)
        local.json.put("deletesApproved", JSONArray(ContactsRules.idsOf(approved)))
            .put("deletesUndone", JSONArray(ContactsRules.idsOf(undone)))
        // what went over the last day with no question counts with what goes now
        val now = System.currentTimeMillis()
        val sent = ContactsRules.deletedOf(prefs(app).getString("deletesSent.$accountId", null), now)
        val byBook = JSONObject()
        for ((book, list) in sent.groupBy { it.book }) byBook.put(book, list.sumOf { it.count })
        local.json.put("deletesSent", byBook)
        val answer = try {
            JSONObject(Native.contactsSync(Native.dataDir(app), accountId, local.json.toString()) ?: "{}")
        } catch (err: Exception) {
            JSONObject().put("error", "failed").put("message", err.message ?: "no answer")
        }
        if (answer.has("period")) setPeriod(app, account, accountId, answer.optLong("period"))
        val error = answer.optString("error", "")
        if (error.isNotEmpty()) {
            val kind = ContactsRules.errorOf(error)
            Log.w(TAG, "The contacts sync of $accountId: $kind ${answer.optString("message", "")}")
            when (kind) {
                "unauthorized" -> result.stats.numAuthExceptions++
                "off" -> {}
                else -> result.stats.numIoExceptions++
            }
            record(app, accountId, kind, answer.optString("message", "").takeIf { it.isNotEmpty() })
            return
        }
        val plan = answer.optJSONObject("plan") ?: run {
            record(app, accountId, "failed", "no plan")
            result.stats.numParseExceptions++
            return
        }
        val more = plan.optJSONObject("deletesSent") ?: JSONObject()
        // read again: the person may have answered for them meanwhile ([decideHeld])
        val before = ContactsRules.deletedOf(prefs(app).getString("deletesSent.$accountId", null), now)
        val lately = before + more.keys().asSequence().map { ContactsRules.Deleted(now, more.optInt(it), it) }
        prefs(app).edit().putString("deletesSent.$accountId", ContactsRules.deletedText(lately)).apply()
        val failed = apply(account, provider, local, plan, result)
        val stats = plan.optJSONObject("stats") ?: JSONObject()
        val held = longs(plan.optJSONArray("held"))
        Log.i(TAG, "The contacts of $accountId synced: $stats" + if (failed > 0) ", $failed writes failed" else "")
        keepHeld(app, accountId, held, stats.optInt("failed", 0) + failed == 0, approved, undone)
        record(app, accountId, null, null, stats.optInt("failed", 0) + failed + held.size)
    }

    /**
     * After a sync: the deletions it [held], asked about as the app is next in front, and the person's word it was given
     * ([approved], [undone]) forgotten once it went through ([done]), but not a word given since.
     */
    private fun keepHeld(context: Context, accountId: String, held: List<Long>, done: Boolean, approved: String?, undone: String?) {
        val prefs = prefs(context)
        val edit = prefs.edit()
        // decided while this sync ran: the sync the answer asked for does it, so it is not asked again
        val decided = prefs.getString("deletesApproved.$accountId", null) != approved ||
            prefs.getString("deletesUndone.$accountId", null) != undone
        if (held.isEmpty() || decided) edit.remove("held.$accountId")
        else edit.putString("held.$accountId", ContactsRules.idsText(held))
        if (done && !decided) edit.remove("deletesApproved.$accountId").remove("deletesUndone.$accountId")
        edit.apply()
    }

    /** The account's groups and raw contacts, with the data rows and photos of the dirty ones. */
    private fun readLocal(account: Account, provider: ContentProviderClient): Local {
        val groups = JSONArray()
        val sources = HashMap<Long, String>()
        val readOnly = HashMap<Long, Boolean>()
        val deletedGroups = ArrayList<Long>()
        val groupColumns = arrayOf(Groups._ID, Groups.SOURCE_ID, Groups.SYNC1, Groups.GROUP_IS_READ_ONLY, Groups.TITLE, Groups.DELETED)
        provider.query(syncUri(Groups.CONTENT_URI, account), groupColumns, ACCOUNT_SELECTION, accountArgs(account), null)?.use { rows ->
            while (rows.moveToNext()) {
                val id = rows.getLong(0)
                val group = JSONObject().put("id", id).put("readOnly", rows.getInt(3) != 0)
                rows.getString(1)?.let { sources[id] = it; group.put("sourceId", it) }
                rows.getString(2)?.let { group.put("ctag", it) }
                rows.getString(4)?.let { group.put("title", it) }
                readOnly[id] = rows.getInt(3) != 0
                if (rows.getInt(5) != 0) deletedGroups.add(id)
                groups.put(group)
            }
        }
        val contacts = JSONArray()
        val dirty = ArrayList<JSONObject>()
        val rawColumns = arrayOf(
            RawContacts._ID, RawContacts.VERSION, RawContacts.SOURCE_ID, RawContacts.SYNC1, RawContacts.SYNC2,
            RawContacts.SYNC3, RawContacts.SYNC4, RawContacts.DIRTY, RawContacts.DELETED,
        )
        provider.query(syncUri(RawContacts.CONTENT_URI, account), rawColumns, ACCOUNT_SELECTION, accountArgs(account), null)?.use { rows ->
            while (rows.moveToNext()) {
                val contact = JSONObject()
                    .put("id", rows.getLong(0))
                    .put("version", rows.getLong(1))
                    .put("dirty", rows.getInt(7) != 0)
                    .put("deleted", rows.getInt(8) != 0)
                for ((column, name) in listOf(2 to "sourceId", 3 to "etag", 4 to "book", 5 to "photoId", 6 to "photoHash")) {
                    rows.getString(column)?.let { contact.put(name, it) }
                }
                contacts.put(contact)
                if (rows.getInt(7) != 0 && rows.getInt(8) == 0) dirty.add(contact)
            }
        }
        // the data rows and the photo of an edited raw contact only: they go to the server
        for (contact in dirty) readRows(provider, contact.getLong("id"), sources, contact)
        val json = JSONObject().put("groups", groups).put("contacts", contacts)
        return Local(json, sources, readOnly, deletedGroups)
    }

    /** The data rows of the raw contact [id] Rust maps to a card, with its thumbnail and display photo. */
    private fun readRows(provider: ContentProviderClient, id: Long, sources: Map<Long, String>, contact: JSONObject) {
        val rows = JSONArray()
        val columns = arrayOf(Data.MIMETYPE, Data.IS_PRIMARY) + ContactsRules.DATA_COLUMNS
        provider.query(Data.CONTENT_URI, columns, "${Data.RAW_CONTACT_ID}=?", arrayOf(id.toString()), null)?.use { cursor ->
            while (cursor.moveToNext()) {
                val mimetype = cursor.getString(0) ?: continue
                if (mimetype !in ContactsRules.SENT_MIMETYPES) continue
                val row = JSONObject().put("mimetype", mimetype)
                if (mimetype == ContactsRules.GROUP_MEMBERSHIP) {
                    // a membership names its group by row id (data1): Rust has it by the book's href
                    val source = cursor.getString(2)?.toLongOrNull()?.let { sources[it] } ?: continue
                    row.put(ContactsRules.GROUP_SOURCE_ID, source)
                } else {
                    if (cursor.getInt(1) != 0) row.put("is_primary", "1")
                    for ((at, name) in ContactsRules.DATA_COLUMNS.withIndex()) {
                        cursor.getString(2 + at)?.let { row.put(name, it) }
                    }
                }
                rows.put(row)
            }
        }
        contact.put("rows", rows)
        val thumbnail = thumbnailOf(provider, id) ?: return
        contact.put("thumbnail", Base64.encodeToString(thumbnail, Base64.NO_WRAP))
        displayPhotoOf(provider, id)?.let { contact.put("displayPhoto", Base64.encodeToString(it, Base64.NO_WRAP)) }
    }

    /** The thumbnail Android stored of the raw contact's photo (`Photo.PHOTO`), or null. */
    private fun thumbnailOf(provider: ContentProviderClient, id: Long): ByteArray? =
        provider.query(
            Data.CONTENT_URI, arrayOf(Photo.PHOTO), "${Data.RAW_CONTACT_ID}=? AND ${Data.MIMETYPE}=?",
            arrayOf(id.toString(), Photo.CONTENT_ITEM_TYPE), null
        )?.use { if (it.moveToFirst()) it.getBlob(0) else null }

    /** The raw contact's display photo, when it has one of at most [ContactsRules.DISPLAY_PHOTO_MAX] bytes. */
    private fun displayPhotoOf(provider: ContentProviderClient, id: Long): ByteArray? {
        val uri = Uri.withAppendedPath(ContentUris.withAppendedId(RawContacts.CONTENT_URI, id), RawContacts.DisplayPhoto.CONTENT_DIRECTORY)
        return try {
            provider.openAssetFile(uri, "r")?.use { file ->
                file.createInputStream().use { ContactsRules.readAtMost(it, ContactsRules.DISPLAY_PHOTO_MAX) }
            }
        } catch (err: java.io.FileNotFoundException) {
            null
        }
    }

    /** The plan's writes, in batches that are each applied whole; a batch that fails is logged and the rest go on. */
    private class Batch(private val provider: ContentProviderClient) {
        private val ops = ArrayList<ContentProviderOperation>()
        private val applied = ArrayList<Pair<Int, (Array<ContentProviderResult>, Int) -> Unit>>()
        /** The batches that failed, each counted once. */
        var failed = 0

        /** A unit of [size] operations made by [build] from where it starts in the batch; [then] once it is applied. */
        fun add(size: Int, build: (Int) -> List<ContentProviderOperation>, then: ((Array<ContentProviderResult>, Int) -> Unit)? = null) {
            if (ContactsRules.startsNewBatch(ops.size, size)) flush()
            val start = ops.size
            ops.addAll(build(start))
            if (then != null) applied.add(start to then)
        }

        fun add(op: ContentProviderOperation) = add(1, { listOf(op) })

        fun flush() {
            if (ops.isEmpty()) return
            try {
                val results = provider.applyBatch(ArrayList(ops))
                for ((start, then) in applied) then(results, start)
            } catch (err: Exception) {
                failed++
                Log.e(TAG, "A batch of ${ops.size} contacts writes failed: they are written at a later sync", err)
            }
            ops.clear()
            applied.clear()
        }
    }

    /** The plan applied: clean, groups, deletes, cards, the groups that go, then photos. How many batches and photos failed. */
    private fun apply(account: Account, provider: ContentProviderClient, local: Local, plan: JSONObject, result: SyncResult): Int {
        val batch = Batch(provider)
        ensureVisible(account, provider)
        val groupsUri = syncUri(Groups.CONTENT_URI, account)
        val rawUri = syncUri(RawContacts.CONTENT_URI, account)
        for (id in local.deletedGroups) {
            batch.add(ContentProviderOperation.newUpdate(byId(Groups.CONTENT_URI, id, account)).withValue(Groups.DELETED, 0).build())
        }
        // 1. the uploaded cards: DIRTY 0 only where VERSION is still the one read (an edit made since goes next time),
        // then their href, etag and book always, so that edit goes over this card with its new etag, never as a new card
        // or against an old etag. In this order, so the second write cannot move VERSION before the check.
        for (clean in objects(plan.optJSONArray("clean"))) {
            val id = clean.optLong("id")
            batch.add(2, {
                listOf(
                    ContentProviderOperation.newUpdate(rawUri)
                        .withSelection(
                            "${RawContacts._ID}=? AND ${RawContacts.VERSION}=?",
                            arrayOf(id.toString(), clean.optLong("version").toString())
                        )
                        .withValue(RawContacts.DIRTY, 0)
                        .build(),
                    ContentProviderOperation.newUpdate(byId(RawContacts.CONTENT_URI, id, account))
                        .withValue(RawContacts.SOURCE_ID, clean.optString("sourceId"))
                        .withValue(RawContacts.SYNC1, clean.optString("etag"))
                        .withValue(RawContacts.SYNC2, clean.optString("book"))
                        .build(),
                )
            })
            result.stats.numUpdates++
        }
        // 2. the groups: one per book
        for (group in objects(plan.optJSONArray("groupsAdd"))) {
            batch.add(
                ContentProviderOperation.newInsert(groupsUri)
                    .withValue(Groups.ACCOUNT_NAME, account.name)
                    .withValue(Groups.ACCOUNT_TYPE, account.type)
                    .withValue(Groups.SOURCE_ID, group.optString("sourceId"))
                    .withValue(Groups.TITLE, group.optString("title"))
                    .withValue(Groups.SYNC1, group.optString("ctag"))
                    .withValue(Groups.GROUP_IS_READ_ONLY, if (group.optBoolean("readOnly")) 1 else 0)
                    .withValue(Groups.GROUP_VISIBLE, 1)
                    .withValue(Groups.SHOULD_SYNC, 1)
                    .build()
            )
        }
        for (group in objects(plan.optJSONArray("groupsUpdate"))) {
            val id = group.optLong("id")
            val readOnly = group.optBoolean("readOnly")
            batch.add(
                ContentProviderOperation.newUpdate(byId(Groups.CONTENT_URI, id, account))
                    .withValue(Groups.TITLE, group.optString("title"))
                    .withValue(Groups.SYNC1, group.optString("ctag"))
                    .withValue(Groups.GROUP_IS_READ_ONLY, if (readOnly) 1 else 0)
                    .build()
            )
            // a book that went read only (or writable): its raw contacts too
            val source = local.groupSources[id]
            if (source != null && local.groupReadOnly[id] != readOnly) {
                batch.add(
                    ContentProviderOperation.newUpdate(rawUri)
                        .withSelection("$ACCOUNT_SELECTION AND ${RawContacts.SYNC2}=?", arrayOf(account.name, account.type, source))
                        .withValue(RawContacts.RAW_CONTACT_IS_READ_ONLY, if (readOnly) 1 else 0)
                        .build()
                )
            }
        }
        // 3. the raw contacts whose card or book is gone, or that come back anew
        for (id in longs(plan.optJSONArray("deletes"))) {
            batch.add(ContentProviderOperation.newDelete(byId(RawContacts.CONTENT_URI, id, account)).build())
            result.stats.numDeletes++
        }
        batch.flush()
        // 4. the cards; a new raw contact's id comes with its batch's results. One fetched back after its upload (for
        // its photo's id) is guarded by the VERSION read, each in a batch of its own (4b)
        val written = ArrayList<Pair<JSONObject, Long>>()
        val guarded = ArrayList<JSONObject>()
        for (card in objects(plan.optJSONArray("cards"))) {
            val id = if (card.isNull("id")) null else card.optLong("id")
            if (id != null && !card.isNull("version")) {
                guarded.add(card)
                result.stats.numUpdates++
                continue
            }
            val rows = objects(card.optJSONArray("rows"))
            val size = rows.size + if (id == null) 1 else 2
            batch.add(size, { start -> cardOps(account, card, id, rows, start) }) { results, start ->
                val rawId = id ?: results.getOrNull(start)?.uri?.let { ContentUris.parseId(it) }
                if (rawId != null && rawId > 0) written.add(card to rawId)
            }
            if (id == null) result.stats.numInserts++ else result.stats.numUpdates++
        }
        batch.flush()
        var guardsFailed = 0
        for (card in guarded) {
            if (!writeGuarded(account, provider, card)) guardsFailed++
        }
        // the groups of the books that are gone, after the guarded cards: a contact that leaves a group with it may get
        // a new VERSION
        for (id in longs(plan.optJSONArray("groupsRemove"))) {
            batch.add(ContentProviderOperation.newDelete(byId(Groups.CONTENT_URI, id, account)).build())
        }
        batch.flush()
        // 5. the photos, last
        var photosFailed = 0
        for ((card, rawId) in written) {
            val photo = card.optJSONObject("photo")
            try {
                when {
                    photo == null -> removePhoto(account, provider, rawId)
                    photo.optBoolean("keep") -> {}
                    else -> writePhoto(account, provider, rawId, photo.optString("data", ""), photo.optString("id", ""))
                }
            } catch (err: Exception) {
                photosFailed++
                Log.w(TAG, "A contact's photo was not written: ${err.message}")
            }
        }
        return batch.failed + guardsFailed + photosFailed
    }

    /**
     * A card fetched back after this sync uploaded it (`version`, the `VERSION` read): its rows, and the hash of the
     * photo the raw contact has (the one that went up) in `SYNC4`, only where `VERSION` is still that one, by an assert
     * that fails the batch when it moved. Then an edit made during the sync stays as it is, dirty, and goes next time.
     * The server's id of the photo goes to `SYNC3` either way: by id, as the sync adapter, it touches nothing else.
     * Whether nothing failed (a moved `VERSION` is no failure).
     */
    private fun writeGuarded(account: Account, provider: ContentProviderClient, card: JSONObject): Boolean {
        val id = card.optLong("id")
        val version = card.optLong("version")
        val photoId = card.optJSONObject("photo")?.optString("id", "")?.takeIf { it.isNotEmpty() }
        var done = true
        try {
            val ops = ArrayList<ContentProviderOperation>()
            ops.add(
                ContentProviderOperation.newAssertQuery(byId(RawContacts.CONTENT_URI, id, account))
                    .withSelection("${RawContacts.VERSION}=?", arrayOf(version.toString()))
                    .withExpectedCount(1)
                    .build()
            )
            thumbnailOf(provider, id)?.let { thumbnail ->
                ops.add(
                    ContentProviderOperation.newUpdate(byId(RawContacts.CONTENT_URI, id, account))
                        .withValue(RawContacts.SYNC4, ContactsRules.photoHash(thumbnail))
                        .build()
                )
            }
            ops.addAll(cardOps(account, card, id, objects(card.optJSONArray("rows")), 0))
            provider.applyBatch(ops)
        } catch (err: OperationApplicationException) {
            Log.i(TAG, "A contact edited during the sync keeps its edit: it goes at the next sync")
        } catch (err: Exception) {
            done = false
            Log.w(TAG, "A contact fetched back after its upload was not written: ${err.message}")
        }
        if (photoId != null) {
            try {
                provider.update(byId(RawContacts.CONTENT_URI, id, account), ContentValues().apply { put(RawContacts.SYNC3, photoId) }, null, null)
            } catch (err: Exception) {
                done = false
                Log.w(TAG, "A contact's photo id was not kept: ${err.message}")
            }
        }
        return done
    }

    /** A card's writes: its raw contact (made, or updated with its data rows but the photo deleted), then its rows. */
    private fun cardOps(account: Account, card: JSONObject, id: Long?, rows: List<JSONObject>, start: Int): List<ContentProviderOperation> {
        val ops = ArrayList<ContentProviderOperation>()
        val dataUri = syncUri(Data.CONTENT_URI, account)
        val values = ContentValues().apply {
            put(RawContacts.SOURCE_ID, card.optString("sourceId"))
            put(RawContacts.SYNC1, card.optString("etag"))
            put(RawContacts.SYNC2, card.optString("book"))
            put(RawContacts.RAW_CONTACT_IS_READ_ONLY, if (card.optBoolean("readOnly")) 1 else 0)
        }
        if (id == null) {
            values.put(RawContacts.ACCOUNT_NAME, account.name)
            values.put(RawContacts.ACCOUNT_TYPE, account.type)
            ops.add(ContentProviderOperation.newInsert(syncUri(RawContacts.CONTENT_URI, account)).withValues(values).build())
        } else {
            // the server's card wins over an edit on the phone (a conflict, a read-only book)
            if (card.optBoolean("clearDirty")) values.put(RawContacts.DIRTY, 0)
            ops.add(ContentProviderOperation.newUpdate(byId(RawContacts.CONTENT_URI, id, account)).withValues(values).build())
            ops.add(
                ContentProviderOperation.newDelete(dataUri)
                    .withSelection("${Data.RAW_CONTACT_ID}=? AND ${Data.MIMETYPE}<>?", arrayOf(id.toString(), Photo.CONTENT_ITEM_TYPE))
                    .build()
            )
        }
        for (row in rows) {
            val data = ContentValues()
            for (key in row.keys()) {
                if (key in ContactsRules.ROW_COLUMNS) data.put(key, row.optString(key))
            }
            if (!data.containsKey(Data.MIMETYPE)) continue
            val insert = ContentProviderOperation.newInsert(dataUri).withValues(data)
            if (id == null) insert.withValueBackReference(Data.RAW_CONTACT_ID, start) else insert.withValue(Data.RAW_CONTACT_ID, id)
            ops.add(insert.build())
        }
        return ops
    }

    /** The raw contact's photo removed, with its photo id and hash. */
    private fun removePhoto(account: Account, provider: ContentProviderClient, rawId: Long) {
        provider.delete(
            syncUri(Data.CONTENT_URI, account), "${Data.RAW_CONTACT_ID}=? AND ${Data.MIMETYPE}=?",
            arrayOf(rawId.toString(), Photo.CONTENT_ITEM_TYPE)
        )
        val values = ContentValues().apply {
            putNull(RawContacts.SYNC3)
            putNull(RawContacts.SYNC4)
        }
        provider.update(byId(RawContacts.CONTENT_URI, rawId, account), values, null, null)
    }

    /** The raw contact's photo row: a stamp its every write changes (its id and data version), and its thumbnail. */
    private class PhotoRow(val stamp: String, val thumbnail: ByteArray?)

    private fun photoRow(provider: ContentProviderClient, rawId: Long): PhotoRow? =
        provider.query(
            Data.CONTENT_URI, arrayOf(Data._ID, Data.DATA_VERSION, Photo.PHOTO), "${Data.RAW_CONTACT_ID}=? AND ${Data.MIMETYPE}=?",
            arrayOf(rawId.toString(), Photo.CONTENT_ITEM_TYPE), null
        )?.use { if (it.moveToFirst()) PhotoRow("${it.getLong(0)}/${it.getLong(1)}", it.getBlob(2)) else null }

    /** The raw contact's `VERSION` and `DIRTY`, or null when it is gone. */
    private fun rawState(provider: ContentProviderClient, rawId: Long): Pair<Long, Boolean>? =
        provider.query(
            ContentUris.withAppendedId(RawContacts.CONTENT_URI, rawId), arrayOf(RawContacts.VERSION, RawContacts.DIRTY),
            null, null, null
        )?.use { if (it.moveToFirst()) it.getLong(0) to (it.getInt(1) != 0) else null }

    /**
     * The card's photo ([data], base64) written as the raw contact's display photo; once Android stored it (in the
     * background: its photo row's stamp changes, waited for at most [PHOTO_STEPS] x [PHOTO_STEP_MS]), the SHA-256 of its
     * thumbnail is kept in `SYNC4` and the card photo's id in `SYNC3`, so an upload tells an unchanged photo by it. The
     * provider's own write of the photo may mark the raw contact dirty (it is not the sync adapter's): when it was clean
     * before, `DIRTY` is cleared again only at the `VERSION` read after the photo landed
     * ([ContactsRules.clearDirtyAfterPhoto]).
     */
    private fun writePhoto(account: Account, provider: ContentProviderClient, rawId: Long, data: String, photoId: String) {
        val bytes = try {
            Base64.decode(data, Base64.DEFAULT)
        } catch (err: IllegalArgumentException) {
            null
        }
        if (bytes == null || bytes.isEmpty()) return
        val before = photoRow(provider, rawId)?.stamp
        val wasDirty = rawState(provider, rawId)?.second ?: return
        provider.openAssetFile(displayPhotoUri(rawId, account), "rw")?.use { file ->
            file.createOutputStream().use { it.write(bytes) }
        }
        var stored: PhotoRow? = null
        for (step in 0 until PHOTO_STEPS) {
            val now = photoRow(provider, rawId)
            if (now?.thumbnail != null && now.stamp != before) {
                stored = now
                break
            }
            Thread.sleep(PHOTO_STEP_MS)
        }
        val hash = stored?.thumbnail?.let { ContactsRules.photoHash(it) }
        val values = ContentValues().apply {
            if (photoId.isNotEmpty()) put(RawContacts.SYNC3, photoId) else putNull(RawContacts.SYNC3)
            if (hash != null) put(RawContacts.SYNC4, hash) else putNull(RawContacts.SYNC4)
        }
        provider.update(byId(RawContacts.CONTENT_URI, rawId, account), values, null, null)
        val (version, dirty) = rawState(provider, rawId) ?: return
        if (ContactsRules.clearDirtyAfterPhoto(wasDirty, stored != null, dirty)) {
            provider.update(
                byId(RawContacts.CONTENT_URI, rawId, account), ContentValues().apply { put(RawContacts.DIRTY, 0) },
                "${RawContacts.VERSION}=?", arrayOf(version.toString())
            )
        }
    }

    /** The account's contacts out of any group are shown too (its Settings row). */
    private fun ensureVisible(account: Account, provider: ContentProviderClient) {
        try {
            val uri = syncUri(ContactsContract.Settings.CONTENT_URI, account)
            val selection = "${ContactsContract.Settings.ACCOUNT_NAME}=? AND ${ContactsContract.Settings.ACCOUNT_TYPE}=?"
            val exists = provider.query(uri, arrayOf(ContactsContract.Settings.UNGROUPED_VISIBLE), selection, accountArgs(account), null)
                ?.use { it.moveToFirst() } ?: false
            val values = ContentValues().apply {
                put(ContactsContract.Settings.UNGROUPED_VISIBLE, 1)
                put(ContactsContract.Settings.SHOULD_SYNC, 1)
            }
            if (exists) {
                provider.update(uri, values, selection, accountArgs(account))
            } else {
                values.put(ContactsContract.Settings.ACCOUNT_NAME, account.name)
                values.put(ContactsContract.Settings.ACCOUNT_TYPE, account.type)
                provider.insert(uri, values)
            }
        } catch (err: Exception) {
            Log.w(TAG, "The account's contacts out of a group may not show: ${err.message}")
        }
    }

    private fun objects(array: JSONArray?): List<JSONObject> =
        if (array == null) emptyList() else (0 until array.length()).mapNotNull { array.optJSONObject(it) }

    private fun longs(array: JSONArray?): List<Long> =
        if (array == null) emptyList() else (0 until array.length()).map { array.optLong(it) }.filter { it > 0 }
}
