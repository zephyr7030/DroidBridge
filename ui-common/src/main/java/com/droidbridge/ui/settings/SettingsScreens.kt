package com.droidbridge.ui.settings

import com.droidbridge.secondscreen.SecondScreenStart
import android.widget.Toast
import androidx.compose.ui.semantics.semantics
import com.droidbridge.ui.common.TabTopBar
import com.droidbridge.ui.mcp.agentConnectionLabel
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.product.home.AgentConnectionSummary
import com.droidbridge.ui.common.setupSummary
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.ui.input.nestedscroll.nestedScroll
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.RowChevron
import com.droidbridge.ui.common.SectionTitle
import com.droidbridge.ui.common.inGroup
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Arrangement
import com.droidbridge.ui.product.mcp.MCP_PROTOCOL_VERSION
import android.app.LocaleConfig
import android.app.LocaleManager
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.LocaleList
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.droidbridge.ui.common.AppIcon
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.product.about.LicenseEntry
import com.droidbridge.ui.product.maintenance.MaintenanceReplies
import com.droidbridge.ui.product.mcp.McpSettingsReplies
import com.droidbridge.ui.product.mcp.TunnelSettingsReplies
import com.droidbridge.ui.product.settings.ThemePreference
import com.droidbridge.ui.common.RefreshIndicator
import com.droidbridge.ui.common.RouteEmpty
import com.droidbridge.ui.common.RouteError
import com.droidbridge.ui.common.RowIcon
import java.io.File
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Opens a web page; a phone without a browser leaves the tap without effect rather than crashing. */
private fun openLink(context: android.content.Context, url: String) {
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (_: android.content.ActivityNotFoundException) {
    }
}

/** Where people can support the project; one page for both editions. */
private const val SUPPORT_URL = "https://ko-fi.com/zephyr7030"

enum class SettingsDestination { Capabilities, AgentConnections, Activity, Diagnostics, Updates, Data, About, Welcome }

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun SettingsRoute(
    theme: ThemePreference,
    setTheme: (ThemePreference) -> Unit,
    status: SettingsStatus,
    stopControls: StopControlsViewModel,
    open: (SettingsDestination) -> Unit,
) {
    var choosingTheme by rememberSaveable { mutableStateOf(false) }
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val context = LocalContext.current
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection).testTag("route:Settings"),
        topBar = { TabTopBar(title = { Text(stringResource(R.string.nav_settings)) }, scroll = scroll) },
    ) { padding ->
        LazyColumn(
            modifier = Modifier.fillMaxSize().padding(padding),
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            group(R.string.settings_group_connection) {
                Link(
                    R.string.capabilities_title,
                    R.drawable.ic_verified_user,
                    "settings:capabilities",
                    setupSummary(status.pendingSetup, status.checking),
                ) { open(SettingsDestination.Capabilities) }
                Link(
                    R.string.agent_connection_title,
                    R.drawable.ic_smart_toy,
                    "settings:agent",
                    status.agent?.let { agentConnectionLabel(it) } ?: stringResource(R.string.capabilities_checking),
                ) { open(SettingsDestination.AgentConnections) }
                Link(
                    R.string.activity_title,
                    R.drawable.ic_history,
                    "settings:activity",
                    stringResource(R.string.activity_summary),
                ) { open(SettingsDestination.Activity) }
            }
            group(R.string.settings_group_stop) { StopControlRows(stopControls) }
            group(R.string.settings_group_maintenance) {
                Link(
                    R.string.diagnostics_title,
                    R.drawable.ic_bug_report,
                    "settings:diagnostics",
                    stringResource(R.string.settings_diagnostics_summary),
                ) { open(SettingsDestination.Diagnostics) }
                Link(
                    R.string.settings_data,
                    R.drawable.ic_storage,
                    "settings:data",
                    // Only an edition with an Updates page keeps downloaded updates.
                    stringResource(
                        if (status.newerVersionAvailable != null) R.string.settings_data_summary else R.string.settings_data_summary_runtime,
                    ),
                ) { open(SettingsDestination.Data) }
            }
            group(R.string.settings_group_appearance) {
                LanguageItem()
                Link(
                    R.string.settings_theme,
                    R.drawable.ic_palette,
                    "settings:theme",
                    stringResource(themeLabel(theme)),
                ) { choosingTheme = true }
                SecondScreenStartItem()
            }
            group(R.string.settings_group_app) {
                Link(
                    R.string.settings_support,
                    R.drawable.ic_favorite,
                    "settings:support",
                    stringResource(R.string.settings_support_summary),
                ) { openLink(context, SUPPORT_URL) }
                if (status.offersSetupGuide) {
                    // Always reachable fallback into first-launch setup, whatever state the app is in.
                    Link(
                        R.string.settings_open_welcome,
                        R.drawable.ic_replay,
                        "settings:welcome",
                        stringResource(R.string.settings_welcome_summary),
                    ) { open(SettingsDestination.Welcome) }
                }
                Link(
                    R.string.settings_about,
                    R.drawable.ic_info,
                    "settings:about",
                    stringResource(R.string.settings_about_summary),
                ) { open(SettingsDestination.About) }
                status.newerVersionAvailable?.let { newer ->
                    Link(
                        R.string.settings_updates,
                        R.drawable.ic_system_update,
                        "settings:updates",
                        if (newer) {
                            stringResource(R.string.settings_updates_available)
                        } else {
                            stringResource(R.string.settings_updates_current, status.versionName)
                        },
                    ) { open(SettingsDestination.Updates) }
                }
            }
        }
    }
    if (choosingTheme) {
        ChoiceDialog(
            title = R.string.settings_theme,
            tag = "settings:theme",
            options = ThemePreference.entries,
            selected = theme,
            optionTag = ThemePreference::wireValue,
            label = { stringResource(themeLabel(it)) },
            onSelect = setTheme,
            onDismiss = { choosingTheme = false },
        )
    }
}

