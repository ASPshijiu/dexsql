package io.github.aspshijiu.dexsql.demo

import android.content.Context
import android.net.Uri
import android.os.SystemClock
import android.provider.OpenableColumns
import io.github.aspshijiu.dexsql.DexSql
import io.github.aspshijiu.dexsql.SqlLimits
import io.github.aspshijiu.dexsql.SqlResult
import java.io.File

internal val examples = linkedMapOf(
    "概览" to """
        SELECT
          (SELECT count(*) FROM classes) 类,
          (SELECT count(*) FROM methods) 方法,
          (SELECT count(*) FROM fields) 字段
    """.trimIndent(),
    "方法" to """
        SELECT name, proto, class_descriptor
        FROM methods
        WHERE public = 1 AND static = 0
          AND param_count = 1
        LIMIT 50
    """.trimIndent(),
    "调用" to """
        SELECT callee_name, method, callee
        FROM method_calls
        WHERE callee_name <> '<init>'
        LIMIT 50
    """.trimIndent(),
    "字段" to """
        SELECT access, field, method
        FROM method_fields
        WHERE access = 'write'
        LIMIT 50
    """.trimIndent(),
    "字符串" to """
        SELECT value, method
        FROM method_strings
        WHERE length(value) > 3
        LIMIT 50
    """.trimIndent(),
    "继承" to """
        SELECT descriptor, superclass
        FROM classes
        WHERE superclass <> 'Ljava/lang/Object;'
        LIMIT 50
    """.trimIndent(),
)

/** All access, including disposal, runs on the same worker. */
internal class QuerySession(private val context: Context) : AutoCloseable {
    init { cleanPreviousProcess(context.cacheDir) }

    private var files = emptyList<File>()
    var target = SELF
        private set

    fun select(uris: List<Uri>) {
        if (uris.isEmpty()) {
            close()
            return
        }
        val resolver = context.contentResolver
        val copies = mutableListOf<File>()
        try {
            for (uri in uris) {
                val file = File.createTempFile("dexsql-", ".bin", context.cacheDir)
                copies.add(file)
                requireNotNull(resolver.openInputStream(uri)) { "无法读取所选文件" }.use { input ->
                    file.outputStream().use { output -> input.copyTo(output, 128 * 1024) }
                }
            }
            // Check that the set contains DEX data before replacing a working selection.
            DexSql.open(*copies.map { it.path }.toTypedArray()).use { it.query("SELECT 1") }
            val label = if (uris.size > 1) "${uris.size} 个文件" else {
                val key = OpenableColumns.DISPLAY_NAME
                resolver.query(uris.first(), arrayOf(key), null, null, null)?.use {
                    if (it.moveToFirst()) it.getString(0) else null
                } ?: "所选文件"
            }
            close()
            files = copies.toList()
            target = label
            copies.clear()
        } finally {
            copies.forEach { it.delete() }
        }
    }

    fun execute(sql: String): Preview {
        val start = SystemClock.elapsedRealtime()
        val limits = SqlLimits(maxRows = 500)
        val db = if (files.isEmpty()) DexSql.open(context, limits)
                 else DexSql.open(*files.map { it.path }.toTypedArray(), limits = limits)
        val result = db.use { it.query(sql) }
        return Preview(result, SystemClock.elapsedRealtime() - start)
    }

    override fun close() {
        files.forEach { it.delete() }
        files = emptyList()
        target = SELF
    }

    companion object {
        const val SELF = "DexSQL 示例应用"
        private var started = false

        @Synchronized
        private fun cleanPreviousProcess(cache: File) {
            if (started) return
            // A process killed by Android may never receive onDestroy().
            cache.listFiles()?.filter {
                it.isFile && it.name.startsWith("dexsql-") && it.name.endsWith(".bin")
            }?.forEach { it.delete() }
            started = true
        }
    }
}

/** Bound the size of both the UI and the clipboard even for large projections. */
internal class Preview(result: SqlResult, elapsed: Long) {
    val columns = result.columns.take(12).map { it.take(80).replace('\n', ' ').replace('\r', ' ') }
    val rows = mutableListOf<List<String>>()
    val status: String
    init {
        var remaining = 120_000
        var partial = columns != result.columns
        for (row in result) {
            val cells = columns.indices.map { index ->
                val raw = row[index] ?: "NULL"
                val text = if (raw.length > 512) {
                    partial = true
                    raw.take(511) + "…"
                } else raw
                text.replace("\n", "\\n").replace("\r", "\\r").replace("\t", "\\t")
            }
            remaining -= cells.sumOf { it.length + 1 }
            if (remaining < 0) {
                partial = true
                break
            }
            rows.add(cells)
        }
        status = "${result.size} 行 · $elapsed ms" + if (partial) " · 部分预览" else ""
    }
    fun tsv() = (listOf(columns) + rows).joinToString("\n") { it.joinToString("\t") }
}
