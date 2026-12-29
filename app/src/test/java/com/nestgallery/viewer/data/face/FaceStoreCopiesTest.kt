package com.nestgallery.viewer.data.face

import org.junit.Assert.assertEquals
import org.junit.Test

class FaceStoreCopiesTest {
    private fun e(i: Int) = FloatArray(FaceMath.EMBED_DIM).also { it[i] = 1f }

    @Test
    fun copiesFollowOneOfThem() {
        val s = FaceStore()
        // an archived photo with two faces, its extracted copy, another photo, and one of unknown content
        val a = listOf(s.add(1, "/g/images.rpa/a.png", 0, 1f, e(0), "A"), s.add(2, "/g/images.rpa/a.png", 0, 1f, e(1), "A"))
        val b = listOf(s.add(3, "/g/x/a.png", 0, 1f, e(0), "A"), s.add(4, "/g/x/a.png", 0, 1f, e(1), "A"))
        val c = s.add(5, "/g/b.png", 0, 1f, e(2), "B")
        val d = s.add(6, "/g/c.png", 0, 1f, e(2), "")
        assertEquals(mapOf(a[0] to b[0], a[1] to b[1]), s.copies())          // the ordinary file stands for both
        assertEquals(3, s.countPhotos(intArrayOf(a[0], b[0], c, d)))

        s.setPerson(a[0], 7L)                                                 // unless only the other one has a person
        assertEquals(mapOf(b[0] to a[0], b[1] to a[1]), s.copies())

        s.removeFile("/g/images.rpa/a.png")
        assertEquals(emptyMap<Int, Int>(), s.copies())
    }
}
