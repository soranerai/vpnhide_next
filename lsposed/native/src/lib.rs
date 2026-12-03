mod generated;

use std::ffi::CStr;
use std::io::ErrorKind;

use crate::generated::iface_lists::matches_vpn;

uniffi::setup_scaffolding!();

// ── Polymorphic XOR string encryption using compilation-time calculations ──
//
// Each call to xor_str!("...") generates a unique pseudo-random key based on
// compile-time string hashing. Strings are XOR-encrypted in const context,
// decrypted on-stack at runtime. No plaintext strings in .rodata.
macro_rules! xor_str {
    ($s:expr) => {{
        const STR: &str = $s;
        const BYTES: &[u8] = STR.as_bytes();
        const LEN: usize = BYTES.len();

        // Compile-time hash generator to get a unique key per string invocation
        const KEY: u8 = {
            let mut hash = 0xAAu32;
            let mut i = 0;
            while i < LEN {
                hash = hash.wrapping_mul(33).wrapping_add(BYTES[i] as u32);
                i += 1;
            }
            (hash & 0xFF) as u8
        };

        // XOR-encrypt the byte array at compile time
        const CRYPTED: [u8; LEN] = {
            let mut arr = [0u8; LEN];
            let mut i = 0;
            while i < LEN {
                arr[i] = BYTES[i] ^ KEY;
                i += 1;
            }
            arr
        };

        // Decrypt to String on-stack at runtime
        let mut s = String::with_capacity(LEN);
        for &b in &CRYPTED {
            s.push((b ^ KEY) as char);
        }
        s
    }};
}

// ── Bytecode VM for file/path oracle virtualization ──────────────────────────
//
// Compiles path-existence checks into bytecode programs, executed by a simple
// stack-less VM. Obfuscates the sequence and parameters of filesystem probes.

#[allow(dead_code)]
#[derive(Clone, Copy)]
enum Opcode {
    CheckOracle = 1,  // check_path_via_oracle(dir, file) || path_exists_oracle(full_path)
    CheckPath = 2,    // split path on /, check_path_via_oracle || path_exists_oracle
    ReadDir = 3,      // read_dir(dir) and filter by single query string
    ReadDirMulti = 4, // read_dir(dir) and filter by two query strings (OR)
}

#[allow(dead_code)]
struct Instruction {
    op: Opcode,
    arg1: usize, // index into VM.strings
    arg2: usize, // index into VM.strings
    arg3: usize, // index into VM.strings
}

#[allow(dead_code)]
struct VM {
    strings: Vec<String>,
    bytecode: Vec<Instruction>,
    detected: bool,
    details: Vec<String>,
}

// Direct ARM64 syscall for faccessat(AT_FDCWD, path, F_OK, 0) to bypass Frida hooking
#[inline(always)]
unsafe fn sys_faccessat(path: *const libc::c_char) -> libc::c_int {
    #[cfg(target_arch = "aarch64")]
    {
        let sys_num: u64 = 48; // __NR_faccessat
        let dfd: i64 = -100; // AT_FDCWD
        let mode: u64 = 0; // F_OK
        let flags: u64 = 0;
        let mut ret: i64;
        unsafe {
            std::arch::asm!(
                "svc #0",
                in("x8") sys_num,
                in("x0") dfd,
                in("x1") path,
                in("x2") mode,
                in("x3") flags,
                lateout("x0") ret,
                options(nostack, preserves_flags)
            );
        }
        ret as libc::c_int
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        // Fallback for non-aarch64 (e.g., `cargo test` on host)
        let ret = unsafe { libc::faccessat(-100, path, 0, 0) };
        if ret < 0 {
            -std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        } else {
            0
        }
    }
}

fn path_exists_oracle(path: &str) -> bool {
    unsafe {
        let c_path = match std::ffi::CString::new(path) {
            Ok(s) => s,
            Err(_) => return false,
        };
        let ret = sys_faccessat(c_path.as_ptr());
        if ret == 0 { true } else { ret != -libc::ENOENT }
    }
}

fn check_path_via_oracle(base_dir: &str, iface: &str) -> Option<bool> {
    let nonexistent_path = format!("{base_dir}/nonexistent_iface_probe_123");
    if path_exists_oracle(&nonexistent_path) {
        None
    } else {
        let actual_path = format!("{base_dir}/{iface}");
        Some(path_exists_oracle(&actual_path))
    }
}

// ── Anti-debug / Anti-Frida detection ────────────────────────────────────────
//
// Detects if the process is being debugged or instrumented by dynamic analysis
// tools like Frida. Returns `true` if analysis is detected, `false` otherwise.
// Strings are encrypted via xor_str! to avoid IOC scanning.
fn check_anti_debug() -> bool {
    // Check if this process is being traced by a debugger
    if let Ok(content) = std::fs::read_to_string(xor_str!("/proc/self/status")) {
        let tracer_str = xor_str!("TracerPid:");
        for line in content.lines() {
            if line.starts_with(&tracer_str) {
                if let Some(pid_str) = line.split_whitespace().nth(1) {
                    if let Ok(pid) = pid_str.parse::<i32>() {
                        if pid != 0 {
                            return true; // Under debugger
                        }
                    }
                }
            }
        }
    }

    // Check if Frida or similar instrumentation is loaded in memory
    if let Ok(content) = std::fs::read_to_string(xor_str!("/proc/self/maps")) {
        let content_lower = content.to_lowercase();
        let frida_str = xor_str!("frida");
        let re_frida_str = xor_str!("re.frida");
        if content_lower.contains(&frida_str) || content_lower.contains(&re_frida_str) {
            return true; // Frida detected
        }
    }

    false
}

#[allow(dead_code)]
impl VM {
    fn new() -> Self {
        Self {
            strings: Vec::new(),
            bytecode: Vec::new(),
            detected: false,
            details: Vec::new(),
        }
    }

    fn add_string(&mut self, s: String) -> usize {
        self.strings.push(s);
        self.strings.len() - 1
    }

