package com.droidbridge.ui

import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.mcp.McpViewModel
import com.droidbridge.ui.mcp.RemoteAccessViewModel
import com.droidbridge.ui.mcp.TunnelViewModel
import java.lang.reflect.Proxy
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class I11_ConnectionPagesTest {
    private val replies = mapOf(
        "mcpSettings" to """{"schema_version":1,"enabled":false,"listener":"stopped","endpoint":"http://127.0.0.1:18765/mcp","protocol_version":"2026-07-28"}""",
        "tunnelSettings" to """{"schema_version":1,"configured":false,"enabled":false,"state":"stopped","protocol_version":"2026-07-28"}""",
        "remoteSettings" to """{"schema_version":1,"configured":false,"enabled":false,"state":"disabled"}""",
    )
    private val client = Proxy.newProxyInstance(
        RuntimeConnection::class.java.classLoader,
        arrayOf(RuntimeConnection::class.java),
    ) { _, method, _ -> replies.getValue(method.name) } as RuntimeConnection

    @Test
    fun theReadsAPageMakesByItselfLeaveItsControlsUsable() = runBlocking {
        val mcp = McpViewModel(client).also { it.poll() }.state.value
        assertEquals(false, mcp.settings?.enabled)
        assertFalse(mcp.unread || mcp.loading)

        val tunnel = TunnelViewModel(client).also { it.poll() }.state.value
        assertEquals(false, tunnel.settings?.enabled)
        assertFalse(tunnel.unread || tunnel.loading)

        val remote = RemoteAccessViewModel(client).also { it.poll() }.state.value
        assertEquals(false, remote.settings?.enabled)
        assertFalse(remote.unread || remote.loading)
    }
}
