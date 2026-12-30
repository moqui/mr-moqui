// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.graphics.Bitmap
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.io.ByteArrayOutputStream

/**
 * What plays, on a device (instrumented, run on request on the emulator, as docs/ui/Mobile-Client.md#tests says): a picture
 * of the account's server in the notification, and neither it nor a name on the lock screen of a person who hides them there.
 * It sets a PIN and takes it off again: for an emulator with none.
 */
@RunWith(AndroidJUnit4::class)
class MediaPlaybackTest {
    private lateinit var context: Context
    private val shell = InstrumentationRegistry.getInstrumentation().uiAutomation

    private fun run(command: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(shell.executeShellCommand(command)).use { it.readBytes().decodeToString() }

    private fun playing(): Notification? = context.getSystemService(NotificationManager::class.java)
        .activeNotifications.map { it.notification }.firstOrNull { it.category == Notification.CATEGORY_TRANSPORT }

    private fun Notification?.title() = this?.extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString()

    private fun until(what: String, holds: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + 10_000
        while (!holds()) {
            assertTrue("$what: ${playing()}", SystemClock.elapsedRealtime() < end)
            Thread.sleep(100)
        }
    }

    @Before
    fun setUp() {
        context = InstrumentationRegistry.getInstrumentation().targetContext
        run("settings put secure lock_screen_allow_private_notifications 0")
        run("locksettings set-pin 1234")
        // a foreground service starts from an app in front; not closed, as the app ends with its activity
        ActivityScenario.launch(MainActivity::class.java)
    }

    @After
    fun tearDown() {
        MediaPlayback.fromPage(context, "stop", "{}")
        run("locksettings clear --old 1234")
        run("settings put secure lock_screen_allow_private_notifications 1")
        run("input keyevent KEYCODE_WAKEUP")
        run("wm dismiss-keyguard")
    }

    @Test
    fun aPrivatePictureIsShownAndTheLockScreenNamesNothing() {
        MediaPlayback.fromPage(context, "start", """{"title":"At the lake","artist":"Ann","artworkUrl":"/a","playing":true}""")
        until("shown") { playing().title() == "At the lake" }
        val picture = ByteArrayOutputStream()
        Bitmap.createBitmap(8, 8, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.PNG, 100, picture)
        MediaPlayback.artwork("/other", picture.toByteArray())
        MediaPlayback.artwork("/a", picture.toByteArray())
        until("its picture") { playing()?.getLargeIcon() != null }
        val open = playing()!!
        assertEquals(Notification.VISIBILITY_PRIVATE, open.visibility)
        assertNotNull(open.publicVersion)
        assertEquals("Playing", open.publicVersion.title())
        assertNull(open.publicVersion.getLargeIcon())
        assertTrue(run("dumpsys media_session").contains("At the lake"))

        run("input keyevent KEYCODE_SLEEP")
        until("locked") { playing().title() == "Playing" }
        assertNull(playing()?.getLargeIcon())
        until("the session") { !run("dumpsys media_session").contains("At the lake") }

        run("input keyevent KEYCODE_WAKEUP")
        run("wm dismiss-keyguard")
        Thread.sleep(1_500)
        assertEquals("Playing", playing().title())
        run("input text 1234")
        run("input keyevent KEYCODE_ENTER")
        until("opened") { playing().title() == "At the lake" && playing()?.getLargeIcon() != null }
    }
}
