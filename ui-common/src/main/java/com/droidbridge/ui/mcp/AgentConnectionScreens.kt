package com.droidbridge.ui.mcp

import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.RowTone
import com.droidbridge.ui.common.RowChevron
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.ui.unit.dp
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.droidbridge.ui.R
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.product.home.AgentConnections
import com.droidbridge.ui.product.home.ConnectedAgent
import com.droidbridge.ui.product.home.ConnectionUse
import com.droidbridge.ui.product.home.HomeProjection
import com.droidbridge.ui.product.mcp.McpSettingsView
import com.droidbridge.ui.settings.BackButton
import com.droidbridge.ui.common.KeepCurrent

/**
 * The parent level of the agent connection: Local MCP and the ChatGPT tunnel are peers under this one
 * entry, and a later way is one more row here. Home and Settings both open this same page.
 */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun AgentConnectionRoute(
    viewModel: McpViewModel,
    openMcp: () -> Unit,
    openTunnel: () -> Unit,
    openRemote: (() -> Unit)? = null,
    back: () -> Unit,
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val settings = state.settings
    // Each way is read on its own; one that could not be read says nothing about the others.
    val mcpLabel = if (state.unread) R.string.state_error else settings?.let { mcpStateLabel(it) }
    val tunnelLabel = if (state.tunnelFailed) R.string.state_error else state.tunnelSettings?.let(::tunnelStatusLabel)
    val remoteLabel = if (state.remoteFailed) R.string.state_error else state.remoteSettings?.let(::remoteStateLabel)
    Scaffold(
        modifier = Modifier.testTag("route:AgentConnections"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.agent_connection_title)) },
                navigationIcon = { BackButton("route:AgentConnections", back) },
            )
        },
    ) { padding ->
        LazyColumn(modifier = Modifier.fillMaxSize().padding(padding), contentPadding = PaddingValues(16.dp)) {
            item { GroupCard {
                if (state.unread || state.tunnelFailed || state.remoteFailed) {
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.state_error)) },
                        leadingContent = { RowIcon(R.drawable.ic_status_error, RowTone.Error) },
                        trailingContent = {
                            Button(onClick = viewModel::refresh, modifier = Modifier.testTag("agent:retry")) {
                                Text(stringResource(R.string.action_retry))
                            }
                        },
                        modifier = Modifier.testTag("agent:state"),
                    )
                }
                if (openRemote != null) {
                    WayRow(R.string.agent_remote_access, R.drawable.ic_language, remoteLabel, "agent:remote", openRemote)
                }
                WayRow(R.string.mcp_chatgpt_connection, R.drawable.ic_cloud, tunnelLabel, "agent:chatgpt", openTunnel)
                WayRow(R.string.home_mcp, R.drawable.ic_lan, mcpLabel, "agent:local_mcp", openMcp)
            } }
        }
    }
    KeepCurrent { viewModel.poll() }
}

/** One connection way: its own name, the state its owner reports, and its own page. */
@Composable
private fun WayRow(@StringRes title: Int, @DrawableRes icon: Int, @StringRes state: Int?, tag: String, open: () -> Unit) {
    val label = state
    GroupItem(
        headlineContent = { Text(stringResource(title)) },
        supportingContent = if (label != null) ({ Text(stringResource(label)) }) else null,
        leadingContent = { RowIcon(icon) },
        trailingContent = { RowChevron() },
        modifier = Modifier.clickable(onClick = open).testTag(tag),
    )
}

@StringRes
internal fun mcpStateLabel(settings: McpSettingsView): Int = when (HomeProjection.use(settings)) {
    ConnectionUse.Off -> R.string.mcp_state_off
    ConnectionUse.Waiting, ConnectionUse.InUse -> R.string.mcp_state_running
    ConnectionUse.Paused -> R.string.home_state_paused
    else -> R.string.mcp_state_enabled_not_running
}

@Composable
private fun agentNames(agents: List<ConnectedAgent>): String = android.icu.text.ListFormatter.getInstance().format(
    agents.map { agent ->
        stringResource(
            when (agent) {
                ConnectedAgent.LocalMcp -> R.string.home_mcp
                ConnectedAgent.ChatGpt -> R.string.agent_name_chatgpt
                ConnectedAgent.RemoteAccess -> R.string.agent_name_remote
            },
        )
    },
)

/**
 * "远程连接和ChatGPT 已连接": every connected agent, joined the way the locale lists names. What is
 * blocked is always named; what only waits or starts gives way to an agent that is connected.
 */
@Composable
internal fun agentConnectionLabel(agents: AgentConnections): String {
    val told = listOf(
        ConnectionUse.InUse to R.string.agent_connected,
        ConnectionUse.Blocked to R.string.agent_blocked,
    ) + if (ConnectionUse.InUse in agents) emptyList() else listOf(
        ConnectionUse.Waiting to R.string.agent_waiting,
        ConnectionUse.Starting to R.string.agent_starting,
    )
    val parts = told.filter { (use, _) -> use in agents }
        .map { (use, label) -> stringResource(label, agentNames(agents.those(use))) }
    return when {
        parts.isNotEmpty() -> parts.joinToString(" · ")
        ConnectionUse.Paused in agents -> stringResource(R.string.home_state_paused)
        ConnectionUse.Unread in agents -> stringResource(R.string.state_error)
        else -> stringResource(R.string.agent_connection_idle)
    }
}
