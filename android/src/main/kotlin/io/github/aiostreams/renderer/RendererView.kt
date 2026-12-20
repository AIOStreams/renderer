package io.github.aiostreams.renderer

import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Insets
import android.graphics.PixelFormat
import android.graphics.RectF
import android.os.Build
import android.os.SystemClock
import android.util.Size
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowInsets
import android.view.inputmethod.CompletionInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import java.io.File
import java.util.Locale

/** A page from the app's assets. */
class WebPage(
    /** The assets folder its index.html is in. */
    val folder: String,
    /** Where it believes it was loaded from. */
    val address: String,
    val userAgent: String,
    /** The name on `window` of the port it posts messages to and hears them from. */
    val port: String,
    /** Runs before any script of its own. */
    val startScript: String = "",
    /** Files the app makes as it runs, by their path from the index.html. Called on the page's thread. */
    val files: (path: String) -> ByteArray? = { null },
)

/** `type` is its MIME type, or empty. */
class PickedFile(val name: String, val type: String, val bytes: ByteArray)

/**
 * Draws a web app's page over the rest of the window, which shows wherever the page has no background.
 * To be used on the main thread, where its [Listener] hears too.
 */
class RendererView(context: Context) : SurfaceView(context), SurfaceHolder.Callback {
    interface Listener {
        fun onMessage(message: String)

        /** The page follows a link to anywhere else. */
        fun onLink(url: String)

        /** The page can't be shown, now or any more. */
        fun onFailed(reason: String)

        /** The page asks for files, which go to [picked], none if none were picked. */
        fun onPickFiles(multiple: Boolean)
    }

