package dev.soranerai.vpnhidenext.hooks.handlers

import android.net.LinkProperties
import android.net.NetworkCapabilities
import android.net.RouteInfo
import android.net.SocketKeepalive
import android.os.Binder
import android.os.ParcelFileDescriptor
import dev.soranerai.vpnhidenext.HookLog
import dev.soranerai.vpnhidenext.hooks.core.HookContext
import dev.soranerai.vpnhidenext.hooks.core.XposedBridge
import dev.soranerai.vpnhidenext.hooks.core.XposedHelpers
import dev.soranerai.vpnhidenext.hooks.core.MethodHook as XC_MethodHook
import java.util.concurrent.atomic.AtomicLong

object ConnectivityHook {
    private const val JAVA_HOOK_BIT_NATT_KEEPALIVE_GUARD = 8
    private const val NATT_GUARD_LOG_INTERVAL_MS = 60_000L

    @Volatile
    private var lastUsablePhysicalLinkProperties: LinkProperties? = null

    @Volatile
    private var lastUsablePhysicalIfaceName: String? = null

    private val lastNattGuardLogAt = AtomicLong(0)

    /**
     * Attach to the runtime class carried by ServiceManager's live binder.
     *
     * Resolving ConnectivityService again through its class loader can select a
     * parent-loader copy on APEX/OEM builds. Such a hook installs without an
     * error but never observes calls on the child-loader class that owns the
     * registered binder.
     */
    fun hookConnectivityService(csClass: Class<*>) {

        // Install independent entry points before inspecting OEM callback classes.
        // Some Mainline APEX classes refer to APIs absent from the host OS.
        try {
            installConnectivityServiceNetworkHooks(csClass)
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to install ConnectivityService network hooks: ${t.message}")
        }
        try {
            installNattKeepaliveGuard(csClass)
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to install NAT-T keepalive guard: ${t.message}")
        }

        try {
            XposedBridge.hookAllConstructors(
                csClass,
                object : XC_MethodHook() {
                    override fun afterHookedMethod(param: MethodHookParam) {
                        HookContext.csInstance = param.thisObject
                        HookLog.i("VpnHide: Captured ConnectivityService instance successfully")
                    }
                },
            )
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to hook ConnectivityService constructor: ${t.message}")
        }

        // On newer framework builds the callback dispatcher can be declared
        // by a ConnectivityService superclass. Legacy Xposed often resolved
        // that path implicitly; Modern API hooks the exact Executable, so
        // walk the hierarchy explicitly.
        val callbackCounts = mutableMapOf<String, Int>()
        for (method in callbackMethods(csClass)) {
            // 1. ThreadLocal Context Injection
            if (method.name == "callCallbackForRequest" ||
                method.name == "sendPendingIntentForRequest"
            ) {
                try {
                    XposedBridge.hookMethod(
                        method,
                        object : XC_MethodHook() {
                            override fun beforeHookedMethod(param: MethodHookParam) {
                                if (!HookContext.isJavaHookActive(4, HookContext.resolveEffectiveUid())) return
                                // Android 16 moved part of the callback queue into
                                // ConnectivityService$NetworkRequestInfo. Its dispatcher
                                // carries the NRI as `this`; older dispatcher overloads
                                // carry it as their first argument.
                                val nri =
                                    param.args.firstOrNull { candidate ->
                                        candidate != null && hasRequestUid(candidate)
                                    } ?: param.thisObject?.takeIf(::hasRequestUid) ?: return
                                val uid =
                                    try {
                                        XposedHelpers.getIntField(nri, "mAsUid")
                                    } catch (_: Throwable) {
                                        try {
                                            XposedHelpers.getIntField(nri, "mUid")
                                        } catch (_: Throwable) {
                                            try {
                                                XposedHelpers.getIntField(nri, "uid")
                                            } catch (_: Throwable) {
                                                -1
                                            }
                                        }
                                    }

                                if (uid != -1 && HookContext.isTargetUid(uid)) {
                                    // Establish recipient context even when optional request
                                    // metadata cannot be resolved on this platform.
                                    HookContext.currentCallbackUid.set(uid)
                                    val request = callbackNetworkRequest(nri)

                                    if (request != null &&
                                        request.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
                                    ) {
                                        HookLog.i("VpnHide: Suppressing VPN callback/intent for target UID $uid")
                                        HookContext.recordIntercept("ConnectivityService")
                                        param.result = null
                                        return
                                    }

                                }
                            }

                            override fun afterHookedMethod(param: MethodHookParam) {
                                HookContext.currentCallbackUid.remove()
                            }
                        },
                    )
                    callbackCounts[method.name] = (callbackCounts[method.name] ?: 0) + 1
                } catch (t: Throwable) {
                    HookLog.e("VpnHide: failed to hook callback injector: ${t.message}")
                }
            } else if (method.name.contains("DefaultNetworkCapabilities")) {
                try {
                    XposedBridge.hookMethod(
                        method,
                        object : XC_MethodHook() {
                            override fun afterHookedMethod(param: MethodHookParam) {
                                if (!HookContext.isJavaHookActive(4, HookContext.resolveEffectiveUid())) return
                                val uid =
                                    if (method.name.startsWith("copy")) {
                                        param.args.getOrNull(2) as? Int
                                    } else {
                                        param.args.getOrNull(0) as? Int
                                    }
                                if (uid != null && HookContext.isTargetUid(uid)) {
                                    val nc = param.result as? NetworkCapabilities ?: return
                                    val copy = NetworkCapabilities(nc)
                                    if (ParcelHooks.sanitizeNetworkCapabilities(copy)) {
                                        // These capabilities back REQUEST-type NetworkRequests, which must not carry
                                        // non-zero link bandwidth or a set signal strength; Android 17 QPR2 rejects
                                        // such requests on the ConnectivityService thread, crashing system_server.
                                        XposedHelpers.callMethod(copy, "setLinkDownstreamBandwidthKbps", nc.linkDownstreamBandwidthKbps)
                                        XposedHelpers.callMethod(copy, "setLinkUpstreamBandwidthKbps", nc.linkUpstreamBandwidthKbps)
                                        XposedHelpers.callMethod(copy, "setSignalStrength", nc.signalStrength)
                                        HookContext.recordIntercept("ConnectivityService")
                                        param.result = copy
                                    }
                                }
                            }
                        },
                    )
                } catch (t: Throwable) {
                }
            }
        }
        HookLog.status(
            "VpnHide: callback hooks callCallbackForRequest=${callbackCounts["callCallbackForRequest"] ?: 0} " +
                "sendPendingIntentForRequest=${callbackCounts["sendPendingIntentForRequest"] ?: 0}",
        )

        try {
            val getDefaultProxyMethod =
                findMethodInHierarchy(
                    csClass,
                    "getDefaultProxy",
                ) ?: throw NoSuchMethodException("getDefaultProxy")
            XposedBridge.hookMethod(
                getDefaultProxyMethod,
                object : XC_MethodHook() {
                    override fun afterHookedMethod(param: MethodHookParam) {
                        val context = HookContext.captureHookContext(4) ?: return
                        if (param.result != null) {
                            HookLog.i("VpnHide: Suppressing getDefaultProxy() for target UID ${context.uid}")
                            param.result = null
                        }
                    }
                },
            )
            HookLog.i("VpnHide: getDefaultProxy hook installed")
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to hook getDefaultProxy: ${t.message}")
        }

        try {
            val getProxyForNetworkMethod =
                findMethodInHierarchy(
                    csClass,
                    "getProxyForNetwork",
                    android.net.Network::class.java,
                ) ?: throw NoSuchMethodException("getProxyForNetwork")
            XposedBridge.hookMethod(
                getProxyForNetworkMethod,
                object : XC_MethodHook() {
                    override fun afterHookedMethod(param: MethodHookParam) {
                        val context = HookContext.captureHookContext(4) ?: return
                        if (param.result != null) {
                            HookLog.i("VpnHide: Suppressing getProxyForNetwork() for target UID ${context.uid}")
                            param.result = null
                        }
                    }
                },
            )
            HookLog.i("VpnHide: getProxyForNetwork hook installed")
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to hook getProxyForNetwork: ${t.message}")
        }
    }

