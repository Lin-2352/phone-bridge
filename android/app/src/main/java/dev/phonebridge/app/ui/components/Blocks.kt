package dev.phonebridge.app.ui.components

import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.graphics.Shape
import androidx.compose.material3.TextButton
import androidx.compose.material3.SingleChoiceSegmentedButtonRowScope
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ButtonColors
import androidx.compose.material3.Button
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.BorderStroke
import android.content.Context
import android.provider.Settings
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.Radius
import dev.phonebridge.app.ui.home.HOME_CORNER
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.ui.Look
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.isDark
import dev.phonebridge.app.ui.lookOf
import dev.phonebridge.app.ui.tokensFor
import kotlinx.coroutines.delay

/** Android's animation duration scale (Developer options, or "Remove animations"); 1 when it cannot be read. */
fun animatorScale(ctx: Context): Float =
    runCatching { Settings.Global.getFloat(ctx.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) }.getOrDefault(1f)

/** True unless the system "remove animations" setting (animator scale 0) is on. */
fun animationsEnabled(ctx: Context): Boolean = !dev.phonebridge.app.ui.reducedMotionFrom(animatorScale(ctx))

/*
 * Shared building blocks: every tab and sub-page is built from these so the app reads as one design.
 * Page = RelayTopBar over a list; groups = SectionHeader + RelayCard; entries = RelayRow / CategoryRow
 * (tinted IconBadge, title, supporting text, chevron or switch); PillSearch; EmptyState.
 * Spacing is 16 dp gutters on an 8 dp rhythm, cards use Radius.card, type comes from RelayTypography.
 */

/** The category tints, from the shared tokens so they follow the look, light and dark. */
enum class RelayTint { Primary, Attention, Success, Warning, Muted }

@Composable
fun tintColor(t: RelayTint): Color {
    val c = tokensFor(lookOf(ThemeChoice.look.intValue), isDark())
    return when (t) {
        RelayTint.Primary -> c.primary
        RelayTint.Attention -> c.attention
        RelayTint.Success -> c.success
        RelayTint.Warning -> c.warning
        RelayTint.Muted -> c.textMuted
    }
}

/**
 * The page header used by every tab: one title, with an optional quiet line under it. On the wallpaper it is a pane, the
 * same on every page and as high as Home's.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun RelayTopBar(
    title: String,
    subtitle: String? = null,
    navigationIcon: (@Composable () -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val words: @Composable () -> Unit = {
        Column {
            Text(title, style = MaterialTheme.typography.titleLarge)
            if (subtitle != null) {
                Text(subtitle, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
    if (LocalLit.current) {
        CompositionLocalProvider(LocalContentColor provides MaterialTheme.colorScheme.onSurface) {
            Row(
                Modifier.statusBarsPadding().padding(horizontal = Spacing.lg).padding(top = Spacing.sm).fillMaxWidth().pane(HOME_CORNER)
                    .heightIn(min = 72.dp).padding(horizontal = Spacing.sm),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                navigationIcon?.invoke()
                Box(Modifier.weight(1f).padding(horizontal = if (navigationIcon == null) Spacing.md else Spacing.xs).semantics { heading() }) { words() }
                // A row of their own: a menu opens at the place its button stands in.
                Row(verticalAlignment = Alignment.CenterVertically, content = actions)
            }
        }
        return
    }
    TopAppBar(
        title = words,
        navigationIcon = navigationIcon ?: {},
        actions = actions,
        colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.surface),
    )
}

/** Text at one and a half times its size or more: what stood side by side needs lines of its own. */
@Composable
fun bigText(): Boolean = LocalDensity.current.fontScale >= 1.5f

/**
 * An empty or waiting state: one line of what is going on, optional hint, optional action slot. In the Relay look it is
 * a pane that opens with [icon] in a tonal square and says its line large (THEME-FINAL rule 5).
 */
