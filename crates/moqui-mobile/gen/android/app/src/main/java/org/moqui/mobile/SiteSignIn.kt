// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.content.Intent
import android.util.Log
import android.webkit.CookieManager

/**
 * The sign-in to a known web site (src/signin.rs, `moquiDesktop.siteSignIn`): the site's own sign-in page in a WebView
 * of this screen's own, apart from the app's pages. Once the site sets its session cookie, the screen closes and the
 * page that asked gets the cookie ([Native.siteSignInDone]); when the user closes it, the page gets none.
 */
object SiteSignIn {
    private const val TAG = "SiteSignIn"

    /** A site: where its sign-in starts, the https pages its session cookie is for, and that cookie's name. */
    data class Site(val title: String, val start: String, val cookieUrl: String, val cookie: String, val hosts: List<String>)

    val SITES: Map<String, Site> = mapOf(
        "spotify" to Site(
            title = "Spotify",
            start = "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F",
            cookieUrl = "https://open.spotify.com",
            cookie = "sp_dc",
            hosts = listOf("spotify.com", "spotifycdn.com", "scdn.co", "google.com", "gstatic.com", "recaptcha.net",
                "facebook.com", "apple.com", "appleid.apple.com"),
        ),
    )

    @JvmStatic
    fun start(context: Context, site: String) {
        if (SITES[site] == null) {
            Native.siteSignInDoneSafe(site, "")
            return
        }
        val intent = Intent(context, SiteSignInActivity::class.java)
            .putExtra(SiteSignInActivity.SITE, site)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            context.startActivity(intent)
        } catch (err: Throwable) {
            Log.w(TAG, "The $site sign-in did not open", err)
            Native.siteSignInDoneSafe(site, "")
        }
    }

    /** The session cookie's value, if the site has set it. */
    fun cookieOf(site: Site): String? = CookieManager.getInstance().getCookie(site.cookieUrl)
        ?.split(";")?.map { it.trim() }
        ?.firstOrNull { it.startsWith(site.cookie + "=") }
        ?.substringAfter("=")?.takeIf { it.isNotEmpty() }

    /** Forget the site's session cookie here, so each sign-in is a new one (the app keeps none of the site's). */
    fun forget(site: Site) {
        val manager = CookieManager.getInstance()
        for (domain in listOf("", "; Domain=." + site.hosts.first())) {
            manager.setCookie(site.cookieUrl, site.cookie + "=; Max-Age=0; Path=/" + domain)
        }
        manager.flush()
    }
}
