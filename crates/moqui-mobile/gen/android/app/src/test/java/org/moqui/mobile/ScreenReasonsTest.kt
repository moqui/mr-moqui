// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Test

class ScreenReasonsTest {
    @Test
    fun whatThePageShowedGoesWithItAndTheWholeAppsSettingStays() {
        val held = mutableSetOf("app:a1b2", "app", "room:100051", "viewOnce", "apple")
        held.retainAll(ScreenReasons::ofTheApp)
        assertEquals(setOf("app:a1b2", "app"), held)
    }
}
