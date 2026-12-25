package com.droidbridge.standalone.execution.shizuku

import android.app.ActivityManager
import android.app.KeyguardManager
import android.content.ComponentName
import android.content.pm.PackageManager
import android.os.Binder
import android.os.ParcelFileDescriptor
import android.os.PowerManager
import android.os.RemoteException
import android.os.SystemClock
import android.util.Log
import com.droidbridge.secondscreen.MainScreenWindows
import com.droidbridge.standalone.BuildConfig
import com.droidbridge.standalone.execution.android.AndroidExecutionBridge
import com.droidbridge.standalone.execution.android.AndroidExecutionRegistry
import com.droidbridge.standalone.execution.android.AndroidExecutionRequest
import com.droidbridge.standalone.execution.android.AndroidExecutionResult
import com.droidbridge.standalone.execution.android.AndroidPrimitive
import com.droidbridge.standalone.execution.android.RegisteredCapabilityState
import com.droidbridge.standalone.platform.ShizukuManagers
import com.droidbridge.standalone.runtimehost.KeepAliveSettings
import java.io.File
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import rikka.shizuku.Shizuku
import rikka.shizuku.ShizukuProvider

internal class ShizukuController(
    private val application: android.app.Application,
    private val registry: AndroidExecutionRegistry,
    private val validatesFence: (String, Long, String) -> Boolean,
    private val scope: CoroutineScope,
    private val keepAliveSettings: KeepAliveSettings,
    mainScreenWindows: MainScreenWindows,
) {
    private inner class Session(
        override val generation: Long,
        override val remote: IShizukuUserService,
        override val token: Binder,
        val uid: Int,
        override val lost: CompletableDeferred<Unit> = CompletableDeferred(),
        var guardState: RegisteredCapabilityState = RegisteredCapabilityState.Unknown,
        var guardReason: String? = "CONNECTING",
        var rootGuardState: RegisteredCapabilityState = if (uid == ROOT_UID) {
            RegisteredCapabilityState.Unknown
        } else {
            RegisteredCapabilityState.Unavailable
        },
        var rootGuardReason: String? = if (uid == ROOT_UID) "CONNECTING" else "NOT_PROVIDED_BY_HOST",
        var probeInFlight: Boolean = false,
    ) : ShizukuSessionLease {
        override fun requireCurrent(
            request: AndroidExecutionRequest?,
            allowCleanupControl: Boolean,
        ) = requireCurrentSession(this, request, allowCleanupControl)
    }

    private var connectionGeneration = 0L
    private var probeGeneration = 0L
    private var session: Session? = null
    private var incompatibleUid: Int? = null
    private var activeConnection: android.content.ServiceConnection? = null
    private var activeArgs: Shizuku.UserServiceArgs? = null
    private var cleanupPending = false
    private var cleanupQuarantined = false
    private var started = false
    private val capabilityPublisher = ShizukuCapabilityPublisher(registry) {
        SOURCE_GENERATION.incrementAndGet()
    }
    private val guardPath = File(
        application.applicationInfo.nativeLibraryDir,
        ShizukuLaunchPolicy.GUARD_NAME,
    ).absolutePath
    private val guardExecutor = ShizukuGuardExecutor(
        guardPath,
        application.packageName,
        ::publishCleanupUnverified,
        ::onProofsDrained,
    )
    private val processExecutor = ShizukuProcessExecutor(
        guardPath,
        application.packageName,
        guardExecutor,
    )
    private val packageExecutor = ShizukuPackageExecutor(application.packageName, guardExecutor) {
        // Also true while the screen is off, before the lock itself takes hold.
        !application.getSystemService(PowerManager::class.java).isInteractive ||
            application.getSystemService(KeyguardManager::class.java).isKeyguardLocked
    }
    private val fsExecutor = ShizukuFsClientExecutor()
    private val secondScreenExecutor = ShizukuSecondScreenExecutor(application, scope, mainScreenWindows)

    private val binderReceived = Shizuku.OnBinderReceivedListener {
        clearIncompatibleIdentity()
        refresh()
    }
    private val binderDead = Shizuku.OnBinderDeadListener { invalidateAndRefresh() }
    private val permissionResult = Shizuku.OnRequestPermissionResultListener { requestCode, _ ->
        if (requestCode == PERMISSION_REQUEST_CODE) refresh()
    }

    @Volatile
    private var keepAliveWanted = false
    private val keepAliveLock = Any()

    /** The token of the session whose user service accepted the wish to keep the Runtime alive. */
    @Volatile
    private var keptBy: Binder? = null

    /** Whether the connected user service will wake the Runtime; the setting alone does not say so. */
    val keepAliveInEffect: Boolean
        get() = synchronized(this) { session }?.token?.let { it === keptBy } == true

    /** Asks the shell-side user service to wake the Runtime if it dies while a connection is enabled. */
    fun setKeepAliveWanted(wanted: Boolean) {
        keepAliveWanted = wanted
        val current = synchronized(this) { session } ?: return
        // Granting or withdrawing an exemption runs shell commands; keep them off the caller's lock.
        scope.launch { pushKeepAlive(current.remote, current.token) }
    }

    /** Pushes run one at a time and each reads the latest wish, so the last one leaves it in force. */
    private fun pushKeepAlive(remote: IShizukuUserService, token: Binder) = synchronized(keepAliveLock) {
        val wanted = keepAliveWanted
        // A user service from an older build of the same version code has no such transactions.
        runCatching { reconcileExemptions(remote, token, wanted) }
        val accepted = runCatching { remote.setKeepAlive(token, wanted) }
        if (accepted.isSuccess) keptBy = token.takeIf { wanted }
    }

    /**
     * A wake from the background may start the Runtime's foreground service only while the App is
     * exempt from battery optimization and not background restricted. Keep-alive grants what is
     * missing and records it; when keep-alive ends it withdraws only what it granted.
     */
    private fun reconcileExemptions(remote: IShizukuUserService, token: Binder, wanted: Boolean) {
        val packageName = application.packageName
        val power = application.getSystemService(PowerManager::class.java)
        val activity = application.getSystemService(ActivityManager::class.java)
        keepAliveSettings.update { granted ->
            var next = granted
            if (wanted) {
                if (!power.isIgnoringBatteryOptimizations(packageName) && remote.setIdleExemption(token, true)) {
                    next = next.copy(idleExemptionGranted = true)
                }
                if (activity.isBackgroundRestricted && remote.setBackgroundAllowed(token, true)) {
                    next = next.copy(backgroundGranted = true)
                }
            } else {
                if (next.idleExemptionGranted && remote.setIdleExemption(token, false)) {
                    next = next.copy(idleExemptionGranted = false)
                }
                if (next.backgroundGranted && remote.setBackgroundAllowed(token, false)) {
                    next = next.copy(backgroundGranted = false)
                }
            }
            next
        }
    }

    /** A pipe the user service writes to for as long as it is read; see [IShizukuUserService]. */
    fun watchVolumeDown(): ParcelFileDescriptor? {
        val current = synchronized(this) { session } ?: return null
        val (stops, sink) = ParcelFileDescriptor.createPipe()
        val watched = runCatching { sink.use { current.remote.watchVolumeDown(current.token, it) } }
        watched.exceptionOrNull()?.let { Log.w("DroidBridge", "volume keys are not watched", it) }
        return if (watched.isSuccess) stops else stops.close().let { null }
    }

    @Synchronized
    fun start() {
        if (started) return
        started = true
        Shizuku.addBinderReceivedListenerSticky(binderReceived)
        Shizuku.addBinderDeadListener(binderDead)
        Shizuku.addRequestPermissionResultListener(permissionResult)
        ensureBinderRelay(application)
        refresh()
    }

    fun recheck() {
        clearIncompatibleIdentity()
        refresh(forceProbe = true)
    }

    /**
     * Reprobes the shell guard after the guard scope its proofs belong to was replaced. A
     * quarantined session stays quarantined because a probe is never started for it.
     */
    fun onGuardScopeReplaced() {
        refresh(forceProbe = true)
    }

    fun requestAuthorization(): Boolean {
        if (!managerInstalled() || !binderAlive()) {
            refresh()
            return false
        }
        if (authorized()) {
            refresh()
            return true
        }
        return runCatching {
            // Refused with "don't ask again": Shizuku shows no request, only its own App can allow it.
            if (Shizuku.shouldShowRequestPermissionRationale()) return false
            Shizuku.requestPermission(PERMISSION_REQUEST_CODE)
            true
        }.getOrDefault(false)
    }

    @Synchronized
    fun stop() {
        if (!started) return
        started = false
        disconnect(retire = !keepAliveWanted)
        Shizuku.removeBinderReceivedListener(binderReceived)
        Shizuku.removeBinderDeadListener(binderDead)
        Shizuku.removeRequestPermissionResultListener(permissionResult)
    }

    @Synchronized
    private fun refresh(forceProbe: Boolean = false) {
        if (!started) return
        val observation = observe(connecting = false)
        val current = session
        if (!observation.managerInstalled || !observation.binderAlive || !observation.authorized) {
            disconnect()
            publish(observation, null, RegisteredCapabilityState.Unavailable, observationReason(observation))
            return
        }
        if (cleanupPending) {
            publish(
                observe(connecting = true),
                null,
                RegisteredCapabilityState.Unknown,
                "CONNECTING",
            )
            return
        }
        if (current != null) {
            if (cleanupQuarantined) {
                publish(
                    observation.copy(userServiceUid = current.uid),
                    null,
                    RegisteredCapabilityState.Unavailable,
                    "CLEANUP_UNVERIFIED",
                )
                return
            }
            if (forceProbe && !current.probeInFlight) {
                current.guardState = RegisteredCapabilityState.Unknown
                current.guardReason = "CONNECTING"
                capabilityPublisher.publishGuard(current.guardState, current.guardReason)
                if (current.uid == ROOT_UID) {
                    current.rootGuardState = RegisteredCapabilityState.Unknown
                    current.rootGuardReason = "CONNECTING"
                    capabilityPublisher.publishRootGuard(current.rootGuardState, current.rootGuardReason)
                }
            }
            startProbe(current, forceProbe)
            return
        }
        incompatibleUid?.let { uid ->
            publish(
                observation.copy(userServiceUid = uid),
                null,
                RegisteredCapabilityState.Unavailable,
                "INCOMPATIBLE_IDENTITY",
            )
            return
        }
        if (activeConnection != null) {
            publish(
                observe(connecting = true),
                null,
                RegisteredCapabilityState.Unknown,
                "CONNECTING",
            )
            return
        }
        bind()
    }

    @Synchronized
    private fun bind() {
        disconnect()
        val generation = ++connectionGeneration
        val args = Shizuku.UserServiceArgs(
            ComponentName(application, DroidBridgeShizukuUserService::class.java),
        )
            .daemon(true)
            .processNameSuffix("droidbridge_shizuku")
            .tag(USER_SERVICE_TAG)
            .version(USER_SERVICE_VERSION)
        val connection = object : android.content.ServiceConnection {
            override fun onServiceConnected(name: ComponentName, binder: android.os.IBinder) {
                val connected = this
                scope.launch { acceptConnection(generation, connected, args, binder) }
            }

            override fun onServiceDisconnected(name: ComponentName) = loseConnection(generation)
            override fun onBindingDied(name: ComponentName) = loseConnection(generation)
            override fun onNullBinding(name: ComponentName) = loseConnection(generation)
        }
        activeConnection = connection
        activeArgs = args
        publish(
            observe(connecting = true),
            null,
            RegisteredCapabilityState.Unknown,
            "CONNECTING",
        )
        runCatching { Shizuku.bindUserService(args, connection) }
            .onFailure {
                if (generation == connectionGeneration) {
                    activeConnection = null
                    activeArgs = null
                    publish(
                        observe(connecting = false).copy(userServiceFailed = true),
                        null,
                        RegisteredCapabilityState.Unavailable,
                        "BINDER_UNAVAILABLE",
                    )
                }
            }
    }

    private suspend fun acceptConnection(
        generation: Long,
        connection: android.content.ServiceConnection,
        args: Shizuku.UserServiceArgs,
        binder: android.os.IBinder,
    ) {
        if (!isCurrentConnection(generation, connection)) return
        val remote = IShizukuUserService.Stub.asInterface(binder)
        val uid = runCatching { remote.uid }.getOrElse {
            loseConnection(generation)
            return
        }
        if (uid != SHELL_UID && uid != ROOT_UID) {
            val remove = synchronized(this) {
                if (!isCurrentConnection(generation, connection)) {
                    false
                } else {
                    connectionGeneration++
                    activeConnection = null
                    activeArgs = null
                    incompatibleUid = uid
                    publish(
                        observe(connecting = false).copy(userServiceUid = uid),
                        null,
                        RegisteredCapabilityState.Unavailable,
                        "INCOMPATIBLE_IDENTITY",
                    )
                    true
                }
            }
            if (remove) runCatching { Shizuku.unbindUserService(args, connection, true) }
            return
        }
        val token = Binder()
        val clientId = UUID.randomUUID().toString()
        val attached = runCatching { remote.attachClient(token, clientId) }.isSuccess
        if (!attached) {
            val remove = synchronized(this) {
                if (!isCurrentConnection(generation, connection)) {
                    false
                } else {
                    connectionGeneration++
                    activeConnection = null
                    activeArgs = null
                    publish(
                        observe(connecting = false).copy(userServiceFailed = true),
                        null,
                        RegisteredCapabilityState.Unavailable,
                        "BINDER_UNAVAILABLE",
                    )
                    true
                }
            }
            if (remove) runCatching { Shizuku.unbindUserService(args, connection, true) }
            return
        }
        val accepted = synchronized(this) {
            if (!isCurrentConnection(generation, connection)) {
                false
            } else {
                val next = Session(generation, remote, token, uid)
                session = next
                publish(
                    observe(connecting = false).copy(userServiceUid = uid),
                    bridge(next).takeUnless { cleanupQuarantined },
                    if (cleanupQuarantined) {
                        RegisteredCapabilityState.Unavailable
                    } else {
                        RegisteredCapabilityState.Unknown
                    },
                    if (cleanupQuarantined) "CLEANUP_UNVERIFIED" else "CONNECTING",
                    rootGuardState = when {
                        cleanupQuarantined -> RegisteredCapabilityState.Unavailable
                        uid == ROOT_UID -> RegisteredCapabilityState.Unknown
                        else -> RegisteredCapabilityState.Unavailable
                    },
                    rootGuardReason = when {
                        cleanupQuarantined -> "CLEANUP_UNVERIFIED"
                        uid == ROOT_UID -> "CONNECTING"
                        else -> "NOT_PROVIDED_BY_HOST"
                    },
                )
                true
            }
        }
        if (!accepted) {
            runCatching { remote.detachClient(token) }
            return
        }
        pushKeepAlive(remote, token)
        session?.takeIf { it.generation == generation && !cleanupQuarantined }?.let {
            startProbe(it, force = false)
        }
    }

    @Synchronized
    private fun startProbe(candidate: Session, force: Boolean) {
        if (session !== candidate || !started || cleanupQuarantined || candidate.probeInFlight) return
        if (!force && candidate.guardState != RegisteredCapabilityState.Unknown) return
        candidate.probeInFlight = true
        val probe = ++probeGeneration
        scope.launch { probe(candidate, probe) }
    }

    private suspend fun probe(candidate: Session, probe: Long) {
        val shellResult = runCatching { guardExecutor.probe(candidate, "guard_probe") }
            .getOrDefault(ShizukuProbeSettlement.Unavailable)
        val (shellState, shellReason) = when (shellResult) {
            ShizukuProbeSettlement.Available -> RegisteredCapabilityState.Available to null
            ShizukuProbeSettlement.Unavailable -> RegisteredCapabilityState.Unavailable to "GUARD_PROBE_FAILED"
            ShizukuProbeSettlement.CleanupUnverified -> RegisteredCapabilityState.Unavailable to "CLEANUP_UNVERIFIED"
        }
        val (rootState, rootReason) = if (candidate.uid != ROOT_UID) {
            RegisteredCapabilityState.Unavailable to "NOT_PROVIDED_BY_HOST"
        } else if (shellResult == ShizukuProbeSettlement.CleanupUnverified) {
            RegisteredCapabilityState.Unavailable to "CLEANUP_UNVERIFIED"
        } else {
            when (
                runCatching { guardExecutor.probe(candidate, "root_guard_probe") }
                    .getOrDefault(ShizukuProbeSettlement.Unavailable)
            ) {
                ShizukuProbeSettlement.Available -> RegisteredCapabilityState.Available to null
                ShizukuProbeSettlement.Unavailable -> RegisteredCapabilityState.Unavailable to "GUARD_PROBE_FAILED"
                ShizukuProbeSettlement.CleanupUnverified -> RegisteredCapabilityState.Unavailable to "CLEANUP_UNVERIFIED"
            }
        }
        publishProbe(candidate, probe, shellState, shellReason, rootState, rootReason)
    }

    private fun bridge(candidate: Session) = AndroidExecutionBridge { request ->
        execute(candidate, request)
    }

    /**
     * The bridge the App surface routes its shell process primitives through. It resolves
     * the live session on every call, so a session that has already been replaced is
     * rejected by that session's own authority check rather than served by a stale lease.
     */
    fun primitiveBridge(): AndroidExecutionBridge = AndroidExecutionBridge { request ->
        val candidate = synchronized(this) { session }
            ?: throw ShizukuExecutionException("STALE_AUTHORITY")
        execute(candidate, request)
    }

    private suspend fun execute(
        candidate: Session,
        request: AndroidExecutionRequest,
    ): AndroidExecutionResult {
        try {
            candidate.requireCurrent(
                request,
                allowCleanupControl = ShizukuPrimitivePolicy.isCleanupControl(request.primitive),
            )
            return when (request.primitive) {
                AndroidPrimitive.ShizukuBind -> {
                    require(request.descriptors.isEmpty())
                    AndroidExecutionResult(
                        JSONObject().put("uid", candidate.uid).toString().toByteArray(),
                    )
                }
                AndroidPrimitive.ShizukuProcessStart -> processExecutor.start(candidate, request)
                AndroidPrimitive.ShizukuProcessCancel -> processExecutor.cancel(candidate, request)
                AndroidPrimitive.ShizukuPackagePrimitive -> packageExecutor.execute(candidate, request)
                AndroidPrimitive.ShizukuFsPrimitive -> fsExecutor.execute(candidate, request)
                AndroidPrimitive.ShizukuMainScreenInput -> mainScreenInput(candidate, request)
                AndroidPrimitive.ShizukuSecondScreen -> secondScreenExecutor.execute(candidate, request)
                else -> throw ShizukuExecutionException("UNSUPPORTED")
            }
        } finally {
            request.descriptors.forEach { descriptor ->
                runCatching { descriptor.descriptor.close() }
            }
        }
    }

    private suspend fun mainScreenInput(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
    ): AndroidExecutionResult = withContext(Dispatchers.IO) {
        require(request.descriptors.isEmpty())
        try {
            AndroidExecutionResult(
                candidate.remote
                    .mainScreenInput(candidate.token, request.executionId, request.payload.decodeToString())
                    .encodeToByteArray(),
            )
        } catch (_: RemoteException) {
            throw ShizukuExecutionException("STALE_AUTHORITY")
        } catch (_: SecurityException) {
            throw ShizukuExecutionException("STALE_AUTHORITY")
        }
    }

    @Synchronized
    private fun publishProbe(
        candidate: Session,
        probe: Long,
        guardState: RegisteredCapabilityState,
        reason: String?,
        rootGuardState: RegisteredCapabilityState,
        rootReason: String?,
    ) {
        if (session !== candidate || probeGeneration != probe || !started) return
        candidate.probeInFlight = false
        candidate.guardState = guardState
        candidate.guardReason = reason
        candidate.rootGuardState = rootGuardState
        candidate.rootGuardReason = rootReason
        if (reason == "CLEANUP_UNVERIFIED" || rootReason == "CLEANUP_UNVERIFIED") {
            cleanupQuarantined = true
        }
        if (cleanupQuarantined) {
            publish(
                observe(connecting = false).copy(userServiceUid = candidate.uid),
                null,
                RegisteredCapabilityState.Unavailable,
                "CLEANUP_UNVERIFIED",
                rootGuardState = RegisteredCapabilityState.Unavailable,
                rootGuardReason = "CLEANUP_UNVERIFIED",
            )
        } else {
            capabilityPublisher.publishGuard(guardState, reason)
            capabilityPublisher.publishRootGuard(
                rootGuardState,
                rootReason,
                bridge(candidate).takeIf { candidate.uid == ROOT_UID && rootGuardState == RegisteredCapabilityState.Available },
            )
        }
    }

    @Synchronized
    private fun publishCleanupUnverified(candidate: ShizukuSessionLease) {
        cleanupQuarantined = true
        val current = candidate as? Session ?: return
        if (!started || session !== current) return
        current.guardState = RegisteredCapabilityState.Unavailable
        current.guardReason = "CLEANUP_UNVERIFIED"
        current.rootGuardState = RegisteredCapabilityState.Unavailable
        current.rootGuardReason = "CLEANUP_UNVERIFIED"
        current.probeInFlight = false
        publish(
            observe(connecting = false).copy(userServiceUid = current.uid),
            bridge(current),
            RegisteredCapabilityState.Unavailable,
            "CLEANUP_UNVERIFIED",
            rootGuardState = RegisteredCapabilityState.Unavailable,
            rootGuardReason = "CLEANUP_UNVERIFIED",
        )
    }

    private fun onProofsDrained() {
        val refreshAfterCleanup = synchronized(this) {
            if (cleanupPending && !guardExecutor.hasActiveProofs()) {
                cleanupPending = false
                started
            } else {
                false
            }
        }
        if (refreshAfterCleanup) scope.launch { refresh() }
    }

    @Synchronized
    private fun requireCurrentSession(
        candidate: Session,
        request: AndroidExecutionRequest?,
        allowCleanupControl: Boolean,
    ) {
        if (!started || session !== candidate || cleanupPending ||
            (!allowCleanupControl && cleanupQuarantined) ||
            !binderAlive() || !authorized()
        ) {
            throw ShizukuExecutionException("STALE_AUTHORITY")
        }
        if (request == null) return
        if (!validatesFence(
                request.runtimeEpoch,
                request.hostGeneration,
                request.runtimeInstanceId,
            )
        ) {
            throw ShizukuExecutionException("STALE_AUTHORITY")
        }
        val requestedRoot = request.primitive == AndroidPrimitive.ShizukuProcessStart &&
            runCatching {
                JSONObject(request.payload.toString(Charsets.UTF_8)).optString("run_as") == "root"
            }.getOrDefault(false)
        val guardStateForRequest = if (requestedRoot) {
            if (candidate.uid == ROOT_UID) candidate.rootGuardState else RegisteredCapabilityState.Unavailable
        } else {
            candidate.guardState
        }
        if (!allowCleanupControl && !ShizukuPrimitivePolicy.isAdmitted(
                request.primitive,
                guardStateForRequest,
                cleanupQuarantined,
            )
        ) {
            throw ShizukuExecutionException(
                if (cleanupQuarantined) "CLEANUP_UNVERIFIED" else "CAPABILITY_UNAVAILABLE",
            )
        }
    }

    @Synchronized
    private fun isCurrentConnection(
        generation: Long,
        connection: android.content.ServiceConnection,
    ): Boolean = started && generation == connectionGeneration && activeConnection === connection

    private fun loseConnection(generation: Long) {
        synchronized(this) {
            if (generation != connectionGeneration) return
            disconnect()
            if (started) {
                publish(
                    observe(connecting = false).copy(userServiceFailed = true),
                    null,
                    RegisteredCapabilityState.Unavailable,
                    "BINDER_UNAVAILABLE",
                )
            }
        }
    }

    private fun invalidateAndRefresh() {
        synchronized(this) { disconnect() }
        refresh()
    }

    @Synchronized
    private fun clearIncompatibleIdentity() {
        incompatibleUid = null
    }

    @Synchronized
    private fun disconnect(retire: Boolean = false) {
        connectionGeneration++
        probeGeneration++
        session?.let { current ->
            runCatching { current.remote.detachClient(current.token) }
            current.lost.complete(Unit)
            secondScreenExecutor.onSessionLost(current.generation)
        }
        if (guardExecutor.hasActiveProofs()) cleanupPending = true
        val connection = activeConnection
        val args = activeArgs
        if (connection != null && args != null) {
            // This drops the library's cached connection at once, so the next bind gets a new one.
            runCatching { Shizuku.unbindUserService(args, connection, false) }
            // A service nobody keeps alive exits once this App leaves it for good, but the server
            // keeps its record until that process is gone, and a bind in between would be handed
            // the exiting service and never connect. Leaving for good removes the record as well.
            // A reconnect does not: records are per service, so it would discard the new one.
            if (retire) runCatching { Shizuku.unbindUserService(args, null, true) }
        }
        session = null
        incompatibleUid = null
        activeConnection = null
        activeArgs = null
    }

    private fun observe(connecting: Boolean): ShizukuObservation = ShizukuObservation(
        managerInstalled = managerInstalled(),
        binderAlive = binderAlive(),
        authorized = authorized(),
        userServiceUid = session?.uid ?: incompatibleUid,
        connecting = connecting,
        cleanupQuarantined = cleanupQuarantined,
        plusInstalled = ShizukuManagers.plusInstalled(application),
    )

    private fun managerInstalled(): Boolean = ShizukuManagers.legacyInstalled(application)

    private fun binderAlive(): Boolean = runCatching { Shizuku.pingBinder() }.getOrDefault(false)

    private fun authorized(): Boolean = binderAlive() &&
        runCatching { Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED }
            .getOrDefault(false)

    private fun observationReason(observation: ShizukuObservation): String =
        ShizukuCapabilityProjector.project(observation).reason ?: "BINDER_UNAVAILABLE"

    private fun publish(
        observation: ShizukuObservation,
        executor: AndroidExecutionBridge?,
        guardState: RegisteredCapabilityState,
        guardReason: String?,
        rootGuardState: RegisteredCapabilityState = RegisteredCapabilityState.Unavailable,
        rootGuardReason: String? = if (guardReason == "CLEANUP_UNVERIFIED") {
            "CLEANUP_UNVERIFIED"
        } else {
            "NOT_PROVIDED_BY_HOST"
        },
        rootExecutor: AndroidExecutionBridge? = null,
    ) {
        capabilityPublisher.publishProvider(observation, executor)
        capabilityPublisher.publishGuard(guardState, guardReason)
        capabilityPublisher.publishRootGuard(rootGuardState, rootGuardReason, rootExecutor)
    }

    companion object {
        private const val PERMISSION_REQUEST_CODE = 7_041
        private const val USER_SERVICE_TAG = "droidbridge-shizuku-v1"
        private const val USER_SERVICE_VERSION = BuildConfig.VERSION_CODE
        private const val ROOT_UID = ShizukuLaunchPolicy.ROOT_UID
        private const val SHELL_UID = ShizukuLaunchPolicy.SHELL_UID
        private val BINDER_RELAY_INSTALLED = AtomicBoolean(false)
        private val SOURCE_GENERATION = java.util.concurrent.atomic.AtomicLong(
            SystemClock.elapsedRealtimeNanos(),
        )

        private fun ensureBinderRelay(application: android.app.Application) {
            if (!BINDER_RELAY_INSTALLED.compareAndSet(false, true)) return
            runCatching { ShizukuProvider.requestBinderForNonProviderProcess(application) }
                .onFailure { BINDER_RELAY_INSTALLED.set(false) }
        }
    }
}
