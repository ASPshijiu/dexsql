package io.github.aspshijiu.dexsql

import android.content.Context
import android.content.pm.ApplicationInfo
import java.io.File
import java.lang.reflect.Method

/** Per batch limits. maxDexMiB bounds uncompressed DEX buffers, not total process RSS. */
data class ScanOptions(
    val threads: Int = 2,
    val maxDexMiB: Int = 64,
    val maxHits: Int = 100_000,
    /** Use a private subdirectory of Context.cacheDir. Disabled by default. */
    val cacheDir: File? = null,
) {
    init {
        require(threads in 1..8 && maxDexMiB in 1..1024 && maxHits > 0) { "Invalid scan limits" }
    }
}

/** All scans are synchronous. Call from a worker thread. */
class DexSqlBridge private constructor(
    private val paths: Array<String>,
    private val options: ScanOptions,
) : AutoCloseable {
    companion object {
        @JvmStatic @JvmOverloads
        fun open(vararg paths: String, options: ScanOptions = ScanOptions()): DexSqlBridge {
            require(paths.isNotEmpty() && paths.none { it.isBlank() }) { "Expected APK or DEX paths" }
            return DexSqlBridge(paths.map { File(it).absolutePath }.distinct().toTypedArray(), options)
        }

        @JvmStatic @JvmOverloads
        fun open(info: ApplicationInfo, options: ScanOptions = ScanOptions()): DexSqlBridge =
            open(requireNotNull(info.sourceDir), *info.splitSourceDirs.orEmpty(), options = options)

        @JvmStatic @JvmOverloads
        fun create(context: Context, options: ScanOptions = ScanOptions()): DexSqlBridge =
            open(context.applicationInfo, options)
    }

    private var closed = false

    fun query(sql: String): List<String> = execute(arrayOf(sql)).single().asList()

    fun findMethod(block: MethodQuery.() -> Unit): List<String> =
        query(MethodQuery().apply(block).statement())

    fun batch(block: QueryBatch.() -> Unit): Map<String, List<String>> {
        val queries = QueryBatch().apply(block).statements.toMap()
        val rows = execute(queries.values.toTypedArray())
        return queries.keys.withIndex().associate { (i, id) -> id to rows[i].asList() }
    }

    @Synchronized
    private fun execute(sql: Array<String>): Array<Array<String>> {
        check(!closed) { "Bridge is closed" }
        require(sql.size in 1..8192) { "Expected 1–8192 statements" }
        val scan = { Native.scan(paths, sql, options.threads, options.maxDexMiB, options.maxHits) }
        return options.cacheDir?.let { ResultCache(it).loadOrScan(paths, sql, options, scan) } ?: scan()
    }

    @Synchronized
    override fun close() { closed = true }
}

@DslMarker
annotation class DexSqlDsl

@DexSqlDsl
class QueryBatch internal constructor() {
    internal val statements = linkedMapOf<String, String>()

    fun sql(id: String, statement: String) {
        require(id.isNotBlank() && id !in statements) { "Blank or duplicate rule ID: $id" }
        statements[id] = statement
    }

    fun method(id: String, block: MethodQuery.() -> Unit) =
        sql(id, MethodQuery().apply(block).statement())
}

fun Map<String, List<String>>.requireUnique(id: String): String {
    val values = checkNotNull(this[id]) { "Missing rule: $id" }
    check(values.size == 1) { "Expected one result for $id, got ${values.size}" }
    return values.single()
}

/** Resolve a declared method without initializing its class. Compare the full JVM prototype. */
fun String.resolveMethod(loader: ClassLoader): Method {
    val owner = substringBefore("->")
    require(owner.startsWith('L') && owner.endsWith(';') && "->" in this && '(' in this) {
        "Expected a DEX method descriptor"
    }
    val type = Class.forName(owner.substring(1, owner.lastIndex).replace('/', '.'), false, loader)
    val member = substringAfter("->")
    return type.declaredMethods.singleOrNull { m ->
        m.name == member.substringBefore('(') &&
            m.name + m.parameterTypes.joinToString("", "(", ")") { descriptor(it.name) } +
                descriptor(m.returnType.name) == member
    } ?: throw NoSuchMethodException(this)
}
