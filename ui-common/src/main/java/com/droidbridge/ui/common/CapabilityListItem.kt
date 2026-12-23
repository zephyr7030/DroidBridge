package com.droidbridge.ui.common

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.droidbridge.ui.R
import com.droidbridge.ui.client.CapabilityAction
import com.droidbridge.ui.client.CapabilityRow
import com.droidbridge.ui.client.CapabilityRowKey
import com.droidbridge.ui.client.CapabilityRowState
import com.droidbridge.ui.client.checkingCapabilityStates
import com.droidbridge.ui.client.settledCapabilityStates

/** One capability fact with its next step; the page that lists it owns what the step does. */
@Composable
fun CapabilityListItem(
    row: CapabilityRow,
    refreshing: Boolean,
    emphasized: Boolean = true,
    inStatusCard: Boolean = false,
    modifier: Modifier = Modifier,
    onAction: () -> Unit,
) {
    val action = row.action
    val reason = rowReason(row)
    val loadingDescription = stringResource(R.string.state_loading)
    val headline: @Composable () -> Unit = { Text(stringResource(rowTitle(row.key))) }
    val supporting: @Composable () -> Unit = {
        Column {
            Text(listOfNotNull(rowState(row), rowPurpose(row)).map { stringResource(it) }.joinToString(" · "))
            reason?.let { Text(stringResource(it)) }
        }
    }
    val leading: @Composable () -> Unit = {
        RowIcon(statusIcon(row.state), if (row.state in settledCapabilityStates) RowTone.Accent else RowTone.Neutral)
    }
    val trailing: (@Composable () -> Unit)? = when {
        refreshing -> ({
            CircularProgressIndicator(
                modifier = Modifier.size(24.dp).semantics { contentDescription = loadingDescription },
            )
        })
        action != null -> ({
            val tag = Modifier.testTag("cap:${rowTag(row.key)}:${action.name.lowercase()}")
            if (emphasized) {
                Button(onClick = onAction, modifier = tag) { Text(stringResource(actionText(action))) }
            } else {
                FilledTonalButton(onClick = onAction, modifier = tag) { Text(stringResource(actionText(action))) }
            }
        })
        else -> null
    }
    val clickable = modifier.clickable(enabled = action != null && !refreshing, onClick = onAction)
        .testTag("cap:${rowTag(row.key)}")
    if (inStatusCard) {
        StatusCardItem(headline, clickable, supporting, leading, trailing)
    } else {
        GroupItem(headline, clickable, supporting, leading, trailing)
    }
}

/** The setup state every page states alike; until [checking] ends, a count could still change. */
@Composable
fun setupSummary(pending: Int, checking: Boolean): String = when {
    checking -> stringResource(R.string.capabilities_checking)
    pending > 0 -> pluralStringResource(R.plurals.capabilities_remaining, pending, pending)
    else -> stringResource(R.string.home_all_ready)
}

@StringRes private fun rowTitle(key: CapabilityRowKey): Int = when (key) {
    CapabilityRowKey.Runtime -> R.string.cap_runtime_title
    CapabilityRowKey.RootBackend -> R.string.cap_root_backend_title
    CapabilityRowKey.Shizuku -> R.string.cap_shizuku_title
    CapabilityRowKey.LocalNetwork -> R.string.cap_local_network_title
    CapabilityRowKey.NotificationAccess -> R.string.cap_notification_access_title
    CapabilityRowKey.ExactAlarm -> R.string.cap_exact_schedules_title
    CapabilityRowKey.Accessibility -> R.string.cap_accessibility_title
    CapabilityRowKey.AppLaunch -> R.string.cap_app_launch_title
    CapabilityRowKey.SecondScreenWindow -> R.string.cap_second_screen_title
    CapabilityRowKey.ScreenCapture -> R.string.cap_screen_capture_title
    CapabilityRowKey.BackgroundKeeper -> R.string.cap_background_keeper_title
    CapabilityRowKey.BatteryOptimization -> R.string.cap_battery_optimization_title
    CapabilityRowKey.BackgroundRestriction -> R.string.cap_background_restriction_title
    CapabilityRowKey.VendorAutostart -> R.string.cap_vendor_autostart_title
    CapabilityRowKey.RecentsLock -> R.string.cap_recents_lock_title
}

