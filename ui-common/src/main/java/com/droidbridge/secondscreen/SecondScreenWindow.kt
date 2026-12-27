package com.droidbridge.secondscreen

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.TimeInterpolator
import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.content.Context
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorSpace
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.graphics.drawable.RippleDrawable
import android.hardware.HardwareBuffer
import android.hardware.display.DisplayManager
import android.os.Build
import android.os.Bundle
import android.os.DeadObjectException
import android.os.PowerManager
import android.os.SystemClock
import android.text.TextUtils
import android.util.TypedValue
import android.view.Display
import android.view.Gravity
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.ViewConfiguration
import android.view.WindowInsets
import android.view.WindowManager
import android.view.animation.LinearInterpolator
import android.view.animation.PathInterpolator
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import android.window.TrustedPresentationThresholds
import androidx.annotation.StringRes
import androidx.core.view.ViewCompat
import com.droidbridge.ui.R
import java.util.function.Consumer
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

/** Where the small window comes to rest once the user lets go of it. */
object SecondScreenPlacement {
    enum class Side { LEFT, RIGHT }

    /** The window always rests at the edge [side]. */
    data class Rest(val side: Side, val hidden: Boolean)

    /**
     * A throw from elsewhere stops at the edge, however fast; the window hides when it is thrown
     * outward from the edge it was [at], or pushed well over one and let go there.
     */
    fun release(left: Int, width: Int, screen: Int, velocity: Float, at: Side?): Rest {
        val side = if (left + velocity * REACH_SECONDS + width / 2 < screen / 2) Side.LEFT else Side.RIGHT
        fun beyond(left: Int) = if (side == Side.LEFT) -left else left + width - screen
        val thrown = (if (side == Side.LEFT) -velocity else velocity) > width
        val hidden = if (thrown) {
            at == side && beyond(aim(left, velocity)) > width * THROWN_PART
        } else {
            beyond(left) > width * PUSHED_PART
        }
        return Rest(side, hidden)
    }

    /** The edge the window is at, when it is no further than [near] from it. */
    fun edge(left: Int, width: Int, screen: Int, near: Int): Side? = when {
        left <= near -> Side.LEFT
        screen - left - width <= near -> Side.RIGHT
        else -> null
    }

    /**
     * The way from where the window was let go to its rest. A throw that ends where [aim] says just
     * slows down; one cut short by an edge gives a little there.
     */
    class Glide(from: Int, private val to: Int, velocity: Float, give: Float) {
        private val away = (from - to).toFloat()
        private val pull: Float

        init {
            val most = (abs(away) + give) / THROW_SECONDS
            pull = velocity.coerceIn(-most, most) + away / THROW_SECONDS
        }

        fun at(seconds: Float): Int =
            if (seconds >= GLIDE_SECONDS) to
            else to + ((away + pull * seconds) * exp(-seconds / THROW_SECONDS)).roundToInt()

        /** How long until it has come as far as [place]. */
        fun reaches(place: Int): Float =
            generateSequence(0f) { it + STEP_SECONDS }.first { it >= GLIDE_SECONDS || at(it) <= place }
    }

    fun aim(from: Int, velocity: Float): Int = from + (velocity * THROW_SECONDS).roundToInt()

    const val GLIDE_SECONDS = 0.6f
    private const val THROW_SECONDS = 0.08f
    private const val STEP_SECONDS = 0.008f

    /** How far ahead a throw counts when the side is chosen: a short flick crosses the screen. */
    private const val REACH_SECONDS = 0.2f
    private const val THROWN_PART = 0.25f
    private const val PUSHED_PART = 1f / 3
}

/**
 * The user's view of the second screen: its live picture, or what the agent asks them to do while
 * they have its app. A tap switches the picture between two sizes; dragging moves the window, and
 * over an edge hides it to a tab. A light runs along its edge for as long as it is there. It goes
 * while the agent does nothing, and comes back as the user left it.
 *
 * An agent on the main screen gets one of its own, a line that names it and carries Stop.
 */