    /**
     * Reject NAT-T offload before ConnectivityService gives it to
     * KeepaliveTracker. The Binder calling UID is still the requesting app at
     * this point; later transport/HAL stages no longer retain that identity.
     */
    private fun installNattKeepaliveGuard(csClass: Class<*>) {
        val methods =
            methodsInHierarchy(csClass)
                .filter { it.name == "startNattKeepaliveWithFd" }
                .distinct()
                .toList()
        if (methods.isEmpty()) {
            HookLog.status("VpnHide: startNattKeepaliveWithFd unavailable on ${csClass.name}")
            return
        }

        var installed = 0
        for (method in methods) {
            try {
                XposedBridge.hookMethod(
                    method,
                    object : XC_MethodHook() {
                        override fun beforeHookedMethod(param: MethodHookParam) {
                            // Do not use resolveEffectiveUid here: this is a
                            // synchronous inbound Binder call and its raw UID
                            // is the security principal we must enforce.
                            val uid = Binder.getCallingUid()
                            if (!HookContext.isTargetUid(uid) ||
                                !HookContext.isJavaHookActive(JAVA_HOOK_BIT_NATT_KEEPALIVE_GUARD, uid)
                            ) {
                                return
                            }

                            // Suppressing the original method also suppresses
                            // its finally block, which normally closes the
                            // Binder-duplicated ParcelFileDescriptor.
                            closeTransferredParcelFileDescriptor(param.args)
                            notifyNattKeepaliveUnsupported(param.args)
                            HookContext.recordIntercept("NattKeepaliveGuard", uid)
                            logNattKeepaliveDenied(uid)
                            param.result = null
                        }
                    },
                )
                installed++
            } catch (t: Throwable) {
                HookLog.e("VpnHide: failed to hook ${method.name}: ${t.message}")
            }
        }
        HookLog.i("VpnHide: NAT-T keepalive guard installed on $installed overload(s)")
        HookLog.status("VpnHide: NAT-T keepalive guard installed=$installed candidates=${methods.size}")
    }

