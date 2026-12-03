package dev.soranerai.vpnhidenext.ui.dashboard.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.HelpOutline
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.soranerai.vpnhidenext.BuildConfig
import dev.soranerai.vpnhidenext.R
import dev.soranerai.vpnhidenext.domain.models.*
import dev.soranerai.vpnhidenext.ui.theme.*

@Composable
fun SkeletonModuleCard() {
    ElevatedCard(
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(14.dp).fillMaxWidth(),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Box(
                    modifier =
                        Modifier
                            .width(70.dp)
                            .height(16.dp)
                            .background(
                                color = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.1f),
                                shape = RoundedCornerShape(4.dp),
                            ),
                )
                Box(
                    modifier =
                        Modifier
                            .size(8.dp)
                            .background(
                                color = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.1f),
                                shape = CircleShape,
                            ),
                )
            }
            Spacer(Modifier.height(8.dp))
            Box(
                modifier =
                    Modifier
                        .width(100.dp)
                        .height(12.dp)
                        .background(
                            color = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.1f),
                            shape = RoundedCornerShape(4.dp),
                        ),
            )
        }
    }
}

@Composable
fun ModuleCard(
    name: String,
    state: ModuleState,
    nativeResult: NativeResult?,
    selfNeedsRestart: Boolean = false,
    onOpenDiagnosticsDetail: (() -> Unit)? = null,
) {
    when (state) {
        is ModuleState.NotInstalled -> {
            val containerColor = MaterialTheme.colorScheme.surfaceVariant
            val contentColor = MaterialTheme.colorScheme.onSurface
            ModuleCardShell(
                name = name,
                version = null,
                subtitle = stringResource(R.string.dashboard_not_installed),
                dotColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.4f),
                containerColor = containerColor,
                contentColor = contentColor,
                onClick = onOpenDiagnosticsDetail,
            )
        }

        is ModuleState.Installed -> {
            val active = state.active
            val broken = state.brokenReason
            val brokenSubtitleRes =
                when (broken) {
                    KmodBrokenReason.WrongVariant -> R.string.dashboard_kmod_broken_wrong_variant
                    KmodBrokenReason.UnsupportedKernel -> R.string.dashboard_kmod_broken_unsupported_kernel
                    KmodBrokenReason.MissingKprobes -> R.string.dashboard_kmod_broken_no_kprobes
                    KmodBrokenReason.UnknownVariantInactive -> R.string.dashboard_kmod_broken_unknown_variant
                    KmodBrokenReason.AmbiguousLoadFailed -> R.string.dashboard_kmod_broken_ambiguous
                    null -> null
                }

            val targetsText =
                when {
                    brokenSubtitleRes != null -> stringResource(brokenSubtitleRes)
                    active -> stringResource(R.string.dashboard_active_targets, state.targetCount)
                    selfNeedsRestart -> stringResource(R.string.dashboard_installed_restart_app)
                    else -> stringResource(R.string.dashboard_installed_inactive)
                }

            val protectionText =
                if (active && broken == null) {
                    when (nativeResult) {
                        is NativeResult.Checking -> {
                            val statusText = stringResource(R.string.dashboard_protection_checking)
                            "\n" +
                                stringResource(
                                    R.string.dashboard_protection_prefix,
                                    statusText,
                                )
                        }

                        is NativeResult.Ok -> {
                            val statusText = stringResource(R.string.dashboard_protection_ok)
                            "\n" +
                                stringResource(
                                    R.string.dashboard_protection_prefix,
                                    "$statusText (${nativeResult.passed}/${nativeResult.total})",
                                )
                        }

                        is NativeResult.Partial -> {
                            val statusText = stringResource(R.string.dashboard_protection_partial)
                            "\n" +
                                stringResource(
                                    R.string.dashboard_protection_prefix,
                                    "$statusText (${nativeResult.passed}/${nativeResult.total})",
                                )
                        }

                        is NativeResult.Fail -> {
                            val statusText = stringResource(R.string.dashboard_protection_fail)
                            "\n" +
                                stringResource(
                                    R.string.dashboard_protection_prefix,
                                    "$statusText (${nativeResult.passed}/${nativeResult.total})",
                                )
                        }

                        is NativeResult.NoModule -> {
                            "\n" +
                                stringResource(
                                    R.string.dashboard_protection_prefix,
                                    stringResource(R.string.dashboard_protection_no_module),
                                )
                        }

                        is NativeResult.VpnOff -> {
                            "\n" +
                                stringResource(
                                    R.string.dashboard_protection_prefix,
                                    stringResource(R.string.dashboard_protection_vpn_off),
                                )
                        }

                        null -> {
                            ""
                        }
                    }
                } else {
                    ""
                }

            val subtitle = targetsText + protectionText

            val isFail = broken != null || (active && (nativeResult is NativeResult.Fail || nativeResult is NativeResult.NoModule))
            val isPartial = active && nativeResult is NativeResult.Partial
            val isOk = active && nativeResult is NativeResult.Ok
            val isVpnOff = active && nativeResult is NativeResult.VpnOff

            val (containerColor, contentColor, dotColor) =
                getCardColors(
                    isFail = isFail,
                    isPartial = isPartial,
                    isOk = isOk,
                    isVpnOff = isVpnOff,
                    active = active,
                )
            ModuleCardShell(
                name = name,
                version = state.version,
                subtitle = subtitle,
                dotColor = dotColor,
                containerColor = containerColor,
                contentColor = contentColor,
                showLoading = active && broken == null && nativeResult is NativeResult.Checking,
                isKmod = state.isKmodType,
                onClick = onOpenDiagnosticsDetail,
            )
        }
    }
}

