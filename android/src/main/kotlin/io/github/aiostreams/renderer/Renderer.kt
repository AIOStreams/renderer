package io.github.aiostreams.renderer

import android.content.res.AssetManager
import android.view.Surface

/** The native side of a page, which makes its calls back on the page's own thread. */
internal abstract class Renderer {
    abstract fun onMessage(message: String)

    abstract fun onLink(url: String)

    /** A file that isn't among the assets. */
    abstract fun onRead(path: String): ByteArray?

    /** As `Field::to_json` has it. */
    abstract fun onField(json: String?)

    abstract fun onKeyboard(shows: Boolean)

    /** Beside an area in the pixels the page is drawn in, as left, top, width and height, or null to hide it. */
    abstract fun onEditMenu(area: String?)

    abstract fun onFailed(reason: String)

    abstract fun onPickFiles(accept: String, multiple: Boolean)

    abstract fun onCopy(text: String)

    /** Answered by [pasted]. */
    abstract fun onPaste()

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
        /** 0 for none, 1 for a finger, 2 for a mouse. */
        pointer: Int,
        longPressMs: Int,
    ): Long

    external fun attach(handle: Long, surface: Surface, refreshRate: Float)
    external fun setRefreshRate(handle: Long, refreshRate: Float)
    external fun detach(handle: Long)

    /**
     * In the pixels the page is drawn in, with how many of those a CSS one is, what bars cover of each side and what
     * the keyboard covers of the bottom.
     */
    external fun resize(
        handle: Long,
        width: Int,
        height: Int,
        scale: Float,
        top: Float,
        right: Float,
        bottom: Float,
        left: Float,
        keyboard: Float,
    )
    /** modifiers as bits: 1 Shift, 2 Control, 4 Alt and 8 Meta. */
    external fun key(handle: Long, name: String, code: Int, isDown: Boolean, repeats: Int, modifiers: Int)

    /** In the pixels the page is drawn in. `kind` 0 to 2 for a mouse, a finger and a pen, `phase` 0 to 4 for down, move,
     * up, cancel and leave, `age` how many ms ago it was. */
    external fun pointer(handle: Long, id: Int, kind: Int, phase: Int, x: Float, y: Float, buttons: Int, age: Int)

    /** In the pixels the page is drawn in. */
    external fun wheel(handle: Long, x: Float, y: Float, dx: Float, dy: Float)
    external fun post(handle: Long, message: String)
    /**
     * Changes the focused field: `kind` counts from 0 through insert, compose, end composing, delete around, select,
     * replace, set the text, copy, cut, paste, select all and the action key, as `Edit` in `crates/browser` orders them.
     * Offsets count UTF-16 units.
     */
    external fun edit(handle: Long, kind: Int, a: Int, b: Int, text: String?)

    external fun pasted(handle: Long, text: String?)

    external fun fill(handle: Long, ids: Array<String>, values: Array<String>)

    /** Side by side, each a file. */
    external fun picked(handle: Long, names: Array<String>, kinds: Array<String>, contents: Array<ByteArray>)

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

    external fun setHidden(handle: Long, isHidden: Boolean)

    external fun trimMemory(handle: Long)

    external fun stop(handle: Long)

    private companion object {
        init {
            System.loadLibrary("renderer")
        }
    }
}
