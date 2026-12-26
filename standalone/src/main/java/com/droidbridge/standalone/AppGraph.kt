package com.droidbridge.standalone

import android.app.Application
import android.content.ComponentName
import com.droidbridge.standalone.client.DroidBridgeClient
import com.droidbridge.standalone.product.release.ReleaseConfig
import com.droidbridge.standalone.product.update.UpdateManager
import com.droidbridge.standalone.runtimehost.DroidBridgeNotificationListenerService
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.diagnostics.DiagnosticsExporter
import com.droidbridge.ui.product.ProductGraph
import com.droidbridge.ui.product.about.ProductInfo
import com.droidbridge.ui.product.diagnostics.DiagnosticsExport
import com.droidbridge.ui.product.settings.AppSettings
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

class AppGraph(application: Application) : ProductGraph(application) {
    val settings = AppSettings(application)
    val client = DroidBridgeClient(application)
    override val connection: RuntimeConnection get() = client
    override val repositoryUrl = ProductInfo.repositoryUrl(BuildConfig.GITHUB_OWNER, BuildConfig.GITHUB_REPO)

    /** The App-owned canonical base whose S-SEC-005 fault files the default process reads directly. */
    val canonicalBase = File(application.createDeviceProtectedStorageContext().filesDir, "droidbridge")

    /** The S-UPD-001 update cache root that `Delete downloaded updates` removes. */
    override val updateCache = File(application.cacheDir, "updates")

    /** Work that outlives the page that started it. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    /** The process-scoped S-UPD-001 update state machine; debug builds are unconfigured. */
    val updates = UpdateManager(
        config = ReleaseConfig.from(
            BuildConfig.GITHUB_OWNER,
            BuildConfig.GITHUB_REPO,
            BuildConfig.RELEASE_MANIFEST_URL,
            BuildConfig.APK_SIGNER_SHA256,
            BuildConfig.RELEASE_KEY_ID,
            BuildConfig.RELEASE_PUBLIC_KEY_BASE64,
            ReleaseConfig.installedAbi(application.applicationInfo.nativeLibraryDir),
        ),
        installedVersionCode = application.packageManager.getPackageInfo(application.packageName, 0).longVersionCode,
        cacheRoot = updateCache,
    )

    /** The default-process S-SEC-005 export path shared by Diagnostics and MaintenanceRecovery. */
    override val diagnosticsExporter: DiagnosticsExporter by lazy {
        val packageInfo = application.packageManager.getPackageInfo(application.packageName, 0)
        DiagnosticsExporter(
            client = client,
            readFaultFiles = { DiagnosticsExport.readFaultFiles(canonicalBase) },
            productVersions = buildJsonObject {
                put("apk_version_name", packageInfo.versionName.orEmpty())
                put("apk_version_code", packageInfo.longVersionCode)
            },
            releaseIdentifiers = buildJsonObject {
                put("application_id", application.packageName)
                put("build_type", BuildConfig.BUILD_TYPE)
            },
        )
    }

    /** The listener component whose notification-access page the setup guide opens. */
    val notificationListener: ComponentName =
        ComponentName(application, DroidBridgeNotificationListenerService::class.java)
}
