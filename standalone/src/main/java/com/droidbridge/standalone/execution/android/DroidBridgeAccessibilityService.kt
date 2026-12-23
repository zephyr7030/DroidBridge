@file:Suppress("DEPRECATION")

package com.droidbridge.standalone.execution.android

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.accessibilityservice.GestureDescription
import android.content.ComponentName
import android.content.Context
import android.provider.Settings
import android.graphics.Bitmap
import android.graphics.Path
import android.graphics.PointF
import android.graphics.Rect
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Display
import android.view.KeyEvent
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import com.droidbridge.secondscreen.ScreenInput
import com.droidbridge.secondscreen.TwoFingerPath
import com.droidbridge.secondscreen.CollectedHierarchy
import com.droidbridge.secondscreen.HierarchyTimeout
import com.droidbridge.secondscreen.IDENTITY_KEYS
import com.droidbridge.secondscreen.boundedUtf8
import com.droidbridge.secondscreen.collectHierarchy
import com.droidbridge.secondscreen.identity
import com.droidbridge.secondscreen.nodeFacts
import com.droidbridge.standalone.DroidBridgeApplication
import java.security.MessageDigest
import java.util.ArrayDeque
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.delay
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

/**
 * The Accessibility fact before the DroidBridge service connects in this process. A service the
 * user has not enabled is a known unavailability rather than an unknown adapter, and the
 * component's own connection registrations always supersede it with a larger source generation.
 */
internal object AccessibilityServiceStartupFact {
    const val DISABLED_REASON = "SERVICE_DISABLED"

    /** The Runtime knows this reason. */
    const val SUSPENDED_REASON = "SERVICE_SUSPENDED"
    const val GENERATION = 1L

    fun registration(enabled: Boolean, suspended: Boolean): CapabilityRegistration? {
        val reason = when {
            !enabled -> DISABLED_REASON
            suspended -> SUSPENDED_REASON
            else -> return null
        }
        return CapabilityRegistration(
            key = "visual.accessibility",
            state = RegisteredCapabilityState.Unavailable,
            reason = reason,
            sourceGeneration = GENERATION,
        )
    }

    /**
     * Whether another program's UiAutomation keeps every accessibility service disconnected.
     * Accessibility is then on for that program alone, with no service bound.
     */
    fun isSuspended(context: Context): Boolean {
        val manager = context.getSystemService(AccessibilityManager::class.java)
        return isEnabled(context) && manager.isEnabled &&
            manager.getEnabledAccessibilityServiceList(AccessibilityServiceInfo.FEEDBACK_ALL_MASK).isEmpty()
    }

    /**
     * Whether the user enabled the service. The enabled-services setting is read directly because
     * the platform's enabled-service list only reports services that are already bound.
     */
    fun isEnabled(context: Context): Boolean {
        val enabled = Settings.Secure.getString(
            context.contentResolver,
            Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES,
        ) ?: return false
        val own = ComponentName(context, DroidBridgeAccessibilityService::class.java)
        return enabled.split(':').any { entry -> ComponentName.unflattenFromString(entry) == own }
    }
}

class DroidBridgeAccessibilityService : AccessibilityService() {
    private val componentGeneration = AtomicLong(SystemClock.elapsedRealtimeNanos().coerceAtLeast(1))
    private val sceneRevision = AtomicLong(1)
    private val scenes = AccessibilitySceneStore<ObservedNode>(
        capacity = 32,
        ttlMillis = 300_000,
        clockMillis = SystemClock::elapsedRealtime,
        release = { node -> runCatching { node.handle.recycle() } },
    )
    private var registered = false
    private val sceneExpiryHandler = Handler(Looper.getMainLooper())
    private val sceneExpiryRunnable = Runnable { scheduleSceneExpiry() }

    override fun onServiceConnected() {
        super.onServiceConnected()
        invalidateScenes()
        val generation = componentGeneration.incrementAndGet()
        val graph = graph()
        check(
            graph.androidExecutionRegistry.register(
                CapabilityRegistration(
                    key = ACCESSIBILITY_KEY,
                    state = RegisteredCapabilityState.Available,
                    reason = null,
                    sourceGeneration = generation,
                    executor = AccessibilityVisualAdapter(
                        service = this,
                        componentGeneration = generation,
                        sceneRevision = sceneRevision,
                        scenes = scenes,
                        display = graph.visualDisplay,
                        encoder = graph.visualEncoder,
                        validatesFence = graph.hostController::validatesFence,
                        onSceneStored = ::scheduleSceneExpiry,
                    ),
                    primitives = setOf(
                        AndroidPrimitive.AccessibilityObserve,
                        AndroidPrimitive.AccessibilityNodeAction,
                        AndroidPrimitive.AccessibilityGesture,
                        AndroidPrimitive.AccessibilityText,
                        AndroidPrimitive.AccessibilityKey,
                    ),
                ),
            ),
        )
        registered = true
        graph.accessibilityService = this
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if (event?.eventType !in SCENE_EVENTS) return
        graph().visualSceneActivity.changed()
    }

