package com.droidbridge.root

import com.droidbridge.secondscreen.MainScreenInput
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.EOFException
import java.io.FileDescriptor
import java.io.FileInputStream
import java.io.FileOutputStream
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.system.exitProcess
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject

/**
 * The root edition's input for the main screen, a process of the daemon's own with the framing of
 * [SecondScreenServer]. The end of its requests cancels the input in progress: the daemon closes
 * them to stop it, and they also end when the daemon dies.
 */
internal object MainScreenInputServer {
    @JvmStatic
    fun main(arguments: Array<String>) {
        require(arguments.isEmpty())
        val requests = DataInputStream(FileInputStream(FileDescriptor.`in`))
        val answers = DataOutputStream(FileOutputStream(FileDescriptor.out).buffered())
        val worker = Executors.newSingleThreadExecutor()
        var latest: MainScreenInput? = null
        while (true) {
            val size = try {
                requests.readInt()
            } catch (_: EOFException) {
                break
            }
            require(size in 1..MAX_REQUEST_BYTES) { "invalid input request length" }
            val request = Json.parseToJsonElement(ByteArray(size).also(requests::readFully).decodeToString()).jsonObject
            val input = MainScreenInput().also { latest = it }
            worker.execute {
                val facts = input.execute(request).toString().encodeToByteArray()
                answers.writeInt(facts.size)
                answers.write(facts)
                answers.writeInt(0)
                answers.flush()
            }
        }
        latest?.stop()
        worker.shutdown()
        worker.awaitTermination(LEAVE_MS, TimeUnit.MILLISECONDS)
        exitProcess(0)
    }

    private const val MAX_REQUEST_BYTES = 65_536
    private const val LEAVE_MS = 4_000L
}
