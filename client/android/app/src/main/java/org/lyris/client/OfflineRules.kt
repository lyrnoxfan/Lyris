package org.lyris.client

import android.content.Context
import java.io.File
import java.io.FileOutputStream
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption
import java.util.zip.CRC32
import java.util.zip.ZipFile

/**
 * Extract only two fixed entries. The ZIP CRC and size avoid redundant writes.
 * The core separately verifies pinned SHA-256 before using either index.
 * Publish the stamp last so an interrupted update is retried before core startup.
 */
internal object OfflineRules {
    private val names = listOf("domains.idx", "networks.idx")
    private const val MAXIMUM = 64L * 1024 * 1024

    fun install(ctx: Context) = install(ctx.noBackupFilesDir, File(ctx.applicationInfo.sourceDir))

    @Synchronized fun install(base: File, apk: File) {
        ZipFile(apk).use { archive ->
            val entries = names.map { name ->
                requireNotNull(archive.getEntry("assets/rules/mainland/$name")).also {
                    require(it.size in 1L..MAXIMUM && it.crc >= 0)
                }
            }
            val dir = directory(directory(base, "rules"), "mainland")
            val stamp = File(dir, ".assets")
            val targets = names.map { File(dir, it) }
            for (file in targets + stamp) {
                require(!Files.isSymbolicLink(file.toPath()))
                require(!file.exists() || Files.isRegularFile(file.toPath(), LinkOption.NOFOLLOW_LINKS))
            }
            val index = entries.joinToString("|") { "${it.size}:${it.crc}" }
            if (stamp.isFile && stamp.length() <= 128 && stamp.readText() == index &&
                targets.indices.all { targets[it].length() == entries[it].size }) return

            Files.deleteIfExists(stamp.toPath())
            targets.forEachIndexed { i, file ->
                val entry = entries[i]
                replace(file) { out ->
                    val crc = CRC32()
                    val buffer = ByteArray(32 * 1024)
                    var size = 0L
                    archive.getInputStream(entry).use { input ->
                        while (true) {
                            val n = input.read(buffer)
                            if (n == -1) break
                            size += n
                            require(size <= entry.size)
                            out.write(buffer, 0, n)
                            crc.update(buffer, 0, n)
                        }
                    }
                    require(size == entry.size && entry.crc == crc.value)
                }
            }
            replace(stamp) { it.write(index.toByteArray()) }
        }
    }

    private fun directory(base: File, name: String): File {
        val dir = File(base, name)
        if (!dir.exists()) require(dir.mkdir())
        require(Files.isDirectory(dir.toPath(), LinkOption.NOFOLLOW_LINKS))
        return dir
    }

    private fun replace(file: File, write: (FileOutputStream) -> Unit) {
        val tmp = File.createTempFile("idx", ".tmp", file.parentFile)
        try {
            FileOutputStream(tmp).use {
                write(it)
                it.fd.sync()
            }
            Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
        } finally {
            tmp.delete()
        }
    }
}