    /** Android hands the keys over only while this is asked for. */
    fun watchVolumeDown(watch: Boolean) {
        val info = serviceInfo ?: return
        val flag = AccessibilityServiceInfo.FLAG_REQUEST_FILTER_KEY_EVENTS
        info.flags = if (watch) info.flags or flag else info.flags and flag.inv()
        serviceInfo = info
    }

    /** Only watches, so every key goes on to where it was meant to. */
    override fun onKeyEvent(event: KeyEvent): Boolean {
        // A virtual device is another app that presses the key, such as the agent itself.
        if (event.keyCode == KeyEvent.KEYCODE_VOLUME_DOWN && event.action == KeyEvent.ACTION_DOWN &&
            event.repeatCount == 0 && event.device?.isVirtual == false
        ) {
            graph().volumeStop.pressed(event.eventTime)
        }
        return false
    }

    override fun onInterrupt() {
        invalidateScenes()
    }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        disconnect()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        disconnect()
        super.onDestroy()
    }

    private fun invalidateScenes() {
        sceneExpiryHandler.removeCallbacks(sceneExpiryRunnable)
        sceneRevision.updateAndGet { current -> if (current == Long.MAX_VALUE) 1 else current + 1 }
        scenes.clear()
    }

    private fun scheduleSceneExpiry() {
        sceneExpiryHandler.removeCallbacks(sceneExpiryRunnable)
        scenes.expireAndNextDelayMillis()?.let { delay ->
            sceneExpiryHandler.postDelayed(sceneExpiryRunnable, delay)
        }
    }

    private fun disconnect() {
        invalidateScenes()
        val suspended = AccessibilityServiceStartupFact.isSuspended(this)
        graph().run { if (accessibilityService === this@DroidBridgeAccessibilityService) accessibilityService = null }
        val generation = componentGeneration.incrementAndGet()
        if (registered) {
            graph().androidExecutionRegistry.register(
                CapabilityRegistration(
                    key = ACCESSIBILITY_KEY,
                    state = RegisteredCapabilityState.Unavailable,
                    reason = if (suspended) AccessibilityServiceStartupFact.SUSPENDED_REASON else "SERVICE_DISCONNECTED",
                    sourceGeneration = generation,
                ),
            )
        }
        registered = false
    }

    private fun graph() = (application as DroidBridgeApplication).requireRuntimeGraph()

    private companion object {
        const val ACCESSIBILITY_KEY = "visual.accessibility"
        val SCENE_EVENTS = setOf(
            AccessibilityEvent.TYPE_WINDOWS_CHANGED,
            AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED,
            AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED,
            AccessibilityEvent.TYPE_VIEW_SCROLLED,
            AccessibilityEvent.TYPE_VIEW_FOCUSED,
        )
    }
}

