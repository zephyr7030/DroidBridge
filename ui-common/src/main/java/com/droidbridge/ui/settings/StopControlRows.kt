package com.droidbridge.ui.settings

import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.CheckSwitch
import android.widget.Toast
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.RowIcon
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

/** [choice] is the last one the host told, and [current] whether it still answers. */
data class StopControlsUiState(
    val choice: StopControls? = null,
    val current: Boolean = false,
    val notSaved: Boolean = false,
)

class StopControlsViewModel(private val connection: RuntimeConnection) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(StopControlsUiState())
    val state: StateFlow<StopControlsUiState> = mutableState.asStateFlow()

    suspend fun poll() = requests.readIfFree {
        val told = answer { connection.stopControls() }?.let(StopControls::of)
        mutableState.update { it.copy(choice = told ?: it.choice, current = told != null) }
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

@Composable
internal fun StopControlRows(viewModel: StopControlsViewModel) {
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
    // Both ways are on until the user turns one off.
    val choice = state.choice ?: StopControls(button = true, volumeKeys = true)
    Toggle(
        R.string.settings_stop_button,
        R.string.settings_stop_button_summary,
        R.drawable.ic_stop_circle,
        "settings:stop_button",
        choice.button,
        state.current,
    ) { viewModel.change { copy(button = it) } }
    Toggle(
        R.string.settings_stop_volume,
        R.string.settings_stop_volume_summary,
        R.drawable.ic_volume_down,
        "settings:stop_volume",
        choice.volumeKeys,
        state.current,
    ) { viewModel.change { copy(volumeKeys = it) } }
}

@Composable
internal fun Toggle(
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
