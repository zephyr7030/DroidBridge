package com.droidbridge.ui.home

import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.GroupShape
import com.droidbridge.ui.common.SectionTitle
import com.droidbridge.ui.common.RowChevron
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.foundation.layout.heightIn
import com.droidbridge.ui.common.TabTopBar
import com.droidbridge.ui.product.home.AgentConnections
import com.droidbridge.ui.product.home.ConnectionUse
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.AppIcon
import com.droidbridge.ui.common.StatusCardItem
import com.droidbridge.ui.common.StatusIconSize
import com.droidbridge.ui.common.setupSummary
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.Crossfade
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LocalContentColor
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.graphicsLayer
import androidx.annotation.StringRes
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.clickable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.selection.toggleable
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
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.viewModelScope
import androidx.compose.material3.Badge
import androidx.navigation3.runtime.NavKey
import com.droidbridge.ui.R
import com.droidbridge.ui.client.CapabilityRow
import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.client.RuntimeReadiness
import com.droidbridge.ui.product.automation.AutomationRepository
import com.droidbridge.ui.product.home.HomeProjection
import com.droidbridge.ui.product.home.HomeStatus
import com.droidbridge.ui.product.mcp.McpSettingsReplies
import com.droidbridge.ui.product.mcp.McpSettingsView
import com.droidbridge.ui.product.mcp.RemoteReplies
import com.droidbridge.ui.product.mcp.RemoteSettings
import com.droidbridge.ui.product.mcp.TunnelSettingsReplies
import com.droidbridge.ui.product.mcp.TunnelSettingsView
import com.droidbridge.ui.product.runtime.PublicResult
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
import com.droidbridge.ui.product.activity.ActivityFeed
import com.droidbridge.ui.product.activity.ActivityFeedReader
import com.droidbridge.ui.activity.feedRows
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.rememberPageListState
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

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
    val feed: ActivityFeed? = null,
    val feedFailed: Boolean = false,
    val refreshing: Boolean = false,
    /** Executions a lost instance left running, when that authority has answered. */
    val strandedExecutions: Int? = null,
    val strandedReadFailed: Boolean = false,
    val clearingStranded: Boolean = false,
    /** The error token of the last clear that did not succeed. */
    val strandedClearError: String? = null,
    /** What the user last chose, or what was last read. */
    val paused: Boolean = false,
    val pauseFailed: Boolean = false,
    /** Read only while no connection is on, when it decides with what runs whether there is anything to pause. */
    val automationEnabled: Boolean = false,
) {
    val pausable: Boolean get() = paused || connectionEnabled || automationEnabled || (feed?.activeCount ?: 0) > 0

    /** Home has something to show once any connection or the feed has been read. */
    val loaded: Boolean get() = mcp != null || tunnel != null || remote != null || feed != null
    val loadFailed: Boolean get() = !loaded && mcpFailed && feedFailed

    /** Whether any connection is switched on, as last read. */
    val connectionEnabled: Boolean
        get() = tunnel?.enabled == true || remote?.enabled == true || mcp?.enabled == true
}

/**
 * How far each connection got, once Home has read anything; Home and Settings both show it. Only a
 * remote connection knows its agents; the other two know one by its call since they started. One read
 * before the user paused or went on is told as what it becomes.
 */
fun HomeUiState.agentConnections(): AgentConnections? = if (!loaded) null else AgentConnections(
    remote = now(remote?.takeUnless { remoteFailed }?.let(HomeProjection::use)),
    tunnel = now(tunnel?.takeUnless { tunnelFailed }?.let(HomeProjection::use)),
    mcp = now(mcp?.takeUnless { mcpFailed }?.let(HomeProjection::use)),
)

private fun HomeUiState.now(read: ConnectionUse?): ConnectionUse = when {
    read == null -> ConnectionUse.Unread
    read == ConnectionUse.Off -> read
    paused -> ConnectionUse.Paused
    read == ConnectionUse.Paused -> ConnectionUse.Starting
    else -> read
}