private class AccessibilityVisualAdapter(
    private val service: AccessibilityService,
    private val componentGeneration: Long,
    private val sceneRevision: AtomicLong,
    private val scenes: AccessibilitySceneStore<ObservedNode>,
    private val display: VisualDisplayTracker,
    private val encoder: VisualImageEncoder,
    private val validatesFence: (String, Long, String) -> Boolean,
    private val onSceneStored: () -> Unit,
) : AndroidExecutionBridge {
    override suspend fun execute(request: AndroidExecutionRequest): AndroidExecutionResult {
        if (!validatesFence(request.runtimeEpoch, request.hostGeneration, request.runtimeInstanceId)) {
            throw AndroidExecutionException("STALE_AUTHORITY")
        }
        if (request.payload.size > 1_048_576 || request.descriptors.isNotEmpty()) {
            throw AndroidExecutionException("INVALID_ARGUMENT")
        }
        return when (request.primitive) {
            AndroidPrimitive.AccessibilityObserve -> observe(request)
            AndroidPrimitive.AccessibilityNodeAction -> nodeAction(request, textAction = false)
            AndroidPrimitive.AccessibilityText -> text(request)
            AndroidPrimitive.AccessibilityGesture -> gesture(request)
            AndroidPrimitive.AccessibilityKey -> key(request)
            else -> throw AndroidExecutionException("UNSUPPORTED")
        }
    }

    private suspend fun observe(request: AndroidExecutionRequest): AndroidExecutionResult {
        val input = request.payloadObject()
        return when (input["operation"]?.jsonPrimitive?.contentOrNull) {
            "hierarchy" -> hierarchy(input)
            "screenshot" -> screenshot(input)
            else -> throw AndroidExecutionException("INVALID_ARGUMENT")
        }
    }

    private suspend fun hierarchy(input: JsonObject): AndroidExecutionResult =
        withTimeout(HIERARCHY_TIMEOUT_MS) {
            withContext(Dispatchers.Main.immediate) {
                if (input.keys != HIERARCHY_KEYS) throw AndroidExecutionException("INVALID_ARGUMENT")
                val observationId = input.requiredString("observation_id")
                val maxNodes = input.requiredInt("max_nodes").takeIf { it in 1..5_000 }
                    ?: throw AndroidExecutionException("INVALID_ARGUMENT")
                val admitted = input.expectedDisplay()
                val current = display.snapshot()
                if (admitted != current) throw AndroidExecutionException("STALE_AUTHORITY")
                val root = activeRoot()
                    ?: throw AndroidExecutionException("CAPABILITY_UNAVAILABLE")
                val hierarchy = readHierarchy(
                    root,
                    SystemClock.elapsedRealtime() + HIERARCHY_TIMEOUT_MS,
                )
                var handlesTransferred = false
                try {
                    val revision = sceneRevision.get()
                    if (display.snapshot() != current) {
                        throw AndroidExecutionException("STALE_AUTHORITY")
                    }
                    val proof = AccessibilitySceneProof(
                        componentGeneration = componentGeneration,
                        windowId = hierarchy.windowId,
                        sceneRevision = revision,
                        display = current,
                        hierarchySha256 = hierarchy.sha256,
                    )
                    val selected = hierarchy.nodes.take(maxNodes)
                    val handles = linkedMapOf<String, ObservedNode>()
                    val publicNodes = buildJsonArray {
                        selected.forEachIndexed { index, node ->
                            val nodeRef = "$observationId/$index"
                            handles[nodeRef] = ObservedNode(node.handle, node.facts.identity())
                            add(node.publicJson(nodeRef))
                        }
                    }
                    scenes.put(observationId, proof, handles)
                    handlesTransferred = true
                    hierarchy.nodes.drop(maxNodes).forEach { node ->
                        runCatching { node.handle.recycle() }
                    }
                    onSceneStored()
                    AndroidExecutionResult(
                        buildJsonObject {
                            put("display", current.geometryJson())
                            put("display_generation", current.generation)
                            root.packageName?.toString()?.boundedUtf8()?.let { packageName ->
                                put("foreground", buildJsonObject { put("package", packageName) })
                            }
                            put("nodes", publicNodes)
                            put("truncated", hierarchy.truncated || hierarchy.nodes.size > maxNodes)
                            put("component_generation", componentGeneration)
                            put("window_id", hierarchy.windowId)
                            put("scene_revision", revision)
                            put("hierarchy_sha256", hierarchy.sha256)
                        }.toString().encodeToByteArray(),
                    )
                } finally {
                    if (!handlesTransferred) {
                        hierarchy.nodes.forEach { node -> runCatching { node.handle.recycle() } }
                    }
                }
            }
        }

    private suspend fun screenshot(input: JsonObject): AndroidExecutionResult {
        if (input.keys != SCREENSHOT_KEYS) throw AndroidExecutionException("INVALID_ARGUMENT")
        val admitted = input.expectedDisplay()
        val before = display.snapshot()
        if (admitted != before) throw AndroidExecutionException("STALE_AUTHORITY")
        val screenshot = withTimeout(SCREENSHOT_TIMEOUT_MS) { takeScreenshot() }
        val buffer = screenshot.hardwareBuffer
        val wrapped = Bitmap.wrapHardwareBuffer(buffer, screenshot.colorSpace)
        if (wrapped == null) {
            buffer.close()
            throw AndroidExecutionException("IO_ERROR")
        }
        val software = try {
            runCatching { wrapped.copy(Bitmap.Config.ARGB_8888, false) }.getOrNull()
        } finally {
            wrapped.recycle()
        }
        if (software == null) {
            buffer.close()
            throw AndroidExecutionException("IO_ERROR")
        }
        return try {
            val captured = display.snapshot()
            if (captured != admitted || software.width != admitted.width || software.height != admitted.height) {
                throw AndroidExecutionException("STALE_AUTHORITY")
            }
            val encoded = encoder.encodeAuto(software)
            try {
                val completed = display.snapshot()
                if (completed != admitted || encoded.width != admitted.width || encoded.height != admitted.height) {
                    throw AndroidExecutionException("STALE_AUTHORITY")
                }
                encoded.transfer(admitted)
            } catch (error: Throwable) {
                encoded.discard()
                throw error
            }
        } finally {
            software.recycle()
            buffer.close()
        }
    }

    private suspend fun nodeAction(
        request: AndroidExecutionRequest,
        textAction: Boolean,
    ): AndroidExecutionResult {
        val deadline = SystemClock.elapsedRealtime() + ACTION_TIMEOUT_MS
        return withTimeout(ACTION_TIMEOUT_MS) {
            withContext(Dispatchers.Main.immediate) {
            val input = request.payloadObject()
            if (input.keys != NODE_ACTION_KEYS) {
                throw AndroidExecutionException("INVALID_ARGUMENT")
            }
            val operation = input.requiredString("operation")
            val nodeRef = input.requiredString("node_ref")
            val observationId = input.requiredString("observation_id")
            val proof = input.sceneProof()
            val observed = scenes.exact(observationId, nodeRef, proof) ?: throw stale(STALE_EXPIRED)
            validateNode(observed, proof)
            val handle = observed.handle
            val delivered = when {
                textAction || operation == "text" -> {
                    if (!handle.isEditable) throw AndroidExecutionException("UNSUPPORTED")
                    val text = input.requiredString("text")
                    handle.performAction(
                        AccessibilityNodeInfo.ACTION_SET_TEXT,
                        Bundle().apply {
                            putCharSequence(
                                AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,
                                text,
                            )
                        },
                    )
                }
                operation == "tap" -> handle.performAction(AccessibilityNodeInfo.ACTION_CLICK)
                operation == "long_press" -> handle.performAction(AccessibilityNodeInfo.ACTION_LONG_CLICK)
                else -> throw AndroidExecutionException("INVALID_ARGUMENT")
            }
            if (!delivered) throw AndroidExecutionException("IO_ERROR")
            deliveredResult()
        }
    }
    }

    private suspend fun text(request: AndroidExecutionRequest): AndroidExecutionResult {
        val input = request.payloadObject()
        return if (input["operation"]?.jsonPrimitive?.contentOrNull == "focused") {
            if (input.keys - "expected_package" != setOf("operation", "text")) {
                throw AndroidExecutionException("INVALID_ARGUMENT")
            }
            val expectedPackage = input["expected_package"]?.takeUnless { it is JsonNull }
                ?.jsonPrimitive?.contentOrNull
            withTimeout(ACTION_TIMEOUT_MS) {
                withContext(Dispatchers.Main.immediate) {
                    val root = activeRoot()
                        ?: throw AndroidExecutionException("CAPABILITY_UNAVAILABLE")
                    try {
                        if (expectedPackage != null && root.packageName?.toString() != expectedPackage) {
                            throw stale("visual window changed")
                        }
                        val focused = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                            ?: throw AndroidExecutionException("CAPABILITY_UNAVAILABLE")
                        try {
                            val delivered = focused.performAction(
                                AccessibilityNodeInfo.ACTION_SET_TEXT,
                                Bundle().apply {
                                    putCharSequence(
                                        AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,
                                        input.requiredString("text"),
                                    )
                                },
                            )
                            if (!delivered) throw AndroidExecutionException("IO_ERROR")
                            deliveredResult()
                        } finally {
                            focused.recycle()
                        }
                    } finally {
                        root.recycle()
                    }
                }
            }
        } else {
            nodeAction(request, textAction = true)
        }
    }

    private suspend fun key(request: AndroidExecutionRequest): AndroidExecutionResult {
        val input = request.payloadObject()
        if (input.keys != KEY_KEYS) throw AndroidExecutionException("INVALID_ARGUMENT")
        val action = GLOBAL_KEYS[input.requiredInt("key_code")]
            .takeIf { input.requiredInt("meta_state") == 0 }
            ?: throw AndroidExecutionException("UNSUPPORTED", reason = KEY_NEEDS_SHELL)
        val expectedPackage = input.getValue("expected_package").takeUnless { it is JsonNull }
            ?.jsonPrimitive?.contentOrNull
        return withTimeout(ACTION_TIMEOUT_MS) {
            withContext(Dispatchers.Main.immediate) {
                if (expectedPackage != null) {
                    val root = activeRoot() ?: throw AndroidExecutionException("CAPABILITY_UNAVAILABLE")
                    val foreground = root.packageName?.toString()
                    root.recycle()
                    if (foreground != expectedPackage) throw stale(STALE_WINDOW)
                }
                if (!service.performGlobalAction(action)) throw AndroidExecutionException("IO_ERROR")
                deliveredResult()
            }
        }
    }

    private suspend fun gesture(request: AndroidExecutionRequest): AndroidExecutionResult {
        val input = request.payloadObject()
        if (input.keys != GESTURE_KEYS) throw AndroidExecutionException("INVALID_ARGUMENT")
        val admitted = input.expectedDisplay()
        val observationId = input.requiredString("observation_id")
        val proof = input.sceneProof()
        val target = input["target"]?.takeUnless { it is JsonNull }?.let(::gestureTarget)
        val touch = input["input"] as? JsonObject ?: throw AndroidExecutionException("INVALID_ARGUMENT")
        val strokes = strokes(touch, admitted)
        val aim = if (touch.requiredString("operation") in AREA_GESTURES) null else strokes.first().first().start
        val timeout = strokes.sumOf { together -> together.maxOf { it.startMs + it.durationMs } } + ACTION_TIMEOUT_MS
        return withTimeout(timeout) {
            withContext(Dispatchers.Main.immediate) {
                val deadline = SystemClock.elapsedRealtime() + ACTION_TIMEOUT_MS
                if (display.snapshot() != admitted) throw stale(STALE_DISPLAY)
                if (!scenes.matches(observationId, proof)) throw stale(STALE_EXPIRED)
                if (target == null) {
                    if (!validateScene(proof, deadline)) throw stale(STALE_SCENE)
                } else {
                    validateTarget(target, aim, proof, deadline)
                }
                dispatchGestures(strokes)
                deliveredResult()
            }
        }
    }

    /** The node is still in the observed window, still shown, and still what the caller saw. */
    private fun validateNode(observed: ObservedNode, proof: AccessibilitySceneProof) {
        if (proof.componentGeneration != componentGeneration || proof.sceneRevision != sceneRevision.get()) {
            throw stale(STALE_EXPIRED)
        }
        if (proof.display != display.snapshot()) throw stale(STALE_DISPLAY)
        val front = activeRoot()?.let { root -> try { root.windowId } finally { root.recycle() } }
        if (front != proof.windowId) throw stale(STALE_WINDOW)
        val handle = observed.handle
        if (!handle.refresh() || handle.windowId != proof.windowId || !handle.isVisibleToUser ||
            nodeFacts(handle).identity() != observed.identity
        ) {
            throw stale(STALE_TARGET)
        }
    }

    /**
     * The window's App and, for a tap or press, the node under the point are what the caller
     * observed. The node is the last one, among the same leading nodes the observation kept, whose
     * bounds contain the point: the rule the Runtime used to name the target.
     */
    private fun validateTarget(
        target: GestureTarget,
        aim: PointF?,
        proof: AccessibilitySceneProof,
        deadline: Long,
    ) {
        if (proof.componentGeneration != componentGeneration || proof.sceneRevision != sceneRevision.get()) {
            throw stale(STALE_EXPIRED)
        }
        val root = activeRoot() ?: throw stale(STALE_WINDOW)
        try {
            if (root.packageName?.toString()?.boundedUtf8() != target.packageName) throw stale(STALE_WINDOW)
            if (aim == null) return
            val fresh = readHierarchy(root, deadline)
            try {
                val under = fresh.nodes.take(target.maxNodes).lastOrNull { node ->
                    val bounds = node.facts.getValue("bounds").jsonObject
                    bounds.requiredInt("left") <= aim.x && aim.x < bounds.requiredInt("right") &&
                        bounds.requiredInt("top") <= aim.y && aim.y < bounds.requiredInt("bottom")
                }
                if (under?.facts?.identity() != target.node) throw stale(STALE_TARGET)
            } finally {
                fresh.nodes.forEach { node -> runCatching { node.handle.recycle() } }
            }
        } finally {
            root.recycle()
        }
    }

    private fun validateScene(proof: AccessibilitySceneProof, deadline: Long): Boolean {
        if (proof.componentGeneration != componentGeneration ||
            proof.sceneRevision != sceneRevision.get() ||
            proof.display != display.snapshot()
        ) {
            return false
        }
        val root = activeRoot() ?: return false
        val fresh = readHierarchy(root, deadline)
        return try {
            fresh.windowId == proof.windowId && fresh.sha256 == proof.hierarchySha256
        } finally {
            fresh.nodes.forEach { node -> runCatching { node.handle.recycle() } }
        }
    }

    /** Dispatches one group of strokes after the other; the one stroke of a group goes on in the next. */
    private suspend fun dispatchGestures(groups: List<List<Stroke>>) {
        var held: GestureDescription.StrokeDescription? = null
        groups.forEachIndexed { index, group ->
            val goesOn = index < groups.lastIndex
            val strokes = group.map { stroke ->
                held?.continueStroke(stroke.path, stroke.startMs, stroke.durationMs, goesOn)
                    ?: GestureDescription.StrokeDescription(stroke.path, stroke.startMs, stroke.durationMs, goesOn)
            }
            val started = SystemClock.elapsedRealtime()
            dispatchGesture(strokes)
            if (goesOn) {
                held = strokes.single()
                // A finger that rests sends nothing, so Android reports its stroke as completed at once.
                delay(started + held.duration - SystemClock.elapsedRealtime())
            }
        }
    }

    private suspend fun dispatchGesture(strokes: List<GestureDescription.StrokeDescription>) {
        suspendCancellableCoroutine { continuation ->
            val gesture = GestureDescription.Builder().apply { strokes.forEach(::addStroke) }.build()
            val accepted = service.dispatchGesture(
                gesture,
                object : AccessibilityService.GestureResultCallback() {
                    override fun onCompleted(gestureDescription: GestureDescription?) {
                        if (continuation.isActive) continuation.resume(Unit)
                    }

                    override fun onCancelled(gestureDescription: GestureDescription?) {
                        if (continuation.isActive) {
                            continuation.resumeWithException(AndroidExecutionException("IO_ERROR"))
                        }
                    }
                },
                null,
            )
            if (!accepted && continuation.isActive) {
                continuation.resumeWithException(AndroidExecutionException("IO_ERROR"))
            }
        }
    }

    private fun readHierarchy(root: AccessibilityNodeInfo, deadline: Long): CollectedHierarchy = try {
        collectHierarchy(root, deadline)
    } catch (_: HierarchyTimeout) {
        throw AndroidExecutionException("TIMEOUT")
    }

    private fun activeRoot(): AccessibilityNodeInfo? {
        service.rootInActiveWindow?.let { return it }
        val windows = service.windows
        return try {
            windows.firstOrNull { it.isActive }?.root
                ?: windows.firstOrNull { it.isFocused }?.root
        } finally {
            windows.forEach { window -> runCatching { window.recycle() } }
        }
    }

    private suspend fun takeScreenshot(): AccessibilityService.ScreenshotResult =
        suspendCancellableCoroutine { continuation ->
            service.takeScreenshot(
                Display.DEFAULT_DISPLAY,
                service.mainExecutor,
                object : AccessibilityService.TakeScreenshotCallback {
                    override fun onSuccess(screenshot: AccessibilityService.ScreenshotResult) {
                        continuation.resume(screenshot) { _, result, _ -> result.hardwareBuffer.close() }
                    }

                    override fun onFailure(errorCode: Int) {
                        if (continuation.isActive) {
                            continuation.resumeWithException(
                                AndroidExecutionException(
                                    if (errorCode == AccessibilityService.ERROR_TAKE_SCREENSHOT_INTERVAL_TIME_SHORT) {
                                        "RESOURCE_LIMIT"
                                    } else {
                                        "CAPABILITY_UNAVAILABLE"
                                    },
                                ),
                            )
                        }
                    }
                },
            )
        }

    private companion object {
        const val HIERARCHY_TIMEOUT_MS = 5_000L
        const val SCREENSHOT_TIMEOUT_MS = 10_000L
        const val ACTION_TIMEOUT_MS = 5_000L
        val HIERARCHY_KEYS = setOf(
            "operation", "observation_id", "max_nodes", "display", "display_generation",
        )
        val SCREENSHOT_KEYS = setOf("operation", "display", "display_generation")
        val NODE_ACTION_KEYS = setOf(
            "observation_id", "node_ref", "operation", "text", "display",
            "display_generation", "proof",
        )
        val KEY_KEYS = setOf("key_code", "meta_state", "expected_package")
        val GLOBAL_KEYS = mapOf(
            KeyEvent.KEYCODE_BACK to AccessibilityService.GLOBAL_ACTION_BACK,
            KeyEvent.KEYCODE_HOME to AccessibilityService.GLOBAL_ACTION_HOME,
            KeyEvent.KEYCODE_APP_SWITCH to AccessibilityService.GLOBAL_ACTION_RECENTS,
            KeyEvent.KEYCODE_DPAD_UP to AccessibilityService.GLOBAL_ACTION_DPAD_UP,
            KeyEvent.KEYCODE_DPAD_DOWN to AccessibilityService.GLOBAL_ACTION_DPAD_DOWN,
            KeyEvent.KEYCODE_DPAD_LEFT to AccessibilityService.GLOBAL_ACTION_DPAD_LEFT,
            KeyEvent.KEYCODE_DPAD_RIGHT to AccessibilityService.GLOBAL_ACTION_DPAD_RIGHT,
            KeyEvent.KEYCODE_DPAD_CENTER to AccessibilityService.GLOBAL_ACTION_DPAD_CENTER,
        )
        const val KEY_NEEDS_SHELL =
            "without Shizuku only Back (4), Home (3), Recents (187) and the D-pad (19 to 23) can be pressed, without meta_state"
        val AREA_GESTURES = setOf("swipe", "two_fingers")
        val GESTURE_KEYS = setOf(
            "observation_id", "input", "display", "display_generation", "proof", "target",
        )
    }
}

