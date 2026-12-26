package com.droidbridge.standalone.execution.shizuku

import android.content.Context
import android.os.Binder
import android.os.Bundle
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.Process
import android.util.Log
import androidx.annotation.Keep
import com.droidbridge.secondscreen.MainScreenInput
import com.droidbridge.secondscreen.SecondScreenHost
import com.droidbridge.secondscreen.SecondScreenReply
import java.io.DataOutputStream
import java.io.File
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.SynchronousQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put

class DroidBridgeShizukuUserService : IShizukuUserService.Stub {
    private val packageContext: Context?

    constructor() {
        packageContext = null
    }

    @Keep
    constructor(context: Context) {
        packageContext = context
    }

    private data class Client(
        val callerUid: Int,
        val clientId: String,
        val nativeLibraryDirectory: String,
        val guardPath: String,
        val deathRecipient: IBinder.DeathRecipient,
    )

    private data class Running(
        val clientId: String,
        val timeout: ScheduledFuture<*>,
    )

    private data class CallKey(val token: IBinder, val executionId: String)
    private data class FsCall(val descriptor: ParcelFileDescriptor?)

    private val ownership = ExecutionOwnershipRegistry<IBinder, Long>(ShizukuLaunchPolicy.MAX_GUARDS)
    private val clients = linkedMapOf<IBinder, Client>()
    private val running = ConcurrentHashMap<Long, Running>()
    private val fsCalls = ConcurrentHashMap<CallKey, FsCall>()
    private val mainScreenInputs = ConcurrentHashMap<CallKey, MainScreenInput>()
    private val waiters = ThreadPoolExecutor(
        0,
        ShizukuLaunchPolicy.MAX_GUARDS,
        30,
        TimeUnit.SECONDS,
        SynchronousQueue(),
    )
    /** Two: ending an idle second screen waits for the step under way there, and a deadline must not. */
    private val deadlines = Executors.newScheduledThreadPool(2)
    private val fsExecutor = ThreadPoolExecutor(
        4,
        4,
        30,
        TimeUnit.SECONDS,
        ArrayBlockingQueue(60),
    )

    private val secondScreenHost = lazy { SecondScreenHost(requireNotNull(packageContext)) }
    private val secondScreen by secondScreenHost
    private var secondScreenWatched = false

    /** Whether the App's Runtime asked to be started again when its process dies (an enabled agent connection). */
    private var keepAliveWanted = false
    private var unansweredWakes = 0

    override fun getUid(): Int = Process.myUid()

    /**
     * A Runtime whose client token dies is woken through the exported keep-alive receiver (shell may
     * not start its service). The App decides the exemptions that admit that start separately.
     */
    @Synchronized
    override fun setKeepAlive(token: IBinder?, enabled: Boolean) {
        requireClient(requireNotNull(token), Binder.getCallingUid())
        keepAliveWanted = enabled
        unansweredWakes = 0
    }

    /** Adds or removes the App on the device-idle allowlist, which admits a background FGS start. */
    @Synchronized
    override fun setIdleExemption(token: IBinder?, exempt: Boolean): Boolean {
        requireClient(requireNotNull(token), Binder.getCallingUid())
        val packageName = requireNotNull(packageContext).packageName
        return runShell("cmd", "deviceidle", "whitelist", (if (exempt) "+" else "-") + packageName)
    }

    /** Lifts or restores the user's background restriction (`RUN_ANY_IN_BACKGROUND`). */
    @Synchronized
    override fun setBackgroundAllowed(token: IBinder?, allowed: Boolean): Boolean {
        requireClient(requireNotNull(token), Binder.getCallingUid())
        val packageName = requireNotNull(packageContext).packageName
        return runShell(
            "cmd", "appops", "set", packageName, "RUN_ANY_IN_BACKGROUND", if (allowed) "allow" else "ignore",
        )
    }

    @Synchronized
    private fun scheduleKeepAliveWake(delaySeconds: Long) {
        if (!keepAliveWanted || deadlines.isShutdown) return
        deadlines.schedule(::wakeIfAbsent, delaySeconds, TimeUnit.SECONDS)
    }

