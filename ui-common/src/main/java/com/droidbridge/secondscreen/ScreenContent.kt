@file:Suppress("DEPRECATION")

package com.droidbridge.secondscreen

import android.graphics.Bitmap
import android.graphics.Rect
import android.media.Image
import android.os.SystemClock
import android.view.accessibility.AccessibilityNodeInfo
import java.security.MessageDigest
import java.util.ArrayDeque
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

class HierarchyTimeout : Exception("the screen's controls were not read in time")

val IDENTITY_KEYS = setOf(
    "text", "content_description", "resource_id", "class_name", "package_name", "bounds",
    "clickable", "enabled",
)

/** The node facts that identify what an input reaches; the Runtime names targets by the same keys. */
fun JsonObject.identity(): JsonObject = JsonObject(filterKeys { it in IDENTITY_KEYS })

data class RetainedVisualNode(
    val handle: AccessibilityNodeInfo,
    val facts: JsonObject,
) {
    fun publicJson(nodeRef: String) = buildJsonObject {
        put("node_ref", nodeRef)
        facts.forEach { (key, value) -> put(key, value) }
    }
}

data class CollectedHierarchy(
    val windowId: Int,
    val nodes: List<RetainedVisualNode>,
    val truncated: Boolean,
    val sha256: String,
)

fun collectHierarchy(root: AccessibilityNodeInfo, deadline: Long): CollectedHierarchy {
    val queue = ArrayDeque<AccessibilityNodeInfo>()
    val nodes = mutableListOf<RetainedVisualNode>()
    queue.add(root)
    var truncated = false
    var current: AccessibilityNodeInfo? = null
    try {
        while (queue.isNotEmpty() && nodes.size < MAX_HIERARCHY_NODES) {
            if (SystemClock.elapsedRealtime() >= deadline) {
                throw HierarchyTimeout()
            }
            val node = queue.removeFirst()
            current = node
            val facts = nodeFacts(node)
            nodes += RetainedVisualNode(node, facts)
            current = null
            for (index in 0 until node.childCount) {
                if (SystemClock.elapsedRealtime() >= deadline) {
                    throw HierarchyTimeout()
                }
                if (nodes.size + queue.size >= MAX_HIERARCHY_NODES) {
                    truncated = true
                    break
                }
                // Only what is on screen is observed, as the Root edition does; a node off screen
                // cannot be acted on either.
                node.getChild(index)?.let { child ->
                    if (child.isVisibleToUser) queue.addLast(child) else runCatching { child.recycle() }
                }
            }
        }
        if (queue.isNotEmpty()) {
            truncated = true
            queue.forEach { pending -> runCatching { pending.recycle() } }
            queue.clear()
        }
        val windowId = root.windowId
        val fingerprint = buildJsonObject {
            put("window_id", windowId)
            put("truncated", truncated)
            put("nodes", JsonArray(nodes.map { it.facts }))
        }.toString().encodeToByteArray()
        val sha256 = MessageDigest.getInstance("SHA-256")
            .digest(fingerprint)
            .joinToString("") { byte -> "%02x".format(byte) }
        return CollectedHierarchy(windowId, nodes, truncated, sha256)
    } catch (error: Throwable) {
        current?.let { node -> runCatching { node.recycle() } }
        nodes.forEach { node -> runCatching { node.handle.recycle() } }
        queue.forEach { node -> runCatching { node.recycle() } }
        throw error
    }
}

fun nodeFacts(node: AccessibilityNodeInfo): JsonObject {
    val bounds = Rect()
    node.getBoundsInScreen(bounds)
    return buildJsonObject {
        node.text?.toString()?.boundedUtf8()?.let { put("text", it) }
        node.contentDescription?.toString()?.boundedUtf8()?.let { put("content_description", it) }
        node.viewIdResourceName?.boundedUtf8()?.let { put("resource_id", it) }
        node.className?.toString()?.boundedUtf8()?.let { put("class_name", it) }
        node.packageName?.toString()?.boundedUtf8()?.let { put("package_name", it) }
        put("bounds", buildJsonObject {
            put("left", bounds.left)
            put("top", bounds.top)
            put("right", bounds.right)
            put("bottom", bounds.bottom)
        })
        put("checkable", node.isCheckable)
        put("checked", node.isChecked)
        put("clickable", node.isClickable)
        put("enabled", node.isEnabled)
        put("focusable", node.isFocusable)
        put("focused", node.isFocused)
        put("scrollable", node.isScrollable)
        put("long_clickable", node.isLongClickable)
        put("password", node.isPassword)
        put("selected", node.isSelected)
        put("editable", node.isEditable)
    }
}

/** The [width] leftmost columns of an RGBA_8888 image, or null when its memory is laid out otherwise. */
fun Image.rgbaBitmap(width: Int): Bitmap? {
    val plane = planes.singleOrNull() ?: return null
    if (plane.pixelStride != 4 || plane.rowStride % 4 != 0 || plane.rowStride < width * 4) return null
    val source = plane.buffer.duplicate()
    if (source.remaining().toLong() < plane.rowStride.toLong() * height) return null
    val padded = Bitmap.createBitmap(plane.rowStride / 4, height, Bitmap.Config.ARGB_8888)
    padded.copyPixelsFromBuffer(source)
    return if (padded.width == width) padded else Bitmap.createBitmap(padded, 0, 0, width, height)
}

fun String.boundedUtf8(): String {
    if (encodeToByteArray().size <= MAX_NODE_STRING_BYTES) return this
    var end = 0
    var bytes = 0
    while (end < length) {
        val codePoint = codePointAt(end)
        val charCount = Character.charCount(codePoint)
        val encoded = substring(end, end + charCount).encodeToByteArray().size
        if (bytes + encoded > MAX_NODE_STRING_BYTES) break
        bytes += encoded
        end += charCount
    }
    return substring(0, end)
}

private const val MAX_HIERARCHY_NODES = 5_000
private const val MAX_NODE_STRING_BYTES = 4_096
