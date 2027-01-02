package com.droidbridge.secondscreen

import android.content.Context
import android.os.Bundle
import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

/**
 * Passes second screen steps to the [SecondScreenHost] and keeps the user's window beside them: a
 * second screen is open only while that window can be shown.
 */
class SecondScreenPresenter(
    context: Context,
    private val scope: CoroutineScope,
    windows: MainScreenWindows,
    private val windowAllowed: () -> Boolean,
) {
    /** The way to one host; a later one has a higher [session]. */
    interface Link {
        val session: Long
        suspend fun call(request: JsonObject): SecondScreenReply
        fun frame(afterFrame: Long): Bundle
    }

    private val window = SecondScreenWindow(context, scope, SecondScreenNotice(context), windows)
    private val losses = SecondScreenLosses()

    suspend fun execute(link: Link, request: JsonObject): SecondScreenReply {
        if (losses.report(request["operation"]?.jsonPrimitive?.contentOrNull)) return LOST
        val windowMissing = request["operation"] == OPEN && !windowAllowed()
        val answer = link.call(if (windowMissing) step("status") else request)
        // A phone that cannot have a second screen says so before the user is sent to settings for it.
        val known = if (windowMissing && "refused" !in answer.facts) refused(answer.facts) else answer.facts
        val facts = try {
            present(link, known)
            val messageShown = window.messageSeen()
            val sight = window.sight()
            JsonObject(
                known + mapOf(
                    "message_shown" to JsonPrimitive(messageShown),
                    "window_shown" to JsonPrimitive(sight.window),
                    "notice_shown" to JsonPrimitive(sight.notice),
                ),
            )
        } catch (error: RuntimeException) {
            if (error is CancellationException) throw error
            closeUnseen(link, error)
            refused(known)
        }
        return SecondScreenReply(facts, answer.image)
    }

    /** The session is gone, and with it the second screen or at least the user's view of it. */
    fun onSessionLost(session: Long) {
        losses.onSessionLost(session)
        window.onSessionLost(session)
    }

    private fun refused(facts: JsonObject) = JsonObject(facts + ("refused" to JsonPrimitive("WINDOW_NOT_ALLOWED")))

    /** The user must be able to see and stop the second screen, so it does not stay open without its window. */
    private suspend fun closeUnseen(link: Link, error: RuntimeException) {
        Log.w(LOG_TAG, "second screen window was refused", error)
        window.hide()
        link.call(step("close"))
    }

    private suspend fun present(link: Link, facts: JsonObject) {
        losses.onAnswer(link.session, facts)
        window.show(
            SecondScreenWindow.Answer(link.session, facts["answer"]?.jsonPrimitive?.longOrNull ?: 0),
            SecondScreenWindow.State.of(facts),
            object : SecondScreenWindow.Source {
                override fun frame(afterFrame: Long) = link.frame(afterFrame)

                override fun act(operation: String) {
                    scope.launch { perform(operation, facts.filterKeys(SEEN::contains)) }
                }

                override suspend fun refresh() = perform("status", seen = emptyMap())

                /** [seen] names the app and the request the user saw when they pressed. */
                private suspend fun perform(operation: String, seen: Map<String, JsonElement>) {
                    try {
                        val answered = link.call(step(operation, seen)).facts
                        try {
                            present(link, answered)
                        } catch (error: RuntimeException) {
                            if (error is CancellationException) throw error
                            closeUnseen(link, error)
                        }
                    } catch (error: Exception) {
                        if (error is CancellationException) throw error
                        Log.w(LOG_TAG, "second screen did not answer", error)
                    }
                }
            },
        )
    }

    private fun step(name: String, seen: Map<String, JsonElement> = emptyMap()) =
        JsonObject(seen + ("operation" to JsonPrimitive(name)))

    companion object {
        private const val LOG_TAG = "DroidBridgeSecondScreen"
        private val OPEN = JsonPrimitive("open")
        private val SEEN = setOf("task_id", "hand_over")

        /** The host's process ended, and its display with it. */
        val LOST = SecondScreenReply(
            buildJsonObject {
                put("open", false)
                put("refused", "SCREEN_LOST")
            },
            image = null,
        )
    }
}

/** Whether a second screen ended with its session since an agent last heard of it. */
class SecondScreenLosses {
    private var openIn: Long? = null
    private var latest = 0L
    private var untold = false

    @Synchronized
    fun onAnswer(session: Long, facts: JsonObject) {
        // A late answer of a session before says nothing of the one that followed.
        if (session < latest) return
        latest = session
        openIn = session.takeIf { facts["open"]?.jsonPrimitive?.booleanOrNull == true }
        if (facts["refused"] == SecondScreenPresenter.LOST.facts["refused"]) untold = false
    }

    @Synchronized
    fun onSessionLost(session: Long) {
        if (openIn != session) return
        openIn = null
        untold = true
    }

    /** Whether [operation] is answered with the loss, which is told once. Opening an app starts anew. */
    @Synchronized
    fun report(operation: String?): Boolean {
        if (operation in QUIET || !untold) return false
        untold = false
        return operation != "open"
    }

    private companion object {
        /** Steps no agent asked for. */
        val QUIET = setOf("status", "take_stop")
    }
}
