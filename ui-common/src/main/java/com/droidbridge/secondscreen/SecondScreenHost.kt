@file:SuppressLint("PrivateApi", "DiscouragedPrivateApi", "BlockedPrivateApi")

package com.droidbridge.secondscreen

import android.accessibilityservice.AccessibilityServiceInfo
import android.annotation.SuppressLint
import android.app.ActivityManager
import android.app.UiAutomation
import android.content.AttributionSource
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.graphics.Point
import android.hardware.HardwareBuffer
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.Image
import android.media.ImageReader
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.os.SystemClock
import android.util.DisplayMetrics
import android.util.Log
import android.view.Display
import android.view.accessibility.AccessibilityNodeInfo
import com.droidbridge.secondscreen.ScreenInput.Companion.STOPPED_BY_USER
import java.io.ByteArrayOutputStream
import java.lang.reflect.InvocationTargetException
import java.util.concurrent.TimeUnit
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

/** The step was not carried out; [reason] is the token the Runtime turns into guidance for the agent. */
class SecondScreenReply(val facts: JsonObject, val image: ByteArray? = null)

/** Whether an app may be shown on the second screen, given where its task is now. */
object SecondScreenPolicy {
    data class Task(val id: Int, val packageNames: Set<String>, val displayId: Int, val visible: Boolean)

    sealed interface Opening {
        data class Allow(val borrowed: Boolean) : Opening
        data class Refuse(val reason: String) : Opening
    }

    /**
     * Android keeps one task per ordinary app, so opening one that is open in the background takes
     * that task here until this screen closes. [handedOver]: the user has this app in the middle of
     * the agent's work, and [borrow] goes on with that work even while it is still in front.
     */
    fun opening(
        packageName: String,
        borrow: Boolean,
        tasks: List<Task>,
        secondDisplayId: Int?,
        handedOver: Boolean,
    ): Opening {
        val elsewhere = tasks.filter { packageName in it.packageNames && it.displayId != secondDisplayId }
        return when {
            elsewhere.isEmpty() -> Opening.Allow(borrowed = false)
            handedOver && !borrow -> Opening.Refuse("WITH_USER")
            elsewhere.any { it.visible } && !handedOver -> Opening.Refuse("APP_IN_USE")
            else -> Opening.Allow(borrowed = true)
        }
    }

    /** The packages of the launcher [icons], package and label each, that the phone shows under [name]. */
    fun packagesNamed(name: String, icons: List<Pair<String, String>>): Set<String> =
        icons.filter { (_, label) -> label.trim().equals(name.trim(), ignoreCase = true) }
            .mapTo(mutableSetOf()) { (packageName, _) -> packageName }

    /**
     * Whether a screen the agent left open ends. [idleMs] leaves out the time the agent could only
     * wait, for the user or for the phone's screen; [unusedMs] is all the time since its last step.
     */
    fun expired(idleMs: Long, unusedMs: Long): Boolean = idleMs >= IDLE_LIMIT_MS || unusedMs >= UNUSED_LIMIT_MS

    /**
     * Whether a stop pressed [sinceMs] ago still ends the turn of the agent that calls now. The
     * Runtime keeps the same time for the stop on the main screen (`user_stop.rs`).
     */
    fun stopStands(sinceMs: Long): Boolean = sinceMs < STOP_LIMIT_MS

    /**
     * Whether the user's window goes for now, [sinceMs] after the agent's last step. The sign on the
     * main screen goes as soon (`user_stop.rs`).
     */
    fun rests(sinceMs: Long): Boolean = sinceMs >= REST_MS

    private const val REST_MS = 10_000L
    private const val STOP_LIMIT_MS = 30_000L
    private const val IDLE_LIMIT_MS = 2 * 60 * 1_000L
    private const val UNUSED_LIMIT_MS = 30 * 60 * 1_000L
}

/**
 * The second screen: a virtual display apps run on while the user keeps the main screen. It lives in
 * a process with the shell's or root's identity, which creating it, starting apps on it and injecting
 * its input need. Every input here names this display, so none can reach the main screen.
 */
class SecondScreenHost(base: Context) {
    private class ShellContext(base: Context) : ContextWrapper(base) {
        override fun getPackageName() = SHELL_PACKAGE
        override fun getOpPackageName() = SHELL_PACKAGE
        override fun getApplicationContext(): Context = this
        override fun getAttributionSource(): AttributionSource =
            AttributionSource.Builder(Process.myUid()).setPackageName(SHELL_PACKAGE).build()
    }

    /** [closes]: the user does the last step, so their Done closes the app instead of bringing it back. */
    private class Lent(
        val taskId: Int,
        val app: String,
        val packageNames: Set<String>,
        val message: String?,
        val closes: Boolean,
    )

