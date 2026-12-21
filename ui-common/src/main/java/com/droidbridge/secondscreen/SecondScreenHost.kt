@file:SuppressLint("PrivateApi", "DiscouragedPrivateApi", "BlockedPrivateApi")

package com.droidbridge.secondscreen

import android.accessibilityservice.AccessibilityServiceInfo
import android.annotation.SuppressLint
import android.app.ActivityManager
import android.app.LocaleManager
import android.app.UiAutomation
import android.content.AttributionSource
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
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
import android.os.LocaleList
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.os.SystemClock
import android.util.DisplayMetrics
import android.util.Log
import android.view.Display
import android.view.InputDevice
import android.view.InputEvent
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.accessibility.AccessibilityNodeInfo
import java.io.ByteArrayOutputStream
import java.util.Locale
import java.util.concurrent.TimeUnit
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

/** The step was not carried out; [reason] is the token the Runtime turns into guidance for the agent. */
class SecondScreenRefusal(val reason: String) : Exception(reason)

class SecondScreenReply(val facts: JsonObject, val image: ByteArray? = null)

/** Whether an app may be shown on the second screen, given where its task is now. */
object SecondScreenPolicy {
    data class Task(val id: Int, val packageNames: Set<String>, val displayId: Int, val visible: Boolean)

    sealed interface Opening {
        data class Allow(val borrowed: Boolean) : Opening
        data class Refuse(val reason: String) : Opening
    }

    /**
     * Android keeps one task per ordinary app, so opening it here takes it off the main screen.
     * [handedOver]: the user has this app in the middle of the agent's work, so borrowing it goes on
     * with that work even while it is still in front.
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
            elsewhere.any { it.visible } && !handedOver -> Opening.Refuse("APP_IN_USE")
            !borrow -> Opening.Refuse("APP_RUNNING")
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

    private const val IDLE_LIMIT_MS = 3 * 60 * 1_000L
    private const val UNUSED_LIMIT_MS = 30 * 60 * 1_000L
}

/**
 * The second screen: a virtual display apps run on while the user keeps the main screen. It lives in
 * a process with the shell's or root's identity, which creating it, starting apps on it and injecting
 * its input need. Every input names this display, so nothing here can reach the main screen.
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

        /** Set while the user has the app on the main screen; it comes back when they are done. */
        var lent: Lent? = null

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
    private val displayFlags: Int? = REQUIRED_FLAGS.fold(0 as Int?) { all, name ->
        val field = runCatching { DisplayManager::class.java.getField("VIRTUAL_DISPLAY_FLAG_$name") }.getOrNull()
        if (all == null || field == null) null else all or field.getInt(null)
    }

    @Volatile
    private var session: Session? = null

