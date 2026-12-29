package io.github.aspshijiu.dexsql

import java.io.File
import org.junit.Assert.*
import org.junit.Test

class BridgeTest {
    private val apk = File(requireNotNull(System.getProperty("fixtures")), "sample.apk")
    private val entry = "Lsample/Entry;->post(I)Ljava/lang/String;"
    private val sink = "Lsample/Sink;->consume(I)Ljava/lang/String;"

    @Test fun nativeRoundTrip() {
        val out = Native.scan(arrayOf(apk.path), arrayOf(
            "SELECT method FROM method_strings WHERE value='预约成功🌟'",
            "SELECT descriptor FROM methods WHERE extends='Lsample/Page;' AND name='post'"
        ), 2, 32, 1000)
        assertEquals(listOf(listOf(sink), listOf(entry)), out.map { it.toList() })
    }

    @Test fun invalidQueryThrows() {
        assertThrows(IllegalArgumentException::class.java) {
            Native.scan(arrayOf(apk.path), arrayOf("garbage"), 1, 16, 4)
        }
    }
}