@Composable
fun EmptyState(
    title: String,
    hint: String? = null,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    /** Beside its pane; none in a list that has the page's margin already. */
    margin: Dp = Spacing.lg,
    action: (@Composable () -> Unit)? = null,
) {
    val lit = LocalLit.current
    Column(
        modifier.fillMaxWidth().then(if (lit) Modifier.padding(horizontal = margin, vertical = Spacing.lg).pane(Radius.hero) else Modifier).padding(Spacing.xl),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(Spacing.md),
    ) {
        // A phone on its side has no room for the mark: the words come first.
        if (lit && icon != null && LocalConfiguration.current.screenHeightDp >= 480) Mark(icon)
        val line = if (lit) MaterialTheme.typography.titleLarge else MaterialTheme.typography.titleMedium
        Text(title, style = line, color = MaterialTheme.colorScheme.onSurface, textAlign = TextAlign.Center)
        if (hint != null) Text(hint, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
        action?.invoke()
    }
}

/** A tonal square with an icon in the accent: what Home's head and every empty page of the Relay look open with. */
@Composable
fun Mark(icon: ImageVector) {
    val accent = MaterialTheme.colorScheme.primary
    Box(Modifier.size(40.dp).background(accent.copy(alpha = 0.10f), RoundedCornerShape(Radius.chip)), contentAlignment = Alignment.Center) {
        Icon(icon, contentDescription = null, tint = accent)
    }
}

/** The filled card colour: one step above the page, a touch brighter in light mode so it reads on the grey page. */
@Composable
fun cardColor(): Color = if (isDark()) MaterialTheme.colorScheme.surfaceContainer else MaterialTheme.colorScheme.surfaceContainerHigh

/** The fill of a field one types in, where its bar is glass: more of the card, and some of what comes through. */
internal fun fieldGlass(dark: Boolean): Color = tokensFor(Look.Relay, dark).surfaceVariant.copy(alpha = if (dark) 0.72f else 0.62f)

/** The fill of a field one types in. */
@Composable
fun fieldColor(): Color = when {
    glassOn() -> fieldGlass(isDark())
    LocalLit.current -> MaterialTheme.colorScheme.surface
    else -> cardColor()
}

/** A section header: sentence case, quiet, above its card. */
@Composable
fun SectionHeader(title: String) {
    Text(
        title,
        style = MaterialTheme.typography.titleSmall,
        // It lies on the wallpaper itself, where only the full text colour is sure to be read.
        color = if (LocalLit.current) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = Spacing.xxl, end = Spacing.lg, top = Spacing.lg, bottom = Spacing.sm)
            .semantics { heading() },
    )
}

/** The one corner of a surface in this look; Relay's is rounder. */
@Composable
fun paneCorner() = if (LocalLit.current) Radius.hero else Radius.card

/** A filled, rounded surface that holds a section's rows. No outline: the tone carries the edge. */
@Composable
fun RelayCard(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Column(modifier.fillMaxWidth().padding(horizontal = Spacing.lg, vertical = Spacing.xs).pane(paneCorner())) { content() }
}

/** The colour of a line between rows: the 3:1 edge, so it is seen (owner, 26 December). */
fun dividerColor(scheme: ColorScheme): Color = scheme.outline

/** A line between two rows, inset to line up with the text. */
@Composable
fun RowDivider(inset: Boolean = false) {
    HorizontalDivider(
        modifier = Modifier.padding(start = if (inset) 72.dp else Spacing.lg, end = Spacing.lg),
        color = dividerColor(MaterialTheme.colorScheme),
    )
}

/** A leading icon in a tinted circle. The icon is decorative: the row's text names it. */
@Composable
fun IconBadge(icon: ImageVector, tint: Color, modifier: Modifier = Modifier) {
    Box(
        modifier
            .size(40.dp)
            .clip(CircleShape)
            .background(tint.copy(alpha = if (isDark()) 0.22f else 0.14f)),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(22.dp)) }
}

/**
 * One row inside a [RelayCard]: an optional [leading] mark, the title with a line under it, and what stands at its end,
 * all on one middle line. With [checked] set it is a switch row: the whole row toggles (unless
 * [onClick] is given, then only the Switch does) and TalkBack reads label, text and state as one switch.
 * [danger] paints the label in the error colour. [titleMaxLines] cuts a title that must stay one line (a PC's name)
 * with an ellipsis; others wrap. A row that is not [enabled] is dimmed and does nothing.
 */
