package com.droidbridge.ui.mcp

import com.droidbridge.ui.common.GroupItem
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.droidbridge.ui.R
import com.droidbridge.ui.common.RowIcon
import java.text.DateFormat
import java.util.Date

internal fun formatLastCall(epochMs: Long): String =
    DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.MEDIUM).format(Date(epochMs))

/** Whether an agent has reached this connection yet, the proof that its setup works. */
@Composable
internal fun FirstCallRow(lastCallEpochMs: Long?, @StringRes waiting: Int, tag: String) {
    GroupItem(
        headlineContent = { Text(stringResource(R.string.setup_first_call_title)) },
        leadingContent = { RowIcon(R.drawable.ic_chat) },
        supportingContent = {
            Text(
                lastCallEpochMs?.let { stringResource(R.string.setup_first_call_seen, formatLastCall(it)) }
                    ?: stringResource(waiting),
            )
        },
        modifier = Modifier.testTag(tag),
    )
}

/**
 * The end of first setup for a connection: Finish waits for the agent's first call, and Connect
 * later leaves without it, since the agent may be set up on another device afterwards.
 */
@Composable
internal fun SetupFinishBar(called: Boolean, finish: () -> Unit, tag: String) {
    Column(
        modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Button(
            onClick = finish,
            enabled = called,
            modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp).testTag("$tag:finish_setup"),
        ) {
            Text(stringResource(if (called) R.string.action_finish_setup else R.string.setup_waiting_for_call))
        }
        if (!called) {
            TextButton(
                onClick = finish,
                modifier = Modifier.fillMaxWidth().testTag("$tag:finish_later"),
            ) { Text(stringResource(R.string.setup_connect_later)) }
        }
    }
}
