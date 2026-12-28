package com.nestgallery.viewer.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class PathScopeTest {
    private fun sys(path: String) = path.replace('/', File.separatorChar)

    @Test
    fun coversEveryRootButNotLookAlikes() {
        val s = PathScope(listOf(sys("/a/Photos"), sys("/b/Trips/")))
        assertTrue(sys("/a/Photos") in s)
        assertTrue(sys("/a/Photos/x/1.jpg") in s)
        assertTrue(sys("/b/Trips/2.jpg") in s)
        assertFalse(sys("/a/Photos2/1.jpg") in s)
        assertFalse(sys("/b/3.jpg") in s)
        assertEquals("(p = ? OR (p >= ? AND p < ?) OR p = ? OR (p >= ? AND p < ?))", s.where("p"))
        assertEquals(6, s.args.size)
    }

    @Test
    fun nothingMountedMatchesNothing() {
        val s = PathScope(emptyList())
        assertFalse(sys("/a/1.jpg") in s)
        assertEquals("(0)", s.where("p"))
        assertEquals(0, s.args.size)
    }
}
