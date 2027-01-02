// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenReasonsTest {
    private fun reasons(vararg held: String) = ScreenReasons().apply { held.forEach { set(it, true) } }

    @Test
    fun whatAPageBlockedStaysBlockedUntilTheNextPageIsDrawn() {
        val reasons = reasons("room:100051", "viewOnce")
        reasons.pageGone()
        assertTrue("the page before can still be drawn", reasons.held)
        assertTrue(reasons.leaving)
        reasons.pageDrawn(reasons.page)
        assertFalse(reasons.held)
        assertFalse(reasons.leaving)
    }

    @Test
    fun theWholeAppsSettingAndWhatTheNewPageBlocksStay() {
        val reasons = reasons("app:a1b2", "app", "room:100051", "apple")
        reasons.pageGone()
        // the same room, shown by the new page before it is drawn
        reasons.set("room:100051", true)
        reasons.pageDrawn(reasons.page)
        assertEquals(setOf("app:a1b2", "app"), reasons.ofTheApp())
        reasons.set("app:a1b2", false)
        reasons.set("app", false)
        assertTrue("the new page's room", reasons.held)
        reasons.set("room:100051", false)
        assertFalse("apple was the page's and went with it", reasons.held)
    }

    @Test
    fun aPageReplacedBeforeItsFrameCameEndsNoReasonOfItsOwn() {
        val reasons = reasons("room:1")
        reasons.pageGone()
        val second = reasons.page
        reasons.set("room:2", true)
        reasons.pageGone()
        reasons.pageDrawn(second)
        assertTrue("the second page, with room 2, can still be drawn", reasons.held)
        reasons.pageDrawn(reasons.page)
        assertFalse(reasons.held)
    }
}
