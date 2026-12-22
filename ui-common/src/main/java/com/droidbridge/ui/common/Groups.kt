package com.droidbridge.ui.common

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MediumTopAppBar
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.droidbridge.ui.R

private val GroupCorner = 20.dp
private val RowCorner = 4.dp
/** The outline of a group, also for a card that stands alone. */
val GroupShape = RoundedCornerShape(GroupCorner)
private val RowGap = 2.dp
/** The status card's own icon, which the icons of its rows are centred under. */
val StatusIconSize = 56.dp

/** One group of [GroupItem] rows: a surface each, a narrow gap between, rounded together at the outside. */
@Composable
fun GroupCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier.fillMaxWidth().clip(GroupShape),
        verticalArrangement = Arrangement.spacedBy(RowGap),
        content = content,
    )
}

/** The [GroupCard] look for row [index] of [count] in a lazy list, which cannot sit in one card. */
fun Modifier.inGroup(index: Int, count: Int): Modifier {
    val top = if (index == 0) GroupCorner else RowCorner
    val bottom = if (index == count - 1) GroupCorner else RowCorner
    return padding(bottom = if (index == count - 1) 0.dp else RowGap)
        .clip(RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom))
}

/** One row of a group. */
@Composable
fun GroupItem(
    headlineContent: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    supportingContent: (@Composable () -> Unit)? = null,
    leadingContent: (@Composable () -> Unit)? = null,
    trailingContent: (@Composable () -> Unit)? = null,
) {
    ListItem(
        headlineContent = headlineContent,
        supportingContent = supportingContent,
        leadingContent = leadingContent,
        trailingContent = trailingContent,
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        modifier = Modifier.clip(RoundedCornerShape(RowCorner)).then(modifier),
    )
}

/** One row inside a status card: it takes the card's own colors, and its icon lines up with the card's. */
@Composable
fun StatusCardItem(
    headlineContent: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    supportingContent: (@Composable () -> Unit)? = null,
    leadingContent: (@Composable () -> Unit)? = null,
    trailingContent: (@Composable () -> Unit)? = null,
) {
    val color = LocalContentColor.current
    ListItem(
        headlineContent = headlineContent,
        supportingContent = supportingContent,
        leadingContent = leadingContent?.let { icon ->
            { Box(Modifier.width(StatusIconSize), contentAlignment = Alignment.Center) { icon() } }
        },
        trailingContent = trailingContent,
        colors = ListItemDefaults.colors(
            containerColor = Color.Transparent,
            headlineColor = color,
            supportingColor = color,
            leadingIconColor = color,
            trailingIconColor = color,
        ),
        modifier = modifier,
    )
}

@Composable
fun SectionTitle(@StringRes title: Int, modifier: Modifier = Modifier) {
    Text(
        stringResource(title),
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = modifier.padding(start = 16.dp, bottom = 8.dp),
    )
}

enum class RowTone { Accent, Neutral, Error }

/** The leading icon of a list row on its tonal disc; the row's text already names it. */
@Composable
fun RowIcon(@DrawableRes icon: Int, tone: RowTone = RowTone.Accent) {
    val colors = MaterialTheme.colorScheme
    val (container, content) = when (tone) {
        RowTone.Accent -> colors.primaryContainer to colors.onPrimaryContainer
        RowTone.Neutral -> colors.surfaceContainerHighest to colors.onSurfaceVariant
        RowTone.Error -> colors.errorContainer to colors.onErrorContainer
    }
    Box(Modifier.size(40.dp).background(container, CircleShape), contentAlignment = Alignment.Center) {
        Icon(painterResource(icon), contentDescription = null, tint = content, modifier = Modifier.size(22.dp))
    }
}

/** The trailing mark of a row that opens another page. */
@Composable
fun RowChevron() {
    Icon(painterResource(R.drawable.ic_chevron_right), contentDescription = null)
}

/** A switch whose thumb carries a check while on, so its state does not rest on color alone. */
@Composable
fun CheckSwitch(
    checked: Boolean,
    onCheckedChange: ((Boolean) -> Unit)?,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    Switch(
        checked = checked,
        onCheckedChange = onCheckedChange,
        enabled = enabled,
        modifier = modifier,
        thumbContent = if (checked) ({
            Icon(painterResource(R.drawable.ic_check), contentDescription = null, modifier = Modifier.size(SwitchDefaults.IconSize))
        }) else null,
    )
}

/** A tab's large title. It keeps the page's color while scrolled: on a wide window the bar ends with the content. */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
fun TabTopBar(title: @Composable () -> Unit, scroll: TopAppBarScrollBehavior, actions: @Composable RowScope.() -> Unit = {}) {
    MediumTopAppBar(
        title = title,
        scrollBehavior = scroll,
        actions = actions,
        colors = TopAppBarDefaults.topAppBarColors(scrolledContainerColor = MaterialTheme.colorScheme.surface),
    )
}