class HomeViewModel(
    private val client: RuntimeConnection,
    private val feedReader: ActivityFeedReader,
    private val automations: AutomationRepository,
) : ViewModel() {
    private val requests = Mutex()
    private val feedRequests = Mutex()
    private val pauseRequests = Mutex()
    private var pauseTaps = 0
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

    suspend fun pollFeed() = feedRequests.readIfFree {
        val read = feedReader.read()
        mutableState.update { it.copy(feed = read.feed, feedFailed = read.failed) }
    }

    /** Shown at once: the page must not wait for the connections to stop or start. */
    fun setPaused(paused: Boolean) {
        pauseTaps++
        mutableState.update { it.copy(paused = paused, pauseFailed = false) }
        viewModelScope.launch {
            // Not behind the reads, which wait for every connection.
            val committed = pauseRequests.withLock {
                // Tapped again before this one had its turn.
                if (mutableState.value.paused != paused) return@launch
                answer { client.setPause(paused) }?.let(::pausedIn)
            }
            if (committed != paused) {
                mutableState.update { if (it.paused == paused) it.copy(paused = !paused) else it }
            }
            requests.withLock { read() }
            // An answer that did not come may still have been carried out.
            if (committed != paused) mutableState.update { it.copy(pauseFailed = it.paused != paused) }
        }
    }

    private suspend fun read() = coroutineScope {
        val taps = pauseTaps.takeUnless { pauseRequests.isLocked }
        val pause = async { answer { client.pause() }?.let(::pausedIn) }
        val mcp = async { answer { client.mcpSettings() }?.let(McpSettingsReplies::settings) }
        val tunnel = async { answer { client.tunnelSettings() }?.let(TunnelSettingsReplies::settings) }
        val remote = async { answer { client.remoteSettings() }?.let(RemoteReplies::parse)?.first }
        // The App answers a store it could not read with a negative count.
        val stranded = async { answer { client.strandedExecutions() }?.takeIf { it >= 0 } }
        val mcpSettings = mcp.await()
        val tunnelSettings = tunnel.await()
        val remoteSettings = remote.await()
        val strandedExecutions = stranded.await()
        // Each connection tells of the pause as well.
        val paused = pause.await() ?: true.takeIf {
            listOfNotNull(
                mcpSettings?.let(HomeProjection::use),
                tunnelSettings?.let(HomeProjection::use),
                remoteSettings?.let(HomeProjection::use),
            ).any { it == ConnectionUse.Paused }
        }
        val connected = listOf(mcpSettings?.enabled, tunnelSettings?.enabled, remoteSettings?.enabled).any { it == true }
        val automationEnabled = if (connected || paused == true) null else {
            (answer { automations.list() } as? PublicResult.Success)?.value?.any { it.enabled }
        }
        mutableState.update { current ->
            current.copy(
                mcp = mcpSettings ?: current.mcp,
                mcpFailed = mcpSettings == null,
                tunnel = tunnelSettings ?: current.tunnel,
                tunnelFailed = tunnelSettings == null,
                remote = remoteSettings ?: current.remote,
                remoteFailed = remoteSettings == null,
                strandedExecutions = strandedExecutions ?: current.strandedExecutions,
                strandedReadFailed = strandedExecutions == null,
                // The user may have tapped while this was read.
                paused = paused?.takeIf { pauseTaps == taps } ?: current.paused,
                automationEnabled = automationEnabled ?: current.automationEnabled,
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

/** Null for `{error}` and any other reply that does not say it. */
internal fun pausedIn(reply: String): Boolean? = runCatching {
    (Json.parseToJsonElement(reply) as? JsonObject)?.get("paused")?.jsonPrimitive?.booleanOrNull
}.getOrNull()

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
                viewModel.refresh(quiet = true)
                // A Runtime that is still starting answers nothing yet, so the first read is
                // retried quickly and the page settles as soon as the Runtime is up.
                delay(if (viewModel.state.value.loaded) HOME_POLL_MILLIS else HOME_STARTUP_POLL_MILLIS)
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
    openRow: (NavKey) -> Unit,
    open: (HomeDestination) -> Unit,
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    KeepHomeCurrent(viewModel)
    KeepCurrent { viewModel.pollFeed() }
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    // A Runtime that has not started yet reports itself unavailable, which is indistinguishable
    // from one that cannot start until this grace passes; until then Home reads as loading.
    var startupGracePassed by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(HOME_STARTUP_GRACE_MILLIS)
        startupGracePassed = true
    }
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection).testTag("route:Home"),
        topBar = {
            TabTopBar(
                scroll = scroll,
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
                        { viewModel.refresh() }, viewModel::setPaused, openRow,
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
    setPaused: (Boolean) -> Unit,
    openRow: (NavKey) -> Unit,
) {
    val snapshot = (clientState as? ClientState.Available)?.snapshot
    val slot = newerVersionAvailable?.let { HomeProjection.updateSlot(snapshot?.compatibility.orEmpty(), it) }
    val agents = requireNotNull(state.agentConnections())
    var folded by remember { mutableStateOf(state.paused) }
    LaunchedEffect(state.paused) {
        delay(FOLD_MILLIS)
        folded = state.paused
    }
    val folding = folded != state.paused
    LazyColumn(
        state = rememberPageListState(),
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp),
    ) {
        item(key = "status") {
            StatusCard(
                clientState,
                HomeProjection.status(clientState, agents, attention.size, checking, state.paused),
                setPaused.takeIf { state.pausable && snapshot?.readiness == RuntimeReadiness.Ready },
                state.pauseFailed,
                open,
            ) {
                attention.forEach { row ->
                    CapabilityListItem(row, refreshing = false, inStatusCard = true) { onCapabilityAction(row) }
                }
                StatusRow(
                    title = R.string.capabilities_title,
                    // The rows above already say what is left.
                    state = if (attention.isEmpty()) setupSummary(remaining, checking) else null,
                    icon = R.drawable.ic_verified_user,
                    tag = "home:capabilities",
                ) { open(HomeDestination.Capabilities) }
                StatusRow(
                    title = R.string.agent_connection_title,
                    state = agentConnectionLabel(agents),
                    icon = R.drawable.ic_smart_toy,
                    tag = "home:agent",
                ) { open(HomeDestination.AgentConnections) }
                if (slot?.visible == true) {
                    StatusRow(
                        title = R.string.home_updates,
                        state = if (slot.newerVersionAvailable) stringResource(R.string.settings_updates_available) else null,
                        icon = R.drawable.ic_system_update,
                        tag = "home:updates",
                    ) { open(HomeDestination.Updates) }
                }
            }
        }
        // Only while the Runtime is not ready: a live Runtime settles its own executions.
        if ((state.strandedExecutions ?: 0) > 0 && snapshot?.readiness != RuntimeReadiness.Ready) {
            item(key = "stranded") {
                Box(Modifier.padding(top = 16.dp)) {
                    StrandedExecutionsCard(state.clearingStranded, state.strandedClearError, clearStranded)
                }
            }
        }
        if (state.strandedReadFailed && snapshot?.readiness != RuntimeReadiness.Ready) {
            item(key = "stranded:error") { Box(Modifier.padding(top = 16.dp)) { StrandedReadErrorCard(refreshStranded) } }
        }
        val feed = state.feed
        item(key = "feed") {
            Row(Modifier.padding(top = 16.dp)) {
                SectionTitle(R.string.home_feed_title)
                if (feed != null && !state.feedFailed && feed.activeCount > 0) {
                    Badge(modifier = Modifier.padding(start = 8.dp).testTag("home:feed:badge")) {
                        Text(HomeProjection.countLabel(feed.activeCount, ActivityFeed.TASK_PAGE_LIMIT))
                    }
                }
            }
        }
        if (state.feedFailed) {
            item(key = "feed:error") {
                GroupCard(Modifier.padding(bottom = 16.dp)) { RouteError("home:feed", retry = null) }
            }
        } else if (feed != null && feed.rows.isEmpty()) {
            item(key = "feed:empty") {
                GroupCard {
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.activity_empty)) },
                        modifier = Modifier.testTag("home:feed:empty"),
                    )
                }
            }
        }
        feedRows(feed?.rows.orEmpty(), openRow, attached = folding)
    }
}

