package com.droidbridge.ui.diagnostics

import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.remember
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.SectionTitle
import com.droidbridge.ui.common.RowTone
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.ui.unit.dp
import android.content.ContentResolver
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import com.droidbridge.ui.common.KeepCurrent
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.inGroup
import com.droidbridge.ui.product.diagnostics.DiagnosticsExport
import com.droidbridge.ui.product.diagnostics.FaultFileRead
import com.droidbridge.ui.product.diagnostics.FaultFileStatus
import com.droidbridge.ui.common.RefreshIndicator
import com.droidbridge.ui.common.RouteError
import com.droidbridge.ui.settings.BackButton
import java.time.Instant
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject

/**
 * The default-process S-SEC-005 export path, shared by Diagnostics and MaintenanceRecovery. A
 * missing binding, a Service refusal or the deadline all make the live snapshot unavailable.
 */
class DiagnosticsExporter(
    private val client: RuntimeConnection,
    /** Reads the host's S-SEC-005 fault files from wherever that host keeps them. */
    private val readFaultFiles: suspend () -> Map<String, FaultFileRead>,
    private val productVersions: JsonObject,
    private val releaseIdentifiers: JsonObject,
) {
    suspend fun liveSnapshot(): String? =
        withTimeoutOrNull(LIVE_DEADLINE_MILLIS) { runCatching { client.diagnosticsSnapshot() }.getOrNull() }

    suspend fun faultFiles(): Map<String, FaultFileRead> =
        withContext(Dispatchers.IO) { readFaultFiles() }

    fun fileName(): String = DiagnosticsExport.fileName(Instant.now())

    /** Builds a fresh export and writes it to the user-selected document; false leaves no claimed export. */
    suspend fun write(uri: Uri, resolver: ContentResolver): Boolean {
        val encoded = runCatching {
            DiagnosticsExport.build(Instant.now(), productVersions, liveSnapshot(), faultFiles(), releaseIdentifiers)
        }.getOrNull() ?: return false
        return withContext(Dispatchers.IO) {
            runCatching {
                checkNotNull(resolver.openOutputStream(uri, "wt")).use { it.write(encoded.encodeToByteArray()) }
            }.isSuccess
        }
    }

    private companion object {
        /** The Service bounds its own read to 2000 ms; this covers the Binder round trip. */
        const val LIVE_DEADLINE_MILLIS = 2_500L
    }
}

data class DiagnosticsUiState(
    val live: JsonObject? = null,
    val liveLoaded: Boolean = false,
    val faults: Map<String, FaultFileRead>? = null,
    val exporting: Boolean = false,
    val exportFailed: Boolean = false,
) {
    val faultsRead: Boolean
        get() = faults?.values?.all { it.status == FaultFileStatus.Ok || it.status == FaultFileStatus.Missing } == true
}

class DiagnosticsViewModel(private val exporter: DiagnosticsExporter) : ViewModel() {
    private val mutableState = MutableStateFlow(DiagnosticsUiState())
    val state: StateFlow<DiagnosticsUiState> = mutableState.asStateFlow()

    /** Reads until everything has been read once: the host may come up while the page is open. */
    suspend fun poll() {
        val shown = state.value
        if (shown.live?.get("status") is JsonObject && shown.faultsRead) return
        val faults = exporter.faultFiles()
        mutableState.update { it.copy(faults = faults) }
        val live = exporter.liveSnapshot()?.let { reply -> runCatching { Json.parseToJsonElement(reply).jsonObject }.getOrNull() }
        mutableState.update { it.copy(live = live, liveLoaded = true) }
    }

    fun fileName(): String = exporter.fileName()

