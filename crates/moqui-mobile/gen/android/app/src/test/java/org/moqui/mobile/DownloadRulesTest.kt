// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.view.KeyEvent
import android.view.MotionEvent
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
        assertEquals(Pair(DownloadRules.Reason.ACCOUNT, 0), DownloadRules.reason("account"))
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

    /** Android tells the choosers of two files apart by nothing but the code: no two have one. */
    @Test
    fun eachFilesOpenAndShareAreItsOwn() {
        val seen = HashSet<Int>()
        var next = 0
        repeat(200) {
            val (codes, after) = DownloadRules.codes(next)
            assertTrue(seen.add(codes.first) && seen.add(codes.second))
            next = after
        }
    }

    /** MediaStore numbers a name to 31 and then refuses it, with an IllegalStateException. */
    @Test
    fun aFileMediaStoreNumbersNoFurtherTakesAnotherName() {
        val now = java.time.LocalDateTime.of(2026, 12, 25, 9, 5, 7)
        val asked = mutableListOf<String?>()
        DownloadRules.keep("Users.csv", now) { asked.add(it) }
        assertEquals(listOf<String?>(null), asked)
        asked.clear()
        DownloadRules.keep("Users.csv", now) { asked.add(it); check(it != null) }
        assertEquals(listOf(null, "Users 2026-12-25 090507.csv"), asked)
        asked.clear()
        DownloadRules.keep("LICENSE", now) { asked.add(it); check(it != null) }
        assertEquals("LICENSE 2026-12-25 090507", asked.last())
    }

    @Test
    fun aTapIsOneFingerThatStays() {
        val tap = TapWatch(10f)
        fun touch(vararg events: Triple<Int, Float, Boolean>) = events.map { (action, y, obscured) -> tap.taps(action, 5f, y, obscured) }.last()
        val down = MotionEvent.ACTION_DOWN
        val up = MotionEvent.ACTION_UP
        val move = MotionEvent.ACTION_MOVE
        assertTrue(touch(Triple(down, 5f, false), Triple(move, 8f, false), Triple(up, 9f, false)))
        assertFalse("a scroll", touch(Triple(down, 5f, false), Triple(move, 80f, false), Triple(up, 6f, false)))
        assertFalse("a fling", touch(Triple(down, 5f, false), Triple(up, 80f, false)))
        assertFalse("a pinch", touch(Triple(down, 5f, false), Triple(MotionEvent.ACTION_POINTER_DOWN, 5f, false), Triple(up, 5f, false)))
        assertFalse("taken back", touch(Triple(down, 5f, false), Triple(MotionEvent.ACTION_CANCEL, 5f, false), Triple(up, 5f, false)))
        assertFalse("through another app's window", touch(Triple(down, 5f, true), Triple(up, 5f, true)))
        assertFalse("no touch", touch(Triple(up, 5f, false)))
        assertTrue(TapWatch.presses(KeyEvent.KEYCODE_ENTER))
        assertFalse(TapWatch.presses(KeyEvent.KEYCODE_VOLUME_UP))
    }

    /** The name the person is asked about is the one the file is saved under. */
    @Test
    fun aNameWithNoEndingGetsItsTypes() {
        val ofType = { type: String -> mapOf("application/vnd.android.package-archive" to "apk", "text/csv" to "csv")[type] }
        assertEquals("invoice.apk", DownloadRules.whole("invoice", "application/vnd.android.package-archive", ofType))
        assertEquals("Users.csv", DownloadRules.whole("Users", "Text/CSV; charset=utf-8", ofType))
        assertEquals("a.txt", DownloadRules.whole("a.txt", "text/csv", ofType))
        assertEquals("LICENSE", DownloadRules.whole("LICENSE", "application/octet-stream", ofType))
        assertEquals("LICENSE", DownloadRules.whole("LICENSE", "", ofType))
        // and MediaStore adds none to it: the type kept is the ending's
        assertEquals("text/csv", DownloadRules.type("Users.csv", "text/plain") { "text/csv" })
    }

    /** A question that went with its activity, or was answered, is not dismissed again: Android throws at that. */
    @Test
    fun aQuestionIsDismissedOnceAndNotOnceItIsGone() {
        var dismissed = 0
        val open = OpenQuestion { dismissed++ }
        open.close()
        open.close()
        assertEquals(1, dismissed)
        val answered = OpenQuestion { dismissed++ }
        answered.gone()
        answered.close()
        assertEquals(1, dismissed)
    }

    @Test
    fun aNameTakenIsNumbered() {
        val there = setOf("a.txt", "a (1).txt", "b")
        assertEquals("c.txt", DownloadRules.free("c.txt") { it in there })
        assertEquals("a (2).txt", DownloadRules.free("a.txt") { it in there })
        assertEquals("b (1)", DownloadRules.free("b") { it in there })
    }
}
