package com.droidbridge.ui.settings

import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.CheckSwitch
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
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
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** The committed choice, or none while the host does not tell it. */
class StopControlsViewModel(private val connection: RuntimeConnection) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow<StopControls?>(null)
    val state: StateFlow<StopControls?> = mutableState.asStateFlow()

    suspend fun poll() = requests.readIfFree { settle(answer { connection.stopControls() }) }

    /** Changes the choice as it is once every earlier change has been committed. */
    fun change(change: StopControls.() -> StopControls) {
        viewModelScope.launch {
            requests.withLock {
                val next = mutableState.value?.change() ?: return@withLock
                settle(answer { connection.setStopControls(next.button, next.volumeKeys) })
            }
        }
    }

    private fun settle(reply: String?) {
        mutableState.value = reply?.let(StopControls::of)
    }
}

@Composable
internal fun StopControlRows(viewModel: StopControlsViewModel) {
    val choice by viewModel.state.collectAsStateWithLifecycle()
    KeepCurrent(viewModel) { viewModel.poll() }
    Toggle(
        R.string.settings_stop_button,
        R.string.settings_stop_button_summary,
        R.drawable.ic_stop_circle,
        "settings:stop_button",
        choice?.button,
    ) { viewModel.change { copy(button = it) } }
    Toggle(
        R.string.settings_stop_volume,
        R.string.settings_stop_volume_summary,
        R.drawable.ic_volume_down,
        "settings:stop_volume",
        choice?.volumeKeys,
    ) { viewModel.change { copy(volumeKeys = it) } }
}

@Composable
private fun Toggle(
    @StringRes title: Int,
    @StringRes summary: Int,
    @DrawableRes icon: Int,
    tag: String,
    checked: Boolean?,
    onChange: (Boolean) -> Unit,
) {
    GroupItem(
        headlineContent = { Text(stringResource(title)) },
        supportingContent = { Text(stringResource(summary)) },
        leadingContent = { RowIcon(icon) },
        trailingContent = { CheckSwitch(checked == true, onCheckedChange = null, enabled = checked != null) },
        modifier = Modifier
            .toggleable(checked == true, enabled = checked != null, role = Role.Switch, onValueChange = onChange)
            .testTag(tag),
    )
}
