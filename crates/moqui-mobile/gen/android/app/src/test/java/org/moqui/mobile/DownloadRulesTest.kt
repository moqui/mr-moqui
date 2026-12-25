// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DownloadRulesTest {
    private val known = mapOf("pdf" to "application/pdf", "txt" to "text/plain", "apk" to "application/vnd.android.package-archive")

    @Test
    fun theReasonIsRusts() {
        assertEquals(Pair(DownloadRules.Reason.SPACE, 0), DownloadRules.reason("space"))
        assertEquals(Pair(DownloadRules.Reason.CUT, 0), DownloadRules.reason("cut"))
        assertEquals(Pair(DownloadRules.Reason.REFUSED, 404), DownloadRules.reason("refused 404"))
        assertEquals(Pair(DownloadRules.Reason.MANY, 0), DownloadRules.reason("many"))
        assertEquals(Pair(DownloadRules.Reason.OTHER, 0), DownloadRules.reason("place"))
    }

    /** MediaStore adds an extension to a name whose own is not its type's: the name's own extension decides. */
    @Test
    fun aFileKeepsItsNamesExtension() {
        assertEquals("application/pdf", DownloadRules.type("a.PDF", "application/octet-stream", known::get))
        assertEquals("text/plain", DownloadRules.type("a.txt", "application/pdf", known::get))
        assertEquals("application/octet-stream", DownloadRules.type("a.moquivault", "text/plain", known::get))
        assertEquals("application/pdf", DownloadRules.type("attachment", "application/pdf; charset=x", known::get))
        assertEquals("application/octet-stream", DownloadRules.type("attachment", "", known::get))
        assertEquals("application/octet-stream", DownloadRules.type("attachment", "not a type", known::get))
    }

    @Test
    fun aFileThePhoneCouldRunIsNotOpened() {
        assertTrue(DownloadRules.runnable("App.APK", "application/octet-stream"))
        assertTrue(DownloadRules.runnable("app", "application/vnd.android.package-archive"))
        assertTrue(DownloadRules.runnable("run.sh", "text/plain"))
        assertFalse(DownloadRules.runnable("report.pdf", "application/pdf"))
    }

    @Test
    fun aNameTakenIsNumbered() {
        val there = setOf("a.txt", "a (1).txt", "b")
        assertEquals("c.txt", DownloadRules.free("c.txt") { it in there })
        assertEquals("a (2).txt", DownloadRules.free("a.txt") { it in there })
        assertEquals("b (1)", DownloadRules.free("b") { it in there })
    }
}
