package com.droidbridge.standalone.ui

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.provider.Settings as AndroidSettings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.navigation3.runtime.NavKey
import com.droidbridge.standalone.AppGraph
import com.droidbridge.standalone.DroidBridgeApplication
import com.droidbridge.standalone.R as AppR
import com.droidbridge.standalone.client.BackgroundFacts
import com.droidbridge.standalone.client.BackgroundRows
import com.droidbridge.standalone.client.CapabilityRows
import com.droidbridge.standalone.client.SetupSteps
import com.droidbridge.standalone.platform.ShizukuManagers
import com.droidbridge.standalone.ui.onboarding.SetupChoiceRoute
import com.droidbridge.standalone.ui.setup.DeviceSetup
import com.droidbridge.standalone.ui.state.AppUiState
import com.droidbridge.standalone.ui.state.AppViewModel
import com.droidbridge.standalone.ui.updates.UpdatesRoute
import com.droidbridge.standalone.ui.updates.UpdatesViewModel
import com.droidbridge.ui.R
import com.droidbridge.ui.automation.AutomationListViewModel
import com.droidbridge.ui.automation.AutomationsRoute
import com.droidbridge.ui.client.CapabilityAction
import com.droidbridge.ui.client.CapabilityRowKey
import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.RuntimeReadiness
import com.droidbridge.ui.client.checkingCapabilityStates
import com.droidbridge.ui.common.AppIcon
import com.droidbridge.ui.common.CapabilityListItem
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.SectionTitle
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
import com.droidbridge.ui.navigation.RemoteAccess
import com.droidbridge.ui.navigation.TaskDetail
import com.droidbridge.ui.navigation.TunnelSetup
import com.droidbridge.ui.navigation.rememberProductNavigation
import com.droidbridge.ui.navigation.sharedPages
import com.droidbridge.ui.product.mcp.McpSettingsReplies
import com.droidbridge.ui.product.mcp.RemoteReplies
import com.droidbridge.ui.product.mcp.TunnelSettingsReplies
import com.droidbridge.ui.product.settings.AgentType
import com.droidbridge.ui.product.settings.ThemePreference
import com.droidbridge.ui.settings.BackButton
import com.droidbridge.ui.settings.SettingsDestination
import com.droidbridge.ui.settings.SettingsRoute
import com.droidbridge.ui.settings.SettingsStatus
import com.droidbridge.ui.settings.StopControlsViewModel
import com.droidbridge.ui.theme.DroidBridgeTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

@Serializable data object Welcome : NavKey
@Serializable data object SetupChoice : NavKey
@Serializable data object Updates : NavKey

/**
 * Device facts read outside the Runtime: they change in system settings, so they are reread on every
 * resume, and with Shizuku, which grants some of them itself. Held once, above the pages that use them.
 */
private data class DeviceSetupState(
    val background: BackgroundFacts,
    val notificationListenerGranted: Boolean,
    val overlayGranted: Boolean,
)

@Composable
private fun rememberDeviceSetup(state: AppUiState): DeviceSetupState {
    val context = LocalContext.current
    val confirmations = state.backgroundConfirmations
    fun read() = DeviceSetupState(
        DeviceSetup.backgroundFacts(context, confirmations.autostart, confirmations.recentsLock),
        DeviceSetup.notificationListenerGranted(
            context,
            (context.applicationContext as DroidBridgeApplication).requireAppGraph().notificationListener,
        ),
        DeviceSetup.overlayGranted(context),
    )
    var facts by remember { mutableStateOf(read()) }
    var resumed by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { resumed++ }
    // Each read asks several system services, too long for the thread that draws a page sliding in.
    LaunchedEffect(resumed, confirmations, state.clientState, state.keepAlive) {
        facts = withContext(Dispatchers.IO) { read() }
    }
    return facts
}

