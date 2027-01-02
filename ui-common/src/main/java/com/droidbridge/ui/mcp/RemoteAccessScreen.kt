package com.droidbridge.ui.mcp

import android.provider.Settings as AndroidSettings
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.GroupShape
import com.droidbridge.ui.common.RowTone
import com.droidbridge.ui.common.inGroup
import com.droidbridge.ui.common.SectionTitle
import com.droidbridge.ui.common.CheckSwitch
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MenuDefaults
import androidx.compose.material3.IconButton
import androidx.compose.material3.Icon
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.ui.res.painterResource
import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.text.format.DateUtils
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.text.font.FontFamily
import com.droidbridge.ui.product.mcp.RemoteLogLine
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.product.mcp.CloudflareSetup
import com.droidbridge.ui.product.mcp.REMOTE_ROUTE_MISMATCH
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_CLOUDFLARE
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_EXTERNAL
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_FAILED
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_TAILSCALE_FUNNEL
import com.droidbridge.ui.product.mcp.REMOTE_TRANSPORT_TAILSCALE_TAILNET
import com.droidbridge.ui.product.mcp.RemoteClient
import com.droidbridge.ui.product.mcp.RemoteReplies
import com.droidbridge.ui.product.mcp.RemoteSettings
import com.droidbridge.ui.product.mcp.TailscaleSetup
import com.droidbridge.ui.product.mcp.completedAddress
import com.droidbridge.ui.settings.BackButton
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.RouteError
import com.droidbridge.ui.common.RouteLoading
import com.droidbridge.ui.common.answer
import com.droidbridge.ui.common.readIfFree
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

data class RemoteUiState(
    val settings: RemoteSettings? = null,
    /** The last read got no answer, so [settings] only says what was true before. */
    val unread: Boolean = false,
    val loading: Boolean = false,
    /** What the program that carries the connection told of its start. */
    val log: List<RemoteLogLine> = emptyList(),
    /** Why what the user last asked for did not happen; [REMOTE_TRANSPORT_FAILED] when no reply arrived. */
    val error: String? = null,
)

class RemoteAccessViewModel(private val connection: RuntimeConnection) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(RemoteUiState())
    val state: StateFlow<RemoteUiState> = mutableState.asStateFlow()

    fun refresh() {
        viewModelScope.launch { requests.withLock { read() } }
    }

    suspend fun poll() = requests.readIfFree { read() }

    private suspend fun read() {
        val settings = answer { connection.remoteSettings() }?.let(RemoteReplies::parse)?.first
        val log = if (settings?.enabled != true || settings.transport == REMOTE_TRANSPORT_EXTERNAL) emptyList() else {
            answer { connection.remoteLog() }?.let(RemoteReplies::log)
        }
        mutableState.update {
            it.copy(settings = settings ?: it.settings, unread = settings == null, log = log ?: it.log)
        }
    }

    fun configure(transport: String, publicUrl: String, token: String, deviceName: String, complete: (Boolean) -> Unit) =
        mutate({ complete(it != null) }, restarts = true) { connection.configureRemote(publicUrl, transport, token, deviceName) }

    fun pair(complete: (RemoteSettings?) -> Unit = {}) = mutate(complete) { connection.pairRemote() }

    fun setEnabled(enabled: Boolean) = mutate(restarts = true) { connection.setRemoteEnabled(enabled) }

    fun revoke(clientId: String) = mutate { connection.revokeRemoteClient(clientId) }

    fun rename(clientId: String, name: String) = mutate { connection.renameRemoteClient(clientId, name) }

    fun clear() = mutate(restarts = true) { connection.clearRemote() }

    fun notificationsDecided() = connection.recheck()

    /** One that [restarts] the connection leaves nothing to tell of the run before. */
    private fun mutate(
        complete: (RemoteSettings?) -> Unit = {},
        restarts: Boolean = false,
        call: suspend () -> String,
    ) {
        mutableState.update { it.copy(loading = true, error = null) }
        viewModelScope.launch {
            requests.withLock {
                val reply = answer(call)
                val (settings, error) = reply?.let(RemoteReplies::parse) ?: (null to REMOTE_TRANSPORT_FAILED)
                mutableState.update { current ->
                    current.copy(
                        settings = settings ?: current.settings,
                        unread = reply == null,
                        loading = false,
                        error = error,
                        log = if (restarts && settings != null) emptyList() else current.log,
                    )
                }
                complete(settings)
            }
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
        REMOTE_TRANSPORT_CLOUDFLARE,
        R.string.remote_transport_cloudflare,
        R.string.remote_transport_cloudflare_body,
    ),
    TransportOption(
        REMOTE_TRANSPORT_EXTERNAL,
        R.string.remote_transport_external,
        R.string.remote_transport_external_body,
    ),
)