class SecondScreenWindow private constructor(
    private val context: Context,
    private val scope: CoroutineScope,
    private val notice: SecondScreenNotice?,
    /** The accessibility service whose windows nothing covers or hides; null for an ordinary one. */
    private val service: Context?,
    private val windows: MainScreenWindows,
) {
    constructor(context: Context, scope: CoroutineScope, notice: SecondScreenNotice, windows: MainScreenWindows) :
        this(context, scope, notice, service = null, windows)

    constructor(context: Context, scope: CoroutineScope, service: Context?, windows: MainScreenWindows) :
        this(context, scope, notice = null, service, windows)

    interface Source {
        fun frame(afterFrame: Long): Bundle
        fun act(operation: String)

        /** Asks again whose turn it is: the user may open or close the app without this window. */
        suspend fun refresh()
    }

    sealed interface State {
        /** [returned]: the user gave the app back, and no agent has used it since. */
        data class Working(val returned: Boolean, val agent: String?) : State

        /** [closes]: their Done closes the app instead of giving it back. One they had open before stays open. */
        data class UserTurn(val message: String?, val closes: Boolean) : State
        data object Empty : State

        /** The agent has done nothing for a while; the second screen stays open for its next step. */
        data object Resting : State

        /** The agent works on the main screen, which the user sees anyway. */
        data class MainScreen(val agent: String?) : State

        companion object {
            /** Null when no second screen is open. */
            fun of(facts: JsonObject): State? = when {
                !facts.flag("open") -> null
                facts.flag("resting") -> Resting
                facts.flag("waiting") -> UserTurn(
                    facts["message"]?.jsonPrimitive?.contentOrNull?.trim()?.trimEnd(*SENTENCE_END)?.ifEmpty { null },
                    closes = facts.flag("closes") && !facts.flag("borrowed"),
                )
                "app" in facts -> Working(
                    returned = facts.flag("returned"),
                    agent = facts["agent"]?.jsonPrimitive?.contentOrNull?.trim()?.ifEmpty { null },
                )
                else -> Empty
            }

            private fun JsonObject.flag(key: String) = get(key)?.jsonPrimitive?.booleanOrNull == true

            /** The window goes on with the sentence. */
            private val SENTENCE_END = "。.，,！!；;：: ".toCharArray()
        }
    }

    private val powerManager = context.getSystemService(PowerManager::class.java)
    private val windowType =
        if (service == null) WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
        else WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY
    private val windowContext by lazy {
        val phone = context.getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)
        (service ?: context).createWindowContext(phone, windowType, null)
    }
    private val windowManager by lazy { windowContext.getSystemService(WindowManager::class.java) }

    /** One answer of a user service: sessions follow each other, and each counts its own answers. */
    data class Answer(val session: Long, val number: Long) : Comparable<Answer> {
        override fun compareTo(other: Answer) = compareValuesBy(this, other, Answer::session, Answer::number)

        companion object {
            /** Nothing the lost [session] still answers comes after this. */
            fun last(session: Long) = Answer(session, Long.MAX_VALUE)
        }
    }

    @Volatile
    private var source: Source? = null
    private var act: ((String) -> Unit)? = null
    private var latest = Answer(0, 0)
    private var shown: Shown? = null

    /** How the user left a window that has gone for now. */
    private var placement: Placement? = null
    private var updates: Job? = null
    private var turnAt = 0L
    private var seen = false

    private class Placement(
        val side: SecondScreenPlacement.Side, val hidden: Boolean, val large: Boolean, val y: Int,
    )

    /**
     * Shows [state], or no window without one. An [answer] older than the one shown changes nothing.
     * Throws when Android refuses the window.
     */
    suspend fun show(answer: Answer, state: State?, next: Source) = withContext(Dispatchers.Main) {
        if (answer < latest) return@withContext
        latest = answer
        if (state == null) {
            remove()
            return@withContext
        }
        if (state == State.Resting) {
            if (shown != null) rest(next)
            return@withContext
        }
        source = next
        act = next::act
        if (shown == null) {
            attach { latest == answer }?.let {
                updates?.cancel()
                updates = scope.launch(Dispatchers.Default) { follow(it) }
            }
        }
        // A newer answer has decided about the window meanwhile.
        if (latest != answer) return@withContext
        val view = shown ?: return@withContext
        if (notice != null && (state is State.Working || !notice.shown)) {
            val agent = (state as? State.Working)?.agent ?: string(R.string.second_screen_agent)
            notice.show(string(R.string.second_screen_in_use, agent)) { source?.act("stop") }
        }
        if (view.render(state) && state is State.UserTurn) {
            turnAt = SystemClock.uptimeMillis()
            seen = false
        }
    }

    /** Throws when Android refuses the window. */
    suspend fun showMainScreen(agent: String?, stop: () -> Unit) = withContext(Dispatchers.Main) {
        act = { stop() }
        (shown ?: attach(R.string.agent_notice_channel))?.render(State.MainScreen(agent))
    }

    /** Whether the user can see it, or null where Android cannot tell. */
    suspend fun presented(): StateFlow<Boolean>? = withContext(Dispatchers.Main) { shown?.presented }

    /** The next one is where the user left this one. */
    suspend fun close() = withContext(Dispatchers.Main) { remove(shown?.placed ?: placement) }

    /**
     * Whether the user has seen the latest [State.UserTurn], or null where Android cannot tell. An
     * app may hide every floating window while it is in front, as Settings and payment pages do.
     */
    suspend fun messageSeen(): Boolean? = withContext(Dispatchers.Main) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) return@withContext null
        val view = shown
        val presented = view?.presented
        if (!seen && source != null && presented != null && view.state is State.UserTurn) {
            // Until the app has come to the front, the answer is about the one before it.
            delay(turnAt + APP_SWITCH_MS - SystemClock.uptimeMillis())
            withTimeoutOrNull(turnAt + 2 * APP_SWITCH_MS - SystemClock.uptimeMillis()) { presented.first { it } }
            if (presented.value && view.state is State.UserTurn) seen = true
            if (!seen && view.isAside) return@withContext null
        }
        seen
    }

    /** What the user can see of the second screen, or null where Android cannot tell. */
    data class Sight(val window: Boolean?, val notice: Boolean)

    suspend fun sight(): Sight = withContext(Dispatchers.Main) {
        val since = shown?.takeIf { it.presented != null }?.unseenSince
        Sight(
            window = when {
                shown?.presented?.value == true -> true
                // It may still be on its way in, or the shade may have passed over it.
                since == null || shown?.isAside == true || SystemClock.uptimeMillis() - since < APP_SWITCH_MS -> null
                else -> false
            },
            notice = notice?.visible == true,
        )
    }

    fun hide() {
        scope.launch(Dispatchers.Main) { remove() }
    }

    fun onSessionLost(session: Long) {
        scope.launch(Dispatchers.Main) {
            // A later session may have shown its own window by now.
            if (latest.session > session) return@launch
            latest = Answer.last(session)
            remove()
        }
    }

    /** Nothing but [next] tells that the second screen has ended meanwhile. */
    private fun rest(next: Source) {
        remove(shown?.placed)
        updates = scope.launch(Dispatchers.Default) {
            while (isActive) {
                delay(DARK_POLL_MS)
                if (powerManager.isInteractive) next.refresh()
            }
        }
    }

    private fun remove(left: Placement? = null) {
        placement = left
        source = null
        act = null
        updates?.cancel()
        updates = null
        shown?.let { view ->
            view.glide?.cancel()
            // A delayed removal ends the hardware drawing first, and a frame still due then fails on the picture.
            runCatching { windowManager.removeViewImmediate(view) }
            windows.leave(view)
        }
        shown = null
        notice?.remove()
    }

    /** Null when it was no longer [wanted], or there was one, by the time it could be shown. */
    private suspend fun attach(
        @StringRes title: Int = R.string.second_screen_title,
        wanted: () -> Boolean = { true },
    ): Shown? {
        val next = Shown()
        next.params.title = string(title)
        try {
            windows.enter(next)
            if (shown == null && wanted()) {
                windowManager.addView(next, next.params)
                shown = next
            }
        } finally {
            if (shown !== next) windows.leave(next)
        }
        return next.takeIf { shown === next }
    }

    private suspend fun follow(view: Shown) {
        var last = 0L
        var polls = 0
        while (scope.isActive) {
            if (!powerManager.isInteractive) {
                delay(DARK_POLL_MS)
                continue
            }
            val current = source ?: return
            val frame = try {
                current.frame(last)
            } catch (_: DeadObjectException) {
                return withContext(Dispatchers.Main) { if (source === current) remove() }
            } catch (error: Exception) {
                if (error is CancellationException) throw error
                // The second screen may still be open, and the user needs this to stop it.
                delay(DARK_POLL_MS)
                continue
            }
            if (!frame.getBoolean("open")) {
                // Another may have opened since; its answer decides whether the window goes.
                current.refresh()
                delay(POLL_MS)
                continue
            }
            last = frame.getLong("frames", last)
            frame.classLoader = HardwareBuffer::class.java.classLoader
            frame.getParcelable("buffer", HardwareBuffer::class.java)?.use { buffer ->
                Bitmap.wrapHardwareBuffer(buffer, ColorSpace.get(ColorSpace.Named.SRGB))?.let { bitmap ->
                    withContext(Dispatchers.Main) { view.picture.setImageBitmap(bitmap) }
                }
            }
            if (++polls % REFRESH_POLLS == 0) source?.refresh()
            delay(POLL_MS)
        }
    }

    @SuppressLint("ViewConstructor", "RtlHardcoded")
    private inner class Shown : FrameLayout(windowContext), MainScreenWindows.Movable {
        val picture = ImageView(windowContext).apply {
            scaleType = ImageView.ScaleType.FIT_XY
            contentDescription = string(R.string.second_screen_picture)
            setOnClickListener { resize(!large) }
        }
        private val returnedNote = text(NOTE_SP).apply {
            text = string(R.string.second_screen_returned)
            setBackgroundColor(SHADE)
            setPadding(dp(8), dp(6), dp(8), dp(6))
        }
        private val worker = text(WORKER_SP).apply {
            gravity = Gravity.CENTER
            setSingleLine()
            setBackgroundColor(SHADE)
            setPadding(dp(WORKER_SIDE_DP), dp(3), dp(WORKER_SIDE_DP), dp(3))
        }
        private val live = FrameLayout(windowContext).apply {
            addView(picture, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
            addView(worker, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT, Gravity.TOP))
            addView(
                LinearLayout(windowContext).apply {
                    orientation = LinearLayout.VERTICAL
                    Android13SecondScreen.note(text(WORKER_SP))?.let { note ->
                        note.setBackgroundColor(SHADE)
                        note.setPadding(dp(WORKER_SIDE_DP), dp(3), dp(WORKER_SIDE_DP), dp(3))
                        addView(note)
                    }
                    addView(returnedNote)
                    addView(
                        row(
                            choice(R.string.second_screen_stop, "stop", SHADE),
                            choice(R.string.second_screen_take, "take", SHADE),
                        ).apply { setPadding(dp(4), 0, dp(4), dp(4)) },
                    )
                },
                LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT, Gravity.BOTTOM),
            )
        }

        private val request = text(REQUEST_SP).apply {
            maxLines = REQUEST_LINES
            ellipsize = TextUtils.TruncateAt.END
            setPadding(dp(16), dp(16), dp(16), dp(8))
        }
        private val done = choice(R.string.second_screen_done, "done", Color.WHITE)
        private val turn = LinearLayout(windowContext).apply {
            orientation = LinearLayout.VERTICAL
            addView(request, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
            addView(
                row(choice(R.string.second_screen_stop, "stop", FAINT), done).apply {
                    setPadding(dp(8), 0, dp(8), dp(8))
                },
                LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT),
            )
        }

        private val mainWorker = text(WORKER_SP).apply {
            gravity = Gravity.CENTER
            setSingleLine()
            setPadding(dp(WORKER_SIDE_DP), dp(6), dp(WORKER_SIDE_DP), 0)
        }
        private val main = LinearLayout(windowContext).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            addView(mainWorker, LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT))
            val stop = choice(R.string.second_screen_stop, "stop", FAINT, WORKER_SP)
            val words = stop.paint.measureText(stop.text.toString()) + stop.paddingLeft + stop.paddingRight
            addView(stop, LinearLayout.LayoutParams(maxOf(words.roundToInt() + 1, dp(TOUCH_DP)), dp(TOUCH_DP)))
        }

        private val tab = ImageView(windowContext).apply {
            setImageResource(R.drawable.ic_chevron_right)
            scaleType = ImageView.ScaleType.CENTER
            contentDescription = string(R.string.second_screen_show)
            setOnClickListener { enter() }
            // Without it, pulling the tab out would be the system's Back gesture.
            systemGestureExclusionRects = listOf(Rect(0, 0, dp(TAB_WIDTH_DP), dp(TAB_HEIGHT_DP)))
        }

        val params = WindowManager.LayoutParams(
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.WRAP_CONTENT,
            windowType,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED or
                WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = gravityAt(placement?.side)
            y = placement?.y ?: dp(TOP_DP)
            fitInsetsTypes = 0
            layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
            // Otherwise the system animates each of the steps this window is moved by.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) setCanPlayMoveAnimation(false)
        }
        var glide: ValueAnimator? = null
        private val glow = SecondScreenGlow(this, dp(CORNER_DP).toFloat(), windowContext.resources.displayMetrics.density)

        /** Null on Android versions that do not report it. */
        val presented: MutableStateFlow<Boolean>? =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) MutableStateFlow(false) else null
        var unseenSince = SystemClock.uptimeMillis()
            private set
        private val onPresented = Consumer<Boolean> {
            presented?.value = it
            unseenSince = SystemClock.uptimeMillis()
        }
        var state: State? = null
            private set
        private var side = placement?.side ?: SecondScreenPlacement.Side.RIGHT
        private var hidden = placement?.hidden ?: (notice != null && SecondScreenStart(context.filesDir).collapsed)
        private var leaving = false
        private var large = false
        val placed get() = Placement(side, hidden || leaving, large, params.y)

        private val slop = ViewConfiguration.get(windowContext).scaledTouchSlop
        private var speed: VelocityTracker? = null
        private var dragging = false
        private var startX = 0f
        private var startY = 0f
        private var fromX = 0
        private var fromY = 0
        private var fromEdge: SecondScreenPlacement.Side? = null

        init {
            layoutDirection = LAYOUT_DIRECTION_LTR
            background = rounded(SURFACE, CORNER_DP)
            clipToOutline = true
            addView(live)
            addView(turn, LayoutParams(dp(TURN_WIDTH_DP), LayoutParams.WRAP_CONTENT))
            addView(main, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT))
            addView(tab, LayoutParams(dp(TAB_WIDTH_DP), dp(TAB_HEIGHT_DP)))
            for (view in listOf(picture, request, mainWorker)) {
                ViewCompat.addAccessibilityAction(view, string(R.string.second_screen_hide)) { _, _ ->
                    leave()
                    true
                }
            }
            resize(large = placement?.large == true)
        }

        override fun onAttachedToWindow() {
            super.onAttachedToWindow()
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) return
            windowManager.registerTrustedPresentationListener(
                windowToken, TrustedPresentationThresholds(0.5f, 0.5f, 100), windowContext.mainExecutor, onPresented,
            )
        }

        override fun onDetachedFromWindow() {
            super.onDetachedFromWindow()
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) return
            windowManager.unregisterTrustedPresentationListener(onPresented)
        }

        /** Returns whether it now says something else. */
        fun render(next: State): Boolean {
            if (next == state) return false
            state = next
            var entering = false
            when (next) {
                is State.Working -> {
                    returnedNote.visibility = if (next.returned) VISIBLE else GONE
                    worker.visibility = if (next.returned) GONE else VISIBLE
                    nameWorker()
                }
                is State.UserTurn -> {
                    val message = next.message ?: string(R.string.second_screen_turn_default)
                    val told = string(R.string.second_screen_done) in message
                    request.text = when {
                        next.closes -> string(
                            if (told) R.string.second_screen_last_turn_told else R.string.second_screen_last_turn,
                            message,
                        )
                        told -> message
                        else -> string(R.string.second_screen_turn, message)
                    }
                    // They would otherwise not learn that it is their turn.
                    entering = hidden || leaving
                }
                State.Empty -> request.text = string(R.string.second_screen_empty)
                State.Resting -> error("nothing is shown of it")
                is State.MainScreen -> {
                    val name = next.agent ?: string(R.string.second_screen_agent)
                    val room = dp(MAIN_WORKER_DP).toFloat()
                    val shown = TextUtils.ellipsize(name, mainWorker.paint, room, TextUtils.TruncateAt.END)
                    mainWorker.text = string(R.string.second_screen_working, shown)
                }
            }
            done.visibility = if (next is State.UserTurn) VISIBLE else GONE
            if (entering) enter() else arrange()
            return true
        }

        val isAside get() = params.alpha == 0f

        private val comeBack = Runnable {
            if (isAside) unseenSince = SystemClock.uptimeMillis()
            params.alpha = 1f
            params.flags = params.flags and WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE.inv()
            update()
        }

        /**
         * Returns whether it was in the way. It comes back a little later, so that it stays away
         * between the steps of one action, and in any case when nobody calls it back.
         */
        override fun stepAside(aside: Boolean): Boolean {
            removeCallbacks(comeBack)
            postDelayed(comeBack, if (aside) LONGEST_ASIDE_MS else COME_BACK_MS)
            if (!aside || isAside) return false
            params.alpha = 0f
            params.flags = params.flags or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
            update()
            return true
        }

        /** Goes on as the finger threw it, out over the edge it is at, and leaves the tab there. */
        private fun leave(velocityX: Float = 0f, velocityY: Float = 0f) {
            leaving = true
            // Aimed past its place, so that it does not crawl over the last part.
            glide(-width * 5 / 4, params.y.coerceIn(heights()), velocityX, velocityY, until = -width) {
                leaving = false
                hidden = true
                params.x = -dp(TAB_WIDTH_DP)
                arrange()
                enter(params.x)
            }
        }

        /** Moves as a thrown window does, to its rest or only [until] it has come that far. */
        private fun glide(
            x: Int, y: Int, velocityX: Float, velocityY: Float, until: Int? = null, arrived: () -> Unit = {},
        ) {
            val give = dp(EDGE_GIVE_DP).toFloat()
            val across = SecondScreenPlacement.Glide(params.x, x, velocityX, give)
            val down = SecondScreenPlacement.Glide(params.y, y, velocityY, give)
            val time = until?.let(across::reaches) ?: SecondScreenPlacement.GLIDE_SECONDS
            play((time * 1_000).toLong(), LinearInterpolator(), {
                params.x = across.at(it * time)
                params.y = down.at(it * time)
            }, arrived)
        }

        /** Slides in from behind the edge, or comes back while it is still on its way out. */
        private fun enter() {
            glide?.cancel()
            val tabEnd = params.x + dp(TAB_WIDTH_DP)
            val wasHidden = hidden
            hidden = false
            arrange()
            measureAll()
            enter(if (wasHidden) tabEnd - measuredWidth else params.x)
        }

        private fun enter(from: Int) {
            leaving = false
            measureAll()
            val fromY = params.y
            val y = fromY.coerceIn(heights(measuredHeight))
            params.x = from
            update()
            play(ENTER_MS, ENTERING, {
                params.x = (from * (1 - it)).roundToInt()
                params.y = fromY + ((y - fromY) * it).roundToInt()
            })
        }

        /** What was just shown or hidden is laid out only later. */
        private fun measureAll() = measure(MeasureSpec.UNSPECIFIED, MeasureSpec.UNSPECIFIED)

        private fun play(
            millis: Long, pace: TimeInterpolator, place: (Float) -> Unit, arrived: () -> Unit = {},
        ) {
            glide?.cancel()
            glide = ValueAnimator.ofFloat(0f, 1f).apply {
                duration = millis
                interpolator = pace
                addUpdateListener {
                    place(it.animatedValue as Float)
                    update()
                }
                addListener(object : AnimatorListenerAdapter() {
                    private var cancelled = false

                    override fun onAnimationCancel(animation: Animator) {
                        cancelled = true
                    }

                    override fun onAnimationEnd(animation: Animator) {
                        if (cancelled) return
                        arrived()
                        post(::keepInside)
                    }
                })
                start()
            }
        }

        private fun arrange() {
            live.visibility = if (!hidden && state is State.Working) VISIBLE else GONE
            turn.visibility = if (!hidden && (state is State.UserTurn || state == State.Empty)) VISIBLE else GONE
            main.visibility = if (!hidden && state is State.MainScreen) VISIBLE else GONE
            tab.visibility = if (hidden) VISIBLE else GONE
            tab.rotation = if (side == SecondScreenPlacement.Side.RIGHT) 180f else 0f
            update()
        }

        private fun resize(large: Boolean) {
            this.large = large
            val phone = windowManager.maximumWindowMetrics.bounds
            val (short, long) = minOf(phone.width(), phone.height()) to maxOf(phone.width(), phone.height())
            val width = (short * if (large) LARGE_PART else SMALL_PART).roundToInt()
            // What is on the picture wraps to it instead of widening it.
            live.layoutParams = LayoutParams(width, width * long / short)
            nameWorker()
        }

        /** A long name is cut short, so that the line still says what it is about. */
        private fun nameWorker() {
            val name = (state as? State.Working)?.agent ?: string(R.string.second_screen_agent)
            val room = live.layoutParams.width - 2 * dp(WORKER_SIDE_DP) -
                worker.paint.measureText(string(R.string.second_screen_working, ""))
            val shown = TextUtils.ellipsize(name, worker.paint, room, TextUtils.TruncateAt.END)
            worker.text = string(R.string.second_screen_working, shown)
        }

        private fun gravityAt(side: SecondScreenPlacement.Side?) =
            Gravity.TOP or if (side == SecondScreenPlacement.Side.LEFT) Gravity.LEFT else Gravity.RIGHT

        private fun update() {
            params.gravity = gravityAt(side)
            if (isAttachedToWindow) windowManager.updateViewLayout(this, params)
        }

        /** Where the top of the window may be, with all of it between the system bars. */
        private fun heights(height: Int = this.height): IntRange {
            val metrics = windowManager.maximumWindowMetrics
            val bars = metrics.windowInsets.getInsets(
                WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout(),
            )
            return bars.top..maxOf(bars.top, metrics.bounds.height() - bars.bottom - height)
        }

        /** Keeps the whole window between the system bars after its size or the phone's rotation changed. */
        private fun keepInside() {
            if (dragging || width == 0 || glide?.isRunning == true) return
            val x = params.x.coerceIn(0, maxOf(0, windowManager.maximumWindowMetrics.bounds.width() - width))
            val y = params.y.coerceIn(heights())
            if (x == params.x && y == params.y) return
            params.x = x
            params.y = y
            update()
        }

        override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) {
            super.onSizeChanged(width, height, oldWidth, oldHeight)
            post(::keepInside)
        }

        override fun onConfigurationChanged(newConfig: Configuration?) {
            super.onConfigurationChanged(newConfig)
            post(::keepInside)
        }

        override fun onInterceptTouchEvent(event: MotionEvent): Boolean {
            track(event)
            return dragging
        }

        // Taps belong to the children, which have their own accessible clicks; this only moves the window.
        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(event: MotionEvent): Boolean {
            if (event.actionMasked != MotionEvent.ACTION_DOWN) track(event)
            return true
        }

        private fun track(event: MotionEvent) {
            if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                glide?.cancel()
                leaving = false
                dragging = false
                startX = event.rawX
                startY = event.rawY
                fromX = params.x
                fromY = params.y
                fromEdge = SecondScreenPlacement.edge(left(), width, screenWidth(), dp(AT_EDGE_DP))
                speed?.recycle()
                speed = VelocityTracker.obtain()
            }
            // The window follows the finger, so only its place on the screen tells how fast it moves.
            MotionEvent.obtain(event).let { onScreen ->
                onScreen.setLocation(event.rawX, event.rawY)
                speed?.addMovement(onScreen)
                onScreen.recycle()
            }
            when (event.actionMasked) {
                MotionEvent.ACTION_MOVE -> {
                    val dx = event.rawX - startX
                    val dy = event.rawY - startY
                    dragging = dragging || abs(dx) > slop || abs(dy) > slop
                    if (dragging) {
                        params.x = fromX + (if (side == SecondScreenPlacement.Side.LEFT) dx else -dx).roundToInt()
                        val y = fromY + dy.roundToInt()
                        val inside = y.coerceIn(heights())
                        params.y = inside + ((y - inside) * EDGE_RESISTANCE).roundToInt()
                        update()
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    speed?.computeCurrentVelocity(1_000)
                    val (x, y) = (speed?.xVelocity ?: 0f) to (speed?.yVelocity ?: 0f)
                    speed?.recycle()
                    speed = null
                    if (dragging) {
                        dragging = false
                        letGo(x, y)
                    } else if (params.x != 0) {
                        // The touch stopped the window on its way.
                        enter(params.x)
                    }
                }
            }
        }

        private fun screenWidth() = windowManager.maximumWindowMetrics.bounds.width()

        private fun left() =
            if (side == SecondScreenPlacement.Side.LEFT) params.x else screenWidth() - params.x - width

        private fun letGo(velocityX: Float, velocityY: Float) {
            if (hidden) {
                if (params.x < width / 2) enter(params.x) else enter()
                return
            }
            val screen = screenWidth()
            val left = left()
            val rest = SecondScreenPlacement.release(left, width, screen, velocityX, fromEdge)
            side = rest.side
            val onLeft = side == SecondScreenPlacement.Side.LEFT
            params.x = if (onLeft) left else screen - left - width
            val inward = if (onLeft) velocityX else -velocityX
            if (rest.hidden) return leave(inward, velocityY)
            glide(0, SecondScreenPlacement.aim(params.y, velocityY).coerceIn(heights()), inward, velocityY)
        }

        override fun dispatchDraw(canvas: Canvas) {
            super.dispatchDraw(canvas)
            glow.draw(canvas, width, height)
        }
    }

    private fun row(vararg buttons: TextView) = LinearLayout(windowContext).apply {
        for (button in buttons) {
            val words = button.paint.measureText(button.text.toString()) + button.paddingLeft + button.paddingRight
            val share = maxOf(words, dp(TOUCH_DP).toFloat())
            addView(button, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, share))
        }
    }

    private fun choice(name: Int, operation: String, fill: Int, size: Float = NOTE_SP) = text(size).apply {
        text = string(name)
        gravity = Gravity.CENTER
        minHeight = dp(TOUCH_DP)
        if (fill == Color.WHITE) setTextColor(SURFACE)
        background = pressable(rounded(fill, TOUCH_DP / 2), CHOICE_INSET_DP)
        setPadding(dp(CHOICE_SIDE_DP), dp(8), dp(CHOICE_SIDE_DP), dp(8))
        // Large text or a long name shrinks to one line instead of breaking.
        maxLines = 1
        setAutoSizeTextTypeUniformWithConfiguration(CHOICE_MIN_SP, size.toInt(), 1, TypedValue.COMPLEX_UNIT_SP)
        setOnClickListener {
            seen = true
            act?.invoke(operation)
        }
    }

    private fun text(size: Float) = TextView(windowContext).apply {
        setTextColor(Color.WHITE)
        textSize = size
    }

    private fun pressable(shape: Drawable, inset: Int): Drawable = InsetDrawable(
        RippleDrawable(ColorStateList.valueOf(RIPPLE), shape, rounded(Color.WHITE, TOUCH_DP / 2)), dp(inset),
    )

    private fun rounded(color: Int, cornerDp: Int) = GradientDrawable().apply {
        cornerRadius = dp(cornerDp).toFloat()
        setColor(color)
    }

    /** In the language the user chose for this App, which a window context does not follow. */
    private fun string(id: Int, vararg values: Any): String = context.getString(id, *values)

    private fun dp(value: Int): Int = (value * windowContext.resources.displayMetrics.density).roundToInt()

    private companion object {
        const val SURFACE = 0xE61C1B1F.toInt()
        const val SHADE = 0x80000000.toInt()
        const val FAINT = 0x26FFFFFF
        const val RIPPLE = 0x40808080
        const val CORNER_DP = 16
        const val TOUCH_DP = 48
        const val CHOICE_INSET_DP = 6
        const val CHOICE_SIDE_DP = CHOICE_INSET_DP + 4
        const val TURN_WIDTH_DP = 248
        const val TAB_WIDTH_DP = 32
        const val TAB_HEIGHT_DP = 72
        const val AT_EDGE_DP = 12
        const val TOP_DP = 96
        const val NOTE_SP = 13f
        const val CHOICE_MIN_SP = 7
        const val WORKER_SP = 11f
        const val WORKER_SIDE_DP = 10
        const val REQUEST_SP = 15f

        /** Room for the longest message the Runtime takes, and what the window adds to it. */
        const val REQUEST_LINES = 12
        const val SMALL_PART = 0.38f
        const val LARGE_PART = 0.72f
        const val EDGE_RESISTANCE = 0.35f
        const val EDGE_GIVE_DP = 24
        const val ENTER_MS = 240L
        val ENTERING = PathInterpolator(0f, 0f, 0.2f, 1f)
        const val APP_SWITCH_MS = 800L
        const val MAIN_WORKER_DP = 88

        const val COME_BACK_MS = 500L
        const val LONGEST_ASIDE_MS = 30_000L
        const val POLL_MS = 200L
        const val REFRESH_POLLS = 5
        const val DARK_POLL_MS = 2_000L
    }
}