private fun setupSteps(state: AppUiState, setup: DeviceSetupState): SetupSteps {
    val snapshot = (state.clientState as? ClientState.Available)?.snapshot
    val access = CapabilityRows.access(state.clientState, setup.notificationListenerGranted, setup.overlayGranted)
    val background = BackgroundRows.project(setup.background, BackgroundRows.keeper(snapshot, state.keepAlive))
    return SetupSteps(access, background)
}

@Composable
fun DroidBridgeUi(viewModel: AppViewModel, graph: AppGraph) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    LaunchedEffect(state.onboardingCompleted) {
        if (state.onboardingCompleted == true) viewModel.startRuntime()
    }
    val darkTheme = when (state.theme) {
        ThemePreference.System -> androidx.compose.foundation.isSystemInDarkTheme()
        ThemePreference.Light -> false
        ThemePreference.Dark -> true
    }
    DroidBridgeTheme(darkTheme) {
        when (state.onboardingCompleted) {
            null -> LoadingRoute(R.string.app_name, "route:Welcome")
            else -> Box { NavigationRoot(state, viewModel, graph) }
        }
    }
}

@Composable
private fun LoadingRoute(@StringRes title: Int, tag: String) {
    val loadingDescription = stringResource(R.string.state_loading)
    RouteFrame(title, tag) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(
                modifier = Modifier.semantics { contentDescription = loadingDescription },
            )
        }
    }
}

