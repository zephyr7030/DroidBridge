package com.droidbridge.standalone.client

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.IBinder
import android.os.SystemClock
import com.droidbridge.standalone.runtimehost.IDroidBridgeRuntime
import com.droidbridge.standalone.runtimehost.IRuntimeCallback
import com.droidbridge.standalone.runtimehost.IRuntimeEventCallback
import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.RefreshCoordinator
import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.client.connected
import com.droidbridge.ui.client.resolveContextRefresh
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.cancellation.CancellationException
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import org.json.JSONObject

class DroidBridgeClient(
    context: Context,
) : RuntimeConnection {
    private val applicationContext = context.applicationContext
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val tokenCounter = AtomicLong(0)
    private val refresh = RefreshCoordinator()
    private val pendingRequests = ConcurrentHashMap<String, CancellableContinuation<ByteArray>>()
    private val mutableState = MutableStateFlow<ClientState>(ClientState.Disconnected)
    private val runtime = MutableStateFlow<IDroidBridgeRuntime?>(null)
    private var bound = false

    /** Who bound it last. An Activity can be cleared after the next one has started. */
    private var holder: Any? = null
    private var connection: ServiceConnection? = null
    private var subscription: IRuntimeEventCallback? = null

    override val state: StateFlow<ClientState> = mutableState.asStateFlow()

    @Synchronized
    fun bind(by: Any = this) {
        holder = by
        connect()
    }

    @Synchronized
    private fun connect() {
        if (bound) return
        mutableState.value = ClientState.Connecting
        val token = tokenCounter.incrementAndGet()
        val next = connection(token)
        connection = next
        bound = applicationContext.bindService(
            runtimeServiceIntent().setAction(ACTION_UI_BIND),
            next,
            Context.BIND_AUTO_CREATE,
        )
        if (!bound) mutableState.value = ClientState.Unavailable("RUNTIME_UNAVAILABLE")
    }

    @Synchronized
    fun unbind(by: Any = this) {
        if (holder !== by) return
        holder = null
        val subscribedRuntime = runtime.value
        val subscribedCallback = subscription
        if (subscribedRuntime != null && subscribedCallback != null) {
            runCatching { subscribedRuntime.unsubscribe(subscribedCallback) }
        }
        if (bound) connection?.let { applicationContext.unbindService(it) }
        bound = false
        connection = null
        runtime.value = null
        subscription = null
        tokenCounter.incrementAndGet()
        cancelPendingCallbacks()
        refresh.disconnected()
        mutableState.value = ClientState.Disconnected
    }

    override fun recheck() {
        runtime.value?.let { service ->
            runCatching { service.requestCapabilityRecheck() }
            requestRefresh(tokenCounter.get())
        } ?: connect()
    }

    suspend fun requestShizukuAuthorization(): Boolean {
        val service = runtime.value ?: run { connect(); return false }
        val requested = withContext(Dispatchers.IO) {
            runCatching { service.requestShizukuAuthorization() }.getOrDefault(false)
        }
        requestRefresh(tokenCounter.get())
        return requested
    }

    fun deliverMediaProjectionConsent(resultCode: Int, resultData: Intent) {
        applicationContext.startService(
            runtimeServiceIntent()
                .setAction(ACTION_MEDIA_PROJECTION_CONSENT)
                .putExtra(EXTRA_RESULT_CODE, resultCode)
                .putExtra(EXTRA_RESULT_DATA, resultData),
        )
    }

    fun stopMediaProjection() {
        applicationContext.startService(runtimeServiceIntent().setAction(ACTION_MEDIA_PROJECTION_STOP))
    }

    override suspend fun submit(envelope: ByteArray): ByteArray {
        val service = runtime.connected(mutableState)
        val token = tokenCounter.get()
        val requestId = JSONObject(envelope.toString(Charsets.UTF_8)).getString("request_id")
        return suspendCancellableCoroutine { continuation ->
            check(pendingRequests.putIfAbsent(requestId, continuation) == null)
            val callback = object : IRuntimeCallback.Stub() {
                override fun onResponse(response: ByteArray?) {
                    val current = pendingRequests.remove(requestId) ?: return
                    if (response != null && token == tokenCounter.get() && current.isActive) {
                        current.resume(response)
                    } else {
                        current.cancel(CancellationException("Runtime callback became stale"))
                    }
                }
            }
            continuation.invokeOnCancellation {
                if (pendingRequests.remove(requestId, continuation)) {
                    runCatching { service.cancelRequest(requestId) }
                }
            }
            runCatching { service.submit(envelope, callback) }
                .onFailure { error ->
                    if (pendingRequests.remove(requestId, continuation)) {
                        continuation.resumeWith(Result.failure(error))
                    }
                }
        }
    }

    override suspend fun connections(operation: String, payload: JsonObject): String =
        serviceCall { it.connections(operation, payload.toString()) }

    /** The S-UI-017 `{schema_version,blocker,cleanup}` reply or `{error}`. */
    override suspend fun maintenanceState(): String = serviceCall(IDroidBridgeRuntime::getMaintenanceState)

    /** The S-UI-017 live diagnostics snapshot; the Service bounds it to 2000 ms. */
    override suspend fun diagnosticsSnapshot(): String = serviceCall(IDroidBridgeRuntime::getDiagnosticsSnapshot)

    /** Returns only after the fresh APK Runtime instance is active or the reset failed. */
    override suspend fun resetRuntimeData(): String = serviceCall(IDroidBridgeRuntime::resetRuntimeData)

    override suspend fun strandedExecutions(): Int {
        val service = runtime.connected(mutableState)
        return withContext(Dispatchers.IO) { service.strandedExecutions }
    }

    override suspend fun clearStrandedExecutions(): String = serviceCall(IDroidBridgeRuntime::clearStrandedExecutions)

    /** The S-UPD-002 `{schema_version,configured,privileged_install,installed_version_code,record}` reply. */
    suspend fun updateMaintenance(): String = serviceCall(IDroidBridgeRuntime::getUpdateMaintenance)

    suspend fun beginProductUpdate(manifest: ByteArray, signature: ByteArray): String =
        serviceCall { it.beginProductUpdate(manifest, signature) }

    suspend fun installUpdateApk(updateId: String): String = serviceCall { it.installUpdateApk(updateId) }

    suspend fun cancelUpdate(updateId: String): String = serviceCall { it.cancelUpdate(updateId) }

    suspend fun keepAlive(): KeepAlive = runtimeCall { KeepAlive(it.keepAliveEnabled, it.keepAliveInEffect) }

    suspend fun setKeepAliveEnabled(enabled: Boolean): Boolean = runtimeCall { it.setKeepAliveEnabled(enabled) }

    private suspend fun <T> runtimeCall(call: (IDroidBridgeRuntime) -> T): T {
        val service = runtime.connected(mutableState)
        return withContext(Dispatchers.IO) { call(service) }
    }

    private suspend fun serviceCall(call: (IDroidBridgeRuntime) -> String): String {
        val service = runtime.connected(mutableState)
        return withContext(Dispatchers.IO) { call(service) }
    }

    private fun connection(token: Long) = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            if (token != tokenCounter.get()) return
            val service = IDroidBridgeRuntime.Stub.asInterface(binder)
            runtime.value = service
            val eventCallback = object : IRuntimeEventCallback.Stub() {
                override fun onEvent(projection: String?) {
                    if (token == tokenCounter.get() && projection == CONTEXT_PROJECTION) {
                        requestRefresh(token)
                    }
                }
            }
            subscription = eventCallback
            // A Runtime that dies between binding and this call is reported by the disconnect
            // callback that follows; failing here would take the UI process down with it.
            if (runCatching { service.subscribe(eventCallback) }.isFailure) return
            requestRefresh(token)
        }

        override fun onServiceDisconnected(name: ComponentName) = temporarilyDisconnected(token)
        override fun onBindingDied(name: ComponentName) = permanentlyDisconnected(token)
        override fun onNullBinding(name: ComponentName) = permanentlyDisconnected(token)
    }

    private fun temporarilyDisconnected(token: Long) {
        if (token != tokenCounter.get()) return
        runtime.value = null
        subscription = null
        cancelPendingCallbacks()
        refresh.disconnected()
        mutableState.value = ClientState.Unavailable("RUNTIME_UNAVAILABLE")
    }

    @Synchronized
    private fun permanentlyDisconnected(token: Long) {
        if (token != tokenCounter.get()) return
        if (bound) connection?.let { current -> runCatching { applicationContext.unbindService(current) } }
        bound = false
        connection = null
        runtime.value = null
        subscription = null
        tokenCounter.incrementAndGet()
        cancelPendingCallbacks()
        refresh.disconnected()
        mutableState.value = ClientState.Unavailable("RUNTIME_UNAVAILABLE")
    }

    private fun requestRefresh(token: Long) {
        val delayMs = refresh.hint(SystemClock.elapsedRealtime()) ?: return
        scope.launch { refreshLoop(token, delayMs) }
    }

    private suspend fun refreshLoop(token: Long, initialDelayMs: Long) {
        var delayMs: Long? = initialDelayMs
        while (delayMs != null && token == tokenCounter.get()) {
            delay(delayMs)
            refresh.started(SystemClock.elapsedRealtime())
            val prior = mutableState.value as? ClientState.Available
            if (prior != null) mutableState.value = prior.copy(refreshing = true)
            val result = runCatching { submit(contextStatusEnvelope()) }
            if (token == tokenCounter.get()) {
                mutableState.value = resolveContextRefresh(result.getOrNull())
            }
            delayMs = refresh.finished(SystemClock.elapsedRealtime())
        }
    }

    private fun contextStatusEnvelope(): ByteArray = JSONObject()
        .put("protocol_version", 1)
        .put("request_id", UUID.randomUUID().toString())
        .put(
            "payload",
            JSONObject()
                .put("tool", "context")
                .put("action", "status")
                .put("input", JSONObject().put("detail", "full")),
        )
        .toString()
        .toByteArray(Charsets.UTF_8)

    private fun runtimeServiceIntent(): Intent = Intent().setComponent(
        ComponentName(applicationContext.packageName, RUNTIME_SERVICE_CLASS),
    )

    private fun cancelPendingCallbacks() {
        val callbacks = pendingRequests.entries.toList()
        callbacks.forEach { (requestId, continuation) ->
            if (pendingRequests.remove(requestId, continuation)) {
                continuation.cancel(CancellationException("Runtime disconnected"))
            }
        }
    }

    companion object {
        private const val CONTEXT_PROJECTION = "context.status"
        private const val RUNTIME_SERVICE_CLASS =
            "com.droidbridge.standalone.runtimehost.DroidBridgeService"
        private const val ACTION_UI_BIND = "com.droidbridge.standalone.action.UI_BIND"
        private const val ACTION_MEDIA_PROJECTION_CONSENT =
            "com.droidbridge.standalone.action.MEDIA_PROJECTION_CONSENT"
        private const val ACTION_MEDIA_PROJECTION_STOP =
            "com.droidbridge.standalone.action.MEDIA_PROJECTION_STOP"
        private const val EXTRA_RESULT_CODE = "result_code"
        private const val EXTRA_RESULT_DATA = "result_data"
    }
}