@Composable
private fun SecondScreenStartItem() {
    val context = LocalContext.current
    val start = remember { SecondScreenStart(context.filesDir) }
    var collapsed by remember { mutableStateOf(start.collapsed) }
    val notSaved = stringResource(R.string.remote_error_io)
    Toggle(
        R.string.settings_second_screen_collapsed,
        R.string.settings_second_screen_collapsed_summary,
        R.drawable.ic_picture_in_picture,
        "settings:second_screen_collapsed",
        collapsed,
        enabled = true,
    ) {
        if (!start.set(it)) Toast.makeText(context, notSaved, Toast.LENGTH_SHORT).show()
        collapsed = start.collapsed
    }
}

/**
 * The language list is the build-generated locale config, so adding a `values-<locale>` resource
 * folder adds a choice. The system stores the per-app locale; an empty list follows the system.
 */
@Composable
private fun LanguageItem() {
    val context = LocalContext.current
    val localeManager = remember { context.getSystemService(LocaleManager::class.java) }
    val supported = remember {
        LocaleConfig(context).takeIf { it.status == LocaleConfig.STATUS_SUCCESS }?.supportedLocales
    }
    var current by remember { mutableStateOf(localeManager.applicationLocales.takeUnless { it.isEmpty }?.get(0)) }
    var choosing by rememberSaveable { mutableStateOf(false) }
    val systemLabel = stringResource(R.string.language_system)
    Link(
        R.string.settings_language,
        R.drawable.ic_language,
        "settings:language",
        when {
            supported == null -> stringResource(R.string.state_error)
            else -> current?.let(::languageName) ?: systemLabel
        },
        enabled = supported != null,
    ) { choosing = true }
    if (choosing && supported != null) {
        ChoiceDialog(
            title = R.string.settings_language,
            tag = "settings:language",
            options = listOf<Locale?>(null) + List(supported.size()) { supported[it] },
            selected = current,
            optionTag = { it?.toLanguageTag() ?: "system" },
            label = { locale -> locale?.let(::languageName) ?: systemLabel },
            onSelect = { locale ->
                localeManager.applicationLocales = locale?.let { LocaleList(it) } ?: LocaleList.getEmptyLocaleList()
                current = localeManager.applicationLocales.takeUnless { it.isEmpty }?.get(0)
            },
            onDismiss = { choosing = false },
        )
    }
}

