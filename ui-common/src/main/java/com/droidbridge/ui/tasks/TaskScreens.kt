package com.droidbridge.ui.tasks

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.runtime.remember
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.common.RowTone
import com.droidbridge.ui.product.runtime.PublicResult
import android.content.res.Resources
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.settings.BackButton
import com.droidbridge.ui.product.tasks.TaskPresentation
import com.droidbridge.ui.product.tasks.TaskRepository
import com.droidbridge.ui.product.tasks.TaskSnapshot
import com.droidbridge.ui.product.tasks.TaskSummary
import com.droidbridge.ui.common.RefreshIndicator
import com.droidbridge.ui.common.RouteContent
import com.droidbridge.ui.common.routeContent
import com.droidbridge.ui.common.showsRefresh
import com.droidbridge.ui.common.RouteError
import com.droidbridge.ui.common.RouteLoading
import java.time.ZoneId
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import com.droidbridge.ui.common.KeepCurrent
import com.droidbridge.ui.common.readIfFree
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

data class TaskDetailUiState(
    val snapshot: TaskSnapshot? = null,
    /** The last read got no answer, so [snapshot] only says what was true before. */
    val unread: Boolean = false,
    val refreshing: Boolean = false,
    val notFound: Boolean = false,
    val cancelFailed: Boolean = false,
)

class TaskDetailViewModel(
    private val repository: TaskRepository,
    private val taskId: String,
) : ViewModel() {
    private val requests = Mutex()
    private val mutableState = MutableStateFlow(TaskDetailUiState())
    val state: StateFlow<TaskDetailUiState> = mutableState.asStateFlow()

    fun refresh() = shown { settle(repository.get(taskId)) }

    /** A Task that has ended never changes again. */
    suspend fun poll() {
        if (state.value.snapshot?.let(TaskPresentation::ended) == true) return
        requests.readIfFree { settle(repository.get(taskId)) }
    }

    fun cancel() = shown {
        val cancelled = repository.cancel(taskId)
        if (cancelled is PublicResult.Success) settle(cancelled) else mutableState.update { it.copy(cancelFailed = true) }
    }

    /** Leaving is consumed once: an exiting entry can compose again and must not pop twice. */
    fun consumeNotFound() = mutableState.update { it.copy(notFound = false) }

    private fun shown(request: suspend () -> Unit) {
        mutableState.update { it.copy(refreshing = true, cancelFailed = false) }
        viewModelScope.launch {
            requests.withLock { request() }
            mutableState.update { it.copy(refreshing = false) }
        }
    }

    private fun settle(result: PublicResult<TaskSnapshot>) = mutableState.update { current ->
        when (result) {
            is PublicResult.Success -> current.copy(snapshot = result.value, unread = false)
            is PublicResult.Failure -> current.copy(unread = true, notFound = result.error.code == NOT_FOUND)
        }
    }

    private companion object {
        const val NOT_FOUND = "NOT_FOUND"
    }
}

@Composable
internal fun TaskRow(row: TaskSummary, modifier: Modifier = Modifier, open: () -> Unit) {
    GroupItem(
        headlineContent = { Text(taskName(row.tool, row.action)) },
        supportingContent = {
            Column {
                row.subject?.let { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                Text(listOfNotNull(stringResource(taskStateLabel(row.state)), row.agent).joinToString(" · "))
                Text(instant(row.startedAt ?: row.createdAt))
            }
        },
        leadingContent = { RowIcon(taskStateIcon(row.state), taskStateTone(row.state)) },
        modifier = modifier.clickable(onClick = open).testTag("tasks:row:${row.taskId}"),
    )
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun TaskDetailRoute(viewModel: TaskDetailViewModel, gone: () -> Unit, back: () -> Unit) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    KeepCurrent { viewModel.poll() }
    LaunchedEffect(state.notFound) {
        if (state.notFound) {
            viewModel.consumeNotFound()
            gone()
        }
    }
    Scaffold(
        modifier = Modifier.testTag("route:TaskDetail"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.nav_tasks)) },
                navigationIcon = {
                    BackButton("route:TaskDetail", back)
                },
                actions = { if (showsRefresh(state.snapshot != null, state.refreshing)) RefreshIndicator("task_detail") },
            )
        },
        bottomBar = {
            if (state.snapshot?.let(TaskPresentation::cancellable) == true) {
                OutlinedButton(
                    onClick = viewModel::cancel,
                    modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp).heightIn(min = 56.dp)
                        .testTag("task_detail:cancel"),
                ) { Text(stringResource(R.string.action_cancel_task)) }
            }
        },
    ) { padding ->
        val snapshot = state.snapshot
        Box(Modifier.fillMaxSize().padding(padding)) {
            when (routeContent(snapshot != null, state.unread || state.notFound)) {
                RouteContent.Error -> RouteError("task_detail", viewModel::refresh)
                RouteContent.Loading -> RouteLoading("task_detail")
                RouteContent.Empty, RouteContent.Content ->
                    TaskDetailContent(requireNotNull(snapshot), state.unread || state.cancelFailed)
            }
        }
    }
}

