package com.droidbridge.ui.product.mcp

import java.text.Normalizer
import java.util.Locale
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
const val REMOTE_TRANSPORT_CLOUDFLARE = "cloudflare"
/** The tunnel is up, but Cloudflare sends this address somewhere other than here. */
const val REMOTE_ROUTE_MISMATCH = "route_mismatch"

/** The runtime host's remote access settings as the shared UI shows them. */
data class RemoteSettings(
    val configured: Boolean,
    val enabled: Boolean,
    val state: String,
    val transport: String = REMOTE_TRANSPORT_TAILSCALE_FUNNEL,
    val cloudflaredAvailable: Boolean = false,
    val authUrl: String? = null,
    val enableUrl: String? = null,
    val tsnetDetail: String? = null,
    /** The owner's name for this phone in Tailscale; null for the default one. */
    val deviceName: String? = null,
    val authFailure: RemoteAuthFailure? = null,
    val publicOrigin: String?,
    val endpoint: String?,
    val tunnelTarget: String?,
    val pairingExpiresMillis: Long? = null,
    val pairingCode: String? = null,
    val clients: List<RemoteClient>,
) {
    val isTailscale: Boolean
        get() = transport == REMOTE_TRANSPORT_TAILSCALE_FUNNEL || transport == REMOTE_TRANSPORT_TAILSCALE_TAILNET

    /** This side runs, so what is left to do is outside this phone. */
    val serving: Boolean get() = state == "running" || state == REMOTE_ROUTE_MISMATCH
}

/** One line of what the program that carries the connection tells while it starts. */
data class RemoteLogLine(val atMillis: Long, val text: String, val error: Boolean)

/** The last authorization that was refused; [code] names the reason. */
data class RemoteAuthFailure(val code: String, val atMillis: Long)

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
                cloudflaredAvailable = value.flag("cloudflared_available") ?: false,
                authUrl = value.text("auth_url"),
                enableUrl = value.text("enable_url"),
                tsnetDetail = value.text("tsnet_detail"),
                deviceName = value.text("device_name"),
                authFailure = (value["auth_failure"] as? JsonObject)?.let {
                    RemoteAuthFailure(it.text("code")!!, it.number("at_ms")!!)
                },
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

    /** Null when the reply is not a log. */
    fun log(reply: String): List<RemoteLogLine>? = runCatching {
        (Json.parseToJsonElement(reply).jsonObject["lines"] as JsonArray).map { element ->
            val line = element.jsonObject
            RemoteLogLine(line.number("at_ms")!!, line.text("text")!!, line.flag("error")!!)
        }
    }.getOrNull()

    private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull
    private fun JsonObject.flag(key: String): Boolean? = (this[key] as? JsonPrimitive)?.booleanOrNull
    private fun JsonObject.number(key: String): Long? = (this[key] as? JsonPrimitive)?.longOrNull
}

object TailscaleSetup {
    /** The name Tailscale gives this phone when the owner chose none. */
    const val DEFAULT_DEVICE_NAME = "droidbridge"
    private val validName = Regex("[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?")

    fun isDeviceName(name: String): Boolean = name.isEmpty() || validName.matches(name)

    /** The name for what the user typed; a Chinese keyboard types full-width letters and hyphens. */
    fun deviceName(typed: String): String =
        Normalizer.normalize(typed, Normalizer.Form.NFKC).trim().lowercase(Locale.ROOT)
}

object CloudflareSetup {
    const val TUNNELS_URL = "https://dash.cloudflare.com/?to=/:account/tunnels"

    /** Base64 of the JSON object that a tunnel token is. */
    private val token = Regex("eyJ[A-Za-z0-9+/]+={0,2}")

    /** The token in what the user copied, usually the whole install command of the dashboard. */
    fun token(pasted: String): String? = token.find(pasted)?.value

    /** A domain as it is bought: `example.com`, or `example.com.cn` under a shared ending. */
    private val boughtDomain = Regex("""[^.]+\.([^.]+|(ac|co|com|edu|gov|net|org)\.[a-z]{2})""")

    fun isBoughtDomain(name: String): Boolean = boughtDomain.matches(name)

    /** The subdomain and the domain of a public address, as the dashboard asks for them. */
    fun hostname(publicOrigin: String): Pair<String, String> {
        val labels = publicOrigin.substringAfter("://").split('.')
        val from = labels.indices.firstOrNull { isBoughtDomain(labels.drop(it).joinToString(".")) } ?: 1
        return labels.take(from).joinToString(".") to labels.drop(from).joinToString(".")
    }
}

/**
 * The public address for what the user typed. A name gets `https://`; for Cloudflare a bare domain
 * such as `example.com` also gets a subdomain of its own. An address typed in full stays as it is.
 */
fun completedAddress(typed: String, cloudflare: Boolean): String {
    val address = typed.trim().trimEnd('/')
    if (address.isEmpty() || "://" in address) return address
    val name = address.lowercase(Locale.ROOT)
    return "https://" + if (cloudflare && CloudflareSetup.isBoughtDomain(name)) "phone.$name" else name
}