    @Synchronized
    private fun wakeIfAbsent() {
        if (!keepAliveWanted || clients.isNotEmpty()) return
        val packageName = requireNotNull(packageContext).packageName
        runShell(
            "am", "broadcast", "--user", "0", "-f", FLAG_INCLUDE_STOPPED_PACKAGES,
            "-a", KEEPALIVE_WAKE_ACTION, "-n", "$packageName/$KEEPALIVE_WAKE_RECEIVER",
        )
        val spacing = KEEPALIVE_SPACING_SECONDS[unansweredWakes.coerceAtMost(KEEPALIVE_SPACING_SECONDS.lastIndex)]
        unansweredWakes++
        scheduleKeepAliveWake(spacing)
    }

    private fun runShell(vararg command: String): Boolean {
        val outcome = runCatching {
            val process = ProcessBuilder(*command).redirectErrorStream(true)
                .redirectOutput(File("/dev/null")).start()
            if (!process.waitFor(KEEPALIVE_COMMAND_TIMEOUT_SECONDS, TimeUnit.SECONDS)) {
                process.destroyForcibly()
                error("timed out")
            }
            check(process.exitValue() == 0) { "exit ${process.exitValue()}" }
        }
        outcome.exceptionOrNull()?.let { Log.w(LOG_TAG, "keep-alive ${command.take(2).joinToString(" ")} failed: ${it.message}") }
        return outcome.isSuccess
    }

    @Synchronized
    override fun attachClient(
        token: IBinder?,
        clientId: String?,
    ) {
        val requiredToken = requireNotNull(token)
        val requiredClientId = requireNotNull(clientId)
        val context = requireNotNull(packageContext)
        val applicationInfo = context.packageManager.getApplicationInfo(
            context.packageName,
            android.content.pm.PackageManager.ApplicationInfoFlags.of(0),
        )
        val requiredDirectory = applicationInfo.nativeLibraryDir
        val requiredGuardPath = File(requiredDirectory, ShizukuLaunchPolicy.GUARD_NAME).absolutePath
        val callerUid = Binder.getCallingUid()
        if (callerUid != applicationInfo.uid) throw SecurityException("Shizuku caller UID rejected")
        require(clients.isEmpty())
        require(UUID.fromString(requiredClientId).toString() == requiredClientId)
        require(
            ShizukuLaunchPolicy.isAdmitted(
                Process.myUid(),
                callerUid,
                applicationInfo.uid,
                requiredDirectory,
                requiredGuardPath,
                ownership.activeCount,
            ),
        )
        ShizukuNativeLauncher.ensureLoaded()
        val deathRecipient = IBinder.DeathRecipient {
            detach(requiredToken, callerUid)
            // The Runtime process died rather than detaching: wake it again if it asked for that.
            scheduleKeepAliveWake(1)
            retireIfIdle()
        }
        requiredToken.linkToDeath(deathRecipient, 0)
        clients[requiredToken] = Client(
            callerUid,
            requiredClientId,
            requiredDirectory,
            requiredGuardPath,
            deathRecipient,
        )
        ownership.attach(requiredToken)
        unansweredWakes = 0
    }

    override fun detachClient(token: IBinder?) {
        val requiredToken = requireNotNull(token)
        detach(requiredToken, Binder.getCallingUid())
        retireIfIdle()
    }

