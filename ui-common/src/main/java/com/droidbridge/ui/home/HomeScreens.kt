package com.droidbridge.ui.home

import com.droidbridge.ui.product.home.AgentConnectionSummary
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.product.runtime.PublicResult
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.viewModelScope
import androidx.compose.material3.Badge
import androidx.compose.foundation.Image
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.graphics.asImageBitmap
import androidx.core.graphics.drawable.toBitmap
import com.droidbridge.ui.R
import com.droidbridge.ui.tasks.TaskRow
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.client.CapabilityRow
import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.client.RuntimeReadiness
import com.droidbridge.ui.product.home.HomeMcpRow
import com.droidbridge.ui.product.home.HomeProjection
import com.droidbridge.ui.product.home.HomeUsability
import com.droidbridge.ui.product.mcp.McpSettingsReplies
import com.droidbridge.ui.product.mcp.McpSettingsView
import com.droidbridge.ui.product.mcp.RemoteReplies
import com.droidbridge.ui.product.mcp.RemoteSettings
import com.droidbridge.ui.product.mcp.TunnelSettingsReplies
import com.droidbridge.ui.product.mcp.TunnelRuntimeState
import com.droidbridge.ui.product.mcp.TunnelSettingsView
import com.droidbridge.ui.product.tasks.TaskFilter
import com.droidbridge.ui.product.tasks.TaskRepository
import com.droidbridge.ui.common.CapabilityListItem
import com.droidbridge.ui.common.ReasonText
import com.droidbridge.ui.common.RefreshIndicator
import com.droidbridge.ui.common.RouteContent
import com.droidbridge.ui.common.RouteError
import com.droidbridge.ui.common.RouteLoading
import com.droidbridge.ui.common.routeContent
import com.droidbridge.ui.common.showsRefresh
import com.droidbridge.ui.mcp.agentConnectionLabel
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import com.droidbridge.ui.common.answer
import com.droidbridge.ui.common.readIfFree
import com.droidbridge.ui.product.home.HomeTasks
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/**
 * The Home facts, each read from its own owner; the Runtime status comes from the client snapshot.
 * A fact whose last read failed keeps its value beside the flag that says so.
 */
data class HomeUiState(
    val mcp: McpSettingsView? = null,
    val mcpFailed: Boolean = false,
    val tunnel: TunnelSettingsView? = null,
    val tunnelFailed: Boolean = false,
    val remote: RemoteSettings? = null,
    val remoteFailed: Boolean = false,
    val tasks: HomeTasks? = null,
    val tasksFailed: Boolean = false,
    val refreshing: Boolean = false,
    /** Executions a lost instance left running, when that authority has answered. */
    val strandedExecutions: Int? = null,
    val strandedReadFailed: Boolean = false,
    val clearingStranded: Boolean = false,
    /** The error token of the last clear that did not succeed. */
    val strandedClearError: String? = null,
) {
    /** Home has something to show once any connection or the Tasks have been read. */
    val loaded: Boolean get() = mcp != null || tunnel != null || remote != null || tasks != null
    val loadFailed: Boolean get() = !loaded && mcpFailed && tasksFailed

    /** Whether any connection is switched on, as last read. */
    val connectionEnabled: Boolean
        get() = tunnel?.enabled == true || remote?.enabled == true || mcp?.enabled == true
}

/**
 * Which agents are connected, once Home has read anything; Home and Settings both show it. Only a
 * remote connection knows its agents; the other two know one by its call since they started.
 */
fun HomeUiState.agentSummary(): AgentConnectionSummary? = if (!loaded) null else HomeProjection.agentConnections(
    mcp = mcp?.takeUnless { mcpFailed }?.let {
        HomeProjection.use(HomeProjection.mcpRow(it) == HomeMcpRow.Running, it.lastCallEpochMs != null)
    },
    tunnel = tunnel?.takeUnless { tunnelFailed }?.let {
        HomeProjection.use(it.state == TunnelRuntimeState.Running, it.lastCallEpochMs != null)
    },
    remote = remote?.takeUnless { remoteFailed }?.let {
        HomeProjection.use(it.state == "running", it.clients.isNotEmpty())
    },
)

