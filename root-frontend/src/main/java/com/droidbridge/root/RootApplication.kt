package com.droidbridge.root

import android.app.Application
import com.droidbridge.secondscreen.MainScreenNotice
import com.droidbridge.secondscreen.MainScreenWindows
import com.droidbridge.ui.diagnostics.DiagnosticsExporter
import com.droidbridge.ui.product.ProductGraph
import com.droidbridge.ui.product.about.ProductInfo
import com.droidbridge.ui.product.automation.PlanRunAs
import com.droidbridge.ui.product.settings.AppSettings
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

class RootApplication : Application() {
    lateinit var graph: AppGraph
        private set

    override fun onCreate() {
        super.onCreate()
        graph = AppGraph(this)
        graph.connection.start(graph.mainScreenNotice, graph.mainScreenWindows)
    }
}

/** The one process-wide object set of the frontend; the daemon behind [connection] owns all state. */
class AppGraph(application: Application) : ProductGraph(application) {
    val settings = AppSettings(application)
    override val connection = DaemonConnection(
        packageName = application.packageName,
        socketName = "droidbridge.${application.packageName}.u0.v1",
    )
    val mainScreenWindows = MainScreenWindows(
        CoroutineScope(SupervisorJob() + Dispatchers.Default), announce = connection::announceMainScreenWindows,
    )
    val mainScreenNotice =
        MainScreenNotice(application, MainScreenStopReceiver::class.java, mainScreenWindows)

    override val repositoryUrl = ProductInfo.repositoryUrl(BuildConfig.GITHUB_OWNER, BuildConfig.GITHUB_REPO)

    /** The daemon runs commands only as root. */
    override val runAs = listOf(PlanRunAs.Root)

    override val diagnosticsExporter: DiagnosticsExporter by lazy {
        val packageInfo = application.packageManager.getPackageInfo(application.packageName, 0)
        DiagnosticsExporter(
            client = connection,
            readFaultFiles = { connection.faultFiles() },
            productVersions = buildJsonObject {
                put("frontend_version_name", packageInfo.versionName.orEmpty())
                put("frontend_version_code", packageInfo.longVersionCode)
            },
            releaseIdentifiers = buildJsonObject {
                put("application_id", application.packageName)
                put("build_type", BuildConfig.BUILD_TYPE)
            },
        )
    }
}
