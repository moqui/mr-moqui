// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import java.util.UUID
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * The mesh radio's rules ([MeshRadio], plans/archive/Chat-Mesh.md §4.7, CM10), apart from Android so the JVM tests
 * reach them: the Nordic UART service a MeshCore companion offers over Bluetooth LE, what a notification and a write
 * may be (one whole frame, at most 176 bytes, CM0), the permissions Bluetooth needs on each Android, a USB device's
 * address, and the one write in flight that a Bluetooth write with response waits on.
 */
object MeshRules {
    /** MeshCore's companion over Bluetooth: the Nordic UART service; the app writes RX, the radio notifies on TX. */
    val SERVICE: UUID = UUID.fromString("6e400001-b5a3-f393-e0a9-e50e24dcca9e")
    val RX: UUID = UUID.fromString("6e400002-b5a3-f393-e0a9-e50e24dcca9e")
    val TX: UUID = UUID.fromString("6e400003-b5a3-f393-e0a9-e50e24dcca9e")
    /** The client characteristic configuration descriptor, which turns TX's notifications on. */
    val CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

    /** The largest frame either side sends (the firmware's MAX_FRAME_SIZE). */
    const val MAX_FRAME = 176
    /** The MTU asked for: a whole frame needs 179 (3 bytes of ATT header), 512 where the phone allows. */
    const val MTU_WANTED = 512
    /** A link's MTU before the exchange. */
    const val MTU_DEFAULT = 23
    /** A USB companion's serial speed (the companion firmware's). */
    const val USB_BAUD = 115_200

    /** A notification as Rust takes it: one whole frame, or null for none (empty, or longer than any frame). */
    fun frameOf(value: ByteArray?): ByteArray? =
        value?.takeIf { it.isNotEmpty() && it.size <= MAX_FRAME }?.copyOf()

    /** Whether a frame of `size` bytes fits one write at `mtu`. */
    fun fitsMtu(size: Int, mtu: Int): Boolean = size in 1..MAX_FRAME && size <= mtu - 3

    /** What USB read, passed to Rust as it came (a stream, any piece), or null for nothing. */
    fun usbPiece(data: ByteArray?, length: Int = data?.size ?: 0): ByteArray? =
        if (data == null || length <= 0) null else data.copyOf(minOf(length, data.size))

    /**
     * The permissions a Bluetooth radio needs on Android `sdk`: scanning and connecting on 12 (API 31) and later,
     * asked with neverForLocation; before it, a scan needs the precise location.
     */
    fun bluetoothPermissions(sdk: Int): List<String> =
        if (sdk >= 31) {
            listOf("android.permission.BLUETOOTH_SCAN", "android.permission.BLUETOOTH_CONNECT")
        } else {
            listOf("android.permission.ACCESS_FINE_LOCATION")
        }

    /** The permission a Bluetooth connection alone needs (none before Android 12: BLUETOOTH is granted at install). */
    fun connectPermission(sdk: Int): String? = if (sdk >= 31) "android.permission.BLUETOOTH_CONNECT" else null

    /** A USB device's address in a radio's setting: its vendor and product ids, decimal (`6790:29987`, a CH340). */
    fun usbAddress(vendorId: Int, productId: Int): String = "$vendorId:$productId"

    /** Whether an MTU carries a whole frame (179: the largest frame and the ATT header). */
    fun mtuEnough(mtu: Int): Boolean = mtu >= MAX_FRAME + 3

    /** What a Bluetooth radio's bond allows at an open. */
    enum class Bond { READY, PAIR, REFUSE }

    /**
     * A Bluetooth radio counts only once bonded (paired with its PIN, so its link is encrypted and the radio is the one
     * the person paired): bonded, ready; not yet, paired now with Android's PIN question while the app is in front;
     * in the background, refused (no question can be answered there).
     */
    fun bond(bonded: Boolean, inFront: Boolean): Bond = when {
        bonded -> Bond.READY
        inFront -> Bond.PAIR
        else -> Bond.REFUSE
    }

    /**
     * Android's question of a USB device's permission, once for each time it is plugged in (each plug is a new device
     * id; a replugged radio loses the permission it had) and only with the app in front: a reconnect in the background,
     * or one after a No, asks nothing and says the permission is needed.
     */
    class UsbAsks {
        private val asked = HashSet<Int>()

        @Synchronized
        fun shouldAsk(deviceId: Int, inFront: Boolean): Boolean = inFront && asked.add(deviceId)
    }

    /** Opens of one radio that failed for a reason that will not change by itself, counted; past `max` not tried. */
    class GiveUp(private val max: Int) {
        private val failures = HashMap<String, Int>()

        @Synchronized
        fun failed(key: String): Int = (failures[key] ?: 0).plus(1).also { failures[key] = it }

        @Synchronized
        fun givenUp(key: String): Boolean = (failures[key] ?: 0) >= max

        /** Saved again by the person: tried again. */
        @Synchronized
        fun reset(key: String) {
            failures.remove(key)
        }
    }

    /** A Bluetooth address as Android takes it (`C0:FF:EE:00:11:22`). */
    fun bluetoothAddress(address: String): String? =
        address.trim().uppercase().takeIf { Regex("^([0-9A-F]{2}:){5}[0-9A-F]{2}$").matches(it) }

    /**
     * The one Bluetooth write in flight: [begin] before the write, [done] from the GATT callback, [await] for the
     * answer. A callback that comes after its write timed out answers nothing: each write has its own number, and an
     * answer with no write in flight is ignored.
     */
    class WriteSlot {
        private val lock = ReentrantLock()
        private val answered = lock.newCondition()
        private var number = 0L
        private var result: Boolean? = null
        private var inFlight = false

        /** A new write; the number its answer is for. */
        fun begin(): Long = lock.withLock {
            number += 1
            result = null
            inFlight = true
            number
        }

        /** The GATT callback's answer, for the write in flight; none in flight (it timed out), ignored. */
        fun done(ok: Boolean) = lock.withLock {
            if (inFlight && result == null) {
                result = ok
                answered.signalAll()
            }
        }

        /** The answer of write `of`: true or false, or null when it did not come within `ms` (or a newer write began). */
        fun await(of: Long, ms: Long): Boolean? = lock.withLock {
            var left = TimeUnit.MILLISECONDS.toNanos(ms)
            while (result == null && number == of && left > 0) left = answered.awaitNanos(left)
            if (number != of) return@withLock null
            inFlight = false
            result
        }
    }
}
