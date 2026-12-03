package dev.soranerai.vpnhidenext

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Work
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.graphics.drawable.toBitmap
import dev.soranerai.vpnhidenext.db.PolicyListMode

@Composable
internal fun AppRow(
    app: AppEntry,
    listMode: PolicyListMode,
    installed: InstalledModules,
    systemTargetable: Boolean,
    onToggle: (Layer) -> Unit,
    onToggleAll: () -> Unit,
    onTogglePort: () -> Unit,
    onSettingsClick: () -> Unit,
    onLockedSystemClick: () -> Unit,
) {
    Surface(
        modifier =
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 4.dp)
                .clip(RoundedCornerShape(16.dp))
                .clickable {
                    if (systemTargetable) onToggleAll() else onLockedSystemClick()
                },
        color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.3f),
    ) {
        Row(
            modifier = Modifier.padding(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(modifier = Modifier.size(40.dp)) {
                app.icon?.let {
                    Image(
                        bitmap = it.toBitmap(48, 48).asImageBitmap(),
                        contentDescription = null,
                        modifier = Modifier.fillMaxSize(),
                    )
                } ?: Box(modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface, CircleShape))

                ProfileIconBadge(app.userId)
            }

            Spacer(Modifier.width(12.dp))

            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = app.label,
                    fontWeight = FontWeight.Bold,
                    fontSize = 16.sp,
                    color = if (app.userId != 0) MaterialTheme.colorScheme.secondary else Color.Unspecified,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = app.packageName,
                    fontSize = 12.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(2.dp))
                UidChip(app.uid)
                if (app.isSystem) {
                    Spacer(Modifier.height(4.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        AppMetadataChip(
                            text = stringResource(R.string.app_badge_system),
                            containerColor = MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        )
                        if (app.isAutomaticallySelectedSystem(listMode)) {
                            AppMetadataChip(
                                text = stringResource(R.string.app_badge_auto_selected),
                                containerColor = MaterialTheme.colorScheme.primaryContainer,
                                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                            )
                        }
                    }
                }
            }

            IconButton(onClick = onSettingsClick) {
                Icon(
                    Icons.Default.Tune,
                    contentDescription = stringResource(R.string.app_row_settings_desc),
                    tint =
                        if (app.hasHookOverride || app.portRules.isNotEmpty()) {
                            if (app.userId != 0) MaterialTheme.colorScheme.secondary else MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f)
                        },
                )
            }

            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (installed.kmod) {
                    ProtectionChip("N", app.kmod, systemTargetable, app.userId, listMode) { onToggle(Layer.KMOD) }
                }

                ProtectionChip("F", app.lsposed, systemTargetable, app.userId, listMode) { onToggle(Layer.LSPOSED) }
                ProtectionChip("P", app.portHiding, systemTargetable, app.userId, listMode) { onTogglePort() }
            }
        }
    }
}

@Composable
private fun AppMetadataChip(
    text: String,
    containerColor: Color,
    contentColor: Color,
) {
    Surface(
        shape = RoundedCornerShape(4.dp),
        color = containerColor,
        contentColor = contentColor,
    ) {
        Text(
            text = text,
            fontSize = 9.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 5.dp, vertical = 2.dp),
        )
    }
}

@Composable
private fun ProtectionChip(
    label: String,
    active: Boolean,
    installed: Boolean,
    userId: Int = 0,
    listMode: PolicyListMode = PolicyListMode.BLACKLIST,
    onClick: () -> Unit,
) {
    val activeColor = if (userId != 0) MaterialTheme.colorScheme.secondary else MaterialTheme.colorScheme.primary
    val onActiveColor = if (userId != 0) MaterialTheme.colorScheme.onSecondary else MaterialTheme.colorScheme.onPrimary
    val color = if (active) activeColor else MaterialTheme.colorScheme.surfaceVariant
    val textColor = if (active) onActiveColor else MaterialTheme.colorScheme.onSurfaceVariant

    Surface(
        onClick = onClick,
        enabled = installed,
        shape = RoundedCornerShape(8.dp),
        color = color.copy(alpha = if (installed) 1f else 0.3f),
        contentColor = textColor,
        modifier = Modifier.size(32.dp),
    ) {
        Box(
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = if (listMode == PolicyListMode.ALLOWLIST && active) "✓$label" else label,
                fontWeight = FontWeight.Bold,
                fontSize = 13.sp,
            )
        }
    }
}

@Composable
internal fun SkeletonAppRow() {
    Row(
        modifier = Modifier.fillMaxWidth().padding(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ShimmerPlaceholder(modifier = Modifier.size(40.dp).clip(CircleShape))
        Spacer(Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            ShimmerPlaceholder(modifier = Modifier.width(120.dp).height(16.dp))
            Spacer(Modifier.height(4.dp))
            ShimmerPlaceholder(modifier = Modifier.width(180.dp).height(12.dp))
        }
    }
}

@Composable
internal fun BoxScope.ProfileIconBadge(userId: Int) {
    if (userId != 0) {
        Surface(
            modifier = Modifier.align(Alignment.BottomEnd).offset(x = 2.dp, y = 2.dp),
            shape = CircleShape,
            color = MaterialTheme.colorScheme.secondary,
            tonalElevation = 4.dp,
        ) {
            Icon(
                imageVector = Icons.Default.Work,
                contentDescription = null,
                modifier = Modifier.padding(3.dp).size(12.dp),
                tint = MaterialTheme.colorScheme.onSecondary,
            )
        }
    }
}

@Composable
internal fun UidChip(uid: Int) {
    Surface(
        shape = RoundedCornerShape(4.dp),
        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.1f),
        contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
    ) {
        Text(
            text = stringResource(R.string.app_row_uid_format, uid),
            fontFamily = FontFamily.Monospace,
            fontSize = 10.sp,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
            maxLines = 1,
        )
    }
}