/** A node of an observation, with the identity its caller was shown. */
internal data class ObservedNode(
    val handle: AccessibilityNodeInfo,
    val identity: JsonObject,
)

/** One finger along [points], from [startMs] after its group began. */
private class Stroke(private val points: List<PointF>, val startMs: Long, val durationMs: Long) {
    val start get() = points.first()
    val path
        get() = Path().apply {
            moveTo(start.x, start.y)
            points.drop(1).forEach { lineTo(it.x, it.y) }
        }
}

/** What `ScreenInput` injects for the same input, as strokes; the groups follow one another. */
private fun strokes(input: JsonObject, display: VisualDisplaySnapshot): List<List<Stroke>> {
    fun point(x: String, y: String): PointF {
        requirePoint(display, input.requiredInt(x), input.requiredInt(y))
        return PointF(input.requiredInt(x).toFloat(), input.requiredInt(y).toFloat())
    }
    fun moveMs() = input.requiredInt("duration_ms").takeIf { it in 1..10_000 }?.toLong()
        ?: throw AndroidExecutionException("INVALID_ARGUMENT")
    return when (input.requiredString("operation")) {
        "tap" -> listOf(listOf(Stroke(listOf(point("x", "y")), 0, ScreenInput.TAP_MS)))
        "long_press" -> listOf(listOf(Stroke(listOf(point("x", "y")), 0, ScreenInput.LONG_PRESS_MS)))
        "multi_tap" -> {
            val count = input.requiredInt("count")
            if (count !in 2..GestureDescription.getMaxStrokeCount()) throw AndroidExecutionException("INVALID_ARGUMENT")
            listOf(
                List(count) { tap ->
                    Stroke(listOf(point("x", "y")), tap * (ScreenInput.TAP_MS + ScreenInput.TAP_GAP_MS), ScreenInput.TAP_MS)
                },
            )
        }
        "swipe" -> listOf(listOf(Stroke(listOf(point("from_x", "from_y"), point("to_x", "to_y")), 0, moveMs())))
        "drag" -> {
            val from = point("from_x", "from_y")
            val to = point("to_x", "to_y")
            listOf(
                listOf(Stroke(listOf(from), 0, ScreenInput.LONG_PRESS_MS)),
                listOf(Stroke(listOf(from, to), 0, moveMs())),
                listOf(Stroke(listOf(to), 0, ScreenInput.DROP_HOLD_MS)),
            )
        }
        "two_fingers" -> {
            val path = TwoFingerPath(input)
            val places = List(PATH_POINTS + 1) { path.at(it.toFloat() / PATH_POINTS) }
            listOf(List(2) { finger -> Stroke(places.map { it[finger] }, 0, moveMs()) })
        }
        else -> throw AndroidExecutionException("INVALID_ARGUMENT")
    }
}

