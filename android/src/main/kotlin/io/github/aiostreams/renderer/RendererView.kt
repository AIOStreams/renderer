package io.github.aiostreams.renderer

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Insets
import android.graphics.Matrix
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.RectF
import android.hardware.display.DisplayManager
import android.os.Build
import android.os.SystemClock
import android.text.InputType
import android.util.Size
import android.util.SparseArray
import android.view.ActionMode
import android.view.InputDevice
import android.view.KeyEvent
import android.view.Menu
import android.view.MenuItem
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewStructure
import android.view.WindowInsets
import android.view.autofill.AutofillManager
import android.view.autofill.AutofillValue
import android.view.inputmethod.CompletionInfo
import android.view.inputmethod.CursorAnchorInfo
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

        fun onPickFiles(multiple: Boolean, accept: String) = onPickFiles(multiple)
    }

    private val keyboard = context.getSystemService(InputMethodManager::class.java)
    private val clipboard = context.getSystemService(ClipboardManager::class.java)
    private val autofill = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) context.getSystemService(AutofillManager::class.java) else null
    private val onTv = context.packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)

    /** What the page is drawn in: what a TV draws its menus at, or the view's own pixels elsewhere. */
    private var drawn = if (onTv) Size(TV_WIDTH, TV_HEIGHT) else displaySize(context)
    private val scale = if (onTv) TV_SCALE else resources.displayMetrics.density
    private var covered = Insets.NONE

    /** In the page's pixels. */
    private var keyboardHeight = 0f
    private var listener: Listener? = null

    @Volatile
    private var files: (String) -> ByteArray? = { null }
    private var field: Field? = null
    private var connection: FieldConnection? = null
    private var menu: ActionMode? = null

    /** In the view's pixels. */
    private val menuArea = RectF()

    private var cursorUpdates = 0
    private var handle = 0L
    private val renderer = object : Renderer() {
        override fun onMessage(message: String) = tell { listener?.onMessage(message) }

        override fun onLink(url: String) = tell { listener?.onLink(url) }

        override fun onRead(path: String) = files(path)

        override fun onFailed(reason: String) = tell { listener?.onFailed(reason) }

        override fun onField(json: String?) = tell { showField(json?.let(::Field)) }

        override fun onKeyboard(shows: Boolean) = tell { showKeyboard(shows) }

        override fun onEditMenu(area: String?) = tell { showMenu(area?.split(' ')?.map(String::toFloat)) }

        override fun onPickFiles(accept: String, multiple: Boolean) = tell { listener?.onPickFiles(multiple, accept) }

        override fun onCopy(text: String) = tell { clipboard.setPrimaryClip(ClipData.newPlainText(null, text)) }

        override fun onPaste() = tell { ifOpen { pasted(it, clipText()) } }
    }

    private val memory = object : ComponentCallbacks2 {
        // The UI going out of sight, or the app to the background, says nothing of memory.
        @Suppress("DEPRECATION")
        override fun onTrimMemory(level: Int) {
            val unseen = level == ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN || level == ComponentCallbacks2.TRIM_MEMORY_BACKGROUND
            if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW && !unseen) ifOpen(renderer::trimMemory)
        }

        override fun onConfigurationChanged(config: Configuration) = Unit

        @Deprecated("Deprecated in Java")
        override fun onLowMemory() = ifOpen(renderer::trimMemory)
    }

    private val displays = context.getSystemService(DisplayManager::class.java)
    private val displayChanges = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(id: Int) = Unit

        override fun onDisplayRemoved(id: Int) = Unit

        override fun onDisplayChanged(id: Int) {
            if (id == display?.displayId) ifOpen { renderer.setRefreshRate(it, refreshRate()) }
        }
    }

    init {
        holder.setFormat(PixelFormat.TRANSLUCENT)
        if (onTv) holder.setFixedSize(TV_WIDTH, TV_HEIGHT)
        holder.addCallback(this)
        setZOrderOnTop(true)
        isFocusable = true
        isFocusableInTouchMode = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) importantForAutofill = IMPORTANT_FOR_AUTOFILL_YES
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
            longPressMs = ViewConfiguration.getLongPressTimeout(),
        )
        resize()
        if (holder.surface.isValid) attach()
        requestFocus()
    }

    private fun resize() = ifOpen {
        val (top, right, bottom, left) = with(covered) { listOf(top, right, bottom, left).map(Int::toFloat) }
        renderer.resize(it, drawn.width, drawn.height, scale, top, right, bottom, left, keyboardHeight)
    }

    override fun onApplyWindowInsets(insets: WindowInsets): WindowInsets {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            // A TV's page keeps its own distance from the edges.
            val bars = if (onTv) Insets.NONE else insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            val typing = insets.getInsets(WindowInsets.Type.ime()).bottom * drawn.height / height.coerceAtLeast(1).toFloat()
            if (bars != covered || typing != keyboardHeight) {
                covered = bars
                keyboardHeight = typing
                resize()
            }
        }
        return super.onApplyWindowInsets(insets)
    }

    private fun attach() = ifOpen { renderer.attach(it, holder.surface, refreshRate()) }

    private fun refreshRate() = display?.refreshRate ?: DEFAULT_REFRESH_RATE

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

    private fun showField(next: Field?) {
        val last = field
        field = next
        tellAutofill(last, next)
        when {
            next == null -> {
                connection = null
                menu?.finish()
                keyboard.hideSoftInputFromWindow(windowToken, 0)
            }
            !next.isLike(last) -> keyboard.restartInput(this)
            else -> follow(next, last)
        }
    }

    private fun follow(next: Field, last: Field?) {
        val connection = connection ?: return
        removeCallbacks(followLater)
        if (SystemClock.uptimeMillis() - connection.editedAt < SETTLE_MS) {
            postDelayed(followLater, SETTLE_MS)
            return
        }
        val isRewritten = connection.editable?.toString() != next.text
        connection.take(next)
        if (isRewritten) {
            keyboard.restartInput(this)
        } else if (last == null || last.start != next.start || last.end != next.end || !last.composing.contentEquals(next.composing)) {
            val composing = next.composing ?: intArrayOf(-1, -1)
            keyboard.updateSelection(this, next.start, next.end, composing[0], composing[1])
        }
        if (cursorUpdates != 0) tellCursor(next)
    }

    private val followLater = Runnable { field?.let { follow(it, null) } }

    private fun showKeyboard(shows: Boolean) {
        if (!shows) {
            keyboard.hideSoftInputFromWindow(windowToken, 0)
            return
        }
        requestFocus()
        if (connection == null) keyboard.restartInput(this)
        keyboard.showSoftInput(this, 0)
    }

    private fun viewArea(area: RectF) =
        RectF(area.left * width / drawn.width, area.top * height / drawn.height, area.right * width / drawn.width, area.bottom * height / drawn.height)

    private fun tellCursor(field: Field) {
        val caret = viewArea(field.caret)
        val corner = IntArray(2).also(::getLocationOnScreen)
        val about = CursorAnchorInfo.Builder()
            .setSelectionRange(field.start, field.end)
            .setInsertionMarkerLocation(caret.left, caret.top, caret.bottom, caret.bottom, CursorAnchorInfo.FLAG_HAS_VISIBLE_REGION)
            .setMatrix(Matrix().apply { setTranslate(corner[0].toFloat(), corner[1].toFloat()) })
        field.composing?.let { (start, end) -> about.setComposingText(start, field.text.substring(start, end)) }
        keyboard.updateCursorAnchorInfo(this, about.build())
        if (cursorUpdates and InputConnection.CURSOR_UPDATE_MONITOR == 0) cursorUpdates = 0
    }

    private fun clipText() = clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()

    private fun edit(kind: Int, text: String? = null) = ifOpen { renderer.edit(it, kind, 0, 0, text) }

    private fun pasteHere() {
        edit(FieldConnection.PASTE, clipText() ?: return)
    }

    private fun showMenu(area: List<Float>?) {
        if (area == null || area.size < 4 || field == null) {
            menu?.finish()
            return
        }
        menuArea.set(viewArea(RectF(area[0], area[1], area[0] + area[2], area[1] + area[3])))
        menu?.let {
            it.invalidate()
            it.invalidateContentRect()
            return
        }
        menu = startActionMode(menuChoices, ActionMode.TYPE_FLOATING)
    }

    private val menuChoices = object : ActionMode.Callback2() {
        override fun onCreateActionMode(mode: ActionMode, menu: Menu) = onPrepareActionMode(mode, menu)

        override fun onPrepareActionMode(mode: ActionMode, menu: Menu): Boolean {
            val field = field ?: return false
            menu.clear()
            // A password's selection isn't for copying.
            if (field.start != field.end && field.kind != "password") {
                menu.add(Menu.NONE, android.R.id.cut, 0, android.R.string.cut)
                menu.add(Menu.NONE, android.R.id.copy, 1, android.R.string.copy)
            }
            if (clipboard.hasPrimaryClip()) menu.add(Menu.NONE, android.R.id.paste, 2, android.R.string.paste)
            if (field.text.isNotEmpty() && field.end - field.start < field.text.length) {
                menu.add(Menu.NONE, android.R.id.selectAll, 3, android.R.string.selectAll)
            }
            return true
        }

        override fun onActionItemClicked(mode: ActionMode, item: MenuItem): Boolean {
            when (item.itemId) {
                android.R.id.cut -> edit(FieldConnection.CUT)
                android.R.id.copy -> edit(FieldConnection.COPY)
                android.R.id.paste -> pasteHere()
                // The page shows the menu again for what is selected now.
                android.R.id.selectAll -> return true.also { edit(FieldConnection.SELECT_ALL) }
            }
            mode.finish()
            return true
        }

        override fun onDestroyActionMode(mode: ActionMode) {
            menu = null
        }

        override fun onGetContentRect(mode: ActionMode, view: View, outRect: Rect) = menuArea.roundOut(outRect)
    }

    private fun tellAutofill(last: Field?, next: Field?) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = autofill ?: return
        if (last != null && last.id != next?.id) manager.notifyViewExited(this, last.id)
        if (next == null || next.autocomplete == "off") return
        if (last?.id != next.id) manager.notifyViewEntered(this, next.id, viewArea(next.area).let { r -> Rect().also(r::roundOut) })
        else if (last.text != next.text) manager.notifyValueChanged(this, next.id, AutofillValue.forText(next.text))
    }

    override fun onProvideAutofillVirtualStructure(structure: ViewStructure, flags: Int) {
        val field = field
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O || field == null) return super.onProvideAutofillVirtualStructure(structure, flags)
        val all = listOf(OtherField(field.id, field.kind, field.autocomplete, field.text, field.area)) + field.others
        val described = all.filter { it.autocomplete != "off" }
        val parent = structure.autofillId ?: return
        structure.setClassName(javaClass.name)
        structure.childCount = described.size
        described.forEachIndexed { i, other ->
            val child = structure.newChild(i)
            val area = viewArea(other.area)
            child.setAutofillId(parent, other.id)
            child.setAutofillType(View.AUTOFILL_TYPE_TEXT)
            child.setAutofillValue(AutofillValue.forText(other.text))
            autofillHint(other)?.let { child.setAutofillHints(arrayOf(it)) }
            if (other.kind == "password") {
                child.setInputType(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD)
                child.setDataIsSensitive(true)
            }
            child.setDimens(area.left.toInt(), area.top.toInt(), 0, 0, area.width().toInt(), area.height().toInt())
            child.setVisibility(View.VISIBLE)
            child.setFocused(other.id == field.id)
            child.setHtmlInfo(
                child.newHtmlInfoBuilder("input")
                    .addAttribute("type", other.kind)
                    .addAttribute("autocomplete", other.autocomplete)
                    .build(),
            )
        }
    }

    override fun autofill(values: SparseArray<AutofillValue>) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val filled = (0 until values.size()).mapNotNull { i ->
            values.valueAt(i).takeIf { it.isText }?.let { values.keyAt(i).toString() to it.textValue.toString() }
        }
        ifOpen { renderer.fill(it, filled.map { f -> f.first }.toTypedArray(), filled.map { f -> f.second }.toTypedArray()) }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        context.applicationContext.registerComponentCallbacks(memory)
        displays.registerDisplayListener(displayChanges, null)
    }

    override fun onVisibilityAggregated(isVisible: Boolean) {
        super.onVisibilityAggregated(isVisible)
        ifOpen { renderer.setHidden(it, !isVisible) }
    }

    override fun onDetachedFromWindow() {
        context.applicationContext.unregisterComponentCallbacks(memory)
        displays.unregisterDisplayListener(displayChanges)
        super.onDetachedFromWindow()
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
        val held = listOf(event.isShiftPressed, event.isCtrlPressed, event.isAltPressed, event.isMetaPressed)
        val modifiers = held.foldIndexed(0) { bit, all, isHeld -> if (isHeld) all or (1 shl bit) else all }
        ifOpen { renderer.key(it, key.name, key.code, event.action == KeyEvent.ACTION_DOWN, event.repeatCount, modifiers) }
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
        val edit = { kind: Int, a: Int, b: Int, text: String? -> ifOpen { renderer.edit(it, kind, a, b, text) } }
        val cursor = { mode: Int ->
            cursorUpdates = mode
            if (mode and InputConnection.CURSOR_UPDATE_IMMEDIATE != 0) this.field?.let(::tellCursor)
        }
        return FieldConnection(this, field, edit, ::pasteHere, cursor).also { connection = it }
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

        /** How long the page's account of a field waits after the keyboard changed it, as the page may be behind. */
        private const val SETTLE_MS = 300L

        private fun autofillHint(field: OtherField): String? = with(field.autocomplete) {
            when {
                contains("username") -> View.AUTOFILL_HINT_USERNAME
                contains("new-password") -> "newPassword"
                contains("one-time-code") -> "smsOTPCode"
                contains("current-password") || field.kind == "password" -> View.AUTOFILL_HINT_PASSWORD
                contains("email") || field.kind == "email" -> View.AUTOFILL_HINT_EMAIL_ADDRESS
                contains("tel") || field.kind == "tel" -> View.AUTOFILL_HINT_PHONE
                else -> null
            }
        }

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