/** A language is always named in itself, so it stays recognizable whichever language is active. */
private fun languageName(locale: Locale): String =
    locale.getDisplayName(locale).replaceFirstChar { it.titlecase(locale) }

@Composable
private fun <T> ChoiceDialog(
    @StringRes title: Int,
    tag: String,
    options: List<T>,
    selected: T,
    optionTag: (T) -> String,
    label: @Composable (T) -> String,
    onSelect: (T) -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(title)) },
        text = {
            Column {
                options.forEach { value ->
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 56.dp)
                            .selectable(selected = selected == value, role = Role.RadioButton) {
                                onDismiss()
                                onSelect(value)
                            }
                            .testTag("$tag:${optionTag(value)}"),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(selected = selected == value, onClick = null)
                        Text(label(value), Modifier.padding(start = 16.dp))
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = {
            TextButton(onClick = onDismiss, modifier = Modifier.testTag("$tag:cancel")) {
                Text(stringResource(R.string.action_cancel))
            }
        },
    )
}

/** What the Settings rows report live, read once by the Main entry. */
data class SettingsStatus(
    /** The steps the capabilities page itself counts, which may be more than Home raises. */
    val pendingSetup: Int,
    val checking: Boolean,
    val agent: AgentConnectionSummary?,
    val versionName: String,
    /** Null for an edition without an Updates page. */
    val newerVersionAvailable: Boolean?,
    /** Whether the edition has a first-launch guide to reopen. */
    val offersSetupGuide: Boolean,
)

private fun LazyListScope.group(@StringRes title: Int, rows: @Composable () -> Unit) {
    item(key = title) {
        Column {
            SectionTitle(title)
            GroupCard { rows() }
        }
    }
}

