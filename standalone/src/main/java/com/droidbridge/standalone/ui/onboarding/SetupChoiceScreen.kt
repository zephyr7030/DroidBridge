package com.droidbridge.standalone.ui.onboarding

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.droidbridge.standalone.R as AppR
import com.droidbridge.ui.common.GroupShape
import com.droidbridge.ui.product.settings.AgentType
import com.droidbridge.ui.settings.BackButton

private data class Option(val value: AgentType, @StringRes val title: Int, @StringRes val body: Int)

private val agentOptions = listOf(
    Option(AgentType.Other, AppR.string.agent_other, AppR.string.agent_other_body),
    Option(AgentType.ChatGpt, AppR.string.agent_chatgpt, AppR.string.agent_chatgpt_body),
    Option(AgentType.LocalMcp, AppR.string.agent_local_mcp, AppR.string.agent_local_mcp_body),
)

/** First-launch choice of which agent reaches this phone; the guide ends on its configuration page. */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun SetupChoiceRoute(
    agent: AgentType,
    selectAgent: (AgentType) -> Unit,
    continueSetup: () -> Unit,
    back: () -> Unit,
) {
    Scaffold(
        modifier = Modifier.testTag("route:SetupChoice"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(AppR.string.setup_choice_title)) },
                navigationIcon = { BackButton("route:SetupChoice", back) },
            )
        },
        bottomBar = {
            Button(
                onClick = continueSetup,
                modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp).heightIn(min = 56.dp)
                    .testTag("setup_choice:continue"),
            ) { Text(stringResource(AppR.string.setup_choice_start)) }
        },
    ) { padding ->
        Column(
            modifier = Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                stringResource(AppR.string.setup_choice_description),
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            agentOptions.forEach { option ->
                ChoiceCard(
                    option = option,
                    selected = option.value == agent,
                    tag = "setup_choice:${option.value.wireValue}",
                ) { selectAgent(option.value) }
            }
        }
    }
}

@Composable
private fun ChoiceCard(
    option: Option,
    selected: Boolean,
    tag: String,
    select: () -> Unit,
) {
    Card(
        shape = GroupShape,
        colors = CardDefaults.cardColors(
            containerColor = if (selected) {
                MaterialTheme.colorScheme.primaryContainer
            } else {
                MaterialTheme.colorScheme.surfaceContainer
            },
        ),
        modifier = Modifier.fillMaxWidth()
            .selectable(selected = selected, role = Role.RadioButton) { select() }
            .testTag(tag),
    ) {
        Row(
            modifier = Modifier.padding(16.dp).heightIn(min = 56.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            RadioButton(selected = selected, onClick = null)
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(stringResource(option.title), style = MaterialTheme.typography.titleMedium)
                Text(
                    stringResource(option.body),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
