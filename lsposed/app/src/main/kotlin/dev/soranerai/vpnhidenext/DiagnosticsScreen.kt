package dev.soranerai.vpnhidenext

import android.net.ConnectivityManager
import android.net.IpSecManager
import android.net.NetworkCapabilities
import android.net.SocketKeepalive
import android.os.Build
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.soranerai.vpnhidenext.checks.CheckOutput
import dev.soranerai.vpnhidenext.checks.CheckStatus
import dev.soranerai.vpnhidenext.checks.checkBpfIfaceMap
import dev.soranerai.vpnhidenext.checks.checkGetifaddrs
import dev.soranerai.vpnhidenext.checks.checkGetsocknameSpoof
import dev.soranerai.vpnhidenext.checks.checkGetsockoptBind
import dev.soranerai.vpnhidenext.checks.checkInetDiag
import dev.soranerai.vpnhidenext.checks.checkIoctlSiocgifconf
import dev.soranerai.vpnhidenext.checks.checkIoctlSiocgifflags
import dev.soranerai.vpnhidenext.checks.checkIoctlSiocgifmtu
import dev.soranerai.vpnhidenext.checks.checkIpv6LinkLocalBruteforce
import dev.soranerai.vpnhidenext.checks.checkNetlinkAnonymousRoute
import dev.soranerai.vpnhidenext.checks.checkNetlinkGetlink
import dev.soranerai.vpnhidenext.checks.checkNetlinkGetneigh
import dev.soranerai.vpnhidenext.checks.checkNetlinkGetroute
import dev.soranerai.vpnhidenext.checks.checkNetlinkGetrule
import dev.soranerai.vpnhidenext.checks.checkPmtuCachePoisoning
import dev.soranerai.vpnhidenext.checks.checkProcNetDev
import dev.soranerai.vpnhidenext.checks.checkProcNetFibTrie
import dev.soranerai.vpnhidenext.checks.checkProcNetIfInet6
import dev.soranerai.vpnhidenext.checks.checkProcNetIpv6Route
import dev.soranerai.vpnhidenext.checks.checkProcNetRoute
import dev.soranerai.vpnhidenext.checks.checkProcNetTcp
import dev.soranerai.vpnhidenext.checks.checkProcNetTcp6
import dev.soranerai.vpnhidenext.checks.checkProcNetUdp
import dev.soranerai.vpnhidenext.checks.checkProcNetUdp6
import dev.soranerai.vpnhidenext.checks.checkQdiscByIfindex
import dev.soranerai.vpnhidenext.checks.checkRtmGetlinkTrimOracle
import dev.soranerai.vpnhidenext.checks.checkSessionSocket
import dev.soranerai.vpnhidenext.checks.checkTcpInfoMss
import dev.soranerai.vpnhidenext.checks.checkTcpMss
import dev.soranerai.vpnhidenext.checks.checkTimestampingHw
import dev.soranerai.vpnhidenext.checks.checkUdpPmtu
import dev.soranerai.vpnhidenext.checks.checkUidRouteRulesLeak
import dev.soranerai.vpnhidenext.db.AppDatabase
import dev.soranerai.vpnhidenext.db.PolicyListMode
import dev.soranerai.vpnhidenext.generated.IfaceLists
import dev.soranerai.vpnhidenext.ui.theme.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.net.Inet4Address
import java.net.InetAddress
import java.net.NetworkInterface
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

private const val TAG = "VPNHideTest"

@androidx.compose.runtime.Immutable
data class CheckResult(
    val name: String,
    val passed: Boolean?,
    val detail: String,
    val isRunning: Boolean = false,
    val isSkipped: Boolean = false,
)

// Maps each native check's string resource ID to the kernel hook bit indices it depends on.
// Empty array = no specific hook dependency (always runs). A check is skipped when ALL of its
// required bits are disabled in the kernel mask (none set → hook isn't protecting this vector).
private val NATIVE_CHECK_HOOK_BITS: Map<Int, IntArray> =
    mapOf(
        R.string.check_ioctl_flags to intArrayOf(0), // HOOK_DEV_IOCTL
        R.string.check_ioctl_mtu to intArrayOf(0),
        R.string.check_ioctl_conf to intArrayOf(1), // HOOK_SOCK_IOCTL
        R.string.check_getifaddrs to intArrayOf(2, 3, 4), // HOOK_RTNL_FILL, HOOK_INET6_FILL, HOOK_INET_FILL
        R.string.check_netlink_getlink to intArrayOf(2), // HOOK_RTNL_FILL
        R.string.check_netlink_getroute to intArrayOf(7, 9, 10), // HOOK_FIB_DUMP, HOOK_RT6_FILL, HOOK_RT_FILL
        R.string.check_netlink_anonymous_route to intArrayOf(7), // HOOK_FIB_DUMP
        R.string.check_proc_route to intArrayOf(5), // HOOK_FIB_ROUTE
        R.string.check_proc_ipv6_route to intArrayOf(6), // HOOK_IPV6_ROUTE
        R.string.check_proc_if_inet6 to intArrayOf(27), // HOOK_IF6_SEQ
        R.string.check_proc_tcp to intArrayOf(), // proc/net/tcp has no iface names; always runs
        R.string.check_proc_tcp6 to intArrayOf(),
        R.string.check_proc_udp to intArrayOf(),
        R.string.check_proc_udp6 to intArrayOf(),
        R.string.check_proc_dev to intArrayOf(26), // HOOK_DEV_SEQ
        R.string.check_proc_fib_trie to intArrayOf(30), // HOOK_FIB_TRIE
        R.string.check_bpf_iface_map to intArrayOf(17), // HOOK_BPF
        R.string.check_net_iface_enum to intArrayOf(2, 3, 4), // HOOK_RTNL_FILL, HOOK_INET6_FILL, HOOK_INET_FILL
        R.string.check_proc_route_java to intArrayOf(5), // HOOK_FIB_ROUTE
        R.string.check_getsockopt_bind to intArrayOf(11, 12), // HOOK_SETSOCKOPT, HOOK_GETSOCKOPT
        R.string.check_inet_diag to intArrayOf(), // SELinux policy check; no hook dependency
        R.string.check_getsockname_spoof to intArrayOf(14, 15), // HOOK_GETNAME_INET, HOOK_GETNAME_INET6
        R.string.check_netlink_getrule to intArrayOf(8), // HOOK_FIB_RULE_FILL
        R.string.check_tcp_mss to intArrayOf(12), // HOOK_GETSOCKOPT (spoofs IP_MTU + TCP_MAXSEG)
        R.string.check_udp_pmtu to intArrayOf(11), // HOOK_SETSOCKOPT (changes IP_MTU_DISCOVER→PMTUDISC_DONT)
        R.string.check_netlink_getneigh to intArrayOf(), // RTM_GETNEIGH not hooked; always runs
        R.string.check_ipv6_link_local_bruteforce to intArrayOf(28, 29), // HOOK_INET6_BIND_LL, HOOK_UDPV6_SENDMSG
        R.string.check_uid_route_rules_leak to intArrayOf(8), // HOOK_FIB_RULE_FILL (RTM_GETRULE)
        R.string.check_tcp_info_mss to intArrayOf(12), // HOOK_GETSOCKOPT (spoofs TCP_INFO MSS fields)
        R.string.check_qdisc_by_ifindex to intArrayOf(31), // HOOK_TC_FILL_QDISC
        R.string.check_timestamping_hw to intArrayOf(11), // HOOK_SETSOCKOPT (strips HW timestamp bits)
        R.string.check_rtm_getlink_trim_oracle to intArrayOf(2), // HOOK_RTNL_FILL
    )

