// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.text.InputType
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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
        val signIn = AutofillRules.pick(listOf(listOf(
            field(AutofillRules.USERNAME, "ann@example.com"),
            field(AutofillRules.PASSWORD, "old secret"),
        )))!!
        assertEquals("ann@example.com", signIn.username)
        assertArrayEquals("old secret".toCharArray(), signIn.password)

        // a change of password: the new one is saved; a sign-in over two screens: the first screen's username
        val change = AutofillRules.pick(listOf(
            listOf(field(AutofillRules.USERNAME, " ann ")),
            listOf(
                field(AutofillRules.PASSWORD, "old"),
                field(AutofillRules.NEW_PASSWORD, "new one"),
                field(AutofillRules.NEW_PASSWORD, ""),
            ),
        ))!!
        assertEquals("ann", change.username)
        assertArrayEquals("new one".toCharArray(), change.password)

        // a sign-in typed in a web page says so, its site named or not
        assertFalse(signIn.web)
        val page = AutofillRules.pick(listOf(listOf(
            AutofillRules.Field<CharSequence?>(AutofillRules.PASSWORD, null, true, "x", web = true))))!!
        assertTrue(page.web)

        val noUser = AutofillRules.pick(listOf(listOf(field(AutofillRules.PASSWORD, "x"))))!!
        assertEquals("", noUser.username)
        assertNull("no password, nothing to save",
            AutofillRules.pick(listOf(listOf(field(AutofillRules.USERNAME, "ann"), field(AutofillRules.PASSWORD, null)))))
        assertNull(AutofillRules.pick(listOf(listOf(field(AutofillRules.PASSWORD, "x".repeat(AutofillRules.PASSWORD_MAX + 1))))))
    }

    @Test
    fun theFieldsFilledAreThoseOfThePageInFocus() {
        val page = AutofillRules.site("Shop.Example", "https")
        val frame = AutofillRules.site("ads.example.net", "https")
        val fields = listOf(
            field(AutofillRules.USERNAME, "shop user", page),
            field(AutofillRules.USERNAME, "frame user", frame),
            field(AutofillRules.PASSWORD, "shop password", page, focused = true),
        )
        assertEquals(listOf("shop user", "shop password"), AutofillRules.inFocus(fields).map { it.value })
        assertEquals("shop.example", AutofillRules.inFocus(fields).first().site?.domain)
        // an app's own screen names no site; with nothing in focus it is the first field's page
        val own = listOf(field(AutofillRules.USERNAME, "a"), field(AutofillRules.PASSWORD, "b"))
        assertEquals(listOf("a", "b"), AutofillRules.inFocus(own).map { it.value })
        assertNull(AutofillRules.site(" ", null))
    }

    @Test
    fun aSignInOverTwoScreensIsSavedForThePasswordsSite() {
        val saved = AutofillRules.pick(listOf(
            listOf(field(AutofillRules.USERNAME, "ann", AutofillRules.site("www.shop.example", "https"))),
            listOf(field(AutofillRules.PASSWORD, "secret", AutofillRules.site("login.shop.example", "https"))),
        ))!!
        assertEquals("ann", saved.username)
        assertEquals("login.shop.example", saved.site?.domain)
    }

    private fun field(kind: String, value: String?, site: AutofillRules.Site? = null, focused: Boolean = false) =
        AutofillRules.Field<CharSequence?>(kind, site, focused, value)

    @Test
    fun aPasswordGoesToRustAsItsUtf8Bytes() {
        assertArrayEquals("pä🔑ss".toByteArray(Charsets.UTF_8), AutofillRules.utf8("pä🔑ss".toCharArray()))
        assertArrayEquals(ByteArray(0), AutofillRules.utf8(CharArray(0)))
        assertNull("an unpaired surrogate does not encode", AutofillRules.utf8(charArrayOf('a', '\uD83D', 'b')))
    }
}
