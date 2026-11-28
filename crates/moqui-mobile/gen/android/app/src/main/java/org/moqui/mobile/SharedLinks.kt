/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */
package org.moqui.mobile

/** The link in a text shared to the app (MainActivity.shared): plain Kotlin, so a JVM test runs it. */
object SharedLinks {
  private val LINK = Regex("""https?://[^\s<>"']+""", RegexOption.IGNORE_CASE)
  private const val LINK_MAX = 2048

  /** The first http or https link in [text] whose host is one of [hosts] (exactly), or null. */
  fun first(text: String, hosts: Array<String>): String? {
    for (match in LINK.findAll(text.take(16 * 1024))) {
      val link = match.value.trimEnd('.', ',', ')', ']', '!', '?', ';', ':')
      if (link.length > LINK_MAX) continue
      val host = hostOf(link) ?: continue
      if (hosts.any { it.equals(host, ignoreCase = true) }) return link
    }
    return null
  }

  /** The host of an http(s) [link], lower case; null with a user, a port that is not the scheme's or no host. */
  fun hostOf(link: String): String? {
    val rest = link.substringAfter("://", "")
    val authority = rest.substringBefore('/').substringBefore('?').substringBefore('#')
    if (authority.isEmpty() || '@' in authority) return null
    val host = authority.substringBefore(':').lowercase()
    val port = authority.substringAfter(':', "")
    if (port.isNotEmpty() && port != "443" && port != "80") return null
    return host.takeIf { it.isNotEmpty() }
  }
}