@Composable
fun LsposedCard(
    state: LsposedState,
    javaResult: JavaResult?,
    selfNeedsRestart: Boolean,
    onOpenDiagnosticsDetail: (() -> Unit)? = null,
) {
    val moduleName = stringResource(R.string.dashboard_lsposed_module)
    val installedVersion = BuildConfig.VERSION_NAME
    when (state) {
        is LsposedState.NotInstalled -> {
            val containerColor = MaterialTheme.colorScheme.surfaceVariant
            val contentColor = MaterialTheme.colorScheme.onSurface
            ModuleCardShell(
                name = moduleName,
                version = installedVersion,
                subtitle = stringResource(R.string.dashboard_not_installed),
                dotColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.4f),
                containerColor = containerColor,
                contentColor = contentColor,
                onClick = onOpenDiagnosticsDetail,
            )
        }

        is LsposedState.InstalledInactive -> {
            val containerColor = MaterialTheme.colorScheme.surfaceVariant
            val contentColor = MaterialTheme.colorScheme.onSurface
            ModuleCardShell(
                name = moduleName,
                version = installedVersion,
                subtitle = stringResource(R.string.dashboard_installed_inactive),
                dotColor = MaterialTheme.colorScheme.onSurfaceVariant,
                containerColor = containerColor,
                contentColor = contentColor,
                onClick = onOpenDiagnosticsDetail,
            )
        }

        is LsposedState.Active -> {
            val targetsText = stringResource(R.string.dashboard_active_targets, state.targetCount)
            val protectionText =
                when (javaResult) {
                    is JavaResult.Checking -> {
                        val statusText = stringResource(R.string.dashboard_protection_checking)
                        "\n" +
                            stringResource(
                                R.string.dashboard_protection_prefix,
                                statusText,
                            )
                    }

                    is JavaResult.Ok -> {
                        val statusText = stringResource(R.string.dashboard_protection_ok)
                        "\n" +
                            stringResource(
                                R.string.dashboard_protection_prefix,
                                "$statusText (${javaResult.passed}/${javaResult.total})",
                            )
                    }

                    is JavaResult.Partial -> {
                        val statusText = stringResource(R.string.dashboard_protection_partial)
                        "\n" +
                            stringResource(
                                R.string.dashboard_protection_prefix,
                                "$statusText (${javaResult.passed}/${javaResult.total})",
                            )
                    }

                    is JavaResult.Fail -> {
                        val statusText = stringResource(R.string.dashboard_protection_fail)
                        "\n" +
                            stringResource(
                                R.string.dashboard_protection_prefix,
                                "$statusText (${javaResult.passed}/${javaResult.total})",
                            )
                    }

                    is JavaResult.HooksInactive -> {
                        "\n" +
                            stringResource(
                                R.string.dashboard_protection_prefix,
                                stringResource(R.string.dashboard_protection_hooks_inactive),
                            )
                    }

                    is JavaResult.VpnOff -> {
                        "\n" +
                            stringResource(
                                R.string.dashboard_protection_prefix,
                                stringResource(R.string.dashboard_protection_vpn_off),
                            )
                    }

                    null -> {
                        ""
                    }
                }

            val subtitle = targetsText + protectionText

            val isFail = javaResult is JavaResult.Fail || javaResult is JavaResult.HooksInactive
            val isPartial = javaResult is JavaResult.Partial
            val isOk = javaResult is JavaResult.Ok
            val isVpnOff = javaResult is JavaResult.VpnOff

            val (containerColor, contentColor, dotColor) =
                getCardColors(
                    isFail = isFail,
                    isPartial = isPartial,
                    isOk = isOk,
                    isVpnOff = isVpnOff,
                    active = true,
                )
            ModuleCardShell(
                name = moduleName,
                version = installedVersion,
                subtitle = subtitle,
                dotColor = dotColor,
                containerColor = containerColor,
                contentColor = contentColor,
                showLoading = javaResult is JavaResult.Checking,
                onClick = onOpenDiagnosticsDetail,
            )
        }
    }
}

