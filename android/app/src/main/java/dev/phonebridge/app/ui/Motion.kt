package dev.phonebridge.app.ui

import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.Alignment
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import dev.phonebridge.app.ui.components.LocalModes

/**
 * The animation for a token spring: the spring itself normally, and a fast tween when reduced motion or lite
 * mode asks for no travel (lite also stops idle motion; see LinkIndicator).
 */
fun <T> tokenSpec(s: TokenSpring, modes: Modes): FiniteAnimationSpec<T> {
    val spring = springOrCut(s, modes)
    return if (spring == null || modes.lite) {
        tween(durationMillis = Tokens.Motion.FAST_MS)
    } else {
        spring(dampingRatio = spring.dampingRatio, stiffness = spring.stiffness)
    }
}

/** [tokenSpec] for the modes in effect here. */
@Composable
fun <T> motion(s: TokenSpring): FiniteAnimationSpec<T> = tokenSpec(s, LocalModes.current)

/** Whether things may travel: not with animations off, and not in lite mode. */
@Composable
fun moves(): Boolean = LocalModes.current.let { !it.reducedMotion && !it.lite }

/** A button that settles slightly under the finger and comes back, at any moment. */
@Composable
fun Modifier.settles(source: InteractionSource): Modifier {
    if (!moves()) return this
    val pressed by source.collectIsPressedAsState()
    val scale = animateFloatAsState(if (pressed) 0.97f else 1f, motion(Tokens.Springs.Quick), label = "press")
    return graphicsLayer {
        scaleX = scale.value
        scaleY = scale.value
    }
}

/** A row rises in and the others glide to make room; with less motion rows are simply there. */
@Composable
fun LazyItemScope.glides(): Modifier =
    if (!moves()) Modifier
    else Modifier.animateItem(motion(Tokens.Springs.Effects), motion(Tokens.Springs.Emphasised), motion(Tokens.Springs.Effects))

/** How far a page slides, as a part of its width: enough to say where it came from. */
private const val SLIDE = 6

/** A page that comes in from the right ([side] 1) or the left (-1); with less motion it only fades. */
fun comesIn(side: Int, modes: Modes): EnterTransition {
    val fade = fadeIn(tween(Tokens.Motion.NORMAL_MS))
    return if (modes.reducedMotion || modes.lite) fade else fade + slideInHorizontally(tokenSpec(Tokens.Springs.Emphasised, modes)) { side * it / SLIDE }
}

/** The page it takes the place of, gone sooner than the new one settles. */
fun leaves(side: Int, modes: Modes): ExitTransition {
    val fade = fadeOut(tween(Tokens.Motion.FAST_MS))
    return if (modes.reducedMotion || modes.lite) fade else fade + slideOutHorizontally(tokenSpec(Tokens.Springs.Standard, modes)) { side * it / SLIDE }
}

/** Rows that a choice above them brings: the group opens to take them and closes over them, instead of jumping. */
@Composable
fun Reveal(visible: Boolean, content: @Composable () -> Unit) {
    val travels = moves()
    AnimatedVisibility(
        visible,
        enter = if (travels) expandVertically(motion(Tokens.Springs.Standard), Alignment.Top) + fadeIn(tween(Tokens.Motion.NORMAL_MS)) else EnterTransition.None,
        exit = if (travels) shrinkVertically(motion(Tokens.Springs.Standard), Alignment.Top) + fadeOut(tween(Tokens.Motion.FAST_MS)) else ExitTransition.None,
    ) { Column { content() } }
}
