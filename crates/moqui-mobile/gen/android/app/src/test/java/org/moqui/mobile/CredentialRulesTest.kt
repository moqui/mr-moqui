// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class CredentialRulesTest {
    @Test
    fun eachEntryHasARequestCodeOfItsOwn() {
        val one = CredentialRules.requestCode(CredentialRules.MODE_GET, CredentialRules.KIND_PASSKEY, "v1", "i1", 0)
        assertEquals(one, CredentialRules.requestCode(CredentialRules.MODE_GET, CredentialRules.KIND_PASSKEY, "v1", "i1", 0))
        assertNotEquals(one, CredentialRules.requestCode(CredentialRules.MODE_GET, CredentialRules.KIND_PASSKEY, "v1", "i2", 0))
        assertNotEquals(one, CredentialRules.requestCode(CredentialRules.MODE_GET, CredentialRules.KIND_PASSWORD, "v1", "i1", 0))
        assertNotEquals(one, CredentialRules.requestCode(CredentialRules.MODE_GET, CredentialRules.KIND_PASSKEY, "v1", "i1", 1))
        assertNotEquals(
            "the parts are kept apart",
            CredentialRules.requestCode("a", "b", "v1", "i1", 0),
            CredentialRules.requestCode("a", "b", "v", "1i1", 0),
        )
    }

    @Test
    fun eachEntryHasAnIdentifierOfTheWholeOfIt() {
        val one = CredentialRules.identifier(CredentialRules.MODE_GET, CredentialRules.KIND_PASSKEY, "v1", "i1", 0)
        assertEquals("get/passkey/v1/i1/0", one)
        assertNotEquals(one, CredentialRules.identifier(CredentialRules.MODE_GET, CredentialRules.KIND_PASSKEY, "v1", "i2", 0))
        assertNotEquals(
            "a slash in an id does not run two parts together",
            CredentialRules.identifier("a", "b", "v/1", "i", 0),
            CredentialRules.identifier("a", "b", "v", "1/i", 0),
        )
    }

    @Test
    fun theUserIsVerifiedUnlessTheSiteDiscouragesIt() {
        assertEquals(true, CredentialRules.needsVerification("required"))
        assertEquals(true, CredentialRules.needsVerification("preferred"))
        assertEquals(true, CredentialRules.needsVerification(null))
        assertEquals(true, CredentialRules.needsVerification(""))
        assertEquals(false, CredentialRules.needsVerification("discouraged"))
    }

    @Test
    fun aRefusalIsOneOfFourWebAuthnErrors() {
        assertEquals(CredentialRules.SECURITY, CredentialRules.domError("SecurityError"))
        assertEquals(CredentialRules.INVALID_STATE, CredentialRules.domError("InvalidStateError"))
        assertEquals(CredentialRules.NOT_SUPPORTED, CredentialRules.domError("NotSupportedError"))
        assertEquals(CredentialRules.NOT_ALLOWED, CredentialRules.domError("AbortError"))
        assertEquals(CredentialRules.NOT_ALLOWED, CredentialRules.domError(null))
    }

    @Test
    fun anEntryIsTitledByItsUserElseItsName() {
        assertEquals("ann@bank.example", CredentialRules.entryTitle("Bank", "ann@bank.example"))
        assertEquals("Bank", CredentialRules.entryTitle("Bank", ""))
        assertEquals("Bank", CredentialRules.entryTitle("Bank", "null"))
        assertEquals("Bank", CredentialRules.entryTitle("Bank", null))
    }

    @Test
    fun aHashIsLowerCaseHex() {
        assertEquals("00ff7f80", CredentialRules.hex(byteArrayOf(0, -1, 127, -128)))
    }
}
