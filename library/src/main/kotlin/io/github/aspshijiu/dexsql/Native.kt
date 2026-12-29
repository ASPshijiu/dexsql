package io.github.aspshijiu.dexsql

internal object Native {
    init { System.loadLibrary("dexsql_android") }

    external fun select(
        paths: Array<String>, sql: String, args: Array<out String>,
        maxDexMiB: Int, maxRows: Int,
    ): Array<Array<String?>>

    external fun scan(
        paths: Array<String>, queries: Array<String>, threads: Int,
        maxDexMiB: Int, maxHits: Int,
    ): Array<Array<String>>
}
