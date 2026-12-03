// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.net.wifi.WifiManager

/**
 * Multicast held open while the client's DNS-SD browse looks for the account's server on the local network (Rust asks by
 * name, src/android.rs lan_multicast; plans/archive/Chat-Mesh.md §4.8): Android drops multicast packets to an app that
 * holds no WifiManager.MulticastLock, so without it the browse finds nothing. One lock, reference counted, so browses
 * for two servers at once each hold it; it is held only for a browse of a second or two, as it costs battery.
 */
object LanMulticast {
    private var lock: WifiManager.MulticastLock? = null

    /** Take the lock (on) or give it back (off); whether that was done. */
    @JvmStatic
    @Synchronized
    fun hold(context: Context, on: Boolean): Boolean {
        val held = lock ?: run {
            val wifi = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager ?: return false
            wifi.createMulticastLock("moqui-lan").also {
                it.setReferenceCounted(true)
                lock = it
            }
        }
        return try {
            if (on) held.acquire() else if (held.isHeld) held.release()
            true
        } catch (err: RuntimeException) {
            // a release with none held, or a lock refused without its permission
            false
        }
    }
}