    private fun closeTransferredParcelFileDescriptor(args: List<Any?>) {
        val pfd = args.filterIsInstance<ParcelFileDescriptor>().firstOrNull() ?: return
        try {
            pfd.close()
        } catch (_: Throwable) {
        }
    }

    /**
     * ISocketKeepaliveCallback is hidden from the app compile SDK. Its Binder
     * proxy nevertheless exposes public onError(int) at runtime, so invoke it
     * reflectively rather than depending on a hidden framework stub.
     */
    private fun notifyNattKeepaliveUnsupported(args: List<Any?>) {
        val callback =
            args.firstOrNull { candidate ->
                candidate != null &&
                    candidate.javaClass.methods.any { method ->
                        method.name == "onError" &&
                            isSingleIntParameter(method)
                    }
            } ?: return
        try {
            val onError =
                callback.javaClass.methods.first { method ->
                    method.name == "onError" &&
                        isSingleIntParameter(method)
                }
            onError.isAccessible = true
            onError.invoke(callback, SocketKeepalive.ERROR_UNSUPPORTED)
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to notify NAT-T keepalive rejection: ${t.message}")
        }
    }

    private fun isSingleIntParameter(method: java.lang.reflect.Method): Boolean =
        method.parameterTypes.size == 1 && method.parameterTypes[0] == Int::class.javaPrimitiveType

    private fun logNattKeepaliveDenied(uid: Int) {
        val now = android.os.SystemClock.elapsedRealtime()
        val previous = lastNattGuardLogAt.get()
        if (now - previous < NATT_GUARD_LOG_INTERVAL_MS || !lastNattGuardLogAt.compareAndSet(previous, now)) {
            return
        }
        HookLog.i("VpnHide: denied NAT-T keepalive offload for target UID $uid")
    }

    private fun installConnectivityServiceNetworkHooks(csClass: Class<*>) {
        hookConnectivityNetworkMethod(csClass, "getActiveNetwork", ::sanitizeActiveNetworkResult)
        hookConnectivityNetworkMethod(csClass, "getAllNetworks", ::sanitizeAllNetworksResult)
        hookConnectivityNetworkMethod(csClass, "getNetworkForType", ::sanitizeNetworkForTypeResult)
    }

