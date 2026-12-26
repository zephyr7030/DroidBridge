package com.droidbridge.standalone

import com.droidbridge.secondscreen.SecondScreenLosses
import com.droidbridge.secondscreen.SecondScreenPolicy
import com.droidbridge.secondscreen.SecondScreenPolicy.Opening
import com.droidbridge.secondscreen.SecondScreenPlacement
import com.droidbridge.secondscreen.SecondScreenPlacement.Rest
import com.droidbridge.secondscreen.SecondScreenPlacement.Side
import com.droidbridge.secondscreen.SecondScreenPresenter
import com.droidbridge.secondscreen.SecondScreenWindow.State
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import com.droidbridge.secondscreen.SecondScreenWindow.Answer

class I8_SecondScreenPolicyTest {
    private fun task(name: String, display: Int, visible: Boolean) =
        SecondScreenPolicy.Task(id = 1, packageNames = setOf(name), displayId = display, visible = visible)

    private fun opening(tasks: List<SecondScreenPolicy.Task>, borrow: Boolean = false, handedOver: Boolean = false) =
        SecondScreenPolicy.opening(APP, borrow, tasks, secondDisplayId = 7, handedOver = handedOver)

    @Test
    fun a_lost_session_answers_nothing_more_and_the_next_starts_its_count_anew() {
        assertTrue(Answer(3, 8) < Answer(3, 9))
        assertTrue(Answer(3, 900) < Answer.last(3))
        assertTrue(Answer.last(3) < Answer(4, 1))
    }

    @Test
    fun a_second_screen_that_ended_between_two_calls_is_told_once() {
        val open = Json.parseToJsonElement("""{"open":true}""").jsonObject
        val closed = Json.parseToJsonElement("""{"open":false}""").jsonObject
        val losses = SecondScreenLosses()
        losses.onAnswer(3, closed)
        losses.onSessionLost(3)
        assertFalse(losses.report("observe"))

        losses.onAnswer(4, open)
        losses.onSessionLost(3)
        assertFalse(losses.report("observe"))
        losses.onSessionLost(4)
        assertFalse(losses.report("take_stop"))
        assertTrue(losses.report("observe"))
        assertFalse(losses.report("observe"))

        // The call that met the end has already told it.
        losses.onAnswer(5, open)
        losses.onSessionLost(5)
        losses.onAnswer(5, SecondScreenPresenter.LOST.facts)
        assertFalse(losses.report("observe"))

        losses.onAnswer(6, open)
        losses.onAnswer(5, closed)
        losses.onSessionLost(6)
        assertTrue(losses.report("observe"))
        losses.onAnswer(6, open)
        losses.onSessionLost(6)
        assertFalse(losses.report("open"))
        assertFalse(losses.report("observe"))
    }

    @Test
    fun an_app_that_is_not_open_on_the_main_screen_just_starts() {
        assertEquals(Opening.Allow(borrowed = false), opening(emptyList()))
        assertEquals(Opening.Allow(borrowed = false), opening(listOf(task(APP, 7, visible = true))))
        assertEquals(Opening.Allow(borrowed = false), opening(listOf(task("other.app", 0, visible = true))))
    }

    @Test
    fun an_app_is_found_by_the_name_under_its_icon() {
        val icons = listOf("a.clock" to "时钟", "b.notes" to "Notes ", "c.notes" to "notes", "b.notes" to "Notes")
        assertEquals(setOf("a.clock"), SecondScreenPolicy.packagesNamed("时钟", icons))
        assertEquals(setOf("b.notes", "c.notes"), SecondScreenPolicy.packagesNamed("notes", icons))
        assertEquals(emptySet<String>(), SecondScreenPolicy.packagesNamed("clock", icons))
    }

    @Test
    fun an_app_in_front_of_the_user_is_never_taken() {
        val inUse = listOf(task(APP, 0, visible = true))
        assertEquals(Opening.Refuse("APP_IN_USE"), opening(inUse))
        assertEquals(Opening.Refuse("APP_IN_USE"), opening(inUse, borrow = true))
    }

    @Test
    fun an_app_open_in_the_background_is_borrowed() {
        val background = listOf(task(APP, 0, visible = false))
        assertEquals(Opening.Allow(borrowed = true), opening(background))
        assertEquals(Opening.Allow(borrowed = true), opening(background, borrow = true))
    }

    @Test
    fun a_screen_left_open_ends_soon_unless_the_agent_can_only_wait() {
        val minute = 60_000L
        assertTrue(!SecondScreenPolicy.expired(idleMs = minute, unusedMs = minute))
        assertTrue(SecondScreenPolicy.expired(idleMs = 2 * minute, unusedMs = 2 * minute))
        assertTrue(!SecondScreenPolicy.expired(idleMs = 0, unusedMs = 29 * minute))
        assertTrue(SecondScreenPolicy.expired(idleMs = 0, unusedMs = 30 * minute))
    }

    @Test
    fun the_window_goes_before_the_screen_does() {
        assertTrue(!SecondScreenPolicy.rests(sinceMs = 9_999))
        assertTrue(SecondScreenPolicy.rests(sinceMs = 10_000))
        assertTrue(!SecondScreenPolicy.expired(idleMs = 10_000, unusedMs = 10_000))
        val open = mapOf("open" to JsonPrimitive(true), "app" to JsonPrimitive(APP))
        assertEquals(State.Working(returned = false, agent = null), State.of(JsonObject(open)))
        assertEquals(State.Resting, State.of(JsonObject(open + ("resting" to JsonPrimitive(true)))))
    }

