package com.droidbridge.secondscreen

import android.animation.ValueAnimator
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PathMeasure
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.graphics.SweepGradient
import android.os.SystemClock
import android.view.View
import kotlin.math.atan2
import kotlin.math.pow
import kotlin.math.roundToInt

/**
 * A light that runs along the edge of [view] for as long as it is on the screen, and stands still
 * when the user has animations switched off. Its shape is drawn once per size, so that a frame
 * costs one bitmap.
 */
internal class SecondScreenGlow(private val view: View, private val corner: Float, density: Float) {
    private val depth = DEPTH_DP * density
    private val light = Paint()
    private val length = PathMeasure()
    private val turn = Matrix()
    private val head = FloatArray(2)
    private var shape: Bitmap? = null
    private val step = Runnable { view.invalidate() }

    fun draw(canvas: Canvas, width: Int, height: Int) {
        if (width == 0 || height == 0) return
        val shape = shape?.takeIf { it.width == width && it.height == height } ?: shape(width, height)
        val moving = ValueAnimator.areAnimatorsEnabled()
        aim(if (moving) SystemClock.uptimeMillis() % ROUND_MS / ROUND_MS.toFloat() else 0f, width / 2f, height / 2f)
        canvas.drawBitmap(shape, 0f, 0f, light)
        // The window is also redrawn for other reasons; only one next step is ever waiting.
        view.removeCallbacks(step)
        if (moving) view.postDelayed(step, FRAME_MS)
    }

    /** Strongest at the edge and fading to nothing [depth] inside it. */
    private fun shape(width: Int, height: Int): Bitmap {
        val edge = Path().apply {
            addRoundRect(0f, 0f, width.toFloat(), height.toFloat(), corner, corner, Path.Direction.CW)
        }
        length.setPath(edge, true)
        light.shader = SweepGradient(width / 2f, height / 2f, COLORS, STOPS)
        val next = Bitmap.createBitmap(width, height, Bitmap.Config.ALPHA_8)
        val canvas = Canvas(next)
        val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            xfermode = PorterDuffXfermode(PorterDuff.Mode.SRC)
        }
        val rings = depth.roundToInt().coerceAtLeast(1)
        for (inside in rings downTo 1) {
            ring.strokeWidth = 2 * depth * inside / rings
            ring.alpha = (255 * (1 - (inside - 1f) / rings).pow(FALL_OFF)).roundToInt()
            canvas.drawPath(edge, ring)
        }
        shape = next
        return next
    }

    /** Turns the light so that its head is [part] of the way round, at an even pace along the edge. */
    private fun aim(part: Float, centreX: Float, centreY: Float) {
        length.getPosTan(length.length * part, head, null)
        val angle = Math.toDegrees(atan2(head[1] - centreY, head[0] - centreX).toDouble()).toFloat()
        turn.setRotate(angle - HEAD * 360, centreX, centreY)
        light.shader.setLocalMatrix(turn)
    }

    private companion object {
        const val DEPTH_DP = 10f
        const val FALL_OFF = 1.6f
        const val ROUND_MS = 3_600L

        /** At the phone's own frame rate the light alone kept more than a whole CPU core busy. */
        const val FRAME_MS = 33L
        const val HEAD = 0.9f
        val COLORS = intArrayOf(0x00468CFF, 0x00468CFF, 0xFF468CFF.toInt(), 0xFF7FE9FF.toInt(), 0x007FE9FF)
        val STOPS = floatArrayOf(0f, 0.15f, 0.65f, HEAD, 1f)
    }
}
