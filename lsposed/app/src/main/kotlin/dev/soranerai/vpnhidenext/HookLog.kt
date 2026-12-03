package dev.soranerai.vpnhidenext

import dev.soranerai.vpnhidenext.hooks.core.XposedBridge

/**
 * Logging wrapper for hooks running in system_server.
 *
 * The hook process must not probe the app's private directory or leave a
 * shared policy/debug file in /data/system. Until an explicit access-controlled
 * logging bridge exists, hot-path logging remains disabled in this process;
 * Installation status and errors use the framework's default log tag so they
 * are included in Vector's module log. Per-call info remains disabled.
 */
internal object HookLog {
    @Volatile private var enabled: Boolean = false

    fun install() {
        enabled = false
    }

    internal fun isEnabled(): Boolean = enabled

    fun i(msg: String) {
        if (enabled) XposedBridge.log(msg)
    }

    fun e(msg: String) {
        XposedBridge.logStatus(android.util.Log.ERROR, msg)
    }

    fun status(msg: String) = XposedBridge.logStatus(android.util.Log.INFO, msg)
}