@StringRes private fun rowState(row: CapabilityRow): Int = when (row.state) {
    CapabilityRowState.Ready -> if (row.key == CapabilityRowKey.BatteryOptimization) R.string.state_unrestricted else R.string.state_ready
    CapabilityRowState.Starting -> R.string.state_starting
    CapabilityRowState.Unavailable -> R.string.state_unavailable
    CapabilityRowState.NotInstalled -> when (row.key) {
        CapabilityRowKey.Shizuku -> R.string.shizuku_state_not_installed
        else -> R.string.state_not_installed
    }
    CapabilityRowState.CompatRequired -> R.string.shizuku_state_compat_required
    CapabilityRowState.UpdateRequired -> R.string.state_update_required
    CapabilityRowState.RestartToUpdate -> R.string.state_restart_to_update
    CapabilityRowState.Updating -> R.string.state_updating
    CapabilityRowState.NotRunning -> R.string.shizuku_state_not_running
    CapabilityRowState.NotAuthorized -> R.string.shizuku_state_not_authorized
    CapabilityRowState.Connecting -> R.string.shizuku_state_connecting
    CapabilityRowState.Connected -> R.string.shizuku_state_connected
    CapabilityRowState.IncompatibleIdentity -> R.string.shizuku_state_incompatible_identity
    CapabilityRowState.NotAllowed -> when (row.key) {
        CapabilityRowKey.BatteryOptimization -> R.string.state_battery_optimized
        CapabilityRowKey.BackgroundRestriction -> R.string.state_background_restricted
        else -> R.string.state_not_allowed
    }
    CapabilityRowState.InUse -> R.string.state_in_use
    CapabilityRowState.Active -> R.string.state_active
    CapabilityRowState.Unknown -> R.string.state_unknown
    CapabilityRowState.KeptByModule -> R.string.state_kept_by_module
    CapabilityRowState.KeptByShizuku -> R.string.state_kept_by_shizuku
    CapabilityRowState.KeepAliveWaiting -> R.string.state_keep_alive_waiting
    CapabilityRowState.KeepAliveOff -> R.string.state_keep_alive_off
    CapabilityRowState.NotConfirmed -> R.string.state_not_confirmed
    CapabilityRowState.Confirmed -> R.string.state_confirmed
}

@StringRes private fun actionText(action: CapabilityAction): Int = when (action) {
    CapabilityAction.Retry -> R.string.action_retry
    CapabilityAction.Recheck -> R.string.action_recheck
    CapabilityAction.Allow -> R.string.action_allow
    CapabilityAction.Diagnostics -> R.string.diagnostics_title
    CapabilityAction.InstallShizuku -> R.string.action_install_shizuku
    CapabilityAction.OpenShizuku -> R.string.action_open_shizuku
    CapabilityAction.Authorize -> R.string.action_authorize
    CapabilityAction.OpenSettings -> R.string.action_open_settings
    CapabilityAction.StartCapture -> R.string.action_start_capture
    CapabilityAction.StopCapture -> R.string.action_stop_capture
    CapabilityAction.AllowBattery -> R.string.action_allow
    CapabilityAction.OpenAppDetails -> R.string.action_open_app_details
    CapabilityAction.OpenAutostart -> R.string.action_open_settings
    CapabilityAction.ShowRecentsLockHelp -> R.string.action_show_how
    CapabilityAction.TurnOnKeepAlive -> R.string.action_turn_on
    CapabilityAction.TurnOffKeepAlive -> R.string.action_turn_off
}

/** What a missing permission is for, unless its name says so already. */
@StringRes private fun rowPurpose(row: CapabilityRow): Int? {
    if (row.state in settledCapabilityStates || row.state in checkingCapabilityStates) return null
    return when (row.key) {
        CapabilityRowKey.Shizuku -> R.string.cap_shizuku_purpose
        CapabilityRowKey.Accessibility -> R.string.cap_accessibility_purpose
        CapabilityRowKey.NotificationAccess -> R.string.cap_notification_access_purpose
        CapabilityRowKey.ExactAlarm -> R.string.cap_exact_schedules_purpose
        CapabilityRowKey.LocalNetwork -> R.string.cap_local_network_purpose
        CapabilityRowKey.ScreenCapture -> R.string.cap_screen_capture_purpose
        else -> null
    }
}

@StringRes private fun rowReason(row: CapabilityRow): Int? {
    if (row.key != CapabilityRowKey.Runtime) return null
    return row.reason?.let(ReasonText::resource)
}

@DrawableRes private fun statusIcon(state: CapabilityRowState): Int = when (state) {
    CapabilityRowState.Ready, CapabilityRowState.Connected, CapabilityRowState.Active,
    CapabilityRowState.KeptByModule, CapabilityRowState.KeptByShizuku, CapabilityRowState.Confirmed -> R.drawable.ic_status_success
    CapabilityRowState.NotConfirmed, CapabilityRowState.KeepAliveWaiting, CapabilityRowState.KeepAliveOff -> R.drawable.ic_status_unknown
    CapabilityRowState.Starting, CapabilityRowState.Connecting, CapabilityRowState.Updating ->
        R.drawable.ic_status_schedule
    CapabilityRowState.Unknown -> R.drawable.ic_status_unknown
    else -> R.drawable.ic_status_error
}

private fun rowTag(key: CapabilityRowKey): String = when (key) {
    CapabilityRowKey.Runtime -> "runtime"
    CapabilityRowKey.RootBackend -> "root_backend"
    CapabilityRowKey.Shizuku -> "shizuku"
    CapabilityRowKey.LocalNetwork -> "local_network"
    CapabilityRowKey.NotificationAccess -> "notification_access"
    CapabilityRowKey.ExactAlarm -> "exact_alarm"
    CapabilityRowKey.Accessibility -> "accessibility"
    CapabilityRowKey.AppLaunch -> "app_launch"
    CapabilityRowKey.SecondScreenWindow -> "second_screen_window"
    CapabilityRowKey.ScreenCapture -> "screen_capture"
    CapabilityRowKey.BackgroundKeeper -> "background_keeper"
    CapabilityRowKey.BatteryOptimization -> "battery_optimization"
    CapabilityRowKey.BackgroundRestriction -> "background_restriction"
    CapabilityRowKey.VendorAutostart -> "vendor_autostart"
    CapabilityRowKey.RecentsLock -> "recents_lock"
}
