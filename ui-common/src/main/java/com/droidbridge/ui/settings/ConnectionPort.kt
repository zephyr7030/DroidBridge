package com.droidbridge.ui.settings

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.answer
import com.droidbridge.ui.common.readIfFree
import com.droidbridge.ui.product.mcp.MCP_PORT_IN_USE
import com.droidbridge.ui.product.mcp.McpSettingsReplies
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_CLOUDFLARE
import com.droidbridge.ui.product.mcp.RemoteReplies
import com.droidbridge.ui.product.mcp.RemoteSettings
import com.droidbridge.ui.product.mcp.chosenPort
import com.droidbridge.ui.product.mcp.endpointPort
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

data class ConnectionPortUiState(
    val port: Int? = null,
    /** The last read got no answer. */
    val unread: Boolean = false,
    /** What the user has to change outside this phone for remote access to follow the port. */
    @param:StringRes val remoteTarget: Int? = null,
    val choosing: Boolean = false,
    val saving: Boolean = false,
    /** Why the chosen port was not taken: the host's code, or empty when it gave no answer. */
    val refusal: String? = null,
)

/** The port on this phone that Local MCP and remote access share. */
class ConnectionPortViewModel(private val connection: RuntimeConnection) : ViewModel() {
    private val requests = Mutex()

    /** Counts what the user did in the dialog, so that an answer is told only to the port it is for. */
    private var edits = 0
    private val mutableState = MutableStateFlow(ConnectionPortUiState())
    val state: StateFlow<ConnectionPortUiState> = mutableState.asStateFlow()

    suspend fun poll() = requests.readIfFree {
        val port = answer { connection.mcpSettings() }?.let(McpSettingsReplies::settings)?.let { endpointPort(it.endpoint) }
        val remote = answer { connection.remoteSettings() }?.let(RemoteReplies::parse)?.first
        mutableState.update {
            it.copy(
                port = port ?: it.port,
                unread = port == null,
                remoteTarget = if (remote == null) it.remoteTarget else remoteTarget(remote),
            )
        }
    }

    private fun remoteTarget(settings: RemoteSettings): Int? = when {
        // Tailscale runs in this App and is given the new port.
        !settings.configured || settings.isTailscale -> null
        settings.transport == REMOTE_TRANSPORT_CLOUDFLARE -> R.string.remote_route_target
        else -> R.string.remote_external_target
    }

    fun choose() = edit { it.copy(choosing = true, refusal = null) }

    fun dismiss() = edit { it.copy(choosing = false) }

    fun edited() = edit { it.copy(refusal = null) }

    private fun edit(change: (ConnectionPortUiState) -> ConnectionPortUiState) {
        edits++
        mutableState.update(change)
    }

    /** Moves the port, which restarts every connection; the dialog stays open when it is refused. */
    fun save(port: Int) {
        mutableState.update { it.copy(saving = true, refusal = null) }
        val saved = edits
        viewModelScope.launch {
            requests.withLock {
                val reply = answer { connection.setMcpPort(port) }
                val moved = reply?.let(McpSettingsReplies::settings)?.let { endpointPort(it.endpoint) }
                mutableState.update {
                    val current = edits == saved
                    if (moved != null) {
                        it.copy(port = moved, unread = false, choosing = it.choosing && !current, saving = false)
                    } else {
                        val refusal = reply?.let(McpSettingsReplies::errorCode).orEmpty()
                        it.copy(saving = false, refusal = if (current) refusal else it.refusal)
                    }
                }
            }
        }
    }
}

@Composable
internal fun ConnectionPortItem(viewModel: ConnectionPortViewModel) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    KeepCurrent(viewModel) { viewModel.poll() }
    Link(
        R.string.settings_port,
        R.drawable.ic_lan,
        "settings:port",
        when {
            state.unread -> stringResource(R.string.state_unavailable)
            else -> state.port?.toString() ?: stringResource(R.string.capabilities_checking)
        },
        enabled = state.port != null && !state.unread,
        action = viewModel::choose,
    )
    if (state.choosing) PortDialog(state, viewModel)
}

@Composable
private fun PortDialog(state: ConnectionPortUiState, viewModel: ConnectionPortViewModel) {
    var typed by rememberSaveable { mutableStateOf(state.port?.toString().orEmpty()) }
    val port = chosenPort(typed)
    AlertDialog(
        onDismissRequest = viewModel::dismiss,
        title = { Text(stringResource(R.string.settings_port)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(
                    value = typed,
                    onValueChange = {
                        // One that is no port is not turned into another one.
                        if (it.length <= 5 && it.all(Char::isDigit)) {
                            typed = it
                            viewModel.edited()
                        }
                    },
                    supportingText = {
                        Text(
                            when (state.refusal) {
                                null -> "1024–65535"
                                MCP_PORT_IN_USE -> stringResource(R.string.settings_port_in_use)
                                else -> stringResource(R.string.remote_error_io)
                            },
                        )
                    },
                    isError = state.refusal != null || port == null,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth().testTag("settings:port:value"),
                )
                Text(stringResource(R.string.settings_port_note))
                state.remoteTarget?.let { Text(stringResource(it, "http://127.0.0.1:${port ?: state.port}")) }
            }
        },
        confirmButton = {
            TextButton(
                onClick = { port?.let(viewModel::save) },
                enabled = port != null && port != state.port && !state.saving,
                modifier = Modifier.testTag("settings:port:save"),
            ) { Text(stringResource(R.string.action_save)) }
        },
        dismissButton = {
            TextButton(onClick = viewModel::dismiss, modifier = Modifier.testTag("settings:port:cancel")) {
                Text(stringResource(R.string.action_cancel))
            }
        },
    )
}
