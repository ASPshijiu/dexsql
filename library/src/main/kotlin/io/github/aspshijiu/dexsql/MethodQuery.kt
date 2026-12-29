package io.github.aspshijiu.dexsql

internal fun descriptor(name: String): String {
    require(name.isNotBlank()) { "Empty type" }
    val base = name.removeSuffix("[]")
    if (base != name) return "[" + descriptor(base)
    return when (name) {
        "boolean" -> "Z"
        "byte" -> "B"
        "char" -> "C"
        "short" -> "S"
        "int" -> "I"
        "long" -> "J"
        "float" -> "F"
        "double" -> "D"
        "void" -> "V"
        else -> when {
            name.length == 1 && name[0] in "ZBCSIJFDV" -> name
            name.startsWith('[') || name.startsWith('L') && name.endsWith(';') -> name.replace('.', '/')
            else -> "L" + name.replace('.', '/') + ";"
        }
    }
}

@DexSqlDsl
class MethodQuery internal constructor() {
    private val filters = mutableListOf<String>()
    private var params: String? = null
    private var result: String? = null

    private fun quoted(key: String, value: String) = "$key='${value.replace("'", "''")}'"
    private fun text(key: String, value: String) { filters += quoted(key, value) }

    fun name(value: String) = text("name", value)
    fun declaredClass(type: String) = text("class_descriptor", descriptor(type))
    fun extendsClass(type: String) = text("extends", descriptor(type))
    fun proto(value: String) = text("proto", value)

    fun paramTypes(vararg types: String) {
        require(params == null)
        params = types.joinToString("", "(", ")", transform = ::descriptor)
    }

    fun returnType(type: String) {
        require(result == null)
        result = descriptor(type)
    }

    fun paramCount(count: Int) { require(count >= 0); filters += "param_count=$count" }
    fun isStatic(value: Boolean = true) { filters += "static=$value" }
    fun isPublic(value: Boolean = true) { filters += "public=$value" }
    fun delegates() { filters += "delegates=true" }
    fun calls(target: String) = text("calls", target)
    fun calls(block: MethodQuery.() -> Unit) {
        filters += "calls IN (${MethodQuery().apply(block).statement()})"
    }
    fun reads(field: String) = text("reads", field)
    fun writes(field: String) = text("writes", field)
    fun usingStrings(vararg values: String) {
        require(values.isNotEmpty())
        values.forEach { text("contains_string", it) }
    }
    fun usingEqStrings(vararg values: String) {
        require(values.isNotEmpty())
        values.forEach { text("uses_string", it) }
    }
    fun usingNumbers(vararg values: Long) {
        require(values.isNotEmpty())
        values.forEach { filters += "number=$it" }
    }
    fun opcodes(vararg values: Int) {
        require(values.isNotEmpty() && values.all { it in 0..255 })
        text("opcodes", values.joinToString(" ") { it.toString(16) })
    }

    internal fun statement(): String {
        val conditions = filters.toMutableList()
        when {
            params != null && result != null -> conditions += quoted("proto", "$params$result")
            params != null -> conditions += quoted("param_descriptors", requireNotNull(params))
            result != null -> conditions += quoted("return_descriptor", requireNotNull(result))
        }
        require(conditions.isNotEmpty()) { "Specify at least one method predicate" }
        return "SELECT descriptor FROM methods WHERE " + conditions.joinToString(" AND ")
    }
}
