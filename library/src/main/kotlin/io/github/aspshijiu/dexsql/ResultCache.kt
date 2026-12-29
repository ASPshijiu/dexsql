package io.github.aspshijiu.dexsql

import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.DigestInputStream
import java.security.DigestOutputStream
import java.security.MessageDigest

/** One file per exact batch. Cache I/O failures must never change the scan result. */
internal class ResultCache(private val dir: File) {
    private val maxBytes = 8L * 1024 * 1024
    private fun digest() = MessageDigest.getInstance("SHA-256")

    private fun key(paths: Array<String>, sql: Array<String>, options: ScanOptions): ByteArray {
        val hash = digest()
        fun part(s: String) {
            val bytes = s.toByteArray()
            hash.update("${bytes.size}:".toByteArray())
            hash.update(bytes)
        }
        part("dexsql-android/0.1.0-dev/cache-v1")
        part("${options.threads}/${options.maxDexMiB}/${options.maxHits}")
        part(paths.size.toString())
        val buffer = ByteArray(128 * 1024)
        for (path in paths) {
            val file = File(path)
            part(file.length().toString())
            file.inputStream().use { input ->
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    hash.update(buffer, 0, n)
                }
            }
        }
        sql.forEach { part(it) }
        return hash.digest()
    }

    private fun read(file: File, key: ByteArray, size: Int, limit: Int): Array<Array<String>>? {
        if (file.length() !in 32..maxBytes) return null
        val hash = digest().apply { update(key) }
        val stream = DigestInputStream(file.inputStream().buffered(), hash)
        return DataInputStream(stream).use { input ->
            var remaining = minOf(limit, (maxBytes / 2).toInt())
            val groups = Array(size) {
                val count = input.readInt()
                if (count !in 0..remaining) return null
                remaining -= count
                Array(count) { input.readUTF() }
            }
            stream.on(false)
            val checksum = ByteArray(32)
            input.readFully(checksum)
            groups.takeIf { input.read() == -1 && checksum.contentEquals(hash.digest()) }
        }
    }

    private fun save(file: File, key: ByteArray, rows: Array<Array<String>>) {
        dir.mkdirs()
        val tmp = File.createTempFile("dexsql-", ".tmp", dir)
        try {
            val hash = digest().apply { update(key) }
            val stream = DigestOutputStream(tmp.outputStream().buffered(), hash)
            DataOutputStream(stream).use { out ->
                for (group in rows) {
                    out.writeInt(group.size)
                    for (descriptor in group) {
                        out.writeUTF(descriptor)
                        if (out.size() > maxBytes - 32) return
                    }
                }
                stream.on(false)
                out.write(hash.digest())
                if (out.size() > maxBytes) return
            }
            Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
        } finally {
            tmp.delete()
        }
    }

    fun loadOrScan(
        paths: Array<String>, sql: Array<String>, options: ScanOptions, scan: () -> Array<Array<String>>,
    ): Array<Array<String>> {
        val key = try { key(paths, sql, options) } catch (_: IOException) { return scan() }
        val file = File(dir, key.joinToString("") { "%02x".format(it) } + ".dqs")
        try {
            read(file, key, sql.size, options.maxHits)?.let { return it }
        } catch (_: IOException) {
            // A truncated file is a miss.
        }
        val result = scan()
        try {
            save(file, key, result)
        } catch (_: IOException) {
            // Storage is optional.
        }
        return result
    }
}
