// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SimShareRulesTest {
    private val own = "org.moqui.phone"

    @Test
    fun anotherAppsContentAddressIsRead() {
        assertFalse(SimShareRules.refused("content", "com.google.android.apps.photos.contentprovider", own, "com.google.android.apps.photos"))
        assertFalse(SimShareRules.refused("content", "media", own, "com.android.providers.media.module"))
        assertTrue(SimShareRules.takes("image/jpeg") && SimShareRules.takes("video/mp4") && !SimShareRules.takes("text/plain"))
    }

    @Test
    fun theAppsOwnProvidersAndAUserIdAreRefused() {
        // a user id past a prefix check names the app's own FileProvider
        assertTrue(SimShareRules.refused("content", "0@org.moqui.phone.fileprovider", own, null))
        assertTrue(SimShareRules.refused("content", "org.moqui.phone.simsms", own, own))
        // the app's own by the package Android resolves, whatever its name
        assertTrue(SimShareRules.refused("content", "some.other.name", own, own))
        assertTrue(SimShareRules.refused("content", "org.moqui.phone", own, null))
        assertTrue(SimShareRules.refused("file", "", own, null))
        assertTrue(SimShareRules.refused("content", null, own, null))
    }

    @Test
    fun theProvidersTheAppReadsByItsOwnPermissionsAreRefused() {
        for (authority in listOf("mms", "sms", "mms-sms", "com.android.contacts", "contacts", "call_log", "MMS")) {
            assertTrue(authority, SimShareRules.refused("content", authority, own, "com.android.providers.telephony"))
        }
    }
}
