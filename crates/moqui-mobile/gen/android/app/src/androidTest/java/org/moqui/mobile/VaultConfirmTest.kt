// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import androidx.test.core.app.ActivityScenario
import androidx.test.espresso.Espresso.onView
import androidx.test.espresso.action.ViewActions.click
import androidx.test.espresso.assertion.ViewAssertions.doesNotExist
import androidx.test.espresso.assertion.ViewAssertions.matches
import androidx.test.espresso.matcher.RootMatchers.isDialog
import androidx.test.espresso.matcher.ViewMatchers.isDisplayed
import androidx.test.espresso.matcher.ViewMatchers.isEnabled
import androidx.test.espresso.matcher.ViewMatchers.withText
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import org.hamcrest.Matchers.not
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The app's own question before the vault's device memory keeps or opens the key (`VaultConfirm.kt`,
 * plans/archive/Vault-Instances.md V5; instrumented, run on request on the emulator, as docs/ui/Mobile-Client.md#tests
 * says): its words are the app's strings with the time and the account line the host gives (`"user" on host`), its
 * Remember is not enabled at first, Open is yes, Not now and no answer are a no, and an action it does not know asks
 * nothing.
 *
 * One test over the app's activity: the runner finishes the activities after each test, and a finished activity ends
 * the app's process (`ActivityEnd`, src/lib.rs), the run with it. So run it alone (`-e class
 * org.moqui.mobile.VaultConfirmTest`), or last: the process ends after it, which `am instrument` may report as a crash.
 */
@RunWith(AndroidJUnit4::class)
class VaultConfirmTest {
    private val context: Context = InstrumentationRegistry.getInstrumentation().targetContext
    private val answers = LinkedBlockingQueue<Boolean>()
    private val account = "\"vault.droid\" on moqui.example"

    /** The question asked off the main thread, as Rust asks it; its answer goes to [answers]. */
    private fun ask(action: String, minutes: Int, account: String, waitS: Long) {
        Thread { answers.add(VaultConfirm.confirm(context, action, minutes, account, waitS)) }.start()
    }

    private fun answer(seconds: Long): Boolean? = answers.poll(seconds, TimeUnit.SECONDS)

    private fun hours(count: Int) = context.resources.getQuantityString(R.plurals.vault_hours, count, count)

    private fun minutes(count: Int) = context.resources.getQuantityString(R.plurals.vault_minutes, count, count)

    @Test
    fun theDialogSaysTheAppsWordsAndOnlyItsYesIsYes() {
        // no "The app was stopped" notice over the activity (MainActivity.tellForceStopOnce): an earlier run force-stopped it
        context.getSharedPreferences("moqui-push", Context.MODE_PRIVATE).edit().putLong("forceStopTold", Long.MAX_VALUE).commit()
        val scenario = ActivityScenario.launch(MainActivity::class.java)
        val until = System.currentTimeMillis() + 15_000
        while ((CallManager.appActivity() == null || !LocationShare.foreground) && System.currentTimeMillis() < until) Thread.sleep(50)

        // an action it does not know: no, and nothing asked
        assertFalse(VaultConfirm.confirm(context, "forget", 0, account, 5))
        onView(withText(R.string.vault_remember_title)).check(doesNotExist())

        // remember: the time and the account in the app's words; Remember not enabled at first; no answer is a no
        ask("remember", 60, account, 4)
        onView(withText(R.string.vault_remember_title)).inRoot(isDialog()).check(matches(isDisplayed()))
        val remember = context.getString(R.string.vault_remember_text, hours(1), context.getString(R.string.vault_asked_by, account))
        onView(withText(remember)).inRoot(isDialog()).check(matches(isDisplayed()))
        onView(withText(R.string.vault_remember)).inRoot(isDialog()).check(matches(not(isEnabled())))
        assertEquals("no answer is a no", false, answer(10))
        onView(withText(R.string.vault_remember_title)).check(doesNotExist())

        // restore: who asked; Open, once enabled, is yes
        ask("restore", 0, account, 30)
        val restore = context.getString(R.string.vault_restore_text, context.getString(R.string.vault_asked_by, account))
        onView(withText(restore)).inRoot(isDialog()).check(matches(isDisplayed()))
        Thread.sleep(1_500)
        onView(withText(R.string.vault_restore)).inRoot(isDialog()).check(matches(isEnabled())).perform(click())
        assertEquals("Open is yes", true, answer(10))

        // hours and minutes, no account line: Not now is a no
        ask("remember", 90, "", 30)
        val time = context.getString(R.string.vault_hours_minutes, hours(1), minutes(30))
        val unnamed = context.getString(R.string.vault_remember_text, time, context.getString(R.string.vault_asked))
        onView(withText(unnamed)).inRoot(isDialog()).check(matches(isDisplayed()))
        onView(withText(R.string.ask_not_now)).inRoot(isDialog()).perform(click())
        assertEquals("Not now is a no", false, answer(10))

        // the activity made again under the question (a renderer gone): a no at once, and the wait's end finds no dialog
        ask("restore", 0, account, 8)
        onView(withText(restore)).inRoot(isDialog()).check(matches(isDisplayed()))
        scenario.recreate()
        assertEquals("the question goes with its activity", false, answer(4))
        onView(withText(R.string.vault_restore_title)).check(doesNotExist())
        Thread.sleep(8_000)
    }
}
