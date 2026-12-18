package com.droidbridge.ui.mcp

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.provider.Settings as AndroidSettings
import android.text.format.DateUtils
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_EXTERNAL
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_FAILED
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_TAILSCALE_FUNNEL
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_TAILSCALE_TAILNET
import com.droidbridge.ui.product.mcp.RemoteClient
import com.droidbridge.ui.product.mcp.RemoteReplies
import com.droidbridge.ui.product.mcp.RemoteSettings
import com.droidbridge.ui.settings.BackButton
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class RemoteUiState(
    val settings: RemoteSettings? = null,
    val loading: Boolean = false,
    /** The host's error code, or [REMOTE_TRANSPORT_FAILED] when no reply arrived. */
    val error: String? = null,
)

class RemoteAccessViewModel(private val connection: RuntimeConnection) : ViewModel() {
    private val mutableState = MutableStateFlow(RemoteUiState())
    val state: StateFlow<RemoteUiState> = mutableState.asStateFlow()

    fun refresh() = call { connection.remoteSettings() }

    /** Background poll during Tailscale login/startup without flipping the loading spinner. */
    fun refreshQuiet() {
        viewModelScope.launch {
            val (settings, _) = runCatching { connection.remoteSettings() }
                .map(RemoteReplies::parse)
                .getOrElse { null to REMOTE_TRANSPORT_FAILED }
            if (settings != null) {
                mutableState.update { it.copy(settings = settings) }
            }
        }
    }

    fun configure(transport: String, publicUrl: String, complete: (Boolean) -> Unit) =
        call(complete) { connection.configureRemote(publicUrl, transport) }

    fun pair(complete: (RemoteSettings?) -> Unit = {}) {
        mutableState.update { it.copy(loading = true, error = null) }
        viewModelScope.launch {
            val (settings, error) = runCatching { connection.pairRemote() }
                .map(RemoteReplies::parse)
                .getOrElse { null to REMOTE_TRANSPORT_FAILED }
            mutableState.update { current ->
                RemoteUiState(settings = settings ?: current.settings, loading = false, error = error)
            }
            complete(settings)
        }
    }

    fun setEnabled(enabled: Boolean) = call { connection.setRemoteEnabled(enabled) }

    fun revoke(clientId: String) = call { connection.revokeRemoteClient(clientId) }

    fun clear() = call { connection.clearRemote() }

    fun notificationsDecided() = connection.recheck()

    private fun call(complete: (Boolean) -> Unit = {}, request: suspend () -> String) {
        mutableState.update { it.copy(loading = true, error = null) }
        viewModelScope.launch {
            val (settings, error) = runCatching { request() }
                .map(RemoteReplies::parse)
                .getOrElse { null to REMOTE_TRANSPORT_FAILED }
            mutableState.update { current ->
                RemoteUiState(settings = settings ?: current.settings, loading = false, error = error)
            }
            complete(settings != null)
        }
    }
}

private data class TransportOption(
    val wire: String,
    @StringRes val title: Int,
    @StringRes val body: Int,
    /** A caveat that only some locales carry; its empty default shows nothing. */
    @StringRes val note: Int? = null,
)

private val transportOptions = listOf(
    TransportOption(
        REMOTE_TRANSPORT_TAILSCALE_FUNNEL,
        R.string.remote_transport_funnel,
        R.string.remote_transport_funnel_body,
        R.string.remote_transport_funnel_region_note,
    ),
    TransportOption(
        REMOTE_TRANSPORT_TAILSCALE_TAILNET,
        R.string.remote_transport_tailnet,
        R.string.remote_transport_tailnet_body,
    ),
    TransportOption(
        REMOTE_TRANSPORT_EXTERNAL,
        R.string.remote_transport_external,
        R.string.remote_transport_external_body,
    ),
)