private const val PATH_POINTS = 32

/** The target the Runtime named for a gesture from the caller's observation. */
private data class GestureTarget(
    val maxNodes: Int,
    val packageName: String?,
    val node: JsonObject?,
)

private fun gestureTarget(value: JsonElement): GestureTarget {
    val target = value as? JsonObject ?: throw AndroidExecutionException("INVALID_ARGUMENT")
    if (target.keys != setOf("max_nodes", "package", "node")) throw AndroidExecutionException("INVALID_ARGUMENT")
    val node = target.getValue("node").takeUnless { it is JsonNull }?.let { node ->
        (node as? JsonObject)?.takeIf { it.keys.isNotEmpty() && IDENTITY_KEYS.containsAll(it.keys) }
            ?: throw AndroidExecutionException("INVALID_ARGUMENT")
    }
    return GestureTarget(
        maxNodes = target.requiredInt("max_nodes").takeIf { it in 1..5_000 }
            ?: throw AndroidExecutionException("INVALID_ARGUMENT"),
        packageName = target.getValue("package").takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull,
        node = node,
    )
}

private const val STALE_DISPLAY = "visual display changed"
private const val STALE_WINDOW = "visual window changed"
private const val STALE_TARGET = "visual target changed"
private const val STALE_SCENE = "visual scene changed"
private const val STALE_EXPIRED = "visual reference expired"

