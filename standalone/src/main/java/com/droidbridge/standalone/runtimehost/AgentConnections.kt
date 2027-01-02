package com.droidbridge.standalone.runtimehost

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.jsonPrimitive

/** In the order the native side numbers them. */
internal enum class AgentConnection(val prefix: String) { Local("mcp_"), Tunnel("tunnel_"), Remote("remote_") }

/** The shared Rust connections, which own the settings, the listener and the tunnel. */
internal interface AgentConnectionsPort {
    /** Null for a name that is not one of their operations. */
    fun call(operation: String, payload: String): String?
    fun serve(connection: AgentConnection)
    fun withhold(connection: AgentConnection, rejected: Boolean)

    /** Whether it is turned on, and the user has not paused. */
    fun isWanted(connection: AgentConnection): Boolean

    /** Whether it runs or waits for something it will run on, and so needs the foreground. */
    fun isHeld(connection: AgentConnection): Boolean
}

internal object NativeAgentConnections : AgentConnectionsPort {
    override fun call(operation: String, payload: String): String? =
        NativeRuntime.nativeConnectionsCall(operation, payload)

    override fun serve(connection: AgentConnection) = NativeRuntime.nativeConnectionServe(connection.ordinal)

    override fun withhold(connection: AgentConnection, rejected: Boolean) =
        NativeRuntime.nativeConnectionWithhold(connection.ordinal, rejected)

    override fun isWanted(connection: AgentConnection): Boolean =
        NativeRuntime.nativeConnectionWanted(connection.ordinal)

    override fun isHeld(connection: AgentConnection): Boolean = NativeRuntime.nativeConnectionHeld(connection.ordinal)
}

/**
 * Gives each connection what Android asks of this process: the Service is in the foreground before
 * a connection starts and for as long as it is held, and no longer.
 */
internal class AgentConnections(private val native: AgentConnectionsPort = NativeAgentConnections) {
    private val lock = Any()
    private val kept = mutableSetOf<AgentConnection>()

    /** Those between their foreground start and the end of the call that turns them on. */
    private val starting = mutableListOf<AgentConnection>()

    /** Puts the Service in the foreground for one connection or takes it out; throws when Android refuses. */
    private var foreground: ((AgentConnection, Boolean) -> Unit)? = null
    private var wantedObserver: ((Boolean) -> Unit)? = null

    /** [wantedObserver] is told now and after every change whether any connection is to run. */
    fun attach(foreground: (AgentConnection, Boolean) -> Unit, wantedObserver: (Boolean) -> Unit) {
        synchronized(lock) {
            this.foreground = foreground
            this.wantedObserver = wantedObserver
            settle()
        }
    }

    /** Stops every connection with its Service and leaves the settings for the next one. */
    fun detach() {
        synchronized(lock) {
            wantedObserver = null
            AgentConnection.entries.forEach { native.withhold(it, rejected = false) }
            kept.forEach { foreground?.invoke(it, false) }
            kept.clear()
            foreground = null
        }
    }

    fun call(operation: String, payload: JsonObject): String {
        if (operation == PAUSE_SET) return pauseSet(payload)
        val connection = AgentConnection.entries.firstOrNull { operation.startsWith(it.prefix) }
            // What concerns no single connection starts and stops none.
            ?: return native.call(operation, payload.toString()) ?: UNKNOWN
        val starts = starts(connection, operation, payload)
        val kept = starts && synchronized(lock) { keep(connection).also { if (it) starting += connection } }
        // A remote that cannot start is refused with nothing changed; the others report it as the
        // reason of a connection that is on but not running.
        if (starts && !kept && connection == AgentConnection.Remote) return FGS_START_REJECTED
        try {
            // Not under the lock: checking a tunnel's credentials waits for the control plane.
            return native.call(operation, payload.toString()) ?: UNKNOWN
        } finally {
            if (!operation.endsWith("_settings")) {
                synchronized(lock) {
                    if (kept) starting -= connection
                    settle()
                }
            }
        }
    }

    /** Serves none across the change, so that going on puts the Service in the foreground first. */
    private fun pauseSet(payload: JsonObject): String = synchronized(lock) {
        AgentConnection.entries.forEach { native.withhold(it, rejected = false) }
        native.call(PAUSE_SET, payload.toString()).also { restore(*AgentConnection.entries.toTypedArray()) } ?: UNKNOWN
    }

    /** Starts those of [connections] that are turned on and not running. */
    fun restore(vararg connections: AgentConnection) {
        synchronized(lock) {
            connections.filter(native::isWanted).forEach(::keep)
            settle()
        }
    }

    private fun starts(connection: AgentConnection, operation: String, payload: JsonObject): Boolean =
        when (operation.removePrefix(connection.prefix)) {
            "set_enabled" -> payload["enabled"]?.jsonPrimitive?.booleanOrNull == true
            // Saving a tunnel's credentials does not turn it on; the first remote address does.
            "configure" -> connection == AgentConnection.Remote || native.isWanted(connection)
            else -> false
        }

    /** Serves the connection once the Service is in the foreground for it. */
    private fun keep(connection: AgentConnection): Boolean = enter(connection).also { if (it) native.serve(connection) }

    private fun enter(connection: AgentConnection): Boolean {
        if (connection in kept) return true
        return try {
            checkNotNull(foreground).invoke(connection, true)
            kept += connection
            true
        } catch (_: RuntimeException) {
            native.withhold(connection, rejected = true)
            false
        }
    }

    /**
     * Every change ends here, so the foreground follows what is held whichever thread changed it. A
     * change to one connection can start another, as a port that became free does.
     */
    private fun settle() {
        AgentConnection.entries.forEach {
            if (it in starting || native.isHeld(it)) {
                enter(it)
            } else if (it in kept) {
                foreground?.invoke(it, false)
                kept -= it
            }
        }
        wantedObserver?.invoke(AgentConnection.entries.any(native::isWanted))
    }

    private companion object {
        const val PAUSE_SET = "pause_set"
        const val UNKNOWN = """{"schema_version":1,"error":"UNKNOWN_OPERATION"}"""
        const val FGS_START_REJECTED = """{"schema_version":1,"error":"FGS_START_REJECTED"}"""
    }
}