    fun export(uri: Uri?, resolver: ContentResolver) {
        if (uri == null) return
        mutableState.update { it.copy(exporting = true, exportFailed = false) }
        viewModelScope.launch {
            val written = exporter.write(uri, resolver)
            mutableState.update { it.copy(exporting = false, exportFailed = !written) }
        }
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun DiagnosticsRoute(viewModel: DiagnosticsViewModel, apkVersion: String, back: () -> Unit) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val resolver = LocalContext.current.contentResolver
    val createDocument = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(JSON_MIME)) { uri ->
        viewModel.export(uri, resolver)
    }
    KeepCurrent { viewModel.poll() }
    Scaffold(
        modifier = Modifier.testTag("route:Diagnostics"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.diagnostics_title)) },
                navigationIcon = { BackButton("route:Diagnostics", back) },
                actions = { if (!state.liveLoaded || state.exporting) RefreshIndicator("diagnostics") },
            )
        },
    ) { padding ->
        val status = state.live?.get("status") as? JsonObject
        val session = state.live?.get("session") as? JsonObject
        val runtimeHost = status.child("components")?.child("runtime_host")
        val magisk = status.child("components")?.child("magisk")
        val failures = remember(state.faults) {
            state.faults.orEmpty().values
                .flatMap { read -> read.records.orEmpty().mapNotNull { it as? JsonObject } }
                .sortedByDescending { it.text("at") }
        }
        val absent = stringResource(if (state.liveLoaded) R.string.state_unavailable else R.string.state_loading)
        LazyColumn(Modifier.fillMaxSize().padding(padding), contentPadding = PaddingValues(16.dp)) {
            // Exporting is what most people open this page for, so it comes before the facts.
            item {
                GroupCard {
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.action_export_diagnostics)) },
                        leadingContent = { RowIcon(R.drawable.ic_download) },
                        modifier = Modifier
                            .clickable(enabled = !state.exporting) { createDocument.launch(viewModel.fileName()) }
                            .testTag("diagnostics:export"),
                    )
                    if (state.exportFailed) RouteError("diagnostics:export", retry = null)
                }
            }
            item { GroupCard(Modifier.padding(top = 16.dp)) {
                Fact(R.string.diag_apk_version, apkVersion, absent, "apk_version", R.drawable.ic_android)
                val host = runtimeHost.text("host") ?: session.text("host")
                if (host == "magisk_backend") {
                    val provider = when (session.text("root_provider")) {
                        "magisk" -> "Magisk"
                        "kernelsu" -> "KernelSU"
                        "apatch" -> "APatch"
                        else -> absent
                    }
                    Fact(R.string.diag_runtime_host, stringResource(R.string.diag_root_backend), absent, "runtime_host", R.drawable.ic_memory)
                    Fact(R.string.diag_root_provider, provider, absent, "root_provider", R.drawable.ic_verified_user)
                    val supervision = when (session.text("supervision")) {
                        "init" -> "Android init"
                        "supervisor" -> stringResource(R.string.diag_builtin_supervisor)
                        else -> null
                    }
                    Fact(R.string.diag_supervision, supervision, absent, "supervision", R.drawable.ic_terminal)
                } else {
                    Fact(R.string.diag_runtime_host, host, absent, "runtime_host", R.drawable.ic_memory)
                }
                Fact(R.string.diag_component_version, runtimeHost.text("component_version"), absent, "component_version", R.drawable.ic_extension)
                magisk.text("daemon_version")?.let { Fact(R.string.diag_daemon_version, it, absent, "daemon_version", R.drawable.ic_terminal) }
                magisk.text("module_version")?.let { Fact(R.string.diag_module_version, it, absent, "module_version", R.drawable.ic_extension) }
                Fact(R.string.mcp_protocol_version, runtimeHost.text("protocol_version"), absent, "protocol", R.drawable.ic_tag)
                Fact(R.string.diag_store_schema, runtimeHost.text("store_schema_version"), absent, "store_schema", R.drawable.ic_storage)
                run {
                    val runtime = status.child("runtime")
                    val readiness = runtime.text("readiness")?.let { value -> runtime.text("reason")?.let { "$value $it" } ?: value }
                    Fact(R.string.diag_runtime_readiness, readiness ?: session.text("start_failure"), absent, "runtime_readiness", R.drawable.ic_monitor_heart)
                }
                run {
                    val compatibility = status.child("compatibility")
                    val value = compatibility?.entries?.joinToString { (key, fact) -> "$key=${(fact as? JsonPrimitive)?.contentOrNull}" }
                    Fact(R.string.diag_ipc_compatibility, value, absent, "ipc_compatibility", R.drawable.ic_link)
                }
                run {
                    val facts = listOfNotNull(status.child("grants"), status.child("capabilities"))
                        .flatMap { it.entries }
                        .joinToString("\n") { (key, fact) ->
                            val entry = fact as? JsonObject
                            listOfNotNull(key, entry.text("state"), entry.text("reason")).joinToString(" ")
                        }
                    Fact(R.string.diag_capability_facts, facts.ifEmpty { null }, absent, "capability_facts", R.drawable.ic_verified_user)
                }
            } }
            item { SectionTitle(R.string.diag_recent_failures, Modifier.padding(top = 16.dp).testTag("diagnostics:recent_failures")) }
            if (state.faults != null && failures.isEmpty()) {
                item {
                    GroupCard {
                        GroupItem(
                            headlineContent = {
                                Text(stringResource(if (state.faultsRead) R.string.diagnostics_no_failures else R.string.state_unavailable))
                            },
                            leadingContent = {
                                RowIcon(if (state.faultsRead) R.drawable.ic_status_success else R.drawable.ic_status_unknown)
                            },
                            modifier = Modifier.testTag("diagnostics:empty"),
                        )
                    }
                }
            }
            itemsIndexed(failures) { index, record ->
                GroupItem(
                    headlineContent = { Text(listOfNotNull(record.text("component"), record.text("code")).joinToString(" ")) },
                    leadingContent = { RowIcon(R.drawable.ic_status_error, RowTone.Error) },
                    supportingContent = {
                        Text(
                            listOfNotNull(record.text("phase"), record.text("at"), record.text("repeat_count")?.let { "x$it" })
                                .joinToString(" "),
                        )
                    },
                    modifier = Modifier.inGroup(index, failures.size).testTag("diagnostics:failure:${record.text("record_id")}"),
                )
            }
        }
    }
}

/** A technical fact row; a missing live value shows [absent] rather than a guess. */
@Composable
private fun Fact(@StringRes title: Int, value: String?, absent: String, tag: String, @DrawableRes icon: Int) {
    GroupItem(
        headlineContent = { Text(stringResource(title)) },
        leadingContent = { RowIcon(icon) },
        supportingContent = { Text(value ?: absent) },
        modifier = Modifier.testTag("diagnostics:$tag"),
    )
}

private fun JsonObject?.child(key: String): JsonObject? = this?.get(key) as? JsonObject

private fun JsonObject?.text(key: String): String? = (this?.get(key) as? JsonPrimitive)?.contentOrNull

internal const val JSON_MIME = "application/json"