@Composable
private fun TaskDetailContent(snapshot: TaskSnapshot, failed: Boolean) {
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        item { GroupCard {
            GroupItem(
                headlineContent = { Text(taskName(snapshot.tool, snapshot.action), style = MaterialTheme.typography.titleMedium) },
                supportingContent = {
                    Column {
                        snapshot.subject?.let { SelectionContainer { Text(it) } }
                        Text(listOfNotNull(stringResource(taskStateLabel(snapshot.state)), snapshot.agent).joinToString(" · "))
                        snapshot.executionClass?.let { value ->
                            Text(
                                "${stringResource(R.string.task_detail_execution_class)}  ${executionClassName(value)}",
                                modifier = Modifier.testTag("task_detail:execution_class"),
                            )
                        }
                    }
                },
                leadingContent = { RowIcon(taskStateIcon(snapshot.state), taskStateTone(snapshot.state)) },
                modifier = Modifier.testTag("task_detail:state"),
            )
            GroupItem(
                headlineContent = { TimeLine(R.string.task_detail_created, snapshot.createdAt) },
                supportingContent = if (snapshot.startedAt == null && snapshot.endedAt == null) null else ({
                    Column {
                        snapshot.startedAt?.let { TimeLine(R.string.task_detail_started, it) }
                        snapshot.endedAt?.let { TimeLine(R.string.task_detail_ended, it) }
                    }
                }),
                leadingContent = { RowIcon(R.drawable.ic_history, RowTone.Neutral) },
                modifier = Modifier.testTag("task_detail:times"),
            )
        } }
        val body = snapshot.result?.let { R.string.task_detail_result to it } ?: snapshot.error?.let { R.string.task_detail_error to it }
        body?.let { (label, value) ->
            item { GroupCard {
                val text = remember(value) { TaskPresentation.prettyJson(value) }
                GroupItem(
                    headlineContent = { Text(stringResource(label)) },
                    supportingContent = { SelectionContainer { Text(text) } },
                    modifier = Modifier.testTag("task_detail:body"),
                )
            } }
        }
        val outputs = TaskPresentation.outputRefs(snapshot.result)
        if (outputs.isNotEmpty()) item { GroupCard {
            outputs.forEach { ref ->
                GroupItem(headlineContent = { Text(ref) }, modifier = Modifier.testTag("task_detail:output:$ref"))
            }
        } }
        if (failed) item { GroupCard { RouteError("task_detail:cancel", retry = null) } }
    }
}

@Composable
private fun TimeLine(@StringRes label: Int, value: String) {
    Text("${stringResource(label)}  ${instant(value)}")
}

@Composable
internal fun instant(value: String): String {
    val locale = LocalConfiguration.current.locales[0]
    return TaskPresentation.formatInstant(value, ZoneId.systemDefault(), locale)
}

/** A Task named in words; an operation this build does not know keeps its wire name. */
@Composable
internal fun taskName(tool: String, action: String, step: String? = null): String =
    (taskNames["$tool.$action.$step"] ?: taskNames["$tool.$action"])?.let { stringResource(it) } ?: "$tool.$action"

