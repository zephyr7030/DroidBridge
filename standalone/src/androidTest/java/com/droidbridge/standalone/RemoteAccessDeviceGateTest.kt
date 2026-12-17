package com.droidbridge.standalone

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.droidbridge.standalone.client.DroidBridgeClient
import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.product.mcp.McpListenerState
import com.droidbridge.ui.product.mcp.McpSettingsReplies
import com.droidbridge.ui.product.mcp.RemoteReplies
import java.net.InetSocketAddress
import java.net.Socket
import java.net.URI
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * End-to-end real-device verification for App-edition OAuth 2.1 Remote Access:
 * runs with Local MCP disabled, completes Discovery -> DCR -> Authorize(PIN) -> Token -> tools/call,
 * rejects loopback calls while Local MCP is off, revokes the client, and cleans up.
 */
@RunWith(AndroidJUnit4::class)
class RemoteAccessDeviceGateTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun appEditionRemoteAccessServesOAuthWithoutLocalMcpAndCleansUp() = runBlocking {
        val client = DroidBridgeClient(context)
        client.bind()
        try {
            withTimeout(15_000) { client.state.filterIsInstance<ClientState.Available>().first() }
            // Ensure Local MCP is turned off so we prove decoupled remote-only serving.
            val mcpOff = requireNotNull(McpSettingsReplies.settings(client.setMcpEnabled(false)))
            assertFalse(mcpOff.enabled)
            assertEquals(McpListenerState.Stopped, mcpOff.listener)
            client.clearRemote()

            val (configured, configureError) = RemoteReplies.parse(
                client.configureRemote("https://$REMOTE_HOST/"),
            )
            assertEquals(null, configureError)
            assertNotNull(configured)
            assertEquals("running", configured!!.state)
            assertEquals("https://$REMOTE_HOST/mcp", configured.endpoint)
            val port = URI(requireNotNull(configured.tunnelTarget)).port
            assertTrue("unexpected loopback port: $port", port > 0)

            // Local MCP remains stopped while the listener serves remote access only.
            val mcpDuringRemote = requireNotNull(McpSettingsReplies.settings(client.mcpSettings()))
            assertEquals(McpListenerState.Stopped, mcpDuringRemote.listener)

            // Loopback request to /mcp without remote Host is refused with 404.
            val loopbackRefused = sendHttp(
                port = port,
                host = "127.0.0.1:$port",
                method = "POST",
                target = "/mcp",
                headers = listOf("Content-Type" to "application/json"),
                body = "{}",
            )
            assertEquals(404, loopbackRefused.status)

            // 1. OAuth protected resource discovery
            val discovery = sendHttp(port, REMOTE_HOST, "GET", "/.well-known/oauth-protected-resource")
            assertEquals(discovery.body, 200, discovery.status)
            assertTrue(discovery.body, discovery.body.contains("\"resource\":\"https://$REMOTE_HOST/mcp\""))

            // 2. Dynamic Client Registration
            val registered = sendHttp(
                port = port,
                host = REMOTE_HOST,
                method = "POST",
                target = "/oauth/register",
                headers = listOf("Content-Type" to "application/json"),
                body = JSONObject()
                    .put("redirect_uris", JSONArray().put(REDIRECT_URI))
                    .put("client_name", "Gemini")
                    .toString(),
            )
            assertEquals(registered.body, 201, registered.status)
            val clientId = JSONObject(registered.body).getString("client_id")

            // 3. Authorization page + PIN approval
            val page = sendHttp(
                port = port,
                host = REMOTE_HOST,
                method = "GET",
                target = "/oauth/authorize?response_type=code&client_id=$clientId" +
                    "&redirect_uri=https%3A%2F%2Fclient.example.com%2Fcb&state=xyz" +
                    "&code_challenge=$CHALLENGE&code_challenge_method=S256",
            )
            assertEquals(page.body, 200, page.status)
            val marker = "name=request value=\""
            val start = page.body.indexOf(marker).also { assertTrue(page.body, it >= 0) } + marker.length
            val requestToken = page.body.substring(start, page.body.indexOf('"', start))

            // Issue on-demand pairing code AFTER opening /oauth/authorize to prove in-place pairing.
            val (paired, pairError) = RemoteReplies.parse(client.pairRemote())
            assertEquals(null, pairError)
            val pairingCode = requireNotNull(paired?.pairingCode)
            assertEquals(6, pairingCode.length)

            val approved = sendHttp(
                port = port,
                host = REMOTE_HOST,
                method = "POST",
                target = "/oauth/authorize",
                headers = listOf("Content-Type" to "application/x-www-form-urlencoded"),
                body = "request=$requestToken&pin=$pairingCode&decision=allow",
            )
            assertEquals(approved.body, 302, approved.status)
            val location = requireNotNull(approved.headers["location"])
            val code = URI(location).rawQuery.split('&').first { it.startsWith("code=") }.substringAfter("code=")

            // 4. Token exchange (PKCE)
            val tokenReply = sendHttp(
                port = port,
                host = REMOTE_HOST,
                method = "POST",
                target = "/oauth/token",
                headers = listOf("Content-Type" to "application/x-www-form-urlencoded"),
                body = "grant_type=authorization_code&code=$code&client_id=$clientId" +
                    "&redirect_uri=https%3A%2F%2Fclient.example.com%2Fcb&code_verifier=$VERIFIER",
            )
            assertEquals(tokenReply.body, 200, tokenReply.status)
            val accessToken = JSONObject(tokenReply.body).getString("access_token")

            // 5. Authorized MCP tools/call through public origin
            val callBody = JSONObject()
                .put("jsonrpc", "2.0")
                .put("id", 1)
                .put("method", "tools/call")
                .put(
                    "params",
                    JSONObject()
                        .put("name", "context")
                        .put(
                            "arguments",
                            JSONObject()
                                .put("action", "status")
                                .put("input", JSONObject().put("detail", "full")),
                        )
                        .put(
                            "_meta",
                            JSONObject()
                                .put("io.modelcontextprotocol/protocolVersion", "2026-07-28")
                                .put("io.modelcontextprotocol/clientCapabilities", JSONObject()),
                        ),
                )
                .toString()
            val callReply = sendHttp(
                port = port,
                host = REMOTE_HOST,
                method = "POST",
                target = "/mcp",
                headers = listOf(
                    "Authorization" to "Bearer $accessToken",
                    "Content-Type" to "application/json",
                    "Accept" to "application/json, text/event-stream",
                    "MCP-Protocol-Version" to "2026-07-28",
                    "Mcp-Method" to "tools/call",
                    "Mcp-Name" to "context",
                ),
                body = callBody,
            )
            assertEquals(callReply.body, 200, callReply.status)
            assertTrue(callReply.body, callReply.body.contains("\"apk_runtime\""))

            // 6. Approved client is listed and can be revoked
            val (listed, listError) = RemoteReplies.parse(client.remoteSettings())
            assertEquals(null, listError)
            assertEquals(1, listed!!.clients.size)
            assertEquals("Gemini", listed.clients.single().name)
            assertNotNull(listed.clients.single().lastUsedMillis)

            val (revoked, revokeError) = RemoteReplies.parse(client.revokeRemoteClient(clientId))
            assertEquals(null, revokeError)
            assertTrue(revoked!!.clients.isEmpty())

            val afterRevoke = sendHttp(
                port = port,
                host = REMOTE_HOST,
                method = "POST",
                target = "/mcp",
                headers = listOf(
                    "Authorization" to "Bearer $accessToken",
                    "Content-Type" to "application/json",
                    "Accept" to "application/json, text/event-stream",
                    "MCP-Protocol-Version" to "2026-07-28",
                    "Mcp-Method" to "tools/call",
                    "Mcp-Name" to "context",
                ),
                body = callBody,
            )
            assertEquals(afterRevoke.body, 401, afterRevoke.status)

            // 7. Turning off remote closes the socket cleanly when Local MCP is also off
            val (disabled, disableError) = RemoteReplies.parse(client.setRemoteEnabled(false))
            assertEquals(null, disableError)
            assertEquals("off", disabled!!.state)
            assertFalse("loopback port stayed open after disabling remote", isPortOpen(port))

            val (cleared, clearError) = RemoteReplies.parse(client.clearRemote())
            assertEquals(null, clearError)
            assertFalse(cleared!!.configured)
        } finally {
            runCatching { client.clearRemote() }
            client.unbind()
        }
    }

    @Test
    fun appEditionEmbeddedTailscaleStartsEmitsAuthUrlAndCleansUp() = runBlocking {
        val client = DroidBridgeClient(context)
        client.bind()
        try {
            withTimeout(15_000) { client.state.filterIsInstance<ClientState.Available>().first() }
            client.setMcpEnabled(false)
            client.clearRemote()

            val (initial, initError) = RemoteReplies.parse(client.remoteSettings())
            assertEquals(null, initError)
            assertTrue("expected libdroidbridge_tsnet.so to be available: $initial", initial!!.tsnetAvailable)

            val (started, startError) = RemoteReplies.parse(
                client.configureRemote("", "tailscale_funnel"),
            )
            assertEquals(null, startError)
            assertNotNull(started)
            assertEquals("tailscale_funnel", started!!.transport)
            assertTrue("unexpected initial tsnet state: ${started.state}", started.state in setOf("starting", "needs_login", "running"))

            var latest = requireNotNull(started)
            withTimeout(25_000) {
                while (latest.state == "starting") {
                    kotlinx.coroutines.delay(500)
                    val (polled, pollErr) = RemoteReplies.parse(client.remoteSettings())
                    assertEquals(null, pollErr)
                    latest = requireNotNull(polled)
                }
            }
            assertEquals("expected needs_login from fresh tsnet state: $latest", "needs_login", latest.state)
            assertTrue(
                "expected Tailscale login URL, got ${latest.authUrl}",
                latest.authUrl?.startsWith("https://login.tailscale.com/") == true,
            )

            val (cleared, clearErr) = RemoteReplies.parse(client.clearRemote())
            assertEquals(null, clearErr)
            assertFalse(cleared!!.configured)
            assertEquals("off", cleared.state)
        } finally {
            runCatching { client.clearRemote() }
            client.unbind()
        }
    }

    private data class HttpReply(
        val status: Int,
        val headers: Map<String, String>,
        val body: String,
    )

    private fun sendHttp(
        port: Int,
        host: String,
        method: String,
        target: String,
        headers: List<Pair<String, String>> = emptyList(),
        body: String = "",
    ): HttpReply {
        val bodyBytes = body.toByteArray(Charsets.UTF_8)
        Socket().use { socket ->
            socket.connect(InetSocketAddress("127.0.0.1", port), 3_000)
            socket.soTimeout = 10_000
            val out = socket.getOutputStream()
            val head = buildString {
                append("$method $target HTTP/1.1\r\n")
                append("Host: $host\r\n")
                append("Connection: close\r\n")
                headers.forEach { (name, value) -> append("$name: $value\r\n") }
                append("Content-Length: ${bodyBytes.size}\r\n\r\n")
            }
            out.write(head.toByteArray(Charsets.ISO_8859_1))
            out.write(bodyBytes)
            out.flush()
            val raw = socket.getInputStream().readBytes().toString(Charsets.UTF_8)
            val split = raw.indexOf("\r\n\r\n").also { assertTrue(raw, it >= 0) }
            val headerLines = raw.substring(0, split).split("\r\n")
            val status = headerLines.first().split(' ')[1].toInt()
            val parsedHeaders = headerLines.drop(1).mapNotNull { line ->
                val idx = line.indexOf(": ")
                if (idx > 0) line.substring(0, idx).lowercase() to line.substring(idx + 2) else null
            }.toMap()
            return HttpReply(status, parsedHeaders, raw.substring(split + 4))
        }
    }

    private fun isPortOpen(port: Int): Boolean = runCatching {
        Socket().use { it.connect(InetSocketAddress("127.0.0.1", port), 300) }
        true
    }.getOrDefault(false)

    private companion object {
        const val REMOTE_HOST = "pad.example.xyz"
        const val REDIRECT_URI = "https://client.example.com/cb"
        const val PIN = "246813"
        const val VERIFIER = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
        const val CHALLENGE = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    }
}
