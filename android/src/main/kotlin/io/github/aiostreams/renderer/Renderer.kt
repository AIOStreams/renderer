package io.github.aiostreams.renderer

import android.content.res.AssetManager
import android.view.Surface

/** The native side of a page, which makes its calls back on the page's own thread. */
internal abstract class Renderer {
    abstract fun onMessage(message: String)

    abstract fun onLink(url: String)

    /** A file that isn't among the assets. */
    abstract fun onRead(path: String): ByteArray?

    /** The text field that has focus, or nulls without one. */
    abstract fun onField(kind: String?, text: String?, showsKeyboard: Boolean)

    abstract fun onFailed(reason: String)

    /** Gives the handle that the others take until [stop]. */
    external fun start(
        assets: AssetManager,
        folder: String,
        width: Int,
        height: Int,
        scale: Float,
        address: String,
        startScript: String,
        port: String,
        userAgent: String,
        language: String,
        cache: String,
        data: String,
        isSeeThrough: Boolean,
    ): Long

    external fun attach(handle: Long, surface: Surface, refreshRate: Float)
    external fun detach(handle: Long)
    external fun key(handle: Long, name: String, code: Int, isDown: Boolean, repeats: Int)
    external fun post(handle: Long, message: String)
    external fun type(handle: Long, value: String)

    /** In the pixels the page is drawn in. Without a width there is no hole. */
    external fun cut(
        handle: Long,
        left: Float,
        top: Float,
        width: Float,
        height: Float,
        topRadius: Float,
        bottomRadius: Float,
    )

    external fun stop(handle: Long)

    private companion object {
        init {
            System.loadLibrary("renderer")
        }
    }
}
