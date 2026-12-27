@file:Suppress("UNUSED_PARAMETER", "unused")
package com.nestgallery.viewer.ui

import android.app.Activity
import android.content.Context
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.nestgallery.viewer.data.DocEntry
import java.io.File

/** Picking photos for another app is an Android feature: on Windows [LocalPick] is always null. */
class PickRequest private constructor(val multiple: Boolean) {
    val picked = mutableListOf<File>()
    val what = ""
    fun accepts(entry: DocEntry) = false
    fun toggle(file: File) {}
    fun tap(entry: DocEntry, context: Context) {}
}
val LocalPick = compositionLocalOf<PickRequest?> { null }
fun Activity.returnPicked(files: List<File>) {}
fun Context.hostActivity(): Activity? = null
@Composable fun BoxScope.PickMark(entry: DocEntry, alignment: Alignment = Alignment.TopStart, padding: Dp = 4.dp) {}
@Composable fun PickHintBar(pick: PickRequest) {}