    fn run(&mut self) {
        for inst in &self.bytecode {
            match inst.op {
                Opcode::CheckOracle => {
                    let dir = &self.strings[inst.arg1];
                    let file = &self.strings[inst.arg2];
                    let full_path = &self.strings[inst.arg3];
                    let exists = check_path_via_oracle(dir, file) == Some(true)
                        || path_exists_oracle(full_path);
                    if exists {
                        self.detected = true;
                        self.details.push(full_path.clone());
                    }
                }
                Opcode::CheckPath => {
                    let path = &self.strings[inst.arg1];
                    if let Some((dir, file)) = path.rsplit_once('/') {
                        let exists = check_path_via_oracle(dir, file) == Some(true)
                            || path_exists_oracle(path);
                        if exists {
                            self.detected = true;
                            self.details.push(path.clone());
                        }
                    }
                }
                Opcode::ReadDir => {
                    let dir = &self.strings[inst.arg1];
                    let query = &self.strings[inst.arg2];
                    if let Ok(entries) = std::fs::read_dir(dir) {
                        for entry in entries.flatten() {
                            if let Some(name) = entry.file_name().to_str() {
                                if name.contains(query) {
                                    let path = format!("{}/{}", dir, name);
                                    if !self.details.contains(&path) {
                                        self.detected = true;
                                        self.details.push(path);
                                    }
                                }
                            }
                        }
                    }
                }
                Opcode::ReadDirMulti => {
                    let dir = &self.strings[inst.arg1];
                    let q1 = &self.strings[inst.arg2];
                    let q2 = &self.strings[inst.arg3];
                    if let Ok(entries) = std::fs::read_dir(dir) {
                        for entry in entries.flatten() {
                            if let Some(name) = entry.file_name().to_str() {
                                if name.contains(q1) || name.contains(q2) {
                                    let path = format!("{}/{}", dir, name);
                                    if !self.details.contains(&path) {
                                        self.detected = true;
                                        self.details.push(path);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ── Probe outcome types — crossing the FFI ───────────────────────────

#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    /// Probe ran and saw nothing VPN-shaped, or was legitimately blocked
    /// (SELinux denial, ENODEV, etc.) — both outcomes confirm the VPN is
    /// hidden from this surface.
    Pass,
    /// Probe surfaced VPN-shaped data the kmod / lsposed should have hidden.
    Fail,
    /// App has no network permission, so the probe couldn't run at all.
    /// Reported separately from Pass/Fail so the UI can tell the user to
    /// enable network access before trusting the results.
    NetworkBlocked,
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct CheckOutput {
    pub status: CheckStatus,
    pub detail: String,
}

impl CheckOutput {
    fn pass(detail: impl Into<String>) -> Self {
        let detail = detail.into();
        // Older probes used the same opaque success text everywhere. Keep the
        // API stable while ensuring every native result tells the user what a
        // PASS actually means, even for probes that cannot report a count.
        let detail = if detail == "not detected" {
            "probe completed; no VPN indicator was exposed".to_string()
        } else {
            detail
        };
        Self {
            status: CheckStatus::Pass,
            detail,
        }
    }

    fn fail(detail: impl Into<String>) -> Self {
        Self {
            status: CheckStatus::Fail,
            detail: detail.into(),
        }
    }

    fn network_blocked(detail: impl Into<String>) -> Self {
        Self {
            status: CheckStatus::NetworkBlocked,
            detail: detail.into(),
        }
    }
}

fn is_vpn_iface(name: &str) -> bool {
    matches_vpn(name.as_bytes())
}

fn is_physical_non_vpn(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("ccmni")
        || name.starts_with("rmnet")
        || name.starts_with("ipa")
        || name.starts_with("epdg")
        || name.starts_with("seth")
        || name.starts_with("dummy")
        || name.starts_with("wlan")
        || name.starts_with("p2p")
}

fn clean_iface_name(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .to_string()
}

fn is_interface_up_with_fd(fd: libc::c_int, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    unsafe {
        let mut ifr: libc::ifreq = std::mem::zeroed();
        let name_bytes = name.as_bytes();
        let optlen = std::cmp::min(name_bytes.len(), ifr.ifr_name.len() - 1);
        std::ptr::copy_nonoverlapping(
            name_bytes.as_ptr(),
            ifr.ifr_name.as_mut_ptr().cast(),
            optlen,
        );
        if libc::ioctl(fd, libc::SIOCGIFFLAGS as _, &ifr) < 0 {
            let err = last_os_errno();
            err == libc::ENODEV || err == libc::ENXIO
        } else {
            let flags = ifr.ifr_ifru.ifru_flags as u32;
            (flags & libc::IFF_UP as u32) != 0
        }
    }
}

fn is_interface_up(name: &str) -> bool {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return false;
        }
        let up = is_interface_up_with_fd(fd, name);
        libc::close(fd);
        up
    }
}

fn is_selinux_denial(e: &std::io::Error) -> bool {
    e.kind() == ErrorKind::PermissionDenied
}

// ── helpers ──────────────────────────────────────────────────────────

fn cstr_to_str(ptr: *const libc::c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn last_os_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn format_iface_result(surface: &str, inspected: usize, vpn: &[String]) -> CheckOutput {
    if vpn.is_empty() {
        CheckOutput::pass(format!(
            "{surface}: inspected {inspected} interface record(s); no active VPN interface was visible"
        ))
    } else {
        CheckOutput::fail(format!(
            "{surface}: exposed active VPN interface(s): {}",
            vpn.join(", ")
        ))
    }
}

// ── structs missing from libc crate on Android ───────────────────────

#[repr(C)]
struct Ifinfomsg {
    ifi_family: u8,
    _pad: u8,
    ifi_type: u16,
    ifi_index: i32,
    ifi_flags: u32,
    ifi_change: u32,
}

#[repr(C)]
struct Rtmsg {
    rtm_family: u8,
    rtm_dst_len: u8,
    rtm_src_len: u8,
    rtm_tos: u8,
    rtm_table: u8,
    rtm_protocol: u8,
    rtm_scope: u8,
    rtm_type: u8,
    rtm_flags: u32,
}

#[repr(C)]
struct Rtattr {
    rta_len: u16,
    rta_type: u16,
}

#[repr(C)]
struct FibRuleHdr {
    family: u8,
    dst_len: u8,
    src_len: u8,
    tos: u8,
    table: u8,
    res1: u8,
    res2: u8,
    action: u8,
    flags: u32,
}

#[repr(C)]
struct Ndmsg {
    ndm_family: u8,
    ndm_pad1: u8,
    ndm_pad2: u16,
    ndm_ifindex: i32,
    ndm_state: u16,
    ndm_flags: u8,
    ndm_type: u8,
}

const IFLA_IFNAME: u16 = 3;
const RTA_OIF: u16 = 4;

// Traffic control (qdisc) constants — not in libc for Android
const RTM_NEWQDISC: u16 = 36;
const RTM_GETQDISC: u16 = 38;

#[repr(C)]
struct Tcmsg {
    tcm_family: u8,
    _pad1: u8,
    _pad2: u16,
    tcm_ifindex: i32,
    tcm_handle: u32,
    tcm_parent: u32,
    tcm_info: u32,
}

// TCP_INFO partial layout — bytes 0-23 cover the MSS fields we need.
// Stable across all GKI versions: 8 flag bytes + rto + ato + snd_mss + rcv_mss.
const TCP_INFO: libc::c_int = 11;

#[repr(C)]
struct TcpInfoMss {
    _pre: [u8; 8], // state, ca_state, retransmits, probes, backoff, options, wscale, delivery_rate
    _rto: u32,     // tcpi_rto
    _ato: u32,     // tcpi_ato
    tcpi_snd_mss: u32,
    tcpi_rcv_mss: u32,
}

// SO_TIMESTAMPING constants
const SO_TIMESTAMPING: libc::c_int = 37;
const SOF_TIMESTAMPING_TX_HARDWARE: u32 = 1 << 0;
const SOF_TIMESTAMPING_TX_SOFTWARE: u32 = 1 << 1;
const SOF_TIMESTAMPING_RAW_HARDWARE: u32 = 1 << 6;
const SOF_TIMESTAMPING_OPT_TSONLY: u32 = 1 << 11;
const SCM_TIMESTAMPING: libc::c_int = 37;

// scm_timestamping: 3 x timespec64 (sec: i64, nsec: i64)
// ts[0]=SW ts, ts[1]=legacy HW ts, ts[2]=RAW HW ts
#[repr(C)]
struct ScmTimestamping {
    ts: [[i64; 2]; 3],
}

// ── check implementations ────────────────────────────────────────────

/// Open an IPv4 datagram socket and pass it to `f`, then close it.
/// Returns `CheckOutput::network_blocked(...)` if `socket()` returns
/// ECONNREFUSED (no NETWORK permission), `CheckOutput::fail(...)` for
/// any other socket() failure, otherwise the result of `f(fd)`.
unsafe fn with_inet_dgram_socket(f: impl FnOnce(libc::c_int) -> CheckOutput) -> CheckOutput {
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
    if fd < 0 {
        let err = last_os_errno();
        if err == libc::ECONNREFUSED {
            return CheckOutput::network_blocked("no network access");
        }
        return CheckOutput::fail(format!("IPv4 datagram socket creation failed: errno {err}"));
    }
    let out = f(fd);
    unsafe { libc::close(fd) };
    out
}

#[uniffi::export]
fn check_ioctl_siocgifflags() -> CheckOutput {
    unsafe {
        with_inet_dgram_socket(|fd| {
            let mut ifr: libc::ifreq = std::mem::zeroed();
            let name = b"tun0\0";
            ifr.ifr_name[..name.len()].copy_from_slice(&name.map(|b| b as libc::c_char));

            let ret = libc::ioctl(fd, libc::SIOCGIFFLAGS as _, &ifr);
            let err = last_os_errno();

            if ret < 0 {
                if err == libc::ENODEV || err == libc::ENXIO {
                    CheckOutput::pass(format!(
                        "SIOCGIFFLAGS(tun0): interface is absent (errno {err})"
                    ))
                } else {
                    CheckOutput::fail(format!("SIOCGIFFLAGS(tun0) failed: errno {err}"))
                }
            } else {
                let flags = ifr.ifr_ifru.ifru_flags as u32;
                if flags & libc::IFF_UP as u32 == 0 {
                    CheckOutput::pass(format!(
                        "SIOCGIFFLAGS(tun0): interface is not UP (flags 0x{flags:x})"
                    ))
                } else {
                    CheckOutput::fail(format!("SIOCGIFFLAGS(tun0) returned UP; flags=0x{flags:x}"))
                }
            }
        })
    }
}

#[uniffi::export]
fn check_ioctl_siocgifmtu() -> CheckOutput {
    unsafe {
        with_inet_dgram_socket(|fd| {
            let mut ifr: libc::ifreq = std::mem::zeroed();
            let name = b"tun0\0";
            ifr.ifr_name[..name.len()].copy_from_slice(&name.map(|b| b as libc::c_char));

            let ret = libc::ioctl(fd, libc::SIOCGIFMTU as _, &ifr);
            let err = last_os_errno();

            if ret < 0 {
                if err == libc::ENODEV || err == libc::ENXIO {
                    CheckOutput::pass(format!(
                        "SIOCGIFMTU(tun0): interface is absent (errno {err})"
                    ))
                } else {
                    CheckOutput::fail(format!("SIOCGIFMTU(tun0) failed: errno {err}"))
                }
            } else {
                // Check if UP using SIOCGIFFLAGS
                let mut flags_ifr: libc::ifreq = std::mem::zeroed();
                flags_ifr.ifr_name[..name.len()].copy_from_slice(&name.map(|b| b as libc::c_char));
                if libc::ioctl(fd, libc::SIOCGIFFLAGS as _, &mut flags_ifr) == 0 {
                    let flags = flags_ifr.ifr_ifru.ifru_flags as u32;
                    if flags & libc::IFF_UP as u32 == 0 {
                        return CheckOutput::pass(format!(
                            "SIOCGIFMTU(tun0): interface is not UP (flags 0x{flags:x})"
                        ));
                    }
                }
                CheckOutput::fail("SIOCGIFMTU(tun0): tun0 was visible and not confirmed down")
            }
        })
    }
}

#[uniffi::export]
fn check_ioctl_siocgifconf() -> CheckOutput {
    unsafe {
        with_inet_dgram_socket(|fd| {
            let mut buf = [0u8; 4096];
            let mut ifc: libc::ifconf = std::mem::zeroed();
            ifc.ifc_len = buf.len() as libc::c_int;
            ifc.ifc_ifcu.ifcu_buf = buf.as_mut_ptr().cast();

            if libc::ioctl(fd, libc::SIOCGIFCONF as _, &mut ifc) < 0 {
                return CheckOutput::fail(format!("SIOCGIFCONF failed: errno {}", last_os_errno()));
            }

            let count = ifc.ifc_len as usize / std::mem::size_of::<libc::ifreq>();
            let reqs = std::slice::from_raw_parts(buf.as_ptr() as *const libc::ifreq, count);

            let mut vpn = Vec::new();
            for req in reqs {
                let name = cstr_to_str(req.ifr_name.as_ptr());
                if is_vpn_iface(&name) && is_interface_up_with_fd(fd, &name) {
                    vpn.push(name);
                }
            }

            format_iface_result("SIOCGIFCONF", count, &vpn)
        })
    }
}

#[uniffi::export]
fn check_getifaddrs() -> CheckOutput {
    unsafe {
        let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut addrs) != 0 {
            return CheckOutput::fail(format!("getifaddrs failed: errno {}", last_os_errno()));
        }

        let mut vpn: Vec<String> = Vec::new();
        let mut inspected = 0;
        let mut ifa = addrs;
        while !ifa.is_null() {
            let entry = &*ifa;
            inspected += 1;
            if !entry.ifa_name.is_null() {
                let name = cstr_to_str(entry.ifa_name);
                if is_vpn_iface(&name) && !vpn.contains(&name) {
                    let is_up = (entry.ifa_flags as u32 & libc::IFF_UP as u32) != 0;
                    if is_up {
                        vpn.push(name);
                    }
                }
            }
            ifa = entry.ifa_next;
        }
        libc::freeifaddrs(addrs);

        format_iface_result("getifaddrs", inspected, &vpn)
    }
}

fn check_proc_file(path: &str) -> CheckOutput {
    match std::fs::read_to_string(path) {
        Err(e) => {
            if is_selinux_denial(&e) {
                return CheckOutput::pass(format!(
                    "{path}: access denied by SELinux; the surface is hidden from this app"
                ));
            }
            CheckOutput::fail(format!("{path}: read failed: {e}"))
        }
        Ok(content) => {
            let matches: Vec<String> = content
                .lines()
                .enumerate()
                .filter_map(|(index, line)| {
                    let names: Vec<String> = line
                        .split_ascii_whitespace()
                        .map(clean_iface_name)
                        .filter(|name| is_vpn_iface(name) && is_interface_up(name))
                        .collect();
                    if names.is_empty() {
                        None
                    } else {
                        Some(format!("line {}: {}", index + 1, names.join(", ")))
                    }
                })
                .take(20)
                .collect();
            if !matches.is_empty() {
                CheckOutput::fail(format!(
                    "{path}: active VPN interface references: {}",
                    matches.join("; ")
                ))
            } else {
                CheckOutput::pass(format!(
                    "{path}: inspected {} line(s); no active VPN interface reference was visible",
                    content.lines().count()
                ))
            }
        }
    }
}

/// Upper bound on recvmsg iterations for a single netlink dump. A real
/// RTM_GETLINK / RTM_GETROUTE dump completes in a few 32 KiB reads; a stream
/// that exceeds this is looping (a kernel iface filter re-sending without
/// NLMSG_DONE — issue #61), so we stop instead of growing the result `Vec`
/// without bound until Scudo aborts the process with an OOM map failure.
const MAX_NETLINK_RECV_ITERS: usize = 256;

/// Wrapper around recvmsg for netlink sockets. Uses recvmsg (not recv/recvfrom)
/// so that the recvmsg hook can filter the response.
unsafe fn netlink_recv(fd: i32, buf: &mut [u8]) -> isize {
    unsafe {
        let mut iov = libc::iovec {
            iov_base: buf.as_mut_ptr().cast(),
            iov_len: buf.len(),
        };
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        libc::recvmsg(fd, &mut msg, 0)
    }
}

/// Open a bound NETLINK_ROUTE socket.
///
/// `Err` is short-circuit control flow: callers `return` it as the probe
/// outcome verbatim. The wrapped `CheckOutput` may carry any status —
/// SELinux denials map to `Pass` (the kernel hid the interface, exactly
/// what we want), real failures map to `Fail`.
fn open_netlink() -> Result<i32, CheckOutput> {
    unsafe {
        let fd = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        );
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            return Err(if is_selinux_denial(&e) {
                CheckOutput::pass("netlink socket: access denied by SELinux; no data exposed")
            } else {
                CheckOutput::fail(format!("NETLINK_ROUTE socket creation failed: {e}"))
            });
        }

        // Receive timeout: a kernel-side interface filter can, on some kernels,
        // re-send a dump without ever emitting NLMSG_DONE (issue #61, observed
        // on android14-6.1). Without a timeout the next blocking recvmsg hangs
        // the diagnostics thread forever; with it the read returns EAGAIN and
        // the loop exits. Best-effort — the per-call iteration cap is the hard
        // backstop, so a setsockopt failure is non-fatal.
        let tv = libc::timeval {
            tv_sec: 2,
            tv_usec: 0,
        };
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            std::ptr::from_ref(&tv).cast(),
            std::mem::size_of::<libc::timeval>() as libc::socklen_t,
        );

        Ok(fd)
    }
}

/// Parse netlink messages from a buffer, calling `on_msg` for each message.
/// Returns false if NLMSG_DONE or NLMSG_ERROR was seen.
///
/// # Safety
/// `buf` must contain valid netlink messages up to `len` bytes.
unsafe fn parse_netlink_msgs(
    buf: &[u8],
    len: usize,
    msg_type: u16,
    mut on_msg: impl FnMut(&[u8], usize, usize),
) -> bool {
    let mut offset = 0usize;
    let hdr_size = std::mem::size_of::<libc::nlmsghdr>();
    while offset + hdr_size <= len {
        let nh = unsafe { &*(buf.as_ptr().add(offset) as *const libc::nlmsghdr) };
        let msg_len = nh.nlmsg_len as usize;
        if msg_len < hdr_size || msg_len > len - offset {
            break;
        }
        if nh.nlmsg_type == libc::NLMSG_DONE as u16 || nh.nlmsg_type == libc::NLMSG_ERROR as u16 {
            return false;
        }
        if nh.nlmsg_type == msg_type {
            on_msg(buf, offset, msg_len);
        }
        offset += (msg_len + 3) & !3;
    }
    true // continue receiving
}

/// Iterate rtattr entries within a netlink message payload.
///
/// # Safety
/// `buf[start..end]` must contain valid rtattr entries.
unsafe fn for_each_rtattr(
    buf: &[u8],
    start: usize,
    end: usize,
    mut on_attr: impl FnMut(&Rtattr, &[u8]),
) {
    // Walk rtattrs in `buf[start..end]`. For each, hand the callback
    // the header AND a slice covering its payload — already bounds-
    // checked against `end`, so callbacks can never read past the
    // message. A truncated tail (rta_len < 4, or rta_len reaching
    // past `end`) ends the walk; netlink dumps end on padding, so
    // this is the normal exit too.
    let mut off = start;
    while off + 4 <= end {
        let rta = unsafe { &*(buf.as_ptr().add(off) as *const Rtattr) };
        let rta_len = rta.rta_len as usize;
        if rta_len < 4 || off + rta_len > end {
            break;
        }
        on_attr(rta, &buf[off + 4..off + rta_len]);
        off += (rta_len + 3) & !3;
    }
}

#[uniffi::export]
pub fn check_netlink_getlink() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    let fd = match open_netlink() {
        Ok(fd) => fd,
        Err(out) => return out,
    };

    unsafe {
        #[repr(C)]
        struct Req {
            nlh: libc::nlmsghdr,
            ifm: Ifinfomsg,
        }
        let mut req: Req = std::mem::zeroed();
        req.nlh.nlmsg_len = std::mem::size_of::<Req>() as u32;
        req.nlh.nlmsg_type = libc::RTM_GETLINK;
        req.nlh.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        req.nlh.nlmsg_seq = 1;

        let mut dest_addr: libc::sockaddr_nl = std::mem::zeroed();
        dest_addr.nl_family = libc::AF_NETLINK as u16;
        if libc::sendto(
            fd,
            std::ptr::from_ref(&req).cast(),
            req.nlh.nlmsg_len as usize,
            0,
            std::ptr::from_ref(&dest_addr).cast(),
            std::mem::size_of_val(&dest_addr) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return if is_selinux_denial(&e) {
                CheckOutput::pass(
                    "RTM_GETLINK: request denied by SELinux; no interface data exposed",
                )
            } else {
                CheckOutput::fail(format!("RTM_GETLINK request failed: {e}"))
            };
        }

        let mut buf = [0u8; 32768];
        let mut vpn = Vec::new();
        let mut inspected = 0;
        let hdr_plus_ifinfo =
            std::mem::size_of::<libc::nlmsghdr>() + std::mem::size_of::<Ifinfomsg>();

        for _ in 0..MAX_NETLINK_RECV_ITERS {
            let len = netlink_recv(fd, &mut buf);
            if len <= 0 {
                break;
            }
            let cont = parse_netlink_msgs(
                &buf,
                len as usize,
                libc::RTM_NEWLINK,
                |b, offset, msg_len| {
                    inspected += 1;
                    let data_start = offset + hdr_plus_ifinfo;
                    let msg_end = offset + msg_len;
                    let ifi_ptr = b
                        .as_ptr()
                        .add(offset + std::mem::size_of::<libc::nlmsghdr>())
                        as *const Ifinfomsg;
                    let ifi = &*ifi_ptr;
                    let is_up = (ifi.ifi_flags & libc::IFF_UP as u32) != 0;

                    for_each_rtattr(b, data_start, msg_end, |rta, payload| {
                        if rta.rta_type == IFLA_IFNAME && !payload.is_empty() {
                            // IFLA_IFNAME is a NUL-terminated string;
                            // payload was bounds-checked by for_each_rtattr.
                            let name = cstr_to_str(payload.as_ptr() as *const libc::c_char);
                            if is_vpn_iface(&name) && is_up {
                                vpn.push(name);
                            }
                        }
                    });
                },
            );
            if !cont {
                break;
            }
        }
        libc::close(fd);

        format_iface_result("RTM_GETLINK", inspected, &vpn)
    }
}

#[uniffi::export]
fn check_netlink_getroute() -> CheckOutput {
    let fd = match open_netlink() {
        Ok(fd) => fd,
        Err(out) => return out,
    };

    unsafe {
        #[repr(C)]
        struct Req {
            nlh: libc::nlmsghdr,
            rtm: Rtmsg,
        }
        let mut req: Req = std::mem::zeroed();
        req.nlh.nlmsg_len = std::mem::size_of::<Req>() as u32;
        req.nlh.nlmsg_type = libc::RTM_GETROUTE;
        req.nlh.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        req.nlh.nlmsg_seq = 1;

        let mut dest_addr: libc::sockaddr_nl = std::mem::zeroed();
        dest_addr.nl_family = libc::AF_NETLINK as u16;
        if libc::sendto(
            fd,
            std::ptr::from_ref(&req).cast(),
            req.nlh.nlmsg_len as usize,
            0,
            std::ptr::from_ref(&dest_addr).cast(),
            std::mem::size_of_val(&dest_addr) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return if is_selinux_denial(&e) {
                CheckOutput::pass("RTM_GETROUTE request was denied; no route data was read")
            } else {
                CheckOutput::fail(format!("RTM_GETROUTE request failed: {e}"))
            };
        }

        let mut buf = [0u8; 32768];
        let mut vpn = Vec::new();
        let hdr_plus_rtmsg = std::mem::size_of::<libc::nlmsghdr>() + std::mem::size_of::<Rtmsg>();

        for _ in 0..MAX_NETLINK_RECV_ITERS {
            let len = netlink_recv(fd, &mut buf);
            if len <= 0 {
                break;
            }
            let cont = parse_netlink_msgs(
                &buf,
                len as usize,
                libc::RTM_NEWROUTE,
                |b, offset, msg_len| {
                    let data_start = offset + hdr_plus_rtmsg;
                    let msg_end = offset + msg_len;
                    for_each_rtattr(b, data_start, msg_end, |rta, payload| {
                        if rta.rta_type == RTA_OIF && payload.len() >= 4 {
                            let ifindex = i32::from_ne_bytes(payload[..4].try_into().unwrap());
                            let mut ifname_buf = [0u8; libc::IF_NAMESIZE];
                            let ptr = libc::if_indextoname(
                                ifindex as u32,
                                ifname_buf.as_mut_ptr().cast(),
                            );
                            if !ptr.is_null() {
                                let name = cstr_to_str(ptr);
                                if is_vpn_iface(&name) && is_interface_up(&name) {
                                    vpn.push(name);
                                }
                            }
                        }
                    });
                },
            );
            if !cont {
                break;
            }
        }
        libc::close(fd);

        if vpn.is_empty() {
            CheckOutput::pass(
                "RTM_GETROUTE: no active VPN interface name was found in the route replies received",
            )
        } else {
            CheckOutput::fail(format!(
                "RTM_GETROUTE exposed routes via active VPN interfaces: {}",
                vpn.join(", ")
            ))
        }
    }
}

#[uniffi::export]
fn check_netlink_anonymous_route() -> CheckOutput {
    let fd = match open_netlink() {
        Ok(fd) => fd,
        Err(out) => return out,
    };

    unsafe {
        #[repr(C)]
        struct Req {
            nlh: libc::nlmsghdr,
            rtm: Rtmsg,
        }
        let mut req: Req = std::mem::zeroed();
        req.nlh.nlmsg_len = std::mem::size_of::<Req>() as u32;
        req.nlh.nlmsg_type = libc::RTM_GETROUTE;
        req.nlh.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        req.nlh.nlmsg_seq = 1;

        let mut dest_addr: libc::sockaddr_nl = std::mem::zeroed();
        dest_addr.nl_family = libc::AF_NETLINK as u16;
        if libc::sendto(
            fd,
            std::ptr::from_ref(&req).cast(),
            req.nlh.nlmsg_len as usize,
            0,
            std::ptr::from_ref(&dest_addr).cast(),
            std::mem::size_of_val(&dest_addr) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return if is_selinux_denial(&e) {
                CheckOutput::pass("RTM_GETROUTE request was denied; no route data was read")
            } else {
                CheckOutput::fail(format!("RTM_GETROUTE request failed: {e}"))
            };
        }

        let mut buf = [0u8; 32768];
        let mut anon_indices = Vec::new();
        let hdr_plus_rtmsg = std::mem::size_of::<libc::nlmsghdr>() + std::mem::size_of::<Rtmsg>();

        for _ in 0..MAX_NETLINK_RECV_ITERS {
            let len = netlink_recv(fd, &mut buf);
            if len <= 0 {
                break;
            }
            let cont = parse_netlink_msgs(
                &buf,
                len as usize,
                libc::RTM_NEWROUTE,
                |b, offset, msg_len| {
                    let data_start = offset + hdr_plus_rtmsg;
                    let msg_end = offset + msg_len;
                    for_each_rtattr(b, data_start, msg_end, |rta, payload| {
                        if rta.rta_type == RTA_OIF && payload.len() >= 4 {
                            let ifindex = i32::from_ne_bytes(payload[..4].try_into().unwrap());
                            if ifindex > 1 {
                                let mut ifname_buf = [0u8; libc::IF_NAMESIZE];
                                let ptr = libc::if_indextoname(
                                    ifindex as u32,
                                    ifname_buf.as_mut_ptr().cast(),
                                );
                                if ptr.is_null() && !anon_indices.contains(&ifindex) {
                                    anon_indices.push(ifindex);
                                }
                            }
                        }
                    });
                },
            );
            if !cont {
                break;
            }
        }
        libc::close(fd);

        if anon_indices.is_empty() {
            CheckOutput::pass(
                "RTM_GETROUTE: no unresolved output interface index was found in the route replies received",
            )
        } else {
            CheckOutput::fail(format!(
                "RTM_GETROUTE returned output indices with no visible interface name: {anon_indices:?}"
            ))
        }
    }
}

#[uniffi::export]
fn check_sys_class_net() -> CheckOutput {
    let sysfs_bases = ["/sys/class/net", "/sys/devices/virtual/net"];
    let test_ifaces = ["tun0", "tun1", "wg0", "wg1", "ppp0", "ppp1"];

    let mut found = Vec::new();
    let mut unreadable = Vec::new();
    let mut indeterminate = 0usize;

    for &base in &sysfs_bases {
        // 1. Try readdir
        if let Ok(entries) = std::fs::read_dir(base) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if is_vpn_iface(&name) && is_interface_up(&name) {
                    found.push(format!("{}/{} (directory)", base, name));
                }
            }
        } else {
            unreadable.push(base.to_string());
        }

        // 2. Try Path Existence Oracle
        for &iface in &test_ifaces {
            match check_path_via_oracle(base, iface) {
                Some(true) if is_interface_up(iface) => {
                    found.push(format!("{}/{} (path lookup)", base, iface))
                }
                None => indeterminate += 1,
                _ => {}
            }
        }
    }

    if found.is_empty() {
        CheckOutput::pass(format!(
            "No active VPN interface found. Unreadable directories: {unreadable:?}; indeterminate path lookups: {indeterminate}"
        ))
    } else {
        CheckOutput::fail(format!(
            "Active VPN interface paths: {}; unreadable directories: {unreadable:?}; indeterminate path lookups: {indeterminate}",
            found.join(", ")
        ))
    }
}

// ── /proc/net/* wrappers: one uniffi export per path so the Kotlin side
//    keeps a thin `checkProcNetFoo(): CheckOutput` surface instead of
//    pushing path strings across the FFI. ──────────────────────────────

#[uniffi::export]
fn check_proc_net_route() -> CheckOutput {
    check_proc_file("/proc/net/route")
}

#[uniffi::export]
fn check_proc_net_if_inet6() -> CheckOutput {
    check_proc_file("/proc/net/if_inet6")
}

#[uniffi::export]
fn check_proc_net_ipv6_route() -> CheckOutput {
    check_proc_file("/proc/net/ipv6_route")
}

#[uniffi::export]
fn check_proc_net_tcp() -> CheckOutput {
    check_proc_file("/proc/net/tcp")
}

#[uniffi::export]
fn check_proc_net_tcp6() -> CheckOutput {
    check_proc_file("/proc/net/tcp6")
}

#[uniffi::export]
fn check_proc_net_udp() -> CheckOutput {
    check_proc_file("/proc/net/udp")
}

#[uniffi::export]
fn check_proc_net_udp6() -> CheckOutput {
    check_proc_file("/proc/net/udp6")
}

#[uniffi::export]
fn check_proc_net_dev() -> CheckOutput {
    check_proc_file("/proc/net/dev")
}

/// Parse /proc/net/dev and return raw per-interface TX/RX byte counters as CSV.
///
/// Format: one line per interface, "ifname,tx_bytes,rx_bytes".
/// Called from Kotlin to get ground-truth stats bypassing Java SELinux restrictions.
/// Returns an empty string if the file is unreadable (SELinux denial or not available).
#[uniffi::export]
fn parse_proc_net_dev_csv() -> String {
    let content = match std::fs::read_to_string("/proc/net/dev") {
        Ok(s) => s,
        Err(_) => return String::new(),
    };
    let mut out = String::new();
    for line in content.lines().skip(2) {
        // Format: "  iface: rx_bytes rx_pkts ... [8 fields] tx_bytes tx_pkts ..."
        let trimmed = line.trim();
        let colon = match trimmed.find(':') {
            Some(p) => p,
            None => continue,
        };
        let iface = trimmed[..colon].trim();
        if iface.is_empty() {
            continue;
        }
        let fields: Vec<&str> = trimmed[colon + 1..].split_ascii_whitespace().collect();
        // fields[0] = rx_bytes, fields[8] = tx_bytes
        let rx_bytes: u64 = fields.first().and_then(|s| s.parse().ok()).unwrap_or(0);
        let tx_bytes: u64 = fields.get(8).and_then(|s| s.parse().ok()).unwrap_or(0);
        out.push_str(&format!("{},{},{}\n", iface, tx_bytes, rx_bytes));
    }
    out
}

#[uniffi::export]
fn check_proc_net_fib_trie() -> CheckOutput {
    check_proc_file("/proc/net/fib_trie")
}

fn find_vpn_iface() -> String {
    unsafe {
        let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut addrs) == 0 {
            let mut ifa = addrs;
            while !ifa.is_null() {
                let entry = &*ifa;
                if !entry.ifa_name.is_null() {
                    let name = cstr_to_str(entry.ifa_name);
                    if is_vpn_iface(&name) && (entry.ifa_flags as u32 & libc::IFF_UP as u32) != 0 {
                        libc::freeifaddrs(addrs);
                        return name;
                    }
                }
                ifa = entry.ifa_next;
            }
            libc::freeifaddrs(addrs);
        }
    }
    "tun0".to_string()
}

#[uniffi::export]
pub fn check_getsockopt_bind() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return CheckOutput::fail(format!(
                "SO_BINDTODEVICE: socket creation failed: errno {}",
                last_os_errno()
            ));
        }

        let vpn_iface = find_vpn_iface();
        let vpn_bytes = vpn_iface.as_bytes();

        let mut name_buf = [0u8; libc::IFNAMSIZ];
        let optlen = std::cmp::min(vpn_bytes.len(), name_buf.len() - 1);
        name_buf[..optlen].copy_from_slice(&vpn_bytes[..optlen]);

        let set_ret = libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            name_buf.as_ptr().cast(),
            (optlen + 1) as libc::socklen_t,
        );

        if set_ret < 0 {
            let errno = last_os_errno();
            libc::close(fd);
            return CheckOutput::pass(format!(
                "SO_BINDTODEVICE({vpn_iface}) was rejected: errno {errno}; no binding was read back"
            ));
        }

        let mut get_buf = [0u8; libc::IFNAMSIZ];
        let mut get_len = get_buf.len() as libc::socklen_t;
        let get_ret = libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            get_buf.as_mut_ptr().cast(),
            &mut get_len,
        );

        let mut bound_device = String::new();
        if get_ret == 0 && get_len > 0 {
            bound_device = cstr_to_str(get_buf.as_ptr().cast());
        }

        libc::close(fd);

        if !bound_device.is_empty() && is_vpn_iface(&bound_device) && is_interface_up(&bound_device)
        {
            CheckOutput::fail(format!(
                "SO_BINDTODEVICE read back active VPN interface {bound_device}"
            ))
        } else {
            CheckOutput::pass(format!(
                "SO_BINDTODEVICE readback: return={get_ret}, device={bound_device:?}; readback errors cannot confirm a binding"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_inet_diag() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 4); // 4 is NETLINK_INET_DIAG
        if fd < 0 {
            CheckOutput::pass(format!(
                "NETLINK_INET_DIAG socket creation failed: errno {}",
                last_os_errno()
            ))
        } else {
            libc::close(fd);
            CheckOutput::fail(format!(
                "NETLINK_INET_DIAG socket opened successfully (fd={}); the socket was not denied",
                fd
            ))
        }
    }
}

