package com.nestgallery.viewer.ui
import androidx.compose.runtime.Composable
import java.io.File
/** Android's photo picker only; its menu entries are hidden on Windows. */
@Composable fun rememberPickerFavorites(): (List<File>, Boolean) -> Unit = { _, _ -> }
