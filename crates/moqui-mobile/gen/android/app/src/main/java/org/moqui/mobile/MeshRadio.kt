// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.ParcelUuid
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import com.hoho.android.usbserial.driver.UsbSerialDriver
import com.hoho.android.usbserial.driver.UsbSerialPort
import com.hoho.android.usbserial.driver.UsbSerialProber
import com.hoho.android.usbserial.util.SerialInputOutputManager
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The account's own mesh radio on the phone (plans/archive/Chat-Mesh.md §4.7, CM10): the device I/O of a MeshCore
 * companion on USB (Android's USB host API with usb-serial-for-android: CDC-ACM, CP210x, CH340 and the rest of its
 * prober) or on Bluetooth LE (the Nordic UART service: frames written to RX with response, notified on TX, an MTU of
 * 512 asked so a 176-byte frame goes whole). The codec, the session and all that follows are Rust's
 * (crates/moqui-mobile/src/radio.rs and moqui-client's mesh): Rust opens, writes and closes a device by its connection
 * number ([open], [write], [close]); what the device reads goes back by `Native.meshData`, and its loss by
 * `Native.meshClosed`.
 *
 * The permissions are asked only when a radio is added ([devices], [prepare]): the USB device's (Android's own
 * question), and Bluetooth's (scan and connect on Android 12+, the precise location before), after the app's dialog
 * that says why. Pairing is Android's: it asks for the radio's PIN when the radio wants it. A radio kept in the
 * background has [MeshRadioService], a foreground service of type connectedDevice with its notification
 * ([keepInBackground]); without it Rust closes the radio when the activity stops.
 */
object MeshRadio {
    internal const val TAG = "moqui-mesh"
    const val ASK_BLUETOOTH = 5
    internal const val CHANNEL = "mesh-radio"
    internal const val NOTIFICATION_ID = 7307
    private const val ACTION_USB_PERMISSION = "org.moqui.mobile.MESH_USB_PERMISSION"
    private const val ASK_WAIT_S = 60L
    /** A Bluetooth open: connection, MTU, services, notifications, and the PIN typed if Android asks for pairing. */
    private const val OPEN_WAIT_S = 60L
    private const val WRITE_WAIT_MS = 5_000L
    private const val USB_WRITE_MS = 2_000
    private const val SCAN_MS = 6_000L

    /** The open devices by connection number. */
    private val links = ConcurrentHashMap<Long, Link>()

    /** A radio is kept in the background: Back takes the app to the background instead of ending it (MainActivity). */
    @Volatile var kept = false
        private set

    /** The activity is started (MainActivity.onStart to onStop): only then may an open ask the person anything. */
    @Volatile var inFront = false

    @Volatile private var answer: CountDownLatch? = null

    /** The USB devices whose permission was asked, by the id of each plug. */
    private val usbAsks = MeshRules.UsbAsks()

    /** A Bluetooth radio whose MTU is too small for a whole frame: tried a few times, then not until saved again. */
    private val mtuGiveUp = MeshRules.GiveUp(3)

    /** The radios an open is under way for: a second open of one waits for none, it is refused. */
    private val connecting: MutableSet<String> = ConcurrentHashMap.newKeySet()

    private interface Link {
        val address: String
        /** Empty when written, else what went wrong. */
        fun write(data: ByteArray): String
        fun close()
    }

    // ---- what Rust calls (src/android.rs), never on the main thread ----