#[uniffi::export]
pub fn check_getsockname_spoof() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return CheckOutput::fail(format!(
                "IPv4 UDP socket creation failed: errno {}",
                last_os_errno()
            ));
        }

        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808; // 8.8.8.8 (endianness-independent since all bytes are 8)

        let ret = libc::connect(
            fd,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        );
        if ret < 0 {
            let err = last_os_errno();
            libc::close(fd);
            if err == libc::ECONNREFUSED {
                return CheckOutput::network_blocked("no network access");
            }
            return CheckOutput::fail(format!("UDP connect to 8.8.8.8:53 failed: errno {err}"));
        }

        let mut local: libc::sockaddr_in = std::mem::zeroed();
        let mut local_len = std::mem::size_of_val(&local) as libc::socklen_t;
        let ret = libc::getsockname(fd, std::ptr::from_mut(&mut local).cast(), &mut local_len);
        if ret < 0 {
            libc::close(fd);
            return CheckOutput::fail(
                "getsockname failed; the local socket address could not be read",
            );
        }
        libc::close(fd);

        let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut addrs) != 0 {
            return CheckOutput::fail(format!("getifaddrs failed: errno {}", last_os_errno()));
        }

        let mut is_vpn = false;
        let mut found = false;

        let mut ifa = addrs;
        while !ifa.is_null() {
            let entry = &*ifa;
            if !entry.ifa_addr.is_null()
                && (*entry.ifa_addr).sa_family == libc::AF_INET as libc::sa_family_t
            {
                let sin = &*(entry.ifa_addr as *const libc::sockaddr_in);
                if sin.sin_addr.s_addr == local.sin_addr.s_addr {
                    let iface_name = cstr_to_str(entry.ifa_name);
                    found = true;
                    if is_vpn_iface(&iface_name)
                        && (entry.ifa_flags as u32 & libc::IFF_UP as u32) != 0
                    {
                        is_vpn = true;
                        break;
                    }
                }
            }
            ifa = entry.ifa_next;
        }
        libc::freeifaddrs(addrs);

        if is_vpn || !found {
            CheckOutput::fail(format!(
                "getsockname returned {}; matched visible interface={found}, matched active VPN interface={is_vpn}",
                std::net::Ipv4Addr::from(local.sin_addr.s_addr.to_ne_bytes())
            ))
        } else {
            CheckOutput::pass(format!(
                "getsockname returned {}; the address matched a visible non-VPN interface",
                std::net::Ipv4Addr::from(local.sin_addr.s_addr.to_ne_bytes())
            ))
        }
    }
}

#[uniffi::export]
pub fn check_netlink_getrule() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    let fd = match open_netlink() {
        Ok(fd) => fd,
        Err(out) => return out,
    };

    unsafe {
        #[repr(C)]
        struct Req {
            nlh: libc::nlmsghdr,
            frh: FibRuleHdr,
        }
        let mut req: Req = std::mem::zeroed();
        req.nlh.nlmsg_len = std::mem::size_of::<Req>() as u32;
        req.nlh.nlmsg_type = libc::RTM_GETRULE;
        req.nlh.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        req.nlh.nlmsg_seq = 1;

        let mut dest_addr: libc::sockaddr_nl = std::mem::zeroed();
        dest_addr.nl_family = libc::AF_NETLINK as u16;
        if libc::sendto(
            fd,
            std::ptr::from_ref(&req).cast(),
            req.nlh.nlmsg_len as usize,
            0,
            std::ptr::from_ref(&dest_addr).cast(),
            std::mem::size_of_val(&dest_addr) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return if is_selinux_denial(&e) {
                CheckOutput::pass("RTM_GETRULE request was denied; rule data was not read")
            } else {
                CheckOutput::fail(format!("RTM_GETRULE request failed: {e}"))
            };
        }

        let mut buf = [0u8; 32768];
        let mut matches = Vec::new();
        let mut inspected = 0usize;
        let hdr_plus_frh =
            std::mem::size_of::<libc::nlmsghdr>() + std::mem::size_of::<FibRuleHdr>();

        const FRA_IIFNAME: u16 = 3;
        const FRA_OIFNAME: u16 = 4;
        const FRA_TABLE: u16 = 15;
        const FRA_UID_RANGE: u16 = 20;

        for _ in 0..MAX_NETLINK_RECV_ITERS {
            let len = netlink_recv(fd, &mut buf);
            if len <= 0 {
                break;
            }
            let cont = parse_netlink_msgs(
                &buf,
                len as usize,
                libc::RTM_NEWRULE,
                |b, offset, msg_len| {
                    inspected += 1;
                    let data_start = offset + hdr_plus_frh;
                    let msg_end = offset + msg_len;

                    let frh_ptr = b
                        .as_ptr()
                        .add(offset + std::mem::size_of::<libc::nlmsghdr>())
                        as *const FibRuleHdr;
                    let frh = &*frh_ptr;
                    let mut table_id = frh.table as u32;

                    let mut iifname = String::new();
                    let mut oifname = String::new();
                    let mut has_uid_range = false;
                    let mut uid_start = 0u32;
                    let mut uid_end = 0u32;

                    for_each_rtattr(b, data_start, msg_end, |rta, payload| match rta.rta_type {
                        FRA_IIFNAME => {
                            iifname = cstr_to_str(payload.as_ptr().cast());
                        }
                        FRA_OIFNAME => {
                            oifname = cstr_to_str(payload.as_ptr().cast());
                        }
                        FRA_TABLE if payload.len() >= 4 => {
                            table_id = u32::from_ne_bytes(payload[..4].try_into().unwrap());
                        }
                        FRA_UID_RANGE if payload.len() >= 8 => {
                            uid_start = u32::from_ne_bytes(payload[..4].try_into().unwrap());
                            uid_end = u32::from_ne_bytes(payload[4..8].try_into().unwrap());
                            has_uid_range = true;
                        }
                        _ => {}
                    });

                    let matches_vpn_iif =
                        !iifname.is_empty() && is_vpn_iface(&iifname) && is_interface_up(&iifname);
                    let matches_vpn_oif =
                        !oifname.is_empty() && is_vpn_iface(&oifname) && is_interface_up(&oifname);

                    if matches_vpn_iif || matches_vpn_oif {
                        matches.push(format!("iif={iifname:?}, oif={oifname:?}, table={table_id}, uid={uid_start}-{uid_end} (range present={has_uid_range})"));
                    } else if has_uid_range {
                        let my_uid = libc::getuid();
                        if my_uid >= uid_start
                            && my_uid <= uid_end
                            && table_id != 254
                            && table_id != 255
                            && table_id != 253
                            && table_id > 100
                        {
                            matches.push(format!(
                                "table={table_id}, uid={uid_start}-{uid_end}, current_uid={my_uid}"
                            ));
                        }
                    }
                },
            );
            if !cont {
                break;
            }
        }
        libc::close(fd);

        if matches.is_empty() {
            CheckOutput::pass(format!(
                "RTM_GETRULE: inspected {inspected} rules; no matching VPN interface or UID table"
            ))
        } else {
            CheckOutput::fail(format!(
                "RTM_GETRULE: inspected {inspected} rules; matches: {}",
                matches.join("; ")
            ))
        }
    }
}

#[uniffi::export]
pub fn check_tcp_mss() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let udp_fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        let mut udp_mtu = 0;
        if udp_fd >= 0 {
            let mut dest: libc::sockaddr_in = std::mem::zeroed();
            dest.sin_family = libc::AF_INET as libc::sa_family_t;
            dest.sin_port = 53u16.to_be();
            dest.sin_addr.s_addr = 0x08080808; // 8.8.8.8

            let ret = libc::connect(
                udp_fd,
                std::ptr::from_ref(&dest).cast(),
                std::mem::size_of_val(&dest) as libc::socklen_t,
            );
            if ret == 0 {
                let mut mtu: libc::c_int = 0;
                let mut len = std::mem::size_of_val(&mtu) as libc::socklen_t;
                let opt_ret = libc::getsockopt(
                    udp_fd,
                    libc::IPPROTO_IP,
                    14, // IP_MTU
                    std::ptr::from_mut(&mut mtu).cast(),
                    &mut len,
                );
                if opt_ret == 0 {
                    udp_mtu = mtu;
                }
            }
            libc::close(udp_fd);
        }

        let tcp_fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if tcp_fd < 0 {
            return CheckOutput::fail(format!(
                "TCP socket creation failed: errno {}",
                last_os_errno()
            ));
        }

        let timeout = libc::timeval {
            tv_sec: 0,
            tv_usec: 800000, // 800ms
        };
        libc::setsockopt(
            tcp_fd,
            libc::SOL_SOCKET,
            libc::SO_SNDTIMEO,
            std::ptr::from_ref(&timeout).cast(),
            std::mem::size_of_val(&timeout) as libc::socklen_t,
        );

        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808; // 8.8.8.8

        let connect_ret = libc::connect(
            tcp_fd,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        );

        let mut tcp_mss = 0;
        if connect_ret == 0 {
            let mut mss: libc::c_int = 0;
            let mut len = std::mem::size_of_val(&mss) as libc::socklen_t;
            let opt_ret = libc::getsockopt(
                tcp_fd,
                libc::IPPROTO_TCP,
                libc::TCP_MAXSEG,
                std::ptr::from_mut(&mut mss).cast(),
                &mut len,
            );
            if opt_ret == 0 {
                tcp_mss = mss;
            }
        }
        libc::close(tcp_fd);

        let suspicious = (udp_mtu > 0 && udp_mtu < 1380) || (tcp_mss > 0 && tcp_mss < 1340);

        if suspicious {
            CheckOutput::fail(format!(
                "IP_MTU={udp_mtu}, TCP_MAXSEG={tcp_mss}; positive values below 1380 / 1340 bytes respectively trigger this check (0 means unavailable)"
            ))
        } else {
            CheckOutput::pass(format!(
                "IP_MTU={udp_mtu}, TCP_MAXSEG={tcp_mss}; thresholds are 1380 / 1340 bytes respectively (0 means unavailable)"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_tcp_info_mss() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd < 0 {
            let err = last_os_errno();
            return if err == libc::ECONNREFUSED {
                CheckOutput::network_blocked("no network access")
            } else {
                CheckOutput::fail(format!("TCP socket creation failed: errno {err}"))
            };
        }

        let tv = libc::timeval {
            tv_sec: 2,
            tv_usec: 0,
        };
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDTIMEO,
            std::ptr::from_ref(&tv).cast(),
            std::mem::size_of_val(&tv) as libc::socklen_t,
        );

        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808u32.to_be();

        if libc::connect(
            fd,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        ) < 0
        {
            libc::close(fd);
            return CheckOutput::pass(
                "TCP connection to 8.8.8.8:53 failed; TCP_INFO MSS was not measured",
            );
        }

        let mut info: TcpInfoMss = std::mem::zeroed();
        let mut optlen = std::mem::size_of_val(&info) as libc::socklen_t;
        let ret = libc::getsockopt(
            fd,
            libc::IPPROTO_TCP,
            TCP_INFO,
            std::ptr::from_mut(&mut info).cast(),
            &mut optlen,
        );
        libc::close(fd);

        if ret < 0 {
            return CheckOutput::fail(
                "getsockopt(TCP_INFO) failed; the send MSS could not be read",
            );
        }

        let snd = info.tcpi_snd_mss;
        let suspicious = snd > 0 && snd < 1340;

        if suspicious {
            CheckOutput::fail(format!(
                "TCP_INFO tcpi_snd_mss={snd} bytes, below the 1340-byte threshold"
            ))
        } else {
            CheckOutput::pass(format!(
                "TCP_INFO tcpi_snd_mss={snd} bytes; threshold 1340 (0 means unavailable)"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_udp_pmtu() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return CheckOutput::fail(format!(
                "UDP socket creation failed: errno {}",
                last_os_errno()
            ));
        }

        // Set IP_MTU_DISCOVER to IP_PMTUDISC_DO (2) to force PMTU discovery (DF flag set)
        let val: libc::c_int = 2; // IP_PMTUDISC_DO
        let opt_ret = libc::setsockopt(
            fd,
            libc::IPPROTO_IP,
            10, // IP_MTU_DISCOVER
            std::ptr::from_ref(&val).cast(),
            std::mem::size_of_val(&val) as libc::socklen_t,
        );
        if opt_ret < 0 {
            let errno = last_os_errno();
            libc::close(fd);
            return CheckOutput::fail(format!(
                "setsockopt(IP_MTU_DISCOVER, IP_PMTUDISC_DO) failed: errno {errno}"
            ));
        }

        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808; // 8.8.8.8

        let connect_ret = libc::connect(
            fd,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        );
        if connect_ret < 0 {
            let errno = last_os_errno();
            libc::close(fd);
            return CheckOutput::fail(format!("UDP connect to 8.8.8.8:53 failed: errno {errno}"));
        }

        // Send a 1382-byte payload. Combined with 20-byte IP header and 8-byte UDP header,
        // it makes a 1410-byte IP packet.
        let payload = vec![0u8; 1382];
        let send_ret = libc::send(fd, payload.as_ptr().cast(), payload.len(), 0);
        let err_no = if send_ret < 0 { last_os_errno() } else { 0 };

        libc::close(fd);

        if send_ret < 0 {
            if err_no == libc::EMSGSIZE {
                CheckOutput::fail(
                    "A 1410-byte IPv4 UDP packet with PMTU discovery enabled was rejected with EMSGSIZE. The route MTU may be below 1410 bytes. If your VPN supports it, try setting its tunnel MTU to 1500; verify that the underlying network also supports it.",
                )
            } else {
                CheckOutput::fail(format!(
                    "Sending the 1410-byte IPv4 UDP packet failed: errno {err_no}"
                ))
            }
        } else {
            CheckOutput::pass(format!(
                "Sent {send_ret} bytes of UDP payload with IP_PMTUDISC_DO; the 1410-byte IPv4 packet was accepted"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_netlink_getneigh() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    let fd = match open_netlink() {
        Ok(fd) => fd,
        Err(out) => return out,
    };

    unsafe {
        #[repr(C)]
        struct Req {
            nlh: libc::nlmsghdr,
            ndm: Ndmsg,
        }
        let mut req: Req = std::mem::zeroed();
        req.nlh.nlmsg_len = std::mem::size_of::<Req>() as u32;
        req.nlh.nlmsg_type = libc::RTM_GETNEIGH;
        req.nlh.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        req.nlh.nlmsg_seq = 1;

        let mut dest_addr: libc::sockaddr_nl = std::mem::zeroed();
        dest_addr.nl_family = libc::AF_NETLINK as u16;
        if libc::sendto(
            fd,
            std::ptr::from_ref(&req).cast(),
            req.nlh.nlmsg_len as usize,
            0,
            std::ptr::from_ref(&dest_addr).cast(),
            std::mem::size_of_val(&dest_addr) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return if is_selinux_denial(&e) {
                CheckOutput::pass("RTM_GETNEIGH request was denied; neighbor data was not read")
            } else {
                CheckOutput::fail(format!("RTM_GETNEIGH request failed: {e}"))
            };
        }

        let mut buf = [0u8; 32768];
        let mut neighbors = Vec::new();
        let hdr_plus_ndmsg = std::mem::size_of::<libc::nlmsghdr>() + std::mem::size_of::<Ndmsg>();

        const NDA_LLADDR: u16 = 2;

        for _ in 0..MAX_NETLINK_RECV_ITERS {
            let len = netlink_recv(fd, &mut buf);
            if len <= 0 {
                break;
            }
            let cont = parse_netlink_msgs(
                &buf,
                len as usize,
                libc::RTM_NEWNEIGH,
                |b, offset, msg_len| {
                    let data_start = offset + hdr_plus_ndmsg;
                    let msg_end = offset + msg_len;

                    let ndm_ptr = b
                        .as_ptr()
                        .add(offset + std::mem::size_of::<libc::nlmsghdr>())
                        as *const Ndmsg;
                    let ndm = &*ndm_ptr;

                    let mut ifname_buf = [0u8; libc::IF_NAMESIZE];
                    let ptr = libc::if_indextoname(
                        ndm.ndm_ifindex as u32,
                        ifname_buf.as_mut_ptr().cast(),
                    );
                    let ifname = if !ptr.is_null() {
                        cstr_to_str(ptr)
                    } else {
                        format!("ifindex_{}", ndm.ndm_ifindex)
                    };

                    let mut has_mac = false;

                    for_each_rtattr(b, data_start, msg_end, |rta, payload| {
                        if rta.rta_type == NDA_LLADDR && payload.len() == 6 {
                            has_mac = true;
                        }
                    });

                    neighbors.push((ifname, has_mac));
                },
            );
            if !cont {
                break;
            }
        }
        libc::close(fd);

        let has_wlan = neighbors.iter().any(|(iface, _)| iface.starts_with("wlan"));
        let physical_has_mac = neighbors.iter().any(|(iface, has_mac)| {
            *has_mac
                && (iface.starts_with("wlan")
                    || iface.starts_with("eth")
                    || iface.starts_with("rmnet"))
        });

        if has_wlan && !physical_has_mac {
            CheckOutput::fail(format!(
                "RTM_GETNEIGH: {} neighbors; WLAN present={has_wlan}, physical neighbor with MAC={physical_has_mac}",
                neighbors.len()
            ))
        } else {
            CheckOutput::pass(format!(
                "RTM_GETNEIGH: {} neighbors; WLAN present={has_wlan}, physical neighbor with MAC={physical_has_mac}",
                neighbors.len()
            ))
        }
    }
}

// ── helpers shared by qdisc and trim-oracle checks ────────────────────

/// Probe active interface ifindexes via IPv6 link-local bind without enumerating names.
/// ENODEV → no interface; any other result → interface exists at that index.
fn probe_active_ifindexes() -> Vec<u32> {
    unsafe {
        let mut result = Vec::new();
        for i in 1u32..=64 {
            let sock = libc::socket(libc::AF_INET6, libc::SOCK_DGRAM, 0);
            if sock < 0 {
                continue;
            }
            let mut addr: libc::sockaddr_in6 = std::mem::zeroed();
            addr.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            addr.sin6_addr.s6_addr = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
            addr.sin6_scope_id = i;
            let ret = libc::bind(
                sock,
                std::ptr::from_ref(&addr).cast(),
                std::mem::size_of_val(&addr) as libc::socklen_t,
            );
            let err = if ret < 0 { last_os_errno() } else { 0 };
            libc::close(sock);
            if ret < 0 && err == libc::ENODEV {
                continue;
            }
            result.push(i);
        }
        result
    }
}

/// Dump RTM_GETLINK and return the set of ifindexes visible in the response.
fn visible_ifindexes_from_getlink() -> Result<Vec<u32>, CheckOutput> {
    let fd = open_netlink()?;

    #[repr(C)]
    struct Req {
        nlh: libc::nlmsghdr,
        ifm: Ifinfomsg,
    }

    unsafe {
        let mut req: Req = std::mem::zeroed();
        req.nlh.nlmsg_len = std::mem::size_of::<Req>() as u32;
        req.nlh.nlmsg_type = libc::RTM_GETLINK;
        req.nlh.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        req.nlh.nlmsg_seq = 10;

        let mut dest: libc::sockaddr_nl = std::mem::zeroed();
        dest.nl_family = libc::AF_NETLINK as u16;

        if libc::sendto(
            fd,
            std::ptr::from_ref(&req).cast(),
            req.nlh.nlmsg_len as usize,
            0,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return Err(if is_selinux_denial(&e) {
                CheckOutput::pass("RTM_GETLINK request was denied; interface indices were not read")
            } else {
                CheckOutput::fail(format!("RTM_GETLINK request failed: {e}"))
            });
        }

        let mut buf = [0u8; 32768];
        let mut visible = Vec::new();

        for _ in 0..MAX_NETLINK_RECV_ITERS {
            let len = netlink_recv(fd, &mut buf);
            if len <= 0 {
                break;
            }
            let cont = parse_netlink_msgs(&buf, len as usize, libc::RTM_NEWLINK, |b, offset, _| {
                let ifm_ptr = b
                    .as_ptr()
                    .add(offset + std::mem::size_of::<libc::nlmsghdr>())
                    as *const Ifinfomsg;
                let ifm = &*ifm_ptr;
                if ifm.ifi_index > 0 {
                    visible.push(ifm.ifi_index as u32);
                }
            });
            if !cont {
                break;
            }
        }
        libc::close(fd);
        Ok(visible)
    }
}

#[uniffi::export]
pub fn check_qdisc_by_ifindex() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    // Anti-debug: if we're being analyzed, return a plausible but false result
    if check_anti_debug() {
        return CheckOutput::pass(
            "RTM_GETQDISC check was not run because anti-debug detection was triggered",
        );
    }

    unsafe {
        let existing = probe_active_ifindexes();
        if existing.is_empty() {
            return CheckOutput::pass(
                "IPv6 index probing found no candidate interfaces; qdisc comparison was not run",
            );
        }

        let visible = match visible_ifindexes_from_getlink() {
            Ok(v) => v,
            Err(out) => return out,
        };

        let hidden: Vec<u32> = existing
            .iter()
            .filter(|&&idx| !visible.contains(&idx))
            .copied()
            .collect();

        if hidden.is_empty() {
            return CheckOutput::pass(
                "All candidate indices were visible in RTM_GETLINK; no qdisc comparison was needed",
            );
        }

        let nl_fd = match open_netlink() {
            Ok(fd) => fd,
            Err(out) => return out,
        };

        #[repr(C)]
        struct Req {
            nlh: libc::nlmsghdr,
            tcm: Tcmsg,
        }
        let mut req: Req = std::mem::zeroed();
        req.nlh.nlmsg_len = std::mem::size_of::<Req>() as u32;
        req.nlh.nlmsg_type = RTM_GETQDISC;
        req.nlh.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        req.nlh.nlmsg_seq = 11;
        req.tcm.tcm_family = libc::AF_UNSPEC as u8;

        let mut dest: libc::sockaddr_nl = std::mem::zeroed();
        dest.nl_family = libc::AF_NETLINK as u16;

        if libc::sendto(
            nl_fd,
            std::ptr::from_ref(&req).cast(),
            req.nlh.nlmsg_len as usize,
            0,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(nl_fd);
            return if is_selinux_denial(&e) {
                CheckOutput::pass("RTM_GETQDISC request was denied; qdisc data was not read")
            } else {
                CheckOutput::fail(format!("RTM_GETQDISC request failed: {e}"))
            };
        }

        let mut buf = [0u8; 32768];
        let mut leaked = false;

        for _ in 0..MAX_NETLINK_RECV_ITERS {
            let len = netlink_recv(nl_fd, &mut buf);
            if len <= 0 {
                break;
            }
            let cont =
                parse_netlink_msgs(&buf, len as usize, RTM_NEWQDISC, |b, offset, _msg_len| {
                    let tcm_ptr = b
                        .as_ptr()
                        .add(offset + std::mem::size_of::<libc::nlmsghdr>())
                        as *const Tcmsg;
                    let tcm = &*tcm_ptr;
                    let iface_idx = tcm.tcm_ifindex as u32;

                    if hidden.contains(&iface_idx) {
                        leaked = true;
                    }
                });
            if !cont {
                break;
            }
        }
        libc::close(nl_fd);

        if leaked {
            CheckOutput::fail(format!(
                "RTM_GETQDISC referenced an index among candidates absent from RTM_GETLINK: {hidden:?}"
            ))
        } else {
            CheckOutput::pass(format!(
                "RTM_GETQDISC replies did not reference candidate indices absent from RTM_GETLINK: {hidden:?}"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_loopback_bind_conflict() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let ports = [1080, 10808, 1082, 2080, 8080, 2081, 53];
        let mut conflicts = Vec::new();
        for &port in &ports {
            let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
            if fd >= 0 {
                let mut addr: libc::sockaddr_in = std::mem::zeroed();
                addr.sin_family = libc::AF_INET as libc::sa_family_t;
                addr.sin_port = (port as u16).to_be();
                addr.sin_addr.s_addr = 0x0100007f; // 127.0.0.1

                let ret = libc::bind(
                    fd,
                    std::ptr::from_ref(&addr).cast(),
                    std::mem::size_of_val(&addr) as libc::socklen_t,
                );
                let err = last_os_errno();
                libc::close(fd);

                if ret < 0 && err == libc::EADDRINUSE {
                    conflicts.push(port.to_string());
                }
            }
        }

        if conflicts.is_empty() {
            CheckOutput::pass(format!(
                "No EADDRINUSE was observed on loopback TCP ports {ports:?}; other bind errors are not classified"
            ))
        } else {
            CheckOutput::fail(format!(
                "TCP bind on 127.0.0.1 returned EADDRINUSE for ports {}; another application may also own them",
                conflicts.join(", ")
            ))
        }
    }
}

#[uniffi::export]
pub fn check_bpf_iface_map() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    // Anti-debug: if we're being analyzed, return a plausible but false result
    if check_anti_debug() {
        return CheckOutput::pass(
            "BPF map check was not run because anti-debug detection was triggered",
        );
    }

    unsafe {
        let paths = [
            "/sys/fs/bpf/netd_shared/map_netd_iface_index_name_map\0",
            "/sys/fs/bpf/map_netd_iface_index_name_map\0",
        ];

        let mut fd = -1;

        for path in &paths {
            let c_path = std::ffi::CStr::from_bytes_with_nul(path.as_bytes()).unwrap();
            let mut attr = [0u8; 128];
            let path_ptr = c_path.as_ptr() as u64;
            std::ptr::copy_nonoverlapping(&path_ptr, attr.as_mut_ptr().cast(), 1);

            let ret = libc::syscall(libc::SYS_bpf, 7, attr.as_ptr(), attr.len()); // 7 is BPF_OBJ_GET
            if ret >= 0 {
                fd = ret as i32;
                break;
            }
        }

        if fd < 0 {
            return CheckOutput::pass(
                "Could not open either netd interface BPF map path; map entries were not inspected",
            );
        }

        // Map opened successfully! Now let's iterate over keys and values.
        let mut key = 0u32;
        let mut next_key = 0u32;
        let mut vpn_ifaces = Vec::new();
        let mut first = true;

        loop {
            let mut attr = [0u8; 128];
            // map_fd is u32 at offset 0
            std::ptr::copy_nonoverlapping(&(fd as u32), attr.as_mut_ptr().cast(), 1);

            // key is u64 at offset 8
            let key_ptr = if first {
                0u64
            } else {
                std::ptr::from_ref(&key) as u64
            };
            std::ptr::copy_nonoverlapping(&key_ptr, attr.as_mut_ptr().add(8).cast(), 1);

            // next_key is u64 at offset 16
            let next_key_ptr = std::ptr::from_mut(&mut next_key) as u64;
            std::ptr::copy_nonoverlapping(&next_key_ptr, attr.as_mut_ptr().add(16).cast(), 1);

            let ret = libc::syscall(libc::SYS_bpf, 4, attr.as_ptr(), attr.len()); // 4 is BPF_MAP_GET_NEXT_KEY
            if ret < 0 {
                break; // End of map or error
            }

            key = next_key;
            first = false;

            // Lookup the value (interface name) for the found key
            let mut val_attr = [0u8; 128];
            std::ptr::copy_nonoverlapping(&(fd as u32), val_attr.as_mut_ptr().cast(), 1);

            let lookup_key_ptr = std::ptr::from_ref(&key) as u64;
            std::ptr::copy_nonoverlapping(&lookup_key_ptr, val_attr.as_mut_ptr().add(8).cast(), 1);

            let mut ifname_bytes = [0u8; 16]; // IFNAMSIZ
            let val_ptr = ifname_bytes.as_mut_ptr() as u64;
            std::ptr::copy_nonoverlapping(&val_ptr, val_attr.as_mut_ptr().add(16).cast(), 1);

            let lookup_ret = libc::syscall(libc::SYS_bpf, 1, val_attr.as_ptr(), val_attr.len()); // 1 is BPF_MAP_LOOKUP_ELEM
            if lookup_ret == 0 {
                let name = cstr_to_str(ifname_bytes.as_ptr().cast());
                if !name.is_empty() && is_vpn_iface(&name) && is_interface_up(&name) {
                    vpn_ifaces.push(name);
                }
            }
        }

        libc::close(fd);

        if vpn_ifaces.is_empty() {
            CheckOutput::pass(
                "netd interface BPF map: no active VPN interface name was found in entries read",
            )
        } else {
            CheckOutput::fail(format!(
                "netd interface BPF map exposed active VPN interfaces: {}",
                vpn_ifaces.join(", ")
            ))
        }
    }
}

#[cfg(target_os = "android")]
unsafe extern "C" {
    fn __system_property_get(name: *const libc::c_char, value: *mut libc::c_char) -> libc::c_int;
}

#[cfg(not(target_os = "android"))]
unsafe extern "C" fn __system_property_get(
    _name: *const libc::c_char,
    _value: *mut libc::c_char,
) -> libc::c_int {
    0
}

#[uniffi::export]
pub fn check_system_properties() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let keys = [
            "net.dns1",
            "net.dns2",
            "net.dns3",
            "net.dns4",
            "net.vpn.dns1",
            "net.vpn.dns2",
            "dhcp.tun0.dns1",
            "dhcp.tun0.dns2",
            "net.interfaces.default.type",
            "net.interfaces.default.name",
        ];
        let mut matches = Vec::new();
        let mut value_buf = [0 as libc::c_char; 96]; // PROP_VALUE_MAX is 92
        for &key in &keys {
            let c_key = std::ffi::CString::new(key).unwrap();
            let len = __system_property_get(c_key.as_ptr(), value_buf.as_mut_ptr());
            if len > 0 {
                let val_str = cstr_to_str(value_buf.as_ptr());
                if !val_str.is_empty() {
                    let is_vpn_val = is_vpn_iface(&val_str)
                        || val_str == "4"
                        || key.contains("tun")
                        || key.contains("vpn");
                    if is_vpn_val {
                        matches.push(format!("{key}={val_str}"));
                    }
                }
            }
        }
        if matches.is_empty() {
            CheckOutput::pass(format!(
                "Checked {} Android network property names; no nonempty value matched the VPN heuristic",
                keys.len()
            ))
        } else {
            CheckOutput::fail(format!(
                "Android network properties matching the VPN heuristic: {}",
                matches.join(", ")
            ))
        }
    }
}

#[uniffi::export]
pub fn check_proc_sys_net_conf() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    let paths = [
        "/proc/sys/net/ipv4/conf",
        "/proc/sys/net/ipv6/conf",
        "/sys/class/net",
        "/sys/devices/virtual/net",
        "/proc/sys/net/ipv4/neigh",
        "/proc/sys/net/ipv6/neigh",
    ];
    let test_ifaces = ["tun0", "tun1", "wg0", "wg1", "ppp0", "ppp1"];

    let mut found = Vec::new();
    let mut unreadable = Vec::new();
    let mut indeterminate = 0usize;

    for path in &paths {
        // 1. Try readdir
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if is_vpn_iface(&name) && is_interface_up(&name) {
                    found.push(format!("{}/{} (directory)", path, name));
                }
            }
        } else {
            unreadable.push(path.to_string());
        }

        // 2. Try Path Existence Oracle
        for &iface in &test_ifaces {
            match check_path_via_oracle(path, iface) {
                Some(true) if is_interface_up(iface) => {
                    found.push(format!("{}/{} (path lookup)", path, iface))
                }
                None => indeterminate += 1,
                _ => {}
            }
        }
    }

    if found.is_empty() {
        CheckOutput::pass(format!(
            "No active VPN interface found. Unreadable directories: {unreadable:?}; indeterminate path lookups: {indeterminate}"
        ))
    } else {
        CheckOutput::fail(format!(
            "Active VPN interface paths: {}; unreadable directories: {unreadable:?}; indeterminate path lookups: {indeterminate}",
            found.join(", ")
        ))
    }
}

#[uniffi::export]
pub fn check_ioctl_alternative() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        with_inet_dgram_socket(|fd| {
            let vpn_iface = find_vpn_iface();
            let vpn_bytes = vpn_iface.as_bytes();

            let mut ifr: libc::ifreq = std::mem::zeroed();
            let optlen = std::cmp::min(vpn_bytes.len(), ifr.ifr_name.len() - 1);
            std::ptr::copy_nonoverlapping(
                vpn_bytes.as_ptr(),
                ifr.ifr_name.as_mut_ptr().cast(),
                optlen,
            );

            let mut leaked = false;

            // 1. SIOCGIFINDEX
            if libc::ioctl(fd, libc::SIOCGIFINDEX as _, &ifr) == 0 {
                let index = *(std::ptr::from_ref(&ifr.ifr_ifru) as *const libc::c_int);
                if index > 0 && is_interface_up(&vpn_iface) {
                    leaked = true;
                }
            }

            // Helper to extract IPv4 from sockaddr inside union
            let has_ip_in_union = |ifr_ifru: &libc::__c_anonymous_ifr_ifru| -> bool {
                let addr_ptr = std::ptr::from_ref(ifr_ifru) as *const libc::sockaddr;
                (*addr_ptr).sa_family == libc::AF_INET as libc::sa_family_t
            };

            // 2. SIOCGIFADDR
            std::ptr::write_bytes(&mut ifr.ifr_ifru, 0, 1);
            if libc::ioctl(fd, libc::SIOCGIFADDR as _, &ifr) == 0
                && is_interface_up(&vpn_iface)
                && has_ip_in_union(&ifr.ifr_ifru)
            {
                leaked = true;
            }

            // 3. SIOCGIFDSTADDR
            std::ptr::write_bytes(&mut ifr.ifr_ifru, 0, 1);
            if libc::ioctl(fd, libc::SIOCGIFDSTADDR as _, &ifr) == 0
                && is_interface_up(&vpn_iface)
                && has_ip_in_union(&ifr.ifr_ifru)
            {
                leaked = true;
            }

            // 4. SIOCGIFNETMASK
            std::ptr::write_bytes(&mut ifr.ifr_ifru, 0, 1);
            if libc::ioctl(fd, libc::SIOCGIFNETMASK as _, &ifr) == 0
                && is_interface_up(&vpn_iface)
                && has_ip_in_union(&ifr.ifr_ifru)
            {
                leaked = true;
            }

            // 5. SIOCGIFHWADDR
            std::ptr::write_bytes(&mut ifr.ifr_ifru, 0, 1);
            if libc::ioctl(fd, libc::SIOCGIFHWADDR as _, &ifr) == 0 && is_interface_up(&vpn_iface) {
                leaked = true;
            }

            if leaked {
                CheckOutput::fail(format!(
                    "An interface ioctl returned an index, address, netmask or hardware address for active interface {vpn_iface}"
                ))
            } else {
                CheckOutput::pass(format!(
                    "No tested interface ioctl exposed active interface {vpn_iface}; unsupported or denied ioctls are also treated as no finding"
                ))
            }
        })
    }
}

