package com.droidbridge.root

import android.content.Intent
import android.provider.Settings as SystemSettings
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import com.droidbridge.ui.R
import com.droidbridge.ui.automation.AutomationListViewModel
import com.droidbridge.ui.automation.AutomationsRoute
import com.droidbridge.ui.client.CapabilityAction
import com.droidbridge.ui.client.CapabilityRow
import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.checkingCapabilityStates
import com.droidbridge.ui.client.pending
import com.droidbridge.ui.common.CapabilityListItem
import com.droidbridge.ui.common.inGroup
import com.droidbridge.ui.common.setupSummary
import com.droidbridge.ui.home.HomeDestination
import com.droidbridge.ui.home.HomeRoute
import com.droidbridge.ui.home.HomeViewModel
import com.droidbridge.ui.home.KeepHomeCurrent
import com.droidbridge.ui.home.agentSummary
import com.droidbridge.ui.navigation.About
import com.droidbridge.ui.navigation.ActivityHistory
import com.droidbridge.ui.navigation.AgentConnections
import com.droidbridge.ui.navigation.AutomationDetail
import com.droidbridge.ui.navigation.AutomationEditor
import com.droidbridge.ui.navigation.Capabilities
import com.droidbridge.ui.navigation.Data
import com.droidbridge.ui.navigation.Diagnostics
import com.droidbridge.ui.navigation.MCP
import com.droidbridge.ui.navigation.Main
import com.droidbridge.ui.navigation.PrimaryShell
import com.droidbridge.ui.navigation.PrimaryTab
import com.droidbridge.ui.navigation.ProductNavigation
import com.droidbridge.ui.navigation.ProductPages
import com.droidbridge.ui.navigation.TaskDetail
import com.droidbridge.ui.navigation.rememberProductNavigation
import com.droidbridge.ui.navigation.sharedPages
import com.droidbridge.ui.product.settings.ThemePreference
import com.droidbridge.ui.settings.BackButton
import com.droidbridge.ui.settings.SettingsDestination
import com.droidbridge.ui.settings.SettingsRoute
import com.droidbridge.ui.settings.SettingsStatus
import com.droidbridge.ui.settings.StopControlsViewModel
import com.droidbridge.ui.theme.DroidBridgeTheme

@Composable
fun RootUi(viewModel: RootViewModel, graph: AppGraph) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val theme = state.theme
    val darkTheme = when (theme) {
        ThemePreference.Light -> false
        ThemePreference.Dark -> true
        else -> isSystemInDarkTheme()
    }
    DroidBridgeTheme(darkTheme) {
        if (theme == null) LoadingRoute() else Box { NavigationRoot(state, viewModel, graph) }
    }
}

@Composable
private fun LoadingRoute() {
    val loading = stringResource(R.string.state_loading)
    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(Modifier.semantics { contentDescription = loading })
    }
}