    private fun hookConnectivityNetworkMethod(
        csClass: Class<*>,
        method: String,
        sanitizer: (XC_MethodHook.MethodHookParam) -> Unit,
    ) {
        try {
            val networkMethod =
                if (method == "getNetworkForType") {
                    findMethodInHierarchy(csClass, method, Integer.TYPE)
                } else {
                    findMethodInHierarchy(csClass, method)
                } ?: throw NoSuchMethodException(method)

            XposedBridge.hookMethod(
                networkMethod,
                object : XC_MethodHook() {
                    override fun afterHookedMethod(param: MethodHookParam) {
                        HookContext.captureHookContext(4) ?: return
                        HookContext.csInstance = param.thisObject
                        sanitizer(param)
                    }
                },
            )
            HookLog.status("VpnHide: $method hook installed on ${networkMethod.declaringClass.name}")
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to hook $method: ${t.message}")
        }
    }

    private fun sanitizeActiveNetworkResult(param: XC_MethodHook.MethodHookParam) {
        val network = param.result as? android.net.Network ?: return
        val cs = param.thisObject ?: return
        if (!isVpnNetwork(cs, network)) return
        HookContext.recordIntercept("ConnectivityService")
        val replacement = getPhysicalNetwork(cs)
        if (replacement == null) {
            HookLog.i("VpnHide: kept active VPN Network handle for uid=${Binder.getCallingUid()}; no physical replacement")
            param.result = null
            return
        }
        param.result = replacement
        HookLog.i("VpnHide: replaced active VPN Network handle for uid=${Binder.getCallingUid()}")
    }

    private fun sanitizeAllNetworksResult(param: XC_MethodHook.MethodHookParam) {
        val networks = (param.result as? Array<*>)?.filterIsInstance<android.net.Network>() ?: return
        val cs = param.thisObject ?: return
        val filtered = networks.filterNot { isVpnNetwork(cs, it) }
        if (filtered.size == networks.size) return
        HookContext.recordIntercept("ConnectivityService")
        param.result = filtered.toTypedArray()
        HookLog.i("VpnHide: filtered ${networks.size - filtered.size} VPN Network handle(s) for uid=${Binder.getCallingUid()}")
    }

    private fun sanitizeNetworkForTypeResult(param: XC_MethodHook.MethodHookParam) {
        val type = param.args.getOrNull(0) as? Int ?: return
        if (type != TYPE_VPN || param.result == null) return
        param.result = null
        HookLog.i("VpnHide: suppressed getNetworkForType(TYPE_VPN) for uid=${Binder.getCallingUid()}")
    }

    fun isVpnNetwork(
        cs: Any,
        network: android.net.Network,
    ): Boolean {
        val nc = getNetworkCapabilitiesSafe(cs, network) ?: return false
        return nc.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
    }

    fun sanitizeLinkProperties(copy: LinkProperties): Boolean {
        val cs = HookContext.getConnectivityService()
        val physicalLp = if (cs != null) getPhysicalLinkProperties(cs) else null
        return sanitizeLinkProperties(copy, cs, physicalLp)
    }

