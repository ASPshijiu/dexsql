package io.github.aspshijiu.dexsql

internal object Native {
    init { System.loadLibrary("dexsql_android") }

    external fun scan(
        paths: Array<String>, queries: Array<String>, threads: Int,
        maxDexMiB: Int, maxHits: Int,
    ): Array<Array<String>>
}
