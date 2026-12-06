## v3.1.1

### Fixed
- Fix network callback handling on devices whose ConnectivityService contains unavailable platform types.
- Prevent stale VPN path rules from accumulating in SUSFS LKM Guard and avoid starting duplicate VPNHide daemons.

## v3.1.0

### Added
- The eye logo opens during app startup on supported Android versions.

### Changed
- Improve ConnectivityService hook installation diagnostics in Xposed framework logs.
- Improved app rows in hook statistics and made full package names available when expanded.
- Improved the themed app icon so it follows supported Android system colors.
- Made hook settings easier to scan with enabled counts and expandable descriptions.
- Made port rules easier to read and added confirmation before deletion.
- Made protection status easier to read on the dashboard module cards.
- Show detailed observations and unavailable measurements across diagnostic checks.
- Simplified port rule editing: leave the end port blank for a single port.
- The app now follows Android system colors on supported devices while keeping the AMOLED dark background.

### Fixed
- Clarified selected hook counts and SUSFS behavior when NoMount is selected.
- Corrected the port editor warning about covered rules, which are kept rather than removed.
- Improve Android 14 ConnectivityService hook setup when updated system components reference unavailable platform classes.
- Prevent system_server crashes (soft reboot) on Android 17 QPR2 and later while an IKEv2 platform VPN such as Google VPN is active: default network requests rewritten for target apps no longer carry link bandwidth or signal strength.
- Prevented dependencies in public KPatch headers from changing kernel KMI CRCs.

## v3.0.1

### Fixed
- Prevent repeated SUSFS path registrations from exhausting the rule limit and slowing down the system after prolonged VPN use. By https://github.com/reF1nd

## v3.0.0

### Added
- Added extreme diagnostics for strict interface-index dumps, bridge, neighbour, statistics, and ethtool probes.
- Added extreme socket and netlink interface-index diagnostics.

### Changed
- kmod: add QEMU regression coverage for interface-index, ioctl, socket, routing, bridge and ethtool probes, with visible and missing interface controls and explicit skips for unsupported APIs. The eight Android GKI profiles from 5.10 through 6.18 completed the expanded suite without failures or kernel panics; module metadata is set to 3.0.0 (versionCode 30000).
- kpatch: run the shared interface-index regression suite in QEMU for both GKI and legacy kernels, with fwmark and IPv6 anycast fixtures, target/non-target controls and explicit unsupported-API skips. All eight GKI and four legacy profiles completed their supported checks without failures or kernel panics; the in-tree module metadata is set to 3.0.0 (versionCode 30000).
- kpatch: extend structural-injector tests for route, traffic-control, socket, statistics, netconf and strict-dump hooks, including repeated application and kernel-specific cleanup and locking paths. The QEMU runner can use cached Alpine packages to provide Python and networking tools without installing them over the guest network.

### Fixed
- Ignore receive MSS in the TCP_INFO VPN detection check.
- kmod: prevent point and strict-dump interface-index probes from exposing hidden devices through RTM_GETADDR, RTM_GETADDRLABEL, RTM_GETNEIGH, RTM_GETMDB, bridge FDB lookups and traffic-control qdisc, class and filter queries. Filter ethtool generic-netlink device dumps and preserve the visible-interface and missing-index controls.
- kmod: hide VPN interfaces from RTM_GETSTATS and IPv4/IPv6 RTM_GETNETCONF, including dumps, point queries and requests with an empty statistics mask. Filter IPv6 multicast and anycast address dumps as well, and return the kernel-version-appropriate error for a hidden interface.
- kmod: normalize ioctl interface aliases such as tun0:0, including address-query errors. Hide Android fwmark rules associated with a VPN interface and make IPv4 route responses consistent for a zero mark, duplicate destination attributes and multiple requests in one netlink datagram; point route lookups also check hidden input and output indices.
- kmod: reject selection of hidden interfaces through IPv4/IPv6 multicast and unicast socket options and native IPv6 2292PKTOPTIONS/PKTINFO. Check IPv6 multicast bind scope before changing socket state, and cover older GKI kernels whose UDP IPv6 option handler bypasses the common entry point.
- kpatch: bring built-in GKI 2.0 interface hiding in line with kmod for statistics, IPv4/IPv6 netconf, address and multicast/anycast dumps, strict index-filtered dumps, and point queries for address labels, neighbours, bridge MDB/FDB and traffic-control objects. Filter ethtool generic-netlink dumps at the device iteration point.
- kpatch: check IPv4/IPv6 multicast and unicast interface selectors and IPv6 PKTOPTIONS after the kernel has copied their arguments, before socket state changes. Align ioctl aliases, IPv6 bind scope, Android fwmark rules and point route lookups with kmod; handle zero-mark, duplicate-destination and batched IPv4 route requests consistently.
- kpatch: extend the same interface-hiding paths to legacy Linux 4.9, 4.14, 4.19 and Android 5.4 profiles where the underlying APIs exist. Adapt the structural injector to older function signatures, address-dump cleanup paths and socket locking; on kernels that accept nonexistent SO_BINDTOIFINDEX values, reject unknown and hidden indices consistently for targeted apps.

### Removed
- Remove the UDP_SEGMENT probe from diagnostics

## v2.5.9

### Added
- Add support for SukiSU KSUD SUSFS

### Fixed
- Fix the kernel module lifecycle