    private val keyboard = context.getSystemService(InputMethodManager::class.java)
    private val onTv = context.packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)

    /** What the page is drawn in: what a TV draws its menus at, or the view's own pixels elsewhere. */
    private var drawn = if (onTv) Size(TV_WIDTH, TV_HEIGHT) else displaySize(context)
    private val scale = if (onTv) TV_SCALE else resources.displayMetrics.density
    private var covered = Insets.NONE
    private var listener: Listener? = null

    @Volatile
    private var files: (String) -> ByteArray? = { null }
    private var field: Field? = null
    private var handle = 0L
    private val renderer = object : Renderer() {
        override fun onMessage(message: String) = tell { listener?.onMessage(message) }

        override fun onLink(url: String) = tell { listener?.onLink(url) }

        override fun onRead(path: String) = files(path)

        override fun onFailed(reason: String) = tell { listener?.onFailed(reason) }

        override fun onField(kind: String?, text: String?, showsKeyboard: Boolean) =
            tell { showField(kind?.let { Field(it, text.orEmpty()) }, showsKeyboard) }

        override fun onPickFiles(multiple: Boolean) = tell { listener?.onPickFiles(multiple) }
    }

    init {
        holder.setFormat(PixelFormat.TRANSLUCENT)
        if (onTv) holder.setFixedSize(TV_WIDTH, TV_HEIGHT)
        holder.addCallback(this)
        setZOrderOnTop(true)
        isFocusable = true
        isFocusableInTouchMode = true
    }

    /** Loads a page, once for each view. */
    fun start(page: WebPage, listener: Listener) {
        check(handle == 0L) { "A page is open already" }
        this.listener = listener
        files = page.files
        handle = renderer.start(
            assets = context.applicationContext.assets,
            folder = page.folder,
            width = drawn.width,
            height = drawn.height,
            scale = scale,
            address = page.address,
            startScript = page.startScript,
            port = page.port,
            userAgent = page.userAgent,
            language = Locale.getDefault().toLanguageTag(),
            cache = File(context.cacheDir, "renderer").path,
            data = dataFolder(context).path,
            isSeeThrough = true,
            pointer = pointerKind(),
        )
        resize()
        if (holder.surface.isValid) attach()
        requestFocus()
    }

    private fun resize() = ifOpen {
        val (top, right, bottom, left) = with(covered) { listOf(top, right, bottom, left).map(Int::toFloat) }
        renderer.resize(it, drawn.width, drawn.height, scale, top, right, bottom, left)
    }

    override fun onApplyWindowInsets(insets: WindowInsets): WindowInsets {
        // A TV's page keeps its own distance from the edges.
        if (!onTv && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val next = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            if (next != covered) {
                covered = next
                resize()
            }
        }
        return super.onApplyWindowInsets(insets)
    }

    private fun attach() = ifOpen { renderer.attach(it, holder.surface, display?.refreshRate ?: DEFAULT_REFRESH_RATE) }

    /** Sends a message to the page's port. */
    fun send(message: String) = ifOpen { renderer.post(it, message) }

    /** How many of the view's pixels one of the page's is. */
    val pixelRatio: Float get() = width * scale / drawn.width

    /** Cuts a hole in the page for what is beneath it, in the view's pixels, or fills it in again. */
    fun cut(hole: RectF?, topRadius: Float = 0f, bottomRadius: Float = 0f) = ifOpen {
        val scale = drawn.width / width.toFloat()
        val area = RectF(hole ?: RectF())
        area.set(area.left * scale, area.top * scale, area.right * scale, area.bottom * scale)
        renderer.cut(it, area.left, area.top, area.width(), area.height(), topRadius * scale, bottomRadius * scale)
    }

    fun picked(files: List<PickedFile>) = ifOpen {
        renderer.picked(
            it,
            files.map { file -> file.name }.toTypedArray(),
            files.map { file -> file.type }.toTypedArray(),
            files.map { file -> file.bytes }.toTypedArray(),
        )
    }

    /** Offers words for the focused field above the keyboard. */
    fun showCompletions(words: List<String>) {
        val completions = words.mapIndexed { i, word -> CompletionInfo(i.toLong(), i, word) }
        keyboard.displayCompletions(this, completions.toTypedArray())
    }

    /** Ends the page, after which nothing more is heard from it. */
    fun stop() = ifOpen {
        handle = 0
        listener = null
        renderer.stop(it)
    }

    private inline fun ifOpen(action: (Long) -> Unit) {
        if (handle != 0L) action(handle)
    }

    private fun tell(event: () -> Unit) {
        post { ifOpen { event() } }
    }

    private fun showField(next: Field?, showsKeyboard: Boolean) {
        val last = field
        field = next
        if (next == null) {
            keyboard.hideSoftInputFromWindow(windowToken, 0)
        } else if (showsKeyboard || last?.kind != next.kind) {
            keyboard.restartInput(this)
            if (showsKeyboard) keyboard.showSoftInput(this, 0)
        }
    }

    override fun surfaceCreated(holder: SurfaceHolder) = Unit

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        val next = Size(width, height)
        if (!onTv && next != drawn) {
            drawn = next
            resize()
        }
        attach()
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) = ifOpen { renderer.detach(it) }

    override fun onKeyDown(code: Int, event: KeyEvent) = sendKey(event) || super.onKeyDown(code, event)

    override fun onKeyUp(code: Int, event: KeyEvent) = sendKey(event) || super.onKeyUp(code, event)

    private fun sendKey(event: KeyEvent): Boolean {
        val key = Key.of(event) ?: return false
        ifOpen { renderer.key(it, key.name, key.code, event.action == KeyEvent.ACTION_DOWN, event.repeatCount) }
        return true
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val phase = when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> DOWN
            MotionEvent.ACTION_MOVE -> MOVE
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> UP
            MotionEvent.ACTION_CANCEL -> CANCEL
            else -> return false
        }
        val only = if (phase == DOWN || phase == UP) event.actionIndex else -1
        for (i in 0 until event.pointerCount) if (only < 0 || i == only) sendPointer(event, i, phase)
        return true
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (!event.isFromSource(InputDevice.SOURCE_CLASS_POINTER)) return super.onGenericMotionEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> sendPointer(event, 0, MOVE)
            MotionEvent.ACTION_HOVER_EXIT -> sendPointer(event, 0, LEAVE)
            MotionEvent.ACTION_SCROLL -> ifOpen {
                val across = event.getAxisValue(MotionEvent.AXIS_HSCROLL) * WHEEL_STEP * scale
                val down = -event.getAxisValue(MotionEvent.AXIS_VSCROLL) * WHEEL_STEP * scale
                renderer.wheel(it, pageX(event.x), pageY(event.y), across, down)
            }
            else -> return super.onGenericMotionEvent(event)
        }
        return true
    }

    private fun sendPointer(event: MotionEvent, index: Int, phase: Int) = ifOpen {
        val kind = when (event.getToolType(index)) {
            MotionEvent.TOOL_TYPE_MOUSE -> MOUSE
            MotionEvent.TOOL_TYPE_STYLUS, MotionEvent.TOOL_TYPE_ERASER -> PEN
            else -> FINGER
        }
        // A page sees a finger that is down as its first button, which Android doesn't count.
        val buttons = when {
            kind == MOUSE -> event.buttonState
            phase == UP || phase == CANCEL -> 0
            else -> 1
        }
        val (x, y) = pageX(event.getX(index)) to pageY(event.getY(index))
        val age = (SystemClock.uptimeMillis() - event.eventTime).toInt()
        renderer.pointer(it, event.getPointerId(index), kind, phase, x, y, buttons, age)
    }

    private fun pointerKind(): Int {
        val sources = InputDevice.getDeviceIds().fold(0) { all, id -> all or (InputDevice.getDevice(id)?.sources ?: 0) }
        val has = { source: Int -> (sources and source) == source }
        return when {
            has(InputDevice.SOURCE_TOUCHSCREEN) -> 1
            has(InputDevice.SOURCE_MOUSE) || has(InputDevice.SOURCE_STYLUS) -> 2
            else -> 0
        }
    }

    private fun pageX(x: Float) = x * drawn.width / width
    private fun pageY(y: Float) = y * drawn.height / height

    override fun onCheckIsTextEditor() = field != null

    override fun onCreateInputConnection(info: EditorInfo): InputConnection? {
        val field = field ?: return null
        field.describe(info)
        return FieldConnection(
            this,
            field,
            onChange = { text -> ifOpen { renderer.type(it, text) } },
            onDone = { keyboard.hideSoftInputFromWindow(windowToken, 0) },
        )
    }

    companion object {
        /** What a TV draws its menus at, and how many of those pixels a CSS one is. */
        private const val TV_WIDTH = 1920
        private const val TV_HEIGHT = 1080
        private const val TV_SCALE = 1.5f
        private const val DEFAULT_REFRESH_RATE = 60f

        private const val MOUSE = 0
        private const val FINGER = 1
        private const val PEN = 2
        private const val DOWN = 0
        private const val MOVE = 1
        private const val UP = 2
        private const val CANCEL = 3
        private const val LEAVE = 4

        /** In CSS pixels. */
        private const val WHEEL_STEP = 100

        /** Until the view has a size of its own. */
        private fun displaySize(context: Context): Size {
            val metrics = context.resources.displayMetrics
            return Size(metrics.widthPixels, metrics.heightPixels)
        }

        private fun dataFolder(context: Context) = File(context.filesDir, "renderer")

        /** What the last page left in `localStorage`, as a list of pairs in JSON. */
        fun savedStorage(context: Context): String? =
            File(dataFolder(context), "storage.json").takeIf(File::exists)?.readText()
    }
}
