package io.github.aspshijiu.dexsql

import java.io.File
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import sample.Entry

class PublicApiTest {
    @get:Rule val tmp = TemporaryFolder()
    private val fixtures = File(requireNotNull(System.getProperty("fixtures")))
    private val apk = File(fixtures, "sample.apk")
    private val entry = "Lsample/Entry;->post(I)Ljava/lang/String;"
    private val sink = "Lsample/Sink;->consume(I)Ljava/lang/String;"

    @Test fun mixedBatchAndMethodBinding() {
        val bridge = DexSqlBridge.open(apk.path, File(fixtures, "resources.apk").path)
        bridge.use {
            val results = it.batch {
                method("target") {
                    usingStrings("booking")
                    usingEqStrings("预约成功🌟")
                    paramTypes("int")
                    returnType("java.lang.String")
                    isStatic(true)
                }
                method("caller") {
                    proto("(I)Ljava/lang/String;")
                    extendsClass("sample.Page")
                    isPublic(true)
                    isStatic(false)
                    delegates()
                    calls(sink)
                    writes("Lsample/Entry;->clicks:I")
                }
                sql("field", "SELECT descriptor FROM fields WHERE field_type='I'")
            }
            assertEquals(listOf("target", "caller", "field"), results.keys.toList())
            assertEquals(sink, results.requireUnique("target"))
            val desc = results.requireUnique("caller")
            assertEquals(entry, desc)
            assertEquals("Lsample/Entry;->clicks:I", results.requireUnique("field"))
            val loader = Entry::class.java.classLoader!!
            assertEquals("预约成功🌟", desc.resolveMethod(loader).invoke(Entry(), 7))
            assertThrows(NoSuchMethodException::class.java) {
                desc.replace("Ljava/lang/String;", "Z").resolveMethod(loader)
            }
        }
        assertThrows(IllegalStateException::class.java) { bridge.query("SELECT descriptor FROM classes") }
    }

    @Test fun rejectsAmbiguousBindingsAndDuplicateIds() {
        DexSqlBridge.open(apk.path).use { db ->
            val r = db.batch {
                method("both") { name("post") }
                method("none") { usingStrings("x' AND public=true AND name='post") }
            }
            assertEquals(2, r.getValue("both").size)
            assertTrue(r.getValue("none").isEmpty())
            for (key in listOf("both", "none", "missing")) {
                assertThrows(IllegalStateException::class.java) { r.requireUnique(key) }
            }
            assertThrows(IllegalArgumentException::class.java) {
                db.batch { method("a") { name("x") }; method("a") { name("y") } }
            }
            assertEquals(listOf(sink), db.findMethod { declaredClass("sample.Sink"); usingNumbers(42017) })
            assertEquals(listOf(entry), db.findMethod { declaredClass("sample.Entry"); paramTypes("I"); name("post") })
        }
    }

    @Test fun thousandDifferentRulesShareOneBatch() {
        DexSqlBridge.open(apk.path).use { db ->
            val results = db.batch {
                repeat(1024) { i -> method("r$i") { usingStrings("missing-$i") } }
                method("hit") { usingEqStrings("预约成功🌟") }
            }
            assertEquals(1025, results.size)
            assertEquals(sink, results.requireUnique("hit"))
            assertEquals(1, results.values.count { it.isNotEmpty() })
        }
    }

    @Test fun cacheIsContentAddressedAndRecoversFromDamage() {
        val copy = apk.copyTo(File(tmp.root, "app.apk"))
        val cache = tmp.newFolder("cache")
        val options = ScanOptions(cacheDir = cache)
        val sql = "SELECT descriptor FROM methods WHERE name='post'"
        DexSqlBridge.open(copy.path, options = options).use { db ->
            assertEquals(2, db.query(sql).size)
            val saved = cache.listFiles()!!.single()
            assertTrue(saved.setLastModified(1000000))
            assertEquals(2, db.query(sql).size)
            assertEquals(1000000L, saved.lastModified())
            saved.writeText("damaged")
            assertEquals(2, db.query(sql).size)
            assertTrue(saved.length() > 7)
            assertEquals(listOf(sink), db.findMethod { name("consume") })
            File(fixtures, "part2/classes.dex").copyTo(copy, overwrite = true)
            assertTrue(db.query(sql).isEmpty())
        }
    }
}
