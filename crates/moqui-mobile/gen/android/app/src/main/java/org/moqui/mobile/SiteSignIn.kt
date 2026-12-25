// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.content.Intent
import android.util.Log
import android.webkit.CookieManager
import android.webkit.WebStorage
import android.webkit.WebView
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

/**
 * The sign-in to a known web site (src/signin.rs, `moquiDesktop.siteSignIn`): first the app's own words, which server
 * asks and what it gets, then the site's own sign-in page in a WebView of this screen's own, with cookies and storage
 * of its own ([PROFILE]) where Android's WebView can. Once the site sets its session cookie, the screen closes and the
 * page that asked gets the cookie ([Native.siteSignInDone]); when the user closes it, the page gets none. Nothing of the
 * site's stays here ([forget]).
 */
object SiteSignIn {
    private const val TAG = "SiteSignIn"

    /** The WebView profile the sign-ins are in, apart from the app's pages'. */
    private const val PROFILE = "site-sign-in"

    /**
     * A site: where its sign-in starts, the https pages its session cookie is for, that cookie's name, the hosts whose
     * pages open here, and those ([cookieHosts]) whose cookies a sign-in leaves, in a WebView with no profiles.
     */
    data class Site(
        val title: String, val start: String, val cookieUrl: String, val cookie: String, val hosts: List<String>,
        val cookieHosts: List<String>,
    )

    /** The site asked for in this process and not answered yet; null in a process Android started again. */
    @Volatile var asked: String? = null

    val SITES: Map<String, Site> = mapOf(
        "spotify" to Site(
            title = "Spotify",
            start = "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F",
            cookieUrl = "https://open.spotify.com",
            cookie = "sp_dc",
            hosts = listOf("spotify.com", "spotifycdn.com", "scdn.co", "google.com", "gstatic.com", "recaptcha.net",
                "facebook.com", "apple.com", "appleid.apple.com"),
            cookieHosts = listOf("open.spotify.com", "accounts.spotify.com", "challenge.spotify.com", "www.spotify.com",
                "accounts.google.com", "www.google.com", "www.recaptcha.net", "www.facebook.com", "m.facebook.com",
                "appleid.apple.com", "idmsa.apple.com"),
        ),
    )

    /** Open the sign-in to `site`, whose session goes to `server` (the host of the account's server, as Rust knows it). */
    @JvmStatic
    fun start(context: Context, site: String, server: String) {
        if (SITES[site] == null) {
            Native.siteSignInDoneSafe(site, "")
            return
        }
        val intent = Intent(context, SiteSignInActivity::class.java)
            .putExtra(SiteSignInActivity.SITE, site)
            .putExtra(SiteSignInActivity.SERVER, server)
        asked = site
        try {
            CallManager.openOver(context, intent)
        } catch (err: Throwable) {
            Log.w(TAG, "The $site sign-in did not open", err)
            Native.siteSignInDoneSafe(site, "")
        }
    }

    private fun profiles(): Boolean = WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)

    /** A new `view` of the sign-in's own profile, before anything else is done with it. */
    fun apart(view: WebView) {
        if (profiles()) {
            ProfileStore.getInstance().getOrCreateProfile(PROFILE)
            WebViewCompat.setProfile(view, PROFILE)
        }
    }

    /** The cookies of the sign-in's pages: its profile's, or the app's one store. On the main thread. */
    fun cookies(): CookieManager =
        if (profiles()) ProfileStore.getInstance().getOrCreateProfile(PROFILE).cookieManager else CookieManager.getInstance()

    /** The session cookie's value, if the site has set it. */
    fun cookieOf(site: Site): String? = SiteSignInRules.cookieOf(cookies().getCookie(site.cookieUrl), site.cookie)

    /**
     * Forget all the site and its sign-in providers set here, before a sign-in, so each is a new one, and after it, so
     * no session of the user's stays; then [done]. In the app's one store, which its pages use too, the cookies of the
     * site's hosts alone: with profiles as well, as a sign-in before this phone's WebView had them left its there. On
     * the main thread.
     */
    fun forget(site: Site, done: () -> Unit = {}) {
        val shared = CookieManager.getInstance()
        for (host in site.cookieHosts) {
            val url = "https://$host/"
            for (end in SiteSignInRules.expiries(host, shared.getCookie(url))) shared.setCookie(url, end)
        }
        shared.flush()
        if (profiles()) {
            val manager = cookies()
            val storage: WebStorage = ProfileStore.getInstance().getOrCreateProfile(PROFILE).webStorage
            storage.deleteAllData()
            manager.removeAllCookies {
                manager.flush()
                done()
            }
            return
        }
        done()
    }

    @Volatile private var started = false

    /** Once as the app starts, on the main thread: what a sign-in left whose process ended before it could forget it. */
    fun appStarted() {
        if (started) return
        started = true
        if (asked != null) return
        try {
            for (site in SITES.values) forget(site)
        } catch (err: Throwable) {
            Log.w(TAG, "The cookies of an earlier sign-in were not looked for", err)
        }
    }
}
