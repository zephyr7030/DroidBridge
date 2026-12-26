package com.droidbridge.ui.settings

import android.widget.Toast
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.secondscreen.SecondScreenStart
import com.droidbridge.ui.R
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.CheckSwitch
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.common.SectionTitle
import com.droidbridge.ui.common.answer
import com.droidbridge.ui.common.readIfFree
import com.droidbridge.ui.product.settings.StopControls
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** [choice] is the last one the host told, [current] whether it still answers, and [unread] whether it did not. */
data class StopControlsUiState(
    val choice: StopControls? = null,
    val current: Boolean = false,
    val unread: Boolean = false,
    val notSaved: Boolean = false,
)

class StopControlsViewModel(private val connection: RuntimeConnection) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(StopControlsUiState())
    val state: StateFlow<StopControlsUiState> = mutableState.asStateFlow()

    init {
        // Before the page has slid in, so that no switch turns over in front of the user.
        viewModelScope.launch { poll() }
    }

    suspend fun poll() = requests.readIfFree {
        val told = answer { connection.stopControls() }?.let(StopControls::of)
        mutableState.update { it.copy(choice = told ?: it.choice, current = told != null, unread = told == null) }
    }

    /** Changes the choice as it is once every earlier change has been committed. */
    fun change(change: StopControls.() -> StopControls) {
        viewModelScope.launch {
            requests.withLock {
                val next = mutableState.value.choice?.change() ?: return@withLock
                val written = answer { connection.setStopControls(next.button, next.volumeKeys) }?.let(StopControls::of)
                mutableState.update { it.copy(choice = written ?: it.choice, notSaved = written == null) }
            }
        }
    }

    fun consumeNotSaved() = mutableState.update { it.copy(notSaved = false) }
}

/** How the user wants agents at work to be shown and stopped. */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun OperationPreferencesRoute(stopControls: StopControlsViewModel, back: () -> Unit) {
    Scaffold(
        modifier = Modifier.testTag("route:OperationPreferences"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.operation_preferences_title)) },
                navigationIcon = { BackButton("route:OperationPreferences", back) },
            )
        },
    ) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            Column {
                SectionTitle(R.string.settings_group_stop)
                GroupCard { StopControlRows(stopControls) }
            }
            Column {
                SectionTitle(R.string.settings_group_second_screen)
                GroupCard { SecondScreenStartItem() }
            }
        }
    }
}

@Composable
private fun StopControlRows(viewModel: StopControlsViewModel) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    KeepCurrent(viewModel) { viewModel.poll() }
    val context = LocalContext.current
    val notSaved = stringResource(R.string.remote_error_io)
    LaunchedEffect(state.notSaved) {
        if (state.notSaved) {
            Toast.makeText(context, notSaved, Toast.LENGTH_SHORT).show()
            viewModel.consumeNotSaved()
        }
    }
    // Both ways are on until the user turns one off; one that could not be read is not shown as on.
    val choice = state.choice ?: StopControls(button = !state.unread, volumeKeys = !state.unread)
    fun summary(@StringRes told: Int) = if (state.unread) R.string.state_unavailable else told
    Toggle(
        R.string.settings_stop_button,
        summary(R.string.settings_stop_button_summary),
        R.drawable.ic_stop_circle,
        "settings:stop_button",
        choice.button,
        state.current,
    ) { viewModel.change { copy(button = it) } }
    Toggle(
        R.string.settings_stop_volume,
        summary(R.string.settings_stop_volume_summary),
        R.drawable.ic_volume_down,
        "settings:stop_volume",
        choice.volumeKeys,
        state.current,
    ) { viewModel.change { copy(volumeKeys = it) } }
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

@Composable
private fun Toggle(
    @StringRes title: Int,
    @StringRes summary: Int,
    @DrawableRes icon: Int,
    tag: String,
    checked: Boolean,
    enabled: Boolean,
    onChange: (Boolean) -> Unit,
) {
    GroupItem(
        headlineContent = { Text(stringResource(title)) },
        supportingContent = { Text(stringResource(summary)) },
        leadingContent = { RowIcon(icon) },
        trailingContent = { CheckSwitch(checked, onCheckedChange = null, enabled = enabled) },
        modifier = Modifier
            .toggleable(checked, enabled = enabled, role = Role.Switch, onValueChange = onChange)
            .testTag(tag),
    )
}
