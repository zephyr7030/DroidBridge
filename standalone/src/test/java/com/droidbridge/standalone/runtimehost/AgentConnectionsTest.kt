package com.droidbridge.standalone.runtimehost

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentConnectionsTest {
    private val events = mutableListOf<String>()
    private val observed = mutableListOf<Boolean>()
    private var rejects = false
    private val native = FakePort()
    private val nothing = JsonObject(emptyMap())

    private inner class FakePort : AgentConnectionsPort {
        val enabled = mutableSetOf<AgentConnection>()
        val served = mutableSetOf<AgentConnection>()
        var refuses = false
        var paused = false

        /** What another thread does while the call runs, before it has committed anything. */
        var meanwhile: () -> Unit = {}

        override fun call(operation: String, payload: String): String? {
            events += operation
            meanwhile.also { meanwhile = {} }()
            if (refuses) return """{"error":"IO_ERROR"}"""
            if (operation == "submit") return null
            if (operation == "pause_set") paused = "true" in payload
            val connection = AgentConnection.entries.firstOrNull { operation.startsWith(it.prefix) } ?: return "{}"
            when {
                operation.endsWith("_set_enabled") ->
                    if ("true" in payload) enabled += connection else enabled -= connection
                operation == "remote_configure" -> enabled += connection
                operation.endsWith("_clear") -> enabled -= connection
            }
            return "{}"
        }

        override fun serve(connection: AgentConnection) {
            events += "serve:$connection"
            served += connection
        }

        override fun withhold(connection: AgentConnection, rejected: Boolean) {
            if (rejected) events += "rejected:$connection"
            served -= connection
        }

        override fun isWanted(connection: AgentConnection) = connection in enabled && !paused
        override fun isHeld(connection: AgentConnection) = isWanted(connection) && connection in served
    }

    private val connections = AgentConnections(native).apply {
        attach(
            foreground = { connection, active ->
                if (active && rejects) throw SecurityException("background start blocked")
                events += "foreground:$connection:$active"
            },
            wantedObserver = { observed += it },
        )
    }

    private fun taken(action: () -> Unit): List<String> {
        events.clear()
        action()
        return events.toList()
    }

    private fun enable(prefix: String, enabled: Boolean) {
        connections.call("${prefix}set_enabled", JsonObject(mapOf("enabled" to JsonPrimitive(enabled))))
    }

    private fun call(operation: String) {
        connections.call(operation, nothing)
    }

    @Test
    fun aConnectionStartsInTheForegroundAndLeavesItWhenItEnds() {
        assertEquals(
            listOf("foreground:Local:true", "serve:Local", "mcp_set_enabled"),
            taken { enable("mcp_", true) },
        )
        // One that already runs keeps its foreground, and reading changes nothing.
        assertEquals(listOf("serve:Local", "mcp_set_enabled"), taken { enable("mcp_", true) })
        assertEquals(listOf("mcp_settings"), taken { call("mcp_settings") })
        assertEquals(
            listOf("foreground:Remote:true", "serve:Remote", "remote_configure"),
            taken { call("remote_configure") },
        )
        assertEquals(listOf("mcp_set_enabled", "foreground:Local:false"), taken { enable("mcp_", false) })
        assertEquals(true, observed.last())
        assertEquals(listOf("remote_clear", "foreground:Remote:false"), taken { call("remote_clear") })
        assertEquals(false, observed.last())
    }

    @Test
    fun aRefusedChangeKeepsTheForegroundOfWhatStillRunsAndReleasesTheRest() {
        call("remote_configure")
        native.refuses = true
        assertEquals(listOf("serve:Remote", "remote_configure"), taken { call("remote_configure") })
        assertEquals(listOf("remote_clear"), taken { call("remote_clear") })
        assertEquals(
            listOf("foreground:Local:true", "serve:Local", "mcp_set_enabled", "foreground:Local:false"),
            taken { enable("mcp_", true) },
        )
    }

    @Test
    fun anotherConnectionThatEndsLeavesTheForegroundToOneThatIsStarting() {
        call("remote_configure")
        native.meanwhile = { enable("remote_", false) }
        assertEquals(
            listOf(
                "foreground:Local:true", "serve:Local", "mcp_set_enabled",
                "remote_set_enabled", "foreground:Remote:false",
            ),
            taken { enable("mcp_", true) },
        )
        assertEquals(listOf("mcp_set_enabled", "foreground:Local:false"), taken { enable("mcp_", false) })
    }

    @Test
    fun aConnectionThatStartedWithAnotherChangeEntersTheForegroundOrStops() {
        native.enabled += AgentConnection.Local
        native.served += AgentConnection.Local
        assertEquals(listOf("mcp_rotate_token", "foreground:Local:true"), taken { call("mcp_rotate_token") })
        native.enabled += AgentConnection.Tunnel
        native.served += AgentConnection.Tunnel
        rejects = true
        assertEquals(listOf("mcp_rotate_token", "rejected:Tunnel"), taken { call("mcp_rotate_token") })
        assertTrue(AgentConnection.Tunnel !in native.served)
    }

    @Test
    fun aRejectedForegroundRefusesARemoteAndIsTheReasonOfTheOthers() {
        rejects = true
        val refused = connections.call("remote_configure", nothing)
        assertTrue(refused, "FGS_START_REJECTED" in refused)
        assertTrue(AgentConnection.Remote !in native.enabled)
        assertEquals(listOf("rejected:Tunnel", "tunnel_set_enabled"), taken { enable("tunnel_", true) })
        assertTrue(AgentConnection.Tunnel in native.enabled)
    }

    @Test
    fun savingTunnelCredentialsTakesTheForegroundOnlyForATunnelThatIsOn() {
        assertEquals(listOf("tunnel_configure"), taken { call("tunnel_configure") })
        native.enabled += AgentConnection.Tunnel
        assertEquals(
            listOf("foreground:Tunnel:true", "serve:Tunnel", "tunnel_configure"),
            taken { call("tunnel_configure") },
        )
    }

    @Test
    fun aPauseTakesEveryConnectionOutOfTheForegroundAndGoingOnPutsItThereFirst() {
        fun pause(paused: Boolean) = connections.call("pause_set", JsonObject(mapOf("paused" to JsonPrimitive(paused))))
        enable("mcp_", true)
        call("remote_configure")
        assertEquals(
            listOf("pause_set", "foreground:Local:false", "foreground:Remote:false"),
            taken { pause(true) },
        )
        assertEquals(false, observed.last())
        assertEquals(listOf<String>(), taken { connections.restore(AgentConnection.Remote) })
        assertEquals(
            listOf("pause_set", "foreground:Local:true", "serve:Local", "foreground:Remote:true", "serve:Remote"),
            taken { pause(false) },
        )
        assertEquals(true, observed.last())
    }

    @Test
    fun onlyWhatIsTurnedOnIsRestoredAndAllOfItEndsWithTheService() {
        native.enabled += AgentConnection.Remote
        assertEquals(
            listOf("foreground:Remote:true", "serve:Remote"),
            taken { connections.restore(AgentConnection.Local, AgentConnection.Remote) },
        )
        assertEquals(listOf("serve:Remote"), taken { connections.restore(AgentConnection.Remote) })
        assertEquals(listOf("foreground:Remote:false"), taken { connections.detach() })
        assertTrue(AgentConnection.Remote in native.enabled)
        assertTrue("UNKNOWN_OPERATION" in connections.call("submit", nothing))
        assertEquals(listOf("stop_controls"), taken { assertEquals("{}", connections.call("stop_controls", nothing)) })
    }
}