@Composable
fun ModuleCardShell(
    name: String,
    version: String?,
    subtitle: String,
    dotColor: Color,
    containerColor: Color,
    contentColor: Color = MaterialTheme.colorScheme.onSurface,
    showLoading: Boolean = false,
    isKmod: Boolean? = null,
    onClick: (() -> Unit)? = null,
) {
    ElevatedCard(
        shape = RoundedCornerShape(16.dp),
        colors = CardDefaults.elevatedCardColors(containerColor = containerColor),
        modifier =
            Modifier.fillMaxWidth().let { m ->
                if (onClick != null) m.clickable(onClick = onClick) else m
            },
    ) {
        Column(modifier = Modifier.padding(14.dp).fillMaxWidth()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    text = name,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = contentColor,
                    maxLines = 1,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (onClick != null) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Outlined.HelpOutline,
                        contentDescription = null,
                        modifier = Modifier.size(17.dp),
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            val subtitleLines = subtitle.split("\n", limit = 2)
            val statusLine = subtitleLines.getOrElse(1) { subtitleLines[0] }
            val checkCounts = Regex("\\s\\(\\d+/\\d+\\)$").find(statusLine)
            val primaryStatus = if (checkCounts != null) statusLine.substring(0, checkCounts.range.first) else statusLine
            val secondaryStatus = subtitleLines.firstOrNull()?.takeIf { subtitleLines.size > 1 }
            Spacer(Modifier.height(10.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (showLoading) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(9.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    Box(Modifier.size(9.dp).background(dotColor, CircleShape))
                }
                Spacer(Modifier.width(6.dp))
                Text(
                    text = primaryStatus,
                    style = MaterialTheme.typography.labelMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = contentColor,
                )
            }
            if (checkCounts != null) {
                Spacer(Modifier.height(4.dp))
                Text(
                    text = checkCounts.value.trim(),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (secondaryStatus != null) {
                Spacer(Modifier.height(4.dp))
                Text(
                    text = secondaryStatus,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 3,
                    lineHeight = MaterialTheme.typography.bodySmall.fontSize * 1.2f,
                )
            }
            if (version != null || isKmod != null) {
                Spacer(Modifier.height(6.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (version != null) {
                        Text(
                            text = "v$version",
                            maxLines = 1,
                            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.Medium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.background(contentColor.copy(alpha = 0.06f), RoundedCornerShape(4.dp))
                                .padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                    if (isKmod != null) {
                        Text(
                            text = if (isKmod) "kmod" else "built-in",
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.Medium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.background(contentColor.copy(alpha = 0.06f), RoundedCornerShape(4.dp))
                                .padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun getCardColors(
    isFail: Boolean,
    isPartial: Boolean,
    isOk: Boolean,
    active: Boolean,
    isVpnOff: Boolean = false,
): Triple<Color, Color, Color> {
    val darkTheme = isSystemInDarkTheme()
    val statusColor =
        when {
            isFail -> if (darkTheme) Color(0xFFFFB4AB) else Color(0xFFBA1A1A)
            isPartial -> if (darkTheme) Color(0xFFFFC071) else Color(0xFF8A4F00)
            isOk -> if (darkTheme) Color(0xFF81D59B) else Color(0xFF176D37)
            isVpnOff || !active -> MaterialTheme.colorScheme.onSurfaceVariant
            else -> MaterialTheme.colorScheme.onSurfaceVariant
        }
    return Triple(
        MaterialTheme.colorScheme.surfaceContainerLow,
        MaterialTheme.colorScheme.onSurface,
        statusColor,
    )
}