@Composable
fun RelayRow(
    title: String,
    supporting: String? = null,
    modifier: Modifier = Modifier,
    checked: Boolean? = null,
    onChecked: ((Boolean) -> Unit)? = null,
    switchEnabled: Boolean = true,
    onClick: (() -> Unit)? = null,
    danger: Boolean = false,
    trailing: (@Composable () -> Unit)? = null,
    titleColor: Color = Color.Unspecified,
    titleMaxLines: Int = Int.MAX_VALUE,
    leading: (@Composable () -> Unit)? = null,
    enabled: Boolean = true,
) {
    val colors = MaterialTheme.colorScheme
    val rowToggles = checked != null && onClick == null && onChecked != null
    val action = when {
        rowToggles -> Modifier.toggleable(value = checked!!, enabled = switchEnabled, role = Role.Switch, onValueChange = onChecked!!)
        onClick != null -> Modifier.clickable(enabled = enabled, role = Role.Button, onClick = onClick).semantics(mergeDescendants = true) {}
        else -> Modifier.semantics(mergeDescendants = true) {}
    }
    val quiet = colors.onSurfaceVariant
    val below = checked != null && trailing != null && bigText()
    Row(
        modifier.sought(title).then(action).fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = Spacing.lg, vertical = Spacing.md),
        Arrangement.spacedBy(Spacing.lg),
        Alignment.CenterVertically,
    ) {
        leading?.invoke()
        Column(Modifier.weight(1f)) {
            val ink = when {
                // A row that is only its switch is as dead as the switch.
                !enabled || (checked != null && !switchEnabled && onClick == null) -> quiet
                danger -> colors.error
                titleColor != Color.Unspecified -> titleColor
                else -> colors.onSurface
            }
            Text(title, color = ink, style = MaterialTheme.typography.bodyLarge, maxLines = titleMaxLines, overflow = TextOverflow.Ellipsis)
            if (supporting != null) Text(supporting, color = quiet, style = MaterialTheme.typography.bodyMedium)
            // With large text a button beside a switch leaves the words no column: it goes under them.
            if (below) trailing?.invoke()
        }
        if (!below) trailing?.invoke()
        // A switch beside a row that taps elsewhere is its own control: it is named by the row's title.
        if (checked != null) RelaySwitch(checked, if (rowToggles) null else onChecked, if (rowToggles) Modifier else Modifier.semantics { contentDescription = title }, enabled = switchEnabled)
    }
}

/** The title of the row a search led to, or null: that row comes into view and glows once. */
val LocalSought = compositionLocalOf<String?> { null }

@Composable
fun Modifier.sought(title: String): Modifier {
    if (LocalSought.current != title) return this
    val place = remember { BringIntoViewRequester() }
    val glow = remember { Animatable(0.16f) }
    LaunchedEffect(place) {
        place.bringIntoView()
        delay(900)
        glow.animateTo(0f, tween(900))
    }
    val ink = MaterialTheme.colorScheme.primary
    return bringIntoViewRequester(place).drawBehind { drawRect(ink, alpha = glow.value) }
}

/** The colours of one switch state. */
data class SwitchInk(val track: Color, val border: Color, val thumb: Color)

/**
 * Relay's switch inks. Material's own put a white track on a white card and fade a disabled switch almost away;
 * here every state keeps its edge and its knob at 3:1.
 */
fun switchInk(s: ColorScheme, on: Boolean, enabled: Boolean): SwitchInk {
    val card = s.surfaceVariant
    val dim = lerp(card, s.onSurfaceVariant, 0.70f)
    val off = lerp(card, s.onSurface, 0.10f)
    return when {
        on && enabled -> SwitchInk(s.primary, s.primary, s.onPrimary)
        on -> SwitchInk(dim, dim, card)
        enabled -> SwitchInk(off, s.onSurfaceVariant, s.onSurfaceVariant)
        else -> SwitchInk(off, dim, dim)
    }
}

/** Every switch in the app. Native keeps Material's colours. */
@Composable
fun RelaySwitch(checked: Boolean, onCheckedChange: ((Boolean) -> Unit)?, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val s = MaterialTheme.colorScheme
    // Gated on the look, not on LocalLit: the Quick panel is Relay without the light behind it.
    val colors = if (dev.phonebridge.app.ui.LocalLook.current == Look.Relay) {
        val (on, off) = switchInk(s, true, true) to switchInk(s, false, true)
        val (dOn, dOff) = switchInk(s, true, false) to switchInk(s, false, false)
        SwitchDefaults.colors(
            checkedTrackColor = on.track, checkedBorderColor = on.border, checkedThumbColor = on.thumb,
            uncheckedTrackColor = off.track, uncheckedBorderColor = off.border, uncheckedThumbColor = off.thumb,
            disabledCheckedTrackColor = dOn.track, disabledCheckedBorderColor = dOn.border, disabledCheckedThumbColor = dOn.thumb,
            disabledUncheckedTrackColor = dOff.track, disabledUncheckedBorderColor = dOff.border, disabledUncheckedThumbColor = dOff.thumb,
        )
    } else {
        SwitchDefaults.colors()
    }
    Switch(checked, onCheckedChange, modifier, enabled = enabled, colors = colors)
}