    private class Session(
        val generation: Long,
        val width: Int,
        val height: Int,
        val densityDpi: Int,
        val reader: ImageReader,
        val frameThread: HandlerThread,
    ) {
        lateinit var display: VirtualDisplay
        val displayId: Int get() = display.display.displayId

        /** Tasks taken from the main screen; they go back when the second screen closes. */
        val borrowed = linkedSetOf<Int>()

        /** Tasks opened here. One the user was lent in between still closes with this screen. */
        val opened = mutableSetOf<Int>()

        /** Set while the user has the app an agent handed them; it comes back when they are done. */
        var lent: Lent? = null

        /** How many times an agent has opened an app here: what follows from one belongs to it. */
        var openings = 0L

        /** The task that was in front here last. */
        var front: Int? = null

        /** The user gave the app back, and no agent has used it since. */
        var returned = false

        /** Without a surface the display is off, and the apps left on it are stopped. */
        var dark = false
        private var latest: Image? = null
        private var frames = 0L
        private var lastFrameAt = 0L

        @Synchronized
        fun accept(image: Image) {
            latest?.close()
            latest = image
            frames++
            lastFrameAt = SystemClock.uptimeMillis()
        }

        @Synchronized
        fun frames(): Long = frames

        @Synchronized
        fun quietFor(): Long = SystemClock.uptimeMillis() - lastFrameAt

        @Synchronized
        fun shared(afterFrame: Long): Pair<Long, HardwareBuffer?> =
            frames to latest?.takeIf { frames != afterFrame }?.hardwareBuffer

        @Synchronized
        fun jpeg(): ByteArray? {
            val image = latest ?: return null
            val bitmap = checkNotNull(image.rgbaBitmap(width))
            return ByteArrayOutputStream().use { output ->
                check(bitmap.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, output))
                output.toByteArray()
            }
        }

