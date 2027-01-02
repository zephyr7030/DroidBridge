package com.droidbridge.ui.navigation

import android.content.Context
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.navigation3.runtime.EntryProviderScope
import androidx.navigation3.runtime.NavKey
import com.droidbridge.ui.activity.ActivityDetailRoute
import com.droidbridge.ui.activity.ActivityDetailViewModel
import com.droidbridge.ui.activity.ActivityRoute
import com.droidbridge.ui.activity.ActivityViewModel
import com.droidbridge.ui.automation.AutomationDetailRoute
import com.droidbridge.ui.automation.AutomationDetailViewModel
import com.droidbridge.ui.automation.AutomationEditorRoute
import com.droidbridge.ui.automation.AutomationEditorViewModel
import com.droidbridge.ui.client.AvailabilityState
import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.RuntimeReadiness
import com.droidbridge.ui.diagnostics.DiagnosticsRoute
import com.droidbridge.ui.diagnostics.DiagnosticsViewModel
import com.droidbridge.ui.maintenance.MaintenanceRecoveryRoute
import com.droidbridge.ui.maintenance.MaintenanceViewModel
import com.droidbridge.ui.mcp.AgentConnectionRoute
import com.droidbridge.ui.mcp.McpRoute
import com.droidbridge.ui.mcp.McpViewModel
import com.droidbridge.ui.mcp.RemoteAccessRoute
import com.droidbridge.ui.mcp.RemoteAccessViewModel
import com.droidbridge.ui.mcp.TunnelRoute
import com.droidbridge.ui.mcp.TunnelViewModel
import com.droidbridge.ui.product.ProductGraph
import com.droidbridge.ui.settings.AboutRoute
import com.droidbridge.ui.settings.DataRoute
import com.droidbridge.ui.settings.DataViewModel
import com.droidbridge.ui.settings.LicensesRoute
import com.droidbridge.ui.settings.OperationPreferencesRoute
import com.droidbridge.ui.settings.StopControlsViewModel
import com.droidbridge.ui.tasks.TaskDetailRoute
import com.droidbridge.ui.tasks.TaskDetailViewModel
import kotlinx.serialization.Serializable

@Serializable data object Main : NavKey
@Serializable data object Capabilities : NavKey
/** [callId] is the recorded call that started the Task, which is kept for longer. */
@Serializable data class TaskDetail(val taskId: String, val callId: String? = null) : NavKey
@Serializable data class AutomationDetail(val automationId: String) : NavKey
@Serializable data class AutomationEditor(val automationId: String? = null) : NavKey
@Serializable data object AgentConnections : NavKey
@Serializable data object MCP : NavKey
@Serializable data object TunnelSetup : NavKey
@Serializable data object RemoteAccess : NavKey
@Serializable data object ActivityHistory : NavKey
@Serializable data class ActivityDetail(val id: String) : NavKey
@Serializable data object OperationPreferences : NavKey
@Serializable data object Diagnostics : NavKey
@Serializable data object Data : NavKey
@Serializable data object About : NavKey
@Serializable data object Licenses : NavKey
@Serializable data object MaintenanceRecovery : NavKey

/**
 * The pages both editions have in common.
 *
 * [shouldAskToNotify] is null in an edition that stays connected without showing a notification.
 * [finishSetup] ends the setup guide while it is open. [recovered] follows a successful recovery.
 */
