package com.droidbridge.standalone.execution.shizuku

import android.content.Context
import android.os.ParcelFileDescriptor
import android.provider.Settings
import com.droidbridge.secondscreen.SecondScreenPresenter
import com.droidbridge.secondscreen.SecondScreenReply
import com.droidbridge.standalone.execution.android.AndroidExecutionRequest
import com.droidbridge.standalone.execution.android.AndroidExecutionResult
import com.droidbridge.standalone.execution.android.EncodedVisualImage
import java.io.DataInputStream
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** Forwards second screen steps to the host in the Shizuku user service. */
internal class ShizukuSecondScreenExecutor(private val context: Context, scope: CoroutineScope) {
    private val presenter =
        SecondScreenPresenter(context, scope, windowAllowed = { Settings.canDrawOverlays(context) })

    suspend fun execute(candidate: ShizukuSessionLease, request: AndroidExecutionRequest): AndroidExecutionResult {
        if (request.descriptors.isNotEmpty()) throw ShizukuExecutionException("INVALID_ARGUMENT")
        val operation = runCatching { Json.parseToJsonElement(request.payload.decodeToString()).jsonObject }
            .getOrNull() ?: throw ShizukuExecutionException("INVALID_ARGUMENT")
        val reply = presenter.execute(Link(candidate), operation)
        return AndroidExecutionResult(
            reply.facts.toString().encodeToByteArray(),
            reply.image?.let { transfer(reply.facts, it) }.orEmpty(),
        )
    }

    fun onSessionLost(session: Long) = presenter.onSessionLost(session)

    private class Link(private val lease: ShizukuSessionLease) : SecondScreenPresenter.Link {
        override val session get() = lease.generation

        override fun frame(afterFrame: Long) = lease.remote.secondScreenFrame(lease.token, afterFrame)

        override suspend fun call(request: JsonObject): SecondScreenReply = withContext(Dispatchers.IO) {
            val (source, sink) = ParcelFileDescriptor.createPipe()
            try {
                coroutineScope {
                    val reply = async {
                        DataInputStream(ParcelFileDescriptor.AutoCloseInputStream(source)).use { input ->
                            SecondScreenReply(
                                Json.parseToJsonElement(input.part().decodeToString()).jsonObject,
                                input.part().takeIf { it.isNotEmpty() },
                            )
                        }
                    }
                    sink.use { lease.remote.secondScreen(lease.token, request.toString().encodeToByteArray(), it) }
                    reply.await()
                }
            } catch (_: android.os.RemoteException) {
                throw ShizukuExecutionException("STALE_AUTHORITY")
            } catch (_: SecurityException) {
                throw ShizukuExecutionException("STALE_AUTHORITY")
            } catch (_: IOException) {
                throw ShizukuExecutionException("IO_ERROR")
            }
        }

        private fun DataInputStream.part(): ByteArray {
            val size = readInt()
            if (size !in 0..MAX_PART_BYTES) throw IOException("second screen reply exceeds its bound")
            return ByteArray(size).also(::readFully)
        }
    }

    private fun transfer(facts: JsonObject, image: ByteArray) =
        facts.getValue("display").jsonObject.let { display ->
            val file = File.createTempFile("droidbridge-visual-", ".jpg", context.cacheDir)
            try {
                file.writeBytes(image)
                EncodedVisualImage(
                    file,
                    "jpeg",
                    "image/jpeg",
                    requireNotNull(display["width"]?.jsonPrimitive?.intOrNull),
                    requireNotNull(display["height"]?.jsonPrimitive?.intOrNull),
                ).transfer().descriptors
            } catch (error: Exception) {
                file.delete()
                throw error
            }
        }

    private companion object {
        const val MAX_PART_BYTES = 8_388_608
    }
}
