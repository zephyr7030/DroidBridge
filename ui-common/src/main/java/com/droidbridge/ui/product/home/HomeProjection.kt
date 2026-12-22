package com.droidbridge.ui.product.home

import com.droidbridge.ui.product.mcp.McpListenerState
import com.droidbridge.ui.product.mcp.McpSettingsView
import com.droidbridge.ui.product.tasks.TaskSummary

enum class HomeMcpRow { Off, Running, EnabledNotRunning }

/** The Tasks Home lists: running work first, then the most recent ones that ended. */
data class HomeTasks(val activeCount: Int, val rows: List<TaskSummary>)

/** An agent a live connection serves; the declaration order is the display order. */
enum class ConnectedAgent { LocalMcp, ChatGpt, RemoteAccess }

/** Whether an agent uses a connection: [Waiting] is one that runs while no agent is known to use it. */
enum class ConnectionUse { Off, Waiting, InUse }

/**
 * What the one agent-connection entry states: every connection an agent uses, those that wait for
 * one, or, with neither, whether that is known or a read failed.
 */
data class AgentConnectionSummary(
    val connected: List<ConnectedAgent>,
    val unreadable: Boolean,
    val waiting: List<ConnectedAgent> = emptyList(),
)

/**
 * What Home's status card says once the Runtime is ready: whether an AI agent can use this phone
 * now. A running Runtime alone is not that, so the card never reads as usable while no agent is
 * connected, while something still needs the user, or while a fact it depends on is unread.
 */
enum class HomeUsability { Usable, WaitingForAgent, NoAgentConnected, NeedsAttention, Checking }

/** The `ui.product.v1` Home update slot; UpdateManager owns `newer_version_available`. */
data class HomeUpdateSlot(
    val newerVersionAvailable: Boolean,
    val componentMismatch: Boolean,
) {
    val visible: Boolean get() = newerVersionAvailable || componentMismatch
}

object HomeProjection {
    const val TASK_PAGE_LIMIT = 500
    /** Ended Tasks Home lists below the running ones, newest first. */
    const val ENDED_TASK_LIMIT = 50

    /** S-UI-017: a count equal to its one bounded page limit renders as `<limit>+`. */
    fun countLabel(count: Int, pageLimit: Int): String =
        if (count >= pageLimit) "$pageLimit+" else count.toString()

    /**
     * [active] is read before [ended], so a Task that ends in between is in both lists, never in
     * neither, and its ended row is the newer one.
     */
    fun tasks(active: List<TaskSummary>, ended: List<TaskSummary>): HomeTasks {
        val endedIds = ended.mapTo(HashSet(), TaskSummary::taskId)
        val running = active.filter { it.taskId !in endedIds }
        return HomeTasks(running.size, running + ended)
    }

    fun mcpRow(settings: McpSettingsView): HomeMcpRow = when {
        !settings.enabled -> HomeMcpRow.Off
        settings.listener == McpListenerState.Running -> HomeMcpRow.Running
        else -> HomeMcpRow.EnabledNotRunning
    }

    /**
     * The one agent-connection entry: Local MCP, the ChatGPT tunnel and remote access are peers
     * under it, so it names each one its last read found in use or waiting. Null is a read that
     * failed or has not answered, which hides nothing the others answered.
     */
    fun agentConnections(mcp: ConnectionUse?, tunnel: ConnectionUse?, remote: ConnectionUse?): AgentConnectionSummary {
        val uses = mapOf(
            ConnectedAgent.LocalMcp to mcp,
            ConnectedAgent.ChatGpt to tunnel,
            ConnectedAgent.RemoteAccess to remote,
        )
        val connected = uses.filterValues { it == ConnectionUse.InUse }.keys.toList()
        val waiting = uses.filterValues { it == ConnectionUse.Waiting }.keys.toList()
        val unread = uses.values.any { it == null }
        return AgentConnectionSummary(connected, unreadable = unread && connected.isEmpty() && waiting.isEmpty(), waiting)
    }

    /** A connection that [running], and that an agent was approved for or has called through. */
    fun use(running: Boolean, agentKnown: Boolean): ConnectionUse = when {
        !running -> ConnectionUse.Off
        agentKnown -> ConnectionUse.InUse
        else -> ConnectionUse.Waiting
    }

    /**
     * [attention] counts the steps waiting on the user, [checking] whether a step is still being
     * determined. No connected agent comes first: nothing else matters to a caller that cannot reach
     * the phone.
     */
    fun usability(agents: AgentConnectionSummary, attention: Int, checking: Boolean): HomeUsability = when {
        agents.connected.isEmpty() && agents.waiting.isEmpty() && !agents.unreadable -> HomeUsability.NoAgentConnected
        attention > 0 -> HomeUsability.NeedsAttention
        agents.unreadable || checking -> HomeUsability.Checking
        agents.connected.isEmpty() -> HomeUsability.WaitingForAgent
        else -> HomeUsability.Usable
    }

    /** Component mismatch is only an observed `incompatible` protocol or store-schema fact. */
    fun updateSlot(compatibility: Map<String, String>, newerVersionAvailable: Boolean = false): HomeUpdateSlot = HomeUpdateSlot(
        newerVersionAvailable = newerVersionAvailable,
        componentMismatch = compatibility["protocol"] == INCOMPATIBLE ||
            compatibility["store_schema"] == INCOMPATIBLE,
    )

    private const val INCOMPATIBLE = "incompatible"
}