@Composable
private fun NavigationRoot(state: RootUiState, viewModel: RootViewModel, graph: AppGraph) {
    val navigation = rememberProductNavigation(Main)
    val context = LocalContext.current
    var overlayGranted by remember { mutableStateOf(SystemSettings.canDrawOverlays(context)) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { overlayGranted = SystemSettings.canDrawOverlays(context) }
    val rows = RootCapabilities.project(
        state.clientState, state.daemon, BuildConfig.VERSION_CODE.toLong(), overlayGranted,
    )
    val capabilityAction: (CapabilityAction) -> Unit = { action ->
        when (action) {
            CapabilityAction.Diagnostics -> navigation.open(Diagnostics)
            CapabilityAction.OpenSettings -> runCatching {
                context.startActivity(Intent(SystemSettings.ACTION_MANAGE_OVERLAY_PERMISSION))
            }
            else -> viewModel.recheck()
        }
    }
    ProductPages(
        navigation = navigation,
        recoveryRequired = state.maintenance?.recoveryRequired == true,
        primary = { PrimaryPage(state, viewModel, graph, navigation, rows, capabilityAction) },
    ) {
        entry<Capabilities> {
            CapabilitiesScreen(rows, state.clientState, viewModel::recheck, capabilityAction, navigation::back)
        }
        sharedPages(
            navigation = navigation,
            graph = graph,
            clientState = state.clientState,
            // The daemon serves MCP and the tunnel itself, so nothing has to be shown to keep them alive.
            shouldAskToNotify = null,
            finishSetup = null,
            recovered = {
                // Successful recovery re-evaluates Main instead of creating a second stack.
                viewModel.refreshMaintenance()
                navigation.restart()
            },
        )
    }
}

@Composable
private fun PrimaryPage(
    state: RootUiState,
    viewModel: RootViewModel,
    graph: AppGraph,
    navigation: ProductNavigation,
    rows: List<CapabilityRow>,
    capabilityAction: (CapabilityAction) -> Unit,
) {
    val home = viewModel { HomeViewModel(graph.connection, graph.tasks) }
    val homeState by home.state.collectAsStateWithLifecycle()
    val available = state.clientState is ClientState.Available
    LaunchedEffect(available) { home.refresh() }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { viewModel.recheck() }
    val attention = rows.pending()
    // Without a snapshot nothing has been checked yet, which is not the same as all set.
    val checking = state.clientState !is ClientState.Available ||
        rows.any { it.state in checkingCapabilityStates }
    PrimaryShell(navigation) { tab ->
        when (tab) {
            PrimaryTab.Home -> HomeRoute(
                viewModel = home,
                clientState = state.clientState,
                attention = attention,
                remaining = attention.size,
                checking = checking,
                onCapabilityAction = { row -> row.action?.let(capabilityAction) },
                newerVersionAvailable = null,
                openTask = { taskId -> navigation.open(TaskDetail(taskId)) },
            ) { destination ->
                when (destination) {
                    HomeDestination.Diagnostics -> navigation.open(Diagnostics)
                    HomeDestination.Capabilities -> navigation.open(Capabilities)
                    HomeDestination.AgentConnections -> navigation.open(AgentConnections)
                    // The root edition is updated through the root manager; it has no Updates page.
                    HomeDestination.Updates -> Unit
                }
            }
            PrimaryTab.Automations -> AutomationsRoute(
                viewModel = viewModel { AutomationListViewModel(graph.automations) },
                openDetail = { id -> navigation.open(AutomationDetail(id)) },
                openEditor = { navigation.open(AutomationEditor()) },
            )
            PrimaryTab.Settings -> {
                KeepHomeCurrent(home)
                SettingsRoute(
                    theme = state.theme ?: ThemePreference.System,
                    setTheme = viewModel::setTheme,
                    status = SettingsStatus(
                        pendingSetup = attention.size,
                        checking = checking,
                        agent = homeState.agentSummary(),
                        versionName = graph.versionName,
                        newerVersionAvailable = null,
                        offersSetupGuide = false,
                    ),
                    stopControls = viewModel { StopControlsViewModel(graph.connection) },
                ) { destination ->
                    when (destination) {
                        SettingsDestination.Capabilities -> navigation.open(Capabilities)
                        SettingsDestination.AgentConnections -> navigation.open(AgentConnections)
                        SettingsDestination.Activity -> navigation.open(ActivityHistory)
                        SettingsDestination.Diagnostics -> navigation.open(Diagnostics)
                        SettingsDestination.Data -> navigation.open(Data)
                        SettingsDestination.About -> navigation.open(About)
                        SettingsDestination.Updates, SettingsDestination.Welcome -> Unit
                    }
                }
            }
        }
    }
}

/** Every capability fact of this device, each with the step it still needs, if any. */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
private fun CapabilitiesScreen(
    rows: List<CapabilityRow>,
    clientState: ClientState,
    recheck: () -> Unit,
    onAction: (CapabilityAction) -> Unit,
    onBack: () -> Unit,
) {
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { recheck() }
    val refreshing = (clientState as? ClientState.Available)?.refreshing == true
    Scaffold(
        modifier = Modifier.testTag("route:Capabilities"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.capabilities_title)) },
                navigationIcon = {
                    BackButton("route:Capabilities", onBack)
                },
            )
        },
    ) { padding ->
        val pending = rows.pending()
        LazyColumn(modifier = Modifier.fillMaxSize().padding(padding), contentPadding = PaddingValues(16.dp)) {
            item(key = "capabilities:summary") {
                val waiting = rows.any { it.state in checkingCapabilityStates }
                Text(
                    setupSummary(pending.size, waiting),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp).testTag("capabilities:summary"),
                )
            }
            itemsIndexed(rows, key = { _, row -> row.key }) { index, row ->
                CapabilityListItem(
                    row = row,
                    refreshing = index == 0 && refreshing,
                    emphasized = row.key == pending.firstOrNull()?.key,
                    modifier = Modifier.inGroup(index, rows.size),
                ) { row.action?.let(onAction) }
            }
        }
    }
}