private const val TAILSCALE_ADMIN_DNS_URL = "https://login.tailscale.com/admin/dns"
private val POLLING_STATES = setOf("starting", "needs_login", "funnel_unavailable")

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun RemoteAccessRoute(
    viewModel: RemoteAccessViewModel,
    notificationsUnavailable: Boolean = false,
    shouldRequestNotifications: () -> Boolean = { false },
    finishSetup: (() -> Unit)? = null,
    back: () -> Unit,
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val settings = state.settings
    val context = LocalContext.current
    var editing by remember { mutableStateOf(false) }
    var selectedTransport by remember { mutableStateOf<String?>(null) }
    var publicUrl by remember { mutableStateOf<String?>(null) }
    var activePairingCode by remember { mutableStateOf<String?>(null) }
    var activePairingExpiresMs by remember { mutableStateOf<Long?>(null) }
    var pairingRemainingSec by remember { mutableStateOf(0L) }
    var revoking by remember { mutableStateOf<RemoteClient?>(null) }
    var confirmClear by remember { mutableStateOf(false) }
    var pendingNotificationAction by remember { mutableStateOf<(() -> Unit)?>(null) }
    val configured = settings?.configured == true
    val showConfigForm = !configured || editing
    val activeTransport = selectedTransport ?: settings?.transport ?: REMOTE_TRANSPORT_TAILSCALE_FUNNEL
    val isTailscale = activeTransport != REMOTE_TRANSPORT_EXTERNAL
    val shownUrl = publicUrl ?: settings?.publicOrigin.orEmpty()
    val pairingCodeCopiedText = stringResource(R.string.remote_pair_code_copied)
    val loginLinkCopiedText = stringResource(R.string.remote_login_copied)
    val enableLinkCopiedText = stringResource(R.string.remote_enable_link_copied)

    // Clear the shown one-time pairing code as soon as the server consumes or invalidates it.
    LaunchedEffect(settings?.pairingExpiresMillis, settings?.state) {
        if (activePairingCode != null && (settings?.state != "running" || settings.pairingExpiresMillis == null)) {
            activePairingCode = null
            activePairingExpiresMs = null
            pairingRemainingSec = 0L
        }
    }

    // Live countdown + 2-second poll while a pairing code is active so approval updates the UI.
    LaunchedEffect(activePairingCode, activePairingExpiresMs) {
        val expiresMs = activePairingExpiresMs ?: return@LaunchedEffect
        if (activePairingCode == null) return@LaunchedEffect
        var ticks = 0
        while (true) {
            val remaining = ((expiresMs - System.currentTimeMillis()) / 1_000L).coerceAtLeast(0L)
            pairingRemainingSec = remaining
            if (remaining == 0L) {
                activePairingCode = null
                activePairingExpiresMs = null
                viewModel.refreshQuiet()
                break
            }
            if (ticks > 0 && ticks % 2 == 0) {
                viewModel.refreshQuiet()
            }
            ticks++
            delay(1_000)
        }
    }

    // Denial still commits the action; the warning row then explains the limited visibility.
    val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        viewModel.notificationsDecided()
        pendingNotificationAction?.invoke()
        pendingNotificationAction = null
    }
    val runWithNotificationPrompt: (() -> Unit) -> Unit = { action ->
        if (shouldRequestNotifications()) {
            pendingNotificationAction = action
            notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        } else {
            action()
        }
    }

    // Automatically refresh while Tailscale is signing in or waiting for Funnel/HTTPS to be enabled.
    LaunchedEffect(settings?.state) {
        while (settings?.state in POLLING_STATES) {
            delay(2_000)
            viewModel.refreshQuiet()
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { viewModel.refreshQuiet() }
    // During first setup the page waits for the paired agent's first call, which only polling shows.
    val lastCall = settings?.clients?.mapNotNull(RemoteClient::lastUsedMillis)?.maxOrNull()
    val waitingForCall = finishSetup != null && settings?.state == "running" && lastCall == null
    LaunchedEffect(waitingForCall) {
        while (waitingForCall) {
            delay(CALL_POLL_MS)
            viewModel.refreshQuiet()
        }
    }

    Scaffold(
        modifier = Modifier.testTag("route:RemoteAccess"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.remote_access_title)) },
                navigationIcon = { BackButton("route:RemoteAccess", R.string.remote_access_title, back) },
            )
        },
        bottomBar = {
            finishSetup?.let { finish -> SetupFinishBar(called = lastCall != null, finish = finish, tag = "remote") }
        },
    ) { padding ->
        LazyColumn(modifier = Modifier.fillMaxSize().padding(padding)) {
            if (settings != null && configured) {
                item {
                    ListItem(
                        headlineContent = { Text(stringResource(R.string.remote_enabled)) },
                        supportingContent = {
                            Column {
                                Text(stringResource(remoteStateLabel(settings)))
                                if (settings.state == "failed" && !settings.tsnetDetail.isNullOrBlank()) {
                                    Text(
                                        settings.tsnetDetail,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.error,
                                        modifier = Modifier.testTag("remote:tsnet_detail"),
                                    )
                                }
                            }
                        },
                        trailingContent = {
                            Switch(
                                checked = settings.enabled,
                                enabled = !state.loading,
                                onCheckedChange = { enabled ->
                                    if (enabled) {
                                        runWithNotificationPrompt { viewModel.setEnabled(true) }
                                    } else {
                                        viewModel.setEnabled(false)
                                    }
                                },
                                modifier = Modifier.testTag("remote:enabled"),
                            )
                        },
                    )
                }
                if (settings.enabled && notificationsUnavailable) {
                    item {
                        ListItem(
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
                            modifier = Modifier.testTag("remote:notification_warning"),
                        )
                    }
                }
                if (!editing) {
                    // The form shows its own; out of it, a refused switch, pairing, revoke or clear
                    // is reported here.
                    state.error?.let { error ->
                        item {
                            Text(
                                stringResource(errorLabel(error)),
                                color = MaterialTheme.colorScheme.error,
                                modifier = Modifier.padding(horizontal = 16.dp).testTag("remote:error"),
                            )
                        }
                    }
                    item {
                        ListItem(
                            headlineContent = { Text(stringResource(R.string.remote_transport_section)) },
                            supportingContent = {
                                Column {
                                    Text(stringResource(transportTitle(settings.transport)))
                                    if (settings.transport == REMOTE_TRANSPORT_EXTERNAL) {
                                        Text(
                                            stringResource(
                                                R.string.remote_external_target,
                                                settings.tunnelTarget ?: "http://127.0.0.1:8765",
                                            ),
                                        )
                                    }
                                }
                            },
                            trailingContent = {
                                TextButton(
                                    onClick = {
                                        editing = true
                                        selectedTransport = settings.transport
                                        publicUrl = settings.publicOrigin
                                    },
                                    enabled = !state.loading,
                                    modifier = Modifier.testTag("remote:edit_config"),
                                ) { Text(stringResource(R.string.remote_change_config)) }
                            },
                        )
                    }
                }
            }
            if (showConfigForm) {
                item {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(16.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            stringResource(R.string.remote_transport_section),
                            style = MaterialTheme.typography.titleSmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                        transportOptions.forEach { option ->
                            val selected = activeTransport == option.wire
                            Card(
                                colors = CardDefaults.cardColors(
                                    containerColor = if (selected) {
                                        MaterialTheme.colorScheme.primaryContainer
                                    } else {
                                        MaterialTheme.colorScheme.surfaceContainer
                                    },
                                ),
                                modifier = Modifier.fillMaxWidth()
                                    .selectable(selected = selected, enabled = !state.loading, role = Role.RadioButton) {
                                        selectedTransport = option.wire
                                    }
                                    .testTag("remote:transport:${option.wire}"),
                            ) {
                                Row(
                                    modifier = Modifier.padding(12.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    RadioButton(selected = selected, onClick = null)
                                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                        Text(stringResource(option.title), style = MaterialTheme.typography.titleSmall)
                                        Text(
                                            stringResource(option.body),
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                        option.note?.let { note ->
                                            stringResource(note).takeIf(String::isNotEmpty)?.let {
                                                Text(
                                                    it,
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.error,
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if (!isTailscale) {
                            OutlinedTextField(
                                value = shownUrl,
                                onValueChange = { publicUrl = it },
                                label = { Text(stringResource(R.string.remote_public_url)) },
                                placeholder = { Text("https://phone.example.com") },
                                singleLine = true,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                                modifier = Modifier.fillMaxWidth().testTag("remote:url"),
                            )
                        }
                        if (!isTailscale) {
                            Text(
                                stringResource(R.string.remote_external_target, settings?.tunnelTarget ?: "http://127.0.0.1:8765"),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (!isTailscale && settings?.publicOrigin != null && publicUrl != null && publicUrl != settings.publicOrigin) {
                            Text(
                                stringResource(R.string.remote_saved_url_changed),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                        if (settings?.state == "failed" && !settings.tsnetDetail.isNullOrBlank()) {
                            Text(
                                settings.tsnetDetail,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.error,
                                modifier = Modifier.testTag("remote:tsnet_detail"),
                            )
                        }
                        state.error?.let { error ->
                            Text(
                                stringResource(errorLabel(error)),
                                color = MaterialTheme.colorScheme.error,
                                modifier = Modifier.testTag("remote:error"),
                            )
                        }
                        val canSave = !state.loading && (isTailscale || shownUrl.isNotBlank())
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(
                                onClick = {
                                    val saveAction = {
                                        viewModel.configure(
                                            activeTransport,
                                            if (isTailscale) "" else shownUrl,
                                        ) { saved ->
                                            if (saved) {
                                                publicUrl = null
                                                selectedTransport = null
                                                editing = false
                                            }
                                        }
                                    }
                                    if (!configured) {
                                        runWithNotificationPrompt(saveAction)
                                    } else {
                                        saveAction()
                                    }
                                },
                                enabled = canSave,
                                modifier = Modifier.testTag("remote:save"),
                            ) {
                                Text(
                                    stringResource(
                                        if (isTailscale && !configured) {
                                            R.string.remote_save_start_tailscale
                                        } else {
                                            R.string.remote_save
                                        },
                                    ),
                                )
                            }
                            if (configured && editing) {
                                OutlinedButton(
                                    onClick = {
                                        editing = false
                                        selectedTransport = null
                                        publicUrl = null
                                    },
                                    enabled = !state.loading,
                                    modifier = Modifier.testTag("remote:cancel_edit"),
                                ) { Text(stringResource(android.R.string.cancel)) }
                            }
                        }
                    }
                }
            }
            if (settings != null && configured && !editing) {
                if (settings.enabled && settings.state == "needs_login" && !settings.authUrl.isNullOrBlank()) {
                    val authUrl = settings.authUrl
                    item {
                        Card(
                            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)
                                .testTag("remote:tailscale_login_card"),
                        ) {
                            Column(
                                modifier = Modifier.padding(16.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Text(
                                    stringResource(R.string.remote_tailscale_login_title),
                                    style = MaterialTheme.typography.titleMedium,
                                )
                                Text(
                                    stringResource(R.string.remote_tailscale_login_body),
                                    style = MaterialTheme.typography.bodyMedium,
                                )
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Button(
                                        onClick = {
                                            runCatching {
                                                context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(authUrl)))
                                            }
                                        },
                                        modifier = Modifier.testTag("remote:tailscale_login"),
                                    ) { Text(stringResource(R.string.remote_tailscale_login_button)) }
                                    OutlinedButton(
                                        onClick = {
                                            context.getSystemService(ClipboardManager::class.java)
                                                .setPrimaryClip(ClipData.newPlainText(loginLinkCopiedText, authUrl))
                                            Toast.makeText(context, loginLinkCopiedText, Toast.LENGTH_SHORT).show()
                                        },
                                        modifier = Modifier.testTag("remote:tailscale_copy_login"),
                                    ) { Text(stringResource(R.string.remote_copy)) }
                                }
                            }
                        }
                    }
                }
                if (settings.enabled && settings.state == "funnel_unavailable") {
                    val hasDirectEnableUrl = !settings.enableUrl.isNullOrBlank()
                    val actionUrl = settings.enableUrl?.takeIf(String::isNotBlank) ?: TAILSCALE_ADMIN_DNS_URL
                    item {
                        Card(
                            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)
                                .testTag("remote:tailscale_funnel_card"),
                        ) {
                            Column(
                                modifier = Modifier.padding(16.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Text(
                                    stringResource(R.string.remote_tailscale_funnel_title),
                                    style = MaterialTheme.typography.titleMedium,
                                )
                                Text(
                                    stringResource(
                                        if (hasDirectEnableUrl) {
                                            R.string.remote_tailscale_funnel_direct_body
                                        } else {
                                            R.string.remote_tailscale_funnel_body
                                        },
                                    ),
                                    style = MaterialTheme.typography.bodyMedium,
                                )
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Button(
                                        onClick = {
                                            runCatching {
                                                context.startActivity(
                                                    Intent(Intent.ACTION_VIEW, Uri.parse(actionUrl)),
                                                )
                                            }
                                        },
                                        modifier = Modifier.testTag("remote:tailscale_funnel_help"),
                                    ) {
                                        Text(
                                            stringResource(
                                                if (hasDirectEnableUrl) {
                                                    R.string.remote_tailscale_enable_funnel_now
                                                } else {
                                                    R.string.remote_tailscale_open_admin
                                                },
                                            ),
                                        )
                                    }
                                    OutlinedButton(
                                        onClick = {
                                            context.getSystemService(ClipboardManager::class.java)
                                                .setPrimaryClip(ClipData.newPlainText(enableLinkCopiedText, actionUrl))
                                            Toast.makeText(context, enableLinkCopiedText, Toast.LENGTH_SHORT).show()
                                        },
                                        modifier = Modifier.testTag("remote:tailscale_copy_enable"),
                                    ) { Text(stringResource(R.string.remote_copy)) }
                                }
                            }
                        }
                    }
                }
                val endpoint = settings.endpoint
                if (settings.enabled && settings.state == "running" && endpoint != null) {
                    item { StepTitle(R.string.remote_step_add, "remote:step:add") }
                    item { AgentHints(endpoint) }
                    item { StepTitle(R.string.remote_step_pair, "remote:step:pair") }
                    item {
                        PairingCode(
                            code = activePairingCode,
                            remainingSec = pairingRemainingSec,
                            loading = state.loading,
                            pair = {
                                viewModel.pair { paired ->
                                    if (paired?.pairingCode != null && paired.pairingExpiresMillis != null) {
                                        activePairingCode = paired.pairingCode
                                        activePairingExpiresMs = paired.pairingExpiresMillis
                                        pairingRemainingSec =
                                            ((paired.pairingExpiresMillis - System.currentTimeMillis()) / 1_000L)
                                                .coerceAtLeast(1L)
                                    }
                                }
                            },
                            copy = { code ->
                                context.getSystemService(ClipboardManager::class.java)
                                    .setPrimaryClip(ClipData.newPlainText(pairingCodeCopiedText, code))
                                Toast.makeText(context, pairingCodeCopiedText, Toast.LENGTH_SHORT).show()
                            },
                        )
                    }
                } else if (endpoint != null) {
                    item {
                        val copiedText = stringResource(R.string.remote_copied)
                        ListItem(
                            headlineContent = { Text(stringResource(R.string.remote_endpoint)) },
                            supportingContent = { Text(endpoint) },
                            trailingContent = {
                                TextButton(
                                    onClick = {
                                        context.getSystemService(ClipboardManager::class.java)
                                            .setPrimaryClip(ClipData.newPlainText(copiedText, endpoint))
                                        Toast.makeText(context, copiedText, Toast.LENGTH_SHORT).show()
                                    },
                                    modifier = Modifier.testTag("remote:copy_endpoint"),
                                ) { Text(stringResource(R.string.remote_copy)) }
                            },
                        )
                    }
                }
            }
            if (settings != null && configured) {
                item { HorizontalDivider(modifier = Modifier.padding(top = 16.dp)) }
                item {
                    Text(
                        stringResource(R.string.remote_clients_title),
                        style = MaterialTheme.typography.titleSmall,
                        modifier = Modifier.padding(16.dp),
                    )
                }
                if (settings.clients.isEmpty()) {
                    item {
                        Text(
                            stringResource(R.string.remote_clients_empty),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 16.dp),
                        )
                    }
                }
                items(settings.clients, key = RemoteClient::clientId) { client ->
                    val name = client.name ?: stringResource(R.string.remote_unnamed_client)
                    val authorized = stringResource(R.string.remote_authorized_at, relative(client.authorizedMillis))
                    val lastUsed = client.lastUsedMillis?.let { stringResource(R.string.remote_last_used, relative(it)) }
                    ListItem(
                        headlineContent = { Text(name) },
                        supportingContent = {
                            Text(listOfNotNull(client.redirectHost.ifEmpty { null }, authorized, lastUsed).joinToString(" · "))
                        },
                        trailingContent = {
                            TextButton(
                                onClick = { revoking = client },
                                enabled = !state.loading,
                                modifier = Modifier.testTag("remote:revoke"),
                            ) { Text(stringResource(R.string.remote_revoke)) }
                        },
                    )
                }
                item {
                    Row(modifier = Modifier.padding(16.dp)) {
                        OutlinedButton(
                            onClick = { confirmClear = true },
                            enabled = !state.loading,
                            modifier = Modifier.testTag("remote:clear"),
                        ) { Text(stringResource(R.string.remote_clear)) }
                    }
                }
            }
        }
    }

    revoking?.let { client ->
        val name = client.name ?: stringResource(R.string.remote_unnamed_client)
        AlertDialog(
            onDismissRequest = { revoking = null },
            title = { Text(stringResource(R.string.remote_revoke_title)) },
            text = { Text(stringResource(R.string.remote_revoke_body, name)) },
            confirmButton = {
                TextButton(onClick = {
                    viewModel.revoke(client.clientId)
                    revoking = null
                }) { Text(stringResource(R.string.remote_revoke)) }
            },
            dismissButton = {
                TextButton(onClick = { revoking = null }) { Text(stringResource(android.R.string.cancel)) }
            },
        )
    }
    if (confirmClear) {
        AlertDialog(
            onDismissRequest = { confirmClear = false },
            title = { Text(stringResource(R.string.remote_clear_title)) },
            text = { Text(stringResource(R.string.remote_clear_body)) },
            confirmButton = {
                TextButton(onClick = {
                    viewModel.clear()
                    confirmClear = false
                    editing = false
                    publicUrl = null
                    selectedTransport = null
                    activePairingCode = null
                    activePairingExpiresMs = null
                    pairingRemainingSec = 0L
                }) { Text(stringResource(R.string.remote_clear)) }
            },
            dismissButton = {
                TextButton(onClick = { confirmClear = false }) { Text(stringResource(android.R.string.cancel)) }
            },
        )
    }
    LaunchedEffect(Unit) { viewModel.refresh() }
}

/** The name an agent shows for this phone, so the connector is recognizable later. */
private const val CONNECTOR_NAME = "DroidBridge"

/** One value an agent needs, copied rather than typed. */
private data class AgentValue(@StringRes val label: Int, val value: String)

/**
 * Where each agent takes this phone, as its menu path and the values it asks for. An agent set up
 * by a command or a file gets that text, with the address already in it.
 */
private enum class RemoteAgent(val label: String?, @StringRes val path: Int, val values: (String) -> List<AgentValue>) {
    Claude("Claude", R.string.remote_agent_path_claude, { nameAndAddress(it) }),
    Gemini("Gemini", R.string.remote_agent_path_gemini, { listOf(AgentValue(R.string.remote_endpoint, it)) }),
    Antigravity("Antigravity", R.string.remote_agent_path_antigravity, {
        listOf(AgentValue(R.string.remote_agent_value_config, "\"droidbridge\": {\"serverUrl\": \"$it\"}"))
    }),
    ClaudeCode("Claude Code", R.string.remote_agent_path_claude_code, {
        listOf(AgentValue(R.string.remote_agent_value_command, "claude mcp add --transport http droidbridge $it"))
    }),
    Codex("Codex", R.string.remote_agent_path_codex, {
        listOf(AgentValue(R.string.remote_agent_value_command, "codex mcp add droidbridge --url $it\ncodex mcp login droidbridge"))
    }),
    Other(null, R.string.remote_agent_path_other, { nameAndAddress(it) }),
}

private fun nameAndAddress(endpoint: String) = listOf(
    AgentValue(R.string.remote_agent_value_name, CONNECTOR_NAME),
    AgentValue(R.string.remote_endpoint, endpoint),
)

@Composable
@OptIn(ExperimentalLayoutApi::class)
private fun AgentHints(endpoint: String) {
    var selected by rememberSaveable { mutableStateOf(RemoteAgent.Claude) }
    val context = LocalContext.current
    val copiedText = stringResource(R.string.remote_copied)
    Column(modifier = Modifier.fillMaxWidth().testTag("remote:agent_hints")) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        ) {
            RemoteAgent.entries.forEach { agent ->
                FilterChip(
                    selected = agent == selected,
                    onClick = { selected = agent },
                    label = { Text(agent.label ?: stringResource(R.string.remote_agent_other)) },
                    modifier = Modifier.testTag("remote:agent:${agent.name}"),
                )
            }
        }
        Text(
            stringResource(selected.path),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 16.dp).testTag("remote:agent_path"),
        )
        selected.values(endpoint).forEach { value ->
            ListItem(
                headlineContent = { Text(stringResource(value.label)) },
                supportingContent = { Text(value.value) },
                trailingContent = {
                    TextButton(
                        onClick = {
                            context.getSystemService(ClipboardManager::class.java)
                                .setPrimaryClip(ClipData.newPlainText(copiedText, value.value))
                            Toast.makeText(context, copiedText, Toast.LENGTH_SHORT).show()
                        },
                        modifier = Modifier.testTag("remote:copy:${value.label}"),
                    ) { Text(stringResource(R.string.remote_copy)) }
                },
            )
        }
    }
}

/** The one-time code the agent's authorization page asks for, or the button that issues it. */
@Composable
private fun PairingCode(code: String?, remainingSec: Long, loading: Boolean, pair: () -> Unit, copy: (String) -> Unit) {
    Column(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp).testTag("remote:pair_card"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (code == null) {
            Button(onClick = pair, enabled = !loading, modifier = Modifier.testTag("remote:pair_new_agent")) {
                Text(stringResource(R.string.remote_pair_action))
            }
            return@Column
        }
        Text(
            if (code.length == 6) "${code.substring(0, 3)} ${code.substring(3)}" else code,
            style = MaterialTheme.typography.displaySmall,
            fontFamily = FontFamily.Monospace,
            modifier = Modifier.testTag("remote:pair_code"),
        )
        Text(
            stringResource(R.string.remote_pair_countdown, "%d:%02d".format(remainingSec / 60, remainingSec % 60)),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { copy(code) }, modifier = Modifier.testTag("remote:copy_pair_code")) {
                Text(stringResource(R.string.remote_copy))
            }
            OutlinedButton(onClick = pair, enabled = !loading, modifier = Modifier.testTag("remote:regenerate_pair_code")) {
                Text(stringResource(R.string.remote_pair_regenerate))
            }
        }
    }
}

@StringRes
private fun transportTitle(transport: String): Int = when (transport) {
    REMOTE_TRANSPORT_TAILSCALE_FUNNEL -> R.string.remote_transport_funnel
    REMOTE_TRANSPORT_TAILSCALE_TAILNET -> R.string.remote_transport_tailnet
    else -> R.string.remote_transport_external
}

internal fun remoteStateLabel(settings: RemoteSettings?): Int = when (settings?.state) {
    "running" -> R.string.remote_state_running
    "starting" -> R.string.remote_state_starting
    "needs_login" -> R.string.remote_state_needs_login
    "funnel_unavailable" -> R.string.remote_state_funnel_unavailable
    "failed" -> R.string.remote_state_failed
    else -> R.string.remote_state_off
}

private fun errorLabel(error: String): Int = when (error) {
    "INVALID_URL" -> R.string.remote_error_invalid_url
    "INVALID_PIN" -> R.string.remote_error_invalid_pin
    "PIN_REQUIRED" -> R.string.remote_error_pin_required
    "FGS_START_REJECTED" -> R.string.remote_error_fgs_rejected
    "IO_ERROR" -> R.string.remote_error_io
    else -> R.string.remote_error_failed
}

private fun relative(millis: Long): String =
    DateUtils.getRelativeTimeSpanString(millis, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS).toString()
