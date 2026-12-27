package com.droidbridge.ui.activity

import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.inGroup
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.common.RowTone
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.clickable
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.ui.unit.dp
import androidx.compose.ui.text.style.TextOverflow
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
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
import androidx.navigation3.runtime.NavKey
import com.droidbridge.ui.R
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.rememberPageListState
import com.droidbridge.ui.common.RouteContent
import com.droidbridge.ui.common.RouteEmpty
import com.droidbridge.ui.common.RouteError
import com.droidbridge.ui.common.RouteLoading
import com.droidbridge.ui.common.readIfFree
import com.droidbridge.ui.common.routeContent
import com.droidbridge.ui.navigation.ActivityDetail
import com.droidbridge.ui.navigation.TaskDetail
import com.droidbridge.ui.product.activity.ActivityEntry
import com.droidbridge.ui.product.activity.ActivityOutcome
import com.droidbridge.ui.product.activity.ActivityFeed
import com.droidbridge.ui.product.activity.ActivityFeedReader
import com.droidbridge.ui.product.activity.FeedReading
import com.droidbridge.ui.product.activity.FeedRow
import com.droidbridge.ui.tasks.TaskRow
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

data class ActivityUiState(val feed: ActivityFeed? = null, val failed: Boolean = false)

class ActivityViewModel(private val feed: ActivityFeedReader) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(ActivityUiState())
    val state: StateFlow<ActivityUiState> = mutableState.asStateFlow()

    suspend fun poll() = requests.readIfFree { settle(feed.read()) }

    fun refresh() = request { feed.read() }

    fun clear() = request { feed.clear() }

    private fun request(call: suspend () -> FeedReading) {
        viewModelScope.launch { requests.withLock { settle(call()) } }
    }

    private fun settle(read: FeedReading) = mutableState.update { ActivityUiState(read.feed, read.failed) }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun ActivityRoute(viewModel: ActivityViewModel, openRow: (NavKey) -> Unit, back: () -> Unit) {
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
                    // Running work stays listed, so without anything else there is nothing to clear.
                    if (state.feed?.let { it.rows.size > it.activeCount } == true) {
                        IconButton(onClick = { clearing = true }, modifier = Modifier.testTag("activity:clear")) {
                            Icon(painterResource(R.drawable.ic_delete_sweep), stringResource(R.string.action_clear))
                        }
                    }
                },
            )
        },
    ) { padding ->
        val feed = state.feed
        Box(Modifier.fillMaxSize().padding(padding)) {
            when (routeContent(feed != null, state.failed, feed?.rows?.isEmpty() == true)) {
                RouteContent.Error -> RouteError("activity", viewModel::refresh)
                RouteContent.Loading -> RouteLoading("activity")
                RouteContent.Empty -> RouteEmpty("activity", R.drawable.ic_history, R.string.activity_empty)
                RouteContent.Content -> LazyColumn(Modifier.fillMaxSize(), rememberPageListState(), contentPadding = PaddingValues(16.dp)) {
                    // A list keeps its first row in place, so without this a new one would come in above the page.
                    item(key = "top") { Spacer(Modifier.height(1.dp)) }
                    if (state.failed) item { GroupCard(Modifier.padding(bottom = 16.dp)) { RouteError("activity", retry = null) } }
                    feedRows(feed?.rows.orEmpty(), openRow)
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

/** Each row on its own, so that opening a page builds only the ones on screen. */
internal fun LazyListScope.feedRows(rows: List<FeedRow>, openRow: (NavKey) -> Unit) {
    itemsIndexed(rows, key = { _, row -> row.key }, contentType = { _, row -> row::class }) { index, row ->
        val modifier = Modifier.animateItem().inGroup(index, rows.size)
        when (row) {
            is FeedRow.Task -> TaskRow(row.task, modifier) { openRow(TaskDetail(row.task.taskId)) }
            is FeedRow.Call -> {
                val page = row.entry.page()
                ActivityRow(row.entry, if (page == null) modifier else modifier.clickable { openRow(page) })
            }
        }
    }
}

/** Where more is told about a call than its row does. */
private fun ActivityEntry.page(): NavKey? = when {
    taskId != null -> TaskDetail(taskId)
    id != null && subject != null -> ActivityDetail(id)
    else -> null
}

@Composable
private fun ActivityRow(entry: ActivityEntry, modifier: Modifier) {
    GroupItem(
        modifier = modifier,
        headlineContent = { Text(taskName(entry.tool, entry.action, entry.step)) },
        supportingContent = {
            Column {
                entry.subject?.let { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                Text(entry.told())
                Text(instant(Instant.ofEpochMilli(entry.atEpochMs).toString()))
            }
        },
        leadingContent = { OutcomeIcon(entry) },
    )
}

/** How the work ended is told by the Task it started, not by the call that started it. */
private val ActivityEntry.started: Boolean get() = taskId != null && outcome == ActivityOutcome.Completed

/** Who made the call and how it ended. */
@Composable
internal fun ActivityEntry.told(): String {
    val outcome = if (started) R.string.activity_task_started else outcomeLabel(outcome)
    return "${agent ?: stringResource(R.string.home_mcp)} · ${stringResource(outcome)}"
}

@Composable
internal fun OutcomeIcon(entry: ActivityEntry) = RowIcon(
    if (entry.started) R.drawable.ic_status_schedule else outcomeIcon(entry.outcome),
    when {
        entry.started -> RowTone.Neutral
        entry.outcome == ActivityOutcome.Completed -> RowTone.Accent
        entry.outcome == ActivityOutcome.Failed -> RowTone.Error
        else -> RowTone.Neutral
    },
)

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
