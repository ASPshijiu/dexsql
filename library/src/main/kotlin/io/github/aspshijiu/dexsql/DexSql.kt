package io.github.aspshijiu.dexsql

import android.content.Context
import android.content.pm.ApplicationInfo
import java.io.File

/** Limits for one SQL statement. maxDexMiB applies to active DEX buffers, not total RSS. */
data class SqlLimits(val maxDexMiB: Int = 64, val maxRows: Int = 100_000) {
    init {
        require(maxDexMiB in 1..1024 && maxRows > 0) { "Invalid SQL limits" }
    }
}

/** Run read-only SQLite queries directly on standard DEX files and APKs.
 * Calls are synchronous. Open on the desired package and query on a worker thread.
 */
class DexSql private constructor(
    private val paths: Array<String>,
    private val limits: SqlLimits,
) : AutoCloseable {
    companion object {
        @JvmStatic @JvmOverloads
        fun open(context: Context, limits: SqlLimits = SqlLimits()): DexSql =
            open(context.applicationInfo, limits)

        @JvmStatic @JvmOverloads
        fun open(info: ApplicationInfo, limits: SqlLimits = SqlLimits()): DexSql =
            open(requireNotNull(info.sourceDir), *info.splitSourceDirs.orEmpty(), limits = limits)

        @JvmStatic @JvmOverloads
        fun open(vararg paths: String, limits: SqlLimits = SqlLimits()): DexSql {
            require(paths.isNotEmpty() && paths.none(String::isBlank)) { "Expected APK or DEX paths" }
            return DexSql(paths.map { File(it).absolutePath }.distinct().toTypedArray(), limits)
        }
    }

    private var closed = false

    /** Bind text arguments to ? parameters. Column ordering and SQL NULL are preserved. */
    @Synchronized
    fun query(sql: String, vararg args: String): SqlResult {
        check(!closed) { "DexSql is closed" }
        require(sql.isNotBlank() && '\u0000' !in sql) { "Expected one SQL statement" }
        return SqlResult(Native.select(paths, sql, args, limits.maxDexMiB, limits.maxRows))
    }

    /** Require a single projected column. Multiple rows and NULLs are allowed. */
    fun column(sql: String, vararg args: String): List<String?> {
        val result = query(sql, *args)
        require(result.columns.size == 1) { "Expected one column, got ${result.columns.size}" }
        return result.map { it[0] }
    }

    /** Require exactly one row with one non-NULL value. */
    fun single(sql: String, vararg args: String): String {
        val values = column(sql, *args)
        check(values.size == 1) { "Expected one row, got ${values.size}" }
        return checkNotNull(values.single()) { "Expected a non-NULL result" }
    }

    @Synchronized
    override fun close() { closed = true }
}

/** Column names are available even for queries that return no rows. */
class SqlResult internal constructor(private val data: Array<Array<String?>>) : AbstractList<SqlRow>() {
    val columns: List<String> = data.first().map { checkNotNull(it) }
    override val size get() = data.size - 1
    override fun get(index: Int): SqlRow {
        if (index !in indices) throw IndexOutOfBoundsException("Row $index")
        return SqlRow(columns, data[index + 1])
    }
}

/** SQLite numbers are returned in text form. Use AS to name ambiguous columns. */
class SqlRow internal constructor(
    private val columns: List<String>,
    private val values: Array<String?>,
) {
    operator fun get(index: Int): String? = values[index]

    operator fun get(name: String): String? {
        val i = columns.indexOf(name)
        require(i >= 0) { "Unknown column: $name" }
        require(columns.lastIndexOf(name) == i) { "Ambiguous column: $name. Use AS or an index." }
        return values[i]
    }
}