private fun isCheckSkipped(
    resId: Int,
    hookMask: UInt,
): Boolean {
    val bits = NATIVE_CHECK_HOOK_BITS[resId] ?: return false
    if (bits.isEmpty()) return false
    return bits.none { (hookMask and (1u shl it)) != 0u }
}

/**
 * Depth tiers for native checks, shown as sub-groups under the "Native"
 * section on the diagnostics detail screen:
 * - [CLASSIC] — direct syscalls/proc reads any basic VPN detector checks
 *   first (ioctl, getifaddrs, /proc/net files, /sys/class/net).
 * - [ADVANCED] — targeted netlink queries and protocol-level introspection
 *   less commonly probed (routing tables, rules, neighbor table, MSS/MTU).
 * - [EXTREME] — timing/bruteforce/oracle side-channels and obscure kernel
 *   features that only a determined, VPNHide-aware detector would try.
 */
internal enum class NativeCheckTier { CLASSIC, ADVANCED, EXTREME }

private val NATIVE_CHECK_TIER: Map<Int, NativeCheckTier> =
    mapOf(
        R.string.check_ioctl_flags to NativeCheckTier.CLASSIC,
        R.string.check_ioctl_mtu to NativeCheckTier.CLASSIC,
        R.string.check_ioctl_conf to NativeCheckTier.CLASSIC,
        R.string.check_getifaddrs to NativeCheckTier.CLASSIC,
        R.string.check_netlink_getlink to NativeCheckTier.CLASSIC,
        R.string.check_netlink_getroute to NativeCheckTier.ADVANCED,
        R.string.check_netlink_anonymous_route to NativeCheckTier.EXTREME,
        R.string.check_proc_route to NativeCheckTier.CLASSIC,
        R.string.check_proc_ipv6_route to NativeCheckTier.CLASSIC,
        R.string.check_proc_if_inet6 to NativeCheckTier.CLASSIC,
        R.string.check_proc_tcp to NativeCheckTier.CLASSIC,
        R.string.check_proc_tcp6 to NativeCheckTier.CLASSIC,
        R.string.check_proc_udp to NativeCheckTier.CLASSIC,
        R.string.check_proc_udp6 to NativeCheckTier.CLASSIC,
        R.string.check_proc_dev to NativeCheckTier.CLASSIC,
        R.string.check_proc_fib_trie to NativeCheckTier.ADVANCED,
        R.string.check_bpf_iface_map to NativeCheckTier.ADVANCED,
        R.string.check_net_iface_enum to NativeCheckTier.CLASSIC,
        R.string.check_proc_route_java to NativeCheckTier.CLASSIC,
        R.string.check_getsockopt_bind to NativeCheckTier.ADVANCED,
        R.string.check_inet_diag to NativeCheckTier.ADVANCED,
        R.string.check_getsockname_spoof to NativeCheckTier.ADVANCED,
        R.string.check_netlink_getrule to NativeCheckTier.ADVANCED,
        R.string.check_tcp_mss to NativeCheckTier.ADVANCED,
        R.string.check_udp_pmtu to NativeCheckTier.ADVANCED,
        R.string.check_netlink_getneigh to NativeCheckTier.ADVANCED,
        R.string.check_ipv6_link_local_bruteforce to NativeCheckTier.EXTREME,
        R.string.check_uid_route_rules_leak to NativeCheckTier.ADVANCED,
        R.string.check_tcp_info_mss to NativeCheckTier.EXTREME,
        R.string.check_qdisc_by_ifindex to NativeCheckTier.EXTREME,
        R.string.check_timestamping_hw to NativeCheckTier.EXTREME,
        R.string.check_rtm_getlink_trim_oracle to NativeCheckTier.EXTREME,
        R.string.check_session_ipv4_multicast to NativeCheckTier.EXTREME,
        R.string.check_session_ipv6_multicast to NativeCheckTier.EXTREME,
        R.string.check_session_ipv4_unicast to NativeCheckTier.EXTREME,
        R.string.check_session_ipv6_unicast to NativeCheckTier.EXTREME,
        R.string.check_session_ipv6_scope to NativeCheckTier.EXTREME,
        R.string.check_session_stats_point to NativeCheckTier.EXTREME,
        R.string.check_session_netconf4_point to NativeCheckTier.EXTREME,
        R.string.check_session_netconf6_point to NativeCheckTier.EXTREME,
        R.string.check_session_addrlabel_point to NativeCheckTier.EXTREME,
        R.string.check_session_ipv6_addr_point to NativeCheckTier.EXTREME,
        R.string.check_session_ipv4_route_iif to NativeCheckTier.EXTREME,
        R.string.check_session_ipv6_route_iif to NativeCheckTier.EXTREME,
        R.string.check_session_ipv4_route_oif to NativeCheckTier.EXTREME,
        R.string.check_session_ipv6_route_oif to NativeCheckTier.EXTREME,
        R.string.check_session_qdisc_point to NativeCheckTier.EXTREME,
        R.string.check_session_class_point to NativeCheckTier.EXTREME,
        R.string.check_session_filter_point to NativeCheckTier.EXTREME,
        R.string.check_session_stats_dump to NativeCheckTier.EXTREME,
        R.string.check_session_netconf4_dump to NativeCheckTier.EXTREME,
        R.string.check_session_netconf6_dump to NativeCheckTier.EXTREME,
        R.string.check_session_ipv6_multicast_dump to NativeCheckTier.EXTREME,
        R.string.check_session_ipv6_anycast_dump to NativeCheckTier.EXTREME,
        R.string.check_session_fwmark to NativeCheckTier.EXTREME,
        R.string.check_session_pktoptions to NativeCheckTier.EXTREME,
        R.string.check_session_bind_comparison to NativeCheckTier.EXTREME,
        R.string.check_session_bind_index_comparison to NativeCheckTier.EXTREME,
        R.string.check_session_ioctl_index_alias to NativeCheckTier.EXTREME,
        R.string.check_session_ioctl_mtu_alias to NativeCheckTier.EXTREME,
        R.string.check_session_ioctl_flags_alias to NativeCheckTier.EXTREME,
        R.string.check_session_ioctl_txqlen_alias to NativeCheckTier.EXTREME,
        R.string.check_session_ioctl_type_alias to NativeCheckTier.EXTREME,
        R.string.check_session_ioctl_addr_alias to NativeCheckTier.EXTREME,
        R.string.check_session_route_mark to NativeCheckTier.EXTREME,
        R.string.check_session_route_duplicate to NativeCheckTier.EXTREME,
        R.string.check_session_route_batch to NativeCheckTier.EXTREME,
        R.string.check_session2_ipv6_strict_addr to NativeCheckTier.EXTREME,
        R.string.check_session2_ipv4_strict_addr to NativeCheckTier.EXTREME,
        R.string.check_session2_ipv6_strict_multicast to NativeCheckTier.EXTREME,
        R.string.check_session2_ipv6_strict_anycast to NativeCheckTier.EXTREME,
        R.string.check_session2_mdb_point to NativeCheckTier.EXTREME,
        R.string.check_session2_stats_empty_mask to NativeCheckTier.EXTREME,
        R.string.check_session2_fdb_point to NativeCheckTier.EXTREME,
        R.string.check_session2_fdb_master_dump to NativeCheckTier.EXTREME,
        R.string.check_session2_neighbour_point to NativeCheckTier.EXTREME,
        R.string.check_session2_ethtool_dump to NativeCheckTier.EXTREME,
    )