    /** Open the radio `address` of `kind` (`usb`, `ble`) as connection `conn`: empty once connected, else why not. */
    @JvmStatic
    fun open(context: Context, conn: Long, kind: String, address: String): String {
        val app = context.applicationContext
        // a Bluetooth address as the links keep it (upper case), so one radio is one key however it was written
        val key = if (kind == "ble") MeshRules.bluetoothAddress(address) ?: address else address
        // one open of a radio at a time: a second (a reconnect racing the app's return) is refused, not a second link
        if (!connecting.add(key)) return "The radio is being connected already"
        val opened: Pair<Link?, String> = try {
            // one connection to a device: an older one of the same radio (the app left and came back) goes first
            links.entries.filter { it.value.address == key }.forEach { links.remove(it.key)?.close() }
            when (kind) {
                "usb" -> openUsb(app, conn, address)
                "ble" -> openBle(app, conn, address)
                else -> null to "No $kind radios on this phone"
            }
        } catch (err: SecurityException) {
            null to "Not allowed: ${err.message}"
        } catch (err: Exception) {
            null to "The radio did not open: ${err.message}"
        } finally {
            connecting.remove(key)
        }
        val link = opened.first ?: return opened.second.ifEmpty { "The radio did not open" }
        links[conn] = link
        Log.i(TAG, "Connection $conn: the $kind radio is open")
        return ""
    }

    /**
     * Write to connection `conn`: bytes on USB, one whole frame on Bluetooth. Empty when written. The JVM's copy is
     * zeroed after: a key's import frame (over USB only) carries the radio's private key, as Rust zeroes its own. Only
     * this copy: usb-serial-for-android copies a write longer than its first USB packet into a buffer of its own, which
     * is not zeroed.
     */
    @JvmStatic
    fun write(conn: Long, data: ByteArray): String = try {
        links[conn]?.write(data) ?: "The radio is not open"
    } finally {
        data.fill(0)
    }

    /** Close connection `conn`; nothing more is read from it. */
    @JvmStatic
    fun close(conn: Long) {
        links.remove(conn)?.close()
    }

    /** The radios of `kind` there to choose: `{devices: [{address, name}]}`, or `{error}`. */
    @JvmStatic
    fun devices(context: Context, kind: String): String {
        val app = context.applicationContext
        return try {
            when (kind) {
                "usb" -> JSONObject().put("devices", usbDevices(app))
                "ble" -> {
                    if (!allowBluetooth(app)) return error(app.getString(R.string.mesh_bluetooth_refused))
                    val adapter = app.getSystemService(BluetoothManager::class.java)?.adapter
                        ?: return error(app.getString(R.string.mesh_no_bluetooth))
                    if (!adapter.isEnabled) return error(app.getString(R.string.mesh_bluetooth_off))
                    JSONObject().put("devices", scan(app))
                }
                else -> return error("No $kind radios to look for")
            }.toString()
        } catch (err: SecurityException) {
            error(app.getString(R.string.mesh_bluetooth_refused))
        } catch (err: Exception) {
            Log.w(TAG, "Looking for $kind radios failed", err)
            error("${err.message}")
        }
    }

    /** What Android asks before a radio is added: the USB device's permission, Bluetooth's. Empty when given. */
    @JvmStatic
    fun prepare(context: Context, kind: String, address: String): String {
        val app = context.applicationContext
        return when (kind) {
            "usb" -> {
                val device = usbDriver(app, address)?.device ?: return app.getString(R.string.mesh_usb_gone)
                if (askUsb(app, device)) "" else app.getString(R.string.mesh_usb_refused)
            }
            "ble" -> when {
                MeshRules.bluetoothAddress(address) == null -> "Not a Bluetooth address: $address"
                !allowBluetooth(app) -> app.getString(R.string.mesh_bluetooth_refused)
                else -> {
                    // saved again: a radio given up on (its MTU) is tried again
                    mtuGiveUp.reset(MeshRules.bluetoothAddress(address) ?: address)
                    ""
                }
            }
            else -> ""
        }
    }

    /** Whether a radio is kept while the app is in the background: [MeshRadioService] starts or stops. */
    @JvmStatic
    @Synchronized
    fun keepInBackground(context: Context, on: Boolean) {
        val app = context.applicationContext
        if (kept == on) return
        kept = on
        val intent = Intent(app, MeshRadioService::class.java)
        if (!on) {
            app.stopService(intent)
            return
        }
        try {
            ContextCompat.startForegroundService(app, intent)
        } catch (err: Exception) {
            // started from the background (Android 12+ refuses): it starts when the app is next in front
            kept = false
            Log.w(TAG, "The mesh radio's service did not start: ${err.message}")
        }
    }

