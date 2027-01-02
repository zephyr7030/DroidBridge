package com.droidbridge.ui.mcp

import android.provider.Settings as AndroidSettings
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.CheckSwitch
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.offset
import android.Manifest
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Intent
import android.os.PersistableBundle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.settings.BackButton
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.product.mcp.McpListenerState
import com.droidbridge.ui.product.mcp.McpSettingsReplies
import com.droidbridge.ui.product.mcp.McpSettingsView
import com.droidbridge.ui.product.mcp.McpSetupPrompt
import com.droidbridge.ui.product.mcp.RemoteReplies
import com.droidbridge.ui.product.mcp.RemoteSettings
import com.droidbridge.ui.product.mcp.TunnelRuntimeState
import com.droidbridge.ui.product.mcp.TunnelSettingsReplies
import com.droidbridge.ui.product.mcp.TunnelSettingsView
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.answer
import com.droidbridge.ui.common.readIfFree
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

data class McpUiState(
    val settings: McpSettingsView? = null,
    /** The last read got no answer, so [settings] only says what was true before. */
    val unread: Boolean = false,
    val tunnelSettings: TunnelSettingsView? = null,
    /** A tunnel read that failed is not the same fact as a tunnel that is not configured. */
    val tunnelFailed: Boolean = false,
    val remoteSettings: RemoteSettings? = null,
    val remoteFailed: Boolean = false,
    /** Something the user asked for is under way. */
    val loading: Boolean = false,
    /** What the user last asked for did not happen. */
    val failed: Boolean = false,
    /** Present only after an explicit Reveal; dropped with this route's ViewModel. */
    val revealedToken: String? = null,
)