@Composable
private fun NavigationRoot(state: AppUiState, viewModel: AppViewModel, graph: AppGraph) {
    // First setup left midway resumes after its choice, with the steps before it still reachable by
    // Back. This is settled once: a choice made on a page must not move the user off it.
    val start: List<NavKey> = remember {
        when {
            state.onboardingCompleted == true -> listOf(Main)
            state.agentChosen -> listOf(Welcome, SetupChoice, Capabilities)
            else -> listOf(Welcome)
        }
    }
    val navigation = rememberProductNavigation(*start.toTypedArray())
    val setup = rememberDeviceSetup(state)
    // During first setup or when re-entering the setup guide via SetupChoice, the agent page
    // finishes the guide and lands on Home.
    val inSetupGuide = state.onboardingCompleted != true || SetupChoice in navigation.backStack
    val finishSetup: (() -> Unit)? = if (inSetupGuide) {
        {
            if (state.onboardingCompleted != true) viewModel.completeOnboarding()
            navigation.home()
        }
    } else {
        null
    }
    // Leaving first setup before it is finished is only ever a confirmed choice; this is what the
    // leave does once confirmed.
    var leavingSetup by remember { mutableStateOf<(() -> Unit)?>(null) }
    val activity = LocalActivity.current
    ProductPages(
        navigation = navigation,
        recoveryRequired = state.maintenance?.recoveryRequired == true,
        primary = { PrimaryPage(state, viewModel, graph, navigation, setup) },
    ) {
        entry<Welcome> { WelcomeScreen { navigation.open(SetupChoice) } }
        entry<SetupChoice> {
            SetupChoiceRoute(
                agent = state.agentType,
                selectAgent = viewModel::setAgentType,
                continueSetup = {
                    // Also commits a choice left at its default, so setup resumes after it.
                    viewModel.setAgentType(state.agentType)
                    navigation.open(Capabilities)
                },
            ) { navigation.back() }
        }
        entry<Capabilities> {
            val ready = (state.clientState as? ClientState.Available)?.snapshot?.readiness ==
                RuntimeReadiness.Ready
            val fromSetupChoice = SetupChoice in navigation.backStack
            var selectedAgentConfigured by remember(state.agentType, ready) { mutableStateOf<Boolean?>(null) }
            LaunchedEffect(state.agentType, ready, fromSetupChoice) {
                if (!ready || !fromSetupChoice) {
                    selectedAgentConfigured = null
                    return@LaunchedEffect
                }
                selectedAgentConfigured = when (state.agentType) {
                    AgentType.Other -> runCatching { graph.client.remoteSettings() }.getOrNull()
                        ?.let(RemoteReplies::parse)?.first?.let { it.configured && it.enabled } == true
                    AgentType.ChatGpt -> runCatching { graph.client.tunnelSettings() }.getOrNull()
                        ?.let(TunnelSettingsReplies::settings)?.let { it.configured && it.enabled } == true
                    AgentType.LocalMcp -> runCatching { graph.client.mcpSettings() }.getOrNull()
                        ?.let(McpSettingsReplies::settings)?.enabled == true
                }
            }
            val continuesToAgentConfig = ready && (
                state.onboardingCompleted != true ||
                    (fromSetupChoice && selectedAgentConfigured != true)
                )
            CapabilitiesScreen(
                state = state,
                setup = setup,
                viewModel = viewModel,
                continuesToAgentConfig = continuesToAgentConfig,
                // Only the setup guide leads on from here; opened from Home or Settings, back leaves.
                onEnter = if (state.onboardingCompleted == true && !fromSetupChoice) null else ({
                    // First setup, or a setup guide visit whose chosen connection is not yet
                    // configured, steps directly into that connection's configuration page.
                    val next = when (state.agentType.takeIf { continuesToAgentConfig }) {
                        AgentType.ChatGpt -> TunnelSetup
                        AgentType.LocalMcp -> MCP
                        AgentType.Other -> RemoteAccess
                        null -> null
                    }
                    if (next != null) {
                        navigation.open(next)
                    } else if (state.onboardingCompleted != true) {
                        leavingSetup = {
                            viewModel.completeOnboarding()
                            navigation.home()
                        }
                    } else {
                        navigation.home()
                    }
                }),
                onBack = { navigation.back() },
                navigation = navigation,
            )
        }
        entry<Updates> {
            UpdatesRoute(
                viewModel = viewModel { UpdatesViewModel(graph.client, graph.updates, graph.scope) },
                apkVersion = graph.versionName,
            ) { navigation.back() }
        }
        sharedPages(
            navigation = navigation,
            graph = graph,
            clientState = state.clientState,
            shouldAskToNotify = ::shouldRequestPostNotifications,
            finishSetup = finishSetup,
            recovered = {
                // Successful recovery re-evaluates onboarding/Main instead of creating a second stack.
                viewModel.refreshMaintenance()
                navigation.restart(if (state.onboardingCompleted == true) Main else Welcome)
            },
        )
    }
    // Back from the guide's first page would close the App with setup unfinished.
    BackHandler(
        enabled = state.onboardingCompleted != true && navigation.backStack.size == 1 && navigation.backStack.first() == Welcome,
    ) { leavingSetup = { activity?.finish() } }
    leavingSetup?.let { leave ->
        AlertDialog(
            onDismissRequest = { leavingSetup = null },
            title = { Text(stringResource(AppR.string.setup_exit_title)) },
            text = { Text(stringResource(AppR.string.setup_exit_body)) },
            confirmButton = {
                TextButton(
                    onClick = { leavingSetup = null },
                    modifier = Modifier.testTag("setup_exit:continue"),
                ) { Text(stringResource(AppR.string.setup_exit_continue)) }
            },
            dismissButton = {
                TextButton(
                    onClick = {
                        leavingSetup = null
                        leave()
                    },
                    modifier = Modifier.testTag("setup_exit:leave"),
                ) { Text(stringResource(AppR.string.setup_exit_leave)) }
            },
        )
    }
}