private fun stale(reason: String) = AndroidExecutionException("STALE_REFERENCE", reason = reason)

private fun JsonObject.expectedDisplay(): VisualDisplaySnapshot {
    val geometry = get("display")?.jsonObject ?: throw AndroidExecutionException("INVALID_ARGUMENT")
    if (geometry.keys != setOf("width", "height", "rotation", "density_dpi")) {
        throw AndroidExecutionException("INVALID_ARGUMENT")
    }
    val snapshot = VisualDisplaySnapshot(
        width = geometry.requiredInt("width"),
        height = geometry.requiredInt("height"),
        rotation = geometry.requiredInt("rotation"),
        densityDpi = geometry.requiredInt("density_dpi"),
        generation = get("display_generation")?.jsonPrimitive?.longOrNull
            ?: throw AndroidExecutionException("INVALID_ARGUMENT"),
    )
    if (snapshot.width !in 1..16_384 || snapshot.height !in 1..16_384 ||
        snapshot.rotation !in setOf(0, 90, 180, 270) || snapshot.densityDpi <= 0 ||
        snapshot.generation <= 0
    ) {
        throw AndroidExecutionException("INVALID_ARGUMENT")
    }
    return snapshot
}

private fun JsonObject.sceneProof(): AccessibilitySceneProof {
    val proof = get("proof")?.jsonObject ?: throw AndroidExecutionException("INVALID_ARGUMENT")
    if (proof.keys != setOf(
            "component_generation", "window_id", "scene_revision", "hierarchy_sha256",
        )
    ) {
        throw AndroidExecutionException("INVALID_ARGUMENT")
    }
    val admitted = expectedDisplay()
    return AccessibilitySceneProof(
        componentGeneration = proof["component_generation"]?.jsonPrimitive?.longOrNull
            ?: throw AndroidExecutionException("INVALID_ARGUMENT"),
        windowId = proof.requiredInt("window_id"),
        sceneRevision = proof["scene_revision"]?.jsonPrimitive?.longOrNull
            ?: throw AndroidExecutionException("INVALID_ARGUMENT"),
        display = admitted,
        hierarchySha256 = proof.requiredString("hierarchy_sha256"),
    )
}

private fun requirePoint(display: VisualDisplaySnapshot, x: Int, y: Int) {
    if (x !in 0 until display.width || y !in 0 until display.height) {
        throw AndroidExecutionException("INVALID_ARGUMENT")
    }
}

private fun AndroidExecutionRequest.payloadObject(): JsonObject = runCatching {
    Json.parseToJsonElement(payload.decodeToString(throwOnInvalidSequence = true)).jsonObject
}.getOrElse { throw AndroidExecutionException("INVALID_ARGUMENT") }

private fun JsonObject.requiredString(key: String): String =
    get(key)?.jsonPrimitive?.contentOrNull ?: throw AndroidExecutionException("INVALID_ARGUMENT")

private fun JsonObject.requiredInt(key: String): Int =
    get(key)?.jsonPrimitive?.intOrNull ?: throw AndroidExecutionException("INVALID_ARGUMENT")

private fun deliveredResult() = AndroidExecutionResult("{\"delivered\":true}".encodeToByteArray())
