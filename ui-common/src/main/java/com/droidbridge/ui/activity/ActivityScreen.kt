package com.droidbridge.ui.activity

import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.inGroup
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.common.RowTone
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.ui.unit.dp
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.RouteContent
import com.droidbridge.ui.common.RouteEmpty
import com.droidbridge.ui.common.RouteError
import com.droidbridge.ui.common.RouteLoading
import com.droidbridge.ui.common.answer
import com.droidbridge.ui.common.readIfFree
import com.droidbridge.ui.common.routeContent
import com.droidbridge.ui.product.activity.ActivityEntry
import com.droidbridge.ui.product.activity.ActivityOutcome
import com.droidbridge.ui.product.activity.ActivityReplies
import com.droidbridge.ui.settings.BackButton
import com.droidbridge.ui.tasks.instant
import com.droidbridge.ui.tasks.taskName
import java.time.Instant
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

data class ActivityUiState(val entries: List<ActivityEntry>? = null, val failed: Boolean = false)

class ActivityViewModel(private val connection: RuntimeConnection) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(ActivityUiState())
    val state: StateFlow<ActivityUiState> = mutableState.asStateFlow()

    suspend fun poll() = requests.readIfFree { settle(answer { connection.activity() }) }

    fun refresh() = request { connection.activity() }

    fun clear() = request { connection.clearActivity() }

    private fun request(call: suspend () -> String) {
        viewModelScope.launch { requests.withLock { settle(answer(call)) } }
    }

    private fun settle(reply: String?) {
        val entries = reply?.let(ActivityReplies::entries)
        mutableState.update { ActivityUiState(entries ?: it.entries, failed = entries == null) }
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun ActivityRoute(viewModel: ActivityViewModel, back: () -> Unit) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    var clearing by rememberSaveable { mutableStateOf(false) }
    KeepCurrent { viewModel.poll() }
    Scaffold(
        modifier = Modifier.testTag("route:Activity"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.activity_title)) },
                navigationIcon = { BackButton("route:Activity", back) },
                actions = {
                    if (!state.entries.isNullOrEmpty()) {
                        IconButton(onClick = { clearing = true }, modifier = Modifier.testTag("activity:clear")) {
                            Icon(painterResource(R.drawable.ic_delete_sweep), stringResource(R.string.action_clear))
                        }
                    }
                },
            )
        },
    ) { padding ->
        val entries = state.entries
        Box(Modifier.fillMaxSize().padding(padding)) {
            when (routeContent(entries != null, state.failed, entries?.isEmpty() == true)) {
                RouteContent.Error -> RouteError("activity", viewModel::refresh)
                RouteContent.Loading -> RouteLoading("activity")
                RouteContent.Empty -> RouteEmpty("activity", R.drawable.ic_history, R.string.activity_empty)
                RouteContent.Content -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp)) {
                    if (state.failed) item { GroupCard(Modifier.padding(bottom = 16.dp)) { RouteError("activity", retry = null) } }
                    itemsIndexed(entries.orEmpty()) { index, entry ->
                        ActivityRow(entry, Modifier.inGroup(index, entries.orEmpty().size))
                    }
                }
            }
        }
    }
    if (clearing) {
        AlertDialog(
            onDismissRequest = { clearing = false },
            title = { Text(stringResource(R.string.dialog_clear_activity_title)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        clearing = false
                        viewModel.clear()
                    },
                    modifier = Modifier.testTag("activity:clear:confirm"),
                ) { Text(stringResource(R.string.action_clear)) }
            },
            dismissButton = {
                TextButton(onClick = { clearing = false }, modifier = Modifier.testTag("activity:clear:cancel")) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}

@Composable
internal fun ActivityRow(entry: ActivityEntry, modifier: Modifier) {
    // How the work ended is told by the Task it started, not by the call that started it.
    val started = entry.taskId != null && entry.outcome == ActivityOutcome.Completed
    val outcome = if (started) R.string.activity_task_started else outcomeLabel(entry.outcome)
    GroupItem(
        modifier = modifier,
        headlineContent = { Text(taskName(entry.tool, entry.action)) },
        supportingContent = {
            Column {
                Text("${entry.agent ?: stringResource(R.string.home_mcp)} · ${stringResource(outcome)}")
                Text(instant(Instant.ofEpochMilli(entry.atEpochMs).toString()))
            }
        },
        leadingContent = {
            RowIcon(
                if (started) R.drawable.ic_status_schedule else outcomeIcon(entry.outcome),
                when {
                    started -> RowTone.Neutral
                    entry.outcome == ActivityOutcome.Completed -> RowTone.Accent
                    entry.outcome == ActivityOutcome.Failed -> RowTone.Error
                    else -> RowTone.Neutral
                },
            )
        },
    )
}

@StringRes
private fun outcomeLabel(outcome: ActivityOutcome): Int = when (outcome) {
    ActivityOutcome.Completed -> R.string.task_state_completed
    ActivityOutcome.Failed -> R.string.task_state_failed
    ActivityOutcome.Unknown -> R.string.activity_unknown
}

@DrawableRes
private fun outcomeIcon(outcome: ActivityOutcome): Int = when (outcome) {
    ActivityOutcome.Completed -> R.drawable.ic_status_success
    ActivityOutcome.Failed -> R.drawable.ic_status_error
    ActivityOutcome.Unknown -> R.drawable.ic_status_unknown
}
