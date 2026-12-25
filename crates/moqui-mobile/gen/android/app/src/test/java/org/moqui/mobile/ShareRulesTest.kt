// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ShareRulesTest {
    private val own = "org.moqui.mobile"

    @Test
    fun anotherAppsContentAddressIsRead() {
        assertFalse(ShareRules.refused("content", "com.google.android.apps.photos.contentprovider", own, "com.google.android.apps.photos", false))
        assertFalse(ShareRules.refused("content", "media", own, "com.android.providers.media.module", false))
        assertFalse(ShareRules.refused("content", "com.android.externalstorage.documents", own, "com.android.externalstorage", false))
        // a provider whose read permission the app holds is read by the app's own right: refused
        // a cloud provider's document, as Android's own picker answers a page's file field with
        assertFalse(ShareRules.refused("content", "com.google.android.apps.docs.storage", own, "com.google.android.apps.docs", false))
        assertTrue(ShareRules.refused("content", "com.example.files", own, "com.example", true))
    }

    /** Android's picker names the work profile's file by that user's id; another app's share may not. */
    @Test
    fun aFileOfTheWorkProfileIsTakenFromThePickerAlone() {
        val work = "10@com.android.providers.media.documents"
        assertFalse(ShareRules.refused("content", work, own, null, false, 0, true))
        assertTrue("a share", ShareRules.refused("content", work, own, null, false, 0, false))
        // this user's own id says nothing: the rules are for the rest
        assertFalse(ShareRules.refused("content", "0@media", own, "com.android.providers.media.module", false, 0, false))
        assertFalse(ShareRules.refused("content", work, own, "com.android.providers.media", false, 10, false))
        assertTrue(ShareRules.refused("content", "10@$own.fileprovider", own, null, false, 10, true))
        assertTrue(ShareRules.refused("content", "0@com.android.contacts", own, "com.android.providers.contacts", false, 0, true))
        // no id before the @, and none that Android would read
        for (odd in listOf("@media", "x@media", "-2@media", "10@", "1@2@media")) assertTrue(odd, ShareRules.refused("content", odd, own, null, false, 0, true))
        assertEquals(Pair(10, "media"), ShareRules.userOf("10@media"))
        assertEquals(Pair(null, "media"), ShareRules.userOf("media"))
    }

    @Test
    fun theAppsOwnFilesAndProvidersAndAUserIdAreRefused() {
        // a file: address would read the app's own private files
        assertTrue(ShareRules.refused("file", "", own, null, false))
        assertTrue(ShareRules.refused("FILE", null, own, null, false))
        assertTrue(ShareRules.refused("content", null, own, null, false))
        // a user id past a prefix check names the app's own FileProvider
        assertTrue(ShareRules.refused("content", "0@org.moqui.mobile.fileprovider", own, null, false))
        assertTrue(ShareRules.refused("content", "org.moqui.mobile.fileprovider", own, own, false))
        // the app's own by the package Android resolves, whatever its name
        assertTrue(ShareRules.refused("content", "some.other.name", own, own, false))
        assertTrue(ShareRules.refused("content", "ORG.MOQUI.MOBILE", own, null, false))
        // the contacts the app reads by its own permission
        for (authority in listOf("com.android.contacts", "contacts", "call_log", "sms", "telephony.x")) {
            assertTrue(authority, ShareRules.refused("content", authority, own, "com.android.providers.contacts", false))
        }
    }

    @Test
    fun aSharesFilesAreCappedAsTheServerTakesThem() {
        assertEquals("src/share.rs FILES_MAX", 10, ShareRules.FILES_MAX)
        assertEquals("capture#File's 20 MB", 20L * 1024 * 1024, ShareRules.FILE_MAX)
        assertTrue(ShareRules.fits(ShareRules.FILE_MAX, 0))
        assertFalse(ShareRules.fits(ShareRules.FILE_MAX + 1, 0))
        assertTrue(ShareRules.fits(10, ShareRules.TOTAL_MAX - 10))
        assertFalse(ShareRules.fits(11, ShareRules.TOTAL_MAX - 10))
    }

    @Test
    fun aSharedNameIsItsLastSegmentWithNoControlCharacter() {
        assertEquals("photo.jpg", ShareRules.name("/storage/emulated/0/DCIM/photo.jpg"))
        assertEquals("report.pdf", ShareRules.name("C:\\docs\\report.pdf"))
        assertEquals("ab", ShareRules.name("a\u0000b"))
        assertEquals("file", ShareRules.name(null))
        assertEquals("file", ShareRules.name("dir/"))
        assertEquals(120, ShareRules.name("n".repeat(500)).length)
    }
}
