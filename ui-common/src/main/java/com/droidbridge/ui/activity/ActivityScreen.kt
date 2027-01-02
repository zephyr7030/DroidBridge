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
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.activity.compose.BackHandler
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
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
import com.droidbridge.ui.product.activity.ActivityLog
import com.droidbridge.ui.product.activity.ActivitySearch
import com.droidbridge.ui.tasks.TaskRow
import com.droidbridge.ui.settings.BackButton
import com.droidbridge.ui.tasks.instant
import com.droidbridge.ui.tasks.taskName
import com.droidbridge.ui.tasks.taskNames
import java.time.Instant
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** [query] is what [feed] was searched for, and [older] tells that more rows follow it. */
data class ActivityUiState(
    val feed: ActivityFeed? = null,
    val failed: Boolean = false,
    val query: String? = null,
    val older: Boolean = false,
)

class ActivityViewModel(private val feed: ActivityFeedReader) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(ActivityUiState())
    val state: StateFlow<ActivityUiState> = mutableState.asStateFlow()

    private var search: ActivitySearch? = null
    private var log: ActivityLog? = null

    suspend fun poll() = requests.readIfFree { settle(feed.read(search, log)) }

    fun refresh() = request { feed.read(search, log) }

    fun clear() = request { feed.clear() }

    fun search(asked: ActivitySearch?) {
        viewModelScope.launch {
            requests.withLock {
                if (asked == search) return@launch
                search = asked
                log = null
                settle(feed.read(asked))
            }
        }
    }

    /** Reads the rows after the last one. */
    suspend fun more() = requests.withLock {
        log?.takeIf(ActivityLog::older)?.let { settle(feed.older(search, it)) }
    }

    private fun request(call: suspend () -> FeedReading) {
        viewModelScope.launch { requests.withLock { settle(call()) } }
    }

    private fun settle(read: FeedReading) {
        log = read.log
        mutableState.value = ActivityUiState(read.feed, read.failed, search?.query, read.log?.older == true)
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun ActivityRoute(viewModel: ActivityViewModel, openRow: (NavKey) -> Unit, back: () -> Unit) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    var clearing by rememberSaveable { mutableStateOf(false) }
    // What is typed in the search, or null while there is none.
    var query by rememberSaveable { mutableStateOf<String?>(null) }
    val resources = LocalResources.current
    KeepCurrent { viewModel.poll() }
    LaunchedEffect(query, resources) {
        val asked = query?.trim().orEmpty()
        if (asked.isNotEmpty()) delay(TYPING_MILLIS)
        viewModel.search(
            asked.takeIf(String::isNotEmpty)?.let {
                ActivitySearch(it, taskNames(resources), resources.getString(R.string.home_mcp))
            },
        )
    }
    BackHandler(enabled = query != null) { query = null }
    Scaffold(
        modifier = Modifier.testTag("route:Activity"),
        topBar = {
            TopAppBar(
                title = {
                    val typed = query
                    if (typed == null) Text(stringResource(R.string.activity_title)) else SearchField(typed) { query = it }
                },
                navigationIcon = { BackButton("route:Activity") { if (query == null) back() else query = null } },
                actions = {
                    if (query != null) return@TopAppBar
                    if (state.feed?.rows?.isNotEmpty() == true) {
                        IconButton(onClick = { query = "" }, modifier = Modifier.testTag("activity:search")) {
                            Icon(painterResource(R.drawable.ic_search), stringResource(R.string.action_search))
                        }
                    }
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
                RouteContent.Empty ->
                    if (state.query == null) RouteEmpty("activity", R.drawable.ic_history, R.string.activity_empty)
                    else RouteEmpty("activity:search", R.drawable.ic_search, R.string.activity_no_match)
                // Each search starts at its top.
                RouteContent.Content -> key(state.query) {
                    LazyColumn(Modifier.fillMaxSize(), rememberPageListState(), contentPadding = PaddingValues(16.dp)) {
                        // A list keeps its first row in place, so without this a new one would come in above the page.
                        item(key = "top") { Spacer(Modifier.height(1.dp)) }
                        if (state.failed) item { GroupCard(Modifier.padding(bottom = 16.dp)) { RouteError("activity", retry = null) } }
                        feedRows(feed?.rows.orEmpty(), openRow)
                        if (state.older) {
                            item(key = "older") {
                                Spacer(Modifier.height(1.dp))
                                LaunchedEffect(feed?.rows?.size, state.failed) { viewModel.more() }
                            }
                        }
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

private const val TYPING_MILLIS = 300L

@Composable
private fun SearchField(typed: String, type: (String) -> Unit) {
    val focus = remember { FocusRequester() }
    TextField(
        value = typed,
        onValueChange = type,
        placeholder = { Text(stringResource(R.string.action_search)) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        colors = TextFieldDefaults.colors(
            focusedContainerColor = Color.Transparent,
            unfocusedContainerColor = Color.Transparent,
            focusedIndicatorColor = Color.Transparent,
            unfocusedIndicatorColor = Color.Transparent,
        ),
        modifier = Modifier.fillMaxWidth().focusRequester(focus).testTag("activity:query"),
    )
    // Not when the user comes back to what they found.
    LaunchedEffect(Unit) { if (typed.isEmpty()) focus.requestFocus() }
}

/**
 * Each row on its own, so that opening a page builds only the ones on screen. [attached] rows keep to
 * what moves above them instead of catching up with it.
 */
internal fun LazyListScope.feedRows(rows: List<FeedRow>, openRow: (NavKey) -> Unit, attached: Boolean = false) {
    itemsIndexed(rows, key = { _, row -> row.key }, contentType = { _, row -> row::class }) { index, row ->
        val placed = if (attached) Modifier.animateItem(placementSpec = null) else Modifier.animateItem()
        val modifier = placed.inGroup(index, rows.size)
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
    taskId != null -> TaskDetail(taskId, id)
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