private const val TAILSCALE_ADMIN_DNS_URL = "https://login.tailscale.com/admin/dns"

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
    var tunnelToken by remember { mutableStateOf("") }
    var typedName by remember { mutableStateOf<String?>(null) }
    var activePairingCode by remember { mutableStateOf<String?>(null) }
    var activePairingExpiresMs by remember { mutableStateOf<Long?>(null) }
    var pairingRemainingSec by remember { mutableStateOf(0L) }
    var revoking by remember { mutableStateOf<RemoteClient?>(null) }
    var renaming by remember { mutableStateOf<RemoteClient?>(null) }
    var confirmClear by remember { mutableStateOf(false) }
    var pendingNotificationAction by remember { mutableStateOf<(() -> Unit)?>(null) }
    val configured = settings?.configured == true
    val showConfigForm = settings != null && (!configured || editing)
    val activeTransport = selectedTransport ?: settings?.transport ?: REMOTE_TRANSPORT_TAILSCALE_FUNNEL
    val isCloudflare = activeTransport == REMOTE_TRANSPORT_CLOUDFLARE
    val isTailscale = activeTransport != REMOTE_TRANSPORT_EXTERNAL && !isCloudflare
    val tokenSaved = settings?.transport == REMOTE_TRANSPORT_CLOUDFLARE
    val typedUrl = publicUrl ?: settings?.publicOrigin.orEmpty()
    val shownUrl = completedAddress(typedUrl, isCloudflare)
    val shownName = typedName ?: settings?.deviceName.orEmpty()
    val deviceName = TailscaleSetup.deviceName(shownName)
    val deviceNameValid = TailscaleSetup.isDeviceName(deviceName)
    val pairingCodeCopiedText = stringResource(R.string.remote_pair_code_copied)
    val loginLinkCopiedText = stringResource(R.string.remote_login_copied)
    val enableLinkCopiedText = stringResource(R.string.remote_enable_link_copied)

    // Clear the shown one-time pairing code as soon as the server consumes, invalidates or replaces it.
    LaunchedEffect(settings?.pairingExpiresMillis, settings?.state) {
        if (activePairingCode != null && (settings?.serving != true || settings.pairingExpiresMillis != activePairingExpiresMs)) {
            activePairingCode = null
            activePairingExpiresMs = null
            pairingRemainingSec = 0L
        }
    }

    // Live countdown while a pairing code is active.
    LaunchedEffect(activePairingCode, activePairingExpiresMs) {
        val expiresMs = activePairingExpiresMs ?: return@LaunchedEffect
        if (activePairingCode == null) return@LaunchedEffect
        while (true) {
            val remaining = ((expiresMs - System.currentTimeMillis()) / 1_000L).coerceAtLeast(0L)
            pairingRemainingSec = remaining
            if (remaining == 0L) {
                activePairingCode = null
                activePairingExpiresMs = null
                break
            }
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

    // An approved agent came over a route, though not always this tunnel's, so the step stays there.
    val agentApproved = !settings?.clients.isNullOrEmpty()
    val routeMismatch = settings?.state == REMOTE_ROUTE_MISMATCH
    var routeExpanded by rememberSaveable(agentApproved, routeMismatch) { mutableStateOf(!agentApproved || routeMismatch) }

    val starting = settings?.state == "starting"
    KeepCurrent(everyMillis = if (starting) 400 else 2_000) { viewModel.poll() }
    var logExpanded by rememberSaveable { mutableStateOf(false) }
    // Once the user opens or closes it, it stays as they left it until the next start.
    var logChosen by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(settings?.state) {
        when (settings?.state) {
            null -> Unit
            "starting", "failed" -> {
                logExpanded = true
                logChosen = false
            }
            else -> if (logExpanded && !logChosen) {
                delay(LOG_LINGERS_MILLIS)
                if (!logChosen) logExpanded = false
            }
        }
    }
    val lastCall = settings?.clients?.mapNotNull(RemoteClient::lastUsedMillis)?.maxOrNull()

    Scaffold(
        modifier = Modifier.testTag("route:RemoteAccess"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.remote_access_title)) },
                navigationIcon = { BackButton("route:RemoteAccess", back) },
            )
        },
        bottomBar = {
            finishSetup?.let { finish -> SetupFinishBar(called = lastCall != null, finish = finish, tag = "remote") }
        },
    ) { padding ->
        LazyColumn(modifier = Modifier.fillMaxSize().padding(padding)) {
            if (state.unread) {
                item { RouteError("remote", viewModel::refresh) }
            } else if (settings == null) {
                item { RouteLoading("remote") }
            }
            if (settings != null && configured) {
                item { GroupCard(Modifier.padding(16.dp)) {
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.remote_enabled)) },
                        supportingContent = {
                            Column {
                                Text(stringResource(if (state.unread) R.string.state_error else remoteStateLabel(settings)))
                                if (!state.unread && routeMismatch) {
                                    Text(
                                        stringResource(R.string.remote_route_target, settings.tunnelTarget.orEmpty()),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.error,
                                        modifier = Modifier.testTag("remote:route_target"),
                                    )
                                }
                                if (!state.unread && settings.state == "failed" && !settings.tsnetDetail.isNullOrBlank()) {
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
                            CheckSwitch(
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
                    if (state.log.isNotEmpty() && !state.unread) {
                        StartLog(state.log, logExpanded) {
                            logExpanded = !logExpanded
                            logChosen = true
                        }
                    }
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
                            modifier = Modifier.testTag("remote:notification_warning"),
                        )
                    }
                    if (!editing) {
                        GroupItem(
                            headlineContent = { Text(stringResource(R.string.remote_transport_section)) },
                            supportingContent = {
                                Column {
                                    Text(stringResource(transportTitle(settings.transport)))
                                    if (settings.transport == REMOTE_TRANSPORT_EXTERNAL || settings.transport == REMOTE_TRANSPORT_CLOUDFLARE) {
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
                } }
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
                        val offered = transportOptions.filter {
                            it.wire != REMOTE_TRANSPORT_CLOUDFLARE || settings?.cloudflaredAvailable == true || tokenSaved
                        }
                        offered.forEach { option ->
                            val selected = activeTransport == option.wire
                            Card(
                                shape = GroupShape,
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
                        if (isCloudflare) {
                            Text(stringResource(R.string.remote_cloudflare_step_create), style = MaterialTheme.typography.bodyMedium)
                            ExternalLinkRow(
                                R.string.remote_cloudflare_open,
                                CloudflareSetup.TUNNELS_URL,
                                "remote:cloudflare_open",
                                context::openWebPage,
                                context::copyText,
                            )
                            Text(stringResource(R.string.remote_cloudflare_step_paste), style = MaterialTheme.typography.bodyMedium)
                            val enterToken: (String) -> Unit = { tunnelToken = CloudflareSetup.token(it) ?: it }
                            val tokenFound = CloudflareSetup.token(tunnelToken) != null
                            OutlinedTextField(
                                value = tunnelToken,
                                onValueChange = enterToken,
                                label = {
                                    Text(
                                        stringResource(
                                            if (tokenSaved) R.string.remote_cloudflare_token_saved else R.string.remote_cloudflare_token,
                                        ),
                                    )
                                },
                                supportingText = if (tunnelToken.isBlank()) null else ({
                                    Text(
                                        stringResource(
                                            if (tokenFound) R.string.remote_cloudflare_token_found else R.string.remote_error_invalid_token,
                                        ),
                                    )
                                }),
                                isError = tunnelToken.isNotBlank() && !tokenFound,
                                singleLine = true,
                                visualTransformation = PasswordVisualTransformation(),
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                                modifier = Modifier.fillMaxWidth().testTag("remote:token"),
                            )
                            TextButton(
                                onClick = { context.clipboardText()?.let(enterToken) },
                                modifier = Modifier.testTag("remote:paste_token"),
                            ) { Text(stringResource(R.string.action_paste_clipboard)) }
                            Text(stringResource(R.string.remote_cloudflare_step_domain), style = MaterialTheme.typography.bodyMedium)
                        }
                        if (isTailscale) {
                            OutlinedTextField(
                                value = shownName,
                                onValueChange = { typedName = it },
                                label = { Text(stringResource(R.string.remote_device_name)) },
                                placeholder = { Text(TailscaleSetup.DEFAULT_DEVICE_NAME) },
                                supportingText = if (deviceNameValid) null else ({
                                    Text(stringResource(R.string.remote_error_invalid_device_name))
                                }),
                                isError = !deviceNameValid,
                                singleLine = true,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                                modifier = Modifier.fillMaxWidth().testTag("remote:device_name"),
                            )
                            if (settings?.isTailscale == true && configured && deviceName != settings.deviceName.orEmpty()) {
                                Text(
                                    stringResource(R.string.remote_device_name_changed),
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.error,
                                )
                            }
                        } else {
                            OutlinedTextField(
                                value = typedUrl,
                                onValueChange = { publicUrl = it },
                                label = { Text(stringResource(R.string.remote_public_url)) },
                                placeholder = { Text(if (isCloudflare) "example.com" else "https://phone.example.com") },
                                supportingText = if (shownUrl == typedUrl) null else ({
                                    Text(
                                        stringResource(R.string.remote_public_url_completed, shownUrl),
                                        modifier = Modifier.testTag("remote:url_completed"),
                                    )
                                }),
                                singleLine = true,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                                modifier = Modifier.fillMaxWidth().testTag("remote:url"),
                            )
                        }
                        if (!isTailscale && !isCloudflare) {
                            Text(
                                stringResource(R.string.remote_external_target, settings?.tunnelTarget ?: "http://127.0.0.1:8765"),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (!isTailscale && settings?.publicOrigin != null && publicUrl != null && shownUrl != settings.publicOrigin) {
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
                        val canSave = !state.loading && (if (isTailscale) deviceNameValid else shownUrl.isNotBlank()) &&
                            (!isCloudflare || CloudflareSetup.token(tunnelToken) != null || tokenSaved && tunnelToken.isBlank())
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(
                                onClick = {
                                    val saveAction = {
                                        viewModel.configure(
                                            activeTransport,
                                            if (isTailscale) "" else shownUrl,
                                            if (isCloudflare) tunnelToken else "",
                                            deviceName,
                                        ) { saved ->
                                            if (saved) {
                                                typedName = null
                                                publicUrl = null
                                                tunnelToken = ""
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
                                        typedName = null
                                        selectedTransport = null
                                        publicUrl = null
                                        tunnelToken = ""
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
                            shape = GroupShape,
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
                                        onClick = { context.openWebPage(authUrl) },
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
                            shape = GroupShape,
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
                                        onClick = { context.openWebPage(actionUrl) },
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
                if (settings.enabled && settings.serving && endpoint != null) {
                    val cloudflare = settings.transport == REMOTE_TRANSPORT_CLOUDFLARE
                    val firstStep = if (cloudflare) 2 else 1
                    if (cloudflare) {
                        item { RouteStepTitle(routeExpanded) { routeExpanded = !routeExpanded } }
                        if (routeExpanded) {
                            item { CloudflareRoute(settings, context::openWebPage, context::copyText) }
                        }
                    }
                    item { StepTitle(R.string.remote_step_add, "remote:step:add", firstStep) }
                    item { AgentHints(endpoint) }
                    item { StepTitle(R.string.remote_step_pair, "remote:step:pair", firstStep + 1) }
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
                    item { GroupCard(Modifier.padding(horizontal = 16.dp)) {
                        val copiedText = stringResource(R.string.remote_copied, stringResource(R.string.remote_endpoint))
                        GroupItem(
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
                    } }
                }
            }
            if (settings != null && configured) {
                item { SectionTitle(R.string.remote_clients_title, Modifier.padding(start = 16.dp, top = 24.dp)) }
                settings.authFailure?.let { failure ->
                    item { GroupCard(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp)) {
                        GroupItem(
                            headlineContent = { Text(stringResource(R.string.remote_auth_failure)) },
                            leadingContent = { RowIcon(R.drawable.ic_status_error, RowTone.Error) },
                            supportingContent = {
                                Text("${stringResource(authFailureLabel(failure.code))} · ${relative(failure.atMillis)}")
                            },
                            modifier = Modifier.testTag("remote:auth_failure"),
                        )
                    } }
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
                // A new address drops every approval, so all of these come in through the present connection.
                itemsIndexed(settings.clients, key = { _, client -> client.clientId }) { index, client ->
                    val name = client.name ?: stringResource(R.string.remote_unnamed_client)
                    val authorized = stringResource(R.string.remote_authorized_at, relative(client.authorizedMillis))
                    val lastUsed = client.lastUsedMillis?.let { stringResource(R.string.remote_last_used, relative(it)) }
                    GroupItem(
                        headlineContent = { Text(name) },
                        supportingContent = {
                            val through = stringResource(transportName(settings.transport))
                            Column {
                                Text(listOfNotNull(through, client.redirectHost.ifEmpty { null }).joinToString(" · "))
                                Text(listOfNotNull(authorized, lastUsed).joinToString(" · "))
                            }
                        },
                        leadingContent = { RowIcon(R.drawable.ic_smart_toy) },
                        trailingContent = {
                            ClientMenu(name, enabled = !state.loading, rename = { renaming = client }, revoke = { revoking = client })
                        },
                        modifier = Modifier.padding(horizontal = 16.dp).inGroup(index, settings.clients.size),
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

    renaming?.let { client ->
        var name by remember(client.clientId) { mutableStateOf(client.name.orEmpty()) }
        AlertDialog(
            onDismissRequest = { renaming = null },
            title = { Text(stringResource(R.string.remote_rename_title)) },
            text = {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    singleLine = true,
                    modifier = Modifier.testTag("remote:rename_name"),
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        viewModel.rename(client.clientId, name)
                        renaming = null
                    },
                    enabled = name.isNotBlank(),
                    modifier = Modifier.testTag("remote:rename_save"),
                ) { Text(stringResource(R.string.remote_save)) }
            },
            dismissButton = {
                TextButton(onClick = { renaming = null }) { Text(stringResource(android.R.string.cancel)) }
            },
        )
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
                    typedName = null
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
}

/** The name an agent shows for this phone, so the connector is recognizable later. */
private const val CONNECTOR_NAME = "DroidBridge"

/** A section of the public README. The anchor comes from its heading, so they change together. */
private const val COMMON_ERRORS = "https://github.com/zephyr7030/DroidBridge#common-errors"

/** One value an agent needs, copied rather than typed. */
private data class AgentValue(@StringRes val label: Int, val value: String)

/**
 * Where each agent takes this phone, as its menu path and the values it asks for. An agent set up
 * by a command, a file or a message gets that text, with the address already in it.
 */
private enum class RemoteAgent(val label: String?, @StringRes val path: Int, val values: (String) -> List<AgentValue>) {
    Claude("Claude", R.string.remote_agent_path_claude, { nameAndAddress(it) }),
    Gemini("Gemini", R.string.remote_agent_path_gemini, { listOf(AgentValue(R.string.remote_endpoint, it)) }),
    Muse("Muse", R.string.remote_agent_path_muse, {
        listOf(AgentValue(
            R.string.remote_agent_value_message,
            "Create a custom connector named $CONNECTOR_NAME for my remote MCP server: $it\n" +
                "Use Streamable HTTP and OAuth with dynamic client registration. " +
                "Send the header User-Agent: $CONNECTOR_NAME-Connector/1.0 with every request. " +
                "Then show me the Connect card.\n" +
                "If a step fails, read $COMMON_ERRORS before you try again, and tell me what to do.",
        ))
    }),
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
        GroupCard(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
            selected.values(endpoint).forEach { value ->
                val copiedText = stringResource(R.string.remote_copied, stringResource(value.label))
                GroupItem(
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
}

@Composable
private fun ClientMenu(name: String, enabled: Boolean, rename: () -> Unit, revoke: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }, enabled = enabled, modifier = Modifier.testTag("remote:client_menu")) {
            Icon(painterResource(R.drawable.ic_more_vert), stringResource(R.string.remote_client_menu, name))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.remote_rename)) },
                onClick = { open = false; rename() },
                modifier = Modifier.testTag("remote:rename"),
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.remote_revoke)) },
                onClick = { open = false; revoke() },
                colors = MenuDefaults.itemColors(textColor = MaterialTheme.colorScheme.error),
                modifier = Modifier.testTag("remote:revoke"),
            )
        }
    }
}

@Composable
private fun RouteStepTitle(expanded: Boolean, toggle: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = toggle).padding(end = 16.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.weight(1f)) { StepTitle(R.string.remote_step_route, "remote:step:route") }
        Icon(
            painterResource(if (expanded) R.drawable.ic_arrow_upward else R.drawable.ic_arrow_downward),
            contentDescription = null,
            modifier = Modifier.padding(top = 16.dp),
        )
    }
}

/** What the connection's program tells while it starts, open for as long as that takes. */
@Composable
private fun StartLog(lines: List<RemoteLogLine>, expanded: Boolean, toggle: () -> Unit) {
    GroupItem(
        headlineContent = { Text(stringResource(R.string.remote_start_log)) },
        trailingContent = {
            Icon(
                painterResource(if (expanded) R.drawable.ic_arrow_upward else R.drawable.ic_arrow_downward),
                contentDescription = null,
            )
        },
        modifier = Modifier.clickable(role = Role.Button, onClick = toggle).testTag("remote:start_log"),
    )
    AnimatedVisibility(expanded, enter = expandVertically() + fadeIn(), exit = shrinkVertically() + fadeOut()) {
        val scroll = rememberScrollState()
        // The newest line stays in view.
        LaunchedEffect(scroll.maxValue) { scroll.animateScrollTo(scroll.maxValue) }
        val time = remember { SimpleDateFormat("HH:mm:ss", Locale.ROOT) }
        SelectionContainer {
            Column(
                modifier = Modifier.fillMaxWidth().heightIn(max = 200.dp)
                    .background(MaterialTheme.colorScheme.surfaceContainer, MaterialTheme.shapes.extraSmall)
                    .verticalScroll(scroll).padding(horizontal = 16.dp, vertical = 12.dp).testTag("remote:start_log_lines"),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                lines.forEach { line ->
                    Text(
                        "${time.format(Date(line.atMillis))} ${line.text}",
                        style = MaterialTheme.typography.bodySmall,
                        fontFamily = FontFamily.Monospace,
                        color = if (line.error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

/** Long enough to see that it is connected before the log folds. */
private const val LOG_LINGERS_MILLIS = 3_000L

/** What to enter in Cloudflare's dashboard, so that the public address leads to this phone. */
@Composable
private fun CloudflareRoute(settings: RemoteSettings, open: (String) -> Unit, copy: (String) -> Unit) {
    Column(modifier = Modifier.fillMaxWidth().testTag("remote:cloudflare_route")) {
        Column(
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.remote_cloudflare_route_body),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            ExternalLinkRow(
                R.string.remote_cloudflare_open,
                CloudflareSetup.TUNNELS_URL,
                "remote:cloudflare_route_open",
                open,
                copy,
            )
        }
        val (subdomain, domain) = CloudflareSetup.hostname(settings.publicOrigin.orEmpty())
        GroupCard(Modifier.padding(horizontal = 16.dp)) {
            // The dashboard's own fields, in its order.
            listOf(
                R.string.remote_cloudflare_subdomain to subdomain,
                R.string.remote_cloudflare_domain to domain,
                R.string.remote_cloudflare_path to "",
                R.string.remote_cloudflare_service_url to settings.tunnelTarget.orEmpty(),
            ).forEach { (field, value) ->
                GroupItem(
                    headlineContent = { Text(stringResource(field)) },
                    supportingContent = { Text(value.ifEmpty { stringResource(R.string.remote_cloudflare_leave_empty) }) },
                    trailingContent = if (value.isEmpty()) null else ({
                        TextButton(onClick = { copy(value) }) { Text(stringResource(R.string.remote_copy)) }
                    }),
                )
            }
        }
        Text(
            stringResource(R.string.remote_cloudflare_route_finish),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        )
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
    REMOTE_TRANSPORT_CLOUDFLARE -> R.string.remote_transport_cloudflare
    else -> R.string.remote_transport_external
}

/** [transportTitle] without what helps to choose one. */
@StringRes
private fun transportName(transport: String): Int = when (transport) {
    REMOTE_TRANSPORT_TAILSCALE_FUNNEL -> R.string.remote_transport_funnel_name
    REMOTE_TRANSPORT_TAILSCALE_TAILNET -> R.string.remote_transport_tailnet_name
    else -> transportTitle(transport)
}

internal fun remoteStateLabel(settings: RemoteSettings?): Int = when (settings?.state) {
    "running" -> R.string.remote_state_running
    REMOTE_ROUTE_MISMATCH -> R.string.remote_state_route_mismatch
    "starting" -> R.string.tunnel_state_connecting
    "needs_login" -> R.string.remote_state_needs_login
    "funnel_unavailable" -> R.string.remote_state_funnel_unavailable
    "failed" -> R.string.remote_state_failed
    "paused" -> R.string.home_state_paused
    else -> R.string.remote_state_off
}

private fun authFailureLabel(code: String): Int = when (code) {
    "other_address" -> R.string.remote_auth_failure_other_address
    "code_unknown" -> R.string.remote_auth_failure_code_unknown
    "code_expired" -> R.string.remote_auth_failure_code_expired
    "redirect_mismatch" -> R.string.remote_auth_failure_redirect_mismatch
    "verifier_mismatch" -> R.string.remote_auth_failure_verifier_mismatch
    "other_client" -> R.string.remote_auth_failure_other_client
    "refresh_reused" -> R.string.remote_auth_failure_refresh_reused
    "refresh_expired" -> R.string.remote_auth_failure_refresh_expired
    "not_saved" -> R.string.remote_auth_failure_not_saved
    else -> R.string.remote_auth_failure_unknown
}

@StringRes
private fun errorLabel(error: String): Int = when (error) {
    "INVALID_URL" -> R.string.remote_error_invalid_url
    "INVALID_TOKEN" -> R.string.remote_error_invalid_token
    "INVALID_DEVICE_NAME" -> R.string.remote_error_invalid_device_name
    "INVALID_PIN" -> R.string.remote_error_invalid_pin
    "PIN_REQUIRED" -> R.string.remote_error_pin_required
    "FGS_START_REJECTED" -> R.string.remote_error_fgs_rejected
    "IO_ERROR" -> R.string.remote_error_io
    else -> R.string.remote_error_failed
}

private fun relative(millis: Long): String =
    DateUtils.getRelativeTimeSpanString(millis, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS).toString()
