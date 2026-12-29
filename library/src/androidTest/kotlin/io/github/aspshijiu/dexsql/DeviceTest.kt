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

    @Test fun queryInstalledPackage() {
        DexSql.open(context).use { db ->
            val descriptor = db.single("""
                SELECT DISTINCT m.descriptor
                FROM method_strings s JOIN methods m ON m.descriptor = s.method
                WHERE s.value = ? AND m.name = 'label' AND m.proto = '(I)Ljava/lang/String;'
            """.trimIndent(), "DEX smoke 🌟")
            assertEquals("Lio/github/aspshijiu/dexsql/TestSubject;->label(I)Ljava/lang/String;", descriptor)
            assertEquals("I", db.single("SELECT type FROM method_parameters WHERE method=?", descriptor))
            val rows = db.query("SELECT ? AS label, NULL AS value", "你好🌟")
            assertEquals("你好🌟", rows.single()["label"])
            assertEquals(null, rows.single()["value"])
        }
    }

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
        val sql = args.getString("sql") == "true"
        val statements = if (args.getString("custom") == "true") {
            val array = JSONArray(File(context.filesDir, "queries.json").readText())
            List(array.length()) { array.getString(it) }
        } else null
        fun memory(key: String) = File("/proc/self/status").readLines()
            .firstOrNull { it.startsWith("$key:") }?.substringAfter(':')?.trim()
        val baseline = memory("VmRSS")
        val start = SystemClock.elapsedRealtime()
        val rows = if (sql) {
            require(count in 1..8192 && !callers && statements == null)
            val params = Array(count) { if (it == 0) "UTF-8" else "dexsql-absent-%04d".format(it) }
            val placeholders = params.joinToString(",") { "?" }
            DexSql.open(file.path).use { db ->
                val values = db.column(
                    "SELECT DISTINCT method FROM method_strings WHERE value IN ($placeholders) ORDER BY method",
                    *params,
                ).requireNoNulls()
                mapOf("primary" to values)
            }
        } else DexSqlBridge.open(file.path).use { db ->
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
        Log.i("DexSqlTest", "sql=$sql inputs=$count groups=${rows.size} callers=$callers ms=$elapsed before=$baseline peak=$status count=${groups.sumOf { it.size }} sha256=$hex")
        args.getString("expected")?.let { assertEquals(it, hex) }
    }
}
