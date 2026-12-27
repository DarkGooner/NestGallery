package org.videolan.libvlc

/** The event names the shared video player listens for; VlcPlayerController sends them. */
class MediaPlayer {
    class Event(val type: Int) {
        companion object {
            const val Opening = 258; const val Buffering = 259; const val Playing = 260; const val Paused = 261; const val Stopped = 262
            const val EndReached = 265; const val EncounteredError = 266; const val Vout = 274
            const val ESAdded = 276; const val ESDeleted = 277; const val ESSelected = 278
        }
    }
}
