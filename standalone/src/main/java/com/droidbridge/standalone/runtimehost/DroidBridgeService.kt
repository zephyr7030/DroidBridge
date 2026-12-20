package com.droidbridge.standalone.runtimehost

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.os.Binder
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.RemoteCallbackList
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import com.droidbridge.standalone.DroidBridgeApplication
import com.droidbridge.ui.R
import com.droidbridge.standalone.R as AppR
import com.droidbridge.standalone.execution.shizuku.ShizukuController
import com.droidbridge.standalone.execution.android.AccessibilityServiceStartupFact
import com.droidbridge.standalone.execution.android.MediaProjectionVisualController
import com.droidbridge.standalone.execution.android.NativeAndroidExecutionDispatcher
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.json.JSONObject

class DroidBridgeService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val events = RemoteCallbackList<IRuntimeEventCallback>()
    private val requests = ConcurrentHashMap<String, PendingRequest>()
    private lateinit var hostController: RuntimeHostController
    private lateinit var foregroundReasons: ForegroundReasonRegistry
    private lateinit var shizukuController: ShizukuController
    private lateinit var mediaProjection: MediaProjectionVisualController
    private lateinit var mcpSettings: McpSettingsController
    private lateinit var remoteSettings: RemoteAccessController
    private lateinit var tunnelSettings: TunnelSettingsController
    private lateinit var keepAliveSettings: KeepAliveSettings
    @Volatile private var tunnelEnabled = false
    @Volatile private var mcpEnabled = false
    @Volatile private var remoteEnabled = false
    private var dnsMonitor: ConnectivityManager.NetworkCallback? = null
    private val mainHandler = Handler(Looper.getMainLooper())
    @Volatile private var activeTaskCount = 0L
    @Volatile private var latestStartId = 0

    private data class PendingRequest(
        val callback: AtomicReference<IRuntimeCallback?>,
        var job: Job? = null,
    )

    private val binder = object : IDroidBridgeRuntime.Stub() {
        override fun submit(envelope: ByteArray?, callback: IRuntimeCallback?) {
            verifyCaller()
            requireNotNull(envelope)
            requireNotNull(callback)
            require(envelope.isNotEmpty() && envelope.size <= MAX_ENVELOPE_BYTES)
            val requestId = requestId(envelope)
            val pending = PendingRequest(AtomicReference(callback))
            synchronized(requests) {
                require(requests.size < MAX_OUTSTANDING_REQUESTS)
                require(requests.putIfAbsent(requestId, pending) == null)
            }
            val deathRecipient = IBinder.DeathRecipient { pending.callback.set(null) }
            runCatching { callback.asBinder().linkToDeath(deathRecipient, 0) }
                .onFailure { pending.callback.set(null) }
            pending.job = scope.launch {
                try {
                    val response = runCatching { hostController.submit(envelope) }
                        .getOrElse { error ->
                            unavailableEnvelope(
                                requestId,
                                (error as? RuntimeStartException)?.code
                                    ?: ErrorToken.CapabilityUnavailable.wire,
                            )
                        }
                    pending.callback.getAndSet(null)?.let { current ->
                        runCatching { current.onResponse(response) }
                    }
                } finally {
                    requests.remove(requestId, pending)
                    runCatching { callback.asBinder().unlinkToDeath(deathRecipient, 0) }
                }
            }
        }

        override fun cancelRequest(requestId: String?) {
            verifyCaller()
            if (requestId == null) return
            requests[requestId]?.let { pending ->
                pending.callback.set(null)
                pending.job?.cancel()
            }
        }

        override fun subscribe(callback: IRuntimeEventCallback?) {
            verifyCaller()
            requireNotNull(callback)
            events.register(callback)
            runCatching { callback.onEvent(PROJECTION_CONTEXT) }
        }

        override fun unsubscribe(callback: IRuntimeEventCallback?) {
            verifyCaller()
            if (callback != null) events.unregister(callback)
        }

        override fun requestCapabilityRecheck() {
            verifyCaller()
            hostController.registerPlatformFacts()
            shizukuController.recheck()
        }

        override fun requestShizukuAuthorization(): Boolean {
            verifyCaller()
            return shizukuController.requestAuthorization()
        }

        override fun getMcpSettings(): String {
            verifyCaller()
            return this@DroidBridgeService.mcpSettings.settings()
        }

        override fun setMcpEnabled(enabled: Boolean): String {
            verifyCaller()
            return this@DroidBridgeService.mcpSettings.setEnabled(enabled, ::setMcpForeground)
        }

        override fun rotateMcpToken(): String {
            verifyCaller()
            return this@DroidBridgeService.mcpSettings.rotate()
        }

        override fun revealMcpToken(): String {
            verifyCaller()
            return this@DroidBridgeService.mcpSettings.reveal()
        }

        override fun getTunnelSettings(): String {
            verifyCaller()
            return this@DroidBridgeService.tunnelSettings.settings()
        }

        override fun configureTunnel(tunnelId: String?, apiKey: String?): String {
            verifyCaller()
            return this@DroidBridgeService.tunnelSettings.configure(
                requireNotNull(tunnelId),
                requireNotNull(apiKey),
                ::setTunnelForeground,
            )
        }

        override fun setTunnelEnabled(enabled: Boolean): String {
            verifyCaller()
            return this@DroidBridgeService.tunnelSettings.setEnabled(enabled, ::setTunnelForeground)
        }

        override fun clearTunnel(): String {
            verifyCaller()
            return this@DroidBridgeService.tunnelSettings.clear(::setTunnelForeground)
        }

        override fun getRemoteSettings(): String {
            verifyCaller()
            return this@DroidBridgeService.remoteSettings.settings()
        }

        override fun configureRemote(transport: String?, publicUrl: String?): String {
            verifyCaller()
            return this@DroidBridgeService.remoteSettings.configure(
                requireNotNull(transport),
                publicUrl.orEmpty(),
                ::setRemoteForeground,
            )
        }

        override fun pairRemote(): String {
            verifyCaller()
            return this@DroidBridgeService.remoteSettings.pair()
        }

        override fun setRemoteEnabled(enabled: Boolean): String {
            verifyCaller()
            return this@DroidBridgeService.remoteSettings.setEnabled(enabled, ::setRemoteForeground)
        }

        override fun revokeRemoteClient(clientId: String?): String {
            verifyCaller()
            return this@DroidBridgeService.remoteSettings.revoke(requireNotNull(clientId))
        }

        override fun renameRemoteClient(clientId: String?, name: String?): String {
            verifyCaller()
            return this@DroidBridgeService.remoteSettings.rename(requireNotNull(clientId), requireNotNull(name))
        }

        override fun clearRemote(): String {
            verifyCaller()
            return this@DroidBridgeService.remoteSettings.clear(::setRemoteForeground)
        }

        override fun getMaintenanceState(): String {
            verifyCaller()
            return hostController.maintenanceState()
        }

        override fun getDiagnosticsSnapshot(): String {
            verifyCaller()
            return hostController.diagnosticsSnapshot()
        }

        override fun getStrandedExecutions(): Int {
            verifyCaller()
            return hostController.strandedExecutions()
        }

        override fun clearStrandedExecutions(): String {
            verifyCaller()
            return hostController.clearStrandedExecutions().also { publishHint(PROJECTION_CONTEXT) }
        }

        override fun getKeepAliveEnabled(): Boolean {
            verifyCaller()
            return keepAliveSettings.state().getOrElse { throw IllegalStateException("IO_ERROR") }.enabled
        }

        override fun getKeepAliveInEffect(): Boolean {
            verifyCaller()
            return shizukuController.keepAliveInEffect
        }

        override fun setKeepAliveEnabled(enabled: Boolean): Boolean {
            verifyCaller()
            keepAliveSettings.update { it.copy(enabled = enabled) }
                .getOrElse { throw IllegalStateException("IO_ERROR") }
            publishKeepAlive()
            return enabled
        }

        override fun resetRuntimeData(): String {
            verifyCaller()
            val reply = hostController.resetRuntimeData()
            // Remote access is Runtime data too: a reset that could not clear it did not finish.
            val finished = if (runCatching { JSONObject(reply).optBoolean("reset", false) }.getOrDefault(false)) {
                val remote = this@DroidBridgeService.remoteSettings.clear(::setRemoteForeground)
                if (runCatching { JSONObject(remote).has("error") }.getOrDefault(true)) remote else reply
            } else {
                reply
            }
            publishHint(PROJECTION_CONTEXT)
            return finished
        }

        override fun getUpdateMaintenance(): String {
            verifyCaller()
            return hostController.updateMaintenanceState()
        }

        override fun beginProductUpdate(manifest: ByteArray?, signature: ByteArray?): String {
            verifyCaller()
            return hostController.beginProductUpdate(requireNotNull(manifest), requireNotNull(signature))
                .also { publishHint(PROJECTION_CONTEXT) }
        }

        override fun installUpdateApk(updateId: String?): String {
            verifyCaller()
            return hostController.installUpdateApk(requireNotNull(updateId))
        }

        override fun cancelUpdate(updateId: String?): String {
            verifyCaller()
            return hostController.cancelUpdate(requireNotNull(updateId)).also { publishHint(PROJECTION_CONTEXT) }
        }
    }

    override fun onCreate() {
        super.onCreate()
        val graph = (application as DroidBridgeApplication).requireRuntimeGraph()
        hostController = graph.hostController
        mcpSettings = graph.mcpSettings
        remoteSettings = graph.remoteSettings
        tunnelSettings = graph.tunnelSettings
        keepAliveSettings = graph.keepAliveSettings
        hostController.setHintSink(::publishHint)
        foregroundReasons = ForegroundReasonRegistry(
            service = this,
            taskCount = { activeTaskCount },
            onEmpty = ::stopStartedIfIdle,
        )
        graph.setTaskActivitySink(::setTaskActivity)
        graph.setNetworkDefaultForegroundSink { active ->
            foregroundReasons.set(ForegroundReason.SpecialUse, active)
        }
        tunnelSettings.restore(::setTunnelForeground)
        mediaProjection = MediaProjectionVisualController(
            service = this,
            registry = graph.androidExecutionRegistry,
            display = graph.visualDisplay,
            encoder = graph.visualEncoder,
            validatesFence = hostController::validatesFence,
            setForeground = { active ->
                foregroundReasons.set(ForegroundReason.MediaProjection, active)
            },
        )
        mediaProjection.publishInitialUnavailable()
        AccessibilityServiceStartupFact.registration(AccessibilityServiceStartupFact.isEnabled(this))
            ?.let(graph.androidExecutionRegistry::register)
        shizukuController = ShizukuController(
            this@DroidBridgeService.application,
            graph.androidExecutionRegistry,
            hostController::validatesFence,
            scope,
            keepAliveSettings,
        )
        graph.setShizukuPrimitiveBridge(shizukuController.primitiveBridge())
        shizukuController.start()
        tunnelSettings.enabledObserver = { enabled ->
            tunnelEnabled = enabled
            publishKeepAlive()
        }
        mcpSettings.enabledObserver = { enabled ->
            mcpEnabled = enabled
            publishKeepAlive()
        }
        remoteSettings.enabledObserver = { enabled ->
            remoteEnabled = enabled
            publishKeepAlive()
        }
        startDnsMonitor()
        hostController.setGuardScopeSink(shizukuController::onGuardScopeReplaced)
        startRuntime()
    }

    /**
     * Starting the Runtime reads and recovers the store and probes the execution guard, which can
     * take seconds on a slow boot. It runs off the main thread so a foreground start is entered in
     * time; every Binder and host call starts the Runtime itself and waits on that same start.
     */
    private fun startRuntime() {
        scope.launch { hostController.start() }
    }

    override fun onBind(intent: Intent?): IBinder {
        startRuntime()
        restoreMcpForUi(intent)
        return binder
    }

    override fun onRebind(intent: Intent?) {
        startRuntime()
        restoreMcpForUi(intent)
    }

    /** Requests [onRebind], so every later UI bind can restart a stopped MCP listener. */
    override fun onUnbind(intent: Intent?): Boolean = true

    /**
     * Only the default-process client bind restarts an enabled local MCP from a bind (S-MCP-004);
     * NotificationListener binds never do. The Shizuku keep-alive wake is the only other caller, and
     * it wakes only a Runtime that died while a connection was enabled, so boot alone still never
     * starts local MCP. Remote access also returns from [automationWake].
     */
    private fun restoreMcpForUi(intent: Intent?) {
        if (intent?.action != ACTION_UI_BIND) return
        scope.launch {
            mcpSettings.restore(::setMcpForeground)
            remoteSettings.restore(::setRemoteForeground)
        }
    }

    /**
     * An enabled listener needs a started Service, since a bound-only one ends with its last
     * client even while foreground. A rejected start is the listener's FGS_START_REJECTED.
     */
    private fun setMcpForeground(active: Boolean) {
        if (active) startService(Intent(this, DroidBridgeService::class.java))
        foregroundReasons.set(ForegroundReason.SpecialUse, active, MCP_FOREGROUND_OWNER)
    }

    private fun setRemoteForeground(active: Boolean) {
        if (active) startService(Intent(this, DroidBridgeService::class.java))
        foregroundReasons.set(ForegroundReason.SpecialUse, active, REMOTE_FOREGROUND_OWNER)
    }

    /**
     * The Shizuku keep-alive starts this service as a foreground service when an enabled
     * connection has no Runtime answering it, so the service enters the foreground once to honor
     * that start and then keeps only the reasons its restored connections hold.
     */
    private fun keepAliveWake() {
        try {
            foregroundReasons.set(ForegroundReason.SpecialUse, true, KEEPALIVE_WAKE_OWNER)
        } catch (_: RuntimeException) {
            NativeRuntime.nativeRecordHostFault("FGS_START_REJECTED", "keepalive_wake")
            return
        }
        tunnelSettings.restore(::setTunnelForeground)
        // The wake follows a Runtime the system ended, so restoring returns a listener it ran;
        // a boot still never starts local MCP.
        mcpSettings.restore(::setMcpForeground)
        remoteSettings.restore(::setRemoteForeground)
        foregroundReasons.set(ForegroundReason.SpecialUse, false, KEEPALIVE_WAKE_OWNER)
    }

    /**
     * Shizuku wakes the Runtime after the system ends it while any agent connection is enabled,
     * unless the user turned keep-alive off. An unreadable setting keeps nothing alive.
     */
    private fun publishKeepAlive() {
        val allowed = keepAliveSettings.state().getOrNull()?.enabled == true
        shizukuController.setKeepAliveWanted(allowed && (tunnelEnabled || mcpEnabled || remoteEnabled))
    }

    /** Supplies Android's active network DNS servers to the embedded `tsnet` helper (no `/etc/resolv.conf`). */
    private fun startDnsMonitor() {
        val manager = getSystemService(ConnectivityManager::class.java) ?: return
        val push: (LinkProperties?) -> Unit = { props ->
            val servers = props?.dnsServers?.mapNotNull { it.hostAddress }.orEmpty()
            remoteSettings.updateDns(servers)
        }
        runCatching { push(manager.getLinkProperties(manager.activeNetwork)) }
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                runCatching { push(manager.getLinkProperties(network)) }
            }

            override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
                push(linkProperties)
            }
        }
        runCatching {
            manager.registerDefaultNetworkCallback(callback)
            dnsMonitor = callback
        }
    }

    private fun stopDnsMonitor() {
        val callback = dnsMonitor ?: return
        dnsMonitor = null
        runCatching { getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(callback) }
    }

    private fun setTunnelForeground(active: Boolean) {
        if (active) startService(Intent(this, DroidBridgeService::class.java))
        foregroundReasons.set(ForegroundReason.SpecialUse, active, TUNNEL_FOREGROUND_OWNER)
    }

    private fun setTaskActivity(activeTasks: Long) {
        if (Looper.myLooper() != Looper.getMainLooper()) {
            mainHandler.post { setTaskActivity(activeTasks) }
            return
        }
        val wasActive = activeTaskCount > 0
        activeTaskCount = activeTasks
        // A platform that refuses the start leaves the Tasks running without the hold, which is the
        // host fault the other wake paths already report; it never takes the Runtime process down.
        try {
            if (activeTasks > 0 && !wasActive) {
                ContextCompat.startForegroundService(this, Intent(this, DroidBridgeService::class.java))
            }
            foregroundReasons.set(ForegroundReason.Task, activeTasks > 0, TASK_FOREGROUND_OWNER)
        } catch (_: RuntimeException) {
            NativeRuntime.nativeRecordHostFault("FGS_START_REJECTED", TASK_FOREGROUND_OWNER)
        }
    }

    private fun automationWake(phase: String) {
        try {
            foregroundReasons.set(
                ForegroundReason.SpecialUse,
                true,
                AUTOMATION_WAKE_OWNER,
            )
        } catch (_: RuntimeException) {
            NativeRuntime.nativeRecordHostFault("FGS_START_REJECTED", phase)
            return
        }
        scope.launch {
            try {
                // Remote access is for a phone nobody is holding, so an enabled one returns after a
                // boot or an update without the App being opened.
                remoteSettings.restore(::setRemoteForeground)
                if (!hostController.wakeAutomation()) {
                    NativeRuntime.nativeRecordHostFault("RUNTIME_UNAVAILABLE", phase)
                }
            } finally {
                foregroundReasons.set(
                    ForegroundReason.SpecialUse,
                    false,
                    AUTOMATION_WAKE_OWNER,
                )
            }
        }
    }

    private fun stopStartedIfIdle() {
        val startId = latestStartId
        if (startId > 0 && stopSelfResult(startId)) latestStartId = 0
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        latestStartId = startId
        startRuntime()
        when (intent?.action) {
            ACTION_KEEPALIVE_WAKE -> keepAliveWake()
            // A sticky restart carries no Intent: the system ended a Runtime that held a connection.
            null -> if (intent == null) keepAliveWake()
            ACTION_AUTOMATION_WAKE -> automationWake(
                intent.getStringExtra(EXTRA_AUTOMATION_PHASE) ?: "automation_wake",
            )
            ACTION_MEDIA_PROJECTION_STOP -> {
                mediaProjection.stop()
                publishHint(PROJECTION_CONTEXT)
            }
            ACTION_MEDIA_PROJECTION_CONSENT -> {
                val resultData = intent.getParcelableExtra(EXTRA_RESULT_DATA, Intent::class.java)
                if (resultData != null) {
                    mediaProjection.start(
                        intent.getIntExtra(EXTRA_RESULT_CODE, android.app.Activity.RESULT_CANCELED),
                        resultData,
                    )
                } else {
                    mediaProjection.publishInitialUnavailable()
                }
                publishHint(PROJECTION_CONTEXT)
            }
        }
        return if (foregroundReasons.hasPersistentReason()) {
            START_STICKY
        } else {
            stopStartedIfIdle()
            START_NOT_STICKY
        }
    }

    override fun onDestroy() {
        events.kill()
        // The listener never outlives its foreground keeper; the committed preference stays.
        stopDnsMonitor()
        mcpSettings.suspendListener()
        remoteSettings.suspend(::setRemoteForeground)
        tunnelSettings.enabledObserver = null
        mcpSettings.enabledObserver = null
        remoteSettings.enabledObserver = null
        tunnelSettings.suspendRuntime(::setTunnelForeground)
        mediaProjection.stop()
        shizukuController.stop()
        (application as DroidBridgeApplication).requireRuntimeGraph().let { graph ->
            graph.setNetworkDefaultForegroundSink(null)
            graph.setTaskActivitySink(null)
        }
        scope.cancel()
        foregroundReasons.clear()
        hostController.setGuardScopeSink(null)
        hostController.setHintSink(null)
        super.onDestroy()
    }

    fun setForegroundReason(reason: ForegroundReason, active: Boolean) {
        foregroundReasons.set(reason, active)
    }

    private fun publishHint(projection: String) {
        val count = events.beginBroadcast()
        try {
            repeat(count) { index -> runCatching { events.getBroadcastItem(index).onEvent(projection) } }
        } finally {
            events.finishBroadcast()
        }
    }

    private fun verifyCaller() {
        if (Binder.getCallingUid() != applicationInfo.uid) throw SecurityException("caller UID rejected")
    }

    private fun requestId(envelope: ByteArray): String {
        val value = JSONObject(envelope.toString(Charsets.UTF_8)).getString("request_id")
        require(REQUEST_ID.matches(value))
        return value
    }

    /**
     * A caller of this binder surface is a UI client, so a start code outside the set it can act on
     * is reported as the unavailability it is rather than passed through.
     */
    private fun unavailableEnvelope(requestId: String, code: String): ByteArray =
        runtimeFailureEnvelope(
            requestId,
            code.takeIf(ALLOWED_START_ERRORS::contains)
                ?: ErrorToken.CapabilityUnavailable.wire,
            null,
        )

    companion object {
        const val ACTION_MEDIA_PROJECTION_CONSENT = "com.droidbridge.standalone.action.MEDIA_PROJECTION_CONSENT"
        const val ACTION_MEDIA_PROJECTION_STOP = "com.droidbridge.standalone.action.MEDIA_PROJECTION_STOP"
        const val ACTION_UI_BIND = "com.droidbridge.standalone.action.UI_BIND"
        /** Sent by the Shizuku user service's keep-alive; both sides spell it identically. */
        const val ACTION_KEEPALIVE_WAKE = "com.droidbridge.standalone.action.KEEPALIVE_WAKE"
        const val ACTION_AUTOMATION_WAKE = "com.droidbridge.standalone.action.AUTOMATION_WAKE"
        const val EXTRA_AUTOMATION_PHASE = "automation_phase"
        private const val KEEPALIVE_WAKE_OWNER = "keepalive_wake"
        private const val MCP_FOREGROUND_OWNER = "mcp"
        private const val REMOTE_FOREGROUND_OWNER = "remote"
        private const val TUNNEL_FOREGROUND_OWNER = "tunnel"
        private const val TASK_FOREGROUND_OWNER = "task"
        private const val AUTOMATION_WAKE_OWNER = "automation_wake"
        private const val EXTRA_RESULT_CODE = "result_code"
        private const val EXTRA_RESULT_DATA = "result_data"
        private const val PROJECTION_CONTEXT = "context.status"
        private const val MAX_ENVELOPE_BYTES = 262_144
        private const val MAX_OUTSTANDING_REQUESTS = 64
        private val ALLOWED_START_ERRORS = setOf(
            ErrorToken.CapabilityUnavailable.wire,
            ErrorToken.HostTransitionPending.wire,
            ErrorToken.IoError.wire,
            ErrorToken.ProtocolIncompatible.wire,
            ErrorToken.StaleAuthority.wire,
        )
        private val REQUEST_ID = Regex("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}")
    }
}