/**
 * Every state of this phone in one card: what they come to at the top, then each one as a row. A tap
 * on the top pauses agents and Automations; then only the top is left, with a switch to go on with.
 */
@Composable
private fun StatusCard(
    clientState: ClientState,
    homeStatus: HomeStatus,
    /** Null while there is nothing to pause. */
    setPaused: ((Boolean) -> Unit)?,
    pauseFailed: Boolean,
    open: (HomeDestination) -> Unit,
    rows: @Composable ColumnScope.() -> Unit,
) {
    val status = statusLook(homeStatus)
    val colors = MaterialTheme.colorScheme
    val container = animateColorAsState(
        when (status.tone) {
            StatusTone.Ready -> colors.primary
            StatusTone.Pending -> colors.secondaryContainer
            StatusTone.Failed -> colors.errorContainer
            StatusTone.Paused -> colors.surfaceContainerHighest
        },
        tween(STATUS_COLOR_MILLIS),
        label = "status container",
    )
    val content by animateColorAsState(
        when (status.tone) {
            StatusTone.Ready -> colors.onPrimary
            StatusTone.Pending -> colors.onSecondaryContainer
            StatusTone.Failed -> colors.onErrorContainer
            StatusTone.Paused -> colors.onSurface
        },
        // Quick and in the middle: a slow change would pass through the container's own shade.
        tween(STATUS_COLOR_MILLIS / 5, delayMillis = STATUS_COLOR_MILLIS / 4),
        label = "status content",
    )
    // The rows lead to what they state; only a Runtime that does not run has no row of its own.
    val failed = status.tone == StatusTone.Failed
    val paused = homeStatus == HomeStatus.Paused
    val presses = remember { MutableInteractionSource() }
    val pressed by presses.collectIsPressedAsState()
    val scale = animateFloatAsState(
        if (pressed && setPaused != null) 0.98f else 1f,
        spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessMediumLow),
        label = "status press",
    )
    val haptics = LocalHapticFeedback.current
    val tapLabel = stringResource(if (paused) R.string.home_resume else R.string.home_pause)
    Card(
        shape = MaterialTheme.shapes.extraLarge,
        colors = CardDefaults.cardColors(containerColor = Color.Transparent, contentColor = content),
        // The color and the press are only drawn, so their frames lay out nothing.
        modifier = Modifier.fillMaxWidth()
            .graphicsLayer { scaleX = scale.value; scaleY = scale.value }
            .clip(MaterialTheme.shapes.extraLarge)
            .drawBehind { drawRect(container.value) }
            // The whole card answers the press, and not only the part that takes it.
            .indication(presses, LocalIndication.current),
    ) {
        Row(
            Modifier.fillMaxWidth()
                .then(
                    if (setPaused != null) {
                        Modifier.semantics { onClick(tapLabel, null) }
                            .toggleable(
                                value = !paused,
                                interactionSource = presses,
                                indication = null,
                                role = Role.Switch,
                            ) { working ->
                                haptics.performHapticFeedback(
                                    if (working) HapticFeedbackType.ToggleOn else HapticFeedbackType.ToggleOff,
                                )
                                setPaused(!working)
                            }
                    } else {
                        Modifier.clickable(enabled = failed) { open(HomeDestination.Diagnostics) }
                    },
                )
                .testTag("home:status")
                .heightIn(min = 112.dp).padding(horizontal = 16.dp, vertical = 20.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StatusIcon(status)
            Column(Modifier.weight(1f).padding(start = 16.dp)) {
                AnimatedContent(status.label, transitionSpec = { StatusTextTransition }, label = "status") {
                    Text(stringResource(it), style = MaterialTheme.typography.headlineSmall)
                }
                (clientState as? ClientState.Unavailable)?.reason?.let { reason ->
                    Text(stringResource(ReasonText.resource(reason)), style = MaterialTheme.typography.bodyMedium)
                }
                if (pauseFailed) {
                    Text(
                        stringResource(R.string.home_pause_failed),
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.testTag("home:pause_failed"),
                    )
                }
            }
            if (failed) RowChevron()
            AnimatedVisibility(
                visible = paused && setPaused != null,
                enter = SwitchEnters,
                // It is seen to turn on before it goes.
                exit = SwitchLeaves,
                label = "status switch",
            ) {
                StatusSwitch(on = !paused, ground = colors.surfaceContainerHighest, accent = content)
            }
        }
        // While everything rests, what each part needs does not matter.
        AnimatedVisibility(visible = !paused, enter = RowsUnfold, exit = RowsFold, label = "status rows") {
            Column {
                HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = content.copy(alpha = 0.16f))
                Column(Modifier.animateContentSize().padding(vertical = 8.dp), content = rows)
            }
        }
    }
}

