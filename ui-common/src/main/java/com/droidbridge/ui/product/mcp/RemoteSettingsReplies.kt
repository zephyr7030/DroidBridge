package com.droidbridge.ui.product.mcp

import java.security.SecureRandom
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.longOrNull

const val REMOTE_TRANSPORT_EXTERNAL = "external"
const val REMOTE_TRANSPORT_TAILSCALE_FUNNEL = "tailscale_funnel"
const val REMOTE_TRANSPORT_TAILSCALE_TAILNET = "tailscale_tailnet"

/** The runtime host's remote access settings as the shared UI shows them. */
data class RemoteSettings(
    val configured: Boolean,
    val enabled: Boolean,
    val state: String,
    val transport: String = REMOTE_TRANSPORT_TAILSCALE_FUNNEL,
    val tsnetAvailable: Boolean = false,
    val authUrl: String? = null,
    val enableUrl: String? = null,
    val tsnetDetail: String? = null,
    val publicOrigin: String?,
    val endpoint: String?,
    val tunnelTarget: String?,
    val pairingExpiresMillis: Long? = null,
    val pairingCode: String? = null,
    val clients: List<RemoteClient>,
) {
    val isTailscale: Boolean
        get() = transport == REMOTE_TRANSPORT_TAILSCALE_FUNNEL || transport == REMOTE_TRANSPORT_TAILSCALE_TAILNET
}

data class RemoteClient(
    val clientId: String,
    val name: String?,
    val redirectHost: String,
    val authorizedMillis: Long,
    val lastUsedMillis: Long?,
)

const val REMOTE_TRANSPORT_FAILED = "TRANSPORT_FAILED"

object RemoteReplies {
    /** The settings, or the error code the runtime host answered with. */
    fun parse(reply: String): Pair<RemoteSettings?, String?> {
        val value = runCatching { Json.parseToJsonElement(reply).jsonObject }.getOrNull()
            ?: return null to REMOTE_TRANSPORT_FAILED
        value.text("error")?.let { return null to it }
        val settings = runCatching {
            RemoteSettings(
                configured = value.flag("configured")!!,
                enabled = value.flag("enabled")!!,
                state = value.text("state")!!,
                transport = value.text("transport") ?: REMOTE_TRANSPORT_EXTERNAL,
                tsnetAvailable = value.flag("tsnet_available") ?: false,
                authUrl = value.text("auth_url"),
                enableUrl = value.text("enable_url"),
                tsnetDetail = value.text("tsnet_detail"),
                publicOrigin = value.text("public_origin"),
                endpoint = value.text("endpoint"),
                tunnelTarget = value.text("tunnel_target"),
                pairingExpiresMillis = value.number("pairing_expires_ms"),
                pairingCode = value.text("pairing_code"),
                clients = (value["clients"] as? JsonArray).orEmpty().map { element ->
                    val client = element.jsonObject
                    RemoteClient(
                        clientId = client.text("client_id")!!,
                        name = client.text("client_name"),
                        redirectHost = client.text("redirect_host").orEmpty(),
                        authorizedMillis = client.number("authorized_ms")!!,
                        lastUsedMillis = client.number("last_used_ms"),
                    )
                },
            )
        }.getOrNull()
        return if (settings == null) null to REMOTE_TRANSPORT_FAILED else settings to null
    }

    private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull
    private fun JsonObject.flag(key: String): Boolean? = (this[key] as? JsonPrimitive)?.booleanOrNull
    private fun JsonObject.number(key: String): Long? = (this[key] as? JsonPrimitive)?.longOrNull
}

object RemotePinGenerator {
    private val random = SecureRandom()

    /** Generates a 6-digit numeric pairing PIN suitable for OAuth authorization approval. */
    fun sixDigit(): String = "%06d".format(random.nextInt(1_000_000))
}