/** Every name that [taskName] gives, by its operation. */
internal fun taskNames(resources: Resources): Map<String, String> = taskNames.mapValues { resources.getString(it.value) }

private val taskNames = mapOf(
    "context.status" to R.string.task_context_status,
    "context.catalog" to R.string.task_context_catalog,
    "context.diagnostics" to R.string.task_context_diagnostics,
    "filesystem.inspect" to R.string.task_filesystem_inspect,
    "filesystem.read" to R.string.task_filesystem_read,
    "filesystem.write" to R.string.task_filesystem_write,
    "filesystem.manage" to R.string.task_filesystem_manage,
    "filesystem.manage.mkdir" to R.string.task_filesystem_mkdir,
    "filesystem.manage.copy" to R.string.task_filesystem_copy,
    "filesystem.manage.move" to R.string.task_filesystem_move,
    "filesystem.manage.delete" to R.string.task_filesystem_delete,
    "filesystem.download" to R.string.task_filesystem_download,
    "filesystem.archive" to R.string.task_filesystem_archive,
    "command.run" to R.string.task_command_run,
    "network.inspect" to R.string.task_network_inspect,
    "network.capture" to R.string.task_network_capture,
    "network.packet" to R.string.task_network_packet,
    "network.diagnose" to R.string.task_network_diagnose,
    "visual.observe" to R.string.task_visual_observe,
    "visual.view" to R.string.task_visual_view,
    "visual.interact" to R.string.task_visual_interact,
    "visual.sequence" to R.string.task_visual_interact,
    "visual.read_list" to R.string.task_visual_read_list,
    "visual.lease" to R.string.task_visual_lease,
    "visual.second_screen" to R.string.task_visual_second_screen,
    "android.package" to R.string.task_android_package,
    "android.package.list" to R.string.task_android_package_list,
    "android.package.force_stop" to R.string.task_android_force_stop,
    "android.package.install" to R.string.task_android_install,
    "android.launch" to R.string.task_android_launch,
    "android.intent" to R.string.task_android_intent,
    "android.clipboard" to R.string.task_android_clipboard,
    "android.notification" to R.string.task_android_notification,
    "automation.execution" to R.string.task_automation_execution,
    "automation.list" to R.string.task_automation_read,
    "automation.get" to R.string.task_automation_read,
    "automation.save" to R.string.task_automation_save,
    "automation.set_enabled" to R.string.task_automation_set_enabled,
    "automation.delete" to R.string.task_automation_delete,
    "automation.run" to R.string.task_automation_execution,
    "task_control.list" to R.string.task_task_control_read,
    "task_control.get" to R.string.task_task_control_read,
    "task_control.cancel" to R.string.task_task_control_cancel,
)

@Composable
private fun executionClassName(value: String): String = when (value) {
    "app" -> stringResource(R.string.execution_class_app)
    "android_framework" -> stringResource(R.string.execution_class_framework)
    "shizuku" -> "Shizuku"
    "magisk" -> "Root"
    else -> value
}

@StringRes
internal fun taskStateLabel(state: String): Int = when (state) {
    "created" -> R.string.task_state_created
    "queued" -> R.string.task_state_queued
    "running" -> R.string.task_state_running
    "completed" -> R.string.task_state_completed
    "failed" -> R.string.task_state_failed
    "cancelled" -> R.string.task_state_cancelled
    "interrupted" -> R.string.task_state_interrupted
    else -> R.string.state_unknown
}

/** The S-UI-014 status icon for a canonical Task state. */
@DrawableRes
internal fun taskStateIcon(state: String): Int = when (state) {
    "completed" -> R.drawable.ic_status_success
    "created", "queued", "running" -> R.drawable.ic_status_schedule
    "failed", "cancelled", "interrupted" -> R.drawable.ic_status_error
    else -> R.drawable.ic_status_unknown
}

internal fun taskStateTone(state: String): RowTone = when (state) {
    "completed", "created", "queued", "running" -> RowTone.Accent
    "failed", "interrupted" -> RowTone.Error
    else -> RowTone.Neutral
}
