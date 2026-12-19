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
import androidx.compose.material3.AssistChip
import androidx.compose.material3.AssistChipDefaults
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
import com.droidbridge.ui.R
import com.droidbridge.standalone.R as AppR
import com.droidbridge.ui.client.SetupRoute
import com.droidbridge.ui.product.settings.AgentType
import com.droidbridge.ui.settings.BackButton

/** What this phone already has, so the route it can use today is the one offered first. */
data class SetupChoiceFacts(val shizukuInstalled: Boolean)

private data class Option<T>(
    val value: T,
    @StringRes val title: Int,
    @StringRes val body: Int,
    val available: Boolean = true,
)

private val routeOptions = listOf(
    Option(SetupRoute.Shizuku, AppR.string.route_shizuku, AppR.string.route_shizuku_body),
    Option(SetupRoute.AccessibilityOnly, AppR.string.route_accessibility, AppR.string.route_accessibility_body),
)

private val agentOptions = listOf(
    Option(AgentType.Other, AppR.string.agent_other, AppR.string.agent_other_body),
    Option(AgentType.ChatGpt, AppR.string.agent_chatgpt, AppR.string.agent_chatgpt_body),
    Option(AgentType.LocalMcp, AppR.string.agent_local_mcp, AppR.string.agent_local_mcp_body),
)

/**
 * First-launch choice of how DroidBridge acts on this phone and which agent reaches it. Both are
 * chosen here because the guide that follows is built from the pair: the environment is set up
 * first, then the agent that uses it.
 */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun SetupChoiceRoute(
    route: SetupRoute,
    selectRoute: (SetupRoute) -> Unit,
    agent: AgentType,
    selectAgent: (AgentType) -> Unit,
    facts: SetupChoiceFacts,
    continueSetup: () -> Unit,
    back: () -> Unit,
) {
    Scaffold(
        modifier = Modifier.testTag("route:SetupChoice"),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(AppR.string.setup_choice_title)) },
                navigationIcon = { BackButton("route:SetupChoice", AppR.string.setup_choice_title, back) },
            )
        },
        bottomBar = {
            Button(
                onClick = continueSetup,
                enabled = agentOptions.first { it.value == agent }.available,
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
            SectionTitle(AppR.string.setup_section_environment)
            routeOptions.forEach { option ->
                ChoiceCard(
                    option = option,
                    selected = option.value == route,
                    tag = "setup_choice:${option.value.wireValue}",
                    badge = if (option.value == SetupRoute.Shizuku && facts.shizukuInstalled) {
                        AppR.string.route_badge_installed
                    } else {
                        null
                    },
                ) { selectRoute(option.value) }
            }
            SectionTitle(AppR.string.setup_section_agent)
            agentOptions.forEach { option ->
                ChoiceCard(
                    option = option,
                    selected = option.value == agent,
                    tag = "setup_choice:${option.value.wireValue}",
                    badge = null,
                ) { selectAgent(option.value) }
            }
        }
    }
}

@Composable
private fun SectionTitle(@StringRes title: Int) {
    Text(
        stringResource(title),
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(top = 8.dp),
    )
}

@Composable
private fun <T> ChoiceCard(
    option: Option<T>,
    selected: Boolean,
    tag: String,
    @StringRes badge: Int?,
    select: () -> Unit,
) {
    Card(
        colors = CardDefaults.cardColors(
            containerColor = if (selected) {
                MaterialTheme.colorScheme.primaryContainer
            } else {
                MaterialTheme.colorScheme.surfaceContainer
            },
        ),
        modifier = Modifier.fillMaxWidth()
            .selectable(selected = selected, enabled = option.available, role = Role.RadioButton) { select() }
            .testTag(tag),
    ) {
        Row(
            modifier = Modifier.padding(16.dp).heightIn(min = 56.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            RadioButton(selected = selected, onClick = null, enabled = option.available)
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(stringResource(option.title), style = MaterialTheme.typography.titleMedium)
                Text(
                    stringResource(option.body),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                badge?.let {
                    AssistChip(
                        onClick = select,
                        enabled = option.available,
                        label = { Text(stringResource(it)) },
                        colors = AssistChipDefaults.assistChipColors(
                            labelColor = MaterialTheme.colorScheme.primary,
                        ),
                    )
                }
            }
        }
    }
}
