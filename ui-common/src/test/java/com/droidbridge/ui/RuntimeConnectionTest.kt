package com.droidbridge.ui

import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.connected
import java.io.IOException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Test

class RuntimeConnectionTest {
    private val host = MutableStateFlow<String?>(null)
    private val state = MutableStateFlow<ClientState>(ClientState.Connecting)

    @Test
    fun a_request_waits_for_a_host_that_is_still_connecting() = runBlocking {
        val asked = async(start = CoroutineStart.UNDISPATCHED) { host.connected(state) }
        assertFalse(asked.isCompleted)
        host.value = "host"
        assertEquals("host", asked.await())
        // Connected, it is asked whatever it last reported about itself.
        state.value = ClientState.Unavailable("RUNTIME_UNAVAILABLE")
        assertEquals("host", host.connected(state))
    }

    @Test
    fun a_request_fails_once_the_host_is_known_to_be_away() {
        assertThrows(IOException::class.java) {
            runBlocking {
                val asked = async(start = CoroutineStart.UNDISPATCHED) { host.connected(state) }
                state.value = ClientState.Unavailable("BACKEND_NOT_CONNECTED")
                asked.await()
            }
        }
    }
}
