package com.droidbridge.ui.client

import java.io.IOException
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/**
 * The one way the UI reaches the Runtime host of its edition. Every reply is the host's own JSON
 * text in the shape the product parsers read; a transport failure throws.
 */
interface RuntimeConnection {
    val state: StateFlow<ClientState>

    /** Rereads the Runtime status now. */
    fun recheck()

    suspend fun submit(envelope: ByteArray): ByteArray

    /**
     * Runs one operation of the agent connections, which both editions share, and returns its reply:
     * the committed state or `{schema_version,error}`.
     */
    suspend fun connections(operation: String, payload: JsonObject = JsonObject(emptyMap())): String

    /** The S-MCP-003 settings reply `{schema_version,enabled,listener,...}` or `{error}`. */
    suspend fun mcpSettings(): String = connections("mcp_settings")

    /** Returns only after the listener is live or has failed (S-MCP-004). */
    suspend fun setMcpEnabled(enabled: Boolean): String = connections("mcp_set_enabled", fields("enabled" to enabled))

    /** Moves the listener that Local MCP and remote access share, and restarts every connection. */
    suspend fun setMcpPort(port: Int): String = connections("mcp_set_port", fields("port" to port))

    suspend fun rotateMcpToken(): String = connections("mcp_rotate_token")

    suspend fun revealMcpToken(): String = connections("mcp_reveal_token")

    suspend fun tunnelSettings(): String = connections("tunnel_settings")

    suspend fun configureTunnel(tunnelId: String, apiKey: String): String =
        connections("tunnel_configure", fields("tunnel_id" to tunnelId, "api_key" to apiKey))

    suspend fun setTunnelEnabled(enabled: Boolean): String =
        connections("tunnel_set_enabled", fields("enabled" to enabled))

    suspend fun clearTunnel(): String = connections("tunnel_clear")

    /** The remote access settings reply `{schema_version,configured,enabled,state,...}` or `{error}`. */
    suspend fun remoteSettings(): String = connections("remote_settings")

    /** What the program that carries the connection told last: `{schema_version,lines:[{at_ms,text,error}]}`. */
    suspend fun remoteLog(): String = connections("remote_log")

    /**
     * Saves the transport and what it needs: the public address, Cloudflare's [token] with it, or for
     * Tailscale, which names the address itself, the [deviceName], blank for the default one.
     */
    suspend fun configureRemote(
        publicUrl: String,
        transport: String = "external",
        token: String = "",
        deviceName: String = "",
    ): String = connections(
        "remote_configure",
        fields("transport" to transport, "public_url" to publicUrl, "token" to token, "device_name" to deviceName),
    )

    /** Issues a temporary 6-digit pairing code on the running remote OAuth server. */
    suspend fun pairRemote(): String = connections("remote_pair")

    suspend fun setRemoteEnabled(enabled: Boolean): String =
        connections("remote_set_enabled", fields("enabled" to enabled))

    suspend fun revokeRemoteClient(clientId: String): String =
        connections("remote_revoke", fields("client_id" to clientId))

    suspend fun renameRemoteClient(clientId: String, name: String): String =
        connections("remote_rename", fields("client_id" to clientId, "name" to name))

    suspend fun clearRemote(): String = connections("remote_clear")

    /** One [page] of what agents did, newest first: `{schema_version,entries,older}` or `{error}`. */
    suspend fun activity(page: JsonObject = JsonObject(emptyMap())): String = connections("activity", page)

    /** One call with its whole subject: `{schema_version,entry}` or `{error}`. */
    suspend fun activityEntry(id: String): String = connections("activity_entry", fields("id" to id))

    suspend fun clearActivity(): String = connections("activity_clear")

    /** Whether the user has paused agents and Automations: `{schema_version,paused}` or `{error}`. */
    suspend fun pause(): String = connections("pause")

    suspend fun setPause(paused: Boolean): String = connections("pause_set", fields("paused" to paused))

    /** What stops an agent on the main screen: `{schema_version,button,volume_keys}` or `{error}`. */
    suspend fun stopControls(): String = connections("stop_controls")

    suspend fun setStopControls(button: Boolean, volumeKeys: Boolean): String =
        connections("stop_controls_set", fields("button" to button, "volume_keys" to volumeKeys))

    /** The S-UI-017 `{schema_version,blocker,cleanup}` reply or `{error}`. */
    suspend fun maintenanceState(): String

    /** The S-UI-017 live diagnostics snapshot. */
    suspend fun diagnosticsSnapshot(): String

    /** Returns only after a fresh Runtime instance is active or the reset failed. */
    suspend fun resetRuntimeData(): String

    suspend fun strandedExecutions(): Int

    suspend fun clearStrandedExecutions(): String
}

/**
 * The host behind this once it can be asked. A page asks as it appears, which after a start is before
 * the host is connected; only one that [state] reports away, or that does not come, is a failure.
 */
suspend fun <T : Any> StateFlow<T?>.connected(state: StateFlow<ClientState>): T =
    value ?: withTimeoutOrNull(CONNECT_LIMIT_MILLIS) {
        combine(state) { host, client -> host to (client is ClientState.Unavailable) }
            .first { (host, away) -> host != null || away }.first
    } ?: throw IOException("the Runtime host is not connected")

private const val CONNECT_LIMIT_MILLIS = 10_000L

private fun fields(vararg fields: Pair<String, Any>): JsonObject = JsonObject(
    fields.associate { (name, value) ->
        name to when (value) {
            is Boolean -> JsonPrimitive(value)
            is Number -> JsonPrimitive(value)
            else -> JsonPrimitive(value.toString())
        }
    },
)
