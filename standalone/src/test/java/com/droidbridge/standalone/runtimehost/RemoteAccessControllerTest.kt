package com.droidbridge.standalone.runtimehost

import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteAccessControllerTest {
    private class FakeRemotePort : RemoteAccessPort {
        val events = mutableListOf<String>()
        var enabled = false
        var configured = false
        var state = "off"
        var configureError: String? = null
        var clearError: String? = null
        var restoreSucceeds = true
        var lastDnsCsv: String? = null

        override fun settings(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String =
            statusReply()

        override fun configure(
            baseDir: String,
            port: Int,
            productVersion: String,
            tsnetBinary: String?,
            transport: String,
            publicUrl: String,
            deviceName: String,
        ): String {
            events += "configure:$transport"
            configureError?.let { return """{"schema_version":1,"error":"$it"}""" }
            configured = true
            enabled = true
            state = if (transport == "external") "running" else "needs_login"
            return statusReply()
        }

        override fun pair(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String {
            events += "pair"
            return """{"schema_version":1,"configured":$configured,"enabled":$enabled,"state":"$state","pairing_code":"482913","pairing_expires_ms":9999999999999,"clients":[]}"""
        }

        override fun setEnabled(
            baseDir: String,
            port: Int,
            productVersion: String,
            tsnetBinary: String?,
            enabled: Boolean,
        ): String {
            events += "setEnabled:$enabled"
            this.enabled = enabled
            state = if (enabled) "running" else "off"
            return statusReply()
        }

        override fun revoke(
            baseDir: String,
            port: Int,
            productVersion: String,
            tsnetBinary: String?,
            clientId: String,
        ): String {
            events += "revoke:$clientId"
            return statusReply()
        }

        override fun rename(
            baseDir: String,
            port: Int,
            productVersion: String,
            tsnetBinary: String?,
            clientId: String,
            name: String,
        ): String {
            events += "rename:$clientId"
            return statusReply()
        }

        override fun clear(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String {
            events += "clear"
            clearError?.let { return """{"schema_version":1,"error":"$it"}""" }
            configured = false
            enabled = false
            state = "off"
            return statusReply()
        }

        override fun restore(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): Boolean {
            events += "restore"
            if (restoreSucceeds) state = "running"
            return restoreSucceeds
        }

        override fun suspend(): Boolean {
            events += "suspend"
            state = "off"
            return true
        }

        override fun isEnabled(baseDir: String): Boolean = enabled

        override fun updateDns(serversCsv: String): Boolean {
            lastDnsCsv = serversCsv
            return true
        }

        private fun statusReply(): String =
            """{"schema_version":1,"configured":$configured,"enabled":$enabled,"state":"$state","clients":[]}"""
    }

    @Test
    fun foregroundStartsBeforeConfigureAndStaysHeldDuringTailscaleLogin() {
        val dir = Files.createTempDirectory("droidbridge-remote-ctrl").toFile()
        try {
            val port = FakeRemotePort()
            val controller = RemoteAccessController(dir, 8765, "0.6.0", "/lib/libdroidbridge_tsnet.so", port)
            val observed = mutableListOf<Boolean>()
            controller.enabledObserver = { observed += it }

            controller.configure("tailscale_funnel", "", "") { active ->
                port.events += "fg:$active"
            }
            assertEquals(listOf("fg:true", "configure:tailscale_funnel"), port.events)
            assertEquals(listOf(false, true), observed)

            controller.updateDns(listOf("223.5.5.5", " 1.1.1.1 ", "223.5.5.5"))
            assertEquals("223.5.5.5,1.1.1.1", port.lastDnsCsv)

            port.events.clear()
            controller.setEnabled(false) { active -> port.events += "fg:$active" }
            assertEquals(listOf("setEnabled:false", "fg:false"), port.events)
            assertEquals(listOf(false, true, false), observed)

            port.events.clear()
            controller.setEnabled(true) { active -> port.events += "fg:$active" }
            assertEquals(listOf("fg:true", "setEnabled:true"), port.events)

            port.events.clear()
            controller.clear { active -> port.events += "fg:$active" }
            assertEquals(listOf("clear", "fg:false"), port.events)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun rejectedForegroundRefusesEnableAndValidationFailureReleasesForeground() {
        val dir = Files.createTempDirectory("droidbridge-remote-fgs").toFile()
        try {
            val port = FakeRemotePort()
            val controller = RemoteAccessController(dir, 8765, "0.6.0", null, port)

            val rejected = controller.configure("external", "https://phone.example.com", "") {
                throw SecurityException("background start blocked")
            }
            assertTrue(rejected.contains("FGS_START_REJECTED"))
            assertTrue(port.events.isEmpty())

            port.configureError = "INVALID_URL"
            val failed = controller.configure("external", "http://bad", "") { active ->
                port.events += "fg:$active"
            }
            assertTrue(failed.contains("INVALID_URL"))
            assertEquals(listOf("fg:true", "configure:external", "fg:false"), port.events)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun refusedChangesKeepTheForegroundOfTheRemoteThatStillRuns() {
        val dir = Files.createTempDirectory("droidbridge-remote-keep").toFile()
        try {
            val port = FakeRemotePort()
            val controller = RemoteAccessController(dir, 8765, "0.6.0", null, port)
            val observed = mutableListOf<Boolean>()
            controller.enabledObserver = { observed += it }
            controller.configure("external", "https://phone.example.com", "") { active -> port.events += "fg:$active" }

            port.events.clear()
            port.configureError = "INVALID_URL"
            controller.configure("external", "http://bad", "") { active -> port.events += "fg:$active" }
            assertEquals(listOf("fg:true", "configure:external"), port.events)

            port.events.clear()
            port.clearError = "IO_ERROR"
            controller.clear { active -> port.events += "fg:$active" }
            assertEquals(listOf("clear"), port.events)
            assertEquals(listOf(false, true, true, true), observed)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun aWakeRestoresOnlyARemoteThatIsTurnedOn() {
        val dir = Files.createTempDirectory("droidbridge-remote-wake").toFile()
        try {
            val port = FakeRemotePort()
            val controller = RemoteAccessController(dir, 8765, "0.6.0", null, port)

            controller.restore { active -> port.events += "fg:$active" }
            assertTrue(port.events.isEmpty())

            port.enabled = true
            controller.restore { active -> port.events += "fg:$active" }
            assertEquals(listOf("fg:true", "restore"), port.events)
        } finally {
            dir.deleteRecursively()
        }
    }
}
