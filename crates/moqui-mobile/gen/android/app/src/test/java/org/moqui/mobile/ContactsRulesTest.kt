// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ContactsRulesTest {
    @Test
    fun thePhotoHashIsRustsLowerCaseHexSha256() {
        // SHA-256("abc"), FIPS 180-2's vector, as moqui_client::carddav::plan::photo_hash gives it
        assertEquals(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ContactsRules.photoHash("abc".toByteArray())
        )
    }

    @Test
    fun aUnitIsNeverSplitAcrossBatches() {
        assertFalse("an empty batch takes any unit", ContactsRules.startsNewBatch(0, 250))
        assertFalse(ContactsRules.startsNewBatch(90, 10))
        assertTrue(ContactsRules.startsNewBatch(90, 11))
        assertTrue(ContactsRules.startsNewBatch(1, ContactsRules.BATCH_MAX))
    }

    @Test
    fun theAppComingToTheFrontSyncsOnlyAStaleAccount() {
        val now = 10_000_000L
        assertTrue("never tried", ContactsRules.syncOnFront(0L, now))
        assertFalse(ContactsRules.syncOnFront(now - 60_000L, now))
        assertTrue(ContactsRules.syncOnFront(now - ContactsRules.FRONT_STALE_MS - 1, now))
        assertTrue("a clock set back", ContactsRules.syncOnFront(now + 60_000L, now))
    }

    @Test
    fun thePeriodIsAtLeastAndroidsLeast() {
        assertEquals(3600L, ContactsRules.period(3600L))
        assertEquals(ContactsRules.PERIOD_MIN_S, ContactsRules.period(60L))
    }

    @Test
    fun onlyTheRowsRustMapsGoAndOnlyKnownColumnsComeBack() {
        assertTrue(ContactsRules.CARD_MIMETYPE in ContactsRules.SENT_MIMETYPES)
        assertTrue(ContactsRules.GROUP_MEMBERSHIP in ContactsRules.SENT_MIMETYPES)
        assertFalse("the photo goes apart", "vnd.android.cursor.item/photo" in ContactsRules.SENT_MIMETYPES)
        assertTrue("data10" in ContactsRules.ROW_COLUMNS && "group_sourceid" in ContactsRules.ROW_COLUMNS)
        assertFalse("never the photo's blob", "data15" in ContactsRules.ROW_COLUMNS)
        assertFalse("never another raw contact", "raw_contact_id" in ContactsRules.ROW_COLUMNS)
    }

    @Test
    fun aPhotoTooLargeIsNotReadWhole() {
        val bytes = ByteArray(1000) { it.toByte() }
        assertArrayEquals(bytes, ContactsRules.readAtMost(bytes.inputStream(), 1000))
        assertNull(ContactsRules.readAtMost(bytes.inputStream(), 999))
    }

    @Test
    fun aThumbnailsTypeIsByItsSignature() {
        assertEquals("image/png", ContactsRules.imageType(byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D)))
        assertEquals("image/jpeg", ContactsRules.imageType(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte())))
    }

    @Test
    fun onlyThePhotosOwnDirtyMarkIsCleared() {
        assertTrue("clean before, the photo landed, dirty now", ContactsRules.clearDirtyAfterPhoto(false, true, true))
        assertFalse("an edit to send stays", ContactsRules.clearDirtyAfterPhoto(true, true, true))
        assertFalse("the photo not landed yet", ContactsRules.clearDirtyAfterPhoto(false, false, true))
        assertFalse("nothing to clear", ContactsRules.clearDirtyAfterPhoto(false, true, false))
    }

    @Test
    fun idsAreKeptAsTextAndReadBack() {
        assertEquals("3,14", ContactsRules.idsText(listOf(3L, 14L)))
        assertEquals(listOf(3L, 14L), ContactsRules.idsOf("3,14"))
        assertEquals(emptyList<Long>(), ContactsRules.idsOf(null))
        assertEquals(listOf(7L), ContactsRules.idsOf(",x, 7"))
    }

    @Test
    fun theDeletionsOfTheLastDayAreKeptByBook() {
        val day = 24 * 3_600_000L
        val now = 10 * day
        val two = listOf(ContactsRules.Deleted(now - 1_000, 4, "/dav/a b/"), ContactsRules.Deleted(now, 1, "/dav/c/"))
        assertEquals("${now - 1_000} 4 /dav/a b/\n$now 1 /dav/c/", ContactsRules.deletedText(two))
        assertEquals(two, ContactsRules.deletedOf(ContactsRules.deletedText(two), now))
        assertEquals("a day later", listOf(two[1]), ContactsRules.deletedOf(ContactsRules.deletedText(two), now + day))
        assertEquals("none", emptyList<ContactsRules.Deleted>(), ContactsRules.deletedOf(null, now))
        assertEquals("not a record", emptyList<ContactsRules.Deleted>(), ContactsRules.deletedOf("x\n12\n", now))
    }

    @Test
    fun aRefusedPasswordIsToldApartFromAFailure() {
        assertEquals("unauthorized", ContactsRules.errorOf("unauthorized"))
        assertEquals("off", ContactsRules.errorOf("off"))
        assertEquals("failed", ContactsRules.errorOf("failed"))
        assertEquals("failed", ContactsRules.errorOf("anything"))
    }
}