    override fun executeGuarded(
        token: IBinder?,
        executionId: String?,
        primitive: String?,
        payload: ByteArray?,
        proofFd: ParcelFileDescriptor?,
        stdinFd: ParcelFileDescriptor?,
        stdoutFd: ParcelFileDescriptor?,
        stderrFd: ParcelFileDescriptor?,
        callback: IShizukuExecutionCallback?,
    ) {
        val descriptors = listOf(proofFd, stdinFd, stdoutFd, stderrFd)
        try {
            val requiredToken = requireNotNull(token)
            val requiredExecutionId = requireNotNull(executionId)
            val requiredCallback = requireNotNull(callback)
            val callerUid = Binder.getCallingUid()
            val client = synchronized(this) { requireClient(requiredToken, callerUid) }
            require(UUID.fromString(requiredExecutionId).toString() == requiredExecutionId)
            val plan = ShizukuGuardedPlanCodec.decode(
                requireNotNull(primitive),
                requireNotNull(payload),
                client.guardPath,
            )
            if (!ShizukuLaunchPolicy.isAdmitted(
                    Process.myUid(),
                    callerUid,
                    client.callerUid,
                    client.nativeLibraryDirectory,
                    client.guardPath,
                    ownership.activeCount,
                    plan.targetUid,
                )
            ) {
                throw SecurityException("Shizuku guard target UID rejected")
            }
            val requiredDescriptors = descriptors.map(::requireNotNull)
            val handle = start(
                requiredToken,
                client,
                requiredExecutionId,
                plan,
                requiredDescriptors,
            )
            if (handle == 0L) {
                runCatching { requiredCallback.onComplete(requiredExecutionId, -1, "EXECUTION_FAILED") }
                return
            }
            var timeout: ScheduledFuture<*>? = null
            try {
                timeout = deadlines.schedule(
                    {
                        if (ownership.ownedHandle(requiredToken, requiredExecutionId) == handle) {
                            ShizukuNativeLauncher.nativeTimeout(client.clientId, requiredExecutionId, handle)
                        }
                    },
                    plan.deadlineMs,
                    TimeUnit.MILLISECONDS,
                )
                running[handle] = Running(client.clientId, timeout)
                waiters.execute {
                    val exitCode = ShizukuNativeLauncher.nativeWait(client.clientId, requiredExecutionId, handle)
                    running.remove(handle)?.timeout?.cancel(false)
                    ownership.remove(requiredToken, requiredExecutionId)
                    runCatching {
                        requiredCallback.onComplete(
                            requiredExecutionId,
                            exitCode,
                            if (exitCode >= 0) "" else "IO_ERROR",
                        )
                    }
                }
            } catch (error: RuntimeException) {
                timeout?.cancel(false)
                running.remove(handle)
                ownership.remove(requiredToken, requiredExecutionId)
                ShizukuNativeLauncher.nativeCancel(client.clientId, requiredExecutionId, handle)
                ShizukuNativeLauncher.nativeWait(client.clientId, requiredExecutionId, handle)
                runCatching { requiredCallback.onComplete(requiredExecutionId, -1, "RESOURCE_LIMIT") }
            }
        } catch (error: SecurityException) {
            val id = executionId.orEmpty()
            runCatching { callback?.onComplete(id, -1, "PERMISSION_DENIED") }
        } catch (error: RuntimeException) {
            val id = executionId.orEmpty()
            runCatching { callback?.onComplete(id, -1, "INVALID_ARGUMENT") }
        } finally {
            descriptors.forEach { descriptor -> runCatching { descriptor?.close() } }
        }
    }

    override fun cancel(token: IBinder?, executionId: String?): Boolean {
        val requiredToken = requireNotNull(token)
        val requiredExecutionId = requireNotNull(executionId)
        require(UUID.fromString(requiredExecutionId).toString() == requiredExecutionId)
        val client = synchronized(this) { requireClient(requiredToken, Binder.getCallingUid()) }
        mainScreenInputs[CallKey(requiredToken, requiredExecutionId)]?.let { input ->
            input.stop()
            return true
        }
        val handle = ownership.ownedHandle(requiredToken, requiredExecutionId) ?: return false
        return ShizukuNativeLauncher.nativeCancel(client.clientId, requiredExecutionId, handle)
    }

