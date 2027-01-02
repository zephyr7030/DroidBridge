package com.droidbridge.ui.product.home

import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.RuntimeReadiness
import com.droidbridge.ui.product.mcp.McpListenerState
import com.droidbridge.ui.product.mcp.McpSettingsView
import com.droidbridge.ui.product.mcp.RemoteSettings
import com.droidbridge.ui.product.mcp.TunnelRuntimeState
import com.droidbridge.ui.product.mcp.TunnelSettingsView

/** A way agents reach this phone; the declaration order is the display order. */
enum class ConnectedAgent { RemoteAccess, ChatGpt, LocalMcp }

/**
 * How far one connection got: [Waiting] runs while no agent is known to use it, [Blocked] is on and
 * does not run until the user does something, [Paused] is on and waits for the user to go on,
 * [Unread] did not answer the last read.
 */
enum class ConnectionUse { Off, Unread, Starting, Waiting, InUse, Blocked, Paused }

/** Every connection as last read: the one fact Home's title, its row and the row in Settings are all told from. */
data class AgentConnections(val remote: ConnectionUse, val tunnel: ConnectionUse, val mcp: ConnectionUse) {
    fun those(use: ConnectionUse): List<ConnectedAgent> = listOf(
        ConnectedAgent.RemoteAccess to remote,
        ConnectedAgent.ChatGpt to tunnel,
        ConnectedAgent.LocalMcp to mcp,
    ).filter { it.second == use }.map { it.first }

    operator fun contains(use: ConnectionUse): Boolean = use == remote || use == tunnel || use == mcp
}

/** What the title of Home's status card says about the phone as a whole. */
enum class HomeStatus {
    Unavailable, Starting, Paused, NeedsAttention, Checking, Usable, WaitingForAgent, Connecting, NoAgentConnected
}

/** The `ui.product.v1` Home update slot; UpdateManager owns `newer_version_available`. */
data class HomeUpdateSlot(
    val newerVersionAvailable: Boolean,
    val componentMismatch: Boolean,
) {
    val visible: Boolean get() = newerVersionAvailable || componentMismatch
}

object HomeProjection {
    /** S-UI-017: a count equal to its one bounded page limit renders as `<limit>+`. */
    fun countLabel(count: Int, pageLimit: Int): String =
        if (count >= pageLimit) "$pageLimit+" else count.toString()

    /**
     * The first line that holds is the title, so it never says better than a row below it: first
     * whether the Runtime runs and the user lets it work, then whatever needs the user or is still being determined, then the
     * connection that got furthest. [attention] counts the steps on this phone that wait for the user.
     */
    fun status(client: ClientState, agents: AgentConnections, attention: Int, checking: Boolean, paused: Boolean): HomeStatus {
        val readiness = (client as? ClientState.Available)?.snapshot?.readiness
        return when {
            client is ClientState.Unavailable || readiness == RuntimeReadiness.Unavailable -> HomeStatus.Unavailable
            readiness != RuntimeReadiness.Ready -> HomeStatus.Starting
            paused -> HomeStatus.Paused
            attention > 0 || ConnectionUse.Blocked in agents -> HomeStatus.NeedsAttention
            checking -> HomeStatus.Checking
            ConnectionUse.InUse in agents -> HomeStatus.Usable
            ConnectionUse.Waiting in agents -> HomeStatus.WaitingForAgent
            ConnectionUse.Starting in agents -> HomeStatus.Connecting
            ConnectionUse.Unread in agents -> HomeStatus.Checking
            else -> HomeStatus.NoAgentConnected
        }
    }

    /** An enabled listener that is stopped has not been bound yet; one that cannot bind fails. */
    fun use(settings: McpSettingsView): ConnectionUse = when {
        !settings.enabled -> ConnectionUse.Off
        settings.listener == McpListenerState.Running -> running(settings.lastCallEpochMs != null)
        settings.listener == McpListenerState.Failed -> ConnectionUse.Blocked
        settings.listener == McpListenerState.Paused -> ConnectionUse.Paused
        else -> ConnectionUse.Starting
    }

    fun use(settings: TunnelSettingsView): ConnectionUse = when (settings.state) {
        TunnelRuntimeState.Stopped -> ConnectionUse.Off
        TunnelRuntimeState.Connecting -> ConnectionUse.Starting
        TunnelRuntimeState.Running -> running(settings.lastCallEpochMs != null)
        TunnelRuntimeState.Failed -> ConnectionUse.Blocked
        TunnelRuntimeState.Paused -> ConnectionUse.Paused
    }

    fun use(settings: RemoteSettings): ConnectionUse = when (settings.state) {
        "running" -> running(settings.clients.isNotEmpty())
        "starting" -> ConnectionUse.Starting
        "off" -> ConnectionUse.Off
        "paused" -> ConnectionUse.Paused
        else -> ConnectionUse.Blocked
    }

    /** A running connection is in use once an agent was approved for it or has called through it. */
    private fun running(agentKnown: Boolean): ConnectionUse =
        if (agentKnown) ConnectionUse.InUse else ConnectionUse.Waiting

    /** Component mismatch is only an observed `incompatible` protocol or store-schema fact. */
    fun updateSlot(compatibility: Map<String, String>, newerVersionAvailable: Boolean = false): HomeUpdateSlot = HomeUpdateSlot(
        newerVersionAvailable = newerVersionAvailable,
        componentMismatch = compatibility["protocol"] == INCOMPATIBLE ||
            compatibility["store_schema"] == INCOMPATIBLE,
    )

    private const val INCOMPATIBLE = "incompatible"
}
