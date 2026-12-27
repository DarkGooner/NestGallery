@file:Suppress("unused", "PropertyName")
package android.app

import android.content.ContextWrapper
import android.view.Window

/** Never instantiated: "is there an activity" is always no on the desktop. */
class Activity private constructor() : ContextWrapper() { val window = Window(); var requestedOrientation = 0 }