/**
 * Groups already-localized [CheckResult]s by [NativeCheckTier]. Keyed by
 * name rather than resource ID since that's all [CheckResult] carries —
 * safe because check names are unique within a run.
 */
internal fun groupNativeChecksByTier(
    context: android.content.Context,
    checks: List<CheckResult>,
): Map<NativeCheckTier, List<CheckResult>> {
    val res = context.resources
    val nameToTier =
        NATIVE_CHECK_TIER.entries.associate { (resId, tier) -> res.getString(resId) to tier }
    return checks.groupBy { nameToTier[it.name] ?: NativeCheckTier.CLASSIC }
}

@androidx.compose.runtime.Immutable
internal data class CheckResults(
    val native: List<CheckResult>,
    val java: List<CheckResult>,
) {
    val all
        get() = native + java
}

@Composable
internal fun SectionHeader(
    title: String,
    icon: androidx.compose.ui.graphics.vector.ImageVector? = null,
    tint: androidx.compose.ui.graphics.Color = MaterialTheme.colorScheme.primary,
    modifier: Modifier = Modifier,
) {
    Row(modifier = modifier, verticalAlignment = Alignment.CenterVertically) {
        if (icon != null) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = tint,
                modifier = Modifier.size(16.dp),
            )
            Spacer(Modifier.width(6.dp))
        }
        Text(
            text = title,
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.Bold,
            color = tint,
        )
    }
}

// ==========================================================================
//  Check runner — runs directly in the main process
// ==========================================================================

internal fun getPlaceholderResults(
    context: android.content.Context,
    hookMask: UInt = 0xFFFFFFFFu,
): CheckResults {
    val res = context.resources
    val nativeNames =
        listOf(
            R.string.check_ioctl_flags,
            R.string.check_ioctl_mtu,
            R.string.check_ioctl_conf,
            R.string.check_getifaddrs,
            R.string.check_netlink_getlink,
            R.string.check_netlink_getroute,
            R.string.check_netlink_anonymous_route,
            R.string.check_proc_route,
            R.string.check_proc_ipv6_route,
            R.string.check_proc_if_inet6,
            R.string.check_proc_tcp,
            R.string.check_proc_tcp6,
            R.string.check_proc_udp,
            R.string.check_proc_udp6,
            R.string.check_proc_dev,
            R.string.check_proc_fib_trie,
            R.string.check_bpf_iface_map,
            R.string.check_net_iface_enum,
            R.string.check_proc_route_java,
            R.string.check_getsockopt_bind,
            R.string.check_inet_diag,
            R.string.check_getsockname_spoof,
            R.string.check_netlink_getrule,
            R.string.check_tcp_mss,
            R.string.check_udp_pmtu,
            R.string.check_netlink_getneigh,
            R.string.check_ipv6_link_local_bruteforce,
            R.string.check_uid_route_rules_leak,
            R.string.check_tcp_info_mss,
            R.string.check_qdisc_by_ifindex,
            R.string.check_timestamping_hw,
            R.string.check_rtm_getlink_trim_oracle,
            R.string.check_session_ipv4_multicast,
            R.string.check_session_ipv6_multicast,
            R.string.check_session_ipv4_unicast,
            R.string.check_session_ipv6_unicast,
            R.string.check_session_ipv6_scope,
            R.string.check_session_stats_point,
            R.string.check_session_netconf4_point,
            R.string.check_session_netconf6_point,
            R.string.check_session_addrlabel_point,
            R.string.check_session_ipv6_addr_point,
            R.string.check_session_ipv4_route_iif,
            R.string.check_session_ipv6_route_iif,
            R.string.check_session_ipv4_route_oif,
            R.string.check_session_ipv6_route_oif,
            R.string.check_session_qdisc_point,
            R.string.check_session_class_point,
            R.string.check_session_filter_point,
            R.string.check_session_stats_dump,
            R.string.check_session_netconf4_dump,
            R.string.check_session_netconf6_dump,
            R.string.check_session_ipv6_multicast_dump,
            R.string.check_session_ipv6_anycast_dump,
            R.string.check_session_fwmark,
            R.string.check_session_pktoptions,
            R.string.check_session_bind_comparison,
            R.string.check_session_bind_index_comparison,
            R.string.check_session_ioctl_index_alias,
            R.string.check_session_ioctl_mtu_alias,
            R.string.check_session_ioctl_flags_alias,
            R.string.check_session_ioctl_txqlen_alias,
            R.string.check_session_ioctl_type_alias,
            R.string.check_session_ioctl_addr_alias,
            R.string.check_session_route_mark,
            R.string.check_session_route_duplicate,
            R.string.check_session_route_batch,
            R.string.check_session2_ipv6_strict_addr,
            R.string.check_session2_ipv4_strict_addr,
            R.string.check_session2_ipv6_strict_multicast,
            R.string.check_session2_ipv6_strict_anycast,
            R.string.check_session2_mdb_point,
            R.string.check_session2_stats_empty_mask,
            R.string.check_session2_fdb_point,
            R.string.check_session2_fdb_master_dump,
            R.string.check_session2_neighbour_point,
            R.string.check_session2_ethtool_dump,
        )
    val javaNames =
        listOf(
            R.string.check_active_capabilities,
            R.string.check_active_properties,
            R.string.check_all_networks_vpn,
            R.string.check_link_properties_dns,
            R.string.check_network_callback,
            R.string.check_vpn_callback_suppression,
            R.string.check_get_network_for_type,
        )
    return CheckResults(
        native =
            nativeNames.map { rid ->
                if (isCheckSkipped(rid, hookMask)) {
                    CheckResult(res.getString(rid), true, "", isSkipped = true)
                } else {
                    CheckResult(res.getString(rid), null, "", isRunning = true)
                }
            },
        java = javaNames.map { CheckResult(res.getString(it), null, "", isRunning = true) },
    )
}

