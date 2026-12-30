package com.sujinn.app

import android.content.Context
import java.io.File
import java.util.concurrent.TimeUnit

data class GuestPaths(val tawcroot: File, val rootfs: File)

object GuestSmoke {
    private val guestAssets = listOf("bin/hello", "bin/hold")

    fun prepare(context: Context): GuestPaths {
        val rootfs = File(context.filesDir, "rootfs")
        File(rootfs, "tmp").mkdirs()
        for (rel in guestAssets) {
            val dest = File(rootfs, rel)
            dest.parentFile?.mkdirs()
            context.assets.open("rootfs/$rel").use { input ->
                dest.outputStream().use { out -> input.copyTo(out) }
            }
            dest.setExecutable(true, false)
        }
        val tawcroot = File(context.applicationInfo.nativeLibraryDir, "libtawcroot.so")
        return GuestPaths(tawcroot, rootfs)
    }

    private fun command(context: Context, program: String): ProcessBuilder {
        val paths = prepare(context)
        val pb = ProcessBuilder(
            paths.tawcroot.absolutePath,
            "-r",
            paths.rootfs.absolutePath,
            "--",
            program,
        )
        pb.directory(File(paths.rootfs, "tmp"))
        pb.redirectErrorStream(true)
        pb.environment().apply {
            clear()
            put("TMPDIR", File(paths.rootfs, "tmp").absolutePath)
        }
        return pb
    }

    fun runHello(context: Context): String {
        val paths = prepare(context)
        if (!paths.tawcroot.exists()) {
            return "libtawcroot.so 不存在: ${paths.tawcroot} (nativeLibraryDir=${context.applicationInfo.nativeLibraryDir})"
        }
        if (!paths.tawcroot.canExecute()) {
            return "libtawcroot.so 不可执行: ${paths.tawcroot}"
        }
        val process = command(context, "/bin/hello").start()
        val out = StringBuffer()
        val drain = Thread {
            process.inputStream.bufferedReader().use { reader ->
                out.append(reader.readText())
            }
        }
        drain.start()
        val finished = process.waitFor(15, TimeUnit.SECONDS)
        if (!finished) {
            process.destroyForcibly()
        }
        drain.join(1000)
        if (!finished) {
            return "超时（15s）\n$out"
        }
        return "exit=${process.exitValue()}\n$out"
    }

    fun startHold(context: Context): Process = command(context, "/bin/hold").start()
}
