package io.github.aspshijiu.dexsql

import android.os.SystemClock
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.security.MessageDigest
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

class TestSubject {
    fun label(code: Int): String = if (code == 42017) "DEX smoke 🌟" else "default"
}

@RunWith(AndroidJUnit4::class)
class DeviceTest {
    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Test fun scanInstalledPackageAndBind() {
        val options = ScanOptions(cacheDir = File(context.cacheDir, "dexsql"))
        DexSqlBridge.create(context, options).use { db ->
            repeat(2) {
                val rows = db.batch {
                    method("label") {
                        declaredClass(TestSubject::class.java.name)
                        usingEqStrings("DEX smoke 🌟")
                    }
                    method("signature") {
                        declaredClass(TestSubject::class.java.name)
                        paramTypes("int")
                        returnType("java.lang.String")
                        isStatic(false)
                    }
                }
                val desc = rows.requireUnique("label")
                assertEquals(desc, rows.requireUnique("signature"))
                assertEquals("DEX smoke 🌟", desc.resolveMethod(context.classLoader).invoke(TestSubject(), 42017))
            }
        }
    }

    /** Optional local corpus, supplied in the test app's files directory. */
    @Test fun externalCorpus() {
        val file = File(context.filesDir, "corpus.apk")
        assumeTrue(file.isFile)
        val args = InstrumentationRegistry.getArguments()
        val count = args.getString("rules")?.toInt() ?: 1
        val callers = args.getString("callers") == "true"
        val statements = if (args.getString("custom") == "true") {
            val array = JSONArray(File(context.filesDir, "queries.json").readText())
            List(array.length()) { array.getString(it) }
        } else null
        fun memory(key: String) = File("/proc/self/status").readLines()
            .firstOrNull { it.startsWith("$key:") }?.substringAfter(':')?.trim()
        val baseline = memory("VmRSS")
        val start = SystemClock.elapsedRealtime()
        val rows = DexSqlBridge.open(file.path).use { db ->
            db.batch {
                if (statements != null) {
                    statements.forEachIndexed { i, statement -> sql("q$i", statement) }
                } else {
                    method("primary") {
                        if (callers) calls { usingEqStrings("UTF-8") } else usingEqStrings("UTF-8")
                    }
                    for (i in 1 until count) method("extra$i") { usingEqStrings("dexsql-test-pattern-$i") }
                }
            }
        }
        val elapsed = SystemClock.elapsedRealtime() - start
        val status = memory("VmHWM")
        val groups = if (statements == null) listOf(rows.getValue("primary")) else rows.values
        val text = groups.joinToString("\n\n") { it.joinToString("\n") }
        val digest = MessageDigest.getInstance("SHA-256").digest(text.toByteArray())
        val hex = digest.joinToString("") { "%02x".format(it) }
        Log.i("DexSqlTest", "rules=${rows.size} callers=$callers ms=$elapsed before=$baseline peak=$status count=${groups.sumOf { it.size }} sha256=$hex")
        args.getString("expected")?.let { assertEquals(it, hex) }
    }
}