    override fun executeFs(
        token: IBinder?,
        executionId: String?,
        payload: ByteArray?,
        descriptor: ParcelFileDescriptor?,
        callback: IShizukuFsCallback?,
    ) {
        var fsKey: CallKey? = null
        try {
            val requiredToken = requireNotNull(token)
            val requiredExecutionId = requireNotNull(executionId)
            val requiredCallback = requireNotNull(callback)
            val callerUid = Binder.getCallingUid()
            synchronized(this) { requireClient(requiredToken, callerUid) }
            require(UUID.fromString(requiredExecutionId).toString() == requiredExecutionId)
            val operation = ShizukuFsCodec.decode(requireNotNull(payload))
            val key = CallKey(requiredToken, requiredExecutionId)
            require(fsCalls.putIfAbsent(key, FsCall(descriptor)) == null)
            fsKey = key
            fsExecutor.execute {
                var outputDescriptor: ParcelFileDescriptor? = null
                try {
                    synchronized(this) { requireClient(requiredToken, callerUid) }
                    val result = ShizukuFsExecutor.execute(operation, descriptor)
                    outputDescriptor = result.descriptor
                    fsCalls.remove(key)?.let { call -> runCatching { call.descriptor?.close() } }
                    requiredCallback.onComplete(
                        requiredExecutionId,
                        result.payload,
                        outputDescriptor,
                        "",
                    )
                } catch (error: Exception) {
                    fsCalls.remove(key)?.let { call -> runCatching { call.descriptor?.close() } }
                    runCatching {
                        requiredCallback.onComplete(
                            requiredExecutionId,
                            ByteArray(0),
                            null,
                            ShizukuFsExecutor.errorCode(error),
                        )
                    }
                } finally {
                    runCatching { outputDescriptor?.close() }
                    fsCalls.remove(key)?.let { call -> runCatching { call.descriptor?.close() } }
                }
            }
        } catch (error: RuntimeException) {
            fsKey?.let { key -> fsCalls.remove(key) }
            runCatching {
                callback?.onComplete(
                    executionId.orEmpty(),
                    ByteArray(0),
                    null,
                    when (error) {
                        is SecurityException -> "PERMISSION_DENIED"
                        is java.util.concurrent.RejectedExecutionException -> "RESOURCE_LIMIT"
                        else -> ShizukuFsExecutor.errorCode(error)
                    },
                )
            }
            runCatching { descriptor?.close() }
        }
    }

    override fun mainScreenInput(token: IBinder?, executionId: String?, request: String?): String {
        val key = CallKey(requireNotNull(token), requireNotNull(executionId))
        val input = MainScreenInput()
        // Registered while the client is known to be there, so its end also ends the input.
        synchronized(this) {
            requireClient(key.token, Binder.getCallingUid())
            require(mainScreenInputs.putIfAbsent(key, input) == null)
        }
        val caller = Binder.clearCallingIdentity()
        try {
            return input.execute(Json.parseToJsonElement(requireNotNull(request)).jsonObject).toString()
        } finally {
            Binder.restoreCallingIdentity(caller)
            mainScreenInputs.remove(key)
        }
    }

    /** Answers through [reply]: the facts, then the picture, each after its length. */
    override fun secondScreen(token: IBinder?, request: ByteArray?, reply: ParcelFileDescriptor?) {
        DataOutputStream(ParcelFileDescriptor.AutoCloseOutputStream(requireNotNull(reply))).use { output ->
            synchronized(this) { requireClient(requireNotNull(token), Binder.getCallingUid()) }
            val caller = Binder.clearCallingIdentity()
            val answer = try {
                secondScreen.execute(Json.parseToJsonElement(requireNotNull(request).decodeToString()).jsonObject)
            } catch (error: Exception) {
                Log.w(LOG_TAG, "second screen failed", error)
                SecondScreenReply(buildJsonObject { put("refused", "FAILED") })
            } finally {
                Binder.restoreCallingIdentity(caller)
            }
            watchSecondScreen()
            for (part in listOf(answer.facts.toString().encodeToByteArray(), answer.image ?: ByteArray(0))) {
                output.writeInt(part.size)
                output.write(part)
            }
        }
    }

    override fun secondScreenFrame(token: IBinder?, afterFrame: Long): Bundle {
        synchronized(this) { requireClient(requireNotNull(token), Binder.getCallingUid()) }
        return secondScreen.frame(afterFrame)
    }

    /** Writes one byte to [stops] for each three quick presses of volume-down, until its reader is gone. */
    override fun watchVolumeDown(token: IBinder?, stops: ParcelFileDescriptor?) {
        val pipe = requireNotNull(stops)
        try {
            synchronized(this) { requireClient(requireNotNull(token), Binder.getCallingUid()) }
        } catch (error: RuntimeException) {
            pipe.close()
            throw error
        }
        thread(name = "droidbridge-volume-down") {
            pipe.use {
                if (!ShizukuNativeLauncher.nativeWatchVolumeDown(it.fd)) Log.w(LOG_TAG, "volume keys cannot be read")
            }
        }
    }