#[uniffi::export]
pub fn check_direct_syscall() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::syscall(libc::SYS_socket, libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            if is_selinux_denial(&e) {
                return CheckOutput::pass(
                    "Direct socket syscall was denied; SIOCGIFFLAGS was not run",
                );
            } else {
                return CheckOutput::fail(format!("Direct socket syscall failed: {e}"));
            }
        }
        let fd = fd as libc::c_int;

        let vpn_iface = find_vpn_iface();
        let mut ifr: libc::ifreq = std::mem::zeroed();
        let name_bytes = vpn_iface.as_bytes();
        let optlen = std::cmp::min(name_bytes.len(), ifr.ifr_name.len() - 1);
        std::ptr::copy_nonoverlapping(
            name_bytes.as_ptr(),
            ifr.ifr_name.as_mut_ptr().cast(),
            optlen,
        );

        let ret = libc::syscall(
            libc::SYS_ioctl,
            fd,
            libc::SIOCGIFFLAGS as libc::c_long,
            std::ptr::from_mut(&mut ifr) as u64,
        );
        let err = last_os_errno();
        libc::close(fd);

        if ret < 0 {
            if err == libc::ENODEV || err == libc::ENXIO {
                CheckOutput::pass(
                    "Direct SIOCGIFFLAGS returned ENODEV or ENXIO; interface was not visible",
                )
            } else {
                CheckOutput::fail(format!(
                    "Direct SIOCGIFFLAGS({vpn_iface}) failed: errno {err}"
                ))
            }
        } else {
            let flags_ptr = std::ptr::from_ref(&ifr.ifr_ifru) as *const libc::c_short;
            let flags = *flags_ptr as u32;
            if flags & libc::IFF_UP as u32 == 0 {
                CheckOutput::pass("Direct SIOCGIFFLAGS returned an interface without IFF_UP")
            } else {
                CheckOutput::fail(format!(
                    "Direct SIOCGIFFLAGS({vpn_iface}) returned flags=0x{flags:x}, including IFF_UP"
                ))
            }
        }
    }
}

#[uniffi::export]
pub fn check_traceroute_rtt() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return CheckOutput::fail(format!(
                "TTL=1 UDP probe socket creation failed: errno {}",
                last_os_errno()
            ));
        }

        let on: libc::c_int = 1;
        if libc::setsockopt(
            fd,
            libc::IPPROTO_IP,
            11, // IP_RECVERR
            std::ptr::from_ref(&on).cast(),
            std::mem::size_of_val(&on) as libc::socklen_t,
        ) < 0
        {
            libc::close(fd);
            return CheckOutput::pass(
                "IP_RECVERR could not be enabled; first hop was not measured",
            );
        }

        let ttl: libc::c_int = 1;
        libc::setsockopt(
            fd,
            libc::IPPROTO_IP,
            4, // IP_TTL
            std::ptr::from_ref(&ttl).cast(),
            std::mem::size_of_val(&ttl) as libc::socklen_t,
        );

        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808; // 8.8.8.8

        if libc::connect(
            fd,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        ) < 0
        {
            libc::close(fd);
            return CheckOutput::fail(
                "TTL=1 UDP connect to 8.8.8.8:53 failed; first hop was not measured",
            );
        }

        let payload = b"ping";
        if libc::send(fd, payload.as_ptr().cast(), payload.len(), 0) < 0 {
            libc::close(fd);
            return CheckOutput::pass("TTL=1 UDP send failed; first hop was not measured");
        }

        let mut fds = libc::pollfd {
            fd,
            events: libc::POLLERR,
            revents: 0,
        };
        let poll_ret = libc::poll(&mut fds, 1, 100); // 100ms timeout

        if poll_ret <= 0 {
            libc::close(fd);
            return CheckOutput::pass(
                "No error-queue event arrived within 100 ms; first hop was not measured",
            );
        }

        let mut msg: libc::msghdr = std::mem::zeroed();
        let mut sender_addr: libc::sockaddr_in = std::mem::zeroed();
        let mut iov = libc::iovec {
            iov_base: [0u8; 512].as_mut_ptr().cast(),
            iov_len: 512,
        };
        let mut control_buf = [0u8; 512];

        msg.msg_name = std::ptr::from_mut(&mut sender_addr).cast();
        msg.msg_namelen = std::mem::size_of_val(&sender_addr) as libc::socklen_t;
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control_buf.as_mut_ptr().cast();
        msg.msg_controllen = control_buf.len();

        let recv_ret = libc::recvmsg(fd, &mut msg, 64); // MSG_ERRQUEUE is 64
        libc::close(fd);

        if recv_ret < 0 {
            return CheckOutput::pass("Could not read the error queue; first hop was not measured");
        }

        let mut gateway_ip = String::new();
        if !msg.msg_control.is_null() && msg.msg_controllen >= 16 {
            let control_ptr = msg.msg_control as *const u8;
            let mut offset = 0;
            while offset + 16 <= msg.msg_controllen {
                let (cmsg_len, cmsg_level, cmsg_type, data_offset) =
                    if std::mem::size_of::<usize>() == 8 {
                        let len = *(control_ptr.add(offset) as *const usize);
                        let level = *(control_ptr.add(offset + 8) as *const libc::c_int);
                        let ty = *(control_ptr.add(offset + 12) as *const libc::c_int);
                        (len, level, ty, 16)
                    } else {
                        let len = *(control_ptr.add(offset) as *const u32) as usize;
                        let level = *(control_ptr.add(offset + 4) as *const libc::c_int);
                        let ty = *(control_ptr.add(offset + 8) as *const libc::c_int);
                        (len, level, ty, 12)
                    };

                if cmsg_len < data_offset || offset + cmsg_len > msg.msg_controllen {
                    break;
                }

                if cmsg_level == libc::IPPROTO_IP && cmsg_type == 11 {
                    // IP_RECVERR is 11
                    if cmsg_len >= data_offset + 16 + 16 {
                        let sin_ptr =
                            control_ptr.add(offset + data_offset + 16) as *const libc::sockaddr_in;
                        if (*sin_ptr).sin_family == libc::AF_INET as libc::sa_family_t {
                            let ip = u32::from_be((*sin_ptr).sin_addr.s_addr);
                            gateway_ip = format!(
                                "{}.{}.{}.{}",
                                (ip >> 24) & 0xff,
                                (ip >> 16) & 0xff,
                                (ip >> 8) & 0xff,
                                ip & 0xff
                            );
                            break;
                        }
                    }
                }

                let aligned_len = (cmsg_len + std::mem::size_of::<usize>() - 1)
                    & !(std::mem::size_of::<usize>() - 1);
                if aligned_len == 0 {
                    break;
                }
                offset += aligned_len;
            }
        }

        if gateway_ip.is_empty() {
            return CheckOutput::pass("Error queue contained no IPv4 first-hop address");
        }

        let is_suspicious = gateway_ip.starts_with("10.8.")
            || gateway_ip.starts_with("10.0.")
            || gateway_ip.starts_with("172.16.")
            || gateway_ip == "127.0.0.1";

        if is_suspicious {
            CheckOutput::fail(format!(
                "TTL=1 UDP first hop {gateway_ip} matched a VPN-associated address pattern; private addresses can also belong to ordinary networks"
            ))
        } else {
            CheckOutput::pass(format!(
                "TTL=1 UDP first hop {gateway_ip} did not match the tested address patterns"
            ))
        }
    }
}

