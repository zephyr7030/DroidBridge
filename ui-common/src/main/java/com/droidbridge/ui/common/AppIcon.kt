package com.droidbridge.ui.common

import android.content.Context
import androidx.compose.foundation.Image
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.core.graphics.drawable.toBitmap

/** Drawn once per process: drawing the launcher icon takes long enough to be felt when a page opens. */
private var drawn: ImageBitmap? = null

private fun appIcon(context: Context): ImageBitmap = drawn
    ?: context.packageManager.getApplicationIcon(context.packageName).toBitmap().asImageBitmap().also { drawn = it }

/** The launcher icon; the App's name stands beside it. */
@Composable
fun AppIcon(modifier: Modifier = Modifier) {
    Image(appIcon(LocalContext.current), contentDescription = null, modifier = modifier)
}
