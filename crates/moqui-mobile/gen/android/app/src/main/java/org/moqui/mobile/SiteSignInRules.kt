// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

/** The parts of a site's sign-in ([SiteSignIn]) that need no Android, so the JVM tests check them. */
object SiteSignInRules {
    /** The value of the cookie `name` in a `Cookie` header, or null for none or an empty one. */
    fun cookieOf(header: String?, name: String): String? = header
        ?.split(";")?.map { it.trim() }
        ?.firstOrNull { it.startsWith("$name=") }
        ?.substringAfter("=")?.takeIf { it.isNotEmpty() }

    /**
     * What sets the cookies of `header` (those `host` was sent) to end at once: each by its name, for the host alone and
     * for each domain above it that may have set it (`accounts.example.com`, `example.com`), as the header names neither.
     */
    fun expiries(host: String, header: String?): List<String> {
        val names = header.orEmpty().split(";").map { it.substringBefore("=").trim() }.filter { it.isNotEmpty() }.distinct()
        val labels = host.split(".")
        val domains = (0..labels.size - 2).map { labels.drop(it).joinToString(".") }
        return names.flatMap { name ->
            val end = "$name=; Max-Age=0; Path=/; Secure"
            listOf(end) + domains.map { "$end; Domain=$it" }
        }
    }
}