/** One state in the [StatusCard]; the row opens the page that owns it. */
@Composable
private fun StatusRow(@StringRes title: Int, state: String?, @DrawableRes icon: Int, tag: String, open: () -> Unit) {
    StatusCardItem(
        headlineContent = { Text(stringResource(title)) },
        supportingContent = state?.let { current ->
            // Only faded: a line that moves gives the row a second baseline, and with it another height.
            { Crossfade(current, label = tag) { Text(it) } }
        },
        leadingContent = { Icon(painterResource(icon), contentDescription = null) },
        trailingContent = { RowChevron() },
        modifier = Modifier.clickable(onClick = open).testTag(tag),
    )
}

/** Only shows the state; the block it stands in takes the tap. Material's own colors would jump. */
@Composable
private fun StatusSwitch(on: Boolean, ground: Color, accent: Color) {
    val outline = MaterialTheme.colorScheme.outline
    val track by animateColorAsState(if (on) accent else ground, tween(STATUS_COLOR_MILLIS / 2), label = "switch track")
    val edge by animateColorAsState(if (on) accent else outline, tween(STATUS_COLOR_MILLIS / 2), label = "switch edge")
    val thumb by animateColorAsState(if (on) ground else outline, tween(STATUS_COLOR_MILLIS / 2), label = "switch thumb")
    Switch(
        checked = on,
        onCheckedChange = null,
        colors = SwitchDefaults.colors(
            checkedThumbColor = thumb,
            checkedTrackColor = track,
            checkedBorderColor = edge,
            uncheckedThumbColor = thumb,
            uncheckedTrackColor = track,
            uncheckedBorderColor = edge,
        ),
        modifier = Modifier.testTag("home:switch"),
    )
}

