package com.nestgallery.viewer.data.nsfw
class NsfwScanService {
    companion object {
        fun formatEta(seconds: Long): String = when {
            seconds < 60 -> "$seconds s"
            seconds < 3600 -> "${(seconds + 30) / 60} min"
            else -> "%d h %02d min".format(seconds / 3600, seconds / 60 % 60)
        }
    }
}
