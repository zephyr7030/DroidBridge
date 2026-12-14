package com.droidbridge.root

import android.content.ClipData
import android.content.ClipboardManager
import android.text.format.DateUtils
import android.widget.Toast
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.settings.BackButton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.longOrNull

/** The daemon's remote access settings as the page shows them. */
data class RemoteSettings(
    val configured: Boolean,
    val enabled: Boolean,
    val state: String,
    val publicOrigin: String?,
    val endpoint: String?,
    val tunnelTarget: String?,
    val clients: List<RemoteClient>,
)

data class RemoteClient(
    val clientId: String,
    val name: String?,
    val redirectHost: String,
    val authorizedMillis: Long,
    val lastUsedMillis: Long?,
)

data class RemoteUiState(
    val settings: RemoteSettings? = null,
    val loading: Boolean = false,
    /** The daemon's error code, or [TRANSPORT_FAILED] when no reply arrived. */
    val error: String? = null,
)

const val TRANSPORT_FAILED = "TRANSPORT_FAILED"

internal object RemoteReplies {
    /** The settings, or the error code the daemon answered with. */
    fun parse(reply: String): Pair<RemoteSettings?, String?> {
        val value = runCatching { Json.parseToJsonElement(reply).jsonObject }.getOrNull()
            ?: return null to TRANSPORT_FAILED
        value.text("error")?.let { return null to it }
        val settings = runCatching {
            RemoteSettings(
                configured = value.flag("configured")!!,
                enabled = value.flag("enabled")!!,
                state = value.text("state")!!,
                publicOrigin = value.text("public_origin"),
                endpoint = value.text("endpoint"),
                tunnelTarget = value.text("tunnel_target"),
                clients = (value["clients"] as? JsonArray).orEmpty().map { element ->
                    val client = element.jsonObject
                    RemoteClient(
                        clientId = client.text("client_id")!!,
                        name = client.text("client_name"),
                        redirectHost = client.text("redirect_host").orEmpty(),
                        authorizedMillis = client.number("authorized_ms")!!,
                        lastUsedMillis = client.number("last_used_ms"),
                    )
                },
            )
        }.getOrNull()
        return if (settings == null) null to TRANSPORT_FAILED else settings to null
    }

    private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull
    private fun JsonObject.flag(key: String): Boolean? = (this[key] as? JsonPrimitive)?.booleanOrNull
    private fun JsonObject.number(key: String): Long? = (this[key] as? JsonPrimitive)?.longOrNull
}

class RemoteAccessViewModel(private val connection: DaemonConnection) : ViewModel() {
    private val mutableState = MutableStateFlow(RemoteUiState())
    val state: StateFlow<RemoteUiState> = mutableState.asStateFlow()

    fun refresh() = call { connection.remoteSettings() }

    fun configure(publicUrl: String, pin: String?, complete: (Boolean) -> Unit) =
        call(complete) { connection.configureRemote(publicUrl, pin) }

    fun setEnabled(enabled: Boolean) = call { connection.setRemoteEnabled(enabled) }

    fun revoke(clientId: String) = call { connection.revokeRemoteClient(clientId) }

    fun clear() = call { connection.clearRemote() }

