package com.droidbridge.secondscreen

import android.app.LocaleManager
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.LocaleList
import java.util.Locale
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject

/**
 * The names under the launcher icons, in the phone's language and in English: agents often use an
 * app's English name whatever language the phone is in.
 */
class LauncherLabels(private val context: Context, private val packageManager: PackageManager) {
    /** The process keeps the language it started with, so the phone's is asked for each time. */
    fun languages(): List<LocaleList> =
        listOf(context.getSystemService(LocaleManager::class.java).systemLocales, LocaleList(Locale.ENGLISH))

    fun icons(): List<ActivityInfo> = packageManager
        .queryIntentActivities(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0)
        .map { it.activityInfo }

    fun label(icon: ActivityInfo, language: LocaleList): String {
        val app = icon.applicationInfo
        val resource = icon.labelRes.takeIf { it != 0 }
            ?: app.labelRes.takeIf { it != 0 && icon.nonLocalizedLabel == null }
        val translated = resource?.let {
            val configuration = Configuration().apply { setLocales(language) }
            runCatching { packageManager.getResourcesForApplication(app, configuration).getString(it) }.getOrNull()
        }
        return translated ?: icon.loadLabel(packageManager).toString()
    }

    /** The names of every launchable package, the one the phone shows first, and its version. */
    fun facts(): JsonObject {
        val languages = languages()
        val names = sortedMapOf<String, LinkedHashSet<String>>()
        for (icon in icons()) {
            languages.mapTo(names.getOrPut(icon.packageName, ::linkedSetOf)) { label(icon, it).trim().take(MAX_NAME) }
        }
        return buildJsonObject {
            putJsonObject("names") {
                names.forEach { (packageName, labels) ->
                    putJsonArray(packageName) { labels.filter(String::isNotEmpty).forEach(::add) }
                }
            }
            putJsonObject("versions") {
                for (app in packageManager.getInstalledPackages(0)) {
                    if (app.packageName in names) app.versionName?.let { put(app.packageName, it) }
                }
            }
        }
    }

    private companion object {
        const val MAX_NAME = 100
    }
}
