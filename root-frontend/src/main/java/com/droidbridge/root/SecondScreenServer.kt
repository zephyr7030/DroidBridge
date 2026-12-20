@file:SuppressLint("PrivateApi", "DiscouragedPrivateApi")

package com.droidbridge.root

import android.annotation.SuppressLint
import android.app.ActivityManager
import android.content.AttributionSource
import android.content.Context
import android.os.Binder
import android.os.Bundle
import android.os.IBinder
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import android.util.Log
import com.droidbridge.secondscreen.SecondScreenHost
import com.droidbridge.secondscreen.SecondScreenReply
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.EOFException
import java.io.FileDescriptor
import java.io.FileInputStream
import java.io.FileOutputStream
import kotlin.concurrent.thread
import kotlin.system.exitProcess
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

/**
 * The root edition's second screen. The daemon runs this class as a process of its own, with the
 * frontend APK the module carries as class path, and sends it one request at a time: JSON after its
 * length, answered by the facts and the picture, each after its length. Every request goes through
 * the frontend App, which shows the user's window. The process ends with its input, which also
 * covers a daemon that died, and once no second screen was used for a while.
 */
internal object SecondScreenServer {
    private lateinit var host: SecondScreenHost
    private val session = SystemClock.elapsedRealtimeNanos()

    @Volatile
    private var usedAt = SystemClock.elapsedRealtime()

    /**
     * What the step being answered shows. It can be too large for a Binder call and the window needs
     * none of it, so only the other facts go through the frontend.
     */
    @Volatile
    private var image: ByteArray? = null

    @Volatile
    private var nodes: JsonElement? = null

    @JvmStatic
    fun main(arguments: Array<String>) {
        val frontend = Frontend(arguments.single())
        Looper.prepareMainLooper()
        val activityThread = Class.forName("android.app.ActivityThread")
        host = SecondScreenHost(
            activityThread.getMethod("getSystemContext")
                .invoke(activityThread.getMethod("systemMain").invoke(null)) as Context,
        )
        thread(name = "second-screen-requests") {
            val served = runCatching { serve(frontend) }
                .onFailure { Log.w(LOG_TAG, "second screen requests ended", it) }
            host.release()
            exitProcess(if (served.isSuccess) 0 else 1)
        }
        thread(name = "second-screen-watch") {
            do {
                Thread.sleep(WATCH_MS)
                val open = host.reclaimIdle()
                if (!open) frontend.release()
            } while (open || SystemClock.elapsedRealtime() - usedAt < IDLE_MS)
            exitProcess(0)
        }
        Looper.loop()
    }

    private fun serve(frontend: Frontend) {
        val input = DataInputStream(FileInputStream(FileDescriptor.`in`))
        val output = DataOutputStream(FileOutputStream(FileDescriptor.out).buffered())
        while (true) {
            val size = try {
                input.readInt()
            } catch (_: EOFException) {
                return
            }
            require(size in 1..MAX_REQUEST_BYTES) { "invalid second screen request length" }
            val request = ByteArray(size).also(input::readFully).decodeToString()
            usedAt = SystemClock.elapsedRealtime()
            image = null
            nodes = null
            val facts = try {
                val answered = frontend.execute(request)
                nodes?.let { JsonObject(answered + (NODES to it)) } ?: answered
            } catch (error: Exception) {
                Log.w(LOG_TAG, "second screen failed", error)
                image = null
                FAILED
            }
            for (part in listOf(facts.toString().encodeToByteArray(), image ?: ByteArray(0))) {
                output.writeInt(part.size)
                output.write(part)
            }
            output.flush()
            usedAt = SystemClock.elapsedRealtime()
        }
    }

    private val binder = object : ISecondScreenHost.Stub() {
        override fun call(request: String): String {
            val caller = clearCallingIdentity()
            val answer = try {
                host.execute(Json.parseToJsonElement(request).jsonObject)
            } catch (error: Exception) {
                Log.w(LOG_TAG, "second screen failed", error)
                SecondScreenReply(FAILED)
            } finally {
                restoreCallingIdentity(caller)
            }
            answer.image?.let { image = it }
            answer.facts[NODES]?.let { nodes = it }
            return JsonObject(answer.facts - NODES).toString()
        }

        override fun frame(afterFrame: Long): Bundle = host.frame(afterFrame)
    }

    /** The App [name], whose process lives at least as long as its provider is held here. */
    private class Frontend(private val name: String) {
        private val authority = SecondScreenWindowProvider.authority(name)
        private val manager = ActivityManager::class.java.getMethod("getService").invoke(null)
        private val managerType = Class.forName("android.app.IActivityManager")
        private val providerType = Class.forName("android.content.IContentProvider")
        private val token = Binder()
        private var held: Any? = null

        fun execute(request: String): JsonObject {
            val provider = synchronized(this) {
                // Nobody is told that the App died, so it is asked.
                held?.takeIf { (providerType.getMethod("asBinder").invoke(it) as IBinder).pingBinder() }
                    ?: acquire().also { held = it }
            }
            val extras = Bundle().apply {
                putBinder(SecondScreenWindowProvider.HOST, binder)
                putLong(SecondScreenWindowProvider.SESSION, session)
            }
            val answer = providerType.getMethod(
                "call", AttributionSource::class.java, String::class.java, String::class.java, String::class.java,
                Bundle::class.java,
            ).invoke(
                provider, AttributionSource.Builder(Process.myUid()).build(), authority,
                SecondScreenWindowProvider.METHOD, request, extras,
            ) as Bundle
            val facts = Json.parseToJsonElement(requireNotNull(answer.getString(SecondScreenWindowProvider.FACTS))).jsonObject
            if (facts["open"]?.jsonPrimitive?.booleanOrNull != true) release()
            return facts
        }

        private fun acquire(): Any {
            val holder = managerType.getMethod(
                "getContentProviderExternal", String::class.java, Int::class.javaPrimitiveType,
                IBinder::class.java, String::class.java,
            ).invoke(manager, authority, USER, token, LOG_TAG)
            return checkNotNull(holder?.let { it.javaClass.getField("provider").get(it) }) { "$name is not installed" }
        }

        @Synchronized
        fun release() {
            if (held == null) return
            held = null
            runCatching {
                managerType.getMethod(
                    "removeContentProviderExternalAsUser", String::class.java, IBinder::class.java,
                    Int::class.javaPrimitiveType,
                ).invoke(manager, authority, token, USER)
            }.onFailure { Log.w(LOG_TAG, "the frontend was not released", it) }
        }
    }

    private const val LOG_TAG = "DroidBridgeSecondScreen"
    private const val NODES = "nodes"
    private val FAILED = buildJsonObject { put("refused", "FAILED") }
    private const val USER = 0
    private const val MAX_REQUEST_BYTES = 1_048_576
    private const val WATCH_MS = 60_000L
    private const val IDLE_MS = 30 * 60 * 1_000L
}
