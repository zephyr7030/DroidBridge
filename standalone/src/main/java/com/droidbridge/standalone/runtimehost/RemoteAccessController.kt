package com.droidbridge.standalone.runtimehost

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** Native bridge for remote OAuth 2.1 access backed by Rust `runtime::RemoteAccessManager`. */
internal interface RemoteAccessPort {
    fun settings(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String?
    fun configure(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        transport: String,
        publicUrl: String,
    ): String?
    fun pair(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String?
    fun setEnabled(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        enabled: Boolean,
    ): String?
    fun revoke(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        clientId: String,
    ): String?
    fun clear(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String?
    fun restore(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): Boolean
    fun suspend(): Boolean
    fun isEnabled(baseDir: String): Boolean
    fun updateDns(serversCsv: String): Boolean
}

internal object NativeRemoteAccessPort : RemoteAccessPort {
    override fun settings(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String? =
        NativeRuntime.nativeRemoteSettings(baseDir, port, productVersion, tsnetBinary)

    override fun configure(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        transport: String,
        publicUrl: String,
    ): String? = NativeRuntime.nativeRemoteConfigure(
        baseDir,
        port,
        productVersion,
        tsnetBinary,
        transport,
        publicUrl,
    )

    override fun pair(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String? =
        NativeRuntime.nativeRemotePair(baseDir, port, productVersion, tsnetBinary)

    override fun setEnabled(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        enabled: Boolean,
    ): String? = NativeRuntime.nativeRemoteSetEnabled(baseDir, port, productVersion, tsnetBinary, enabled)

    override fun revoke(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        clientId: String,
    ): String? = NativeRuntime.nativeRemoteRevoke(baseDir, port, productVersion, tsnetBinary, clientId)

    override fun clear(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): String? =
        NativeRuntime.nativeRemoteClear(baseDir, port, productVersion, tsnetBinary)

    override fun restore(baseDir: String, port: Int, productVersion: String, tsnetBinary: String?): Boolean =
        NativeRuntime.nativeRemoteRestore(baseDir, port, productVersion, tsnetBinary)

    override fun suspend(): Boolean = NativeRuntime.nativeRemoteSuspend()

    override fun isEnabled(baseDir: String): Boolean = NativeRuntime.nativeRemoteIsEnabled(baseDir)

    override fun updateDns(serversCsv: String): Boolean = NativeRuntime.nativeRemoteUpdateDns(serversCsv)
}

/**
 * Coordinates the APK Service's foreground keeper, Android DNS updates, and Shizuku keep-alive
 * observer with the single-authority Rust `RemoteAccessManager` over `remote.json`.
 */
internal class RemoteAccessController(
    private val directory: File,
    private val port: Int,
    private val productVersion: String,
    private val tsnetBinary: String? = null,
    private val native: RemoteAccessPort = NativeRemoteAccessPort,
) {
    private val lock = Any()
    private val baseDir: String get() = directory.absolutePath

    var enabledObserver: ((Boolean) -> Unit)? = null
        set(value) {
            field = value
            value?.invoke(synchronized(lock) { native.isEnabled(baseDir) })
        }

    fun settings(): String = synchronized(lock) {
        ensureDirectory()
        native.settings(baseDir, port, productVersion, tsnetBinary) ?: IO_ERROR
    }

    fun configure(
        transport: String,
        publicUrl: String,
        foreground: (Boolean) -> Unit,
    ): String = synchronized(lock) {
        if (!ensureDirectory()) return IO_ERROR
        val wasEnabled = native.isEnabled(baseDir)
        try {
            foreground(true)
        } catch (_: RuntimeException) {
            if (!wasEnabled) return FGS_START_REJECTED
        }
        val reply = native.configure(baseDir, port, productVersion, tsnetBinary, transport, publicUrl)
            ?: IO_ERROR
        val active = isActiveReply(reply)
        val nowEnabled = native.isEnabled(baseDir)
        if (!active) foreground(false)
        enabledObserver?.invoke(nowEnabled)
        reply
    }

    fun pair(): String = synchronized(lock) {
        if (!ensureDirectory()) return IO_ERROR
        native.pair(baseDir, port, productVersion, tsnetBinary) ?: IO_ERROR
    }

    fun setEnabled(enabled: Boolean, foreground: (Boolean) -> Unit): String = synchronized(lock) {
        if (!ensureDirectory()) return IO_ERROR
        if (enabled) {
            try {
                foreground(true)
            } catch (_: RuntimeException) {
                return FGS_START_REJECTED
            }
            val reply = native.setEnabled(baseDir, port, productVersion, tsnetBinary, true) ?: IO_ERROR
            val active = isActiveReply(reply)
            if (!active) foreground(false)
            enabledObserver?.invoke(native.isEnabled(baseDir))
            reply
        } else {
            val reply = native.setEnabled(baseDir, port, productVersion, tsnetBinary, false) ?: IO_ERROR
            foreground(false)
            enabledObserver?.invoke(native.isEnabled(baseDir))
            reply
        }
    }

    fun revoke(clientId: String): String = synchronized(lock) {
        if (!ensureDirectory()) return IO_ERROR
        native.revoke(baseDir, port, productVersion, tsnetBinary, clientId) ?: IO_ERROR
    }

    fun clear(foreground: (Boolean) -> Unit): String = synchronized(lock) {
        ensureDirectory()
        val reply = native.clear(baseDir, port, productVersion, tsnetBinary) ?: IO_ERROR
        foreground(false)
        enabledObserver?.invoke(false)
        reply
    }

    fun restore(foreground: (Boolean) -> Unit): Unit = synchronized(lock) {
        if (!native.isEnabled(baseDir)) return
        try {
            foreground(true)
        } catch (_: RuntimeException) {
            return
        }
        if (!native.restore(baseDir, port, productVersion, tsnetBinary)) {
            foreground(false)
        }
    }

    fun suspend(foreground: (Boolean) -> Unit): Unit = synchronized(lock) {
        native.suspend()
        foreground(false)
    }

    fun updateDns(servers: List<String>) {
        val csv = servers.map(String::trim).filter(String::isNotEmpty).distinct().joinToString(",")
        native.updateDns(csv)
    }

    private fun ensureDirectory(): Boolean = directory.isDirectory || directory.mkdirs()

    private fun isActiveReply(reply: String): Boolean = runCatching {
        Json.parseToJsonElement(reply).jsonObject["state"]?.jsonPrimitive?.content in ACTIVE_STATES
    }.getOrDefault(false)

    private companion object {
        val ACTIVE_STATES = setOf("running", "starting", "needs_login", "funnel_unavailable")
        const val IO_ERROR = """{"schema_version":1,"error":"IO_ERROR"}"""
        const val FGS_START_REJECTED = """{"schema_version":1,"error":"FGS_START_REJECTED"}"""
    }
}
