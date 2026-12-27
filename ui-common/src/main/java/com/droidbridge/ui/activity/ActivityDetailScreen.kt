package com.droidbridge.ui.activity

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import com.droidbridge.ui.R
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.GroupCard
import com.droidbridge.ui.common.GroupItem
import com.droidbridge.ui.common.RouteContent
import com.droidbridge.ui.common.RouteError
import com.droidbridge.ui.common.RouteLoading
import com.droidbridge.ui.common.RowIcon
import com.droidbridge.ui.common.RowTone
import com.droidbridge.ui.common.answer
import com.droidbridge.ui.common.routeContent
import com.droidbridge.ui.product.activity.ActivityEntry
import com.droidbridge.ui.product.activity.ActivityReplies
import com.droidbridge.ui.product.activity.CommandEnd
import com.droidbridge.ui.settings.BackButton
import com.droidbridge.ui.tasks.instant
import com.droidbridge.ui.tasks.taskName
import java.time.Instant
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

data class ActivityDetailUiState(
    val entry: ActivityEntry? = null,
    val failed: Boolean = false,
    val gone: Boolean = false,
)

/** A call that was recorded never changes, so it is read once. */
class ActivityDetailViewModel(private val connection: RuntimeConnection, private val id: String) : ViewModel() {
    private val mutableState = MutableStateFlow(ActivityDetailUiState())
    val state: StateFlow<ActivityDetailUiState> = mutableState.asStateFlow()

    init {
        read()
    }

    fun read() {
        mutableState.value = ActivityDetailUiState()
        viewModelScope.launch {
            val reading = answer { connection.activityEntry(id) }?.let(ActivityReplies::entry)
            mutableState.value = ActivityDetailUiState(
                entry = reading?.entry,
                failed = reading?.entry == null,
                gone = reading?.gone == true,
            )
        }
    }

    /** Leaving is consumed once: an exiting entry can compose again and must not pop twice. */
    fun consumeGone() {
        mutableState.value = mutableState.value.copy(gone = false)
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun ActivityDetailRoute(viewModel: ActivityDetailViewModel, back: () -> Unit) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    LaunchedEffect(state.gone) {
        if (state.gone) {
            viewModel.consumeGone()
            back()
        }
    }
    Scaffold(
        modifier = Modifier.testTag("route:ActivityDetail"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.activity_title)) },
                navigationIcon = { BackButton("route:ActivityDetail", back) },
            )
        },
    ) { padding ->
        val entry = state.entry
        Box(Modifier.fillMaxSize().padding(padding)) {
            when (routeContent(entry != null, state.failed)) {
                RouteContent.Error -> RouteError("activity_detail", viewModel::read)
                RouteContent.Loading -> RouteLoading("activity_detail")
                RouteContent.Empty, RouteContent.Content -> ActivityDetailContent(requireNotNull(entry))
            }
        }
    }
}

@Composable
private fun ActivityDetailContent(entry: ActivityEntry) {
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        item {
            GroupCard {
                GroupItem(
                    headlineContent = {
                        Text(taskName(entry.tool, entry.action, entry.step), style = MaterialTheme.typography.titleMedium)
                    },
                    supportingContent = {
                        Column {
                            Text(entry.told())
                            entry.command?.let { CommandFacts(it) }
                        }
                    },
                    leadingContent = { OutcomeIcon(entry) },
                    modifier = Modifier.testTag("activity_detail:outcome"),
                )
                GroupItem(
                    headlineContent = { Text(instant(Instant.ofEpochMilli(entry.atEpochMs).toString())) },
                    leadingContent = { RowIcon(R.drawable.ic_history, RowTone.Neutral) },
                )
            }
        }
        entry.subject?.let { subject ->
            item {
                GroupCard {
                    GroupItem(
                        headlineContent = {
                            SelectionContainer {
                                Text(
                                    subject,
                                    style = MaterialTheme.typography.bodyMedium,
                                    fontFamily = if (entry.tool == "command") FontFamily.Monospace else null,
                                )
                            }
                        },
                        modifier = Modifier.testTag("activity_detail:subject"),
                    )
                }
            }
        }
    }
}

@Composable
private fun CommandFacts(end: CommandEnd) {
    val runAs = when (end.runAs) {
        "app" -> stringResource(R.string.run_as_app)
        "shell" -> stringResource(R.string.run_as_shell)
        "root" -> stringResource(R.string.run_as_root)
        else -> end.runAs
    }
    Fact(R.string.field_run_as, runAs)
    if (end.timedOut) {
        Text(stringResource(R.string.activity_timed_out))
    } else {
        end.exitCode?.let { Fact(R.string.activity_exit_code, it.toString()) }
    }
    val duration = if (end.durationMs < 1_000) {
        stringResource(R.string.activity_milliseconds, end.durationMs)
    } else {
        val seconds = String.format(LocalConfiguration.current.locales[0], "%.1f", end.durationMs / 1_000.0)
        stringResource(R.string.activity_seconds, seconds)
    }
    Fact(R.string.activity_duration, duration)
}

@Composable
private fun Fact(@StringRes label: Int, value: String) {
    Text("${stringResource(label)}  $value")
}
