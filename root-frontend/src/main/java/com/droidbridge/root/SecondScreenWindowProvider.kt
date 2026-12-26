package com.droidbridge.root

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.os.Binder
import android.os.Bundle
import android.os.IBinder
import android.os.Process
import android.provider.Settings
import com.droidbridge.secondscreen.AgentMessage
import com.droidbridge.secondscreen.LauncherLabels
import com.droidbridge.secondscreen.SecondScreenPresenter
import com.droidbridge.secondscreen.SecondScreenReply
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import kotlinx.serialization.json.put

/**
 * Shows the small window of the second screen, which only an app may do. [SecondScreenServer] calls
 * it for every step; Android starts this process for that call, and keeps it for as long as the
 * server holds on to the provider.
 */
internal class SecondScreenWindowProvider : ContentProvider() {
    // A provider answers before the Application has been created; the main thread does not.
    private val graph by lazy {
        val app = requireNotNull(context).applicationContext as RootApplication
        runBlocking { withContext(Dispatchers.Main) { app.graph } }
    }
    private val presenter by lazy {
        val context = requireNotNull(context)
        SecondScreenPresenter(
            context,
            CoroutineScope(SupervisorJob() + Dispatchers.Default),
            graph.mainScreenWindows,
            windowAllowed = { Settings.canDrawOverlays(context) },
        )
    }
    private var latest: Link? = null

    private class Link(val binder: IBinder, override val session: Long) : SecondScreenPresenter.Link {
        private val host = ISecondScreenHost.Stub.asInterface(binder)

        override suspend fun call(request: JsonObject) = withContext(Dispatchers.IO) {
            SecondScreenReply(Json.parseToJsonElement(host.call(request.toString())).jsonObject)
        }

        override fun frame(afterFrame: Long): Bundle = host.frame(afterFrame)
    }

    override fun call(method: String, arg: String?, extras: Bundle?): Bundle {
        if (Binder.getCallingUid() != Process.ROOT_UID) throw SecurityException("only the root backend may call this")
        when (method) {
            MAIN_SCREEN -> return showMainScreenNotice(requireNotNull(arg))
            LAUNCHER_FACTS -> return asThisApp { context ->
                LauncherLabels(context, context.packageManager).facts()
            }
            NOTIFICATION_POST -> return asThisApp { context ->
                val message = Json.parseToJsonElement(requireNotNull(arg)).jsonObject
                val posted = AgentMessage.post(
                    context,
                    message.getValue("title").jsonPrimitive.content,
                    message.getValue("text").jsonPrimitive.content,
                )
                buildJsonObject { put("completed", posted) }
            }
        }
        val link = link(requireNotNull(extras))
        val request = Json.parseToJsonElement(requireNotNull(arg)).jsonObject
        val caller = Binder.clearCallingIdentity()
        try {
            return Bundle().apply {
                putString(FACTS, runBlocking { presenter.execute(link, request) }.facts.toString())
            }
        } finally {
            Binder.restoreCallingIdentity(caller)
        }
    }

    /** Answers with nothing but the facts, which the backend reads from the printed bundle. */
    private fun asThisApp(answer: (Context) -> JsonObject): Bundle {
        val caller = Binder.clearCallingIdentity()
        try {
            return Bundle().apply { putString(FACTS, answer(requireNotNull(context)).toString()) }
        } finally {
            Binder.restoreCallingIdentity(caller)
        }
    }

    private fun showMainScreenNotice(notice: String): Bundle {
        val facts = Json.parseToJsonElement(notice).jsonObject
        val caller = Binder.clearCallingIdentity()
        try {
            runBlocking {
                graph.mainScreenNotice.show(
                    agent = facts["agent"]?.jsonPrimitive?.contentOrNull,
                    renewal = facts.getValue("renewal").jsonPrimitive.boolean,
                    lifetimeMillis = facts.getValue("lifetime_ms").jsonPrimitive.long,
                )
            }
        } finally {
            Binder.restoreCallingIdentity(caller)
        }
        return Bundle.EMPTY
    }

    @Synchronized
    private fun link(extras: Bundle): Link {
        val binder = requireNotNull(extras.getBinder(HOST))
        latest?.takeIf { it.binder == binder }?.let { return it }
        return Link(binder, extras.getLong(SESSION)).also { next ->
            binder.linkToDeath({ presenter.onSessionLost(next.session) }, 0)
            latest = next
        }
    }

    override fun onCreate() = true

    override fun query(uri: Uri, columns: Array<String>?, where: String?, values: Array<String>?, order: String?): Cursor? = null
    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, where: String?, values: Array<String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, where: String?, arguments: Array<String>?) = 0

    companion object {
        const val METHOD = "second_screen"
        const val MAIN_SCREEN = "main_screen"
        const val LAUNCHER_FACTS = "launcher_facts"
        const val NOTIFICATION_POST = "notification_post"
        const val HOST = "host"
        const val SESSION = "session"
        const val FACTS = "facts"

        fun authority(frontend: String) = "$frontend.secondscreen"
    }
}