internal suspend fun runAllChecks(
    cm: ConnectivityManager,
    context: android.content.Context,
    hookMask: UInt = 0xFFFFFFFFu,
    allowNattKeepaliveProbe: Boolean = true,
    onResult: ((CheckResult, isJava: Boolean) -> Unit)? = null,
): CheckResults =
    coroutineScope {
        VpnHideLog.i(TAG, "========================================")
        VpnHideLog.i(TAG, "=== VPNHide — starting all checks (parallel) ===")
        VpnHideLog.i(TAG, "========================================")

        val res = context.resources

        fun skipOrRun(
            resId: Int,
            block: () -> CheckOutput,
        ): suspend () -> CheckResult =
            {
                val name = res.getString(resId)
                if (isCheckSkipped(resId, hookMask)) {
                    CheckResult(name, true, "", isSkipped = true)
                } else {
                    nativeCheck(name, block)
                }
            }

        fun skipOrRunFn(
            resId: Int,
            fn: (String) -> CheckResult,
        ): suspend () -> CheckResult =
            {
                val name = res.getString(resId)
                if (isCheckSkipped(resId, hookMask)) {
                    CheckResult(name, true, "", isSkipped = true)
                } else {
                    fn(name)
                }
            }

        fun sessionProbe(resId: Int, kind: Int): suspend () -> CheckResult =
            skipOrRunFn(resId) { name ->
                val out = checkSessionSocket(kind)
                when (out.status) {
                    CheckStatus.PASS -> CheckResult(name, true, out.detail)
                    CheckStatus.FAIL -> CheckResult(name, false, out.detail)
                    CheckStatus.NETWORK_BLOCKED -> CheckResult(name, null, out.detail, isSkipped = true)
                }
            }

        val nativeDefs =
            listOf<suspend () -> CheckResult>(
                skipOrRun(R.string.check_ioctl_flags) { checkIoctlSiocgifflags() },
                skipOrRun(R.string.check_ioctl_mtu) { checkIoctlSiocgifmtu() },
                skipOrRun(R.string.check_ioctl_conf) { checkIoctlSiocgifconf() },
                skipOrRun(R.string.check_getifaddrs) { checkGetifaddrs() },
                skipOrRun(R.string.check_netlink_getlink) { checkNetlinkGetlink() },
                skipOrRun(R.string.check_netlink_getroute) { checkNetlinkGetroute() },
                skipOrRun(R.string.check_netlink_anonymous_route) { checkNetlinkAnonymousRoute() },
                skipOrRun(R.string.check_proc_route) { checkProcNetRoute() },
                skipOrRun(R.string.check_proc_ipv6_route) { checkProcNetIpv6Route() },
                skipOrRun(R.string.check_proc_if_inet6) { checkProcNetIfInet6() },
                skipOrRun(R.string.check_proc_tcp) { checkProcNetTcp() },
                skipOrRun(R.string.check_proc_tcp6) { checkProcNetTcp6() },
                skipOrRun(R.string.check_proc_udp) { checkProcNetUdp() },
                skipOrRun(R.string.check_proc_udp6) { checkProcNetUdp6() },
                skipOrRun(R.string.check_proc_dev) { checkProcNetDev() },
                skipOrRun(R.string.check_proc_fib_trie) { checkProcNetFibTrie() },
                skipOrRun(R.string.check_bpf_iface_map) { checkBpfIfaceMap() },
                skipOrRunFn(R.string.check_net_iface_enum) { checkNetworkInterfaceEnum(it) },
                skipOrRunFn(R.string.check_proc_route_java) { checkProcNetRouteJava(it) },
                skipOrRun(R.string.check_getsockopt_bind) { checkGetsockoptBind() },
                skipOrRun(R.string.check_inet_diag) { checkInetDiag() },
                skipOrRun(R.string.check_getsockname_spoof) { checkGetsocknameSpoof() },
                skipOrRun(R.string.check_netlink_getrule) { checkNetlinkGetrule() },
                skipOrRun(R.string.check_tcp_mss) { checkTcpMss() },
                skipOrRun(R.string.check_udp_pmtu) { checkUdpPmtu() },
                skipOrRun(R.string.check_netlink_getneigh) { checkNetlinkGetneigh() },
                skipOrRun(R.string.check_ipv6_link_local_bruteforce) { checkIpv6LinkLocalBruteforce() },
                skipOrRun(R.string.check_uid_route_rules_leak) { checkUidRouteRulesLeak() },
                skipOrRun(R.string.check_tcp_info_mss) { checkTcpInfoMss() },
                skipOrRun(R.string.check_qdisc_by_ifindex) { checkQdiscByIfindex() },
                skipOrRun(R.string.check_timestamping_hw) { checkTimestampingHw() },
                skipOrRun(R.string.check_rtm_getlink_trim_oracle) { checkRtmGetlinkTrimOracle() },
                sessionProbe(R.string.check_session_ipv4_multicast, 0),
                sessionProbe(R.string.check_session_ipv6_multicast, 1),
                sessionProbe(R.string.check_session_ipv4_unicast, 2),
                sessionProbe(R.string.check_session_ipv6_unicast, 3),
                sessionProbe(R.string.check_session_ipv6_scope, 5),
                sessionProbe(R.string.check_session_stats_point, 6),
                sessionProbe(R.string.check_session_netconf4_point, 7),
                sessionProbe(R.string.check_session_netconf6_point, 8),
                sessionProbe(R.string.check_session_addrlabel_point, 9),
                sessionProbe(R.string.check_session_ipv6_addr_point, 10),
                sessionProbe(R.string.check_session_ipv4_route_iif, 11),
                sessionProbe(R.string.check_session_ipv6_route_iif, 12),
                sessionProbe(R.string.check_session_ipv4_route_oif, 13),
                sessionProbe(R.string.check_session_ipv6_route_oif, 14),
                sessionProbe(R.string.check_session_qdisc_point, 15),
                sessionProbe(R.string.check_session_class_point, 16),
                sessionProbe(R.string.check_session_filter_point, 17),
                sessionProbe(R.string.check_session_stats_dump, 18),
                sessionProbe(R.string.check_session_netconf4_dump, 19),
                sessionProbe(R.string.check_session_netconf6_dump, 20),
                sessionProbe(R.string.check_session_ipv6_multicast_dump, 21),
                sessionProbe(R.string.check_session_ipv6_anycast_dump, 22),
                sessionProbe(R.string.check_session_fwmark, 23),
                sessionProbe(R.string.check_session_pktoptions, 25),
                sessionProbe(R.string.check_session_bind_comparison, 26),
                sessionProbe(R.string.check_session_bind_index_comparison, 27),
                sessionProbe(R.string.check_session_ioctl_index_alias, 28),
                sessionProbe(R.string.check_session_ioctl_mtu_alias, 29),
                sessionProbe(R.string.check_session_ioctl_flags_alias, 30),
                sessionProbe(R.string.check_session_ioctl_txqlen_alias, 31),
                sessionProbe(R.string.check_session_ioctl_type_alias, 32),
                sessionProbe(R.string.check_session_ioctl_addr_alias, 33),
                sessionProbe(R.string.check_session_route_mark, 34),
                sessionProbe(R.string.check_session_route_duplicate, 35),
                sessionProbe(R.string.check_session_route_batch, 36),
                sessionProbe(R.string.check_session2_ipv6_strict_addr, 37),
                sessionProbe(R.string.check_session2_ipv4_strict_addr, 38),
                sessionProbe(R.string.check_session2_ipv6_strict_multicast, 39),
                sessionProbe(R.string.check_session2_ipv6_strict_anycast, 40),
                sessionProbe(R.string.check_session2_mdb_point, 41),
                sessionProbe(R.string.check_session2_stats_empty_mask, 42),
                sessionProbe(R.string.check_session2_fdb_point, 43),
                sessionProbe(R.string.check_session2_fdb_master_dump, 44),
                sessionProbe(R.string.check_session2_neighbour_point, 45),
                sessionProbe(R.string.check_session2_ethtool_dump, 46),
            )

        val javaDefs =
            listOf<suspend () -> CheckResult>(
                { checkActiveNetworkCapabilities(cm, res.getString(R.string.check_active_capabilities)) },
                { checkActiveLinkProperties(cm, res.getString(R.string.check_active_properties)) },
                { checkAllNetworksVpn(cm, res.getString(R.string.check_all_networks_vpn)) },
                { checkLinkPropertiesDns(cm, res.getString(R.string.check_link_properties_dns)) },
                { checkNetworkCallback(cm, res.getString(R.string.check_network_callback)) },
                { checkVpnCallbackSuppression(cm, res.getString(R.string.check_vpn_callback_suppression)) },
                { checkGetNetworkForType(cm, res.getString(R.string.check_get_network_for_type)) },
                {
                    checkNattKeepaliveOffload(
                        cm,
                        context.getSystemService(IpSecManager::class.java),
                        res.getString(R.string.check_natt_keepalive_offload),
                        allowNattKeepaliveProbe,
                    )
                },
            )

        val nativeDeferred =
            nativeDefs.map { def ->
                async(Dispatchers.IO) {
                    val r = def()
                    onResult?.invoke(r, false)
                    r
                }
            }

        val javaDeferred =
            javaDefs.map { def ->
                async(Dispatchers.IO) {
                    val r = def()
                    onResult?.invoke(r, true)
                    r
                }
            }

        val native = nativeDeferred.awaitAll()
        val java = javaDeferred.awaitAll()

        val all = native + java
        val scored = all.filter { it.passed != null }
        val passed = scored.count { it.passed == true }
        VpnHideLog.i(TAG, "=== SUMMARY: $passed/${scored.size} passed ===")

        CheckResults(native = native, java = java)
    }