    /** The service could not run (Android refused its start): nothing keeps a radio now, so Back ends the app again. */
    @Synchronized
    fun serviceFailed() {
        kept = false
    }

    /** Android's question of Bluetooth's permissions was answered ([MainActivity.onRequestPermissionsResult]). */
    fun answered() {
        answer?.countDown()
    }

    private fun error(message: String): String = JSONObject().put("error", message).toString()

    // ---- USB ----

    private fun usbDriver(context: Context, address: String): UsbSerialDriver? {
        val manager = context.getSystemService(UsbManager::class.java) ?: return null
        return UsbSerialProber.getDefaultProber().findAllDrivers(manager)
            .firstOrNull { MeshRules.usbAddress(it.device.vendorId, it.device.productId) == address }
    }

    private fun usbDevices(context: Context): JSONArray {
        val manager = context.getSystemService(UsbManager::class.java) ?: return JSONArray()
        val list = JSONArray()
        for (driver in UsbSerialProber.getDefaultProber().findAllDrivers(manager)) {
            val device = driver.device
            val name = try {
                device.productName
            } catch (err: SecurityException) {
                null
            } ?: driver.javaClass.simpleName.removeSuffix("SerialDriver")
            list.put(JSONObject().put("address", MeshRules.usbAddress(device.vendorId, device.productId)).put("name", name))
        }
        return list
    }