class HomeViewModel(
    private val client: RuntimeConnection,
    private val tasks: TaskRepository,
) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(HomeUiState())
    val state: StateFlow<HomeUiState> = mutableState.asStateFlow()

    /** A [quiet] refresh keeps the page current without showing the refresh indicator. */
    fun refresh(quiet: Boolean = false) {
        viewModelScope.launch {
            if (quiet) {
                requests.readIfFree { read() }
            } else {
                mutableState.update { it.copy(refreshing = true) }
                requests.withLock { read() }
                mutableState.update { it.copy(refreshing = false) }
            }
        }
    }

    private suspend fun read() = coroutineScope {
        val taskRows = async {
            val active = tasks.list(TaskFilter.Active, HomeProjection.TASK_PAGE_LIMIT) as? PublicResult.Success
            val ended = tasks.list(TaskFilter.Completed, HomeProjection.ENDED_TASK_LIMIT) as? PublicResult.Success
            if (active == null || ended == null) null else HomeProjection.tasks(active.value, ended.value)
        }
        val mcp = async { answer { client.mcpSettings() }?.let(McpSettingsReplies::settings) }
        val tunnel = async { answer { client.tunnelSettings() }?.let(TunnelSettingsReplies::settings) }
        val remote = async { answer { client.remoteSettings() }?.let(RemoteReplies::parse)?.first }
        // The App answers a store it could not read with a negative count.
        val stranded = async { answer { client.strandedExecutions() }?.takeIf { it >= 0 } }
        val rows = taskRows.await()
        val mcpSettings = mcp.await()
        val tunnelSettings = tunnel.await()
        val remoteSettings = remote.await()
        val strandedExecutions = stranded.await()
        mutableState.update { current ->
            current.copy(
                mcp = mcpSettings ?: current.mcp,
                mcpFailed = mcpSettings == null,
                tunnel = tunnelSettings ?: current.tunnel,
                tunnelFailed = tunnelSettings == null,
                remote = remoteSettings ?: current.remote,
                remoteFailed = remoteSettings == null,
                tasks = rows ?: current.tasks,
                tasksFailed = rows == null,
                strandedExecutions = strandedExecutions ?: current.strandedExecutions,
                strandedReadFailed = strandedExecutions == null,
            )
        }
    }

    /** Settles the stranded executions so the daemon can start again, then rereads Home. */
    fun clearStrandedExecutions() {
        mutableState.update { it.copy(clearingStranded = true, strandedClearError = null) }
        viewModelScope.launch {
            requests.withLock {
                val reply = answer { client.clearStrandedExecutions() }
                mutableState.update { it.copy(clearingStranded = false, strandedClearError = strandedClearError(reply)) }
                client.recheck()
                read()
            }
        }
    }
}

/** Null only for a reply that says what was cleared; [reply] is null when none arrived. */
internal fun strandedClearError(reply: String?): String? {
    if (reply == null) return "CAPABILITY_UNAVAILABLE"
    val facts = runCatching { Json.parseToJsonElement(reply) as? JsonObject }.getOrNull()
    if (facts != null && "cleared" in facts) return null
    return (facts?.get("code") as? JsonPrimitive)?.contentOrNull ?: "INTERNAL_ERROR"
}

enum class HomeDestination { Diagnostics, Capabilities, AgentConnections, Updates }

/**
 * Connections and the store change without a Home event (a tunnel finishing its first poll, a
 * daemon failing to start), so a page that shows them rereads them while it is visible.
 */