    fun sanitizeLinkProperties(
        copy: LinkProperties,
        cs: Any?,
        physicalLp: LinkProperties?,
    ): Boolean {
        var modified = false
        val targetIface = getActivePhysicalInterfaceName()

        val ifaceName = XposedHelpers.getObjectField(copy, "mIfaceName") as? String
        if (ifaceName != null && HookContext.isVpnInterfaceName(ifaceName)) {
            XposedHelpers.setObjectField(copy, "mIfaceName", targetIface)
            modified = true
        }

        try {
            @Suppress("UNCHECKED_CAST")
            val routesField = XposedHelpers.getObjectField(copy, "mRoutes") as? MutableList<RouteInfo>
            if (routesField != null) {
                val newRoutes = ArrayList<RouteInfo>()
                for (route in routesField) {
                    val routeIface = route.`interface`
                    if (routeIface != null && HookContext.isVpnInterfaceName(routeIface)) {
                        val parcel = android.os.Parcel.obtain()
                        val clonedRoute =
                            try {
                                route.writeToParcel(parcel, 0)
                                parcel.setDataPosition(0)
                                RouteInfo.CREATOR.createFromParcel(parcel)
                            } finally {
                                parcel.recycle()
                            }
                        XposedHelpers.setObjectField(clonedRoute, "mInterface", targetIface)
                        newRoutes.add(clonedRoute)
                        modified = true
                    } else {
                        newRoutes.add(route)
                    }
                }
                if (modified) {
                    routesField.clear()
                    routesField.addAll(newRoutes)
                }
            }
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to sanitize mRoutes: ${t.message}")
        }

        try {
            @Suppress("UNCHECKED_CAST")
            val linkAddresses = XposedHelpers.getObjectField(copy, "mLinkAddresses") as? MutableList<Any>
            if (linkAddresses != null) {
                if (physicalLp != null) {
                    @Suppress("UNCHECKED_CAST")
                    val physicalAddresses = XposedHelpers.getObjectField(physicalLp, "mLinkAddresses") as? List<Any>
                    if (physicalAddresses != null) {
                        linkAddresses.clear()
                        linkAddresses.addAll(physicalAddresses)
                        modified = true
                    }
                } else {
                    linkAddresses.clear()
                    modified = true
                }
            }
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to sanitize mLinkAddresses: ${t.message}")
        }

        try {
            @Suppress("UNCHECKED_CAST")
            val stacked = XposedHelpers.getObjectField(copy, "mStackedLinks") as? MutableMap<String, LinkProperties>
            if (stacked != null && stacked.isNotEmpty()) {
                val filtered = LinkedHashMap<String, LinkProperties>()
                for ((key, value) in stacked) {
                    val stackedCopy =
                        try {
                            val ctor = LinkProperties::class.java.getDeclaredConstructor(LinkProperties::class.java)
                            ctor.isAccessible = true
                            ctor.newInstance(value) as LinkProperties
                        } catch (_: Throwable) {
                            value
                        }
                    val stackedModified = sanitizeLinkProperties(stackedCopy, cs, physicalLp)
                    val stackedIface = XposedHelpers.getObjectField(stackedCopy, "mIfaceName") as? String
                    if (stackedIface == null && stackedCopy.routes.isEmpty()) {
                        if (stackedModified || HookContext.isVpnInterfaceName(key)) {
                            modified = true
                        } else {
                            filtered[key] = stackedCopy
                        }
                    } else {
                        if (stackedModified) modified = true
                        filtered[key] = stackedCopy
                    }
                }
                if (filtered.size != stacked.size || modified) {
                    stacked.clear()
                    stacked.putAll(filtered)
                }
            }
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to sanitize mStackedLinks: ${t.message}")
        }

        try {
            @Suppress("UNCHECKED_CAST")
            val dnsField = XposedHelpers.getObjectField(copy, "mDnses") as? MutableCollection<Any>
            if (dnsField != null) {
                if (physicalLp != null) {
                    @Suppress("UNCHECKED_CAST")
                    val physicalDnses = XposedHelpers.getObjectField(physicalLp, "mDnses") as? Collection<Any>
                    if (physicalDnses != null) {
                        dnsField.clear()
                        dnsField.addAll(physicalDnses)
                        modified = true
                    }
                } else {
                    dnsField.clear()
                    dnsField.add(java.net.InetAddress.getByAddress(byteArrayOf(8, 8, 8, 8)))
                    dnsField.add(java.net.InetAddress.getByAddress(byteArrayOf(8, 8, 4, 4)))
                    modified = true
                }
            }
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to sanitize mDnses: ${t.message}")
        }

        try {
            val domains = XposedHelpers.getObjectField(copy, "mDomains") as? String
            if (!domains.isNullOrEmpty()) {
                val physicalDomains =
                    if (physicalLp != null) {
                        XposedHelpers.getObjectField(physicalLp, "mDomains") as? String
                    } else {
                        null
                    }
                XposedHelpers.setObjectField(copy, "mDomains", physicalDomains ?: "")
                modified = true
            }
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to sanitize mDomains: ${t.message}")
        }

        try {
            val targetMtu = if (physicalLp != null) XposedHelpers.getIntField(physicalLp, "mMtu") else 1500
            val currentMtu = XposedHelpers.getIntField(copy, "mMtu")
            if (currentMtu < targetMtu) {
                XposedHelpers.setIntField(copy, "mMtu", targetMtu)
                modified = true
            }
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to sanitize mMtu: ${t.message}")
        }

        return modified
    }

