// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SimNotifyRulesTest {
    @Test
    fun theNotificationIsPostedAgainBeforeItsCancelOnlyFromAndroid15() {
        assertFalse(SimNotifyRules.repostFirst(34))
        assertTrue(SimNotifyRules.repostFirst(35))
        assertTrue(SimNotifyRules.repostFirst(36))
    }

    @Test
    fun aNewerTextPostedDuringTheReplyIsNotCancelled() {
        val replied = SimNotifyRules.stamp(7, 1_796_341_695_280, "Reply to me")
        assertEquals(replied, SimNotifyRules.stamp(7, 1_796_341_695_280, "Reply to me"))
        val newer = SimNotifyRules.stamp(9, 1_796_341_696_000, "Are you there?")
        assertNotEquals(replied, newer)
        assertTrue(SimNotifyRules.cancelAfterReply(replied, replied))
        assertFalse(SimNotifyRules.cancelAfterReply(replied, newer))
        // gone already: nothing left to keep
        assertTrue(SimNotifyRules.cancelAfterReply(replied, null))
    }
}
