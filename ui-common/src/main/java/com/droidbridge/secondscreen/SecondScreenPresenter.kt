package com.droidbridge.secondscreen

import android.content.Context
import android.os.Bundle
import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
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

    suspend fun execute(link: Link, request: JsonObject): SecondScreenReply {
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
    fun onSessionLost(session: Long) = window.onSessionLost(session)

    private fun refused(facts: JsonObject) = JsonObject(facts + ("refused" to JsonPrimitive("WINDOW_NOT_ALLOWED")))

    /** The user must be able to see and stop the second screen, so it does not stay open without its window. */
    private suspend fun closeUnseen(link: Link, error: RuntimeException) {
        Log.w(LOG_TAG, "second screen window was refused", error)
        window.hide()
        link.call(step("close"))
    }

    private suspend fun present(link: Link, facts: JsonObject) {
        window.show(
            SecondScreenWindow.Answer(link.session, facts["answer"]?.jsonPrimitive?.longOrNull ?: 0),
            SecondScreenWindow.State.of(facts),
            object : SecondScreenWindow.Source {
                override fun frame(afterFrame: Long) = link.frame(afterFrame)

                override fun act(operation: String) {
                    scope.launch { perform(operation) }
                }

                override suspend fun refresh() = perform("status")

                private suspend fun perform(operation: String) {
                    try {
                        val facts = link.call(step(operation)).facts
                        try {
                            present(link, facts)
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

    private fun step(name: String) = buildJsonObject { put("operation", name) }

    private companion object {
        const val LOG_TAG = "DroidBridgeSecondScreen"
        val OPEN = JsonPrimitive("open")
    }
}
