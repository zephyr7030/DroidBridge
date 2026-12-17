package com.droidbridge.standalone.ui.setup

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import com.droidbridge.standalone.client.BackgroundFacts
import java.io.File
import com.droidbridge.standalone.platform.ShizukuManagers

/**
 * Reads the device facts the setup guide needs and opens the settings pages it points to. Every
 * opener falls back to a page that exists on every device, so a button never does nothing.
 */
object DeviceSetup {
    fun backgroundFacts(context: Context, autostartConfirmed: Boolean, recentsLockConfirmed: Boolean) = BackgroundFacts(
        batteryUnrestricted = context.getSystemService(PowerManager::class.java)
            .isIgnoringBatteryOptimizations(context.packageName),
        backgroundRestricted = context.getSystemService(ActivityManager::class.java).isBackgroundRestricted,
        vendorAutostart = vendorAutostartComponents().isNotEmpty(),
        autostartConfirmed = autostartConfirmed,
        recentsLockConfirmed = recentsLockConfirmed,
        recentSystemKill = recentSystemKill(context),
    )

    /** Whether the user has turned on this App's notification access in system settings. */
    fun notificationListenerGranted(context: Context, listener: ComponentName): Boolean =
        context.getSystemService(NotificationManager::class.java).isNotificationListenerAccessGranted(listener)

    fun overlayGranted(context: Context): Boolean = Settings.canDrawOverlays(context)

    /** Since Android 11 this page ignores a package URI and always lists every app. */
    fun openOverlaySettings(context: Context) {
        open(context, Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION))
    }

    /** The Shizuku app is installed; whether it runs and authorizes this App is a Runtime fact. */
    fun shizukuInstalled(context: Context): Boolean = ShizukuManagers.anyInstalled(context)

    /** Installed from a file or browser rather than a store, so Android restricts its accessibility switch. */
    fun restrictedSettingsApply(context: Context): Boolean = Build.VERSION.SDK_INT >= 33 && runCatching {
        context.packageManager.getInstallSourceInfo(context.packageName).packageSource != PackageInstaller.PACKAGE_SOURCE_STORE
    }.getOrDefault(true)

    fun requestBatteryExemption(context: Context) {
        open(
            context,
            Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, packageUri(context)),
            Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS),
        )
    }

    fun openAppDetails(context: Context) {
        open(context, Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, packageUri(context)))
    }

    fun openVendorAutostart(context: Context) {
        val vendor = vendorAutostartComponents().map { Intent().setComponent(ComponentName.unflattenFromString(it)) }
        open(context, *vendor.toTypedArray(), Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, packageUri(context)))
    }

    /**
     * The accessibility list. The per-service details page needs the signature permission
     * OPEN_ACCESSIBILITY_DETAILS_SETTINGS, so an ordinary app is always refused it.
     */
    fun openAccessibility(context: Context) {
        open(context, Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
    }

    fun openNotificationAccess(context: Context, listener: ComponentName) {
        val component = listener.flattenToString()
        open(
            context,
            Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS)
                .putExtra(Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME, component),
            Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS),
        )
    }

    /** The project's release page, where the Magisk/KernelSU-compatible module ZIP is published. */
    private fun open(context: Context, vararg candidates: Intent) {
        for (intent in candidates) {
            val started = runCatching {
                context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
            if (started.isSuccess) return
            // A missing or non-exported vendor page moves on to the next candidate.
            if (started.exceptionOrNull() !is ActivityNotFoundException && started.exceptionOrNull() !is SecurityException) {
                throw requireNotNull(started.exceptionOrNull())
            }
        }
    }

    private fun packageUri(context: Context): Uri = Uri.parse("package:${context.packageName}")

    private fun recentSystemKill(context: Context): Boolean {
        val since = System.currentTimeMillis() - SYSTEM_KILL_WINDOW_MILLIS
        return runCatching {
            context.getSystemService(ActivityManager::class.java)
                .getHistoricalProcessExitReasons(context.packageName, 0, EXIT_HISTORY_LIMIT)
                .any { exit ->
                    exit.processName == "${context.packageName}:runtime" && exit.timestamp >= since && exit.reason in SYSTEM_KILL_REASONS
                }
        }.getOrDefault(false)
    }

    private fun vendorAutostartComponents(): List<String> {
        val brand = "${Build.MANUFACTURER} ${Build.BRAND}".lowercase()
        return VENDOR_AUTOSTART.entries.firstOrNull { (names, _) -> names.any(brand::contains) }?.value.orEmpty()
    }

    private const val SYSTEM_KILL_WINDOW_MILLIS = 24L * 60 * 60 * 1000
    private const val EXIT_HISTORY_LIMIT = 20
    private const val REASON_FREEZER = 14

    private val SYSTEM_KILL_REASONS = setOf(
        ApplicationExitInfo.REASON_SIGNALED,
        ApplicationExitInfo.REASON_LOW_MEMORY,
        ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE,
        ApplicationExitInfo.REASON_OTHER,
        REASON_FREEZER,
    )


    /** Known autostart managers, after the list the AutoStarter project maintains; order is preference. */
    private val VENDOR_AUTOSTART: Map<List<String>, List<String>> = mapOf(
        listOf("oppo", "oneplus", "realme") to listOf(
            "com.coloros.safecenter/com.coloros.safecenter.startupapp.StartupAppListActivity",
            "com.coloros.safecenter/com.coloros.safecenter.permission.startup.StartupAppListActivity",
            "com.oplus.safecenter/com.oplus.safecenter.startupapp.view.StartupAppListActivity",
            "com.oppo.safe/com.oppo.safe.permission.startup.StartupAppListActivity",
            "com.oneplus.security/com.oneplus.security.chainlaunch.view.ChainLaunchAppListActivity",
        ),
        listOf("xiaomi", "redmi", "poco") to listOf(
            "com.miui.securitycenter/com.miui.permcenter.autostart.AutoStartManagementActivity",
        ),
        listOf("huawei", "honor") to listOf(
            "com.huawei.systemmanager/com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
            "com.huawei.systemmanager/com.huawei.systemmanager.optimize.process.ProtectActivity",
        ),
        listOf("vivo", "iqoo") to listOf(
            "com.vivo.permissionmanager/com.vivo.permissionmanager.activity.BgStartUpManagerActivity",
            "com.iqoo.secure/com.iqoo.secure.ui.phoneoptimize.AddWhiteListActivity",
            "com.iqoo.secure/com.iqoo.secure.ui.phoneoptimize.BgStartUpManager",
        ),
        listOf("samsung") to listOf(
            "com.samsung.android.lool/com.samsung.android.sm.battery.ui.BatteryActivity",
            "com.samsung.android.lool/com.samsung.android.sm.ui.battery.BatteryActivity",
        ),
        listOf("asus") to listOf(
            "com.asus.mobilemanager/com.asus.mobilemanager.autostart.AutoStartActivity",
            "com.asus.mobilemanager/com.asus.mobilemanager.powersaver.PowerSaverSettings",
        ),
    )
}