class McpViewModel(private val client: RuntimeConnection) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(McpUiState())
    val state: StateFlow<McpUiState> = mutableState.asStateFlow()

    fun refresh() {
        mutableState.update { it.copy(loading = true, failed = false) }
        viewModelScope.launch {
            requests.withLock { read() }
            mutableState.update { it.copy(loading = false) }
        }
    }

    suspend fun poll() = requests.readIfFree { read() }

    private suspend fun read() = coroutineScope {
        val mcp = async { answer { client.mcpSettings() }?.let(McpSettingsReplies::settings) }
        val tunnel = async { answer { client.tunnelSettings() }?.let(TunnelSettingsReplies::settings) }
        val remote = async { answer { client.remoteSettings() }?.let(RemoteReplies::parse)?.first }
        val settings = mcp.await()
        val tunnelSettings = tunnel.await()
        val remoteSettings = remote.await()
        mutableState.update { current ->
            current.copy(
                settings = settings ?: current.settings,
                unread = settings == null,
                tunnelSettings = tunnelSettings ?: current.tunnelSettings,
                tunnelFailed = tunnelSettings == null,
                remoteSettings = remoteSettings ?: current.remoteSettings,
                remoteFailed = remoteSettings == null,
            )
        }
    }

    fun setEnabled(enabled: Boolean) = mutate { client.setMcpEnabled(enabled) }

    /** A notification decision changes a grant the Runtime reports, so it is read again. */
    fun notificationsDecided() = client.recheck()

    fun rotate() = mutate(remask = true) { client.rotateMcpToken() }

    fun reveal() {
        viewModelScope.launch {
            val token = tokenForCopy()
            mutableState.update { if (token == null) it.copy(failed = true) else it.copy(revealedToken = token) }
        }
    }

    /** Reads the token for one Copy action without revealing it on screen. */
    suspend fun tokenForCopy(): String? =
        requests.withLock { answer { client.revealMcpToken() } }?.let(McpSettingsReplies::token)

    fun copyFailed() = mutableState.update { it.copy(failed = true) }

    private fun mutate(remask: Boolean = false, call: suspend () -> String) {
        mutableState.update { it.copy(loading = true, failed = false) }
        viewModelScope.launch {
            requests.withLock {
                val settings = answer(call)?.let(McpSettingsReplies::settings)
                mutableState.update { current ->
                    current.copy(
                        settings = settings ?: current.settings,
                        unread = settings == null,
                        loading = false,
                        failed = settings == null,
                        revealedToken = if (remask || settings == null) null else current.revealedToken,
                    )
                }
            }
        }
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun McpRoute(
    viewModel: McpViewModel,
    notificationsUnavailable: Boolean,
    shouldRequestNotifications: () -> Boolean,
    finishSetup: (() -> Unit)?,
    back: () -> Unit,
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbars = remember { SnackbarHostState() }
    var confirmRotate by remember { mutableStateOf(false) }
    val copiedText = stringResource(R.string.snackbar_token_copied)
    val promptCopiedText = stringResource(R.string.snackbar_setup_prompt_copied)
    val promptTemplate = stringResource(R.string.mcp_setup_prompt_template)
    // Denial still commits enable; the warning row then explains the limited visibility.
    val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        viewModel.notificationsDecided()
        viewModel.setEnabled(true)
    }
    Scaffold(
        modifier = Modifier.testTag("route:MCP"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.home_mcp)) },
                navigationIcon = {
                    BackButton("route:MCP", back)
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbars) },
        bottomBar = {
            finishSetup?.let { finish ->
                SetupFinishBar(called = state.settings?.lastCallEpochMs != null, finish = finish, tag = "mcp")
            }
        },
    ) { padding ->
        val settings = state.settings
        LazyColumn(modifier = Modifier.fillMaxSize().padding(padding), contentPadding = PaddingValues(16.dp)) {
            val failed = state.failed || state.unread
            if (failed || settings == null) {
                item { GroupCard {
                    GroupItem(
                        headlineContent = { Text(stringResource(if (failed) R.string.state_error else R.string.state_loading)) },
                        trailingContent = if (failed) ({
                            Button(onClick = viewModel::refresh, modifier = Modifier.testTag("mcp:retry")) {
                                Text(stringResource(R.string.action_retry))
                            }
                        }) else null,
                        modifier = Modifier.testTag("mcp:state"),
                    )
                } }
            }
            if (settings != null) {
                item { GroupCard {
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.mcp_enable)) },
                        leadingContent = { RowIcon(R.drawable.ic_power) },
                        trailingContent = {
                            CheckSwitch(
                                checked = settings.enabled,
                                enabled = !state.loading,
                                onCheckedChange = { enabled ->
                                    if (enabled && shouldRequestNotifications()) {
                                        notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
                                    } else {
                                        viewModel.setEnabled(enabled)
                                    }
                                },
                                modifier = Modifier.testTag("mcp:enable"),
                            )
                        },
                    )
                    if (settings.enabled && notificationsUnavailable) {
                        GroupItem(
                            headlineContent = { Text(stringResource(R.string.warning_notification_visibility_limited)) },
                            leadingContent = { RowIcon(R.drawable.ic_notifications_off) },
                            trailingContent = {
                                TextButton(onClick = {
                                    context.startActivity(
                                        Intent(AndroidSettings.ACTION_APP_NOTIFICATION_SETTINGS)
                                            .putExtra(AndroidSettings.EXTRA_APP_PACKAGE, context.packageName),
                                    )
                                }) { Text(stringResource(R.string.action_open_settings)) }
                            },
                            modifier = Modifier.testTag("mcp:notification_warning"),
                        )
                    }
                    val failedReason = listenerReason(settings)
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.mcp_runtime_state)) },
                        leadingContent = { RowIcon(R.drawable.ic_monitor_heart) },
                        supportingContent = {
                            Text(stringResource(if (state.unread) R.string.state_error else mcpStateLabel(settings)))
                            if (!state.unread && settings.enabled && settings.listener !in setOf(McpListenerState.Running, McpListenerState.Paused)) {
                                Text(stringResource(failedReason ?: R.string.state_error))
                            }
                        },
                        trailingContent = if (settings.enabled && settings.listener == McpListenerState.Failed) ({
                            Button(onClick = { viewModel.setEnabled(true) }, modifier = Modifier.testTag("mcp:listener_retry")) {
                                Text(stringResource(R.string.action_retry))
                            }
                        }) else null,
                        modifier = Modifier.testTag("mcp:runtime_state"),
                    )
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.mcp_endpoint)) },
                        leadingContent = { RowIcon(R.drawable.ic_link) },
                        supportingContent = { Text(settings.endpoint) },
                        modifier = Modifier.testTag("mcp:endpoint"),
                    )
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.mcp_access_token)) },
                        leadingContent = { RowIcon(R.drawable.ic_key) },
                        supportingContent = {
                            Column {
                                Text(state.revealedToken ?: MASKED_TOKEN, modifier = Modifier.testTag("mcp:token"))
                                Row(Modifier.offset(x = (-12).dp)) {
                                    TextButton(onClick = viewModel::reveal, modifier = Modifier.testTag("mcp:reveal")) {
                                        Text(stringResource(R.string.action_reveal))
                                    }
                                    TextButton(
                                        onClick = {
                                            scope.launch {
                                                val token = viewModel.tokenForCopy()
                                                val copied = token != null && runCatching {
                                                    context.getSystemService(ClipboardManager::class.java)
                                                        .setPrimaryClip(sensitiveClip(copiedText, token))
                                                }.isSuccess
                                                if (copied) snackbars.showSnackbar(copiedText) else viewModel.copyFailed()
                                            }
                                        },
                                        modifier = Modifier.testTag("mcp:copy"),
                                    ) { Text(stringResource(R.string.action_copy)) }
                                    TextButton(onClick = { confirmRotate = true }, modifier = Modifier.testTag("mcp:rotate")) {
                                        Text(stringResource(R.string.action_rotate))
                                    }
                                }
                            }
                        },
                    )
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.mcp_setup_prompt)) },
                        leadingContent = { RowIcon(R.drawable.ic_smart_toy) },
                        supportingContent = {
                            Column {
                                Text(stringResource(R.string.mcp_setup_prompt_summary))
                                Row(Modifier.padding(top = 8.dp)) {
                                    // An agent can only verify a listener that is serving.
                                    Button(
                                        enabled = settings.enabled && settings.listener == McpListenerState.Running,
                                        onClick = {
                                            scope.launch {
                                                val prompt = viewModel.tokenForCopy()?.let { token ->
                                                    McpSetupPrompt.compose(promptTemplate, settings.endpoint, token)
                                                }
                                                val copied = prompt != null && runCatching {
                                                    context.getSystemService(ClipboardManager::class.java)
                                                        .setPrimaryClip(sensitiveClip(promptCopiedText, prompt))
                                                }.isSuccess
                                                if (copied) snackbars.showSnackbar(promptCopiedText) else viewModel.copyFailed()
                                            }
                                        },
                                        modifier = Modifier.testTag("mcp:setup_prompt"),
                                    ) { Text(stringResource(R.string.mcp_setup_prompt_copy)) }
                                }
                            }
                        },
                    )
                    if (settings.listener == McpListenerState.Running) {
                        FirstCallRow(settings.lastCallEpochMs, R.string.mcp_first_call_waiting, "mcp:first_call")
                    }
                } }
            }
        }
    }
    if (confirmRotate) {
        AlertDialog(
            onDismissRequest = { confirmRotate = false },
            title = { Text(stringResource(R.string.dialog_rotate_token_title)) },
            text = { Text(stringResource(R.string.dialog_rotate_token_body)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmRotate = false
                        viewModel.rotate()
                    },
                    modifier = Modifier.testTag("mcp:rotate:confirm"),
                ) { Text(stringResource(R.string.action_regenerate)) }
            },
            dismissButton = {
                TextButton(onClick = { confirmRotate = false }) { Text(stringResource(R.string.action_cancel)) }
            },
        )
    }
    KeepCurrent { viewModel.poll() }
}

private fun listenerReason(settings: McpSettingsView): Int? = when (settings.reason) {
    "MCP_LISTENER_FAILED" -> R.string.reason_mcp_listener_failed
    "FGS_START_REJECTED" -> R.string.reason_fgs_start_rejected
    "SETTING_NOT_SAVED" -> R.string.reason_setting_not_saved
    else -> null
}

/** The single tunnel-state wording, shared by the agent-connection list and the tunnel page. */
internal fun tunnelStatusLabel(settings: TunnelSettingsView?): Int = when {
    settings == null || !settings.configured -> R.string.tunnel_state_not_configured
    settings.state == TunnelRuntimeState.Running -> R.string.mcp_state_running
    settings.state == TunnelRuntimeState.Connecting -> R.string.tunnel_state_connecting
    settings.state == TunnelRuntimeState.Failed -> R.string.task_state_failed
    settings.state == TunnelRuntimeState.Paused -> R.string.home_state_paused
    else -> R.string.mcp_state_off
}

private const val MASKED_TOKEN = "••••••••••••"

/** Marked sensitive so the system clipboard preview does not show the token it carries. */
private fun sensitiveClip(label: String, text: String): ClipData =
    ClipData.newPlainText(label, text).apply {
        description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
    }
