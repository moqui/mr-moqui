// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SiteSignInRulesTest {
    @Test
    fun theSessionCookieIsFoundByItsWholeName() {
        assertEquals("abc=1", SiteSignInRules.cookieOf("other=2; sp_dc=abc=1; x_sp_dc=3", "sp_dc"))
        assertNull(SiteSignInRules.cookieOf("x_sp_dc=3; sp_dc=", "sp_dc"))
        assertNull(SiteSignInRules.cookieOf(null, "sp_dc"))
    }

    @Test
    fun everyCookieOfAHostEndsWhicheverDomainSetIt() {
        assertEquals(
            listOf(
                "a=; Max-Age=0; Path=/; Secure",
                "a=; Max-Age=0; Path=/; Secure; Domain=accounts.example.com",
                "a=; Max-Age=0; Path=/; Secure; Domain=example.com",
                "b=; Max-Age=0; Path=/; Secure",
                "b=; Max-Age=0; Path=/; Secure; Domain=accounts.example.com",
                "b=; Max-Age=0; Path=/; Secure; Domain=example.com",
            ),
            SiteSignInRules.expiries("accounts.example.com", "a=1; b=2=3; a=4")
        )
        assertEquals(emptyList<String>(), SiteSignInRules.expiries("example.com", null))
    }
}