private fun nativeCheck(
    name: String,
    block: () -> CheckOutput,
): CheckResult =
    try {
        val out = block()
        val passed =
            when (out.status) {
                CheckStatus.PASS -> true
                CheckStatus.NETWORK_BLOCKED -> null
                CheckStatus.FAIL -> false
            }
        VpnHideLog.i(TAG, "[$name] ${out.status}: ${out.detail}")
        CheckResult(name, passed, out.detail)
    } catch (e: Exception) {
        val detail = e.message ?: e.javaClass.simpleName
        VpnHideLog.e(TAG, "[$name] $detail", e)
        CheckResult(name, false, detail)
    } catch (e: LinkageError) {
        val detail = e.message ?: e.javaClass.simpleName
        VpnHideLog.e(TAG, "[$name] native diagnostic library is incompatible: $detail", e)
        CheckResult(name, false, detail)
    }

// ==========================================================================
//  Java API checks
// ==========================================================================

private fun checkActiveNetworkCapabilities(
    cm: ConnectivityManager,
    name: String,
): CheckResult {
    val net = cm.activeNetwork ?: return CheckResult(name, true, "no active network")
    val caps = cm.getNetworkCapabilities(net) ?: return CheckResult(name, true, "no capabilities")

    val hasVpn = caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
    val notVpn = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)

    // TransportInfo
    val transportInfo = caps.transportInfo
    val hasVpnTransportInfo = transportInfo?.javaClass?.name?.contains("VpnTransportInfo") == true

    // Physical transports presence
    val physicalTransports = mutableListOf<String>()
    if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) physicalTransports.add("WIFI")
    if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) {
        physicalTransports.add("CELLULAR")
    }
    if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) {
        physicalTransports.add("ETHERNET")
    }
    if (caps.hasTransport(NetworkCapabilities.TRANSPORT_BLUETOOTH)) {
        physicalTransports.add("BLUETOOTH")
    }

    // Signal strength
    val ss = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) caps.signalStrength else -1
    val isUnspecifiedSignal = ss == NetworkCapabilities.SIGNAL_STRENGTH_UNSPECIFIED
    val hasWifi = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
    val suspiciousSignal = hasWifi && isUnspecifiedSignal

    // Bandwidth
    val down = caps.linkDownstreamBandwidthKbps
    val up = caps.linkUpstreamBandwidthKbps
    val suspiciousHighBandwidth = !hasVpn && (down > 10_000_000 || up > 10_000_000)
    val suspiciousZeroBandwidth = !hasVpn && (down == 0 || up == 0)

    val passed =
        !hasVpn &&
            notVpn &&
            !hasVpnTransportInfo &&
            physicalTransports.isNotEmpty() &&
            !suspiciousSignal &&
            !suspiciousHighBandwidth &&
            !suspiciousZeroBandwidth

    val detail =
        buildString {
            append("hasTransport(VPN)=$hasVpn")
            append(", NET_CAPABILITY_NOT_VPN=$notVpn")
            append(", transportInfo=${transportInfo?.javaClass?.simpleName ?: "null"}")
            append(", physical=[${physicalTransports.joinToString()}]")
            val sigStr = if (isUnspecifiedSignal) "unspec" else ss.toString()
            append(", signalStrength=$sigStr")
            append(", bandwidth=${down}D/${up}U Kbps")
            if (!passed) {
                val issues = mutableListOf<String>()
                if (hasVpn) issues.add("has TRANSPORT_VPN")
                if (!notVpn) issues.add("missing NOT_VPN")
                if (hasVpnTransportInfo) issues.add("has VpnTransportInfo")
                if (physicalTransports.isEmpty()) issues.add("no physical transports")
                if (suspiciousSignal) issues.add("suspicious unspecified signal")
                if (suspiciousHighBandwidth || suspiciousZeroBandwidth) {
                    issues.add("suspicious bandwidth values")
                }
                append(" (issues: ${issues.joinToString(", ")})")
            }
        }
    return CheckResult(name, passed, detail)
}

private fun checkNetworkInterfaceEnum(name: String): CheckResult {
    return try {
        val ifaces =
            NetworkInterface.getNetworkInterfaces()
                ?: return CheckResult(name, true, "returned null")
        val allNames = mutableListOf<String>()
        val vpnNames = mutableListOf<String>()
        for (iface in ifaces) {
            allNames.add(iface.name)
            if (IfaceLists.isVpnIface(iface.name)) vpnNames.add(iface.name)
        }
        val detail =
            if (vpnNames.isEmpty()) {
                "${allNames.size} ifaces [${allNames.joinToString()}], no VPN"
            } else {
                "VPN [${vpnNames.joinToString()}] in [${allNames.joinToString()}]"
            }
        CheckResult(name, vpnNames.isEmpty(), detail)
    } catch (e: Exception) {
        CheckResult(name, false, "${e.message}")
    }
}

@Suppress("DEPRECATION")
private fun checkAllNetworksVpn(
    cm: ConnectivityManager,
    name: String,
): CheckResult {
    val networks = cm.allNetworks
    if (networks.isEmpty()) return CheckResult(name, true, "no networks")
    val vpnNetworks =
        networks.filter { net ->
            cm.getNetworkCapabilities(net)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) ==
                true
        }
    val detail =
        if (vpnNetworks.isEmpty()) {
            "${networks.size} networks, none have TRANSPORT_VPN"
        } else {
            "${vpnNetworks.size} network(s) with TRANSPORT_VPN"
        }
    return CheckResult(name, vpnNetworks.isEmpty(), detail)
}

private fun checkActiveLinkProperties(
    cm: ConnectivityManager,
    name: String,
): CheckResult {
    val net = cm.activeNetwork ?: return CheckResult(name, true, "no active network")
    val lp = cm.getLinkProperties(net) ?: return CheckResult(name, true, "no link properties")

    val ifname = lp.interfaceName ?: "(null)"
    val isVpnIface = IfaceLists.isVpnIface(ifname)

    val routes = lp.routes
    val vpnRoutes =
        routes.filter { route ->
            val iface = route.`interface` ?: return@filter false
            IfaceLists.isVpnIface(iface)
        }

    val dnsCount = lp.dnsServers.size
    val hasDefaultRoute = routes.any { route -> route.destination?.prefixLength == 0 }

    val passed =
        !isVpnIface &&
            vpnRoutes.isEmpty() &&
            lp.interfaceName != null &&
            dnsCount > 0 &&
            hasDefaultRoute

    val detail =
        buildString {
            append("ifname=$ifname")
            append(", routes=${routes.size} (VPN routes=${vpnRoutes.size})")
            append(", dnsCount=$dnsCount")
            append(", hasDefaultRoute=$hasDefaultRoute")
            if (!passed) {
                val issues = mutableListOf<String>()
                if (isVpnIface) issues.add("VPN interface detected")
                if (vpnRoutes.isNotEmpty()) issues.add("${vpnRoutes.size} VPN routes")
                if (lp.interfaceName == null) issues.add("missing interface name")
                if (dnsCount == 0) issues.add("missing DNS servers")
                if (!hasDefaultRoute) issues.add("missing default route")
                append(" (issues: ${issues.joinToString(", ")})")
            }
        }
    return CheckResult(name, passed, detail)
}