@Composable
private fun PrimaryPage(
    state: AppUiState,
    viewModel: AppViewModel,
    graph: AppGraph,
    navigation: ProductNavigation,
    setup: DeviceSetupState,
) {
    val home = viewModel { HomeViewModel(graph.client, graph.tasks) }
    val homeState by home.state.collectAsStateWithLifecycle()
    val updateState by graph.updates.state.collectAsStateWithLifecycle()
    val available = state.clientState is ClientState.Available
    LaunchedEffect(available) { home.refresh() }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { viewModel.recheckRuntime() }
    val capabilityAction = rememberCapabilityActionHandler(viewModel, navigation)
    val snapshot = (state.clientState as? ClientState.Available)?.snapshot
    val rows = snapshot?.let { CapabilityRows.project(it, setup.notificationListenerGranted, setup.overlayGranted) }.orEmpty()
    val attention = CapabilityRows.faults(rows) +
        BackgroundRows.attention(setup.background, BackgroundRows.keeper(snapshot, state.keepAlive), homeState.connectionEnabled)
    // Without a snapshot nothing has been checked yet, which is not the same as all set.
    val checking = snapshot == null || rows.any { it.state in checkingCapabilityStates }
    val steps = setupSteps(state, setup)
    PrimaryShell(navigation) { tab ->
        when (tab) {
            PrimaryTab.Home -> HomeRoute(
                viewModel = home,
                clientState = state.clientState,
                attention = attention,
                remaining = steps.pending.size,
                checking = checking,
                onCapabilityAction = { row -> row.action?.let { capabilityAction(row.key, it) } },
                newerVersionAvailable = updateState.newerVersionAvailable,
                openTask = { taskId -> navigation.open(TaskDetail(taskId)) },
            ) { destination ->
                navigation.open(
                    when (destination) {
                        HomeDestination.Diagnostics -> Diagnostics
                        HomeDestination.Capabilities -> Capabilities
                        HomeDestination.AgentConnections -> AgentConnections
                        HomeDestination.Updates -> Updates
                    },
                )
            }
            PrimaryTab.Automations -> AutomationsRoute(
                viewModel = viewModel { AutomationListViewModel(graph.automations) },
                openDetail = { id -> navigation.open(AutomationDetail(id)) },
                openEditor = { navigation.open(AutomationEditor()) },
            )
            PrimaryTab.Settings -> {
                KeepHomeCurrent(home)
                SettingsRoute(
                    theme = state.theme,
                    setTheme = viewModel::setTheme,
                    status = SettingsStatus(
                        pendingSetup = steps.pending.size,
                        checking = checking,
                        agent = homeState.agentSummary(),
                        versionName = graph.versionName,
                        newerVersionAvailable = updateState.newerVersionAvailable,
                        offersSetupGuide = true,
                    ),
                    stopControls = viewModel { StopControlsViewModel(graph.client) },
                ) { destination ->
                    navigation.open(
                        when (destination) {
                            SettingsDestination.Capabilities -> Capabilities
                            SettingsDestination.AgentConnections -> AgentConnections
                            SettingsDestination.Activity -> ActivityHistory
                            SettingsDestination.Diagnostics -> Diagnostics
                            SettingsDestination.Updates -> Updates
                            SettingsDestination.Data -> Data
                            SettingsDestination.About -> About
                            SettingsDestination.Welcome -> Welcome
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun WelcomeScreen(start: () -> Unit) {
    Scaffold(
        modifier = Modifier.testTag("route:Welcome"),
        bottomBar = {
            Button(
                onClick = start,
                modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp).heightIn(min = 56.dp)
                    .testTag("welcome:start_setup"),
            ) { Text(stringResource(AppR.string.welcome_start_setup)) }
        },
    ) { padding ->
        Column(
            modifier = Modifier.fillMaxSize().padding(padding).padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            AppIcon(Modifier.size(96.dp))
            Text(stringResource(R.string.app_name), style = MaterialTheme.typography.headlineLarge)
            Text(
                stringResource(AppR.string.welcome_description),
                style = MaterialTheme.typography.bodyLarge,
                textAlign = TextAlign.Center,
            )
        }
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
private fun CapabilitiesScreen(
    state: AppUiState,
    setup: DeviceSetupState,
    viewModel: AppViewModel,
    continuesToAgentConfig: Boolean,
    /** The next step of the setup guide; null outside it. */
    onEnter: (() -> Unit)?,
    onBack: () -> Unit,
    navigation: ProductNavigation,
) {
    LaunchedEffect(Unit) { viewModel.startRuntime() }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { viewModel.recheckRuntime() }
    KeepCurrent { viewModel.readKeepAlive() }
    val available = state.clientState as? ClientState.Available
    val snapshot = available?.snapshot
    val actionHandler = rememberCapabilityActionHandler(viewModel, navigation)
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
        bottomBar = {
            // A Runtime that cannot start is repaired from Home, so first setup must not lock the
            // user out of it; only a Runtime that is still starting holds the button.
            val blocked = state.clientState is ClientState.Unavailable ||
                snapshot?.readiness == RuntimeReadiness.Unavailable
            if (onEnter != null) Button(
                onClick = onEnter,
                enabled = snapshot?.readiness == RuntimeReadiness.Ready || blocked,
                modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp).heightIn(min = 56.dp)
                    .testTag("capabilities:enter"),
            ) {
                // During first setup this page is only the environment half of the guide; the agent
                // it was chosen for is configured next.
                Text(
                    stringResource(
                        when {
                            blocked -> AppR.string.capabilities_enter_anyway
                            continuesToAgentConfig -> AppR.string.action_continue
                            else -> AppR.string.capabilities_enter
                        },
                    ),
                )
            }
        },
    ) { padding ->
        val steps = setupSteps(state, setup)
        val access = steps.access
        val background = steps.background
        val pending = steps.pending
        // The next step is the first open item; the others stay visible but quieter.
        val next = pending.firstOrNull()?.key
        LazyColumn(modifier = Modifier.fillMaxSize().padding(padding), contentPadding = PaddingValues(16.dp)) {
            item(key = "capabilities:summary") {
                // A step that is still starting asks for nothing yet, which is not the same as
                // being done with it.
                val waiting = (access + background).any { it.state in checkingCapabilityStates }
                Text(
                    setupSummary(pending.size, waiting),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp).testTag("capabilities:summary"),
                )
                if (pending.isNotEmpty() && !waiting) {
                    Text(
                        stringResource(AppR.string.capabilities_optional),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 16.dp),
                    )
                }
            }
            item(key = "capabilities:section:access") { SectionTitle(AppR.string.capabilities_section_access, Modifier.padding(top = 16.dp)) }
            itemsIndexed(access, key = { _, row -> row.key }) { index, row ->
                CapabilityListItem(
                    row = row,
                    refreshing = row.key == CapabilityRowKey.Runtime && available?.refreshing == true,
                    emphasized = row.key == next,
                    modifier = Modifier.inGroup(index, access.size),
                ) { row.action?.let { actionHandler(row.key, it) } }
                if (row.key == CapabilityRowKey.Shizuku && ShizukuManagers.plusInstalled(LocalContext.current)) {
                    TextButton(
                        onClick = { actionHandler(row.key, CapabilityAction.OpenShizuku) },
                        modifier = Modifier.padding(horizontal = 16.dp).heightIn(min = 48.dp).testTag("setup:shizuku:help"),
                    ) { Text(stringResource(AppR.string.shizuku_plus_help)) }
                }
            }
            if (background.isNotEmpty()) {
                item(key = "capabilities:section:background") { SectionTitle(AppR.string.capabilities_section_background, Modifier.padding(top = 24.dp)) }
                itemsIndexed(background, key = { _, row -> row.key }) { index, row ->
                    CapabilityListItem(
                        row = row,
                        refreshing = false,
                        emphasized = row.key == next,
                        modifier = Modifier.inGroup(index, background.size),
                    ) {
                        row.action?.let { actionHandler(row.key, it) }
                    }
                }
            }
        }
    }
}

private enum class SetupDialog { RestrictedSettings, AutostartConfirm, RecentsLock, ShizukuHelp }

@Composable
private fun rememberCapabilityActionHandler(
    viewModel: AppViewModel,
    navigation: ProductNavigation,
): (CapabilityRowKey, CapabilityAction) -> Unit {
    val context = LocalContext.current
    val notificationListener = remember(context) {
        (context.applicationContext as DroidBridgeApplication).requireAppGraph().notificationListener
    }
    val captureManager = context.getSystemService(MediaProjectionManager::class.java)
    val capture = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode == Activity.RESULT_OK && result.data != null) {
            viewModel.deliverMediaProjectionConsent(result.resultCode, result.data!!)
        }
        viewModel.recheckRuntime()
    }
    val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        capture.launch(captureManager.createScreenCaptureIntent())
    }
    val localNetwork = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { viewModel.recheckRuntime() }
    val scope = rememberCoroutineScope()
    var shizukuOpenFailed by remember { mutableStateOf(false) }
    var dialog by remember { mutableStateOf<SetupDialog?>(null) }
    // Android cannot report the vendor autostart switch, so returning from that page asks the user.
    var awaitingAutostart by remember { mutableStateOf(false) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        if (awaitingAutostart) {
            awaitingAutostart = false
            dialog = SetupDialog.AutostartConfirm
        }
    }
    when (dialog) {
        SetupDialog.ShizukuHelp -> AlertDialog(
            onDismissRequest = { dialog = null },
            title = { Text(stringResource(AppR.string.shizuku_setup_title)) },
            text = {
                Column {
                    Text(stringResource(
                        if (ShizukuManagers.plusInstalled(context)) AppR.string.shizuku_plus_setup_body
                        else AppR.string.shizuku_authorization_help,
                    ))
                    if (shizukuOpenFailed) Text(stringResource(AppR.string.shizuku_open_failed))
                }
            },
            confirmButton = {
                Column {
                    ShizukuManagers.launchers(context).forEach { (name, intent) ->
                        TextButton(onClick = {
                            try {
                                context.startActivity(intent)
                                dialog = null
                            } catch (_: android.content.ActivityNotFoundException) {
                                shizukuOpenFailed = true
                            } catch (_: SecurityException) {
                                shizukuOpenFailed = true
                            }
                        }) {
                            Text(stringResource(if (name == ShizukuManagers.PLUS_PACKAGE) AppR.string.shizuku_open_plus else AppR.string.shizuku_open_legacy))
                        }
                    }
                }
            },
            dismissButton = { TextButton(onClick = { dialog = null }) { Text(stringResource(R.string.action_cancel)) } },
        )
        SetupDialog.RestrictedSettings -> AlertDialog(
            onDismissRequest = { dialog = null },
            title = { Text(stringResource(AppR.string.restricted_settings_title)) },
            text = { Text(stringResource(AppR.string.restricted_settings_body)) },
            confirmButton = {
                TextButton(
                    onClick = { dialog = null; DeviceSetup.openAccessibility(context) },
                    modifier = Modifier.testTag("setup:restricted:continue"),
                ) { Text(stringResource(AppR.string.action_continue)) }
            },
            dismissButton = {
                TextButton(
                    onClick = { dialog = null; DeviceSetup.openAppDetails(context) },
                    modifier = Modifier.testTag("setup:restricted:app_details"),
                ) { Text(stringResource(R.string.action_open_app_details)) }
            },
        )
        SetupDialog.AutostartConfirm -> AlertDialog(
            onDismissRequest = { dialog = null },
            title = { Text(stringResource(AppR.string.autostart_confirm_title)) },
            text = { Text(stringResource(AppR.string.autostart_confirm_body)) },
            confirmButton = {
                TextButton(
                    onClick = { dialog = null; viewModel.confirmAutostart() },
                    modifier = Modifier.testTag("setup:autostart:confirm"),
                ) { Text(stringResource(AppR.string.action_confirm_allowed)) }
            },
            dismissButton = { TextButton(onClick = { dialog = null }) { Text(stringResource(AppR.string.action_not_yet)) } },
        )
        SetupDialog.RecentsLock -> AlertDialog(
            onDismissRequest = { dialog = null },
            title = { Text(stringResource(AppR.string.recents_lock_title)) },
            text = { Text(stringResource(AppR.string.recents_lock_body)) },
            confirmButton = {
                TextButton(
                    onClick = { dialog = null; viewModel.confirmRecentsLock() },
                    modifier = Modifier.testTag("setup:recents:confirm"),
                ) { Text(stringResource(AppR.string.action_confirm_locked)) }
            },
            dismissButton = { TextButton(onClick = { dialog = null }) { Text(stringResource(R.string.action_cancel)) } },
        )
        null -> Unit
    }
    return { row, action ->
        when (action) {
            CapabilityAction.Retry, CapabilityAction.Recheck -> viewModel.recheckRuntime()
            CapabilityAction.Authorize -> scope.launch {
                if (!viewModel.requestShizukuAuthorization()) {
                    shizukuOpenFailed = false
                    dialog = SetupDialog.ShizukuHelp
                }
            }
            CapabilityAction.Diagnostics -> navigation.open(Diagnostics)
            CapabilityAction.InstallShizuku -> context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://shizuku.rikka.app/download/")))
            CapabilityAction.OpenShizuku -> {
                val launchers = ShizukuManagers.launchers(context)
                if (!ShizukuManagers.plusInstalled(context) && launchers.size == 1) {
                    try {
                        context.startActivity(launchers.single().second)
                    } catch (_: android.content.ActivityNotFoundException) {
                        shizukuOpenFailed = true
                        dialog = SetupDialog.ShizukuHelp
                    } catch (_: SecurityException) {
                        shizukuOpenFailed = true
                        dialog = SetupDialog.ShizukuHelp
                    }
                } else {
                    shizukuOpenFailed = launchers.isEmpty()
                    dialog = SetupDialog.ShizukuHelp
                }
            }
            CapabilityAction.Allow -> {
                if (row == CapabilityRowKey.LocalNetwork) {
                    if (Build.VERSION.SDK_INT >= 37) localNetwork.launch(localNetworkPermission())
                } else {
                    context.startActivity(Intent(AndroidSettings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, Uri.parse("package:${context.packageName}")))
                }
            }
            CapabilityAction.OpenSettings -> when {
                row == CapabilityRowKey.AppLaunch -> DeviceSetup.openOverlaySettings(context)
                row != CapabilityRowKey.Accessibility -> DeviceSetup.openNotificationAccess(context, notificationListener)
                DeviceSetup.restrictedSettingsApply(context) -> dialog = SetupDialog.RestrictedSettings
                else -> DeviceSetup.openAccessibility(context)
            }
            CapabilityAction.AllowBattery -> DeviceSetup.requestBatteryExemption(context)
            CapabilityAction.OpenAppDetails -> DeviceSetup.openAppDetails(context)
            CapabilityAction.OpenAutostart -> {
                awaitingAutostart = true
                DeviceSetup.openVendorAutostart(context)
            }
            CapabilityAction.ShowRecentsLockHelp -> dialog = SetupDialog.RecentsLock
            CapabilityAction.TurnOnKeepAlive -> viewModel.setKeepAliveEnabled(true)
            CapabilityAction.TurnOffKeepAlive -> viewModel.setKeepAliveEnabled(false)
            CapabilityAction.StartCapture -> {
                if (shouldRequestPostNotifications(context)) {
                    notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
                } else capture.launch(captureManager.createScreenCaptureIntent())
            }
            CapabilityAction.StopCapture -> viewModel.stopMediaProjection()
        }
    }
}

internal fun shouldRequestPostNotifications(context: Context): Boolean {
    if (context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == android.content.pm.PackageManager.PERMISSION_GRANTED) {
        return false
    }
    return context is Activity && !context.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)
}

@androidx.annotation.RequiresApi(37)
private fun localNetworkPermission(): String = Manifest.permission.ACCESS_LOCAL_NETWORK

@Composable
@OptIn(ExperimentalMaterial3Api::class)
private fun RouteFrame(@StringRes title: Int, tag: String, back: (() -> Unit)? = null, content: @Composable () -> Unit) {
    Scaffold(
        modifier = Modifier.testTag(tag),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(title)) },
                navigationIcon = if (back == null) ({}) else ({
                    BackButton(tag, back)
                }),
            )
        },
    ) { padding -> Column(Modifier.fillMaxSize().padding(padding)) { content() } }
}
