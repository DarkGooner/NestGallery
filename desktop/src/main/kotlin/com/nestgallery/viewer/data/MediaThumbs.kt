package com.nestgallery.viewer.data

/** What the grids show for an item: the file itself (thumbnails are cached by Pictures). */
fun MediaItem.thumb() = entry.file
