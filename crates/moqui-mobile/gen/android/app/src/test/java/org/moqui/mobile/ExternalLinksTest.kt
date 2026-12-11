// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Test

class ExternalLinksTest {
    @Test
    fun composeShareBodyJoinsWithoutDuplicatingUrl() {
        assertEquals(
            "Title\nhttps://example.com/item/1",
            ExternalLinks.composeShareBody("Title", "https://example.com/item/1")
        )
        assertEquals(
            "See https://example.com/item/1",
            ExternalLinks.composeShareBody("See https://example.com/item/1", "https://example.com/item/1")
        )
        assertEquals("https://example.com/item/1", ExternalLinks.composeShareBody(null, "https://example.com/item/1"))
        assertEquals("Only text", ExternalLinks.composeShareBody("Only text", ""))
        assertEquals("", ExternalLinks.composeShareBody("  ", null))
    }
}
