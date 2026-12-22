package com.droidbridge.ui.common

import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.rememberLifecycleOwner

/**
 * A page that stays built beneath the pages opened from it: building it anew while one of those slides
 * away held back the first frames of the slide. Its navigation entry shows nothing but [Entry], through
 * which the page is seen; without that entry in sight it is not drawn, read out, touched, focused or kept current.
 */
class KeptPage {
    private var reached by mutableStateOf(Lifecycle.State.CREATED)

    @Composable
    fun Entry() {
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        DisposableEffect(lifecycle) {
            reached = Lifecycle.State.STARTED
            val observer = LifecycleEventObserver { source, _ ->
                reached = maxOf(source.lifecycle.currentState, Lifecycle.State.STARTED)
            }
            lifecycle.addObserver(observer)
            onDispose {
                lifecycle.removeObserver(observer)
                reached = Lifecycle.State.CREATED
            }
        }
    }

    @Composable
    fun Page(content: @Composable () -> Unit) {
        val owner = rememberLifecycleOwner(maxLifecycle = reached)
        val covered = reached == Lifecycle.State.CREATED
        Box(
            Modifier.fillMaxSize()
                .then(if (covered) Modifier.clearAndSetSemantics {}.untouched() else Modifier)
                .drawWithContent { if (reached != Lifecycle.State.CREATED) drawContent() }
                .focusProperties { onEnter = { if (reached == Lifecycle.State.CREATED) cancelFocusChange() } }
                .focusGroup(),
        ) {
            CompositionLocalProvider(LocalLifecycleOwner provides owner, content = content)
        }
    }
}

/** Takes every touch before the page does: a narrower page above it leaves its sides bare. */
private fun Modifier.untouched(): Modifier = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() }
    }
}

@Composable
fun rememberKeptPage(): KeptPage = remember { KeptPage() }
