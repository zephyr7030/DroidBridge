@file:SuppressLint("PrivateApi", "DiscouragedPrivateApi")

package com.droidbridge.secondscreen

import android.annotation.SuppressLint
import android.graphics.PointF
import android.hardware.input.InputManager
import android.os.Build
import android.os.SystemClock
import android.util.Log
import android.view.Display
import android.view.InputDevice
import android.view.InputEvent
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.view.MotionEvent
import kotlin.math.cos
import kotlin.math.sin
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

/** Why the device did not do what was asked; the Runtime knows each [reason]. */
class ScreenRefusal(val reason: String) : Exception(reason)

/**
 * Touches and keys for one display, the main or the second one. Injecting them needs the shell's or
 * root's identity. Every event names [displayId], so none of them reaches another display.
 */
class ScreenInput(private val displayId: Int, private val stopped: () -> Boolean) {
    fun perform(request: JsonObject) {
        // It may have been stopped while it waited for its turn.
        pause(0)
        when (val operation = request.string("operation")) {
            "tap" -> touch(request.int("x"), request.int("y"), TAP_MS)
            "long_press" -> touch(request.int("x"), request.int("y"), LONG_PRESS_MS)
            "multi_tap" -> multiTap(request.int("x"), request.int("y"), request.int("count"))
            "swipe" -> swipe(request, holdMs = 0)
            "drag" -> swipe(request, LONG_PRESS_MS)
            "two_fingers" -> twoFingers(request)
            "key" -> key(request.int("key_code"), request.int("meta_state"))
            "type" -> type(request.string("text"))
            else -> throw IllegalArgumentException("unknown input $operation")
        }
    }

    private fun touch(x: Int, y: Int, holdMs: Long) = gesture(listOf(PointF(x.toFloat(), y.toFloat()))) { pause(holdMs) }

    private fun multiTap(x: Int, y: Int, count: Int) {
        for (tap in 1..count) {
            touch(x, y, TAP_MS)
            if (tap < count) pause(TAP_GAP_MS)
        }
    }

    /** Waits [holdMs] on both ends, so that an item is picked up first and dropped, not thrown. */
    private fun swipe(request: JsonObject, holdMs: Long) {
        val from = PointF(request.int("from_x").toFloat(), request.int("from_y").toFloat())
        val to = PointF(request.int("to_x").toFloat(), request.int("to_y").toFloat())
        gesture(listOf(from)) {
            pause(holdMs)
            glide(request.long("duration_ms")) { part ->
                listOf(PointF(from.x + (to.x - from.x) * part, from.y + (to.y - from.y) * part))
            }
            if (holdMs > 0) pause(DROP_HOLD_MS)
        }
    }

    private fun twoFingers(request: JsonObject) {
        val path = TwoFingerPath(request)
        gesture(path.at(0f)) { glide(request.long("duration_ms"), path::at) }
    }

    /** Presses a finger on each of [points], and lifts them after [hold]. A stop cancels them, which apps do not take as a press. */
    private fun gesture(points: List<PointF>, hold: Fingers.() -> Unit) {
        val fingers = Fingers(points)
        var lifted = false
        try {
            // What takes the press may close because of it, so only the press itself can be refused.
            repeat(points.size) { if (!fingers.press()) throw ScreenRefusal("INPUT_REFUSED") }
            fingers.hold()
            repeat(points.size) { fingers.lift() }
            lifted = true
        } finally {
            if (!lifted) fingers.send(MotionEvent.ACTION_CANCEL, INJECT_ASYNC)
        }
    }

    private inner class Fingers(private var points: List<PointF>) {
        private val down = SystemClock.uptimeMillis()
        private var pressed = 0

        fun press(): Boolean {
            pressed++
            return send(action(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN))
        }

        fun lift() {
            send(action(MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP))
            pressed--
        }

        /** Follows [path], from 0 to 1, for [durationMs]. */
        fun glide(durationMs: Long, path: (Float) -> List<PointF>) {
            val start = SystemClock.uptimeMillis()
            val duration = durationMs.coerceIn(1, MAX_MOVE_MS)
            while (true) {
                val part = ((SystemClock.uptimeMillis() - start).toFloat() / duration).coerceAtMost(1f)
                points = path(part)
                send(MotionEvent.ACTION_MOVE)
                if (part == 1f) return
                pause(MOVE_STEP_MS)
            }
        }

        /** The latest finger's part in [first] when it is the only one, otherwise in [further]. */
        private fun action(first: Int, further: Int) =
            if (pressed == 1) first else further or (pressed - 1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT)

        fun send(action: Int, mode: Int = INJECT_WAIT_FOR_FINISH): Boolean {
            val event = MotionEvent.obtain(
                down, SystemClock.uptimeMillis(), action, pressed,
                Array(pressed) { index ->
                    MotionEvent.PointerProperties().apply {
                        id = index
                        toolType = MotionEvent.TOOL_TYPE_FINGER
                    }
                },
                Array(pressed) { index ->
                    MotionEvent.PointerCoords().apply {
                        x = points[index].x
                        y = points[index].y
                        pressure = 1f
                        size = 1f
                    }
                },
                0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0,
            )
            try {
                return inject(event, mode)
            } finally {
                event.recycle()
            }
        }
    }

