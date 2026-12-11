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

import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ResolveInfo
import android.net.Uri
import android.os.Build
import android.provider.Settings

/**
 * External link opening (loop-safe when the build declares MOQUI_ANDROID_LINK_HOSTS or MOQUI_ANDROID_LINK_SCHEMES),
 * native Android share sheet, and "Open by default" link settings.
 * Called from Rust via JNI (keep rule in proguard-rules.pro).
 */
object ExternalLinks {
  /** Build the body text for ACTION_SEND, joining non-empty text and url without duplicating url. */
  fun composeShareBody(text: String?, url: String?): String {
    val cleanText = text?.trim()?.takeIf { it.isNotEmpty() }
    val cleanUrl = url?.trim()?.takeIf { it.isNotEmpty() }
    return when {
      cleanText != null && cleanUrl != null -> {
        if (cleanText.contains(cleanUrl)) cleanText else "$cleanText\n$cleanUrl"
      }
      cleanText != null -> cleanText
      cleanUrl != null -> cleanUrl
      else -> ""
    }
  }

  /**
   * Open [url] in another app, never back in this one. When this app does not take the URL, Android picks as it always
   * does (the user's default browser, or its own chooser). When it does (a host of MOQUI_ANDROID_LINK_HOSTS or a scheme
   * of MOQUI_ANDROID_LINK_SCHEMES), the user's default handler opens it if that is another app, the only other handler
   * if there is one, and otherwise a chooser that leaves this app out.
   */
  @JvmStatic
  fun openExternal(context: Context, url: String) {
    val uri = Uri.parse(url)
    val base = Intent(Intent.ACTION_VIEW, uri).apply { addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) }
    val pm = context.packageManager
    val resolved: List<ResolveInfo> = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      pm.queryIntentActivities(base, PackageManager.ResolveInfoFlags.of(PackageManager.MATCH_DEFAULT_ONLY.toLong()))
    } else {
      @Suppress("DEPRECATION")
      pm.queryIntentActivities(base, PackageManager.MATCH_DEFAULT_ONLY)
    }
    val selfPackage = context.packageName
    if (resolved.none { it.activityInfo?.packageName == selfPackage }) {
      context.startActivity(base)
      return
    }
    val others = resolved.mapNotNull { it.activityInfo }.filter { it.packageName != selfPackage }
      .distinctBy { "${it.packageName}/${it.name}" }
    // the user's default: a handler of the list when one is set, the system's resolver (not in the list) when none is
    val preferred = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      pm.resolveActivity(base, PackageManager.ResolveInfoFlags.of(PackageManager.MATCH_DEFAULT_ONLY.toLong()))
    } else {
      @Suppress("DEPRECATION")
      pm.resolveActivity(base, PackageManager.MATCH_DEFAULT_ONLY)
    }?.activityInfo?.let { info -> others.firstOrNull { it.packageName == info.packageName && it.name == info.name } }
    val target = preferred ?: others.singleOrNull()
    if (target != null) {
      context.startActivity(Intent(base).apply { component = ComponentName(target.packageName, target.name) })
      return
    }
    val chooser = Intent.createChooser(Intent(Intent.ACTION_VIEW, uri), null).apply {
      putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, arrayOf(ComponentName(context, MainActivity::class.java)))
      addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    context.startActivity(chooser)
  }

  /** Open Android's native ACTION_SEND chooser for plain text / URL, excluding MainActivity. */
  @JvmStatic
  fun shareText(context: Context, title: String?, text: String?, url: String?) {
    val cleanTitle = title?.trim()?.takeIf { it.isNotEmpty() }
    val body = composeShareBody(text, url).ifEmpty { cleanTitle ?: return }
    val send = Intent(Intent.ACTION_SEND).apply {
      type = "text/plain"
      if (cleanTitle != null) putExtra(Intent.EXTRA_SUBJECT, cleanTitle)
      putExtra(Intent.EXTRA_TEXT, body)
    }
    val chooser = Intent.createChooser(send, cleanTitle).apply {
      putExtra(
        Intent.EXTRA_EXCLUDE_COMPONENTS,
        arrayOf(ComponentName(context, MainActivity::class.java))
      )
      addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    context.startActivity(chooser)
  }

  /** Open Android's "Open by default" settings for this app (API 31+), falling back to App Details. */
  @JvmStatic
  fun openLinkSettings(context: Context) {
    val pkgUri = Uri.parse("package:${context.packageName}")
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
      val openByDefault = Intent(Settings.ACTION_APP_OPEN_BY_DEFAULT_SETTINGS, pkgUri).apply {
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
      }
      try {
        context.startActivity(openByDefault)
        return
      } catch (_: ActivityNotFoundException) {
        // fall through to application details
      } catch (_: SecurityException) {
        // fall through to application details
      }
    }
    val details = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, pkgUri).apply {
      addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    context.startActivity(details)
  }
}