#[inline(always)]
fn read_cntvct() -> u64 {
    #[cfg(target_arch = "aarch64")]
    let val: u64;
    #[cfg(target_arch = "aarch64")]
    unsafe {
        std::arch::asm!("mrs {}, cntvct_el0", out(reg) val, options(nomem, nostack, preserves_flags));
    }
    #[cfg(not(target_arch = "aarch64"))]
    let val = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64;
    val
}

#[uniffi::export]
pub fn check_arm_timing() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_NONBLOCK, 0);
        if fd < 0 {
            return CheckOutput::fail(format!(
                "UDP timing socket creation failed: errno {}",
                last_os_errno()
            ));
        }

        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808; // 8.8.8.8

        let payload = [0u8; 32];
        let iterations = 100;

        for _ in 0..iterations {
            let _ = read_cntvct();
            libc::sendto(
                fd,
                payload.as_ptr().cast(),
                payload.len(),
                0,
                std::ptr::from_ref(&dest).cast(),
                std::mem::size_of_val(&dest) as libc::socklen_t,
            );
            let _ = read_cntvct();
        }

        libc::close(fd);

        // Timing-only probe — informational, not a pass/fail signal on its own.
        CheckOutput::pass(
            "UDP timing probe ran 100 iterations; this implementation does not calculate or classify timings",
        )
    }
}

#[uniffi::export]
pub fn check_udp_queue_pressure() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_NONBLOCK, 0);
        if fd < 0 {
            return CheckOutput::fail(format!(
                "nonblocking UDP queue socket creation failed: errno {}",
                last_os_errno()
            ));
        }

        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808; // 8.8.8.8

        let payload = [0u8; 32];
        let mut successful_sends = 0;
        const ITERATIONS: usize = 1000;
        for _ in 0..ITERATIONS {
            if libc::sendto(
                fd,
                payload.as_ptr().cast(),
                payload.len(),
                0,
                std::ptr::from_ref(&dest).cast(),
                std::mem::size_of_val(&dest) as libc::socklen_t,
            ) >= 0
            {
                successful_sends += 1;
            }
        }
        libc::close(fd);

        // The udp_sendmsg hook applies queue pressure to non-blocking UDP
        // sockets. A nearly unbounded send queue exposes the VPN path.
        if successful_sends >= 980 {
            CheckOutput::fail(format!(
                "VPN detected: {successful_sends}/{ITERATIONS} sends succeeded"
            ))
        } else {
            CheckOutput::pass(format!(
                "not detected: {successful_sends}/{ITERATIONS} sends succeeded"
            ))
        }
    }
}

#[repr(C)]
struct sock_extended_err {
    ee_errno: u32,
    ee_origin: u8,
    ee_type: u8,
    ee_code: u8,
    ee_pad: u8,
    ee_info: u32,
    ee_data: u32,
}

fn find_active_physical_ip_and_mask() -> Option<(u32, u32)> {
    unsafe {
        let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut addrs) == 0 {
            let mut ifa = addrs;
            while !ifa.is_null() {
                let entry = &*ifa;
                if !entry.ifa_name.is_null() && !entry.ifa_addr.is_null() {
                    let name = cstr_to_str(entry.ifa_name);
                    let is_up = (entry.ifa_flags as u32 & libc::IFF_UP as u32) != 0;
                    let is_loopback = (entry.ifa_flags as u32 & libc::IFF_LOOPBACK as u32) != 0;
                    let is_vpn =
                        is_vpn_iface(&name) || name.starts_with("tun") || name.starts_with("ppp");

                    if is_up
                        && !is_loopback
                        && !is_vpn
                        && (*entry.ifa_addr).sa_family == libc::AF_INET as libc::sa_family_t
                    {
                        let sin = &*(entry.ifa_addr as *const libc::sockaddr_in);
                        let ip = u32::from_be(sin.sin_addr.s_addr);
                        let mask = if !entry.ifa_netmask.is_null() {
                            let sin_mask = &*(entry.ifa_netmask as *const libc::sockaddr_in);
                            u32::from_be(sin_mask.sin_addr.s_addr)
                        } else {
                            0xFFFFFF00
                        };
                        libc::freeifaddrs(addrs);
                        return Some((ip, mask));
                    }
                }
                ifa = entry.ifa_next;
            }
            libc::freeifaddrs(addrs);
        }
    }
    None
}

#[allow(clippy::unnecessary_cast)]
fn get_ipv6_recverr(msg: &libc::msghdr) -> Option<u32> {
    unsafe {
        if msg.msg_control.is_null()
            || msg.msg_controllen < std::mem::size_of::<libc::cmsghdr>() as _
        {
            return None;
        }
        let mut cmsg = msg.msg_control as *const libc::cmsghdr;
        let control_end = (msg.msg_control as usize).checked_add(msg.msg_controllen as usize)?;
        while !cmsg.is_null()
            && (cmsg as usize).checked_add(std::mem::size_of::<libc::cmsghdr>())? <= control_end
        {
            let entry = &*cmsg;
            if entry.cmsg_level == libc::IPPROTO_IPV6 && entry.cmsg_type == 25 {
                // IPV6_RECVERR is 25
                let data_ptr = (cmsg as usize + cmsg_align(std::mem::size_of::<libc::cmsghdr>()))
                    as *const sock_extended_err;
                if (data_ptr as usize).checked_add(std::mem::size_of::<sock_extended_err>())?
                    <= control_end
                {
                    return Some((*data_ptr).ee_errno);
                }
            }
            let next_ptr = cmsg as usize + cmsg_align(entry.cmsg_len as usize);
            if next_ptr == cmsg as usize || next_ptr >= control_end {
                break;
            }
            cmsg = next_ptr as *const libc::cmsghdr;
        }
    }
    None
}

fn cmsg_align(len: usize) -> usize {
    let align = std::mem::size_of::<usize>();
    (len + align - 1) & !(align - 1)
}