fun EntryProviderScope<NavKey>.sharedPages(
    navigation: ProductNavigation,
    graph: ProductGraph,
    clientState: ClientState,
    shouldAskToNotify: ((Context) -> Boolean)?,
    finishSetup: (() -> Unit)?,
    recovered: () -> Unit,
) {
    val snapshot = (clientState as? ClientState.Available)?.snapshot
    val notificationsUnavailable = shouldAskToNotify != null &&
        snapshot?.grants?.get("android.notifications")?.state == AvailabilityState.Unavailable
    entry<TaskDetail> { key ->
        TaskDetailRoute(
            viewModel { TaskDetailViewModel(graph.tasks, key.taskId) },
            gone = { key.callId?.let { navigation.replace(ActivityDetail(it)) } ?: navigation.back() },
            back = navigation::back,
        )
    }
    entry<AutomationDetail> { key ->
        AutomationDetailRoute(
            viewModel = viewModel { AutomationDetailViewModel(graph.automations, key.automationId) },
            edit = { navigation.open(AutomationEditor(key.automationId)) },
            openTask = { taskId -> navigation.open(TaskDetail(taskId)) },
            runAs = graph.runAs,
            back = navigation::back,
        )
    }
    entry<AutomationEditor> { key ->
        AutomationEditorRoute(
            viewModel = viewModel { AutomationEditorViewModel(graph.automations, key.automationId, graph.runAs) },
            notificationsMissing =
                snapshot?.capabilities?.get("android.notification_access")?.state == AvailabilityState.Unavailable,
            back = navigation::back,
        )
    }
    entry<AgentConnections> {
        AgentConnectionRoute(
            viewModel = viewModel { McpViewModel(graph.connection) },
            openMcp = { navigation.open(MCP) },
            openTunnel = { navigation.open(TunnelSetup) },
            openRemote = { navigation.open(RemoteAccess) },
            back = navigation::back,
        )
    }
    entry<RemoteAccess> {
        val context = LocalContext.current
        RemoteAccessRoute(
            viewModel = viewModel { RemoteAccessViewModel(graph.connection) },
            notificationsUnavailable = notificationsUnavailable,
            shouldRequestNotifications = { shouldAskToNotify?.invoke(context) == true },
            finishSetup = finishSetup,
            back = navigation::back,
        )
    }
    entry<MCP> {
        val context = LocalContext.current
        McpRoute(
            viewModel = viewModel { McpViewModel(graph.connection) },
            notificationsUnavailable = notificationsUnavailable,
            shouldRequestNotifications = { shouldAskToNotify?.invoke(context) == true },
            finishSetup = finishSetup,
            back = navigation::back,
        )
    }
    entry<TunnelSetup> {
        val context = LocalContext.current
        TunnelRoute(
            viewModel = viewModel { TunnelViewModel(graph.connection) },
            runtimeReady = snapshot?.readiness == RuntimeReadiness.Ready,
            runtimeUnavailable = clientState is ClientState.Unavailable ||
                snapshot?.readiness == RuntimeReadiness.Unavailable,
            notificationsUnavailable = notificationsUnavailable,
            shouldRequestNotifications = { shouldAskToNotify?.invoke(context) == true },
            done = { navigation.restart() },
            finishSetup = finishSetup,
            back = navigation::back,
        )
    }
    entry<ActivityHistory> {
        ActivityRoute(
            viewModel { ActivityViewModel(graph.feed) },
            openRow = navigation::open,
            back = navigation::back,
        )
    }
    entry<ActivityDetail> { key ->
        ActivityDetailRoute(viewModel { ActivityDetailViewModel(graph.connection, key.id) }, back = navigation::back)
    }
    entry<OperationPreferences> {
        OperationPreferencesRoute(viewModel { StopControlsViewModel(graph.connection) }, back = navigation::back)
    }
    entry<Diagnostics> {
        DiagnosticsRoute(
            viewModel = viewModel { DiagnosticsViewModel(graph.diagnosticsExporter) },
            apkVersion = graph.versionName,
            back = navigation::back,
        )
    }
    entry<Data> {
        DataRoute(viewModel { DataViewModel(graph.connection, graph.updateCache) }, navigation::back)
    }
    entry<About> {
        AboutRoute(
            repositoryUrl = graph.repositoryUrl,
            openLicenses = { navigation.open(Licenses) },
            back = navigation::back,
        )
    }
    entry<Licenses> {
        LicensesRoute(graph.licenses, notices = { graph.thirdPartyNotices }, back = navigation::back)
    }
    entry<MaintenanceRecovery> {
        MaintenanceRecoveryRoute(
            viewModel = viewModel { MaintenanceViewModel(graph.connection, graph.diagnosticsExporter) },
            onRecovered = recovered,
        )
    }
}
