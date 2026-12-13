// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * The mesh radio's rules (plans/archive/Chat-Mesh.md §4.7, CM10): frames over Bluetooth, bytes over USB, the
 * permissions.
 */
class MeshRulesTest {
    @Test
    fun aNotificationIsOneWholeFrameUpToTheLargest() {
        val largest = ByteArray(MeshRules.MAX_FRAME) { it.toByte() }
        val frame = MeshRules.frameOf(largest)!!
        assertArrayEquals(largest, frame)
        assertNotSame("a copy: Android may reuse its buffer", largest, frame)
        assertNull(MeshRules.frameOf(ByteArray(MeshRules.MAX_FRAME + 1)))
        assertNull(MeshRules.frameOf(ByteArray(0)))
        assertNull(MeshRules.frameOf(null))
    }

    @Test
    fun aWriteFitsTheMtuLessItsHeader() {
        // a whole frame needs an MTU of 179 (CM0); 512 is asked for
        assertTrue(MeshRules.fitsMtu(MeshRules.MAX_FRAME, MeshRules.MAX_FRAME + 3))
        assertFalse(MeshRules.fitsMtu(MeshRules.MAX_FRAME, MeshRules.MAX_FRAME + 2))
        assertTrue(MeshRules.fitsMtu(MeshRules.MAX_FRAME, MeshRules.MTU_WANTED))
        assertFalse("never more than a frame", MeshRules.fitsMtu(MeshRules.MAX_FRAME + 1, MeshRules.MTU_WANTED))
        assertTrue(MeshRules.fitsMtu(20, MeshRules.MTU_DEFAULT))
        assertFalse(MeshRules.fitsMtu(21, MeshRules.MTU_DEFAULT))
        assertFalse(MeshRules.fitsMtu(0, MeshRules.MTU_WANTED))
    }

    @Test
    fun usbBytesPassThroughUnchangedAndInOrder() {
        // a frame (`>`, length, payload) split across reads as USB gives it: Rust's decoder joins them
        val stream = byteArrayOf(0x3e, 0x05, 0x00, 0x0c, 0x93.toByte(), 0x0f, 0x78, 0x00, 0x3e, 0x01, 0x00, 0x83.toByte())
        val passed = ByteArrayOutputStream()
        for (piece in listOf(0..2, 3..3, 4..10, 11..11)) {
            val read = stream.copyOfRange(piece.first, piece.last + 1)
            MeshRules.usbPiece(read)?.let { passed.write(it) }
        }
        assertArrayEquals(stream, passed.toByteArray())
        // a read into a larger buffer passes only what was read
        val buffer = ByteArray(64)
        stream.copyInto(buffer)
        assertArrayEquals(stream, MeshRules.usbPiece(buffer, stream.size))
        assertNull(MeshRules.usbPiece(buffer, 0))
        assertNull(MeshRules.usbPiece(null))
    }

    @Test
    fun bluetoothAsksScanAndConnectFromAndroid12AndLocationBefore() {
        assertEquals(
            listOf("android.permission.BLUETOOTH_SCAN", "android.permission.BLUETOOTH_CONNECT"),
            MeshRules.bluetoothPermissions(31)
        )
        assertEquals(listOf("android.permission.ACCESS_FINE_LOCATION"), MeshRules.bluetoothPermissions(30))
        assertEquals("android.permission.BLUETOOTH_CONNECT", MeshRules.connectPermission(34))
        assertNull(MeshRules.connectPermission(26))
    }

    @Test
    fun addresses() {
        assertEquals("6790:29987", MeshRules.usbAddress(0x1a86, 0x7523))
        assertEquals("C0:FF:EE:00:11:22", MeshRules.bluetoothAddress(" c0:ff:ee:00:11:22 "))
        assertNull(MeshRules.bluetoothAddress("C0:FF:EE:00:11"))
        assertNull(MeshRules.bluetoothAddress("radio.local"))
        assertEquals("6e400001-b5a3-f393-e0a9-e50e24dcca9e", MeshRules.SERVICE.toString())
    }

    @Test
    fun aWriteWaitsForItsOwnAnswer() {
        val slot = MeshRules.WriteSlot()
        // answered before the wait
        val first = slot.begin()
        slot.done(true)
        assertEquals(true, slot.await(first, 1_000))
        // answered from the GATT callback's thread while waiting
        val second = slot.begin()
        val callback = Executors.newSingleThreadScheduledExecutor()
        callback.schedule({ slot.done(false) }, 50, TimeUnit.MILLISECONDS)
        assertEquals(false, slot.await(second, 2_000))
        // no answer: timed out; the late answer, with no write in flight, is ignored and answers nothing after
        val third = slot.begin()
        assertNull(slot.await(third, 30))
        slot.done(true)
        val fourth = slot.begin()
        assertNull(slot.await(fourth, 30))
        callback.shutdown()
    }

    @Test
    fun aBluetoothRadioCountsOnlyBondedAndIsPairedOnlyInFront() {
        assertEquals(MeshRules.Bond.READY, MeshRules.bond(bonded = true, inFront = false))
        assertEquals(MeshRules.Bond.PAIR, MeshRules.bond(bonded = false, inFront = true))
        assertEquals(MeshRules.Bond.REFUSE, MeshRules.bond(bonded = false, inFront = false))
    }

    @Test
    fun aUsbPermissionIsAskedOncePerPlugAndOnlyInFront() {
        val asks = MeshRules.UsbAsks()
        assertFalse("in the background no question", asks.shouldAsk(1001, inFront = false))
        assertTrue(asks.shouldAsk(1001, inFront = true))
        assertFalse("not again for the same plug (a No stands)", asks.shouldAsk(1001, inFront = true))
        assertTrue("plugged in again: a new device id, asked again", asks.shouldAsk(1002, inFront = true))
    }

    @Test
    fun aTooSmallMtuIsGivenUpAfterAFewUntilSavedAgain() {
        assertFalse(MeshRules.mtuEnough(MeshRules.MAX_FRAME + 2))
        assertTrue(MeshRules.mtuEnough(MeshRules.MAX_FRAME + 3))
        val giveUp = MeshRules.GiveUp(3)
        val radio = "C0:FF:EE:00:11:22"
        repeat(2) { giveUp.failed(radio) }
        assertFalse(giveUp.givenUp(radio))
        assertEquals(3, giveUp.failed(radio))
        assertTrue(giveUp.givenUp(radio))
        assertFalse("another radio is its own", giveUp.givenUp("C0:FF:EE:00:11:33"))
        giveUp.reset(radio)
        assertFalse(giveUp.givenUp(radio))
    }
}
