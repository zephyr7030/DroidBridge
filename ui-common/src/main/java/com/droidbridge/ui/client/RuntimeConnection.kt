package com.droidbridge.ui.client

import kotlinx.coroutines.flow.StateFlow

/**
 * The one way the UI reaches the Runtime host of its edition. Every reply is the host's own JSON
 * text in the shape the product parsers read; a transport failure throws.
 */
interface RuntimeConnection {
    val state: StateFlow<ClientState>

    /** Rereads the Runtime status now. */
    fun recheck()

    suspend fun submit(envelope: ByteArray): ByteArray

    /** The S-MCP-003 settings reply `{schema_version,enabled,listener,...}` or `{error}`. */
    suspend fun mcpSettings(): String

    /** Returns only after the listener is live or has failed (S-MCP-004). */
    suspend fun setMcpEnabled(enabled: Boolean): String

    suspend fun rotateMcpToken(): String

    suspend fun revealMcpToken(): String

    suspend fun tunnelSettings(): String

    suspend fun configureTunnel(tunnelId: String, apiKey: String): String

    suspend fun setTunnelEnabled(enabled: Boolean): String

    suspend fun clearTunnel(): String

    /** The remote access settings reply `{schema_version,configured,enabled,state,...}` or `{error}`. */
    suspend fun remoteSettings(): String

    /**
     * Saves the transport and what it needs: the public address, Cloudflare's [token] with it, or for
     * Tailscale, which names the address itself, the [deviceName], blank for the default one.
     */
    suspend fun configureRemote(
        publicUrl: String,
        transport: String = "external",
        token: String = "",
        deviceName: String = "",
    ): String

    /** Issues a temporary 6-digit pairing code on the running remote OAuth server. */
    suspend fun pairRemote(): String

    suspend fun setRemoteEnabled(enabled: Boolean): String

    suspend fun revokeRemoteClient(clientId: String): String

    suspend fun renameRemoteClient(clientId: String, name: String): String

    suspend fun clearRemote(): String

    /** The S-UI-017 `{schema_version,blocker,cleanup}` reply or `{error}`. */
    suspend fun maintenanceState(): String

    /** The S-UI-017 live diagnostics snapshot. */
    suspend fun diagnosticsSnapshot(): String

    /** Returns only after a fresh Runtime instance is active or the reset failed. */
    suspend fun resetRuntimeData(): String

    suspend fun strandedExecutions(): Int

    suspend fun clearStrandedExecutions(): String
}
