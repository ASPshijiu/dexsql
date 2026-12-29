package io.github.aspshijiu.dexsql

import java.io.File
import org.junit.Assert.*
import org.junit.Test

class SqlTest {
    private val fixtures = File(requireNotNull(System.getProperty("fixtures")))
    private val apk = File(fixtures, "sample.apk").path
    private val entry = "Lsample/Entry;->post(I)Ljava/lang/String;"
    private val sink = "Lsample/Sink;->consume(I)Ljava/lang/String;"

    @Test fun sqlOnlyAcrossDex() {
        val db = DexSql.open(apk)
        db.use {
            val rows = it.query("""
                SELECT c.method AS caller, c.callee, c.offset AS pc, NULL AS empty
                FROM method_calls c
                JOIN method_strings s ON s.method=c.callee
                WHERE s.value=? ORDER BY c.method
            """.trimIndent(), "预约成功🌟")
            assertEquals(listOf("caller","callee","pc","empty"), rows.columns)
            assertEquals(2, rows.size)
            assertEquals(entry, rows[0]["caller"])
            assertEquals(sink, rows[0][1])
            assertNotNull(rows[0]["pc"]?.toIntOrNull())
            assertNull(rows[0]["empty"])
            assertThrows(IllegalArgumentException::class.java) { rows[0]["no_such_column"] }
            assertEquals(listOf("read", "write"), it.column(
                "SELECT access FROM method_fields WHERE method=? ORDER BY offset", entry))
            assertEquals("Lsample/Screen;", it.single(
                "SELECT superclass FROM classes WHERE descriptor=?", "Lsample/Entry;"))
        }
        assertThrows(IllegalStateException::class.java) { db.query("SELECT 1") }
    }

    @Test fun parameterBindingAndFailures() {
        DexSql.open(apk).use { db ->
            val value = "a' OR 1=1 --\u0000子🌟"
            assertEquals(value, db.single("SELECT ? AS data", value))
            assertTrue(db.query("SELECT descriptor FROM methods WHERE name=?", value).isEmpty())
            assertEquals(0, db.query("SELECT * FROM classes WHERE 0").size)
            assertThrows(IllegalArgumentException::class.java) { db.query("SELECT ?") }
            assertThrows(IllegalArgumentException::class.java) { db.query("DROP TABLE methods") }
            assertThrows(IllegalArgumentException::class.java) { db.query("SELECT 1; SELECT 2") }
            assertThrows(IllegalStateException::class.java) { db.single("SELECT name FROM methods WHERE name='post'") }
            assertThrows(IllegalStateException::class.java) { db.single("SELECT name FROM methods WHERE 0") }
            assertEquals("1", db.single("SELECT 1"))
        }
    }

    @Test fun rawDexAndLimits() {
        val paths = listOf("part1/classes.dex","resources.apk","part2/classes.dex")
            .map { File(fixtures,it).path }.toTypedArray()
        DexSql.open(*paths, limits = SqlLimits(maxRows = 1)).use { db ->
            assertThrows(IllegalArgumentException::class.java) { db.query("SELECT * FROM methods") }
            assertEquals("2", db.single("SELECT COUNT(*) FROM methods WHERE name=?", "post"))
            assertEquals(sink, db.single("SELECT callee FROM method_calls WHERE method=?", entry))
        }
    }
}