@Suppress("DEPRECATION") // allNetworks is required here to inspect every active network, not only the default.
private fun checkLinkPropertiesDns(
    cm: ConnectivityManager,
    name: String,
): CheckResult {
    val networks = cm.allNetworks
    if (networks.isEmpty()) return CheckResult(name, true, "no networks")

    val leaked = mutableListOf<String>()
    for (net in networks) {
        val lp = cm.getLinkProperties(net) ?: continue
        val ifname = lp.interfaceName
        val dns = lp.dnsServers.map { it.hostAddress ?: "?" }

        if (dns.isNotEmpty()) {
            if (ifname == null) {
                // Anonymous interface (nulled out name but leaking DNS)
                val netId = net.toString()
                leaked.add("anonymous (ID $netId): dns=[${dns.joinToString()}]")
            } else if (IfaceLists.isVpnIface(ifname)) {
                // VPN interface is fully visible
                leaked.add("$ifname: dns=[${dns.joinToString()}]")
            }
        }
    }

    val detail =
        if (leaked.isEmpty()) {
            "no DNS servers exposed via anonymous or VPN interfaces"
        } else {
            "leaked DNS detected:\n" + leaked.joinToString("\n") { "  $it" }
        }
    return CheckResult(name, leaked.isEmpty(), detail)
}

private fun checkProcNetRouteJava(name: String): CheckResult =
    try {
        val allLines = mutableListOf<String>()
        val vpnLines = mutableListOf<String>()
        BufferedReader(InputStreamReader(java.io.FileInputStream("/proc/net/route"))).use { br ->
            var line: String?
            while (br.readLine().also { line = it } != null) {
                allLines.add(line!!)
                // /proc/net/route is whitespace-separated; check
                // each token instead of just startsWith on the raw
                // line so we don't match e.g. an IP-as-hex by chance.
                if (line!!.split(Regex("\\s+")).any(IfaceLists::isVpnIface)) {
                    vpnLines.add(line!!.take(60))
                }
            }
        }
        val detail =
            if (vpnLines.isEmpty()) {
                "${allLines.size} lines, no VPN entries"
            } else {
                "${vpnLines.size} VPN lines:\n${vpnLines.joinToString("\n") { "  $it" }}"
            }
        CheckResult(name, vpnLines.isEmpty(), detail)
    } catch (e: Exception) {
        val msg = e.message ?: ""
        if (msg.contains("EACCES") || msg.contains("Permission denied")) {
            CheckResult(name, true, "access denied by SELinux")
        } else {
            CheckResult(name, false, "${e.message}")
        }
    }

private fun checkNetworkCallback(
    cm: ConnectivityManager,
    name: String,
): CheckResult {
    val latch = java.util.concurrent.CountDownLatch(1)
    var hasVpnTransport = false
    var hasVpnInterface = false
    var receivedCallback = false
    var ifname = "none"
    var netIdDiscrepancy = false
    var activeNetId = -1
    var callbackNetId = -1

    val callback =
        object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(
                network: android.net.Network,
                caps: NetworkCapabilities,
            ) {
                val activeNet = cm.activeNetwork
                if (activeNet != null) {
                    activeNetId = activeNet.hashCode()
                    callbackNetId = network.hashCode()
                    if (activeNet != network) {
                        netIdDiscrepancy = true
                    }
                }
                if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    hasVpnTransport = true
                }
            }

            override fun onLinkPropertiesChanged(
                network: android.net.Network,
                lp: android.net.LinkProperties,
            ) {
                val iface = lp.interfaceName
                if (iface != null) {
                    ifname = iface
                    if (IfaceLists.isVpnIface(iface)) {
                        hasVpnInterface = true
                    }
                }
                receivedCallback = true
                latch.countDown()
            }
        }

    try {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            cm.registerDefaultNetworkCallback(callback)
        } else {
            val request =
                android.net.NetworkRequest
                    .Builder()
                    .build()
            cm.registerNetworkCallback(request, callback)
        }
        latch.await(500, java.util.concurrent.TimeUnit.MILLISECONDS)
    } catch (e: Exception) {
        return CheckResult(name, false, "failed to register callback: ${e.message}")
    } finally {
        try {
            cm.unregisterNetworkCallback(callback)
        } catch (_: Exception) {
        }
    }

    if (!receivedCallback) {
        return CheckResult(name, true, "no callback received (timeout)")
    }

    val failed = hasVpnTransport || hasVpnInterface || netIdDiscrepancy
    val detail =
        buildString {
            append("hasTransport(VPN)=$hasVpnTransport")
            append(", ifname=$ifname")
            append(", discrepancy=$netIdDiscrepancy")
            if (netIdDiscrepancy) {
                append(" (leaked netId discrepancy: active=$activeNetId, callback=$callbackNetId)")
            } else if (failed) {
                append(" (VPN leaked via push callback!)")
            } else {
                append(" (clean)")
            }
        }

    return CheckResult(name, !failed, detail)
}

private fun checkVpnCallbackSuppression(
    cm: ConnectivityManager,
    name: String,
): CheckResult {
    val latch = java.util.concurrent.CountDownLatch(1)
    var callbackTriggered = false
    val callback =
        object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: android.net.Network) {
                callbackTriggered = true
                latch.countDown()
            }
        }
    try {
        val request =
            android.net.NetworkRequest
                .Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_VPN)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .build()
        cm.registerNetworkCallback(request, callback)
        // Wait 300ms to see if it triggers (our hook blocks it completely)
        latch.await(300, java.util.concurrent.TimeUnit.MILLISECONDS)
    } catch (e: Exception) {
        return CheckResult(name, false, "failed to register callback: ${e.message}")
    } finally {
        try {
            cm.unregisterNetworkCallback(callback)
        } catch (_: Exception) {
        }
    }
    val passed = !callbackTriggered
    val detail =
        if (passed) {
            "VPN network callback suppressed successfully"
        } else {
            "leak detected: VPN network callback triggered onAvailable!"
        }
    return CheckResult(name, passed, detail)
}

private fun checkGetNetworkForType(
    cm: ConnectivityManager,
    name: String,
): CheckResult {
    try {
        // ConnectivityManager.TYPE_VPN is 17
        val method =
            ConnectivityManager::class.java.getMethod(
                "getNetworkForType",
                java.lang.Integer.TYPE,
            )
        val net = method.invoke(cm, 17) as? android.net.Network

        val passed = net == null
        val detail =
            if (passed) {
                "getNetworkForType(TYPE_VPN) returned null"
            } else {
                "leaked Network via getNetworkForType(TYPE_VPN): $net"
            }
        return CheckResult(name, passed, detail)
    } catch (e: Exception) {
        return CheckResult(name, true, "not supported or error: ${e.message}")
    }
}

/**
 * Tests whether this process can have an IPsec NAT-T keepalive admitted for a
 * physical Wi-Fi network. A successful callback is a risk indicator, not
 * proof that a packet bypassed VPN lockdown: that requires an AP/router
 * capture. The probe is deliberately skipped for the local-only self-test
 * VPN, so an automatic diagnostics run never emits UDP/4500 traffic.
 */
