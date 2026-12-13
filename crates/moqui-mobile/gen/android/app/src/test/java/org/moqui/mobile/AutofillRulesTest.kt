// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.text.InputType
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class AutofillRulesTest {
    private val text = InputType.TYPE_CLASS_TEXT

    @Test
    fun aFieldsKindIsByItsHintsThenItsWebAttributesThenItsInputType() {
        assertEquals(AutofillRules.PASSWORD, AutofillRules.kind(listOf("password"), null, 0))
        assertEquals(AutofillRules.NEW_PASSWORD, AutofillRules.kind(listOf("newPassword"), null, 0))
        assertEquals(AutofillRules.USERNAME, AutofillRules.kind(listOf("emailAddress"), null, 0))
        assertNull("a one-time code is no password", AutofillRules.kind(listOf("smsOTPCode"), null, 0))
        assertEquals(AutofillRules.PASSWORD, AutofillRules.kind(emptyList(), mapOf("type" to "password"), 0))
        assertEquals(AutofillRules.NEW_PASSWORD,
            AutofillRules.kind(emptyList(), mapOf("type" to "password", "autocomplete" to "new-password"), 0))
        assertNull(AutofillRules.kind(emptyList(), mapOf("autocomplete" to "one-time-code", "type" to "text"), 0))
        assertEquals(AutofillRules.USERNAME, AutofillRules.kind(emptyList(), mapOf("autocomplete" to "username"), 0))
        assertEquals(AutofillRules.USERNAME, AutofillRules.kind(emptyList(), mapOf("type" to "email"), 0))
        assertEquals(AutofillRules.PASSWORD,
            AutofillRules.kind(emptyList(), null, text or InputType.TYPE_TEXT_VARIATION_PASSWORD))
        assertEquals(AutofillRules.PASSWORD,
            AutofillRules.kind(emptyList(), null, text or InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD))
        assertEquals(AutofillRules.USERNAME,
            AutofillRules.kind(emptyList(), null, text or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS))
        assertNull("a number's password variation is not a text's",
            AutofillRules.kind(emptyList(), null, InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD))
        assertNull(AutofillRules.kind(emptyList(), mapOf("type" to "search"), text))
    }

    @Test
    fun aSaveRequestsSignInIsItsLastUsernameAndItsNewPasswordOverTheCurrentOne() {
        val signIn = AutofillRules.pick(listOf(
            AutofillRules.USERNAME to "ann@example.com",
            AutofillRules.PASSWORD to "old secret",
        ))!!
        assertEquals("ann@example.com", signIn.username)
        assertArrayEquals("old secret".toCharArray(), signIn.password)

        // a change of password: the new one is saved; a sign-in over two screens: the first screen's username
        val change = AutofillRules.pick(listOf(
            AutofillRules.USERNAME to " ann ",
            AutofillRules.PASSWORD to "old",
            AutofillRules.NEW_PASSWORD to "new one",
            AutofillRules.NEW_PASSWORD to "",
        ))!!
        assertEquals("ann", change.username)
        assertArrayEquals("new one".toCharArray(), change.password)

        val noUser = AutofillRules.pick(listOf(AutofillRules.PASSWORD to "x"))!!
        assertEquals("", noUser.username)
        assertNull("no password, nothing to save", AutofillRules.pick(listOf(AutofillRules.USERNAME to "ann", AutofillRules.PASSWORD to null)))
        assertNull(AutofillRules.pick(listOf(AutofillRules.PASSWORD to "x".repeat(AutofillRules.PASSWORD_MAX + 1))))
    }

    @Test
    fun aPasswordGoesToRustAsItsUtf8Bytes() {
        assertArrayEquals("pä🔑ss".toByteArray(Charsets.UTF_8), AutofillRules.utf8("pä🔑ss".toCharArray()))
        assertArrayEquals(ByteArray(0), AutofillRules.utf8(CharArray(0)))
        assertNull("an unpaired surrogate does not encode", AutofillRules.utf8(charArrayOf('a', '\uD83D', 'b')))
    }
}