    @Synchronized
    private fun watchSecondScreen() {
        if (secondScreenWatched || deadlines.isShutdown) return
        secondScreenWatched = true
        deadlines.schedule(
            {
                synchronized(this) { secondScreenWatched = false }
                if (runCatching { secondScreen.reclaimIdle() }.getOrDefault(true)) watchSecondScreen()
            },
            15,
            TimeUnit.SECONDS,
        )
    }

    private fun releaseSecondScreen() {
        if (secondScreenHost.isInitialized()) runCatching { secondScreen.release() }
    }

    override fun destroy() {
        releaseSecondScreen()
        val tokens = synchronized(this) { clients.keys.toList() }
        tokens.forEach { token ->
            val uid = synchronized(this) { clients[token]?.callerUid } ?: return@forEach
            detach(token, uid)
        }
        deadlines.shutdownNow()
        waiters.shutdown()
        fsExecutor.shutdown()
        System.exit(0)
    }

    @Synchronized
    private fun start(
        token: IBinder,
        client: Client,
        executionId: String,
        plan: ShizukuGuardedPlan,
        descriptors: List<ParcelFileDescriptor>,
    ): Long {
        require(ownership.ownedHandle(token, executionId) == null)
        require(ownership.activeCount < ShizukuLaunchPolicy.MAX_GUARDS)
        val handle = ShizukuNativeLauncher.nativeStart(
            client.clientId,
            executionId,
            client.nativeLibraryDirectory,
            client.guardPath,
            plan.program,
            plan.arguments.toTypedArray(),
            plan.cwd,
            plan.targetUid,
            descriptors[0].fd,
            descriptors[1].fd,
            descriptors[2].fd,
            descriptors[3].fd,
        )
        if (handle == 0L) return 0
        if (ownership.admit(token, executionId, handle)) return handle
        ShizukuNativeLauncher.nativeCancel(client.clientId, executionId, handle)
        ShizukuNativeLauncher.nativeWait(client.clientId, executionId, handle)
        return 0
    }

    @Synchronized
    private fun detach(token: IBinder, callerUid: Int) {
        val client = clients[token] ?: return
        if (client.callerUid != callerUid) throw SecurityException("Shizuku caller UID rejected")
        clients.remove(token)
        runCatching { token.unlinkToDeath(client.deathRecipient, 0) }
        ownership.detach(token)
        mainScreenInputs.forEach { (key, input) -> if (key.token == token) input.stop() }
        ShizukuNativeLauncher.nativeCloseClient(client.clientId)
        running.entries.removeIf { (_, execution) ->
            if (execution.clientId != client.clientId) return@removeIf false
            execution.timeout.cancel(false)
            true
        }
        fsCalls.entries.forEach { (key, call) ->
            if (key.token == token && fsCalls.remove(key, call)) {
                runCatching { call.descriptor?.close() }
            }
        }
    }

    /** A daemon user service has no useful owner after its last client leaves without keep-alive. */
    private fun retireIfIdle() {
        runCatching {
            deadlines.execute {
                // Without the App nobody can see or stop the second screen.
                if (synchronized(this) { clients.isEmpty() }) releaseSecondScreen()
                val retire = synchronized(this) { !keepAliveWanted && clients.isEmpty() }
                if (retire) destroy()
            }
        }
    }

    @Synchronized
    private fun requireClient(token: IBinder, callerUid: Int): Client {
        val client = clients[token] ?: throw SecurityException("Shizuku client token rejected")
        if (client.callerUid != callerUid) throw SecurityException("Shizuku caller UID rejected")
        return client
    }

    private companion object {
        const val LOG_TAG = "DroidBridgeShizuku"
        const val KEEPALIVE_WAKE_ACTION = "com.droidbridge.standalone.action.KEEPALIVE_WAKE"
        const val KEEPALIVE_WAKE_RECEIVER = "com.droidbridge.standalone.runtimehost.KeepAliveWakeReceiver"
        const val FLAG_INCLUDE_STOPPED_PACKAGES = "32"
        const val KEEPALIVE_COMMAND_TIMEOUT_SECONDS = 10L
        val KEEPALIVE_SPACING_SECONDS = longArrayOf(15, 60, 180, 300)
    }
}
