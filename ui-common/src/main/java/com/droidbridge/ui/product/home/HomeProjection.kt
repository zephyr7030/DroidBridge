package com.droidbridge.ui.product.home

import com.droidbridge.ui.product.activity.ActivityEntry
import com.droidbridge.ui.product.mcp.McpListenerState
import com.droidbridge.ui.product.mcp.McpSettingsView
import com.droidbridge.ui.product.mcp.RemoteSettings
import com.droidbridge.ui.product.mcp.TunnelRuntimeState
import com.droidbridge.ui.product.mcp.TunnelSettingsView
import com.droidbridge.ui.product.tasks.TaskSummary
import java.time.Instant

enum class HomeMcpRow { Off, Running, EnabledNotRunning }

/** What happened on this phone, for Home: running work first, then everything else, newest first. */
data class HomeFeed(val activeCount: Int, val rows: List<HomeFeedRow>)

sealed interface HomeFeedRow {
    /** The same for one row in every reading, and no other row's. */
    val key: String

    data class Task(val task: TaskSummary) : HomeFeedRow {
        override val key: String get() = task.taskId
    }

    data class Call(val entry: ActivityEntry, override val key: String) : HomeFeedRow
}

/** An agent a live connection serves; the declaration order is the display order. */
enum class ConnectedAgent { RemoteAccess, ChatGpt, LocalMcp }

/**
 * Whether an agent uses a connection: [Waiting] is one that runs while no agent is known to use it,
 * [Blocked] one that is on and does not run until the user does something.
 */
enum class ConnectionUse { Off, Starting, Blocked, Waiting, InUse }

/**
 * What the one agent-connection entry states: every connection an agent uses, those that wait for
 * one or cannot run, or, with none of these, whether that is known or a read failed.
 */
data class AgentConnectionSummary(
    val connected: List<ConnectedAgent>,
    val unreadable: Boolean,
    val waiting: List<ConnectedAgent> = emptyList(),
    val starting: List<ConnectedAgent> = emptyList(),
    val blocked: List<ConnectedAgent> = emptyList(),
)

/**
 * What Home's status card says once the Runtime is ready: whether an AI agent can use this phone
 * now. A running Runtime alone is not that, so the card never reads as usable while no agent is
 * connected, while something still needs the user, or while a fact it depends on is unread.
 */
enum class HomeUsability { Usable, WaitingForAgent, Connecting, NoAgentConnected, NeedsAttention, Checking }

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
     * [calls] are read before [active] and that before [ended], so a call whose Task is listed is
     * shown as that Task only, and a Task that ends in between is in both lists, never in neither,
     * and its ended row is the newer one.
     */
    fun feed(calls: List<ActivityEntry>, active: List<TaskSummary>, ended: List<TaskSummary>): HomeFeed {
        val endedIds = ended.mapTo(HashSet(), TaskSummary::taskId)
        val running = active.filter { it.taskId !in endedIds }
        val listed = endedIds + running.map(TaskSummary::taskId)
        val alike = HashMap<String, Int>()
        // Counted from the oldest on, so that a new call changes the key of none before it.
        val called = calls.asReversed().map { entry ->
            val name = "${entry.atEpochMs}:${entry.tool}.${entry.action}"
            entry.atEpochMs to HomeFeedRow.Call(entry, "$name:${alike.merge(name, 1, Int::plus)}")
        }.asReversed().filter { (_, call) -> call.entry.taskId !in listed }
        val past = ended.map { it.beganAt() to HomeFeedRow.Task(it) } + called
        return HomeFeed(
            running.size,
            running.sortedByDescending { it.beganAt() }.map(HomeFeedRow::Task) +
                past.sortedByDescending { it.first }.map { it.second },
        )
    }

    private fun TaskSummary.beganAt(): Long = Instant.parse(startedAt ?: createdAt).toEpochMilli()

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
            ConnectedAgent.RemoteAccess to remote,
            ConnectedAgent.ChatGpt to tunnel,
            ConnectedAgent.LocalMcp to mcp,
        )
        fun those(use: ConnectionUse) = uses.filterValues { it == use }.keys.toList()
        return AgentConnectionSummary(
            connected = those(ConnectionUse.InUse),
            unreadable = uses.values.any { it == null } && uses.values.all { it == null || it == ConnectionUse.Off },
            waiting = those(ConnectionUse.Waiting),
            starting = those(ConnectionUse.Starting),
            blocked = those(ConnectionUse.Blocked),
        )
    }

    /** An enabled listener that is stopped has not been bound yet; one that cannot bind fails. */
    fun use(settings: McpSettingsView): ConnectionUse = when {
        !settings.enabled -> ConnectionUse.Off
        settings.listener == McpListenerState.Running -> running(settings.lastCallEpochMs != null)
        settings.listener == McpListenerState.Failed -> ConnectionUse.Blocked
        else -> ConnectionUse.Starting
    }

    fun use(settings: TunnelSettingsView): ConnectionUse = when (settings.state) {
        TunnelRuntimeState.Stopped -> ConnectionUse.Off
        TunnelRuntimeState.Connecting -> ConnectionUse.Starting
        TunnelRuntimeState.Running -> running(settings.lastCallEpochMs != null)
        TunnelRuntimeState.Failed -> ConnectionUse.Blocked
    }

    fun use(settings: RemoteSettings): ConnectionUse = when (settings.state) {
        "running" -> running(settings.clients.isNotEmpty())
        "starting" -> ConnectionUse.Starting
        "off" -> ConnectionUse.Off
        else -> ConnectionUse.Blocked
    }

    /** A running connection is in use once an agent was approved for it or has called through it. */
    private fun running(agentKnown: Boolean): ConnectionUse =
        if (agentKnown) ConnectionUse.InUse else ConnectionUse.Waiting

    /**
     * [attention] counts the steps waiting on the user, [checking] whether a step is still being
     * determined. No connected agent comes first: nothing else matters to a caller that cannot reach
     * the phone.
     */
    fun usability(agents: AgentConnectionSummary, attention: Int, checking: Boolean): HomeUsability = when {
        agents.connected.isEmpty() && agents.waiting.isEmpty() && !agents.unreadable -> when {
            agents.blocked.isNotEmpty() -> HomeUsability.NeedsAttention
            agents.starting.isNotEmpty() -> HomeUsability.Connecting
            else -> HomeUsability.NoAgentConnected
        }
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