    fun getNetworkCapabilitiesSafe(
        cs: Any,
        net: android.net.Network,
    ): NetworkCapabilities? {
        val token = Binder.clearCallingIdentity()
        try {
            return try {
                XposedHelpers.callMethod(cs, "getNetworkCapabilities", net, "android", null) as? NetworkCapabilities
            } catch (_: Throwable) {
                XposedHelpers.callMethod(cs, "getNetworkCapabilities", net) as? NetworkCapabilities
            }
        } finally {
            Binder.restoreCallingIdentity(token)
        }
    }

    /**
     * Resolve the physical network selected by vpnhide-daemon.
     *
     * The daemon publishes the authoritative cover interface through the
     * control device. Do not independently rank ConnectivityService
     * networks here: doing so can pair one network's properties with another
     * network's interface name.
     */
    private fun getDaemonPhysicalNetwork(
        cs: Any,
        requireUsableLinkProperties: Boolean = true,
    ): android.net.Network? {
        val ifaceName = HookContext.cachedPhysicalIfaceName ?: return null
        val networks = XposedHelpers.callMethod(cs, "getAllNetworks") as? Array<*> ?: return null

        for (netObj in networks) {
            val net = netObj as? android.net.Network ?: continue
            val lp = XposedHelpers.callMethod(cs, "getLinkProperties", net) as? LinkProperties
            if (lp?.interfaceName == ifaceName &&
                (!requireUsableLinkProperties || isUsablePhysicalLinkProperties(lp))
            ) {
                return net
            }
        }
        return null
    }

    /**
     * A mobile NetworkAgent is briefly registered with an empty LinkProperties
     * while IpClient applies the interface address and resolver configuration.
     * Never use that transition snapshot as the physical cover network: doing
     * so exposes an empty DNS list to the target application.
     */
    private fun isUsablePhysicalLinkProperties(lp: LinkProperties): Boolean =
        lp.interfaceName != null &&
            lp.dnsServers.isNotEmpty() &&
            lp.routes.any { route -> route.destination?.prefixLength == 0 }

    fun getPhysicalLinkProperties(cs: Any): LinkProperties? {
        val token = Binder.clearCallingIdentity()
        try {
            val ifaceName = HookContext.cachedPhysicalIfaceName
            val daemonNet = getDaemonPhysicalNetwork(cs, requireUsableLinkProperties = false)
            if (daemonNet != null) {
                val lp = XposedHelpers.callMethod(cs, "getLinkProperties", daemonNet) as? LinkProperties
                if (lp != null && isUsablePhysicalLinkProperties(lp)) {
                    val snapshot = copyLinkProperties(lp)
                    lastUsablePhysicalLinkProperties = snapshot
                    lastUsablePhysicalIfaceName = lp.interfaceName
                    return snapshot
                }
            }

            // During mobile handover the NetworkAgent can temporarily expose
            // the right interface with empty addresses/DNS/routes. Reuse only
            // the last complete snapshot for that same interface.
            if (ifaceName != null && ifaceName == lastUsablePhysicalIfaceName) {
                return lastUsablePhysicalLinkProperties?.let { copyLinkProperties(it) }
            }
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to get physical link properties: ${t.message}")
        } finally {
            Binder.restoreCallingIdentity(token)
        }
        return null
    }

    private fun copyLinkProperties(source: LinkProperties): LinkProperties {
        val ctor = LinkProperties::class.java.getDeclaredConstructor(LinkProperties::class.java)
        ctor.isAccessible = true
        return ctor.newInstance(source) as LinkProperties
    }