/** A top-level category entry: its icon (in the Relay look the square every row has), title, live status, chevron. */
@Composable
fun CategoryRow(icon: ImageVector, tint: Color, title: String, status: String, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 72.dp)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = "$title. $status" }
            .padding(horizontal = Spacing.lg, vertical = Spacing.md),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (LocalLit.current) Mark(icon) else IconBadge(icon, tint)
        Column(Modifier.weight(1f).padding(horizontal = Spacing.lg)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
            Text(
                status,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = if (bigText()) 4 else 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** The compact pill search field: filled, fully rounded, with a clear button once there is text. */
@Composable
fun PillSearch(value: String, onValueChange: (String) -> Unit, modifier: Modifier = Modifier) {
    val fill = if (LocalLit.current) Color.Transparent else cardColor()
    TextField(
        value = value,
        onValueChange = onValueChange,
        singleLine = true,
        placeholder = { Text("Search settings") },
        leadingIcon = { Icon(Icons.Filled.Search, null) },
        trailingIcon = {
            if (value.isNotEmpty()) IconButton(onClick = { onValueChange("") }) { Icon(Icons.Filled.Clear, "Clear search") }
        },
        shape = CircleShape,
        colors = TextFieldDefaults.colors(
            focusedContainerColor = fill,
            unfocusedContainerColor = fill,
            focusedIndicatorColor = Color.Transparent,
            unfocusedIndicatorColor = Color.Transparent,
            disabledIndicatorColor = Color.Transparent,
        ),
        modifier = modifier.fillMaxWidth().padding(horizontal = Spacing.lg, vertical = Spacing.sm).then(if (LocalLit.current) Modifier.pane(HOME_CORNER) else Modifier).heightIn(min = 48.dp),
    )
}

// One shape for each thing: every button and field of the app is one of these (OwnComponentsTest).

private val TouchHigh get() = Modifier.heightIn(min = 48.dp)

@Composable
fun RelayButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    colors: ButtonColors = ButtonDefaults.buttonColors(),
    interactionSource: MutableInteractionSource? = null,
    content: @Composable RowScope.() -> Unit,
) = Button(onClick, modifier.then(TouchHigh), enabled, colors = colors, interactionSource = interactionSource, content = content)

@Composable
fun RelayTonalButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: Shape = ButtonDefaults.filledTonalShape,
    colors: ButtonColors = ButtonDefaults.filledTonalButtonColors(),
    interactionSource: MutableInteractionSource? = null,
    contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
    content: @Composable RowScope.() -> Unit,
) = FilledTonalButton(onClick, modifier.then(TouchHigh), enabled, shape, colors, contentPadding = contentPadding, interactionSource = interactionSource, content = content)

@Composable
fun RelayOutlinedButton(onClick: () -> Unit, modifier: Modifier = Modifier, border: BorderStroke, content: @Composable RowScope.() -> Unit) =
    OutlinedButton(onClick, modifier.then(TouchHigh), border = border, content = content)

@Composable
fun RelayTextButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    colors: ButtonColors = ButtonDefaults.textButtonColors(),
    content: @Composable RowScope.() -> Unit,
) = TextButton(onClick, modifier.then(TouchHigh), enabled, colors = colors, content = content)

/** The one chosen of a row is the accent at 0.12, as the open tab is (THEME-FINAL rule 6). */
@Composable
fun SingleChoiceSegmentedButtonRowScope.RelaySegmentedButton(
    selected: Boolean,
    onClick: () -> Unit,
    shape: Shape,
    modifier: Modifier = Modifier,
    label: @Composable () -> Unit,
) = SegmentedButton(
    selected,
    onClick,
    shape,
    modifier.then(TouchHigh),
    colors = SegmentedButtonDefaults.colors(
        activeContainerColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.12f),
        activeContentColor = MaterialTheme.colorScheme.onSurface,
    ),
    label = label,
)

/** Every text field with a frame: the sheet's round corners. */
@Composable
fun RelayTextField(
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    label: (@Composable () -> Unit)? = null,
    placeholder: (@Composable () -> Unit)? = null,
    supportingText: (@Composable () -> Unit)? = null,
    isError: Boolean = false,
    singleLine: Boolean = false,
    maxLines: Int = if (singleLine) 1 else Int.MAX_VALUE,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
) = OutlinedTextField(
    value = value,
    onValueChange = onValueChange,
    modifier = modifier,
    label = label,
    placeholder = placeholder,
    supportingText = supportingText,
    isError = isError,
    singleLine = singleLine,
    maxLines = maxLines,
    keyboardOptions = keyboardOptions,
    shape = RoundedCornerShape(Radius.hero),
)

