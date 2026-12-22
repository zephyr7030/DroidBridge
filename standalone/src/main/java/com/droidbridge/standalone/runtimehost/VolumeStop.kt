package com.droidbridge.standalone.runtimehost

import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import android.util.Log
import com.droidbridge.standalone.execution.android.DroidBridgeAccessibilityService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Three quick presses of volume-down stop the agent while it works on the main screen. The
 * accessibility service sees the keys; without it Shizuku reads them.
 */
internal class VolumeStop(
    private val accessibility: () -> DroidBridgeAccessibilityService?,
    /** A pipe that carries one byte for each stop, or none without a Shizuku session. */
    private val shizuku: () -> ParcelFileDescriptor?,
    private val stop: suspend () -> Unit,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var watching: Job? = null

    @Volatile
    private var until = 0L

    @Synchronized
    fun watch(lifetimeMillis: Long) {
        until = SystemClock.elapsedRealtime() + lifetimeMillis
        if (watching == null) watching = scope.launch { run() }
    }

    @Synchronized
    fun end() {
        until = 0
    }

    /** One press the accessibility service saw. */
    fun pressed(atMillis: Long) {
        if (NativeRuntime.nativeVolumeDownPressed(atMillis)) scope.launch { stop() }
    }

    private suspend fun run() {
        while (!finished()) {
            val service = accessibility()
            if (service != null) {
                service.watchVolumeDown(true)
                try {
                    while (wanted() && accessibility() === service) delay(LOOK_MILLIS)
                } finally {
                    service.watchVolumeDown(false)
                }
            } else {
                try {
                    shizuku()?.use { read(it) }
                } catch (error: ErrnoException) {
                    Log.w("DroidBridge", "volume keys were not read", error)
                }
                delay(LOOK_MILLIS)
            }
        }
    }

    /** Returns once the pipe has ended or is no longer the one to read. */
    private suspend fun read(pipe: ParcelFileDescriptor) {
        val ready = StructPollfd().apply {
            fd = pipe.fileDescriptor
            events = OsConstants.POLLIN.toShort()
        }
        val byte = ByteArray(1)
        while (wanted() && accessibility() == null) {
            if (Os.poll(arrayOf(ready), LOOK_MILLIS.toInt()) == 0) continue
            if (Os.read(pipe.fileDescriptor, byte, 0, 1) != 1) return
            stop()
        }
    }

    private fun wanted(): Boolean = SystemClock.elapsedRealtime() < until

    @Synchronized
    private fun finished(): Boolean = !wanted().also { if (!it) watching = null }

    private companion object {
        const val LOOK_MILLIS = 500L
    }
}