@Composable
fun KeepHomeCurrent(viewModel: HomeViewModel) {
    val lifecycleOwner = LocalLifecycleOwner.current
    LaunchedEffect(lifecycleOwner) {
        lifecycleOwner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (true) {
                // A Runtime that is still starting answers nothing yet, so the first read is
                // retried quickly and the page settles as soon as the Runtime is up.
                delay(if (viewModel.state.value.loaded) HOME_POLL_MILLIS else HOME_STARTUP_POLL_MILLIS)
                viewModel.refresh(quiet = true)
            }
        }
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun HomeRoute(
    viewModel: HomeViewModel,
    clientState: ClientState,
    attention: List<CapabilityRow>,
    /** What the capabilities page still offers to set up, which may be more than Home raises. */
    remaining: Int,
    checking: Boolean,
    onCapabilityAction: (CapabilityRow) -> Unit,
    /** Null for an edition without an Updates page, which then shows no update slot. */
    newerVersionAvailable: Boolean?,
    openTask: (String) -> Unit,
    open: (HomeDestination) -> Unit,
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    KeepHomeCurrent(viewModel)
    // A Runtime that has not started yet reports itself unavailable, which is indistinguishable
    // from one that cannot start until this grace passes; until then Home reads as loading.
    var startupGracePassed by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(HOME_STARTUP_GRACE_MILLIS)
        startupGracePassed = true
    }
    Scaffold(
        modifier = Modifier.testTag("route:Home"),
        topBar = {
            TopAppBar(
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        AppIcon(Modifier.size(32.dp))
                        Text(stringResource(R.string.app_name), modifier = Modifier.padding(start = 12.dp))
                    }
                },
                actions = { if (showsRefresh(state.loaded, state.refreshing)) RefreshIndicator("home") },
            )
        },
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding)) {
            // A daemon that refuses to start leaves Home unreadable, which is exactly when the
            // recovery has to be reachable, so the card also stands above the error and loading states.
            val runtimeReady = (clientState as? ClientState.Available)?.snapshot?.readiness == RuntimeReadiness.Ready
            // Reads fail while the App is still binding and the Runtime still starting; that is
            // loading, and only a Runtime that reports itself unavailable makes them errors.
            val starting = clientState is ClientState.Connecting || clientState is ClientState.Disconnected ||
                (clientState as? ClientState.Available)?.snapshot?.readiness == RuntimeReadiness.Initializing ||
                !startupGracePassed
            val showStranded = (state.strandedExecutions ?: 0) > 0 && !runtimeReady
            val showStrandedReadError = state.strandedReadFailed && !runtimeReady && !starting
            when (routeContent(state.loaded, state.loadFailed && !starting)) {
                RouteContent.Error, RouteContent.Loading -> Column(
                    Modifier.fillMaxSize().padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    if (showStranded) {
                        StrandedExecutionsCard(state.clearingStranded, state.strandedClearError, viewModel::clearStrandedExecutions)
                    }
                    if (showStrandedReadError) {
                        StrandedReadErrorCard { viewModel.refresh() }
                    }
                    Box(Modifier.weight(1f)) {
                        if (state.loadFailed && !starting) {
                            RouteError("home") { viewModel.refresh() }
                        } else {
                            RouteLoading("home")
                        }
                    }
                }
                RouteContent.Empty, RouteContent.Content ->
                    HomeContent(
                        state, clientState, attention, remaining, checking, onCapabilityAction,
                        newerVersionAvailable, open, viewModel::clearStrandedExecutions,
                        { viewModel.refresh() }, openTask,
                    )
            }
        }
    }
}