private fun checkNattKeepaliveOffload(
    cm: ConnectivityManager,
    ipSec: IpSecManager?,
    name: String,
    allowProbe: Boolean,
): CheckResult {
    if (!allowProbe) {
        return CheckResult(name, null, "not assessed: local-only self-test VPN")
    }
    if (ipSec == null) return CheckResult(name, null, "not assessed: IpSecManager unavailable")

    val network = cm.activeNetwork ?: return CheckResult(name, null, "not assessed: no active network")
    val caps = cm.getNetworkCapabilities(network)
    if (caps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) != true) {
        return CheckResult(name, null, "not assessed: active network is not Wi-Fi")
    }
    val source =
        cm
            .getLinkProperties(network)
            ?.linkAddresses
            ?.map { it.address }
            ?.filterIsInstance<Inet4Address>()
            ?.firstOrNull { !it.isLoopbackAddress && !it.isLinkLocalAddress }
            ?: return CheckResult(name, null, "not assessed: Wi-Fi has no usable IPv4 address")

    val outcome = AtomicReference<String>()
    val callbackLatch = CountDownLatch(1)
    val callback =
        object : SocketKeepalive.Callback() {
            override fun onStarted() {
                outcome.compareAndSet(null, "started")
                callbackLatch.countDown()
            }

            override fun onError(error: Int) {
                outcome.compareAndSet(null, "error $error")
                callbackLatch.countDown()
            }
        }
    val directExecutor = Executor { command -> command.run() }
    var socket: IpSecManager.UdpEncapsulationSocket? = null
    var keepalive: SocketKeepalive? = null
    try {
        val nattSocket = ipSec.openUdpEncapsulationSocket()
        socket = nattSocket
        // TEST-NET-1 is non-routable. It avoids contacting an application
        // endpoint. This check stops after admission; it does not claim to
        // prove a physical packet escaped VPN lockdown.
        val destination = InetAddress.getByName("192.0.2.1")
        keepalive = cm.createSocketKeepalive(network, nattSocket, source, destination, directExecutor, callback)
        keepalive.start(20)
        callbackLatch.await(5, TimeUnit.SECONDS)
    } catch (e: Exception) {
        return CheckResult(name, null, "not assessed: ${e::class.java.simpleName}: ${e.message}")
    } finally {
        try {
            keepalive?.stop()
        } catch (_: Exception) {
        }
        try {
            socket?.close()
        } catch (_: Exception) {
        }
    }

    return when (val result = outcome.get()) {
        "started" ->
            CheckResult(
                name,
                false,
                "risk: NAT-T keepalive offload was admitted; verify physical UDP/4500 with AP/router capture",
            )
        null -> CheckResult(name, null, "not assessed: no keepalive callback within 5 seconds")
        else -> CheckResult(name, null, "not assessed: keepalive rejected ($result)")
    }
}

// ==========================================================================
//  Debug log export
// ==========================================================================