    @Test
    fun a_stop_ends_only_the_turn_it_was_pressed_in() {
        assertTrue(SecondScreenPolicy.stopStands(sinceMs = 29_999))
        assertTrue(!SecondScreenPolicy.stopStands(sinceMs = 30_000))
    }

    @Test
    fun an_app_handed_to_the_user_can_be_taken_back_on_request_only() {
        val inFront = listOf(task(APP, 0, visible = true))
        assertEquals(Opening.Refuse("WITH_USER"), opening(inFront, handedOver = true))
        assertEquals(Opening.Allow(borrowed = true), opening(inFront, borrow = true, handedOver = true))
    }

    @Test
    fun the_window_always_rests_at_an_edge_and_only_a_throw_from_it_hides() {
        fun release(left: Int, velocity: Float = 0f, at: Side? = null) =
            SecondScreenPlacement.release(left, width = 400, screen = 1200, velocity = velocity, at = at)
        // Thrown from the other side, even when the finger already carried it over the edge.
        assertEquals(Rest(Side.RIGHT, hidden = false), release(left = 700, velocity = 20_000f, at = Side.LEFT))
        assertEquals(Rest(Side.RIGHT, hidden = false), release(left = 1000, velocity = 3000f, at = Side.LEFT))
        assertEquals(Rest(Side.LEFT, hidden = false), release(left = 100, velocity = -20_000f))
        // Thrown outward from the edge it was at.
        assertEquals(Rest(Side.RIGHT, hidden = true), release(left = 850, velocity = 3000f, at = Side.RIGHT))
        assertEquals(Rest(Side.LEFT, hidden = true), release(left = -50, velocity = -3000f, at = Side.LEFT))
        // Pushed over an edge and let go there.
        assertEquals(Rest(Side.LEFT, hidden = false), release(left = -130))
        assertEquals(Rest(Side.LEFT, hidden = true), release(left = -140))
        assertEquals(Rest(Side.RIGHT, hidden = true), release(left = 940, at = Side.LEFT))
        // Let go anywhere, it goes to the nearer side, or to the one it was flicked towards.
        assertEquals(Rest(Side.RIGHT, hidden = false), release(left = 450))
        assertEquals(Rest(Side.LEFT, hidden = false), release(left = 350))
        assertEquals(Rest(Side.LEFT, hidden = false), release(left = 500, velocity = -1000f))
        assertEquals(Rest(Side.RIGHT, hidden = false), release(left = 100, velocity = 2000f, at = Side.LEFT))
        assertEquals(Rest(Side.LEFT, hidden = false), release(left = 100, velocity = 500f, at = Side.LEFT))
    }

    @Test
    fun the_window_is_at_an_edge_only_when_it_is_close_to_it() {
        fun edge(left: Int) = SecondScreenPlacement.edge(left, width = 400, screen = 1200, near = 36)
        assertEquals(Side.LEFT, edge(0))
        assertEquals(Side.RIGHT, edge(764))
        assertEquals(null, edge(37))
        assertEquals(null, edge(763))
    }

    @Test
    fun a_thrown_window_slows_down_to_its_rest_and_gives_only_a_little_at_an_edge() {
        fun path(from: Int, to: Int, velocity: Float) = SecondScreenPlacement.Glide(from, to, velocity, give = 60f).let {
            (0..90).map { hundredth -> it.at(hundredth / 100f) }
        }
        val free = path(from = 300, to = SecondScreenPlacement.aim(300, 1000f), velocity = 1000f)
        assertEquals(300, free.first())
        assertEquals(380, free.last())
        assertEquals(free.sorted(), free)

        val stopped = path(from = 300, to = 340, velocity = 9000f)
        assertEquals(340, stopped.last())
        assertTrue("$stopped", stopped.max() in 341..365)

        assertEquals(200, path(from = 300, to = 200, velocity = 0f).last())
        val across = SecondScreenPlacement.Glide(from = 300, to = 0, velocity = -20_000f, give = 60f)
        assertEquals(0, across.at(SecondScreenPlacement.GLIDE_SECONDS))

        // Out over the edge: a harder throw is gone sooner, and a push still gets there quickly.
        fun gone(velocity: Float) =
            SecondScreenPlacement.Glide(from = -140, to = -500, velocity, give = 60f).reaches(-400)
        assertTrue("${gone(0f)}", gone(0f) in 0.1f..0.3f)
        assertTrue("${gone(-4000f)}", gone(-4000f) < gone(0f))
    }

    @Test
    fun the_window_says_whose_turn_it_is() {
        fun state(facts: String) = State.of(Json.parseToJsonElement(facts).jsonObject)
        assertEquals(null, state("""{"open":false,"stopped_by_user":true}"""))
        assertEquals(State.Empty, state("""{"open":true}"""))
        assertEquals(State.Working(returned = false, agent = "Gemini"), state("""{"open":true,"app":"a","returned":false,"agent":"Gemini"}"""))
        assertEquals(State.Working(returned = true, agent = null), state("""{"open":true,"app":"a","returned":true}"""))
        assertEquals(State.UserTurn("请输入密码", closes = false), state("""{"open":true,"waiting":true,"message":"请输入密码。"}"""))
        assertEquals(State.UserTurn(null, closes = true), state("""{"open":true,"waiting":true,"closes":true}"""))
        // Their own app stays open, so nothing says that it closes.
        assertEquals(
            State.UserTurn(null, closes = false),
            state("""{"open":true,"waiting":true,"closes":true,"borrowed":true}"""),
        )
    }

    private companion object {
        const val APP = "com.example.food"
    }
}