    /** Presses [code] while the modifier keys that [metaState] names are held down. */
    private fun key(code: Int, metaState: Int) {
        val down = SystemClock.uptimeMillis()
        val held = ArrayDeque<Modifier>()
        fun send(action: Int, code: Int): Boolean = inject(
            KeyEvent(
                down, SystemClock.uptimeMillis(), action, code, 0,
                held.fold(metaState and MODIFIER_BITS.inv()) { state, modifier -> state or modifier.state },
                KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD,
            ),
        )
        try {
            for (modifier in heldFor(metaState)) {
                held.addLast(modifier)
                if (!send(KeyEvent.ACTION_DOWN, modifier.code)) throw ScreenRefusal("INPUT_REFUSED")
            }
            if (!send(KeyEvent.ACTION_DOWN, code)) throw ScreenRefusal("INPUT_REFUSED")
            send(KeyEvent.ACTION_UP, code)
        } finally {
            while (held.isNotEmpty()) send(KeyEvent.ACTION_UP, held.removeLast().code)
        }
    }

    /** Types [text] into whatever has input focus, by keys where a keyboard has one for each character. */
    private fun type(text: String) {
        val events = KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD).getEvents(text.toCharArray())
            // No keyboard has keys for it, such as Chinese or an emoji.
            ?: return ScreenReader(displayId, stopped).read { it.focusedEditor().insertText(text) }
        // Android drops events that were made long before they arrive.
        fun send(event: KeyEvent) = inject(KeyEvent.changeTimeRepeat(event, SystemClock.uptimeMillis(), 0))
        val held = ArrayDeque<KeyEvent>()
        try {
            for (event in events) {
                if (event.action == KeyEvent.ACTION_DOWN) {
                    pause(0)
                    held.addLast(event)
                    if (!send(event)) throw ScreenRefusal("INPUT_REFUSED")
                } else {
                    if (send(event)) held.removeAll { it.keyCode == event.keyCode }
                }
            }
        } finally {
            // A character may need Shift, which must not stay down when the text ends early.
            while (held.isNotEmpty()) send(KeyEvent.changeAction(held.removeLast(), KeyEvent.ACTION_UP))
        }
    }

    private fun pause(ms: Long) {
        val end = SystemClock.uptimeMillis() + ms
        while (true) {
            if (stopped()) throw ScreenRefusal(STOPPED_BY_USER)
            val left = end - SystemClock.uptimeMillis()
            if (left <= 0) return
            SystemClock.sleep(minOf(left, STOP_POLL_MS))
        }
    }

    private fun inject(event: InputEvent, mode: Int = INJECT_WAIT_FOR_FINISH): Boolean {
        setDisplayId.invoke(event, displayId)
        return injectInputEvent.invoke(inputManager, event, mode) == true
    }

    /** A modifier key and the state it gives the other keys while it is held. */
    class Modifier(val code: Int, val state: Int)

    companion object {
        const val STOPPED_BY_USER = "STOPPED_BY_USER"
        private const val INJECT_ASYNC = 0
        private const val INJECT_WAIT_FOR_FINISH = 2
        const val TAP_MS = 60L

        /** Longer than two taps must be apart, and shorter than a double tap allows. */
        const val TAP_GAP_MS = 80L
        const val LONG_PRESS_MS = 700L
        const val DROP_HOLD_MS = 200L
        private const val MOVE_STEP_MS = 12L
        private const val MAX_MOVE_MS = 10_000L
        private const val STOP_POLL_MS = 40L

        private val setDisplayId by lazy {
            InputEvent::class.java.getMethod("setDisplayId", Int::class.javaPrimitiveType)
        }
        private val inputManager by lazy {
            // Android 14 moved the instance that a process has without a context.
            val owner = if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                InputManager::class.java
            } else {
                Class.forName("android.hardware.input.InputManagerGlobal")
            }
            owner.getMethod("getInstance").invoke(null)
        }
        private val injectInputEvent by lazy {
            inputManager.javaClass
                .getMethod("injectInputEvent", InputEvent::class.java, Int::class.javaPrimitiveType)
        }

        /** Generic state, left key, right key. */
        private val MODIFIERS = listOf(
            Triple(
                KeyEvent.META_SHIFT_ON,
                Modifier(KeyEvent.KEYCODE_SHIFT_LEFT, KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON),
                Modifier(KeyEvent.KEYCODE_SHIFT_RIGHT, KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_RIGHT_ON),
            ),
            Triple(
                KeyEvent.META_ALT_ON,
                Modifier(KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.META_ALT_ON or KeyEvent.META_ALT_LEFT_ON),
                Modifier(KeyEvent.KEYCODE_ALT_RIGHT, KeyEvent.META_ALT_ON or KeyEvent.META_ALT_RIGHT_ON),
            ),
            Triple(
                KeyEvent.META_CTRL_ON,
                Modifier(KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON),
                Modifier(KeyEvent.KEYCODE_CTRL_RIGHT, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_RIGHT_ON),
            ),
            Triple(
                KeyEvent.META_META_ON,
                Modifier(KeyEvent.KEYCODE_META_LEFT, KeyEvent.META_META_ON or KeyEvent.META_META_LEFT_ON),
                Modifier(KeyEvent.KEYCODE_META_RIGHT, KeyEvent.META_META_ON or KeyEvent.META_META_RIGHT_ON),
            ),
        )
        private val MODIFIER_BITS = MODIFIERS.fold(0) { all, (_, left, right) -> all or left.state or right.state }

        /** The keys that [metaState] stands for, in press order; one that names no side is the left key. */
        fun heldFor(metaState: Int): List<Modifier> = MODIFIERS.flatMap { (generic, left, right) ->
            val rightHeld = metaState and right.state and generic.inv() != 0
            val leftHeld = metaState and left.state and generic.inv() != 0 || metaState and generic != 0 && !rightHeld
            listOfNotNull(left.takeIf { leftHeld }, right.takeIf { rightHeld })
        }
    }
}