@Composable
private fun HomeContent(
    state: HomeUiState,
    clientState: ClientState,
    attention: List<CapabilityRow>,
    remaining: Int,
    checking: Boolean,
    onCapabilityAction: (CapabilityRow) -> Unit,
    newerVersionAvailable: Boolean?,
    open: (HomeDestination) -> Unit,
    clearStranded: () -> Unit,
    refreshStranded: () -> Unit,
    openTask: (String) -> Unit,
) {
    val snapshot = (clientState as? ClientState.Available)?.snapshot
    val slot = newerVersionAvailable?.let { HomeProjection.updateSlot(snapshot?.compatibility.orEmpty(), it) }
    val transparent = ListItemDefaults.colors(containerColor = Color.Transparent)
    val agentState = requireNotNull(state.agentSummary())
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            StatusCard(clientState, HomeProjection.usability(agentState, attention.size, checking)) {
                open(HomeDestination.Diagnostics)
            }
        }
        // Only while the Runtime is not ready: a live Runtime settles its own executions.
        if ((state.strandedExecutions ?: 0) > 0 && snapshot?.readiness != RuntimeReadiness.Ready) {
            item { StrandedExecutionsCard(state.clearingStranded, state.strandedClearError, clearStranded) }
        }
        if (state.strandedReadFailed && snapshot?.readiness != RuntimeReadiness.Ready) {
            item { StrandedReadErrorCard(refreshStranded) }
        }
        item {
            Column {
                if (attention.isNotEmpty()) SectionTitle(R.string.home_attention)
                GroupCard {
                    attention.forEach { row -> CapabilityListItem(row, refreshing = false, colors = transparent) { onCapabilityAction(row) } }
                    ListItem(
                        headlineContent = { Text(stringResource(R.string.capabilities_title)) },
                        // A step still being determined asks for nothing yet, which is not the same as done.
                        supportingContent = if (attention.isEmpty()) ({
                            Text(
                                when {
                                    checking -> stringResource(R.string.capabilities_checking)
                                    remaining > 0 -> pluralStringResource(R.plurals.capabilities_remaining, remaining, remaining)
                                    else -> stringResource(R.string.home_all_ready)
                                },
                            )
                        }) else null,
                        leadingContent = { RowIcon(R.drawable.ic_verified_user) },
                        colors = transparent,
                        modifier = Modifier.clickable { open(HomeDestination.Capabilities) }.testTag("home:capabilities"),
                    )
                }
            }
        }
        item {
            GroupCard {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.agent_connection_title)) },
                    supportingContent = { Text(agentConnectionLabel(agentState)) },
                    leadingContent = { RowIcon(R.drawable.ic_smart_toy) },
                    colors = transparent,
                    modifier = Modifier.clickable { open(HomeDestination.AgentConnections) }.testTag("home:agent"),
                )
            }
        }
        if (slot?.visible == true) {
            item {
                GroupCard {
                    ListItem(
                        headlineContent = { Text(stringResource(R.string.home_updates)) },
                        leadingContent = { Icon(painterResource(R.drawable.ic_system_update), contentDescription = null) },
                        colors = transparent,
                        modifier = Modifier.clickable { open(HomeDestination.Updates) }.testTag("home:updates"),
                    )
                }
            }
        }
        val tasks = state.tasks
        item(key = "tasks:title") {
            Row(verticalAlignment = Alignment.CenterVertically) {
                SectionTitle(R.string.nav_tasks)
                if (tasks != null && !state.tasksFailed && tasks.activeCount > 0) {
                    Badge(modifier = Modifier.padding(start = 8.dp).testTag("home:tasks:badge")) {
                        Text(HomeProjection.countLabel(tasks.activeCount, HomeProjection.TASK_PAGE_LIMIT))
                    }
                }
            }
        }
        if (state.tasksFailed) {
            item(key = "tasks:error") { GroupCard { RouteError("home:tasks", retry = null) } }
        }
        if (tasks != null && tasks.rows.isEmpty() && !state.tasksFailed) {
            item(key = "tasks:empty") {
                GroupCard {
                    ListItem(
                        headlineContent = { Text(stringResource(R.string.tasks_empty)) },
                        colors = transparent,
                        modifier = Modifier.testTag("home:tasks:empty"),
                    )
                }
            }
        } else if (!tasks?.rows.isNullOrEmpty()) {
            item(key = "tasks") {
                GroupCard {
                    tasks.rows.forEach { task -> TaskRow(task, transparent) { openTask(task.taskId) } }
                }
            }
        }
    }
}