    /** Set before the lock is taken, so a step in progress gives way to the user at once. */
    @Volatile
    private var stopping = false
    private var stoppedByUser = false
    private var finishedByUser = false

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
            if (operation !in UNSTOPPED_OPERATIONS && (stopping || stoppedByUser && session != null)) {
                return@synchronized facts { put("refused", "STOPPED_BY_USER") }
            }
            if (operation != "status") {
                lastUseAt = SystemClock.elapsedRealtime()
                idleSince = lastUseAt
            }
            if (operation != "status" && operation !in WINDOW_OPERATIONS) {
                session?.returned = false
                agent = request["agent"]?.jsonPrimitive?.contentOrNull
            }
            session?.let(::settle)
            try {
                perform(operation, request)
            } catch (error: SecondScreenRefusal) {
                facts { put("refused", error.reason) }
            } finally {
                session?.let(::settle)
            }
        }
    }

    private fun perform(operation: String, request: JsonObject): SecondScreenReply = when (operation) {
        "open" -> open(request.string("package_name"), request.boolean("borrow"))
        "status" -> facts {}
        "hand_over" -> handOver(request.string("then"), request["message"]?.jsonPrimitive?.contentOrNull)
        "take" -> {
            lend(requireSession(), message = null, closes = false)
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
            val left = session?.let(::takenByUser)
            close()
            stoppedByUser = false
            finishedByUser = false
            facts { left?.let { put("main_screen_app", it.app) } }
        }
        "stop" -> {
            if (session != null) {
                // First, so that a screen that cannot close yet is no longer the agent's either.
                stoppedByUser = true
                finishedByUser = false
                close()
            }
            facts {}
        }
        "take_stop" -> {
            // A screen that could not close when the user stopped it goes first.
            if (stoppedByUser) close()
            stoppedByUser = false
            facts {}
        }
        "observe" -> observe(
            request.boolean("include_image"), request.int("max_nodes"), request.boolean("settle"),
        )
        "tap" -> input(request) { touch(it, request.int("x"), request.int("y"), TAP_MS) }
        "long_press" -> input(request) { touch(it, request.int("x"), request.int("y"), LONG_PRESS_MS) }
        "swipe" -> input(request) { swipe(it, request) }
        "key" -> input(request) { key(it, request.int("key_code"), request.int("meta_state")) }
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

    @Synchronized
    fun release() {
        runCatching { close() }.onFailure { Log.w(LOG_TAG, "second screen did not close", it) }
    }

    private fun open(asked: String, borrow: Boolean): SecondScreenReply {
        val launcher = (packageManager.getLaunchIntentForPackage(asked) ?: launcherNamed(asked))?.component
            ?: throw SecondScreenRefusal("APP_NOT_FOUND")
        val packageName = launcher.packageName
        if (!powerManager.isInteractive) throw SecondScreenRefusal("PHONE_SCREEN_OFF")
        val opening = SecondScreenPolicy.opening(
            packageName, borrow, tasks(), session?.displayId,
            handedOver = session?.let(::userTurn)?.let { packageName in it.packageNames } == true,
        )
        when (opening) {
            is SecondScreenPolicy.Opening.Refuse -> throw SecondScreenRefusal(opening.reason)
            is SecondScreenPolicy.Opening.Allow -> start(packageName, launcher.flattenToString(), opening.borrowed)
        }
        stoppedByUser = false
        finishedByUser = false
        return facts {}
    }

    private fun launcherNamed(name: String): Intent? {
        val icons = packageManager
            .queryIntentActivities(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0)
            .map { it.activityInfo }
        // This process keeps the language it started with, so the phone's is asked for each time.
        // Agents often use an app's English name whatever language the phone is in.
        val phone = context.getSystemService(LocaleManager::class.java).systemLocales
        for (locales in listOf(phone, LocaleList(Locale.ENGLISH))) {
            val packages = SecondScreenPolicy.packagesNamed(name, icons.map { it.packageName to label(it, locales) })
            if (packages.size > 1) throw SecondScreenRefusal("APP_NAME_SHARED")
            packages.singleOrNull()?.let { return packageManager.getLaunchIntentForPackage(it) }
        }
        return null
    }

    private fun label(icon: ActivityInfo, locales: LocaleList): String {
        val app = icon.applicationInfo
        val resource = icon.labelRes.takeIf { it != 0 }
            ?: app.labelRes.takeIf { it != 0 && icon.nonLocalizedLabel == null }
        val translated = resource?.let {
            val language = Configuration().apply { setLocales(locales) }
            runCatching { packageManager.getResourcesForApplication(app, language).getString(it) }.getOrNull()
        }
        return translated ?: icon.loadLabel(packageManager).toString()
    }

    private fun start(packageName: String, component: String, borrowed: Boolean) {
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
            if (shown && (borrowed || taken.isEmpty())) {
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
                throw SecondScreenRefusal(if (shown) "APP_RUNNING" else "LAUNCH_FAILED")
            }
        } catch (error: Exception) {
            if (created) close()
            throw error
        }
    }

    private fun create(): Session {
        val flags = displayFlags ?: throw SecondScreenRefusal("NOT_SUPPORTED")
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
            next.display = DisplayManager::class.java.getDeclaredConstructor(Context::class.java)
                .apply { isAccessible = true }
                .newInstance(context)
                .createVirtualDisplay(DISPLAY_NAME, width, height, densityDpi, reader.surface, flags)
                ?: throw SecondScreenRefusal("NOT_SUPPORTED")
        } catch (error: Exception) {
            thread.quitSafely()
            reader.close()
            Log.w(LOG_TAG, "second screen refused", error)
            throw SecondScreenRefusal("NOT_SUPPORTED")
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
    private fun lend(current: Session, message: String?, closes: Boolean): Lent {
        userTurn(current)?.let { taken ->
            return Lent(taken.taskId, taken.app, taken.packageNames, message ?: taken.message, closes)
                .also { current.lent = it }
        }
        val task = top(current) ?: throw SecondScreenRefusal("NO_APP")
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

    /**
     * While the user has the app, the second screen is off: another app left there would act on
     * their screen as well, as Settings does by hiding every floating window, Done button included.
     */
    private fun settle(current: Session) =
        darken(current, current.lent != null && takenByUser(current) != null)

    private fun darken(current: Session, dark: Boolean) {
        if (current.dark == dark) return
        current.dark = dark
        current.display.surface = if (dark) null else current.reader.surface
        if (!dark) await(WAKE_TIMEOUT_MS) { current.display.display.state == Display.STATE_ON }
    }

    /** What the user has, while it is for them to act; another app may still lie on the second screen. */
    private fun userTurn(current: Session): Lent? =
        if (current.lent != null || top(current) == null) takenByUser(current) else null

    /** The app the user has: handed to them, or one they took by opening it from their launcher. */
    private fun takenByUser(current: Session): Lent? {
        val onMain = runningTasks().filter { taskField("displayId", it) == Display.DEFAULT_DISPLAY }
        current.lent?.let { lent -> return lent.takeIf { onMain.any { it.taskId == lent.taskId } } }
        return onMain.firstOrNull { it.taskId in current.opened || it.taskId in current.borrowed }
            ?.let(::frontTask)
            ?.let { Lent(it.id, it.app, it.packageNames, message = null, closes = false) }
    }

    private fun transfer(taskId: Int, displayId: Int) {
        move(taskId, displayId)
        if (!await(MOVE_TIMEOUT_MS) { tasks().any { it.id == taskId && it.displayId == displayId } }) {
            throw SecondScreenRefusal("MOVE_FAILED")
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
        if (!returned) throw SecondScreenRefusal("MOVE_FAILED")
    }

    private fun observe(includeImage: Boolean, maxNodes: Int, settle: Boolean): SecondScreenReply {
        val current = requireReady()
        if (settle) await(STILL_TIMEOUT_MS) { current.quietFor() >= STILL_MS }
        requireApp(current)
        val read = runCatching { readNodes(current) { it } }
            .onFailure { Log.w(LOG_TAG, "second screen nodes were not read", it) }
            .getOrNull()
        val image = if (includeImage) current.jpeg() else null
        val facts = buildJsonObject {
            common(current)
            if (read != null) {
                put("nodes", JsonArray(read.nodes.take(maxNodes).map { it.facts }))
                put("truncated", read.truncated || read.nodes.size > maxNodes)
                put("hierarchy_sha256", read.sha256)
            }
        }
        return SecondScreenReply(facts, image)
    }

    /** Runs one input on the live screen and reports whether the picture moved after it. */
    private fun input(request: JsonObject, deliver: (Session) -> Unit): SecondScreenReply {
        val current = requireReady()
        if (request.long("generation") != current.generation) throw SecondScreenRefusal("SCREEN_REPLACED")
        requireApp(current)
        // The Runtime checked the target in a call of its own; another task may have come up since.
        if (top(current)?.id?.toLong() != request.long("task_id")) throw SecondScreenRefusal("TARGET_CHANGED")
        val before = current.frames()
        deliver(current)
        // An idle app may redraw once by itself; a control that reacts animates. The input is done
        // by now, so a stop only ends the wait and the next call is told of it.
        val changed = try {
            await(REACTION_MS) { current.frames() - before >= REACTION_FRAMES }
        } catch (_: SecondScreenRefusal) {
            null
        }
        return facts { changed?.let { put("changed", it) } }
    }

    private fun touch(current: Session, x: Int, y: Int, holdMs: Long) =
        gesture(current, x.toFloat(), y.toFloat()) { pause(holdMs) }

    /** One finger from down to up. The user's stop cancels it, which apps do not take as a press. */
    private fun gesture(current: Session, x: Float, y: Float, hold: Finger.() -> Unit) {
        val finger = Finger(current, SystemClock.uptimeMillis(), x, y)
        finger.send(MotionEvent.ACTION_DOWN)
        val stopped = runCatching { finger.hold() }.exceptionOrNull()
        finger.send(if (stopped == null) MotionEvent.ACTION_UP else MotionEvent.ACTION_CANCEL)
        stopped?.let { throw it }
    }

    private inner class Finger(val current: Session, val down: Long, var x: Float, var y: Float) {
        fun send(action: Int) = motion(current, down, action, x, y)

        fun move(x: Float, y: Float) {
            this.x = x
            this.y = y
            send(MotionEvent.ACTION_MOVE)
        }
    }

    private fun pause(ms: Long) {
        val end = SystemClock.uptimeMillis() + ms
        while (true) {
            if (stopping) throw SecondScreenRefusal("STOPPED_BY_USER")
            val left = end - SystemClock.uptimeMillis()
            if (left <= 0) return
            SystemClock.sleep(minOf(left, POLL_MS))
        }
    }

    private fun swipe(current: Session, request: JsonObject) {
        val fromX = request.int("from_x").toFloat()
        val fromY = request.int("from_y").toFloat()
        val toX = request.int("to_x").toFloat()
        val toY = request.int("to_y").toFloat()
        val duration = request.long("duration_ms").coerceIn(1, MAX_SWIPE_MS)
        gesture(current, fromX, fromY) {
            while (true) {
                val elapsed = SystemClock.uptimeMillis() - down
                if (elapsed >= duration) break
                val part = elapsed.toFloat() / duration
                move(fromX + (toX - fromX) * part, fromY + (toY - fromY) * part)
                pause(SWIPE_STEP_MS)
            }
            move(toX, toY)
        }
    }

    private fun motion(current: Session, down: Long, action: Int, x: Float, y: Float) {
        val event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, y, 0)
        event.source = InputDevice.SOURCE_TOUCHSCREEN
        try {
            inject(current, event)
        } finally {
            event.recycle()
        }
    }

    private fun key(current: Session, code: Int, metaState: Int) {
        val down = SystemClock.uptimeMillis()
        for (action in intArrayOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) {
            inject(
                current,
                KeyEvent(
                    down, SystemClock.uptimeMillis(), action, code, 0, metaState,
                    KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD,
                ),
            )
        }
    }

    private fun inject(current: Session, event: InputEvent) {
        InputEvent::class.java.getMethod("setDisplayId", Int::class.javaPrimitiveType)
            .invoke(event, current.displayId)
        val manager = Class.forName("android.hardware.input.InputManagerGlobal")
        val delivered = manager
            .getMethod("injectInputEvent", InputEvent::class.java, Int::class.javaPrimitiveType)
            .invoke(manager.getMethod("getInstance").invoke(null), event, INJECT_WAIT_FOR_FINISH)
        if (delivered != true) throw SecondScreenRefusal("INPUT_REFUSED")
    }

    /** Replaces the content of the named editor, or of the one that has input focus. */
    private fun text(current: Session, text: String, target: JsonObject?) {
        val arguments = Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
        }
        readNodes(current) { hierarchy ->
            val editor = if (target != null) {
                hierarchy.nodes.firstOrNull { it.facts.identity() == target }?.handle
                    ?: throw SecondScreenRefusal("TARGET_CHANGED")
            } else {
                hierarchy.nodes.firstOrNull { it.handle.isFocused && it.handle.isEditable }?.handle
                    ?: throw SecondScreenRefusal("NO_EDITOR")
            }
            if (!editor.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, arguments)) {
                throw SecondScreenRefusal("NOT_EDITABLE")
            }
        }
    }

    /**
     * Reads the window in front. Only one such reader may be connected on the phone, and the main
     * screen's `uiautomator` fallback is one, so it is held just for the read.
     */
    private fun <T> readNodes(current: Session, use: (CollectedHierarchy) -> T): T {
        val thread = HandlerThread("second-screen-nodes").apply { start() }
        val automation = UiAutomation::class.java
            .getDeclaredConstructor(Looper::class.java, Class.forName("android.app.IUiAutomationConnection"))
            .apply { isAccessible = true }
            .newInstance(
                thread.looper,
                Class.forName("android.app.UiAutomationConnection").getDeclaredConstructor().newInstance(),
            )
        try {
            UiAutomation::class.java.getMethod("connect", Int::class.javaPrimitiveType)
                .invoke(automation, UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES)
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
            val front = root ?: throw SecondScreenRefusal("NO_APP")
            return use(collectHierarchy(front, SystemClock.elapsedRealtime() + NODES_TIMEOUT_MS))
        } finally {
            runCatching { UiAutomation::class.java.getMethod("disconnect").invoke(automation) }
            thread.quitSafely()
        }
    }

    private fun requireSession(): Session = session
        ?: throw SecondScreenRefusal(if (stoppedByUser) "STOPPED_BY_USER" else "NOT_OPEN")

    /** A dark second screen still answers "delivered" to input that went nowhere, so it is checked first. */
    private fun requireReady(): Session = requireSession().also {
        if (it.dark) throw SecondScreenRefusal("WITH_USER")
        // Its display is in a group of its own, which need not sleep with the phone.
        if (!powerManager.isInteractive || it.display.display.state != Display.STATE_ON) throw SecondScreenRefusal("PHONE_SCREEN_OFF")
    }

    private fun requireApp(current: Session) {
        if (userTurn(current) != null) throw SecondScreenRefusal("WITH_USER")
        if (top(current) == null) throw SecondScreenRefusal("NO_APP")
    }

    /** [app] is the name the task opens by; the page in front may belong to another package. */
    private class FrontTask(val id: Int, val app: String, val packageNames: Set<String>, val activity: String?)

    private fun top(current: Session): FrontTask? =
        runningTasks().firstOrNull { taskField("displayId", it) == current.displayId }?.let(::frontTask)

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

    private fun await(timeoutMs: Long, condition: () -> Boolean): Boolean {
        val deadline = SystemClock.uptimeMillis() + timeoutMs
        while (true) {
            if (stopping) throw SecondScreenRefusal("STOPPED_BY_USER")
            if (condition()) return true
            if (SystemClock.uptimeMillis() >= deadline) return false
            SystemClock.sleep(POLL_MS)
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

    private fun JsonObjectBuilder.common(current: Session?) {
        put("answer", ++answers)
        put("open", current != null)
        if (current == null) {
            put("stopped_by_user", stoppedByUser)
            put("finished_by_user", finishedByUser)
            return
        }
        put("stopped_by_user", stoppedByUser)
        put("generation", current.generation)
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
            put("main_screen_app", lent.app)
            lent.message?.let { put("message", it) }
            return
        }
        top(current)?.let { task ->
            put("app", task.app)
            put("task_id", task.id)
            put("foreground", buildJsonObject {
                put("package", task.packageNames.first())
                task.activity?.let { put("activity", it) }
            })
            put("borrowed", task.id in current.borrowed)
        }
    }

    private fun JsonObject.string(key: String) =
        requireNotNull(get(key)?.jsonPrimitive?.contentOrNull) { "missing $key" }
    private fun JsonObject.boolean(key: String) =
        requireNotNull(get(key)?.jsonPrimitive?.booleanOrNull) { "missing $key" }
    private fun JsonObject.int(key: String) = requireNotNull(get(key)?.jsonPrimitive?.intOrNull) { "missing $key" }
    private fun JsonObject.long(key: String) = requireNotNull(get(key)?.jsonPrimitive?.longOrNull) { "missing $key" }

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
        const val INJECT_WAIT_FOR_FINISH = 2
        const val MAX_IMAGES = 3
        const val MAX_TASKS = 100
        const val JPEG_QUALITY = 85
        const val TAP_MS = 60L
        const val LONG_PRESS_MS = 700L
        const val SWIPE_STEP_MS = 12L
        const val MAX_SWIPE_MS = 10_000L
        const val REACTION_MS = 600L
        const val REACTION_FRAMES = 3L
        const val STILL_MS = 300L
        const val STILL_TIMEOUT_MS = 1_200L
        const val POLL_MS = 40L
        const val LAUNCH_TIMEOUT_MS = 8_000L
        const val MOVE_TIMEOUT_MS = 3_000L
        const val NODES_TIMEOUT_MS = 3_000L
        const val COMMAND_TIMEOUT_MS = 10_000L
        const val WAKE_TIMEOUT_MS = 1_000L
    }
}