enum class ForegroundReason {
    SpecialUse,
    Task,
    MediaProjection,
}

internal class ForegroundReasonRegistry(
    private val service: Service,
    private val taskCount: () -> Long = { 0 },
    private val onEmpty: () -> Unit = {},
) {
    /** Each type stays in the mask while any logical owner still needs it. */
    private val owners = linkedMapOf<ForegroundReason, MutableSet<String>>()
    private val active: Set<ForegroundReason> get() = owners.keys

    @Synchronized
    fun set(reason: ForegroundReason, enabled: Boolean, owner: String = reason.name) {
        val previous = owners.mapValues { (_, holders) -> holders.toSet() }
        if (enabled) {
            owners.getOrPut(reason, ::linkedSetOf) += owner
        } else {
            owners[reason]?.let { holders ->
                holders -= owner
                if (holders.isEmpty()) owners -= reason
            }
        }
        try {
            apply()
        } catch (error: RuntimeException) {
            owners.clear()
            previous.forEach { (held, holders) -> owners[held] = holders.toMutableSet() }
            throw error
        }
    }

    private fun apply() {
        if (active.isEmpty()) {
            service.stopForeground(Service.STOP_FOREGROUND_REMOVE)
            onEmpty()
            return
        }
        val manager = service.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(RUNTIME_CHANNEL, service.getString(R.string.cap_runtime_title), NotificationManager.IMPORTANCE_LOW),
        )
        manager.createNotificationChannel(
            NotificationChannel(TASK_CHANNEL, service.getString(R.string.nav_tasks), NotificationManager.IMPORTANCE_LOW),
        )
        val taskOnly = active == setOf(ForegroundReason.Task)
        val notification: Notification = NotificationCompat.Builder(
            service,
            if (taskOnly) TASK_CHANNEL else RUNTIME_CHANNEL,
        )
            .setSmallIcon(AppR.drawable.ic_stat_droidbridge)
            .setContentTitle(
                service.getString(
                    if (ForegroundReason.MediaProjection in active) {
                        AppR.string.notification_screen_capture_title
                    } else if (taskOnly) {
                        R.string.nav_tasks
                    } else {
                        R.string.cap_runtime_title
                    },
                ),
            )
            .setContentText(
                when {
                    ForegroundReason.MediaProjection in active ->
                        service.getString(AppR.string.notification_screen_capture_body)
                    taskOnly -> service.getString(
                        AppR.string.notification_tasks_body,
                        taskCount(),
                    )
                    else -> service.getString(R.string.mcp_state_running)
                },
            )
            .setOngoing(true)
            .apply {
                if (ForegroundReason.MediaProjection in active) {
                    addAction(
                        0,
                        service.getString(R.string.action_stop_capture),
                        PendingIntent.getService(
                            service,
                            0,
                            Intent(service, DroidBridgeService::class.java)
                                .setAction(DroidBridgeService.ACTION_MEDIA_PROJECTION_STOP),
                            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                        ),
                    )
                }
            }
            .build()
        if (android.os.Build.VERSION.SDK_INT >= 34) {
            service.startForeground(NOTIFICATION_ID, notification, typeMask())
        } else {
            @Suppress("DEPRECATION")
            service.startForeground(NOTIFICATION_ID, notification)
        }
    }

    @Synchronized
    fun hasPersistentReason(): Boolean = active.isNotEmpty()

    @Synchronized
    fun clear() {
        owners.clear()
        service.stopForeground(Service.STOP_FOREGROUND_REMOVE)
    }

    @androidx.annotation.RequiresApi(34)
    private fun typeMask(): Int = active.fold(0) { mask, reason ->
        mask or when (reason) {
            ForegroundReason.SpecialUse -> ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            ForegroundReason.Task -> ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            ForegroundReason.MediaProjection -> ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        }
    }

    companion object {
        const val RUNTIME_CHANNEL = "droidbridge_runtime"
        const val TASK_CHANNEL = "droidbridge_tasks"
        private const val NOTIFICATION_ID = 1001
    }
}
