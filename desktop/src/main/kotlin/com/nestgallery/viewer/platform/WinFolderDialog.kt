package com.nestgallery.viewer.platform

import com.sun.jna.Function
import com.sun.jna.Native
import com.sun.jna.Pointer
import com.sun.jna.WString
import com.sun.jna.platform.win32.Guid
import com.sun.jna.platform.win32.Ole32
import com.sun.jna.platform.win32.WTypes
import com.sun.jna.ptr.IntByReference
import com.sun.jna.ptr.PointerByReference
import com.sun.jna.win32.StdCallLibrary
import java.io.File

/** Vista-and-later IFileOpenDialog in folder mode, called through its COM vtable. */
internal object WinFolderDialog {
    private interface Shell : StdCallLibrary {
        fun SHCreateItemFromParsingName(path: WString, ctx: Pointer?, iid: Guid.REFIID, out: PointerByReference): Int
    }

    private class Com(val p: Pointer) {
        fun call(index: Int, vararg args: Any?): Int =
            Function.getFunction(p.getPointer(0).getPointer(index.toLong() * Native.POINTER_SIZE), Function.ALT_CONVENTION)
                .invokeInt(arrayOf<Any?>(p, *args))
        fun release() { call(2) }
    }

    fun pick(title: String, start: File?): File? {
        var result: File? = null
        var error: Throwable? = null
        val owner = MainWindow.frame?.let { runCatching { Native.getComponentPointer(it) }.getOrNull() }
        // its own single-threaded COM apartment
        Thread({ try { result = show(title, start, owner) } catch (t: Throwable) { error = t } }, "folder-dialog").apply { start(); join() }
        error?.let { throw it }
        return result
    }

    private fun show(title: String, start: File?, owner: Pointer?): File? {
        val ole = Ole32.INSTANCE
        ole.CoInitializeEx(null, 2)
        try {
            val out = PointerByReference()
            val hr = ole.CoCreateInstance(Guid.CLSID("{DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7}"), null, WTypes.CLSCTX_INPROC_SERVER,
                Guid.IID("{D57C7288-D4AD-4768-BE02-9D969532D960}"), out)
            check(hr.toInt() == 0) { "folder dialog unavailable (0x%08x)".format(hr.toInt()) }
            val dlg = Com(out.value)
            try {
                val opts = IntByReference()
                dlg.call(10, opts)                                            // GetOptions
                dlg.call(9, opts.value or 0x20 or 0x40 or 0x800)              // PICKFOLDERS | FORCEFILESYSTEM | PATHMUSTEXIST
                dlg.call(17, WString(title))                                  // SetTitle
                if (start?.isDirectory == true) {
                    val item = PointerByReference()
                    val shell = Native.load("shell32", Shell::class.java)
                    if (shell.SHCreateItemFromParsingName(WString(start.path), null,
                            Guid.REFIID(Guid.IID("{43826D1E-E718-42EE-BC55-A1E261C37BFE}")), item) == 0) {
                        dlg.call(12, item.value); Com(item.value).release()   // SetFolder
                    }
                }
                if (dlg.call(3, owner) != 0) return null                      // Show: cancelled
                val item = PointerByReference()
                if (dlg.call(20, item) != 0) return null                      // GetResult
                val si = Com(item.value)
                try {
                    val name = PointerByReference()
                    if (si.call(5, 0x80058000.toInt(), name) != 0) return null   // GetDisplayName(SIGDN_FILESYSPATH)
                    return File(name.value.getWideString(0)).also { ole.CoTaskMemFree(name.value) }
                } finally { si.release() }
            } finally { dlg.release() }
        } finally { ole.CoUninitialize() }
    }
}