@Composable
private fun StatusCard(clientState: ClientState, usability: HomeUsability, open: () -> Unit) {
    val status = runtimeStatus(clientState, usability)
    val colors = MaterialTheme.colorScheme
    Card(
        onClick = open,
        colors = CardDefaults.cardColors(
            containerColor = when (status.tone) {
                StatusTone.Ready -> colors.primaryContainer
                StatusTone.Pending -> colors.secondaryContainer
                StatusTone.Failed -> colors.errorContainer
            },
        ),
        modifier = Modifier.fillMaxWidth().testTag("home:status"),
    ) {
        Row(Modifier.padding(20.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(status.icon), contentDescription = null, modifier = Modifier.size(32.dp))
            Column(Modifier.padding(start = 16.dp)) {
                Text(stringResource(R.string.home_status_title), style = MaterialTheme.typography.labelLarge)
                Text(stringResource(status.label), style = MaterialTheme.typography.titleLarge)
                (clientState as? ClientState.Unavailable)?.reason?.let { reason ->
                    Text(stringResource(ReasonText.resource(reason)), style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }
}

@Composable
private fun StrandedExecutionsCard(clearing: Boolean, error: String?, clear: () -> Unit) {
    var confirming by remember { mutableStateOf(false) }
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
        modifier = Modifier.fillMaxWidth().testTag("home:stranded"),
    ) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(stringResource(R.string.stranded_title), style = MaterialTheme.typography.titleMedium)
            Text(stringResource(R.string.stranded_body), style = MaterialTheme.typography.bodyMedium)
            error?.let {
                Text(
                    stringResource(R.string.stranded_failed, it),
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.testTag("home:stranded:error"),
                )
            }
            Button(
                onClick = { confirming = true },
                enabled = !clearing,
                modifier = Modifier.align(Alignment.End).testTag("home:stranded:clear"),
            ) { Text(stringResource(R.string.stranded_action)) }
        }
    }
    if (confirming) {
        AlertDialog(
            onDismissRequest = { confirming = false },
            title = { Text(stringResource(R.string.stranded_confirm_title)) },
            text = { Text(stringResource(R.string.stranded_confirm_body)) },
            confirmButton = {
                TextButton(onClick = { confirming = false; clear() }, modifier = Modifier.testTag("home:stranded:confirm")) {
                    Text(stringResource(R.string.action_confirm))
                }
            },
            dismissButton = { TextButton(onClick = { confirming = false }) { Text(stringResource(R.string.action_cancel)) } },
        )
    }
}

@Composable
private fun StrandedReadErrorCard(retry: () -> Unit) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
        modifier = Modifier.fillMaxWidth().testTag("home:stranded:read-error"),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(20.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(stringResource(R.string.state_error), style = MaterialTheme.typography.bodyMedium)
            TextButton(onClick = retry) { Text(stringResource(R.string.action_retry)) }
        }
    }
}

private const val HOME_POLL_MILLIS = 5_000L
/** While Home has read nothing yet, the Runtime is most likely still starting. */
private const val HOME_STARTUP_POLL_MILLIS = 1_000L
private const val HOME_STARTUP_GRACE_MILLIS = 30_000L

@Composable
private fun SectionTitle(@StringRes title: Int) {
    Text(
        stringResource(title),
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 4.dp, bottom = 8.dp),
    )
}


private enum class StatusTone { Ready, Pending, Failed }

private data class RuntimeStatus(@StringRes val label: Int, @DrawableRes val icon: Int, val tone: StatusTone)

private fun runtimeStatus(clientState: ClientState, usability: HomeUsability): RuntimeStatus = when (clientState) {
    is ClientState.Available -> when (clientState.snapshot.readiness) {
        RuntimeReadiness.Ready -> when (usability) {
            HomeUsability.Usable -> RuntimeStatus(R.string.home_state_usable, R.drawable.ic_status_success, StatusTone.Ready)
            HomeUsability.WaitingForAgent ->
                RuntimeStatus(R.string.home_state_waiting, R.drawable.ic_status_schedule, StatusTone.Pending)
            HomeUsability.NoAgentConnected ->
                RuntimeStatus(R.string.home_state_no_agent, R.drawable.ic_status_unknown, StatusTone.Pending)
            HomeUsability.NeedsAttention ->
                RuntimeStatus(R.string.home_attention, R.drawable.ic_status_error, StatusTone.Pending)
            HomeUsability.Checking ->
                RuntimeStatus(R.string.capabilities_checking, R.drawable.ic_status_schedule, StatusTone.Pending)
        }
        RuntimeReadiness.Initializing -> RuntimeStatus(R.string.state_starting, R.drawable.ic_status_schedule, StatusTone.Pending)
        RuntimeReadiness.Unavailable -> RuntimeStatus(R.string.state_unavailable, R.drawable.ic_status_error, StatusTone.Failed)
    }
    ClientState.Connecting, ClientState.Disconnected ->
        RuntimeStatus(R.string.state_starting, R.drawable.ic_status_schedule, StatusTone.Pending)
    is ClientState.Unavailable -> RuntimeStatus(R.string.state_unavailable, R.drawable.ic_status_error, StatusTone.Failed)
}

/** The launcher icon, so Home carries the App's own mark beside its name. */
@Composable
private fun AppIcon(modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val icon = remember { context.packageManager.getApplicationIcon(context.packageName).toBitmap().asImageBitmap() }
    Image(icon, contentDescription = null, modifier = modifier)
}