internal suspend fun exportDebugZip(
    cm: ConnectivityManager,
    context: android.content.Context,
    selfNeedsRestart: Boolean,
): File? =
    withContext(Dispatchers.IO) {
        // Force-enable debug logging across all four sinks (app, system_server,
        // kmod) while the capture runs so the dump contains VpnHide-
        // tagged lines + verbose dmesg even when the user's persistent toggle
        // is OFF (the default). We restore to whatever the SharedPreferences
        // say at the end — if the user happens to flip the UI toggle mid-
        // capture, we honor their final choice instead of blindly rolling
        // back. applyDebugLoggingRuntime drives all four sinks uniformly, so
        // there's no ad-hoc /proc/vpnhide_debug flip here anymore.
        val loggingWasForced = !VpnHideLog.enabled
        if (loggingWasForced) applyDebugLoggingRuntime(true)
        try {
            // 1. Clear dmesg so we only capture fresh output from the
            //    kmod hooks fired by runAllChecks below.
            suExec("dmesg -c > /dev/null 2>&1")

            // 2. Run all diagnostic checks (this triggers kmod hooks)
            val checkResults = runAllChecks(cm, context)

            // 3. Capture dmesg right after checks
            val (_, dmesg) = suExec("dmesg 2>/dev/null")

            // 4. Collect additional info
            val files = mutableMapOf<String, String>()

            // dmesg (vpnhide lines only + full for context)
            val vpnhideLines = dmesg.lines().filter { it.contains("vpnhide") }
            files["dmesg_vpnhide.txt"] = vpnhideLines.joinToString("\n")
            files["dmesg_full.txt"] = dmesg

            // Diagnostics results
            val diagText =
                buildString {
                    val scored = checkResults.all.filter { it.passed != null }
                    val passed = scored.count { it.passed == true }
                    appendLine("=== Diagnostics: $passed/${scored.size} passed ===")
                    appendLine()
                    appendLine("--- Native level ---")
                    for (c in checkResults.native) {
                        val badge =
                            when (c.passed) {
                                true -> "PASS"
                                false -> "FAIL"
                                null -> "INFO"
                            }
                        appendLine("[$badge] ${c.name}")
                        appendLine("  ${c.detail}")
                    }
                    appendLine()
                    appendLine("--- Java API level ---")
                    for (c in checkResults.java) {
                        val badge =
                            when (c.passed) {
                                true -> "PASS"
                                false -> "FAIL"
                                null -> "INFO"
                            }
                        appendLine("[$badge] ${c.name}")
                        appendLine("  ${c.detail}")
                    }
                }
            files["diagnostics.txt"] = diagText

            // Device info
            val (_, kernelVersion) = suExec("uname -r 2>/dev/null")
            val (_, procVersion) = suExec("cat /proc/version 2>/dev/null")
            val (_, selinuxMode) = suExec("getenforce 2>/dev/null")
            val deviceInfo =
                buildString {
                    appendLine("Device: ${Build.MANUFACTURER} ${Build.MODEL}")
                    appendLine("Android: ${Build.VERSION.RELEASE} (SDK ${Build.VERSION.SDK_INT})")
                    appendLine("Kernel: ${kernelVersion.trim()}")
                    appendLine("Kernel full: ${procVersion.trim()}")
                    appendLine("ABI: ${Build.SUPPORTED_ABIS.joinToString()}")
                    appendLine("SELinux: ${selinuxMode.trim()}")
                    appendLine("App package: ${context.packageName}")
                    try {
                        val pInfo = context.packageManager.getPackageInfo(context.packageName, 0)
                        appendLine("App version: ${pInfo.versionName}")
                    } catch (_: Exception) {
                    }
                    appendLine("selfNeedsRestart: $selfNeedsRestart")
                    appendLine()
                    appendLine("=== Root manager ===")
                    val (_, magiskVer) = suExec("magisk -V 2>/dev/null")
                    val (_, magiskVerName) = suExec("magisk -v 2>/dev/null")
                    if (magiskVer.isNotBlank()) {
                        appendLine("Magisk: ${magiskVerName.trim()} (${magiskVer.trim()})")
                    }
                    val (_, ksuVer) = suExec("cat /data/adb/ksu/version 2>/dev/null")
                    if (ksuVer.isNotBlank()) {
                        appendLine("KernelSU: ${ksuVer.trim()}")
                    }
                    val (exitKsuNext, ksuNextVer) = suExec("ksud --version 2>/dev/null")
                    if (exitKsuNext == 0 && ksuNextVer.isNotBlank()) {
                        appendLine("KernelSU-Next: ${ksuNextVer.trim()}")
                    }
                    if (magiskVer.isBlank() &&
                        ksuVer.isBlank() &&
                        (exitKsuNext != 0 || ksuNextVer.isBlank())
                    ) {
                        appendLine("(unknown root manager)")
                    }
                }
            files["device_info.txt"] = deviceInfo

            // Module info
            val moduleInfo =
                buildString {
                    appendLine("=== Kernel module (kmod) ===")
                    val (_, kmodProp) =
                        suExec("cat /data/adb/modules/vpnhide_kmod/module.prop 2>/dev/null")
                    appendLine(kmodProp.ifEmpty { "Not installed" })
                    appendLine()
                    appendLine("=== kmod load_status (boot-time diagnostics) ===")
                    val (_, loadStatus) = suExec("cat $KMOD_LOAD_STATUS_FILE 2>/dev/null")
                    appendLine(
                        loadStatus.ifEmpty {
                            "(not available — module never ran post-fs-data.sh this boot)"
                        },
                    )
                    appendLine()
                    appendLine("=== Current boot_id ===")
                    val (_, curBootId) = suExec("cat /proc/sys/kernel/random/boot_id 2>/dev/null")
                    appendLine(curBootId.trim().ifEmpty { "(not available)" })
                    appendLine()
                    appendLine("=== kmod load_dmesg ===")
                    val (_, loadDmesg) = suExec("cat $KMOD_LOAD_DMESG_FILE 2>/dev/null")
                    appendLine(loadDmesg.ifEmpty { "(not captured)" })
                    appendLine()
                    appendLine("=== Registered kretprobes ===")
                    val (_, kprobes) =
                        suExec("cat /sys/kernel/debug/kprobes/list 2>/dev/null | grep vpnhide")
                    appendLine(kprobes.ifEmpty { "(not available or no vpnhide probes)" })
                    appendLine()
                    appendLine("=== Kernel symbols (hooked functions) ===")
                    val symbols =
                        listOf(
                            "dev_ioctl",
                            "dev_ifconf",
                            "rtnl_fill_ifinfo",
                            "inet6_fill_ifaddr",
                            "inet_fill_ifaddr",
                            "fib_route_seq_show",
                        )
                    for (sym in symbols) {
                        val (_, line) =
                            suExec("cat /proc/kallsyms 2>/dev/null | grep -w $sym | head -3")
                        appendLine("$sym: ${line.trim().ifEmpty { "(not found)" }}")
                    }
                }
            files["modules.txt"] = moduleInfo

            // Declarative policy. The app-owned config is authoritative; the
            // backend only serializes its UID entries and list mode.
            val db = AppDatabase.getInstance(context)
            val protections = db.appDao().getAllAppProtectionSync()
            val globalConfig = db.globalConfigDao().getConfig()
            val policyFile = AppDatabase.policyConfigFile(context)
            val (_, policyPreview) =
                suExec(
                    "[ -x $kmodCtl ] && $kmodCtl preview '${policyFile.absolutePath.replace("'", "'\\''")}' " +
                        "2>&1 || true",
                )
            val kmodTargets = protections.filter { it.kmod }
            val lsposedEntries = protections.filter { it.lsposed }
            val lsposedShowList = globalConfig?.listMode == PolicyListMode.ALLOWLIST
            val targetsText =
                buildString {
                    appendLine("=== declarative policy ===")
                    appendLine("mode=${globalConfig?.listMode?.name ?: "BLACKLIST"}")
                    appendLine("lsposed_list_mode=${if (lsposedShowList) "SHOW" else "HIDE"}")
                    appendLine("config=${policyFile.absolutePath}")
                    appendLine()
                    appendLine("=== backend preview ===")
                    appendLine(policyPreview.ifBlank { "(unavailable)" }.trim())
                    appendLine()
                    appendLine("=== selected kmod entries ===")
                    if (kmodTargets.isEmpty()) {
                        appendLine("(empty)")
                    } else {
                        kmodTargets.forEach { app ->
                            val entry =
                                if (app.userId == 0) {
                                    app.packageName
                                } else {
                                    "${app.packageName}:${app.userId}"
                                }
                            appendLine("$entry (uid: ${app.uid})")
                        }
                    }
                    appendLine()
                    appendLine(
                        if (lsposedShowList) {
                            "=== LSPosed UIDs that may see VPN ==="
                        } else {
                            "=== LSPosed UIDs from which VPN is hidden ==="
                        },
                    )
                    if (lsposedEntries.isEmpty()) {
                        appendLine("(empty)")
                    } else {
                        lsposedEntries.forEach { app ->
                            val entry =
                                if (app.userId == 0) {
                                    app.packageName
                                } else {
                                    "${app.packageName}:${app.userId}"
                                }
                            appendLine("$entry (uid: ${app.uid})")
                        }
                    }
                }
            files["policy.txt"] = targetsText

            // Network interfaces (via su, unfiltered)
            val ifacesText =
                buildString {
                    appendLine("=== ip -d addr ===")
                    val (_, ipAddr) = suExec("ip -d addr 2>/dev/null")
                    appendLine(ipAddr.ifEmpty { "(not available)" })
                    appendLine()
                    appendLine("=== Interface operstate ===")
                    val (_, operstate) =
                        suExec(
                            "for iface in /sys/class/net/*; do " +
                                "echo \"\$(basename \$iface): \$(cat \$iface/operstate 2>/dev/null)\"; " +
                                "done",
                        )
                    appendLine(operstate.ifEmpty { "(not available)" })
                    appendLine()
                    appendLine("=== ip route show table all ===")
                    val (_, routes) = suExec("ip route show table all 2>/dev/null")
                    appendLine(routes.ifEmpty { "(not available)" })
                    appendLine()
                    appendLine("=== ip rule ===")
                    val (_, rules) = suExec("ip rule 2>/dev/null")
                    appendLine(rules.ifEmpty { "(not available)" })
                }
            files["interfaces.txt"] = ifacesText

            // /proc/net files
            val procFiles =
                listOf(
                    "route",
                    "ipv6_route",
                    "if_inet6",
                    "tcp",
                    "tcp6",
                    "udp",
                    "udp6",
                    "dev",
                )
            val procNet =
                buildString {
                    for (pf in procFiles) {
                        appendLine("=== /proc/net/$pf ===")
                        val (_, content) = suExec("cat /proc/net/$pf 2>/dev/null")
                        appendLine(content.ifEmpty { "(not available)" })
                        appendLine()
                    }
                }
            files["proc_net.txt"] = procNet

            // Logcat (app-level logs)
            // Read logcat directly (no su) — app can read its own logs
            val logcat =
                try {
                    val proc =
                        Runtime
                            .getRuntime()
                            .exec(
                                arrayOf(
                                    "logcat",
                                    "-d",
                                    "-s",
                                    "VPNHideTest:*",
                                    "VpnHide:*",
                                    "VpnHide-Dashboard:*",
                                ),
                            )
                    val output = proc.inputStream.bufferedReader().readText()
                    proc.waitFor()
                    proc.destroy()
                    output
                } catch (e: Exception) {
                    "(logcat failed: ${e.message})"
                }
            files["logcat.txt"] = logcat.ifEmpty { "(no logcat entries)" }

            // Create zip
            val timestamp = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
            val zipFile = File(context.cacheDir, "vpnhide_debug_$timestamp.zip")
            ZipOutputStream(zipFile.outputStream()).use { zos ->
                for ((name, content) in files) {
                    zos.putNextEntry(ZipEntry(name))
                    zos.write(content.toByteArray())
                    zos.closeEntry()
                }
            }
            zipFile
        } catch (e: Exception) {
            VpnHideLog.e(TAG, "Debug export failed", e)
            null
        } finally {
            if (loggingWasForced) {
                val target = isEnabledInPrefs(context)
                if (VpnHideLog.enabled != target) applyDebugLoggingRuntime(target)
            }
        }
    }
