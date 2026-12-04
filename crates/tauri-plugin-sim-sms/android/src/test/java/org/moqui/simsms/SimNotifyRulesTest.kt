// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SimNotifyRulesTest {
    @Test
    fun aTextsOneTimeCodeIsCopiedOnlyWithAWordOfACode() {
        assertEquals("482913", SimNotifyRules.codeOf("Your verification code is 482913. Do not share it."))
        assertEquals("5521", SimNotifyRules.codeOf("PIN: 5521"))
        assertTrue(SimNotifyRules.oneTimeCode("G-ABC123 is your sign-in code"))
        // letters are not a code to copy; digits with no word of a code are not one
        assertNull(SimNotifyRules.codeOf("G-ABCDEF is your sign-in code"))
        assertNull(SimNotifyRules.codeOf("Meet at 1930 by the gate"))
        assertFalse(SimNotifyRules.oneTimeCode("Meet at 1930 by the gate"))
        // a longer number is no code
        assertNull(SimNotifyRules.codeOf("Your code: call 18015550142"))
    }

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