    private fun call(complete: (Boolean) -> Unit = {}, request: suspend () -> String) {
        mutableState.update { it.copy(loading = true, error = null) }
        viewModelScope.launch {
            val (settings, error) = runCatching { request() }
                .map(RemoteReplies::parse)
                .getOrElse { null to TRANSPORT_FAILED }
            mutableState.update { current ->
                RemoteUiState(settings = settings ?: current.settings, loading = false, error = error)
            }
            complete(settings != null)
        }
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun RemoteAccessRoute(viewModel: RemoteAccessViewModel, back: () -> Unit) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val settings = state.settings
    val context = LocalContext.current
    var publicUrl by remember { mutableStateOf<String?>(null) }
    var pin by remember { mutableStateOf("") }
    var revoking by remember { mutableStateOf<RemoteClient?>(null) }
    var confirmClear by remember { mutableStateOf(false) }
    val shownUrl = publicUrl ?: settings?.publicOrigin.orEmpty()
    val copiedText = stringResource(R.string.remote_copied)

    Scaffold(
        modifier = Modifier.testTag("route:RemoteAccess"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.remote_access_title)) },
                navigationIcon = { BackButton("route:RemoteAccess", R.string.remote_access_title, back) },
            )
        },
    ) { padding ->
        LazyColumn(modifier = Modifier.fillMaxSize().padding(padding)) {
            item {
                Text(
                    stringResource(R.string.remote_intro, settings?.tunnelTarget ?: "http://127.0.0.1:8766"),
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.padding(16.dp),
                )
            }
            if (settings != null && settings.configured) {
                item {
                    ListItem(
                        headlineContent = { Text(stringResource(R.string.remote_enabled)) },
                        supportingContent = { Text(stringResource(stateLabel(settings))) },
                        trailingContent = {
                            Switch(
                                checked = settings.enabled,
                                enabled = !state.loading,
                                onCheckedChange = viewModel::setEnabled,
                                modifier = Modifier.testTag("remote:enabled"),
                            )
                        },
                    )
                }
                settings.endpoint?.let { endpoint ->
                    item {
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
                                    modifier = Modifier.testTag("remote:copy"),
                                ) { Text(stringResource(R.string.remote_copy)) }
                            },
                        )
                    }
                }
                item { HorizontalDivider() }
            }
            item {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedTextField(
                        value = shownUrl,
                        onValueChange = { publicUrl = it },
                        label = { Text(stringResource(R.string.remote_public_url)) },
                        placeholder = { Text("https://phone.example.com") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                        modifier = Modifier.fillMaxWidth().testTag("remote:url"),
                    )
                    OutlinedTextField(
                        value = pin,
                        onValueChange = { pin = it },
                        label = {
                            Text(
                                stringResource(
                                    if (settings?.configured == true) R.string.remote_pin_keep else R.string.remote_pin,
                                ),
                            )
                        },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth().testTag("remote:pin"),
                    )
                    if (settings?.publicOrigin != null && publicUrl != null && publicUrl != settings.publicOrigin) {
                        Text(
                            stringResource(R.string.remote_saved_url_changed),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                        )
                    }
                    state.error?.let { error ->
                        Text(
                            stringResource(errorLabel(error)),
                            color = MaterialTheme.colorScheme.error,
                            modifier = Modifier.testTag("remote:error"),
                        )
                    }
                    Button(
                        onClick = {
                            viewModel.configure(shownUrl, pin.ifEmpty { null }) { saved ->
                                if (saved) {
                                    pin = ""
                                    publicUrl = null
                                }
                            }
                        },
                        enabled = !state.loading && shownUrl.isNotBlank(),
                        modifier = Modifier.testTag("remote:save"),
                    ) { Text(stringResource(R.string.remote_save)) }
                }
            }
            if (settings != null && settings.configured) {
                item { HorizontalDivider() }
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
                    publicUrl = null
                    pin = ""
                }) { Text(stringResource(R.string.remote_clear)) }
            },
            dismissButton = {
                TextButton(onClick = { confirmClear = false }) { Text(stringResource(android.R.string.cancel)) }
            },
        )
    }
    LaunchedEffect(Unit) { viewModel.refresh() }
}

private fun stateLabel(settings: RemoteSettings): Int = when (settings.state) {
    "running" -> R.string.remote_state_running
    "local_mcp_off" -> R.string.remote_state_local_mcp_off
    "failed" -> R.string.remote_state_failed
    else -> R.string.remote_state_off
}

private fun errorLabel(error: String): Int = when (error) {
    "INVALID_URL" -> R.string.remote_error_invalid_url
    "INVALID_PIN" -> R.string.remote_error_invalid_pin
    "PIN_REQUIRED" -> R.string.remote_error_pin_required
    "IO_ERROR" -> R.string.remote_error_io
    else -> R.string.remote_error_failed
}

private fun relative(millis: Long): String =
    DateUtils.getRelativeTimeSpanString(millis, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS).toString()
