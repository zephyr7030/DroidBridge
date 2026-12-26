package com.droidbridge.ui.product

import android.app.Application
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.diagnostics.DiagnosticsExporter
import com.droidbridge.ui.product.about.LicenseEntry
import com.droidbridge.ui.product.about.ProductInfo
import com.droidbridge.ui.product.activity.ActivityFeedReader
import com.droidbridge.ui.product.automation.AutomationRepository
import com.droidbridge.ui.product.automation.PlanRunAs
import com.droidbridge.ui.product.tasks.TaskRepository
import java.io.File

/** What the pages of both editions are built from. */
abstract class ProductGraph(application: Application) {
    abstract val connection: RuntimeConnection
    abstract val diagnosticsExporter: DiagnosticsExporter
    abstract val repositoryUrl: String?

    /** The identities this edition runs commands as; the first is what a new command step uses. */
    open val runAs: List<PlanRunAs> = PlanRunAs.entries

    /** The downloaded-updates cache of an edition with an Updates page. */
    open val updateCache: File? = null

    val automations = AutomationRepository(submit = { envelope -> connection.submit(envelope) })
    val tasks = TaskRepository(submit = { envelope -> connection.submit(envelope) })
    val feed by lazy { ActivityFeedReader(connection, tasks) }

    val versionName: String =
        application.packageManager.getPackageInfo(application.packageName, 0).versionName.orEmpty()

    /** Packaged release provenance for S-UI-017 Licenses, excluding build-only tools. */
    val licenses: List<LicenseEntry> by lazy {
        application.assets.open(ProductInfo.INVENTORY_ASSET).bufferedReader().use { reader ->
            ProductInfo.licenses(reader.readText())
        }
    }

    /** The exact packaged third-party notices text for the About dialog. */
    val thirdPartyNotices: String by lazy {
        application.assets.open(ProductInfo.NOTICES_ASSET).bufferedReader().use { it.readText() }
    }
}