    fun getPhysicalNetwork(cs: Any): android.net.Network? {
        val token = Binder.clearCallingIdentity()
        try {
            return getDaemonPhysicalNetwork(cs)
        } catch (t: Throwable) {
            HookLog.e("VpnHide: failed to get physical network: ${t.message}")
        } finally {
            Binder.restoreCallingIdentity(token)
        }
        return null
    }

    fun getActivePhysicalInterfaceName(): String? = HookContext.cachedPhysicalIfaceName

    fun getPhysicalIpv4Address(): java.net.Inet4Address? {
        return try {
            val cs = HookContext.getConnectivityService() ?: return null
            getPhysicalLinkProperties(cs)
                ?.linkAddresses
                ?.firstOrNull { it.address is java.net.Inet4Address }
                ?.address as? java.net.Inet4Address
        } catch (_: Throwable) {
            null
        }
    }

    private fun findMethodInHierarchy(
        clazz: Class<*>,
        name: String,
        vararg params: Class<*>,
    ): java.lang.reflect.Method? {
        var c: Class<*>? = clazz
        while (c != null && c != Any::class.java) {
            try {
                val method = XposedHelpers.findMethodExact(c, name, *params)
                method.isAccessible = true
                return method
            } catch (_: Throwable) {
            }
            c = c.superclass
        }
        return null
    }

    private fun callbackMethods(clazz: Class<*>): Sequence<java.lang.reflect.Method> = sequence {
        yieldAll(methodsInHierarchy(clazz))
        yieldAll(nestedMethods(clazz))
    }.filter { method ->
        method.name == "callCallbackForRequest" ||
            method.name == "sendPendingIntentForRequest" ||
            method.name.contains("DefaultNetworkCapabilities")
    }

    private fun callbackNetworkRequest(nri: Any): android.net.NetworkRequest? {
        for (name in listOf("mNetworkRequestForCallback", "mRequest")) {
            val request = try {
                XposedHelpers.getObjectField(nri, name) as? android.net.NetworkRequest
            } catch (_: Throwable) {
                null
            }
            if (request != null) return request
        }
        // AOSP non-multilayer requests contain exactly one entry. Do not
        // suppress a multilayer request merely because one layer is VPN.
        val requests = try {
            XposedHelpers.getObjectField(nri, "mRequests") as? List<*>
        } catch (_: Throwable) {
            null
        }
        return requests?.singleOrNull() as? android.net.NetworkRequest
    }

    private fun nestedMethods(clazz: Class<*>): Sequence<java.lang.reflect.Method> = sequence {
        val classes = try {
            clazz.declaredClasses
        } catch (t: LinkageError) {
            HookLog.e("VpnHide: cannot inspect nested classes of ${clazz.name}: ${t.message}")
            return@sequence
        }
        for (nested in classes) {
            val methods = try {
                nested.declaredMethods
            } catch (t: LinkageError) {
                HookLog.e("VpnHide: cannot inspect methods of ${nested.name}: ${t.message}")
                emptyArray()
            }
            yieldAll(methods.asSequence())
            yieldAll(nestedMethods(nested))
        }
    }

    private fun hasRequestUid(candidate: Any): Boolean =
        try {
            XposedHelpers.getIntField(candidate, "mAsUid")
            true
        } catch (_: Throwable) {
            try {
                XposedHelpers.getIntField(candidate, "mUid")
                true
            } catch (_: Throwable) {
                try {
                    XposedHelpers.getIntField(candidate, "uid")
                    true
                } catch (_: Throwable) {
                    false
                }
            }
        }

    private fun methodsInHierarchy(clazz: Class<*>): Sequence<java.lang.reflect.Method> = sequence {
        var current: Class<*>? = clazz
        while (current != null && current != Any::class.java) {
            val methods = try {
                current.declaredMethods
            } catch (t: LinkageError) {
                HookLog.e("VpnHide: cannot inspect methods of ${current.name}: ${t.message}")
                emptyArray()
            }
            yieldAll(methods.asSequence())
            current = current.superclass
        }
    }

    const val TYPE_VPN = 17
}
