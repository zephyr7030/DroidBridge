package com.droidbridge.standalone.execution.android

import android.os.ParcelFileDescriptor
import com.droidbridge.secondscreen.MainScreenNotice
import com.droidbridge.secondscreen.MainScreenWindows
import com.droidbridge.standalone.runtimehost.VolumeStop
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.runBlocking

internal object NativeAndroidExecutionDispatcher {
    private val registry = AtomicReference<AndroidExecutionRegistry?>(null)
    private var taskActivitySink: ((Long) -> Unit)? = null
    private var taskActivityHost: Pair<String, Long>? = null
    private var taskActivityRevision = -1L
    private var activeTaskCount = 0L

    @Volatile
    private var mainScreenNotice: MainScreenNotice? = null

    @Volatile
    private var mainScreenWindows: MainScreenWindows? = null

    @Volatile
    private var volumeStop: VolumeStop? = null

    fun install(value: AndroidExecutionRegistry) {
        check(registry.compareAndSet(null, value) || registry.get() === value)
    }

    fun uninstall(value: AndroidExecutionRegistry) {
        registry.compareAndSet(value, null)
    }

    @Synchronized
    fun installTaskActivitySink(value: ((Long) -> Unit)?) {
        taskActivitySink = value
        if (value != null && taskActivityRevision >= 0) value(activeTaskCount)
    }

    @JvmStatic
    @Synchronized
    fun taskActivityChanged(runtimeEpoch: String, hostGeneration: Long, activeTasks: Long, canonicalRevision: Long) {
        if (runtimeEpoch.isEmpty() || activeTasks < 0 || canonicalRevision < 0) return
        // A reset keeps the epoch and starts its revisions again under the next generation.
        val host = runtimeEpoch to hostGeneration
        val hostChanged = host != taskActivityHost
        if (hostChanged) {
            taskActivityHost = host
            taskActivityRevision = -1L
        }
        if (canonicalRevision <= taskActivityRevision) return
        taskActivityRevision = canonicalRevision
        if (!hostChanged && activeTasks == activeTaskCount) return
        activeTaskCount = activeTasks
        taskActivitySink?.invoke(activeTasks)
    }

    fun installMainScreen(notice: MainScreenNotice, windows: MainScreenWindows, volume: VolumeStop) {
        mainScreenNotice = notice
        mainScreenWindows = windows
        volumeStop = volume
    }

    @JvmStatic
    fun agentOnMainScreen(
        agent: String?,
        renewal: Boolean,
        lifetimeMillis: Long,
        button: Boolean,
        volumeKeys: Boolean,
    ) {
        volumeStop?.run { if (volumeKeys) watch(lifetimeMillis) else end() }
        mainScreenNotice?.run { if (button) showSoon(agent, renewal, lifetimeMillis) else removeSoon() }
    }

    @JvmStatic
    fun stepAside(aside: Boolean) {
        mainScreenWindows?.let { runBlocking { it.stepAside(aside) } }
    }

    @JvmStatic
    fun execute(
        key: String,
        generation: Long,
        primitive: String,
        payload: ByteArray,
        executionId: String,
        runtimeEpoch: String,
        hostGeneration: Long,
        runtimeInstanceId: String,
    ): AndroidExecutionResult? = executeInternal(
        key,
        generation,
        primitive,
        payload,
        executionId,
        runtimeEpoch,
        hostGeneration,
        runtimeInstanceId,
        emptyList(),
    )

    @JvmStatic
    fun executeWithDescriptor(
        key: String,
        generation: Long,
        primitive: String,
        payload: ByteArray,
        executionId: String,
        runtimeEpoch: String,
        hostGeneration: Long,
        runtimeInstanceId: String,
        descriptorRole: String,
        descriptorFd: Int,
    ): AndroidExecutionResult? {
        val descriptor = ParcelFileDescriptor.fromFd(descriptorFd)
        return try {
            executeInternal(
                key,
                generation,
                primitive,
                payload,
                executionId,
                runtimeEpoch,
                hostGeneration,
                runtimeInstanceId,
                listOf(RoleDescriptor(descriptorRole, descriptor)),
            )
        } finally {
            runCatching { descriptor.close() }
        }
    }

    /**
     * Runs one companion-issued primitive. A canonical companion call carries no
     * capability key, so the primitive and its generation select the executor.
     */
    fun executePrimitive(
        primitive: AndroidPrimitive,
        generation: Long,
        payload: ByteArray,
        executionId: String,
        runtimeEpoch: String,
        hostGeneration: Long,
        runtimeInstanceId: String,
        descriptors: List<RoleDescriptor> = emptyList(),
    ): AndroidExecutionResult {
        val executor = registry.get()?.executor(primitive, generation)
            ?: return AndroidExecutionResult(byteArrayOf(), errorCode = "CAPABILITY_UNAVAILABLE")
        return dispatch(
            executor,
            AndroidExecutionRequest(
                primitive = primitive,
                payload = payload,
                executionId = executionId,
                runtimeEpoch = runtimeEpoch,
                hostGeneration = hostGeneration,
                runtimeInstanceId = runtimeInstanceId,
                descriptors = descriptors,
            ),
        )
    }

    private fun executeInternal(
        key: String,
        generation: Long,
        primitive: String,
        payload: ByteArray,
        executionId: String,
        runtimeEpoch: String,
        hostGeneration: Long,
        runtimeInstanceId: String,
        descriptors: List<RoleDescriptor>,
    ): AndroidExecutionResult? {
        val executor = registry.get()?.executor(key, generation) ?: return null
        return dispatch(
            executor,
            AndroidExecutionRequest(
                primitive = AndroidPrimitive.valueOf(primitive),
                payload = payload,
                executionId = executionId,
                runtimeEpoch = runtimeEpoch,
                hostGeneration = hostGeneration,
                runtimeInstanceId = runtimeInstanceId,
                descriptors = descriptors,
            ),
        )
    }

    private fun dispatch(
        executor: AndroidExecutionBridge,
        request: AndroidExecutionRequest,
    ): AndroidExecutionResult = try {
        runBlocking { executor.execute(request) }
    } catch (error: AndroidExecutionException) {
        AndroidExecutionResult(
            byteArrayOf(),
            errorCode = error.code,
            errorReason = error.reason,
            errorOsError = error.osError,
        )
    } catch (_: TimeoutCancellationException) {
        AndroidExecutionResult(byteArrayOf(), errorCode = "TIMEOUT")
    } catch (_: CancellationException) {
        AndroidExecutionResult(byteArrayOf(), errorCode = "CANCELLED")
    }
}