/** The status icon on a scalloped disc, which turns while the state is still being worked out. */
@Composable
private fun StatusIcon(status: StatusLook) {
    val turn = remember { Animatable(0f) }
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(status.working, owner) {
        if (!status.working) return@LaunchedEffect
        // Only in front: Home stays built beside another tab, where nobody sees it turn.
        owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            turn.animateTo(turn.value + 360f, infiniteRepeatable(tween(STATUS_TURN_MILLIS, easing = LinearEasing)))
        }
    }
    val depth by animateFloatAsState(
        if (status.working || status.tone == StatusTone.Ready) 0.07f else 0f,
        spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessLow),
        label = "status disc",
    )
    val disc = LocalContentColor.current.copy(alpha = 0.16f)
    Box(Modifier.size(StatusIconSize), contentAlignment = Alignment.Center) {
        Box(
            Modifier.fillMaxSize().graphicsLayer { rotationZ = turn.value }.drawWithCache {
                val shape = scallop(size, depth)
                onDrawBehind { drawPath(shape, disc) }
            },
        )
        AnimatedContent(
            status.icon,
            transitionSpec = {
                (fadeIn() + scaleIn(spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessMediumLow), initialScale = 0.4f))
                    .togetherWith(fadeOut() + scaleOut())
            },
            label = "status icon",
        ) { Icon(painterResource(it), contentDescription = null, modifier = Modifier.size(32.dp)) }
    }
}