    /** The USB device's permission, Android's own question, waited for; whether given. */
    private fun askUsb(context: Context, device: UsbDevice): Boolean {
        val manager = context.getSystemService(UsbManager::class.java) ?: return false
        if (manager.hasPermission(device)) return true
        val waiting = CountDownLatch(1)
        var granted = false
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(c: Context, intent: Intent) {
                granted = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)
                waiting.countDown()
            }
        }
        ContextCompat.registerReceiver(context, receiver, IntentFilter(ACTION_USB_PERMISSION), ContextCompat.RECEIVER_NOT_EXPORTED)
        try {
            // mutable: Android adds the device and the answer to it; explicit to this app
            val flags = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
            val asked = PendingIntent.getBroadcast(context, 0, Intent(ACTION_USB_PERMISSION).setPackage(context.packageName),
                flags or PendingIntent.FLAG_UPDATE_CURRENT)
            manager.requestPermission(device, asked)
            waiting.await(ASK_WAIT_S, TimeUnit.SECONDS)
        } finally {
            context.unregisterReceiver(receiver)
        }
        return granted && manager.hasPermission(device)
    }

    private fun openUsb(context: Context, conn: Long, address: String): Pair<Link?, String> {
        val manager = context.getSystemService(UsbManager::class.java) ?: return null to "No USB host on this phone"
        val driver = usbDriver(context, address) ?: return null to context.getString(R.string.mesh_usb_gone)
        // a replugged radio is a new device with no permission: Android's question again, once for the plug and only
        // with the app in front; otherwise the status says it is needed
        if (!manager.hasPermission(driver.device)) {
            if (!usbAsks.shouldAsk(driver.device.deviceId, inFront) || !askUsb(context, driver.device)) {
                return null to context.getString(R.string.mesh_usb_permission_needed)
            }
        }
        val connection = manager.openDevice(driver.device) ?: return null to "The USB device did not open"
        val port = driver.ports.firstOrNull() ?: return null to "The USB device has no serial port"
        port.open(connection)
        try {
            port.setParameters(MeshRules.USB_BAUD, 8, UsbSerialPort.STOPBITS_1, UsbSerialPort.PARITY_NONE)
            // as a desktop's serial port opens: an nRF52's USB serial sends only with DTR set; both lines up together
            // leave an ESP32's reset circuit as it was
            port.setDTR(true)
            port.setRTS(true)
        } catch (err: Exception) {
            Log.i(TAG, "USB lines not set: ${err.message}")
        }
        val link = UsbLink(address, conn, port)
        link.start()
        return link to ""
    }

    private class UsbLink(override val address: String, private val conn: Long, private val port: UsbSerialPort) :
        Link, SerialInputOutputManager.Listener {
        private val io = SerialInputOutputManager(port, this)
        @Volatile private var closed = false

        fun start() {
            io.start()
        }

        override fun onNewData(data: ByteArray) {
            if (closed) return
            MeshRules.usbPiece(data)?.let { Native.meshDataSafe(conn, it) }
        }

        override fun onRunError(e: Exception) {
            if (closed) return
            closed = true
            Native.meshClosedSafe(conn, "The USB radio went away: ${e.message}")
            release()
            links.remove(conn)
        }

        override fun write(data: ByteArray): String {
            if (closed) return "The radio is not open"
            return try {
                port.write(data, USB_WRITE_MS)
                ""
            } catch (err: Exception) {
                "The USB write failed: ${err.message}"
            }
        }

        override fun close() {
            closed = true
            release()
        }

        private fun release() {
            try {
                io.stop()
            } catch (err: Exception) {
                // stopped
            }
            try {
                port.close()
            } catch (err: Exception) {
                // closed
            }
        }
    }

    // ---- Bluetooth LE ----

    private fun bluetoothAllowed(context: Context, permissions: List<String>): Boolean =
        permissions.all { context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }

    /**
     * Bluetooth's permissions, asked after the app's dialog that says why when they are not given yet; whether given
     * now. Waits for the answer, so never on the main thread.
     */
    private fun allowBluetooth(context: Context): Boolean {
        val wanted = MeshRules.bluetoothPermissions(Build.VERSION.SDK_INT)
        if (bluetoothAllowed(context, wanted)) return true
        val activity = CallManager.appActivity() ?: return false
        val waiting = CountDownLatch(1)
        answer = waiting
        var asked = false
        Handler(Looper.getMainLooper()).post {
            if (activity.isFinishing || activity.isDestroyed) {
                waiting.countDown()
                return@post
            }
            ObscuredTouches.show(
                android.app.AlertDialog.Builder(activity)
                    .setTitle(R.string.ask_bluetooth_title)
                    .setMessage(R.string.ask_bluetooth_reason)
                    .setPositiveButton(R.string.ask_continue) { _, _ ->
                        asked = true
                        activity.requestPermissions(wanted.toTypedArray(), ASK_BLUETOOTH)
                    }
                    .setNegativeButton(R.string.ask_not_now, null)
                    .setOnDismissListener { if (!asked) waiting.countDown() }
            )
        }
        waiting.await(ASK_WAIT_S, TimeUnit.SECONDS)
        answer = null
        return bluetoothAllowed(context, wanted)
    }

    /** The radios that offer the Nordic UART service, found in a short scan, and the paired ones, strongest first. */
    @SuppressLint("MissingPermission")
    private fun scan(context: Context): JSONArray {
        val adapter = context.getSystemService(BluetoothManager::class.java)?.adapter ?: return JSONArray()
        val found = LinkedHashMap<String, Pair<String, Int>>()
        val scanner = adapter.bluetoothLeScanner
        if (scanner != null) {
            val callback = object : ScanCallback() {
                override fun onScanResult(callbackType: Int, result: ScanResult) {
                    val name = result.scanRecord?.deviceName ?: result.device.name ?: result.device.address
                    synchronized(found) { found[result.device.address] = name to result.rssi }
                }
            }
            val filter = ScanFilter.Builder().setServiceUuid(ParcelUuid(MeshRules.SERVICE)).build()
            val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build()
            scanner.startScan(listOf(filter), settings, callback)
            try {
                Thread.sleep(SCAN_MS)
            } finally {
                scanner.stopScan(callback)
            }
        }
        // a radio paired already and connected to another app does not advertise
        for (device in adapter.bondedDevices.orEmpty()) {
            if (device.type == BluetoothDevice.DEVICE_TYPE_CLASSIC) continue
            synchronized(found) { found.putIfAbsent(device.address, (device.name ?: device.address) to Int.MIN_VALUE) }
        }
        val list = JSONArray()
        synchronized(found) {
            found.entries.sortedByDescending { it.value.second }
                .forEach { list.put(JSONObject().put("address", it.key).put("name", it.value.first)) }
        }
        return list
    }

    private fun openBle(context: Context, conn: Long, address: String): Pair<Link?, String> {
        val checked = MeshRules.bluetoothAddress(address) ?: return null to "Not a Bluetooth address: $address"
        MeshRules.connectPermission(Build.VERSION.SDK_INT)?.let {
            if (context.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED) {
                return null to context.getString(R.string.mesh_bluetooth_refused)
            }
        }
        val adapter = context.getSystemService(BluetoothManager::class.java)?.adapter
            ?: return null to context.getString(R.string.mesh_no_bluetooth)
        if (!adapter.isEnabled) return null to context.getString(R.string.mesh_bluetooth_off)
        if (mtuGiveUp.givenUp(checked)) return null to context.getString(R.string.mesh_mtu_given_up)
        val device = adapter.getRemoteDevice(checked)
        val bonded = bond(context, device)
        if (bonded.isNotEmpty()) return null to bonded
        val link = BleLink(checked, conn)
        val failed = link.connect(context, device)
        if (failed.isEmpty()) return link to ""
        if (link.mtuTooSmall) mtuGiveUp.failed(checked)
        return null to failed
    }

    /**
     * The radio bonded (paired in Android) before its link counts: a MeshCore companion's link is encrypted only so.
     * Whether the pairing asked for a PIN is the radio's setting and is not known here. Not bonded yet, Android's pairing (its PIN question) is started and
     * waited for while the app is in front; in the background it is refused. Empty when bonded.
     */
    @SuppressLint("MissingPermission")
    private fun bond(context: Context, device: BluetoothDevice): String {
        val unpaired = context.getString(R.string.mesh_bluetooth_unpaired)
        when (MeshRules.bond(device.bondState == BluetoothDevice.BOND_BONDED, inFront)) {
            MeshRules.Bond.READY -> return ""
            MeshRules.Bond.REFUSE -> return unpaired
            MeshRules.Bond.PAIR -> {}
        }
        val waiting = CountDownLatch(1)
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(c: Context, intent: Intent) {
                val changed = IntentCompat.getParcelableExtra(intent, BluetoothDevice.EXTRA_DEVICE, BluetoothDevice::class.java)
                if (changed?.address != device.address) return
                val state = intent.getIntExtra(BluetoothDevice.EXTRA_BOND_STATE, BluetoothDevice.BOND_NONE)
                if (state != BluetoothDevice.BOND_BONDING) waiting.countDown()
            }
        }
        // exported: since Android 13 Bluetooth's broadcasts come from the Bluetooth process (uid 1002), which a
        // not-exported receiver does not hear; ACTION_BOND_STATE_CHANGED is a protected broadcast only the system sends,
        // and the address is checked
        ContextCompat.registerReceiver(context, receiver, IntentFilter(BluetoothDevice.ACTION_BOND_STATE_CHANGED),
            ContextCompat.RECEIVER_EXPORTED)
        try {
            if (device.bondState != BluetoothDevice.BOND_BONDING && !device.createBond()) return unpaired
            waiting.await(OPEN_WAIT_S, TimeUnit.SECONDS)
        } finally {
            context.unregisterReceiver(receiver)
        }
        return if (device.bondState == BluetoothDevice.BOND_BONDED) "" else unpaired
    }

    @SuppressLint("MissingPermission")
    private class BleLink(override val address: String, private val conn: Long) : Link {
        private var gatt: BluetoothGatt? = null
        private var rx: BluetoothGattCharacteristic? = null
        private val ready = CountDownLatch(1)
        @Volatile private var failure: String? = null
        @Volatile private var mtu = MeshRules.MTU_DEFAULT
        @Volatile private var closed = false
        /** The open failed for an MTU too small for a whole frame (counted toward giving up on the radio). */
        @Volatile var mtuTooSmall = false
            private set
        private val slot = MeshRules.WriteSlot()
        private val writing = Any()

        private val callback = object : BluetoothGattCallback() {
            override fun onConnectionStateChange(g: BluetoothGatt, status: Int, newState: Int) {
                if (newState == BluetoothProfile.STATE_CONNECTED && status == BluetoothGatt.GATT_SUCCESS) {
                    if (!g.requestMtu(MeshRules.MTU_WANTED)) g.discoverServices()
                    return
                }
                if (newState != BluetoothProfile.STATE_DISCONNECTED) return
                if (ready.count > 0) {
                    fail("The Bluetooth connection failed ($status)")
                } else if (!closed) {
                    closed = true
                    slot.done(false)
                    Native.meshClosedSafe(conn, "The Bluetooth radio went away ($status)")
                    links.remove(conn)
                }
                g.close()
            }

            override fun onMtuChanged(g: BluetoothGatt, mtu: Int, status: Int) {
                if (status == BluetoothGatt.GATT_SUCCESS) this@BleLink.mtu = mtu
                g.discoverServices()
            }

            override fun onServicesDiscovered(g: BluetoothGatt, status: Int) {
                val service = g.getService(MeshRules.SERVICE)
                val tx = service?.getCharacteristic(MeshRules.TX)
                rx = service?.getCharacteristic(MeshRules.RX)
                val cccd = tx?.getDescriptor(MeshRules.CCCD)
                if (status != BluetoothGatt.GATT_SUCCESS || rx == null || cccd == null) {
                    fail("Not a MeshCore radio: it has no Nordic UART service")
                    return
                }
                g.setCharacteristicNotification(tx, true)
                val enable = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
                val written = if (Build.VERSION.SDK_INT >= 33) {
                    g.writeDescriptor(cccd, enable) == BluetoothStatusCodes.SUCCESS
                } else {
                    @Suppress("DEPRECATION")
                    cccd.setValue(enable)
                    @Suppress("DEPRECATION")
                    g.writeDescriptor(cccd)
                }
                if (!written) fail("The radio's notifications could not be turned on")
            }

            override fun onDescriptorWrite(g: BluetoothGatt, descriptor: BluetoothGattDescriptor, status: Int) {
                if (status == BluetoothGatt.GATT_SUCCESS && g.device.bondState != BluetoothDevice.BOND_BONDED) {
                    // the bond went (removed in Android's settings) between the check and here
                    fail("The radio is not paired: pair it with its PIN and try again")
                } else if (status == BluetoothGatt.GATT_SUCCESS) {
                    ready.countDown()
                } else {
                    // a radio that wants pairing refuses until the PIN was typed in Android's question
                    fail("The radio refused its notifications ($status): pair it with its PIN and try again")
                }
            }

            override fun onCharacteristicChanged(g: BluetoothGatt, characteristic: BluetoothGattCharacteristic, value: ByteArray) {
                received(characteristic, value)
            }

            @Deprecated("Android 12 and before")
            override fun onCharacteristicChanged(g: BluetoothGatt, characteristic: BluetoothGattCharacteristic) {
                @Suppress("DEPRECATION")
                received(characteristic, characteristic.value)
            }

            override fun onCharacteristicWrite(g: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int) {
                slot.done(status == BluetoothGatt.GATT_SUCCESS)
            }
        }

        private fun received(characteristic: BluetoothGattCharacteristic, value: ByteArray?) {
            if (closed || characteristic.uuid != MeshRules.TX) return
            MeshRules.frameOf(value)?.let { Native.meshDataSafe(conn, it) }
        }

        /** The open failed: nothing it hears from now on goes to Rust (the bond found missing, a refusal). */
        private fun fail(why: String) {
            if (failure == null) failure = why
            closed = true
            ready.countDown()
        }

        /** Empty once connected with its notifications on, else why not. */
        fun connect(context: Context, device: BluetoothDevice): String {
            gatt = device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE)
                ?: return "The Bluetooth connection did not start"
            if (!ready.await(OPEN_WAIT_S, TimeUnit.SECONDS)) fail("The radio did not answer over Bluetooth")
            // a link that cannot carry a whole frame would fail at its first long write and connect again for ever:
            // refused, with its reason in the status
            if (failure == null && !MeshRules.mtuEnough(mtu)) {
                mtuTooSmall = true
                fail(context.getString(R.string.mesh_mtu_too_small, mtu))
            }
            failure?.let {
                close()
                return it
            }
            return ""
        }

        override fun write(data: ByteArray): String {
            if (closed) return "The radio is not open"
            if (!MeshRules.fitsMtu(data.size, mtu)) return "A frame of ${data.size} bytes does not fit the link's MTU of $mtu"
            val g = gatt ?: return "The radio is not open"
            val c = rx ?: return "The radio is not open"
            synchronized(writing) {
                val number = slot.begin()
                val started = if (Build.VERSION.SDK_INT >= 33) {
                    g.writeCharacteristic(c, data, BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT) == BluetoothStatusCodes.SUCCESS
                } else {
                    @Suppress("DEPRECATION")
                    c.writeType = BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
                    @Suppress("DEPRECATION")
                    c.setValue(data)
                    @Suppress("DEPRECATION")
                    g.writeCharacteristic(c)
                }
                if (!started) return "The Bluetooth write did not start"
                return when (slot.await(number, WRITE_WAIT_MS)) {
                    true -> ""
                    false -> "The radio refused the write"
                    null -> "The radio did not confirm the write"
                }
            }
        }

        override fun close() {
            closed = true
            slot.done(false)
            gatt?.let {
                try {
                    it.disconnect()
                    it.close()
                } catch (err: Exception) {
                    // gone
                }
            }
            gatt = null
        }
    }

    // ---- the service ----

    internal fun notification(context: Context): Notification {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (manager != null && manager.getNotificationChannel(CHANNEL) == null) {
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, context.getString(R.string.channel_mesh_radio), NotificationManager.IMPORTANCE_LOW)
            )
        }
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
            PendingIntent.getActivity(context, 7, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }
        return NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setContentTitle(context.getString(R.string.mesh_radio_kept_title))
            .setContentText(context.getString(R.string.mesh_radio_kept_text))
            .setOngoing(true)
            .setContentIntent(open)
            .build()
    }
}

/**
 * Keeps the process, and so the mesh radio Rust holds open, while the app is in the background, when the person chose
 * that for the radio ([MeshRadio.keepInBackground]): a foreground service of type connectedDevice with its
 * notification. Rust polls the radio for waiting messages while it runs (plans/archive/Chat-Mesh.md §4.7: only then).
 * Not sticky: a process Android ended does not start it again without the app.
 */
class MeshRadioService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        try {
            val notification = MeshRadio.notification(this)
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(MeshRadio.NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
            } else {
                startForeground(MeshRadio.NOTIFICATION_ID, notification)
            }
        } catch (err: Exception) {
            Log.w(MeshRadio.TAG, "The mesh radio's service could not run: ${err.message}")
            MeshRadio.serviceFailed()
            stopSelf()
        }
        return START_NOT_STICKY
    }
}