/** Two fingers on opposite sides of a centre, which move apart, together or around it. */
class TwoFingerPath(request: JsonObject) {
    private val x = request.int("x")
    private val y = request.int("y")
    private val from = request.int("from_radius")
    private val to = request.int("to_radius")
    private val degrees = request.int("degrees")

    /** Where both are at [part] of the way, from 0 to 1. */
    fun at(part: Float): List<PointF> {
        val radius = from + (to - from) * part
        val angle = Math.toRadians(START_DEGREES + degrees * part.toDouble())
        val offset = PointF((radius * cos(angle)).toFloat(), (radius * sin(angle)).toFloat())
        return listOf(PointF(x - offset.x, y - offset.y), PointF(x + offset.x, y + offset.y))
    }

    private companion object {
        const val START_DEGREES = -45.0
    }
}

/** One input for the main screen, which [stop] ends from another thread. */
class MainScreenInput {
    @Volatile
    private var stopped = false

    /** Empty facts when it was delivered. */
    fun execute(request: JsonObject): JsonObject = buildJsonObject {
        try {
            ScreenInput(Display.DEFAULT_DISPLAY) { stopped }.perform(request)
        } catch (error: Exception) {
            if (error !is ScreenRefusal) Log.w(LOG_TAG, "main screen input failed", error)
            put("refused", (error as? ScreenRefusal)?.reason ?: "FAILED")
        }
    }

    fun stop() {
        stopped = true
    }

    private companion object {
        const val LOG_TAG = "DroidBridgeInput"
    }
}

internal fun JsonObject.string(key: String) =
    requireNotNull(get(key)?.jsonPrimitive?.contentOrNull) { "missing $key" }
internal fun JsonObject.boolean(key: String) =
    requireNotNull(get(key)?.jsonPrimitive?.booleanOrNull) { "missing $key" }
internal fun JsonObject.int(key: String) = requireNotNull(get(key)?.jsonPrimitive?.intOrNull) { "missing $key" }
internal fun JsonObject.long(key: String) = requireNotNull(get(key)?.jsonPrimitive?.longOrNull) { "missing $key" }
