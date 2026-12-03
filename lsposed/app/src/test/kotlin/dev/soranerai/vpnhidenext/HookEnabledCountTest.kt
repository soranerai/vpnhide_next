package dev.soranerai.vpnhidenext

import org.junit.Assert.assertEquals
import org.junit.Test

class HookEnabledCountTest {
    @Test
    fun `counts displayed hooks only when every underlying bit is enabled`() {
        val single = HookInfo(index = 1, nameRes = 0, symbolRes = 0, descriptionRes = 0)
        val grouped = HookInfo(index = 3, nameRes = 0, symbolRes = 0, descriptionRes = 0, indices = listOf(3, 5))
        val hooks = listOf(single, grouped)

        assertEquals(0, enabledHookCount(hooks, 0u))
        assertEquals(1, enabledHookCount(hooks, (1u shl 1) or (1u shl 3)))
        assertEquals(2, enabledHookCount(hooks, (1u shl 1) or (1u shl 3) or (1u shl 5)))
        assertEquals(2, enabledHookCount(hooks, UInt.MAX_VALUE))
    }
    @Test
    fun `nomount excludes daemon controlled setting and preserves its bit in bulk changes`() {
        val susfs = HookInfo(index = 18, nameRes = 0, symbolRes = 0, descriptionRes = 0, daemonControlled = true)
        val regular = HookInfo(index = 1, nameRes = 0, symbolRes = 0, descriptionRes = 0)
        assertEquals(false, susfs.isEditableForFileHiding(true))
        assertEquals(true, susfs.isEditableForFileHiding(false))
        assertEquals(true, regular.isEditableForFileHiding(true))
        val bit = 1u shl 18
        assertEquals(bit, bulkHookMask(bit or 1u, enable = false, preserveSusfs = true))
        assertEquals(UInt.MAX_VALUE and bit.inv(), bulkHookMask(0u, enable = true, preserveSusfs = true))
        assertEquals(0u, bulkHookMask(bit, enable = false, preserveSusfs = false))
        assertEquals(UInt.MAX_VALUE, bulkHookMask(0u, enable = true, preserveSusfs = false))
    }
}