#[uniffi::export]
pub fn check_timestamping_hw() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            let err = last_os_errno();
            return if err == libc::ECONNREFUSED {
                CheckOutput::network_blocked("no network access")
            } else {
                CheckOutput::fail(format!(
                    "SO_TIMESTAMPING UDP socket creation failed: errno {err}"
                ))
            };
        }

        // Request hardware + software TX timestamps
        let ts_flags: u32 = SOF_TIMESTAMPING_TX_HARDWARE
            | SOF_TIMESTAMPING_TX_SOFTWARE
            | SOF_TIMESTAMPING_RAW_HARDWARE
            | SOF_TIMESTAMPING_OPT_TSONLY;

        if libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            SO_TIMESTAMPING,
            std::ptr::from_ref(&ts_flags).cast(),
            std::mem::size_of_val(&ts_flags) as libc::socklen_t,
        ) < 0
        {
            libc::close(fd);
            return CheckOutput::pass(
                "SO_TIMESTAMPING could not be enabled; no timestamps were measured",
            );
        }

        // Read back flags — kmod strips HW bits before the kernel sets sk_tsflags
        let mut actual_flags: u32 = 0;
        let mut optlen = std::mem::size_of_val(&actual_flags) as libc::socklen_t;
        if libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            SO_TIMESTAMPING,
            std::ptr::from_mut(&mut actual_flags).cast(),
            &mut optlen,
        ) < 0
        {
            libc::close(fd);
            return CheckOutput::pass(
                "SO_TIMESTAMPING flags could not be read back; no timestamps were measured",
            );
        }

        let hw_bits = SOF_TIMESTAMPING_TX_HARDWARE | SOF_TIMESTAMPING_RAW_HARDWARE;
        if (actual_flags & hw_bits) == 0 {
            // kmod stripped hardware bits before the kernel could store them
            libc::close(fd);
            return CheckOutput::pass(
                "SO_TIMESTAMPING readback contained no hardware timestamp request bits",
            );
        }

        // Hardware bits survived — send a packet and check actual timestamps
        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808u32.to_be();

        if libc::connect(
            fd,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        ) < 0
        {
            libc::close(fd);
            return CheckOutput::pass("UDP connect failed; no transmit timestamp was measured");
        }

        let data = [0u8; 1];
        if libc::send(fd, data.as_ptr().cast(), 1, 0) < 0 {
            libc::close(fd);
            return CheckOutput::pass("UDP send failed; no transmit timestamp was measured");
        }

        // Wait up to 150 ms for the TX timestamp via MSG_ERRQUEUE
        let tv = libc::timeval {
            tv_sec: 0,
            tv_usec: 150_000,
        };
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            std::ptr::from_ref(&tv).cast(),
            std::mem::size_of_val(&tv) as libc::socklen_t,
        );

        let mut ctrl_buf = [0u8; 256];
        let mut data_buf = [0u8; 16];
        let mut iov = libc::iovec {
            iov_base: data_buf.as_mut_ptr().cast(),
            iov_len: data_buf.len(),
        };
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = ctrl_buf.as_mut_ptr().cast();
        msg.msg_controllen = ctrl_buf.len();

        let recv_ret = libc::recvmsg(fd, &mut msg, libc::MSG_ERRQUEUE);
        libc::close(fd);

        if recv_ret < 0 {
            return CheckOutput::pass("No transmit timestamp could be read from the error queue");
        }

        // Parse cmsghdr for SCM_TIMESTAMPING
        let mut hw_sec: i64 = 0;
        let mut hw_nsec: i64 = 0;
        let mut sw_sec: i64 = 0;
        let mut sw_nsec: i64 = 0;
        let mut found = false;

        let mut cmsg_ptr = libc::CMSG_FIRSTHDR(&msg as *const libc::msghdr);
        while !cmsg_ptr.is_null() {
            let cmsg = &*cmsg_ptr;
            if cmsg.cmsg_level == libc::SOL_SOCKET && cmsg.cmsg_type == SCM_TIMESTAMPING {
                let ts = &*(libc::CMSG_DATA(cmsg_ptr) as *const ScmTimestamping);
                sw_sec = ts.ts[0][0];
                sw_nsec = ts.ts[0][1];
                hw_sec = ts.ts[2][0];
                hw_nsec = ts.ts[2][1];
                found = true;
                break;
            }
            cmsg_ptr = libc::CMSG_NXTHDR(&msg as *const libc::msghdr, cmsg_ptr);
        }

        if !found {
            return CheckOutput::pass("The error queue contained no SCM_TIMESTAMPING record");
        }

        let has_hw = hw_sec != 0 || hw_nsec != 0;
        let has_sw = sw_sec != 0 || sw_nsec != 0;

        if has_hw {
            CheckOutput::pass(format!(
                "SO_TIMESTAMPING flags=0x{actual_flags:x}; hardware timestamp present={has_hw}, software timestamp present={has_sw}"
            ))
        } else if has_sw {
            CheckOutput::fail(format!(
                "SO_TIMESTAMPING flags=0x{actual_flags:x}; software timestamp present, hardware timestamp absent"
            ))
        } else {
            CheckOutput::pass(format!(
                "SO_TIMESTAMPING flags=0x{actual_flags:x}; hardware timestamp present={has_hw}, software timestamp present={has_sw}"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_ipv6_link_local_bruteforce() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let mut active_indices: Vec<u32> = Vec::new();
        let mut named_vpn: Vec<String> = Vec::new();
        // Indices that are anonymous OR are named VPN interfaces (tun, ppp, etc.).
        let mut probably_tunnel_indices: Vec<u32> = Vec::new();

        // Pass 1: blind bind probe — discover active interface indices without enumerating them.
        // A fresh socket per iteration avoids the "already bound" problem and keeps each probe
        // independent.  ENODEV means no interface at this index; any other outcome (EADDRNOTAVAIL,
        // EACCES, EPERM, or success) means the kernel acknowledges the interface exists.
        for i in 1u32..=64 {
            let sock = libc::socket(libc::AF_INET6, libc::SOCK_DGRAM, 0);
            if sock < 0 {
                continue;
            }
            let mut addr: libc::sockaddr_in6 = std::mem::zeroed();
            addr.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            addr.sin6_port = 0u16.to_be();
            addr.sin6_addr.s6_addr = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
            addr.sin6_scope_id = i;
            let ret = libc::bind(
                sock,
                std::ptr::from_ref(&addr).cast(),
                std::mem::size_of_val(&addr) as libc::socklen_t,
            );
            let err_no = if ret < 0 { last_os_errno() } else { 0 };
            libc::close(sock);

            if ret < 0 && err_no == libc::ENODEV {
                continue;
            }
            active_indices.push(i);

            // Step 1a: if_indextoname (bionic reads /sys/class/net; kmod may block this path).
            let mut ifname_buf = [0u8; libc::IF_NAMESIZE];
            let ptr = libc::if_indextoname(i, ifname_buf.as_mut_ptr().cast());
            // Step 1b: if if_indextoname failed, try raw SIOCGIFNAME ioctl.
            // bionic reads /sys/class/net; SIOCGIFNAME goes through dev_ioctl() which kmod
            // may not hook even when it hides the sysfs/netlink entry.
            let opt_name: Option<String> = if !ptr.is_null() {
                Some(cstr_to_str(ptr))
            } else {
                let sock_n = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
                if sock_n < 0 {
                    None
                } else {
                    // sizeof(ifreq) = IFNAMSIZ(16) + union(16); ifr_ifindex is at offset 16.
                    let mut ifr = [0u8; 32];
                    ifr[16..20].copy_from_slice(&(i as i32).to_ne_bytes());
                    let r = libc::ioctl(
                        sock_n,
                        libc::SIOCGIFNAME as _,
                        ifr.as_mut_ptr() as *mut libc::c_void,
                    );
                    libc::close(sock_n);
                    if r >= 0 {
                        Some(cstr_to_str(ifr.as_ptr().cast()))
                    } else {
                        None
                    }
                }
            };
            match opt_name.as_deref() {
                Some(name) => {
                    // Step 1c: SIOCGIFHWADDR — hardware type is kernel-controlled and cannot be
                    // faked by renaming.  ARPHRD_NONE (65534) = tun/WireGuard/GRE (no MAC, no L2).
                    // ARPHRD_PPP (512) = PPP tunnel.  Both prove conclusively it is a tunnel.
                    let sock_hw = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
                    let arphrd: Option<u16> = if sock_hw >= 0 {
                        let mut ifr_hw = [0u8; 32];
                        let nb = name.as_bytes();
                        ifr_hw[..nb.len().min(15)].copy_from_slice(&nb[..nb.len().min(15)]);
                        let r = libc::ioctl(
                            sock_hw,
                            libc::SIOCGIFHWADDR as _,
                            ifr_hw.as_mut_ptr() as *mut libc::c_void,
                        );
                        libc::close(sock_hw);
                        if r >= 0 {
                            Some(u16::from_ne_bytes([ifr_hw[16], ifr_hw[17]]))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    // ARPHRD_NONE = 65534, ARPHRD_PPP = 512
                    let is_hw_tunnel = arphrd.is_some_and(|t| t == 65534 || t == 512)
                        && !is_physical_non_vpn(name);
                    let arphrd_note = arphrd.map_or(String::new(), |t| format!(",arphrd={t}"));
                    if is_hw_tunnel || (is_vpn_iface(name) && is_interface_up(name)) {
                        named_vpn.push(format!("idx={i}({name}{arphrd_note})"));
                        probably_tunnel_indices.push(i);
                    }
                }
                None => {
                    // Both if_indextoname and SIOCGIFNAME failed → name truly hidden by kmod.
                    probably_tunnel_indices.push(i);
                }
            }
        }

        // Passes 2-4 operate on the probe pool.  Normally that is probably_tunnel_indices (active
        // indices where if_indextoname returned NULL — name hidden by kmod, or returned a VPN name).
        // If that list is empty the kernel may be intercepting if_indextoname itself; as a fallback
        // probe the 10 indices immediately beyond the highest active one (tun0 always gets the
        // largest ifindex on the device).
        let fallback_indices: Vec<u32> =
            if probably_tunnel_indices.is_empty() && !active_indices.is_empty() {
                let last = *active_indices.last().unwrap();
                ((last + 1)..=(last + 20)).collect()
            } else {
                Vec::new()
            };
        let probe_pool: &[u32] = if !probably_tunnel_indices.is_empty() {
            &probably_tunnel_indices
        } else {
            &fallback_indices
        };

        // Pass 3: NDP Timeout Oracle (3.5 s per candidate, at most 2 anonymous indices).
        // On a physical interface the kernel sends NDP "who has fe80::dead:beef:cafe:1234?" and
        // waits.  After ~3 retransmissions with no reply it posts EHOSTUNREACH to MSG_ERRQUEUE.
        // A tunnel (NOARP + POINTOPOINT) skips NDP entirely: the packet enters the pipe silently,
        // no error is posted, and the error queue stays empty after the wait.
        let mut ndp_tunnel: Vec<u32> = Vec::new();
        let ndp_candidates: Vec<u32> = probe_pool
            .iter()
            .copied()
            .rev() // highest index first — tun0 typically has the largest ifindex
            .collect();
        for idx in ndp_candidates {
            let sock6 = libc::socket(libc::AF_INET6, libc::SOCK_DGRAM, 0);
            if sock6 < 0 {
                continue;
            }
            let val: libc::c_int = 1;
            // IPV6_RECVERR = 25
            libc::setsockopt(
                sock6,
                libc::IPPROTO_IPV6,
                25,
                std::ptr::from_ref(&val).cast(),
                std::mem::size_of_val(&val) as libc::socklen_t,
            );
            let mut dest: libc::sockaddr_in6 = std::mem::zeroed();
            dest.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            dest.sin6_port = 53u16.to_be();
            // "dead" link-local — guaranteed non-existent, so NDP never gets a reply
            dest.sin6_addr.s6_addr = [
                0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0xde, 0xad, 0xbe, 0xef, 0xca, 0xfe, 0x12, 0x34,
            ];
            dest.sin6_scope_id = idx;
            let send_ret = libc::sendto(
                sock6,
                b"ping".as_ptr().cast(),
                4,
                0,
                std::ptr::from_ref(&dest).cast(),
                std::mem::size_of_val(&dest) as libc::socklen_t,
            );
            if send_ret < 0 {
                // Synchronous failure (ENODEV, ENETUNREACH, …): no interface or no L3 path.
                // MSG_ERRQUEUE stays empty for a non-async reason — skip to avoid false positive.
                libc::close(sock6);
                continue;
            }
            // Wait for NDP retransmission timeout (3 x default RETRANS_TIMER ≈ 3 s)
            std::thread::sleep(std::time::Duration::from_millis(3500));
            let mut iov_buf = [0u8; 512];
            let mut iov = libc::iovec {
                iov_base: iov_buf.as_mut_ptr().cast(),
                iov_len: iov_buf.len(),
            };
            let mut cmsg_buf = [0u64; 64];
            let mut msg: libc::msghdr = std::mem::zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = cmsg_buf.as_mut_ptr().cast();
            msg.msg_controllen = (cmsg_buf.len() * 8) as _;
            let ret = libc::recvmsg(sock6, &mut msg, libc::MSG_ERRQUEUE | libc::MSG_DONTWAIT);
            libc::close(sock6);

            let is_tunnel = if ret < 0 {
                let e = last_os_errno();
                e == libc::EAGAIN || e == libc::EWOULDBLOCK
            } else {
                // A real NDP timeout on a physical interface yields EHOSTUNREACH.
                // Any other error (like EAGAIN, ENOBUFS, ENETUNREACH, etc. from throttling or routing)
                // means we did not get a real NDP timeout, so it is a tunnel or blocked interface.
                if let Some(err_code) = get_ipv6_recverr(&msg) {
                    err_code != libc::EHOSTUNREACH as u32
                } else {
                    true
                }
            };
            if is_tunnel {
                ndp_tunnel.push(idx);
            }
        }

        // Pass 4: Hardware Qdisc Flood (non-blocking, no sleep).
        // Physical wlan0/rmnet are backed by hardware TX ring buffers (txqueuelen ≈ 1000).
        // Non-blocking sends fill them in < 1 ms; the kernel stalls with ENOBUFS/EAGAIN.
        // tun0 has no radio: the kernel RAM queue absorbs far more sends before back-pressure.
        // Threshold: > 5000 successful sends before any stall → RAM-backed queue → tunnel.
        let flood_buf = [0u8; 64];
        let mut qdisc_tunnel: Vec<u32> = Vec::new();
        for &idx in probe_pool {
            let sock6 = libc::socket(libc::AF_INET6, libc::SOCK_DGRAM, 0);
            if sock6 < 0 {
                continue;
            }
            let flags = libc::fcntl(sock6, libc::F_GETFL, 0);
            libc::fcntl(sock6, libc::F_SETFL, flags | libc::O_NONBLOCK);
            let mut dest: libc::sockaddr_in6 = std::mem::zeroed();
            dest.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            dest.sin6_port = 53u16.to_be();
            dest.sin6_addr.s6_addr = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01];
            dest.sin6_scope_id = idx;
            let mut successful_sends = 0u32;
            for _ in 0..10000u32 {
                let ret = libc::sendto(
                    sock6,
                    flood_buf.as_ptr().cast(),
                    flood_buf.len(),
                    0,
                    std::ptr::from_ref(&dest).cast(),
                    std::mem::size_of_val(&dest) as libc::socklen_t,
                );
                if ret > 0 {
                    successful_sends += 1;
                } else {
                    let e = last_os_errno();
                    if e == libc::ENOBUFS || e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                        break;
                    }
                }
            }
            libc::close(sock6);
            if successful_sends > 5000 {
                qdisc_tunnel.push(idx);
            }
        }

        if !named_vpn.is_empty()
            || !ndp_tunnel.is_empty()
            || !qdisc_tunnel.is_empty()
            || !probably_tunnel_indices.is_empty()
        {
            CheckOutput::fail(format!(
                "VPN detected (named_vpn={:?}, ndp_tunnel={:?}, qdisc_tunnel={:?}, probably_tunnel_indices={:?})",
                named_vpn, ndp_tunnel, qdisc_tunnel, probably_tunnel_indices
            ))
        } else {
            CheckOutput::pass(
                "IPv6 link-local probes found no named, NDP, queue-pressure or candidate tunnel indicators",
            )
        }
    }
}

#[uniffi::export]
pub fn check_uid_route_rules_leak() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    let fd = match open_netlink() {
        Ok(fd) => fd,
        Err(out) => return out,
    };

    unsafe {
        #[repr(C)]
        struct Req {
            nlh: libc::nlmsghdr,
            frh: FibRuleHdr,
        }
        let mut req: Req = std::mem::zeroed();
        req.nlh.nlmsg_len = std::mem::size_of::<Req>() as u32;
        req.nlh.nlmsg_type = libc::RTM_GETRULE;
        req.nlh.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        req.nlh.nlmsg_seq = 1;

        let mut dest_addr: libc::sockaddr_nl = std::mem::zeroed();
        dest_addr.nl_family = libc::AF_NETLINK as u16;
        if libc::sendto(
            fd,
            std::ptr::from_ref(&req).cast(),
            req.nlh.nlmsg_len as usize,
            0,
            std::ptr::from_ref(&dest_addr).cast(),
            std::mem::size_of_val(&dest_addr) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return if is_selinux_denial(&e) {
                CheckOutput::pass("RTM_GETRULE request was denied; UID routing rules were not read")
            } else {
                CheckOutput::fail(format!("RTM_GETRULE request failed: {e}"))
            };
        }

        let mut buf = [0u8; 32768];
        let mut ranges = Vec::new();
        let mut inspected = 0usize;
        let hdr_plus_frh =
            std::mem::size_of::<libc::nlmsghdr>() + std::mem::size_of::<FibRuleHdr>();

        const FRA_UID_RANGE: u16 = 20;

        for _ in 0..MAX_NETLINK_RECV_ITERS {
            let len = netlink_recv(fd, &mut buf);
            if len <= 0 {
                break;
            }
            let cont = parse_netlink_msgs(
                &buf,
                len as usize,
                libc::RTM_NEWRULE,
                |b, offset, msg_len| {
                    inspected += 1;
                    let data_start = offset + hdr_plus_frh;
                    let msg_end = offset + msg_len;

                    let mut has_uid_range = false;
                    let mut uid_start = 0u32;
                    let mut uid_end = 0u32;

                    for_each_rtattr(b, data_start, msg_end, |rta, payload| {
                        if rta.rta_type == FRA_UID_RANGE && payload.len() >= 8 {
                            uid_start = u32::from_ne_bytes(payload[..4].try_into().unwrap());
                            uid_end = u32::from_ne_bytes(payload[4..8].try_into().unwrap());
                            has_uid_range = true;
                        }
                    });

                    if has_uid_range
                        && (uid_start >= 10000 || uid_end >= 10000)
                        && uid_end != u32::MAX
                        && (uid_end - uid_start > 0)
                    {
                        ranges.push((uid_start, uid_end));
                    }
                },
            );
            if !cont {
                break;
            }
        }
        libc::close(fd);

        if ranges.is_empty() {
            CheckOutput::pass(format!(
                "RTM_GETRULE: inspected {inspected} rules; no UID range matched the application-range heuristic"
            ))
        } else {
            CheckOutput::fail(format!(
                "RTM_GETRULE: inspected {inspected} rules; application UID ranges: {ranges:?}"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_pmtu_cache_poisoning() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return CheckOutput::fail(format!(
                "IP_MTU UDP socket creation failed: errno {}",
                last_os_errno()
            ));
        }

        let mut dest: libc::sockaddr_in = std::mem::zeroed();
        dest.sin_family = libc::AF_INET as libc::sa_family_t;
        dest.sin_port = 53u16.to_be();
        dest.sin_addr.s_addr = 0x08080808; // 8.8.8.8

        if libc::connect(
            fd,
            std::ptr::from_ref(&dest).cast(),
            std::mem::size_of_val(&dest) as libc::socklen_t,
        ) < 0
        {
            libc::close(fd);
            return CheckOutput::fail(
                "IP_MTU UDP connect to 8.8.8.8:53 failed; route MTU was not read",
            );
        }

        let mut mtu: libc::c_int = 0;
        let mut len = std::mem::size_of_val(&mtu) as libc::socklen_t;

        let ret = libc::getsockopt(
            fd,
            libc::IPPROTO_IP,
            14, // IP_MTU
            std::ptr::from_mut(&mut mtu).cast(),
            &mut len,
        );

        libc::close(fd);

        if ret < 0 {
            return CheckOutput::fail("getsockopt(IP_MTU) failed; route MTU was not read");
        }

        if mtu > 0 && mtu < 1380 {
            CheckOutput::fail(format!(
                "IP_MTU={mtu} bytes, below the 1380-byte threshold; this can also reflect a genuinely small network MTU"
            ))
        } else {
            CheckOutput::pass(format!(
                "IP_MTU={mtu} bytes; threshold 1380 (0 means unavailable)"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_underlay_port_conflict() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    unsafe {
        let ip = match find_active_physical_ip_and_mask() {
            Some((ip, _)) => ip,
            None => {
                return CheckOutput::pass(
                    "No active physical IPv4 address was available; UDP port bind checks were not run",
                );
            }
        };

        let ports: [u16; 5] = [500, 4500, 1194, 1701, 51820];
        let mut conflicts = Vec::new();

        for &port in &ports {
            let sock = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
            if sock < 0 {
                continue;
            }

            let mut addr: libc::sockaddr_in = std::mem::zeroed();
            addr.sin_family = libc::AF_INET as libc::sa_family_t;
            addr.sin_port = port.to_be();
            addr.sin_addr.s_addr = ip.to_be();

            let ret = libc::bind(
                sock,
                std::ptr::from_ref(&addr).cast(),
                std::mem::size_of_val(&addr) as libc::socklen_t,
            );

            if ret < 0 {
                let err_no = last_os_errno();
                if err_no == libc::EADDRINUSE {
                    conflicts.push(port);
                }
            }
            libc::close(sock);
        }

        if !conflicts.is_empty() {
            CheckOutput::fail(format!(
                "Physical IPv4 UDP bind returned EADDRINUSE for ports {conflicts:?}; another application may also own them"
            ))
        } else {
            CheckOutput::pass(format!(
                "No EADDRINUSE on physical IPv4 UDP ports {ports:?}; other socket and bind errors are not classified"
            ))
        }
    }
}

#[uniffi::export]
pub fn check_rtm_getlink_trim_oracle() -> CheckOutput {
    if check_anti_debug() {
        return CheckOutput::pass("unable to run check".to_string());
    }
    let existing = probe_active_ifindexes();
    if existing.is_empty() {
        return CheckOutput::pass(
            "IPv6 index probing found no candidate interfaces; RTM_GETLINK comparison was not run",
        );
    }

    let visible = match visible_ifindexes_from_getlink() {
        Ok(v) => v,
        Err(out) => return out,
    };

    let hidden = existing.iter().any(|idx| !visible.contains(idx));

    if hidden {
        CheckOutput::fail(format!(
            "IPv6 bind probe candidates {existing:?}; RTM_GETLINK visible indices {visible:?}; at least one candidate was absent from the dump"
        ))
    } else {
        CheckOutput::pass(format!(
            "All IPv6 bind probe candidates {existing:?} appeared in RTM_GETLINK indices {visible:?}"
        ))
    }
}

// Local interface-index probes adapted from VPN Table Probe.
mod interface_probes {
    use super::CheckOutput;
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    const ABSENT: u32 = i32::MAX as u32;

    fn errno() -> i32 {
        std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EIO)
    }

    fn socket_probe(kind: u32, index: u32) -> i32 {
        let family = if kind == 0 || kind == 2 {
            libc::AF_INET
        } else {
            libc::AF_INET6
        };
        let fd = unsafe { libc::socket(family, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return errno();
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let value = match kind {
            0 => {
                let mut bytes = vec![0u8; 12];
                bytes[8..12].copy_from_slice(&index.to_ne_bytes());
                bytes
            }
            2 | 3 => index.to_be_bytes().to_vec(),
            _ => index.to_ne_bytes().to_vec(),
        };
        let result = if kind == 5 {
            let mut addr: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
            addr.sin6_family = libc::AF_INET6 as _;
            addr.sin6_scope_id = index;
            addr.sin6_addr.s6_addr = [0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
            unsafe {
                libc::bind(
                    fd.as_raw_fd(),
                    (&addr as *const libc::sockaddr_in6).cast(),
                    std::mem::size_of_val(&addr) as _,
                )
            }
        } else {
            let (level, option) = match kind {
                0 => (libc::IPPROTO_IP, libc::IP_MULTICAST_IF),
                1 => (libc::IPPROTO_IPV6, libc::IPV6_MULTICAST_IF),
                2 => (libc::IPPROTO_IP, 50),
                3 => (libc::IPPROTO_IPV6, 76),
                4 => (libc::SOL_SOCKET, 62),
                _ => return libc::EINVAL,
            };
            unsafe {
                libc::setsockopt(
                    fd.as_raw_fd(),
                    level,
                    option,
                    value.as_ptr().cast(),
                    value.len() as _,
                )
            }
        };
        if result == 0 { 0 } else { errno() }
    }

    pub(super) fn check(kind: u32) -> CheckOutput {
        if (6..=17).contains(&kind) {
            return check_point(kind);
        }
        if (18..=23).contains(&kind) {
            return check_dump(kind);
        }
        if (25..=27).contains(&kind) {
            return check_socket_comparison(kind);
        }
        if (28..=33).contains(&kind) {
            return check_alias(kind);
        }
        if (34..=36).contains(&kind) {
            return check_route_variant(kind);
        }
        if (37..=45).contains(&kind) {
            return check_index(kind);
        }
        if kind == 46 {
            return check_ethtool();
        }
        if kind > 5 {
            return CheckOutput::network_blocked("Unknown probe");
        }
        let lo = unsafe { libc::if_nametoindex(CString::new("lo").unwrap().as_ptr()) };
        let expected = if kind == 0 || kind == 2 || kind == 3 {
            libc::EADDRNOTAVAIL
        } else {
            libc::ENODEV
        };
        let (control, absent) = (socket_probe(kind, lo), socket_probe(kind, ABSENT));
        if lo == 0 || control != 0 || absent != expected {
            return CheckOutput::network_blocked(format!(
                "Control unavailable: lo={control}, absent={absent}"
            ));
        }
        let mut hits = Vec::new();
        let mut count = 0;
        let mut unexpected = 0;
        for index in 1..=128 {
            let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
            if !unsafe { libc::if_indextoname(index, name.as_mut_ptr()) }.is_null() {
                continue;
            }
            count += 1;
            let a = socket_probe(kind, index);
            let b = socket_probe(kind, index);
            if a == 0 && b == 0 {
                hits.push(index);
            } else if a != expected || b != expected {
                unexpected += 1;
            }
        }
        if !hits.is_empty() {
            CheckOutput::fail(format!(
                "Unnamed interface indices accepted twice: {hits:?}; checked={count}, ambiguous={unexpected}. Network state may have changed; these indices are not necessarily VPN interfaces."
            ))
        } else if unexpected > 0 {
            CheckOutput::network_blocked(format!(
                "Inconclusive: checked={count}, ambiguous={unexpected}"
            ))
        } else {
            CheckOutput::pass(format!(
                "No unnamed interface indices accepted; checked={count}, controls passed"
            ))
        }
    }

    fn attr(payload: &mut Vec<u8>, kind: u16, data: &[u8]) {
        let len = (4 + data.len()) as u16;
        payload.extend_from_slice(&len.to_ne_bytes());
        payload.extend_from_slice(&kind.to_ne_bytes());
        payload.extend_from_slice(data);
        while payload.len() % 4 != 0 {
            payload.push(0);
        }
    }

    /// Returns the kernel errno, or zero for a validated point reply.
    fn point_probe(kind: u32, index: u32) -> i32 {
        let mut payload;
        let typ;
        let expected;
        match kind {
            6 => {
                typ = 94;
                expected = 92;
                payload = vec![0; 12];
                payload[4..8].copy_from_slice(&index.to_ne_bytes());
                payload[8..12].copy_from_slice(&1u32.to_ne_bytes());
            }
            7 | 8 => {
                typ = 82;
                expected = 80;
                payload = vec![
                    if kind == 7 {
                        libc::AF_INET as u8
                    } else {
                        libc::AF_INET6 as u8
                    },
                    0,
                    0,
                    0,
                ];
                attr(&mut payload, 1, &index.to_ne_bytes());
            }
            9 => {
                typ = 74;
                expected = 72;
                payload = vec![libc::AF_INET6 as u8, 0, 128, 0];
                payload.extend_from_slice(&index.to_ne_bytes());
                payload.extend_from_slice(&0u32.to_ne_bytes());
                let mut dst = [0; 16];
                dst[15] = 1;
                attr(&mut payload, 1, &dst);
            }
            10 => {
                typ = 22;
                expected = 20;
                payload = vec![libc::AF_INET6 as u8, 0, 0, 0];
                payload.extend_from_slice(&index.to_ne_bytes());
                let mut dst = [0; 16];
                dst[15] = 1;
                attr(&mut payload, 1, &dst);
            }
            11..=14 => {
                typ = 26;
                expected = 24;
                let ipv6 = kind == 12 || kind == 14;
                payload = vec![
                    if ipv6 {
                        libc::AF_INET6 as u8
                    } else {
                        libc::AF_INET as u8
                    },
                    if ipv6 { 128 } else { 32 },
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ];
                let mut dst = if ipv6 {
                    vec![0; 16]
                } else {
                    vec![127, 0, 0, 1]
                };
                if ipv6 {
                    dst[15] = 1;
                }
                attr(&mut payload, 1, &dst);
                attr(
                    &mut payload,
                    if kind <= 12 { 3 } else { 4 },
                    &index.to_ne_bytes(),
                );
            }
            15..=17 => {
                typ = match kind {
                    15 => 38,
                    16 => 42,
                    _ => 46,
                };
                expected = typ - 2;
                payload = vec![0; 20];
                payload[4..8].copy_from_slice(&index.to_ne_bytes());
                let handle: u32 = if kind == 15 { 0xdead0000 } else { 0xdead0001 };
                payload[8..12].copy_from_slice(&handle.to_ne_bytes());
                if kind != 15 {
                    payload[12..16].copy_from_slice(&0xdead0000u32.to_ne_bytes());
                    payload[16..20].copy_from_slice(&0x12340000u32.to_ne_bytes());
                }
            }
            _ => return libc::EINVAL,
        }
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                libc::NETLINK_ROUTE,
            )
        };
        if fd < 0 {
            return errno();
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let timeout = libc::timeval {
            tv_sec: 1,
            tv_usec: 0,
        };
        unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                (&timeout as *const libc::timeval).cast(),
                std::mem::size_of_val(&timeout) as _,
            );
        }
        let mut request = Vec::new();
        request.extend_from_slice(&((16 + payload.len()) as u32).to_ne_bytes());
        request.extend_from_slice(&(typ as u16).to_ne_bytes());
        request.extend_from_slice(&(if kind >= 15 { 5u16 } else { 1u16 }).to_ne_bytes());
        request.extend_from_slice(&8375u32.to_ne_bytes());
        request.extend_from_slice(&0u32.to_ne_bytes());
        request.extend_from_slice(&payload);
        if unsafe { libc::send(fd.as_raw_fd(), request.as_ptr().cast(), request.len(), 0) } < 0 {
            return errno();
        }
        let mut reply = [0u8; 8192];
        let len = unsafe {
            libc::recv(
                fd.as_raw_fd(),
                reply.as_mut_ptr().cast(),
                reply.len(),
                libc::MSG_TRUNC,
            )
        };
        if len < 0 {
            return errno();
        }
        if len as usize > reply.len() || len < 16 {
            return libc::EPROTO;
        }
        let mut offset = 0;
        while offset + 16 <= len as usize {
            let n = u32::from_ne_bytes(reply[offset..offset + 4].try_into().unwrap()) as usize;
            if n < 16 || offset + n > len as usize {
                return libc::EPROTO;
            }
            let ty = u16::from_ne_bytes(reply[offset + 4..offset + 6].try_into().unwrap());
            let seq = u32::from_ne_bytes(reply[offset + 8..offset + 12].try_into().unwrap());
            if seq == 8375 {
                if ty == 2 && n >= 20 {
                    let error =
                        i32::from_ne_bytes(reply[offset + 16..offset + 20].try_into().unwrap());
                    return if error < 0 { -error } else { libc::EPROTO };
                }
                if ty == expected {
                    let body = &reply[offset + 16..offset + n];
                    let valid = match kind {
                        6 => body.len() >= 12 && read_u32(body, 4) == Some(index),
                        7 | 8 => {
                            body.len() >= 4
                                && attributes(&body[4..]).ok().is_some_and(|attrs| {
                                    attrs
                                        .iter()
                                        .any(|(k, v)| *k == 1 && read_u32(v, 0) == Some(index))
                                })
                        }
                        9 => body.len() >= 12 && read_u32(body, 4) == Some(index),
                        10 => body.len() >= 8,
                        11..=14 => body.len() >= 12,
                        15..=17 => body.len() >= 20,
                        _ => false,
                    };
                    return if valid { 0 } else { libc::EPROTO };
                }
            }
            offset += (n + 3) & !3;
        }
        libc::EPROTO
    }

    fn check_point(kind: u32) -> CheckOutput {
        let lo = unsafe { libc::if_nametoindex(CString::new("lo").unwrap().as_ptr()) };
        let control = point_probe(kind, lo);
        let absent = point_probe(kind, ABSENT);
        let usable = match kind {
            6 => control == 0 && absent == libc::ENODEV,
            7..=9 => control == 0 && absent == libc::EINVAL,
            10 => control == 0 && absent == 0,
            11..=14 => {
                absent != 0 && absent != libc::EACCES && absent != libc::EPERM && control != absent
            }
            15 => control == libc::ENOENT && absent == libc::ENODEV,
            16 | 17 => {
                [libc::ENOENT, libc::EINVAL, libc::EOPNOTSUPP].contains(&control)
                    && absent == libc::ENODEV
            }
            _ => false,
        };
        if lo == 0 || !usable {
            return CheckOutput::network_blocked(format!(
                "Control unavailable: lo={control}, absent={absent}"
            ));
        }
        // GETADDR's absent-index result is success on some kernels. Verify that a
        // visible non-loopback interface provides the expected distinct result.
        if kind == 10
            && !(1..=128).any(|i| {
                let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
                i != lo
                    && !unsafe { libc::if_indextoname(i, name.as_mut_ptr()) }.is_null()
                    && point_probe(kind, i) == libc::EADDRNOTAVAIL
            })
        {
            return CheckOutput::network_blocked(
                "No visible interface available for GETADDR control",
            );
        }
        let mut hits = Vec::new();
        let mut count = 0;
        let mut unexpected = 0;
        for index in 1..=128 {
            let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
            if !unsafe { libc::if_indextoname(index, name.as_mut_ptr()) }.is_null() {
                continue;
            }
            count += 1;
            let a = point_probe(kind, index);
            let b = point_probe(kind, index);
            let hit = match kind {
                6..=9 => a == 0 && b == 0,
                10 => a == libc::EADDRNOTAVAIL && b == a,
                11..=14 => {
                    a == b
                        && a != absent
                        && [0, libc::EINVAL, libc::ENETUNREACH, libc::EHOSTUNREACH].contains(&a)
                }
                15..=17 => a == b && [libc::ENOENT, libc::EINVAL, libc::EOPNOTSUPP].contains(&a),
                _ => false,
            };
            if hit {
                hits.push(index);
            } else if a != absent || b != absent {
                unexpected += 1;
            }
            if [libc::EAGAIN, libc::EPERM, libc::EACCES].contains(&a) {
                break;
            }
        }
        if !hits.is_empty() {
            CheckOutput::fail(format!(
                "Unnamed indices confirmed twice: {hits:?}; checked={count}, ambiguous={unexpected}. Network state may have changed; these indices are not necessarily VPN interfaces."
            ))
        } else if unexpected > 0 {
            CheckOutput::network_blocked(format!(
                "Inconclusive: checked={count}, ambiguous={unexpected}"
            ))
        } else {
            CheckOutput::pass(format!(
                "No unnamed indices confirmed; checked={count}, controls passed"
            ))
        }
    }

    fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
        Some(u32::from_ne_bytes(
            data.get(offset..offset + 4)?.try_into().ok()?,
        ))
    }

    fn attributes(mut data: &[u8]) -> Result<Vec<(u16, &[u8])>, i32> {
        let mut out = Vec::new();
        while !data.is_empty() {
            if data.len() < 4 {
                return Err(libc::EPROTO);
            }
            let len = u16::from_ne_bytes([data[0], data[1]]) as usize;
            if len < 4 || len > data.len() || (len + 3) & !3 > data.len() {
                return Err(libc::EPROTO);
            }
            let kind = u16::from_ne_bytes([data[2], data[3]]) & 0x3fff;
            out.push((kind, &data[4..len]));
            data = &data[(len + 3) & !3..];
        }
        Ok(out)
    }

    fn dump_request(typ: u16, payload: &[u8], expected: u16) -> Result<Vec<Vec<u8>>, i32> {
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                libc::NETLINK_ROUTE,
            )
        };
        if fd < 0 {
            return Err(errno());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let timeout = libc::timeval {
            tv_sec: 2,
            tv_usec: 0,
        };
        unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                (&timeout as *const libc::timeval).cast(),
                std::mem::size_of_val(&timeout) as _,
            );
        }
        let mut request = Vec::new();
        request.extend_from_slice(&((16 + payload.len()) as u32).to_ne_bytes());
        request.extend_from_slice(&typ.to_ne_bytes());
        request.extend_from_slice(&0x301u16.to_ne_bytes());
        request.extend_from_slice(&9371u32.to_ne_bytes());
        request.extend_from_slice(&0u32.to_ne_bytes());
        request.extend_from_slice(payload);
        if unsafe { libc::send(fd.as_raw_fd(), request.as_ptr().cast(), request.len(), 0) } < 0 {
            return Err(errno());
        }
        let mut records = Vec::new();
        for _ in 0..64 {
            let mut buf = [0u8; 32768];
            let n = unsafe {
                libc::recv(
                    fd.as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    libc::MSG_TRUNC,
                )
            };
            if n < 0 {
                return Err(errno());
            }
            if n == 0 || n as usize > buf.len() {
                return Err(libc::EMSGSIZE);
            }
            let mut offset = 0;
            while offset < n as usize {
                if offset + 16 > n as usize {
                    return Err(libc::EPROTO);
                }
                let size = read_u32(&buf, offset).ok_or(libc::EPROTO)? as usize;
                if size < 16 || offset + size > n as usize {
                    return Err(libc::EPROTO);
                }
                let ty = u16::from_ne_bytes(buf[offset + 4..offset + 6].try_into().unwrap());
                let flags = u16::from_ne_bytes(buf[offset + 6..offset + 8].try_into().unwrap());
                if read_u32(&buf, offset + 8) == Some(9371) {
                    let body = &buf[offset + 16..offset + size];
                    if ty == 3 {
                        if flags & 0x10 != 0 {
                            return Err(libc::EINTR);
                        }
                        if body.len() >= 4 {
                            let error = i32::from_ne_bytes(body[..4].try_into().unwrap());
                            if error < 0 {
                                return Err(-error);
                            }
                        }
                        return Ok(records);
                    }
                    if ty == 2 {
                        let error = read_u32(body, 0).ok_or(libc::EPROTO)? as i32;
                        return Err(if error < 0 { -error } else { libc::EPROTO });
                    }
                    if ty == expected {
                        records.push(body.to_vec());
                    }
                }
                offset += (size + 3) & !3;
            }
        }
        Err(libc::ETIMEDOUT)
    }

    fn visible(index: u32) -> bool {
        let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
        !unsafe { libc::if_indextoname(index, name.as_mut_ptr()) }.is_null()
    }

    fn check_dump(kind: u32) -> CheckOutput {
        let (typ, expected, payload) = match kind {
            18 => (94, 92, vec![0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]),
            19 | 20 => (
                82,
                80,
                vec![
                    if kind == 19 {
                        libc::AF_INET as u8
                    } else {
                        libc::AF_INET6 as u8
                    },
                    0,
                    0,
                    0,
                ],
            ),
            21 | 22 => (
                if kind == 21 { 58 } else { 62 },
                if kind == 21 { 58 } else { 62 },
                vec![libc::AF_INET6 as u8, 0, 0, 0, 0, 0, 0, 0],
            ),
            23 => (
                34,
                32,
                vec![libc::AF_INET as u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
            _ => return CheckOutput::network_blocked("Unknown dump"),
        };
        let records = match dump_request(typ, &payload, expected) {
            Ok(v) => v,
            Err(e) => {
                return CheckOutput::network_blocked(format!("Netlink dump incomplete: errno={e}"));
            }
        };
        let mut indices = Vec::new();
        for body in &records {
            let index = match kind {
                18 | 21 | 22 => read_u32(body, 4),
                19 | 20 => match body.get(4..).and_then(|b| attributes(b).ok()) {
                    Some(attrs) => attrs
                        .iter()
                        .find_map(|(k, v)| if *k == 1 { read_u32(v, 0) } else { None }),
                    None => return CheckOutput::network_blocked("Malformed netconf reply"),
                },
                23 => {
                    if body.len() < 12 {
                        return CheckOutput::network_blocked("Malformed rule reply");
                    }
                    let attrs = match attributes(&body[12..]) {
                        Ok(a) => a,
                        Err(_) => return CheckOutput::network_blocked("Malformed rule attributes"),
                    };
                    let has_mark = attrs.iter().any(|(k, v)| *k == 10 && v.len() >= 4);
                    let table = attrs
                        .iter()
                        .find_map(|(k, v)| if *k == 15 { read_u32(v, 0) } else { None })
                        .unwrap_or(body[4] as u32);
                    if body[7] == 1 && has_mark && (1001..=1512).contains(&table) {
                        Some(table - 1000)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(i) = index {
                if i > 0 && i < i32::MAX as u32 {
                    indices.push(i);
                }
            }
        }
        if kind == 23 {
            let calibrated = indices.iter().filter(|&&i| visible(i)).count();
            if calibrated == 0 {
                return CheckOutput::network_blocked(
                    "No visible fwmark table confirms the Android table=1000+ifindex convention",
                );
            }
            let lo = unsafe { libc::if_nametoindex(CString::new("lo").unwrap().as_ptr()) };
            if lo == 0 || point_probe(6, lo) != 0 || point_probe(6, ABSENT) != libc::ENODEV {
                return CheckOutput::network_blocked(
                    "RTM_GETSTATS controls unavailable for fwmark confirmation",
                );
            }
            let mut hits = Vec::new();
            let mut ambiguous = 0;
            for i in indices.iter().copied().filter(|&i| !visible(i)) {
                let a = point_probe(6, i);
                let b = point_probe(6, i);
                if a == 0 && b == 0 {
                    hits.push(i);
                } else if a != libc::ENODEV || b != libc::ENODEV {
                    ambiguous += 1;
                }
            }
            return if !hits.is_empty() {
                CheckOutput::fail(format!(
                    "Fwmark tables refer to unnamed indices confirmed by GETSTATS: {hits:?}; calibrated={calibrated}. Network state may have changed."
                ))
            } else if ambiguous > 0 {
                CheckOutput::network_blocked(format!(
                    "Fwmark confirmation incomplete: ambiguous={ambiguous}"
                ))
            } else {
                CheckOutput::pass(format!(
                    "No confirmed hidden fwmark tables; calibrated={calibrated}"
                ))
            };
        }
        if indices.is_empty() {
            return CheckOutput::network_blocked("No indexed entries in netlink dump");
        }
        let hits: Vec<_> = indices.iter().copied().filter(|&i| !visible(i)).collect();
        if hits.is_empty() {
            CheckOutput::pass(format!(
                "All {} indices resolve to visible interfaces",
                indices.len()
            ))
        } else {
            CheckOutput::fail(format!(
                "Dump exposes unnamed indices: {hits:?}; entries={}. Network state may have changed; these indices are not necessarily VPN interfaces.",
                indices.len()
            ))
        }
    }

    fn sticky_index(index: u32) -> i32 {
        let fd = unsafe { libc::socket(libc::AF_INET6, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return errno();
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // cmsghdr followed by in6_pktinfo; align the complete control message.
        let header = std::mem::size_of::<libc::cmsghdr>();
        let align = std::mem::size_of::<usize>();
        let data_len = 20usize;
        let mut words = vec![0usize; (header + data_len + align - 1) / align];
        unsafe {
            let c = words.as_mut_ptr().cast::<libc::cmsghdr>();
            (*c).cmsg_len = (header + data_len) as _;
            (*c).cmsg_level = libc::IPPROTO_IPV6;
            (*c).cmsg_type = libc::IPV6_PKTINFO;
            let data = words.as_mut_ptr().cast::<u8>().add(header);
            std::ptr::copy_nonoverlapping(index.to_ne_bytes().as_ptr(), data.add(16), 4);
        }
        let r = unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::IPPROTO_IPV6,
                6,
                words.as_ptr().cast(),
                (words.len() * align) as _,
            )
        };
        if r == 0 { 0 } else { errno() }
    }

    fn linklocal_bind(index: u32) -> i32 {
        let fd = unsafe { libc::socket(libc::AF_INET6, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return errno();
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut addr: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
        addr.sin6_family = libc::AF_INET6 as _;
        addr.sin6_scope_id = index;
        addr.sin6_addr.s6_addr = [
            0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0xa9, 0x73, 0xef, 0x21, 0x9b, 0x40, 0x17, 0xc3,
        ];
        let r = unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&addr as *const libc::sockaddr_in6).cast(),
                std::mem::size_of_val(&addr) as _,
            )
        };
        if r == 0 { 0 } else { errno() }
    }

    fn check_socket_comparison(kind: u32) -> CheckOutput {
        let lo = unsafe { libc::if_nametoindex(CString::new("lo").unwrap().as_ptr()) };
        let pair = |i| -> (i32, i32) {
            match kind {
                25 => (sticky_index(i), 0),
                26 => (socket_probe(5, i), linklocal_bind(i)),
                27 => (socket_probe(1, i), socket_probe(4, i)),
                _ => (libc::EINVAL, libc::EINVAL),
            }
        };
        let control = pair(lo);
        let absent = pair(ABSENT);
        let valid = match kind {
            25 => control.0 == 0 && absent.0 == libc::ENODEV,
            26 => control == (0, libc::EADDRNOTAVAIL) && absent == (libc::ENODEV, libc::ENODEV),
            27 => control == (0, 0) && absent == (libc::ENODEV, libc::ENODEV),
            _ => false,
        };
        if lo == 0 || !valid {
            return CheckOutput::network_blocked(format!(
                "Control unavailable: lo={control:?}, absent={absent:?}"
            ));
        }
        let mut hits = Vec::new();
        let mut count = 0;
        let mut ambiguous = 0;
        for i in 1..=128 {
            if visible(i) {
                continue;
            }
            count += 1;
            let a = pair(i);
            let b = pair(i);
            let hit = match kind {
                25 => a.0 == 0 && b.0 == 0,
                26 | 27 => a == (0, libc::ENODEV) && b == a,
                _ => false,
            };
            let normal = match kind {
                25 => a == absent && b == absent,
                26 => (a == absent && b == absent) || (a == (0, libc::EADDRNOTAVAIL) && b == a),
                27 => (a == absent && b == absent) || (a == (0, 0) && b == a),
                _ => false,
            };
            if hit {
                hits.push(i);
            } else if !normal {
                ambiguous += 1;
            }
        }
        if !hits.is_empty() {
            CheckOutput::fail(format!(
                "Unnamed indices showed the difference twice: {hits:?}; checked={count}, ambiguous={ambiguous}. Network state may have changed; these indices are not necessarily VPN interfaces."
            ))
        } else if ambiguous > 0 {
            CheckOutput::network_blocked(format!(
                "Inconclusive: checked={count}, ambiguous={ambiguous}"
            ))
        } else {
            CheckOutput::pass(format!(
                "No unnamed indices exposed; checked={count}, controls passed"
            ))
        }
    }

    fn alias_ioctl(fd: i32, name: &str, command: u32) -> (i32, i32) {
        // ifreq has IFNAMSIZ bytes of name followed by a union. 40 bytes is
        // the size of that structure on Android's 64-bit ABI.
        let mut req = [0u64; 5];
        let raw = unsafe { std::slice::from_raw_parts_mut(req.as_mut_ptr().cast::<u8>(), 40) };
        let bytes = name.as_bytes();
        if bytes.len() >= 16 {
            return (libc::EINVAL, 0);
        }
        raw[..bytes.len()].copy_from_slice(bytes);
        let r = unsafe { libc::ioctl(fd, command as _, req.as_mut_ptr()) };
        if r < 0 {
            (errno(), 0)
        } else {
            (0, i32::from_ne_bytes(raw[16..20].try_into().unwrap()))
        }
    }

    fn check_alias(kind: u32) -> CheckOutput {
        let command = match kind {
            28 => 0x8933,
            29 => 0x8921,
            30 => 0x8913,
            31 => 0x8942,
            32 => 0x8927,
            33 => 0x8915,
            _ => return CheckOutput::network_blocked("Unknown ioctl"),
        };
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return CheckOutput::network_blocked(format!("socket errno={}", errno()));
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let q = |name: &str| alias_ioctl(fd.as_raw_fd(), name, command);
        let lo = q("lo");
        let alias = q("lo:0");
        let absent = q("vh_absent0:0");
        let valid = if kind == 33 {
            lo.0 == 0 && alias.0 == libc::EADDRNOTAVAIL && absent.0 == libc::ENODEV
        } else {
            lo.0 == 0 && alias == lo && absent.0 == libc::ENODEV
        };
        if !valid {
            return CheckOutput::network_blocked(format!(
                "Control unavailable: lo={lo:?}, alias={alias:?}, absent={absent:?}"
            ));
        }
        let mut hits = Vec::new();
        let mut ambiguous = 0;
        for name in ["tun0", "tun1", "tun2", "ppp0", "wg0"] {
            let a = q(name);
            let b = q(&format!("{name}:0"));
            let c = q(name);
            let d = q(&format!("{name}:0"));
            let hit = if kind == 33 {
                a.0 == libc::ENODEV
                    && c.0 == libc::ENODEV
                    && b.0 == libc::EADDRNOTAVAIL
                    && d.0 == libc::EADDRNOTAVAIL
            } else {
                a.0 == libc::ENODEV && c.0 == libc::ENODEV && b.0 == 0 && b == d
            };
            if hit {
                hits.push(name);
            } else if a != c || b != d {
                ambiguous += 1;
            }
        }
        if !hits.is_empty() {
            CheckOutput::fail(format!(
                "Alias ioctl exposed interface information: {hits:?}; ambiguous={ambiguous}. Network state may have changed."
            ))
        } else if ambiguous > 0 {
            CheckOutput::network_blocked(format!("Inconclusive: {ambiguous} unstable replies"))
        } else {
            CheckOutput::pass("No alias ioctl discrepancy; controls passed")
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct RouteReply {
        error: i32,
        index: u32,
        kind: u8,
    }

    fn route_queries(dst: &[u8], variant: u32) -> Result<Vec<RouteReply>, i32> {
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                libc::NETLINK_ROUTE,
            )
        };
        if fd < 0 {
            return Err(errno());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let timeout = libc::timeval {
            tv_sec: 2,
            tv_usec: 0,
        };
        unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                (&timeout as *const libc::timeval).cast(),
                std::mem::size_of_val(&timeout) as _,
            );
        }
        let count = if variant == 3 { 2 } else { 1 };
        let mut packet = Vec::new();
        for seq in 0..count {
            let mut body = vec![
                if dst.len() == 4 {
                    libc::AF_INET as u8
                } else {
                    libc::AF_INET6 as u8
                },
                (dst.len() * 8) as u8,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ];
            attr(&mut body, 1, dst);
            if variant == 1 {
                attr(&mut body, 16, &0u32.to_ne_bytes());
            }
            if variant == 2 {
                attr(&mut body, 1, dst);
            }
            packet.extend_from_slice(&((16 + body.len()) as u32).to_ne_bytes());
            packet.extend_from_slice(&26u16.to_ne_bytes());
            packet.extend_from_slice(&1u16.to_ne_bytes());
            packet.extend_from_slice(&(9500u32 + seq).to_ne_bytes());
            packet.extend_from_slice(&0u32.to_ne_bytes());
            packet.extend_from_slice(&body);
        }
        if unsafe { libc::send(fd.as_raw_fd(), packet.as_ptr().cast(), packet.len(), 0) } < 0 {
            return Err(errno());
        }
        let mut results = vec![None; count as usize];
        for _ in 0..4 {
            let mut buf = [0u8; 8192];
            let len = unsafe {
                libc::recv(
                    fd.as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    libc::MSG_TRUNC,
                )
            };
            if len < 0 {
                return Err(errno());
            }
            if len == 0 || len as usize > buf.len() {
                return Err(libc::EMSGSIZE);
            }
            let mut offset = 0;
            while offset < len as usize {
                if offset + 16 > len as usize {
                    return Err(libc::EPROTO);
                }
                let size = read_u32(&buf, offset).ok_or(libc::EPROTO)? as usize;
                if size < 16 || offset + size > len as usize {
                    return Err(libc::EPROTO);
                }
                let typ = u16::from_ne_bytes(buf[offset + 4..offset + 6].try_into().unwrap());
                let seq = read_u32(&buf, offset + 8).ok_or(libc::EPROTO)?;
                let body = &buf[offset + 16..offset + size];
                if seq >= 9500 && seq < 9500 + count {
                    let reply = if typ == 2 {
                        let error = read_u32(body, 0).ok_or(libc::EPROTO)? as i32;
                        if error >= 0 {
                            return Err(libc::EPROTO);
                        }
                        RouteReply {
                            error: -error,
                            index: 0,
                            kind: 0,
                        }
                    } else if typ == 24 && body.len() >= 12 {
                        let attrs = attributes(&body[12..])?;
                        let index = attrs
                            .iter()
                            .find_map(|(k, v)| if *k == 4 { read_u32(v, 0) } else { None })
                            .unwrap_or(0);
                        RouteReply {
                            error: 0,
                            index,
                            kind: body[7],
                        }
                    } else {
                        return Err(libc::EPROTO);
                    };
                    results[(seq - 9500) as usize] = Some(reply);
                }
                offset += (size + 3) & !3;
            }
            if results.iter().all(Option::is_some) {
                return Ok(results.into_iter().map(Option::unwrap).collect());
            }
        }
        Err(libc::ETIMEDOUT)
    }

    fn check_route_variant(kind: u32) -> CheckOutput {
        let variant = kind - 33;
        let ipv6 = [
            0x26, 0x06, 0x47, 0x00, 0x47, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0x11,
        ];
        let mut addresses: Vec<&[u8]> = vec![&[8, 8, 8, 8], &[1, 1, 1, 1]];
        if variant == 1 {
            addresses.push(&ipv6);
        }
        let mut details = Vec::new();
        let mut comparable = 0;
        let mut differences = 0;
        let mut errors = 0;
        for dst in addresses {
            match (route_queries(dst, 0), route_queries(dst, variant)) {
                (Ok(base), Ok(candidate)) => {
                    if base[0].error == 0 || candidate.iter().any(|r| r.error == 0) {
                        comparable += 1;
                    }
                    if candidate.iter().any(|r| *r != base[0]) {
                        differences += 1;
                    }
                    details.push(format!("{dst:?}: {:?} / {:?}", base[0], candidate));
                }
                _ => errors += 1,
            }
        }
        let detail = format!(
            "Local route queries; differences={differences}, comparable={comparable}, errors={errors}. {}. Routing policy and network changes may affect results.",
            details.join("; ")
        );
        if differences > 0 {
            CheckOutput::fail(detail)
        } else if errors > 0 || comparable == 0 {
            CheckOutput::network_blocked(detail)
        } else {
            CheckOutput::pass(detail)
        }
    }

    // These probes use the terminal netlink status as the oracle. An
    // empty or incomplete dump is never treated as a successful response.
    fn indexed_netlink_query(kind: u32, index: u32) -> i32 {
        let strict = (37..=40).contains(&kind) || kind == 44;
        let dump = (37..=40).contains(&kind) || kind == 44;
        let (typ, mut payload) = match kind {
            37..=40 => {
                let mut p = vec![
                    if kind == 38 {
                        libc::AF_INET as u8
                    } else {
                        libc::AF_INET6 as u8
                    },
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ];
                p[4..8].copy_from_slice(&index.to_ne_bytes());
                (
                    match kind {
                        39 => 58,
                        40 => 62,
                        _ => 22,
                    },
                    p,
                )
            }
            41 => {
                let mut p = vec![0; 8];
                p[0] = libc::AF_BRIDGE as u8;
                p[4..8].copy_from_slice(&index.to_ne_bytes());
                (86, p)
            }
            42 => {
                let mut p = vec![0; 12];
                p[4..8].copy_from_slice(&index.to_ne_bytes());
                (94, p)
            }
            43..=45 => {
                let mut p = vec![0; 12];
                p[0] = if kind == 45 {
                    libc::AF_INET as u8
                } else {
                    libc::AF_BRIDGE as u8
                };
                if kind != 44 {
                    p[4..8].copy_from_slice(&index.to_ne_bytes());
                }
                (30, p)
            }
            _ => return libc::EINVAL,
        };
        if kind == 43 {
            attr(&mut payload, 2, &[2, 0, 0, 0, 0, 1]);
        }
        if kind == 44 {
            attr(&mut payload, 9, &index.to_ne_bytes());
        }
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                libc::NETLINK_ROUTE,
            )
        };
        if fd < 0 {
            return errno();
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let timeout = libc::timeval {
            tv_sec: 1,
            tv_usec: 0,
        };
        if unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                (&timeout as *const libc::timeval).cast(),
                std::mem::size_of_val(&timeout) as _,
            )
        } != 0
        {
            return errno();
        }
        if strict {
            let enabled: i32 = 1;
            if unsafe {
                libc::setsockopt(fd.as_raw_fd(), 270, 12, (&enabled as *const i32).cast(), 4)
            } != 0
            {
                return errno();
            }
        }
        let mut req = Vec::new();
        req.extend_from_slice(&((16 + payload.len()) as u32).to_ne_bytes());
        req.extend_from_slice(&(typ as u16).to_ne_bytes());
        req.extend_from_slice(&(if dump { 0x301u16 } else { 1u16 }).to_ne_bytes());
        req.extend_from_slice(&9387u32.to_ne_bytes());
        req.extend_from_slice(&0u32.to_ne_bytes());
        req.extend_from_slice(&payload);
        if unsafe { libc::send(fd.as_raw_fd(), req.as_ptr().cast(), req.len(), 0) } < 0 {
            return errno();
        }
        for _ in 0..64 {
            let mut buf = [0u8; 16384];
            let mut peer: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
            let mut iov = libc::iovec {
                iov_base: buf.as_mut_ptr().cast(),
                iov_len: buf.len(),
            };
            let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
            msg.msg_name = (&mut peer as *mut libc::sockaddr_nl).cast();
            msg.msg_namelen = std::mem::size_of_val(&peer) as _;
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            let len = unsafe { libc::recvmsg(fd.as_raw_fd(), &mut msg, 0) };
            if len < 0 {
                return errno();
            }
            if len == 0 || msg.msg_flags & libc::MSG_TRUNC != 0 || peer.nl_pid != 0 {
                return libc::EPROTO;
            }
            if let Some(result) = indexed_netlink_terminal(&buf[..len as usize], dump, kind) {
                return result;
            }
        }
        libc::ETIMEDOUT
    }

    fn indexed_netlink_terminal(buf: &[u8], dump: bool, kind: u32) -> Option<i32> {
        let mut pos = 0;
        while pos < buf.len() {
            if pos + 16 > buf.len() {
                return Some(libc::EPROTO);
            }
            let size = read_u32(&buf, pos).unwrap() as usize;
            if size < 16 || pos + size > buf.len() {
                return Some(libc::EPROTO);
            }
            let typ = u16::from_ne_bytes(buf[pos + 4..pos + 6].try_into().unwrap());
            let flags = u16::from_ne_bytes(buf[pos + 6..pos + 8].try_into().unwrap());
            if read_u32(&buf, pos + 8) == Some(9387) {
                if flags & 0x10 != 0 {
                    return Some(libc::EINTR);
                }
                let body = &buf[pos + 16..pos + size];
                if typ == 3 {
                    if body.len() < 4 {
                        return Some(libc::EPROTO);
                    }
                    let error = i32::from_ne_bytes(body[..4].try_into().unwrap());
                    return Some(if error <= 0 { -error } else { libc::EPROTO });
                }
                if typ == 2 {
                    if body.len() < 20 {
                        return Some(libc::EPROTO);
                    }
                    let error = i32::from_ne_bytes(body[..4].try_into().unwrap());
                    if error < 0 {
                        return Some(-error);
                    }
                    if error > 0 || !dump {
                        return Some(libc::EPROTO);
                    }
                }
                if kind == 43 && typ == 28 {
                    return Some(0);
                }
            }
            pos += (size + 3) & !3;
            if pos > buf.len() {
                return Some(libc::EPROTO);
            }
        }
        None
    }

    fn check_index(kind: u32) -> CheckOutput {
        let lo = unsafe { libc::if_nametoindex(CString::new("lo").unwrap().as_ptr()) };
        let expected = if (37..=40).contains(&kind) || kind == 44 {
            0
        } else {
            libc::EINVAL
        };
        let a = indexed_netlink_query(kind, lo);
        let b = indexed_netlink_query(kind, lo);
        let c = indexed_netlink_query(kind, ABSENT);
        let d = indexed_netlink_query(kind, ABSENT);
        if lo == 0 || a != expected || b != expected || c != libc::ENODEV || d != libc::ENODEV {
            return CheckOutput::network_blocked(format!(
                "Controls unavailable: lo={a}/{b} (expected {expected}), absent={c}/{d} (expected {})",
                libc::ENODEV
            ));
        }
        let mut hits = Vec::new();
        let mut checked = 0;
        let mut ambiguous = 0;
        for i in 1..=128 {
            if visible(i) {
                continue;
            }
            checked += 1;
            let x = indexed_netlink_query(kind, i);
            let y = indexed_netlink_query(kind, i);
            let found = x == y
                && (x == expected
                    || (kind == 43 && [0, libc::ENOENT, libc::EOPNOTSUPP].contains(&x)));
            if found {
                hits.push(i);
            } else if x != libc::ENODEV || y != libc::ENODEV {
                ambiguous += 1;
            }
            if [libc::EAGAIN, libc::EACCES, libc::EPERM].contains(&x) {
                break;
            }
        }
        if !hits.is_empty() {
            CheckOutput::fail(format!(
                "Unnamed indices confirmed twice: {hits:?}; checked={checked}, ambiguous={ambiguous}. Network state may have changed; these indices do not establish VPN use."
            ))
        } else if ambiguous > 0 {
            CheckOutput::network_blocked(format!(
                "Inconclusive: checked={checked}, ambiguous={ambiguous}"
            ))
        } else {
            CheckOutput::pass(format!(
                "No unnamed indices confirmed; checked={checked}, controls passed"
            ))
        }
    }

    fn generic_exchange(
        fd: i32,
        typ: u16,
        seq: u32,
        payload: &[u8],
        dump: bool,
    ) -> Result<Vec<Vec<u8>>, i32> {
        let mut req = Vec::new();
        req.extend_from_slice(&((16 + payload.len()) as u32).to_ne_bytes());
        req.extend_from_slice(&typ.to_ne_bytes());
        req.extend_from_slice(&(if dump { 0x301u16 } else { 1u16 }).to_ne_bytes());
        req.extend_from_slice(&seq.to_ne_bytes());
        req.extend_from_slice(&0u32.to_ne_bytes());
        req.extend_from_slice(payload);
        if unsafe { libc::send(fd, req.as_ptr().cast(), req.len(), 0) } < 0 {
            return Err(errno());
        }
        let mut result = Vec::new();
        for _ in 0..64 {
            let mut buf = [0u8; 32768];
            let mut peer: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
            let mut iov = libc::iovec {
                iov_base: buf.as_mut_ptr().cast(),
                iov_len: buf.len(),
            };
            let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
            msg.msg_name = (&mut peer as *mut libc::sockaddr_nl).cast();
            msg.msg_namelen = std::mem::size_of_val(&peer) as _;
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            let len = unsafe { libc::recvmsg(fd, &mut msg, 0) };
            if len < 0 {
                return Err(errno());
            }
            if len == 0 || msg.msg_flags & libc::MSG_TRUNC != 0 || peer.nl_pid != 0 {
                return Err(libc::EPROTO);
            }
            let mut pos = 0;
            while pos < len as usize {
                if pos + 16 > len as usize {
                    return Err(libc::EPROTO);
                }
                let size = read_u32(&buf, pos).unwrap() as usize;
                if size < 16 || pos + size > len as usize {
                    return Err(libc::EPROTO);
                }
                let received_type = u16::from_ne_bytes(buf[pos + 4..pos + 6].try_into().unwrap());
                let flags = u16::from_ne_bytes(buf[pos + 6..pos + 8].try_into().unwrap());
                if read_u32(&buf, pos + 8) == Some(seq) {
                    if flags & 0x10 != 0 {
                        return Err(libc::EINTR);
                    }
                    let body = &buf[pos + 16..pos + size];
                    if received_type == 3 {
                        if body.len() < 4 {
                            return Err(libc::EPROTO);
                        }
                        let e = i32::from_ne_bytes(body[..4].try_into().unwrap());
                        return if e == 0 {
                            Ok(result)
                        } else if e < 0 {
                            Err(-e)
                        } else {
                            Err(libc::EPROTO)
                        };
                    }
                    if received_type == 2 {
                        if body.len() < 20 {
                            return Err(libc::EPROTO);
                        }
                        let e = i32::from_ne_bytes(body[..4].try_into().unwrap());
                        if e < 0 {
                            return Err(-e);
                        }
                        if e > 0 || !dump {
                            return Err(libc::EPROTO);
                        }
                    }
                    if received_type == typ {
                        result.push(body.to_vec());
                        if !dump {
                            return Ok(result);
                        }
                    }
                }
                pos += (size + 3) & !3;
                if pos > len as usize {
                    return Err(libc::EPROTO);
                }
            }
        }
        Err(libc::ETIMEDOUT)
    }

    fn ethtool_features() -> Result<Vec<(u32, String)>, i32> {
        let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 16) };
        if fd < 0 {
            return Err(errno());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let timeout = libc::timeval {
            tv_sec: 1,
            tv_usec: 0,
        };
        if unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                (&timeout as *const libc::timeval).cast(),
                std::mem::size_of_val(&timeout) as _,
            )
        } != 0
        {
            return Err(errno());
        }
        let mut request = vec![3, 1, 0, 0];
        attr(&mut request, 2, b"ethtool\0");
        let family_reply = generic_exchange(fd.as_raw_fd(), 16, 9401, &request, false)?;
        let body = family_reply.first().ok_or(libc::EPROTO)?;
        let family = attributes(body.get(4..).ok_or(libc::EPROTO)?)?
            .iter()
            .find_map(|(k, v)| {
                if *k == 1 && v.len() >= 2 {
                    Some(u16::from_ne_bytes([v[0], v[1]]))
                } else {
                    None
                }
            })
            .ok_or(libc::EPROTO)?;
        let records = generic_exchange(fd.as_raw_fd(), family, 9402, &[11, 1, 0, 0], true)?;
        let mut observations = Vec::new();
        for record in records {
            if record.len() < 4 || record[0] != 11 {
                return Err(libc::EPROTO);
            }
            for (kind, header) in attributes(&record[4..])? {
                if kind != 1 {
                    continue;
                }
                let fields = attributes(header)?;
                let index = fields
                    .iter()
                    .find_map(|(k, v)| if *k == 1 { read_u32(v, 0) } else { None })
                    .filter(|i| *i != 0)
                    .ok_or(libc::EPROTO)?;
                let name = fields
                    .iter()
                    .find_map(|(k, v)| if *k == 2 { Some(*v) } else { None })
                    .ok_or(libc::EPROTO)?;
                if name.len() < 2 || name.len() > libc::IF_NAMESIZE || name.last() != Some(&0) {
                    return Err(libc::EPROTO);
                }
                let name = std::str::from_utf8(&name[..name.len() - 1])
                    .map_err(|_| libc::EPROTO)?
                    .to_owned();
                if observations.len() >= 256 {
                    return Err(libc::EOVERFLOW);
                }
                observations.push((index, name));
            }
        }
        Ok(observations)
    }

    fn check_ethtool() -> CheckOutput {
        let (first, second) = match (ethtool_features(), ethtool_features()) {
            (Ok(a), Ok(b)) => (a, b),
            (a, b) => {
                return CheckOutput::network_blocked(format!(
                    "Ethtool dumps unavailable: first={:?}, second={:?}",
                    a.err(),
                    b.err()
                ));
            }
        };
        let mut hits = Vec::new();
        let mut controls = 0;
        let mut unstable = 0;
        for (index, name) in &first {
            if !second.contains(&(*index, name.clone())) {
                unstable += 1;
                continue;
            }
            let mut buf = [0 as libc::c_char; libc::IF_NAMESIZE];
            if unsafe { libc::if_indextoname(*index, buf.as_mut_ptr()) }.is_null() {
                hits.push(format!("{index} ({name})"));
            } else if unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_bytes()
                == name.as_bytes()
            {
                controls += 1;
            }
        }
        if controls == 0 {
            CheckOutput::network_blocked(format!(
                "Ethtool visible-interface control unavailable; entries={}/{}",
                first.len(),
                second.len()
            ))
        } else if !hits.is_empty() {
            CheckOutput::fail(format!(
                "Ethtool twice exposed unnamed indices: {}; controls={controls}, unstable={unstable}. Network state may have changed; these indices do not establish VPN use.",
                hits.join(", ")
            ))
        } else if unstable > 0 {
            CheckOutput::network_blocked(format!(
                "Ethtool dumps changed: unstable={unstable}, controls={controls}"
            ))
        } else {
            CheckOutput::pass(format!(
                "Ethtool exposed no unnamed indices; entries={}/{}, controls={controls}",
                first.len(),
                second.len()
            ))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn netlink_attributes_include_header_and_padding() {
            let mut bytes = Vec::new();
            attr(&mut bytes, 7, &[1, 2, 3]);
            assert_eq!(u16::from_ne_bytes(bytes[0..2].try_into().unwrap()), 7);
            assert_eq!(u16::from_ne_bytes(bytes[2..4].try_into().unwrap()), 7);
            assert_eq!(&bytes[4..], &[1, 2, 3, 0]);
        }

        #[test]
        fn attributes_reject_truncated_records() {
            assert!(attributes(&[8, 0, 1, 0, 42]).is_err());
            assert!(attributes(&[0, 0, 1, 0]).is_err());
            let mut bytes = Vec::new();
            attr(&mut bytes, 1, &42u32.to_ne_bytes());
            let parsed = attributes(&bytes).unwrap();
            assert_eq!(parsed[0].0, 1);
            assert_eq!(read_u32(parsed[0].1, 0), Some(42));
        }

        #[test]
        fn strict_dump_requires_a_valid_terminal_status() {
            fn message(typ: u16, flags: u16, body: &[u8]) -> Vec<u8> {
                let mut data = Vec::new();
                data.extend_from_slice(&((16 + body.len()) as u32).to_ne_bytes());
                data.extend_from_slice(&typ.to_ne_bytes());
                data.extend_from_slice(&flags.to_ne_bytes());
                data.extend_from_slice(&9387u32.to_ne_bytes());
                data.extend_from_slice(&0u32.to_ne_bytes());
                data.extend_from_slice(body);
                data
            }
            assert_eq!(
                indexed_netlink_terminal(&message(20, 2, &[0; 8]), true, 37),
                None
            );
            assert_eq!(
                indexed_netlink_terminal(&message(3, 0, &0i32.to_ne_bytes()), true, 37),
                Some(0)
            );
            assert_eq!(
                indexed_netlink_terminal(&message(3, 0, &(-libc::ENODEV).to_ne_bytes()), true, 37),
                Some(libc::ENODEV)
            );
            assert_eq!(
                indexed_netlink_terminal(&message(3, 0, &[]), true, 37),
                Some(libc::EPROTO)
            );
            assert_eq!(
                indexed_netlink_terminal(&message(3, 0x10, &0i32.to_ne_bytes()), true, 37),
                Some(libc::EINTR)
            );
            assert_eq!(
                indexed_netlink_terminal(&message(2, 0, &[0; 4]), false, 42),
                Some(libc::EPROTO)
            );
            let mut error = vec![0; 20];
            error[..4].copy_from_slice(&(-libc::EACCES).to_ne_bytes());
            assert_eq!(
                indexed_netlink_terminal(&message(2, 0, &error), false, 42),
                Some(libc::EACCES)
            );
        }

        #[test]
        fn unknown_probe_is_inconclusive() {
            assert_eq!(check(999).status, crate::CheckStatus::NetworkBlocked);
        }
    }
}

