// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SharedLinksTest {
    private val hosts = arrayOf("example.com", "www.example.com", "ex.am")

    @Test
    fun theFirstLinkToAHostOfTheBuildIsTaken() {
        assertEquals("https://www.example.com/watch?v=abc&t=42",
            SharedLinks.first("Look at this https://www.example.com/watch?v=abc&t=42", hosts))
        assertEquals("https://ex.am/abc?si=x",
            SharedLinks.first("https://other.org/a then https://ex.am/abc?si=x.", hosts))
        assertEquals("http://EXAMPLE.com/a", SharedLinks.first("(http://EXAMPLE.com/a)", hosts))
        // run on from a word and a colon, with or without custom schemes
        assertEquals("https://example.com/x", SharedLinks.first("Link:https://example.com/x", hosts))
        assertEquals("https://example.com/x", SharedLinks.first("Link:https://example.com/x", hosts, arrayOf("myapp")))
    }

    @Test
    fun noLinkToTheHostsIsNone() {
        assertNull(SharedLinks.first("just words", hosts))
        assertNull(SharedLinks.first("https://evil.example.com.attacker.org/a", hosts))
        assertNull(SharedLinks.first("https://sub.example.com/a", hosts))
        assertNull(SharedLinks.first("https://user@example.com/a", hosts))
        assertNull(SharedLinks.first("https://example.com:8443/a", hosts))
        assertNull(SharedLinks.first("ftp://example.com/a", hosts))
        assertNull(SharedLinks.first("https://example.com/a", arrayOf()))
    }

    @Test
    fun configuredCustomSchemesAreTaken() {
        val schemes = arrayOf("myapp")
        assertEquals("myapp:item:123", SharedLinks.first("Open myapp:item:123.", emptyArray(), schemes))
        assertEquals("myapp://item/123", SharedLinks.first("Check myapp://item/123!", emptyArray(), schemes))
        assertNull(SharedLinks.first("otherapp:item:123", emptyArray(), schemes))
        assertNull(SharedLinks.first("myapp:", emptyArray(), schemes))
    }
}