        fun release() {
            display.release()
            frameThread.quitSafely()
            synchronized(this) {
                latest?.close()
                latest = null
            }
            reader.close()
        }
    }

    private val context = ShellContext(base)
    private val activityManager = context.getSystemService(ActivityManager::class.java)
    private val powerManager = context.getSystemService(PowerManager::class.java)
    private val packageManager = base.packageManager

    /** Null on a phone that lacks one of them, which therefore has no second screen. */
    private val displayFlags: Int? = Android13SecondScreen.flags(REQUIRED_FLAGS).fold(0 as Int?) { all, name ->
        val field = runCatching { DisplayManager::class.java.getField("VIRTUAL_DISPLAY_FLAG_$name") }.getOrNull()
        if (all == null || field == null) null else all or field.getInt(null)
    }

    @Volatile
    private var session: Session? = null

    /** Set before the lock is taken, so a step in progress gives way to the user at once. */
    @Volatile
    private var stopping = false
    private var stoppedAt: Long? = null
    private var finishedByUser = false

    /** The app the user kept by moving it to the main screen themselves, and when. */
    private var taken: Pair<String, Long>? = null

    /** Who took the latest step, when their approval has a name. */
    private var agent: String? = null

    /** Orders the answers, which can reach the window in another order than they were given. */
    private var answers = 0L
    private var lastUseAt = SystemClock.elapsedRealtime()
    private var idleSince = lastUseAt

    fun execute(request: JsonObject): SecondScreenReply {
        val operation = request.string("operation")
        if (operation == "stop") stopping = true
        return synchronized(this) {
            if (operation == "stop") stopping = false
            if (displayFlags == null) return@synchronized facts { put("refused", "NOT_SUPPORTED") }
            if (operation !in UNSTOPPED_OPERATIONS && (stopping || stoppedAt != null && session != null)) {
                return@synchronized facts { put("refused", STOPPED_BY_USER) }
            }
            if (operation != "status") {
                lastUseAt = SystemClock.elapsedRealtime()
                idleSince = lastUseAt
            }
            val before = agent
            if (operation != "status" && operation !in WINDOW_OPERATIONS) {
                session?.returned = false
                agent = request["agent"]?.jsonPrimitive?.contentOrNull
            }
            // A stop is for the agent, whatever the user has done with its app.
            if (operation != "stop") session?.let(::settle)
            try {
                perform(operation, request)
            } catch (error: ScreenRefusal) {
                // One that was refused has done nothing here, so the other is still at work.
                agent = before
                facts { put("refused", error.reason) }
            } finally {
                session?.let(::settle)
                // The time counts from the end of a step, which can be long.
                if (operation != "status") {
                    lastUseAt = SystemClock.elapsedRealtime()
                    idleSince = lastUseAt
                }
            }
        }
    }

    private fun perform(operation: String, request: JsonObject): SecondScreenReply = when (operation) {
        "open" -> open(request.string("package_name"), request.boolean("borrow"))
        "status" -> facts {
            val current = session
            if (current != null && userTurn(current) == null &&
                SecondScreenPolicy.rests(SystemClock.elapsedRealtime() - lastUseAt)
            ) {
                put("resting", true)
            }
        }
        "hand_over" -> handOver(request.string("then"), request["message"]?.jsonPrimitive?.contentOrNull)
        "take" -> {
            val current = requireSession()
            // One the agent has handed over meanwhile comes with a request, which stands.
            if (userTurn(current) == null) {
                // The app the user pressed under, whatever an agent has opened over it since.
                val seen = request["task_id"]?.jsonPrimitive?.longOrNull
                keep(lend(current, message = null, closes = false, seen).app)
            }
            facts {}
        }
        "done" -> {
            val current = requireSession()
            val closes = current.lent?.closes == true
            takeBack(current)
            if (closes) {
                close()
                finishedByUser = true
            }
            facts {}
        }
        "close" -> {
            val left = session?.let(::takenByUser)?.app ?: takenApp()
            close()
            stoppedAt = null
            finishedByUser = false
            taken = null
            facts { left?.let { put("main_screen_app", it) } }
        }
        "stop" -> {
            if (session != null) {
                // First, so that a screen that cannot close yet is no longer the agent's either.
                stoppedAt = SystemClock.elapsedRealtime()
                finishedByUser = false
                close()
            }
            facts {}
        }
        "take_stop" -> {
            // A screen that could not close when the user stopped it goes first.
            if (stoppedAt != null) close()
            stoppedAt = null
            facts {}
        }
        "observe" -> observe(
            request.boolean("include_image"), request.int("max_nodes"), request.boolean("settle"),
        )
        "tap", "long_press", "multi_tap", "swipe", "drag", "two_fingers", "key" -> input(request) {
            ScreenInput(it.displayId) { stopping }.perform(request)
        }
        "text" -> input(request) { text(it, request.string("text"), request["target"] as? JsonObject) }
        else -> throw IllegalArgumentException("unknown second screen operation")
    }

    /** The picture for the window the user watches; absent when it has not changed since [afterFrame]. */
    fun frame(afterFrame: Long): Bundle = Bundle().apply {
        val current = session
        putBoolean("open", current != null)
        if (current == null) return@apply
        val (frames, buffer) = runCatching { current.shared(afterFrame) }.getOrDefault(afterFrame to null)
        putLong("frames", frames)
        buffer?.let { putParcelable("buffer", it) }
    }

    /** Ends a screen nobody used for a while; returns whether one is still open. */
    @Synchronized
    fun reclaimIdle(): Boolean {
        val current = session ?: return false
        val now = SystemClock.elapsedRealtime()
        if (!powerManager.isInteractive || userTurn(current) != null) idleSince = now
        if (SecondScreenPolicy.expired(now - idleSince, now - lastUseAt)) {
            runCatching { close() }.onFailure { Log.w(LOG_TAG, "an idle second screen stays open", it) }
        }
        return session != null
    }

    /** Whether every app of the user went back; one still here ends with the display. */
    @Synchronized
    fun release(): Boolean {
        repeat(RELEASE_ATTEMPTS) {
            runCatching { close() }
                .onSuccess { return true }
                .onFailure { Log.w(LOG_TAG, "second screen did not close", it) }
        }
        return false
    }

    private fun open(asked: String, borrow: Boolean): SecondScreenReply {
        val launcher = (packageManager.getLaunchIntentForPackage(asked) ?: launcherNamed(asked))?.component
            ?: throw ScreenRefusal("APP_NOT_FOUND")
        val packageName = launcher.packageName
        if (!powerManager.isInteractive) throw ScreenRefusal("PHONE_SCREEN_OFF")
        val handedOver = session?.let(::userTurn)?.let { packageName in it.packageNames } == true
        val opening = SecondScreenPolicy.opening(packageName, borrow, tasks(), session?.displayId, handedOver)
        when (opening) {
            is SecondScreenPolicy.Opening.Refuse -> throw ScreenRefusal(opening.reason)
            is SecondScreenPolicy.Opening.Allow -> start(packageName, launcher.flattenToString(), handedOver)
        }
        stoppedAt = null
        finishedByUser = false
        taken = null
        return facts {}
    }

    private fun launcherNamed(name: String): Intent? {
        val labels = LauncherLabels(context, packageManager)
        val icons = labels.icons()
        for (language in labels.languages()) {
            val packages =
                SecondScreenPolicy.packagesNamed(name, icons.map { it.packageName to labels.label(it, language) })
            if (packages.size > 1) throw ScreenRefusal("APP_NAME_SHARED")
            packages.singleOrNull()?.let { return packageManager.getLaunchIntentForPackage(it) }
        }
        return null
    }

    private fun start(packageName: String, component: String, handedOver: Boolean) {
        val created = session == null
        val target = session ?: create().also { session = it }
        val existing = tasks().filter { it.displayId != target.displayId }.map { it.id }
        val front = frontTask()
        darken(target, false)
        try {
            val output = run(
                "am", "start", "--user", "0", "--display", target.displayId.toString(),
                "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-n", component,
            )
            val refused = output.lineSequence().any { it.startsWith("Error") || "Exception" in it }
            val shown = !refused && await(LAUNCH_TIMEOUT_MS) {
                tasks().any { packageName in it.packageNames && it.displayId == target.displayId && it.visible }
            }
            val (taken, started) = tasks().filter { it.displayId == target.displayId }.map { it.id }
                .partition { it in existing }
            // Which task a start reuses is Android's choice, so what moved is read back, not assumed.
            if (shown && (handedOver || front !in taken)) {
                target.openings++
                target.opened += started - target.borrowed
                target.borrowed += taken - target.opened
                target.lent?.let { lent ->
                    // Work goes on with another app, so the one the user has stays theirs.
                    if (lent.taskId !in taken) target.opened -= lent.taskId
                    target.lent = null
                }
            } else {
                // Until they are back, closing must not destroy them either.
                val kept = target.borrowed.toSet()
                target.borrowed += taken
                giveBack(target, taken, front)
                target.borrowed.retainAll(kept)
                throw ScreenRefusal(if (shown) "APP_IN_USE" else "LAUNCH_FAILED")
            }
        } catch (error: Exception) {
            if (created) close()
            throw error
        }
    }

    private fun create(): Session {
        val flags = displayFlags ?: throw ScreenRefusal("NOT_SUPPORTED")
        val (width, height, densityDpi) = phoneGeometry()
        val reader = ImageReader.newInstance(
            width, height, PixelFormat.RGBA_8888, MAX_IMAGES,
            HardwareBuffer.USAGE_CPU_READ_OFTEN or HardwareBuffer.USAGE_GPU_SAMPLED_IMAGE,
        )
        val thread = HandlerThread("second-screen-frames").apply { start() }
        val next = Session(SystemClock.elapsedRealtimeNanos(), width, height, densityDpi, reader, thread)
        reader.setOnImageAvailableListener(
            { source -> runCatching { source.acquireLatestImage() }.getOrNull()?.let(next::accept) },
            Handler(thread.looper),
        )
        try {
            val manager = DisplayManager::class.java.getDeclaredConstructor(Context::class.java)
                .apply { isAccessible = true }
                .newInstance(context)
            next.display = Android13SecondScreen.create {
                manager.createVirtualDisplay(DISPLAY_NAME, width, height, densityDpi, reader.surface, flags)
            } ?: throw ScreenRefusal("NOT_SUPPORTED")
        } catch (error: Exception) {
            thread.quitSafely()
            reader.close()
            Log.w(LOG_TAG, "second screen refused", error)
            throw ScreenRefusal("NOT_SUPPORTED")
        }
        // A landscape app stays inside the portrait picture, so its size and coordinates never change.
        run("wm", "set-ignore-orientation-request", "-d", next.displayId.toString(), "true")
        // Its editors are filled in directly; no keyboard may appear for them on the user's screen.
        runCatching { windowManagerCall("setDisplayImePolicy", next.displayId, IME_POLICY_HIDE) }
            .onFailure { Log.w(LOG_TAG, "second screen keyboard policy refused", it) }
        return next
    }

    private fun phoneGeometry(): Triple<Int, Int, Int> {
        val phone = context.getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)
        val size = Point().also { @Suppress("DEPRECATION") phone.getRealSize(it) }
        val metrics = DisplayMetrics().also { @Suppress("DEPRECATION") phone.getRealMetrics(it) }
        return Triple(minOf(size.x, size.y), maxOf(size.x, size.y), metrics.densityDpi)
    }

    private fun handOver(then: String, message: String?): SecondScreenReply {
        val lent = lend(requireSession(), message, closes = then == "close")
        if (then != "keep") return facts {}
        close()
        return facts { put("main_screen_app", lent.app) }
    }

    /** Puts the app in front of the user; one they already have is only given the new [message]. */
    private fun lend(current: Session, message: String?, closes: Boolean, taskId: Long? = null): Lent {
        userTurn(current)?.let { taken ->
            return Lent(taken.taskId, taken.app, taken.packageNames, message ?: taken.message, closes)
                .also { current.lent = it }
        }
        val task = top(current, taskId) ?: throw ScreenRefusal("NO_APP")
        transfer(task.id, Display.DEFAULT_DISPLAY)
        current.borrowed -= task.id
        return Lent(task.id, task.app, task.packageNames, message, closes).also { current.lent = it }
    }

    private fun takeBack(current: Session) {
        takenByUser(current)?.let { lent ->
            darken(current, false)
            transfer(lent.taskId, current.displayId)
            if (lent.taskId !in current.opened) current.borrowed += lent.taskId
        }
        current.lent = null
        current.returned = true
    }

    /** A screen that the stop could not close yet is no longer the agent's, however long ago that was. */
    private fun stoppedByUser(): Boolean =
        stoppedAt?.let { session != null || SecondScreenPolicy.stopStands(SystemClock.elapsedRealtime() - it) } == true

    /** The user moved [app] to the main screen unasked, so it is theirs and nothing brings it back. */
    private fun keep(app: String) {
        taken = app to SystemClock.elapsedRealtime()
        try {
            close()
        } finally {
            // A screen that could not close yet has no request for the user either.
            session?.lent = null
        }
    }

    /** It is told for as long as an unused second screen would have stayed: to the agent it was taken from. */
    private fun takenApp(): String? = taken
        ?.takeUnless { (_, at) -> SecondScreenPolicy.expired(SystemClock.elapsedRealtime() - at, unusedMs = 0) }
        ?.first

    /**
     * While the user has the app, the second screen is off: another app left there would act on
     * their screen as well, as Settings does by hiding every floating window, Done button included.
     */
    private fun settle(current: Session) {
        val front = top(current)?.id
        if (current.lent == null) {
            // The user opened it from their launcher. One that lay below the app in front is only back with
            // them, and work goes on here.
            takenByUser(current)?.takeIf { front == null || it.taskId == current.front }?.let { return keep(it.app) }
        }
        front?.let { current.front = it }
        darken(current, userTurn(current) != null)
    }

    private fun darken(current: Session, dark: Boolean) {
        if (current.dark == dark) return
        current.dark = dark
        current.display.surface = if (dark) null else current.reader.surface
        if (!dark) await(WAKE_TIMEOUT_MS) { current.display.display.state == Display.STATE_ON }
    }

    /** What an agent handed to the user, while they have it; another app may still lie on the second screen. */
    private fun userTurn(current: Session): Lent? = current.lent?.let { takenByUser(current) }

    /** The app the user has: handed to them, or one they took by opening it from their launcher. */
    private fun takenByUser(current: Session): Lent? {
        val onMain = runningTasks().filter { taskField("displayId", it) == Display.DEFAULT_DISPLAY }
        current.lent?.let { lent -> return lent.takeIf { onMain.any { it.taskId == lent.taskId } } }
        val taken = onMain.filter { it.taskId in current.opened || it.taskId in current.borrowed }
        return (taken.firstOrNull { it.taskId == current.front } ?: taken.firstOrNull())
            ?.let(::frontTask)
            ?.let { Lent(it.id, it.app, it.packageNames, message = null, closes = false) }
    }

    private fun transfer(taskId: Int, displayId: Int) {
        move(taskId, displayId)
        if (!await(MOVE_TIMEOUT_MS) { tasks().any { it.id == taskId && it.displayId == displayId } }) {
            throw ScreenRefusal("MOVE_FAILED")
        }
    }

    private fun close() {
        val current = session ?: return
        val front = frontTask()
        giveBack(
            current,
            tasks().filter { it.displayId == current.displayId && it.id in current.borrowed }.map { it.id },
            front,
        )
        session = null
        current.release()
    }

    private fun frontTask(): Int? =
        tasks().firstOrNull { it.displayId == Display.DEFAULT_DISPLAY && it.visible }?.id

    /**
     * Moves the user's tasks to the main screen behind [front], which a moved task would otherwise
     * cover. It fails while one is still here: releasing the display destroys what is left on it.
     */
    private fun giveBack(current: Session, taskIds: List<Int>, front: Int?) {
        if (taskIds.isEmpty()) return
        for (id in taskIds) {
            runCatching { move(id, Display.DEFAULT_DISPLAY) }
                .onFailure { Log.w(LOG_TAG, "a borrowed app was not returned", it) }
        }
        val returned = await(MOVE_TIMEOUT_MS) {
            tasks().none { it.id in taskIds && it.displayId == current.displayId }
        }
        if (front != null) {
            runCatching { taskManagerCall("setFocusedTask", front) }
                .onFailure { Log.w(LOG_TAG, "the user's app was not brought back to the front", it) }
        }
        if (!returned) throw ScreenRefusal("MOVE_FAILED")
    }

    private fun observe(includeImage: Boolean, maxNodes: Int, settle: Boolean): SecondScreenReply {
        val current = requireReady()
        if (settle) await(STILL_TIMEOUT_MS) { current.quietFor() >= STILL_MS }
        requireApp(current)
        // Taken before its controls, so that they are never told as those of a page that came later.
        val page = top(current)
        val reading = runCatching { readNodes(current) { it } }
            .onFailure { Log.w(LOG_TAG, "second screen nodes were not read", it) }
        val read = reading.getOrNull()
        val refused = (reading.exceptionOrNull() as? ScreenRefusal)?.reason
        val image = if (includeImage) current.jpeg() else null
        val facts = buildJsonObject {
            common(current, page)
            if (read != null) {
                put("nodes", JsonArray(read.nodes.take(maxNodes).map { it.facts }))
                put("truncated", read.truncated || read.nodes.size > maxNodes)
                put("hierarchy_sha256", read.sha256)
            } else {
                refused?.let { put("nodes_refused", it) }
            }
        }
        return SecondScreenReply(facts, image)
    }

    /** Runs one input on the live screen and reports whether the picture moved after it. */
    private fun input(request: JsonObject, deliver: (Session) -> Unit): SecondScreenReply {
        val current = requireReady()
        if (request.long("generation") != current.generation) throw ScreenRefusal("SCREEN_REPLACED")
        requireApp(current)
        // The Runtime checked the target in a call of its own; another page may have come up since.
        val page = top(current)
        if (request.long("openings") != current.openings || page?.id?.toLong() != request.long("task_id") ||
            page.activity != request["activity"]?.jsonPrimitive?.contentOrNull
        ) {
            throw ScreenRefusal("TARGET_CHANGED")
        }
        val before = current.frames()
        deliver(current)
        // An idle app may redraw once by itself; a control that reacts animates. The input is done
        // by now, so a stop only ends the wait and the next call is told of it.
        val changed = try {
            await(REACTION_MS) { current.frames() - before >= REACTION_FRAMES }
        } catch (_: ScreenRefusal) {
            null
        }
        return facts { changed?.let { put("changed", it) } }
    }

    /** Replaces the content of the named editor, or of the one that has input focus. */
    private fun text(current: Session, text: String, target: JsonObject?) {
        val arguments = Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
        }
        readNodes(current) { hierarchy ->
            val editor = if (target != null) {
                hierarchy.nodes.firstOrNull { it.facts.identity() == target }?.handle
                    ?: throw ScreenRefusal("TARGET_CHANGED")
            } else {
                hierarchy.nodes.firstOrNull { it.handle.isFocused && it.handle.isEditable }?.handle
                    ?: throw ScreenRefusal("NO_EDITOR")
            }
            if (!editor.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, arguments)) {
                throw ScreenRefusal("NOT_EDITABLE")
            }
        }
    }

    /**
     * Reads the window in front. Only one such reader may be connected on the phone, and the main
     * screen's `DroidBridgeHierarchyChild` is one, so it is held just for the read, and one that
     * another program holds is waited for.
     */
    private fun <T> readNodes(current: Session, use: (CollectedHierarchy) -> T): T {
        val thread = HandlerThread("second-screen-nodes").apply { start() }
        var connected: UiAutomation? = null
        try {
            await(BUSY_TIMEOUT_MS, BUSY_POLL_MS) {
                connected = connectReader(thread.looper)
                connected != null
            }
            val automation = connected ?: throw ScreenRefusal("READER_BUSY")
            automation.serviceInfo = automation.serviceInfo.apply {
                flags = flags or AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS or
                    AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS
            }
            var root: AccessibilityNodeInfo? = null
            await(NODES_TIMEOUT_MS) {
                val windows = automation.windowsOnAllDisplays[current.displayId].orEmpty()
                root = windows.firstOrNull { it.isFocused }?.root ?: windows.firstOrNull()?.root
                root != null
            }
            val front = root ?: throw ScreenRefusal("NO_APP")
            return use(collectHierarchy(front, SystemClock.elapsedRealtime() + NODES_TIMEOUT_MS))
        } finally {
            connected?.let { runCatching { UiAutomation::class.java.getMethod("disconnect").invoke(it) } }
            thread.quitSafely()
        }
    }

    /** Null while another program is connected; Android tells that only by the message. */
    @SuppressLint("SoonBlockedPrivateApi") // The block is for apps; this runs as the shell or root.
    private fun connectReader(looper: Looper): UiAutomation? {
        val automation = UiAutomation::class.java
            .getDeclaredConstructor(Looper::class.java, Class.forName("android.app.IUiAutomationConnection"))
            .apply { isAccessible = true }
            .newInstance(
                looper,
                Class.forName("android.app.UiAutomationConnection").getDeclaredConstructor().newInstance(),
            )
        try {
            UiAutomation::class.java.getMethod("connect", Int::class.javaPrimitiveType)
                .invoke(automation, UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES)
        } catch (error: InvocationTargetException) {
            // A refused one cannot be disconnected and would keep its own thread for good.
            runCatching {
                val field = UiAutomation::class.java.getDeclaredField("mRemoteCallbackThread")
                field.isAccessible = true
                (field.get(automation) as? HandlerThread)?.quitSafely()
            }
            val busy = generateSequence(error as Throwable) { it.cause }
                .any { it is IllegalStateException && it.message.orEmpty().contains("already registered") }
            if (busy) return null
            throw error
        }
        return automation
    }

    private fun requireSession(): Session = session
        ?: throw ScreenRefusal(
            when {
                stoppedByUser() -> STOPPED_BY_USER
                takenApp() != null -> "TAKEN_BY_USER"
                else -> "NOT_OPEN"
            },
        )

    /** A dark second screen still answers "delivered" to input that went nowhere, so it is checked first. */
    private fun requireReady(): Session = requireSession().also {
        if (it.dark) throw ScreenRefusal("WITH_USER")
        // Its display is in a group of its own, which need not sleep with the phone.
        if (!powerManager.isInteractive || it.display.display.state != Display.STATE_ON) throw ScreenRefusal("PHONE_SCREEN_OFF")
    }

    private fun requireApp(current: Session) {
        if (userTurn(current) != null) throw ScreenRefusal("WITH_USER")
        if (top(current) == null) throw ScreenRefusal("NO_APP")
    }

    /** [app] is the name the task opens by; the page in front may belong to another package. */
    private class FrontTask(val id: Int, val app: String, val packageNames: Set<String>, val activity: String?)

    /** The app in front there, or the one of [taskId]. */
    private fun top(current: Session, taskId: Long? = null): FrontTask? = runningTasks()
        .firstOrNull { taskField("displayId", it) == current.displayId && (taskId == null || it.taskId.toLong() == taskId) }
        ?.let(::frontTask)

    private fun frontTask(task: ActivityManager.RunningTaskInfo): FrontTask? {
        val names = packageNames(task).ifEmpty { return null }
        return FrontTask(
            task.taskId,
            task.baseIntent.component?.packageName ?: names.first(),
            names,
            task.topActivity?.className,
        )
    }

    private fun tasks(): List<SecondScreenPolicy.Task> = runningTasks().map { task ->
        SecondScreenPolicy.Task(
            id = task.taskId,
            packageNames = packageNames(task),
            displayId = taskField("displayId", task) as Int,
            visible = taskField("isVisible", task) as Boolean,
        )
    }

    @Suppress("DEPRECATION")
    private fun runningTasks(): List<ActivityManager.RunningTaskInfo> = activityManager.getRunningTasks(MAX_TASKS)

    /** The base intent names the app a task belongs to even when only another app's page is left in it. */
    private fun packageNames(task: ActivityManager.RunningTaskInfo): Set<String> =
        listOfNotNull(
            task.topActivity?.packageName,
            task.baseActivity?.packageName,
            task.baseIntent.component?.packageName,
        ).toCollection(linkedSetOf())

    private fun taskField(name: String, task: ActivityManager.RunningTaskInfo): Any? =
        Class.forName("android.app.TaskInfo").getField(name).get(task)

    private fun move(taskId: Int, displayId: Int) = taskManagerCall("moveRootTaskToDisplay", taskId, displayId)

    private fun taskManagerCall(name: String, vararg arguments: Int) = call(
        Class.forName("android.app.ActivityTaskManager").getMethod("getService").invoke(null),
        name,
        arguments,
    )

    /** Taken from the service manager: WindowManagerGlobal expects a process Android started as an app. */
    private fun windowManagerCall(name: String, vararg arguments: Int) {
        val binder = Class.forName("android.os.ServiceManager").getMethod("getService", String::class.java)
            .invoke(null, "window")
        call(
            Class.forName("android.view.IWindowManager\$Stub").getMethod("asInterface", IBinder::class.java)
                .invoke(null, binder),
            name,
            arguments,
        )
    }

    private fun call(service: Any?, name: String, arguments: IntArray) {
        requireNotNull(service).javaClass
            .getMethod(name, *Array(arguments.size) { Int::class.javaPrimitiveType })
            .invoke(service, *arguments.toTypedArray())
    }

    private fun await(timeoutMs: Long, pollMs: Long = POLL_MS, condition: () -> Boolean): Boolean {
        val deadline = SystemClock.uptimeMillis() + timeoutMs
        while (true) {
            if (stopping) throw ScreenRefusal(STOPPED_BY_USER)
            if (condition()) return true
            if (SystemClock.uptimeMillis() >= deadline) return false
            SystemClock.sleep(pollMs)
        }
    }

    private fun run(vararg command: String): String {
        val process = ProcessBuilder(*command).redirectErrorStream(true).start()
        process.outputStream.close()
        val watchdog = Thread {
            if (!process.waitFor(COMMAND_TIMEOUT_MS, TimeUnit.MILLISECONDS)) process.destroyForcibly()
        }.apply { start() }
        val output = process.inputStream.bufferedReader().use { it.readText() }
        watchdog.join()
        return output
    }

    private fun facts(build: JsonObjectBuilder.() -> Unit): SecondScreenReply =
        SecondScreenReply(buildJsonObject { common(session); build() })

    private fun JsonObjectBuilder.common(current: Session?, page: FrontTask? = current?.let(::top)) {
        put("answer", ++answers)
        put("open", current != null)
        if (current == null) {
            put("stopped_by_user", stoppedByUser())
            put("finished_by_user", finishedByUser)
            takenApp()?.let {
                put("taken_by_user", true)
                put("main_screen_app", it)
            }
            return
        }
        put("stopped_by_user", stoppedByUser())
        put("generation", current.generation)
        put("openings", current.openings)
        put("display", buildJsonObject {
            put("width", current.width)
            put("height", current.height)
            put("rotation", 0)
            put("density_dpi", current.densityDpi)
        })
        put("returned", current.returned)
        agent?.let { put("agent", it) }
        val lent = userTurn(current)
        if (lent != null) {
            put("waiting", true)
            put("closes", lent.closes)
            put("borrowed", lent.taskId !in current.opened)
            put("main_screen_app", lent.app)
            lent.message?.let { put("message", it) }
            return
        }
        page?.let { task ->
            put("app", task.app)
            put("task_id", task.id)
            put("foreground", buildJsonObject {
                put("package", task.packageNames.first())
                task.activity?.let { put("activity", it) }
            })
            put("borrowed", task.id in current.borrowed)
        }
    }

    private companion object {
        const val LOG_TAG = "DroidBridgeSecondScreen"

        /** What the user presses in the small window; everything else comes from an agent. */
        val WINDOW_OPERATIONS = setOf("stop", "take", "done")

        /** What still works while the user's stop is carried out, or could not be yet. */
        val UNSTOPPED_OPERATIONS = WINDOW_OPERATIONS + setOf("status", "close", "open", "take_stop")
        const val SHELL_PACKAGE = "com.android.shell"
        const val DISPLAY_NAME = "droidbridge-second-screen"

        /** STEAL_TOP_FOCUS_DISABLED keeps the user's keyboard and focus; a phone without it has no second screen. */
        val REQUIRED_FLAGS = listOf(
            "PUBLIC", "OWN_CONTENT_ONLY", "SUPPORTS_TOUCH", "DESTROY_CONTENT_ON_REMOVAL", "TRUSTED",
            "OWN_DISPLAY_GROUP", "ALWAYS_UNLOCKED", "OWN_FOCUS", "STEAL_TOP_FOCUS_DISABLED",
        )
        const val IME_POLICY_HIDE = 2
        const val MAX_IMAGES = 3
        const val MAX_TASKS = 100
        const val JPEG_QUALITY = 85
        const val REACTION_MS = 600L
        const val REACTION_FRAMES = 3L
        const val STILL_MS = 300L
        const val STILL_TIMEOUT_MS = 1_200L
        const val POLL_MS = 40L
        const val LAUNCH_TIMEOUT_MS = 8_000L
        const val MOVE_TIMEOUT_MS = 3_000L
        const val RELEASE_ATTEMPTS = 2
        const val NODES_TIMEOUT_MS = 3_000L
        const val BUSY_TIMEOUT_MS = 2_000L
        const val BUSY_POLL_MS = 200L
        const val COMMAND_TIMEOUT_MS = 10_000L
        const val WAKE_TIMEOUT_MS = 1_000L
    }
}