/// Run one local interface-index probe from VPN Table Probe.
#[uniffi::export]
pub fn check_interface_probe(kind: u32) -> CheckOutput {
    interface_probes::check(kind)
}

#[allow(clippy::type_complexity)]
pub fn run_all_checks_cli() {
    let checks: &[(&str, fn() -> CheckOutput)] = &[
        ("check_ioctl_siocgifflags", check_ioctl_siocgifflags),
        ("check_ioctl_siocgifmtu", check_ioctl_siocgifmtu),
        ("check_ioctl_siocgifconf", check_ioctl_siocgifconf),
        ("check_getifaddrs", check_getifaddrs),
        ("check_netlink_getlink", check_netlink_getlink),
        ("check_netlink_getroute", check_netlink_getroute),
        (
            "check_netlink_anonymous_route",
            check_netlink_anonymous_route,
        ),
        ("check_sys_class_net", check_sys_class_net),
        ("check_proc_net_route", check_proc_net_route),
        ("check_proc_net_if_inet6", check_proc_net_if_inet6),
        ("check_proc_net_ipv6_route", check_proc_net_ipv6_route),
        ("check_proc_net_tcp", check_proc_net_tcp),
        ("check_proc_net_tcp6", check_proc_net_tcp6),
        ("check_proc_net_udp", check_proc_net_udp),
        ("check_proc_net_udp6", check_proc_net_udp6),
        ("check_proc_net_dev", check_proc_net_dev),
        ("check_proc_net_fib_trie", check_proc_net_fib_trie),
        ("check_getsockopt_bind", check_getsockopt_bind),
        ("check_inet_diag", check_inet_diag),
        ("check_getsockname_spoof", check_getsockname_spoof),
        ("check_netlink_getrule", check_netlink_getrule),
        ("check_tcp_mss", check_tcp_mss),
        ("check_tcp_info_mss", check_tcp_info_mss),
        ("check_udp_pmtu", check_udp_pmtu),
        ("check_udp_queue_pressure", check_udp_queue_pressure),
        ("check_netlink_getneigh", check_netlink_getneigh),
        ("check_qdisc_by_ifindex", check_qdisc_by_ifindex),
        ("check_loopback_bind_conflict", check_loopback_bind_conflict),
        ("check_bpf_iface_map", check_bpf_iface_map),
        ("check_system_properties", check_system_properties),
        ("check_proc_sys_net_conf", check_proc_sys_net_conf),
        ("check_ioctl_alternative", check_ioctl_alternative),
        ("check_direct_syscall", check_direct_syscall),
        ("check_traceroute_rtt", check_traceroute_rtt),
        ("check_arm_timing", check_arm_timing),
        ("check_timestamping_hw", check_timestamping_hw),
        (
            "check_ipv6_link_local_bruteforce",
            check_ipv6_link_local_bruteforce,
        ),
        ("check_uid_route_rules_leak", check_uid_route_rules_leak),
        ("check_pmtu_cache_poisoning", check_pmtu_cache_poisoning),
        ("check_underlay_port_conflict", check_underlay_port_conflict),
        (
            "check_rtm_getlink_trim_oracle",
            check_rtm_getlink_trim_oracle,
        ),
    ];

    println!("=== RUNNING NATIVE VPN HIDE DIAGNOSTIC CHECKS ===");
    let mut passed = 0;
    let mut failed = 0;
    let mut blocked = 0;

    for (name, func) in checks {
        let out = func();
        match out.status {
            CheckStatus::Pass => {
                passed += 1;
                println!("\x1b[32m[ PASS ]\x1b[0m {}: {}", name, out.detail);
            }
            CheckStatus::Fail => {
                failed += 1;
                println!("\x1b[31m[ FAIL ]\x1b[0m {}: {}", name, out.detail);
            }
            CheckStatus::NetworkBlocked => {
                blocked += 1;
                println!("\x1b[33m[ BLOCK]\x1b[0m {}: {}", name, out.detail);
            }
        }
    }

    println!("=================================================");
    println!(
        "Summary: {} passed, {} failed, {} network blocked",
        passed, failed, blocked
    );
}