/** Every row has a title, one line of state and a chevron, so all rows are the same height. */
@Composable
private fun Link(
    @StringRes title: Int,
    @DrawableRes icon: Int,
    tag: String,
    summary: String,
    enabled: Boolean = true,
    action: () -> Unit,
) {
    GroupItem(
        headlineContent = { Text(stringResource(title)) },
        supportingContent = { Text(summary, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        leadingContent = { RowIcon(icon) },
        trailingContent = { RowChevron() },
        modifier = Modifier.clickable(enabled = enabled, onClick = action).testTag(tag),
    )
}

@StringRes
private fun themeLabel(theme: ThemePreference): Int = when (theme) {
    ThemePreference.System -> R.string.theme_system
    ThemePreference.Light -> R.string.theme_light
    ThemePreference.Dark -> R.string.theme_dark
}

enum class DataAction(
    @StringRes val title: Int,
    @DrawableRes val icon: Int,
    @StringRes val dialogTitle: Int,
    @StringRes val dialogBody: Int,
    val tag: String,
) {
    ResetMcp(R.string.data_reset_mcp_credentials, R.drawable.ic_key_off, R.string.dialog_reset_mcp_title, R.string.dialog_reset_mcp_body, "reset_mcp_credentials"),
    ClearChatGpt(R.string.data_clear_chatgpt_credentials, R.drawable.ic_logout, R.string.dialog_clear_chatgpt_title, R.string.dialog_clear_chatgpt_body, "clear_chatgpt_credentials"),
    ResetRuntime(R.string.data_reset_runtime_data, R.drawable.ic_restart, R.string.dialog_reset_runtime_title, R.string.dialog_reset_runtime_body, "reset_runtime_data"),
    DeleteUpdates(R.string.data_delete_downloaded_updates, R.drawable.ic_delete_sweep, R.string.dialog_delete_updates_title, R.string.dialog_delete_updates_body, "delete_downloaded_updates"),
}

data class DataUiState(val confirming: DataAction? = null, val running: DataAction? = null, val failed: Boolean = false)

/** Data actions: each succeeds silently and fails only through the common error state. */
class DataViewModel(
    private val client: RuntimeConnection,
    /** The downloaded-updates cache of an edition with an Updates page. */
    private val updateCache: File?,
) : ViewModel() {
    private val mutableState = MutableStateFlow(DataUiState())
    val state: StateFlow<DataUiState> = mutableState.asStateFlow()

    val actions: List<DataAction> =
        DataAction.entries.filter { it != DataAction.DeleteUpdates || updateCache != null }

    fun request(action: DataAction) = mutableState.update { it.copy(confirming = action, failed = false) }

    fun dismiss() = mutableState.update { it.copy(confirming = null) }

    fun confirm() {
        val action = mutableState.value.confirming ?: return
        mutableState.value = DataUiState(running = action)
        viewModelScope.launch {
            val succeeded = when (action) {
                DataAction.ResetMcp -> runCatching { client.rotateMcpToken() }.getOrNull()
                    ?.let(McpSettingsReplies::settings) != null
                DataAction.ClearChatGpt -> runCatching { client.clearTunnel() }.getOrNull()
                    ?.let(TunnelSettingsReplies::settings)?.configured == false
                DataAction.ResetRuntime -> runCatching { client.resetRuntimeData() }.getOrNull()
                    ?.let(MaintenanceReplies::resetSucceeded) == true
                DataAction.DeleteUpdates -> updateCache != null && withContext(Dispatchers.IO) {
                    runCatching { updateCache.deleteRecursively() && !updateCache.exists() }.getOrDefault(false)
                }
            }
            mutableState.value = DataUiState(failed = !succeeded)
        }
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun DataRoute(viewModel: DataViewModel, back: () -> Unit) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    Scaffold(
        modifier = Modifier.testTag("route:Data"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.settings_data)) },
                navigationIcon = { BackButton("route:Data", back) },
                actions = { if (state.running != null) RefreshIndicator("data") },
            )
        },
    ) { padding ->
        LazyColumn(Modifier.fillMaxSize().padding(padding), contentPadding = PaddingValues(16.dp)) {
            if (state.failed) item { GroupCard(Modifier.padding(bottom = 16.dp)) { RouteError("data", retry = null) } }
            itemsIndexed(viewModel.actions) { index, action ->
                GroupItem(
                    headlineContent = { Text(stringResource(action.title)) },
                    leadingContent = { RowIcon(action.icon) },
                    modifier = Modifier.inGroup(index, viewModel.actions.size)
                        .clickable(enabled = state.running == null) { viewModel.request(action) }
                        .testTag("data:${action.tag}"),
                )
            }
        }
    }
    state.confirming?.let { action ->
        AlertDialog(
            onDismissRequest = viewModel::dismiss,
            title = { Text(stringResource(action.dialogTitle)) },
            text = { Text(stringResource(action.dialogBody)) },
            confirmButton = {
                TextButton(onClick = viewModel::confirm, modifier = Modifier.testTag("data:${action.tag}:confirm")) {
                    Text(stringResource(R.string.action_confirm))
                }
            },
            dismissButton = {
                TextButton(onClick = viewModel::dismiss, modifier = Modifier.testTag("data:${action.tag}:cancel")) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun AboutRoute(
    repositoryUrl: String?,
    openLicenses: () -> Unit,
    back: () -> Unit,
) {
    val context = LocalContext.current
    val packageInfo = remember { context.packageManager.getPackageInfo(context.packageName, 0) }
    Scaffold(
        modifier = Modifier.testTag("route:About"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.settings_about)) },
                navigationIcon = { BackButton("route:About", back) },
            )
        },
    ) { padding ->
        LazyColumn(Modifier.fillMaxSize().padding(padding), contentPadding = PaddingValues(16.dp)) {
            item {
                Column(
                    Modifier.fillMaxWidth().padding(vertical = 24.dp).semantics(mergeDescendants = true) {}.testTag("about:app"),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    AppIcon(Modifier.size(80.dp))
                    Text(
                        stringResource(R.string.app_name),
                        style = MaterialTheme.typography.headlineSmall,
                        modifier = Modifier.padding(top = 16.dp),
                    )
                    Text(
                        "${packageInfo.versionName} (${packageInfo.longVersionCode})",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            item { GroupCard {
                GroupItem(
                    headlineContent = { Text(stringResource(R.string.about_android_support)) },
                    supportingContent = {
                        Text("${stringResource(R.string.about_abi)}  ${Build.SUPPORTED_ABIS.firstOrNull().orEmpty()}")
                    },
                    leadingContent = { RowIcon(R.drawable.ic_android) },
                    modifier = Modifier.testTag("about:platform"),
                )
                GroupItem(
                    headlineContent = { Text(stringResource(R.string.about_mcp_protocol_version)) },
                    supportingContent = { Text(MCP_PROTOCOL_VERSION) },
                    leadingContent = { RowIcon(R.drawable.ic_tag) },
                    modifier = Modifier.testTag("about:mcp_protocol"),
                )
                GroupItem(
                    headlineContent = { Text(stringResource(R.string.about_licenses)) },
                    leadingContent = { RowIcon(R.drawable.ic_description) },
                    modifier = Modifier.clickable(onClick = openLicenses).testTag("about:licenses"),
                )
                repositoryUrl?.let { url ->
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.about_repository)) },
                        supportingContent = { Text(url) },
                        leadingContent = { RowIcon(R.drawable.ic_code) },
                        modifier = Modifier
                            .clickable { openLink(context, url) }
                            .testTag("about:repository"),
                    )
                }
            } }
        }
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun LicensesRoute(entries: List<LicenseEntry>, notices: () -> String, back: () -> Unit) {
    var showingNotices by rememberSaveable { mutableStateOf(false) }
    Scaffold(
        modifier = Modifier.testTag("route:Licenses"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.licenses_title)) },
                navigationIcon = { BackButton("route:Licenses", back) },
            )
        },
    ) { padding ->
        LazyColumn(Modifier.fillMaxSize().padding(padding), contentPadding = PaddingValues(16.dp)) {
            item {
                GroupCard(Modifier.padding(bottom = 16.dp)) {
                    GroupItem(
                        headlineContent = { Text(stringResource(R.string.about_third_party_notices)) },
                        leadingContent = { RowIcon(R.drawable.ic_description) },
                        modifier = Modifier.clickable { showingNotices = true }.testTag("licenses:third_party_notices"),
                    )
                }
            }
            if (entries.isEmpty()) {
                item { RouteEmpty("licenses", R.drawable.ic_description, R.string.licenses_empty) }
            } else {
                itemsIndexed(entries, key = { _, entry -> "${entry.name}@${entry.version}" }) { index, entry ->
                    GroupItem(
                        headlineContent = { Text(entry.name) },
                        supportingContent = { Text(entry.supportingText) },
                        modifier = Modifier.inGroup(index, entries.size).testTag("licenses:${entry.name}"),
                    )
                }
            }
        }
    }
    if (showingNotices) {
        AlertDialog(
            onDismissRequest = { showingNotices = false },
            title = { Text(stringResource(R.string.about_third_party_notices)) },
            text = {
                Box(Modifier.verticalScroll(rememberScrollState()).testTag("licenses:third_party_notices:text")) {
                    Text(notices())
                }
            },
            confirmButton = {
                TextButton(onClick = { showingNotices = false }, modifier = Modifier.testTag("licenses:third_party_notices:confirm")) {
                    Text(stringResource(R.string.action_confirm))
                }
            },
        )
    }
}

@Composable
fun BackButton(tag: String, back: () -> Unit) {
    IconButton(onClick = back, modifier = Modifier.testTag("$tag:back")) {
        Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.action_back))
    }
}

