package com.nestgallery.viewer.data

import java.io.File

/**
 * "Everything under this folder" for the scan databases: path == folder OR folder/ <= path < folder0 ('0' is the
 * character right after '/'). Unlike LIKE it is case-exact, can use the b-tree index, and doesn't treat '_' or '%' in
 * folder names as wildcards. The Windows app's top level stands for several folders at once: the mounted ones.
 */
internal class PathScope(roots: List<String>) {
    private val roots = roots.map { it.trimEnd(File.separatorChar, '/') }
    private val prefixes = this.roots.map { it + File.separatorChar }

    fun where(column: String): String =
        if (roots.isEmpty()) "(0)" else roots.joinToString(" OR ", "(", ")") { "$column = ? OR ($column >= ? AND $column < ?)" }

    val args: Array<String> = this.roots.flatMap { listOf(it, "$it${File.separatorChar}", "$it${File.separatorChar + 1}") }.toTypedArray()

    operator fun contains(path: String) = roots.indices.any { path == roots[it] || path.startsWith(prefixes[it]) }

    companion object { fun of(folderPath: String) = PathScope(Platform.scopeRoots(folderPath)) }
}