/** A disc whose edge waves inwards by [depth] of its radius; at zero it is a circle. */
private fun scallop(size: Size, depth: Float): Path = Path().apply {
    val radius = size.minDimension / 2
    repeat(SCALLOP_POINTS) { point ->
        val angle = 2 * PI.toFloat() * point / SCALLOP_POINTS
        val reach = radius * (1 - depth + depth * cos(SCALLOP_WAVES * angle))
        val x = size.width / 2 + reach * cos(angle)
        val y = size.height / 2 + reach * sin(angle)
        if (point == 0) moveTo(x, y) else lineTo(x, y)
    }
    close()
}

private val SwitchEnters = fadeIn(tween(200, delayMillis = 80)) +
    slideInHorizontally(spring(Spring.DampingRatioLowBouncy, Spring.StiffnessMediumLow)) { it / 2 } +
    scaleIn(spring(Spring.DampingRatioLowBouncy, Spring.StiffnessMediumLow), initialScale = 0.7f)
private val SwitchLeaves = fadeOut(tween(180, delayMillis = 180)) +
    slideOutHorizontally(tween(180, delayMillis = 180)) { it / 2 }

private val RowsUnfold = fadeIn(tween(220, delayMillis = 90)) +
    expandVertically(spring(stiffness = Spring.StiffnessMediumLow), expandFrom = Alignment.Top)
private val RowsFold = fadeOut(tween(140)) +
    shrinkVertically(spring(stiffness = Spring.StiffnessMediumLow), shrinkTowards = Alignment.Top)

private val StatusTextTransition = ContentTransform(
    targetContentEnter = fadeIn(tween(220, delayMillis = 90)) + slideInVertically { it / 3 },
    initialContentExit = fadeOut(tween(90)),
    sizeTransform = SizeTransform(clip = false),
)

@Composable
private fun StrandedExecutionsCard(clearing: Boolean, error: String?, clear: () -> Unit) {
    var confirming by remember { mutableStateOf(false) }
    Card(
        shape = GroupShape,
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
        shape = GroupShape,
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

private const val STATUS_COLOR_MILLIS = 400
/** Longer than the spring that folds the rows of the status card takes to rest. */
private const val FOLD_MILLIS = 800L
private const val STATUS_TURN_MILLIS = 8_000
private const val SCALLOP_WAVES = 9
private const val SCALLOP_POINTS = 180
private const val HOME_POLL_MILLIS = 5_000L
/** While Home has read nothing yet, the Runtime is most likely still starting. */
private const val HOME_STARTUP_POLL_MILLIS = 1_000L
private const val HOME_STARTUP_GRACE_MILLIS = 30_000L


private enum class StatusTone { Ready, Pending, Failed, Paused }

private data class StatusLook(
    @StringRes val label: Int,
    @DrawableRes val icon: Int,
    val tone: StatusTone,
    /** Whether this state settles by itself. */
    val working: Boolean = false,
)

private fun statusLook(status: HomeStatus): StatusLook = when (status) {
    HomeStatus.Unavailable -> StatusLook(R.string.state_unavailable, R.drawable.ic_status_error, StatusTone.Failed)
    HomeStatus.Starting -> working(R.string.state_starting)
    HomeStatus.Paused -> StatusLook(R.string.home_state_paused, R.drawable.ic_pause, StatusTone.Paused)
    HomeStatus.NeedsAttention -> StatusLook(R.string.home_attention, R.drawable.ic_status_error, StatusTone.Pending)
    HomeStatus.Checking -> working(R.string.capabilities_checking)
    HomeStatus.Usable -> StatusLook(R.string.home_state_usable, R.drawable.ic_status_success, StatusTone.Ready)
    HomeStatus.WaitingForAgent -> StatusLook(R.string.home_state_waiting, R.drawable.ic_status_schedule, StatusTone.Pending)
    HomeStatus.Connecting -> working(R.string.tunnel_state_connecting)
    HomeStatus.NoAgentConnected -> StatusLook(R.string.home_state_no_agent, R.drawable.ic_link, StatusTone.Pending)
}

private fun working(@StringRes label: Int) =
    StatusLook(label, R.drawable.ic_status_schedule, StatusTone.Pending, working = true)
