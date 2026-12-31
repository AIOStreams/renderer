package io.github.aiostreams.renderer

import android.graphics.RectF
import android.os.Build
import android.os.Bundle
import android.text.InputType
import android.text.Selection
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.CompletionInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.ExtractedText
import android.view.inputmethod.ExtractedTextRequest
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import org.json.JSONArray
import org.json.JSONObject

/** From left, top, width and height, in the pixels the page is drawn in. */
internal fun area(json: JSONArray?): RectF {
    if (json == null) return RectF()
    val (left, top) = json.getDouble(0).toFloat() to json.getDouble(1).toFloat()
    return RectF(left, top, left + json.getDouble(2).toFloat(), top + json.getDouble(3).toFloat())
}

internal class OtherField(val id: Int, val kind: String, val autocomplete: String, val text: String, val area: RectF)

/** As `Field::to_json` in crates/browser describes it. Offsets count UTF-16 units. */
internal class Field(json: String) {
    private val all = JSONObject(json)
    val id = all.getInt("id")
    val kind: String = all.getString("kind")
    private val mode: String = all.getString("mode")
    val autocomplete: String = all.getString("autocomplete")
    private val enter: String = all.getString("enter")
    private val capitalize: String = all.getString("capitalize")
    val text: String = all.getString("text")
    val anchor = all.getInt("anchor")
    val focus = all.getInt("focus")
    val composing: IntArray? = all.optJSONArray("composing")?.let { intArrayOf(it.getInt(0), it.getInt(1)) }
    val area = area(all.getJSONArray("area"))
    val caret = area(all.getJSONArray("caret"))
    val others = all.getJSONArray("others").let { list ->
        (0 until list.length()).map { i ->
            val o = list.getJSONObject(i)
            OtherField(o.getInt("id"), o.getString("kind"), o.getString("autocomplete"), o.getString("text"), area(o.getJSONArray("area")))
        }
    }

    val start get() = minOf(anchor, focus)
    val end get() = maxOf(anchor, focus)

    /** Whether it is the same field, as the keyboard sees it, whatever its text. */
    fun isLike(other: Field?) = other != null && other.id == id && other.kind == kind && other.mode == mode && other.enter == enter

    fun describe(info: EditorInfo) {
        val words = when (capitalize) {
            "characters" -> InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS
            "words" -> InputType.TYPE_TEXT_FLAG_CAP_WORDS
            "sentences", "on" -> InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            else -> 0
        }
        info.inputType = when (mode.ifEmpty { kind }) {
            "password" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            "email" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
            "url" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            "tel" -> InputType.TYPE_CLASS_PHONE
            "number" -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL or InputType.TYPE_NUMBER_FLAG_SIGNED
            "decimal" -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL
            "numeric" -> InputType.TYPE_CLASS_NUMBER
            "textarea" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or words
            else -> InputType.TYPE_CLASS_TEXT or words
        }
        if (kind == "password" && mode == "numeric") {
            info.inputType = InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD
        }
        val action = when (enter.ifEmpty { if (kind == "search") "search" else "" }) {
            "go" -> EditorInfo.IME_ACTION_GO
            "search" -> EditorInfo.IME_ACTION_SEARCH
            "send" -> EditorInfo.IME_ACTION_SEND
            "next" -> EditorInfo.IME_ACTION_NEXT
            "previous" -> EditorInfo.IME_ACTION_PREVIOUS
            "enter" -> EditorInfo.IME_ACTION_NONE
            else -> EditorInfo.IME_ACTION_DONE
        }
        info.imeOptions = action or EditorInfo.IME_FLAG_NO_FULLSCREEN
        info.initialSelStart = start
        info.initialSelEnd = end
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) info.setInitialSurroundingText(text)
    }
}

/** The keyboard edits a copy of the field here at once, each change goes to the page, and the page's account [take]s over. */
internal class FieldConnection(
    private val view: View,
    field: Field,
    private val edit: (kind: Int, a: Int, b: Int, text: String?) -> Unit,
    private val paste: () -> Unit,
    private val cursorUpdates: (mode: Int) -> Unit,
) : BaseInputConnection(view, true) {
    var editedAt = 0L
        private set
    private val isMultiline = field.kind == "textarea"
    private var watcher: ExtractedTextRequest? = null

    init {
        take(field)
    }

    fun take(field: Field) {
        val copy = editable ?: return
        if (copy.toString() != field.text) copy.replace(0, copy.length, field.text)
        Selection.setSelection(copy, field.anchor.coerceAtMost(copy.length), field.focus.coerceAtMost(copy.length))
        val composing = field.composing
        if (composing == null) removeComposingSpans(copy) else setComposingRegionOnly(composing[0], composing[1])
        tellExtracted()
    }

    override fun getExtractedText(request: ExtractedTextRequest?, flags: Int): ExtractedText? {
        if (flags and InputConnection.GET_EXTRACTED_TEXT_MONITOR != 0) watcher = request
        return extracted()
    }

    private fun extracted(): ExtractedText? {
        val copy = editable ?: return null
        return ExtractedText().apply {
            text = copy.toString()
            partialStartOffset = -1
            partialEndOffset = -1
            selectionStart = Selection.getSelectionStart(copy)
            selectionEnd = Selection.getSelectionEnd(copy)
            if (!isMultiline) flags = ExtractedText.FLAG_SINGLE_LINE
        }
    }

    private fun tellExtracted() {
        val token = watcher?.token ?: return
        val text = extracted() ?: return
        view.context.getSystemService(InputMethodManager::class.java).updateExtractedText(view, token, text)
    }

    private fun setComposingRegionOnly(start: Int, end: Int) {
        val copy = editable ?: return
        if (start in 0..end && end <= copy.length) super.setComposingRegion(start, end)
    }

    private fun send(kind: Int, a: Int = 0, b: Int = 0, text: String? = null): Boolean {
        editedAt = android.os.SystemClock.uptimeMillis()
        edit(kind, a, b, text)
        tellExtracted()
        return true
    }

    override fun commitText(text: CharSequence, caret: Int): Boolean {
        super.commitText(text, caret)
        return send(INSERT, text = text.toString())
    }

    override fun setComposingText(text: CharSequence, caret: Int): Boolean {
        super.setComposingText(text, caret)
        // Android puts the caret relative to the composition's ends; the page takes it from its start.
        val inside = if (caret > 0) text.length + caret - 1 else caret
        return send(COMPOSE, inside.coerceIn(0, text.length), text = text.toString())
    }

    override fun finishComposingText(): Boolean {
        super.finishComposingText()
        return send(END_COMPOSE)
    }

    override fun setComposingRegion(start: Int, end: Int): Boolean {
        val copy = editable ?: return false
        val (from, to) = minOf(start, end).coerceIn(0, copy.length) to maxOf(start, end).coerceIn(0, copy.length)
        if (from == to) return finishComposingText()
        val caret = Selection.getSelectionEnd(copy)
        super.setComposingRegion(from, to)
        send(SELECT, from, to)
        return send(COMPOSE, (caret - from).coerceIn(0, to - from), text = copy.substring(from, to))
    }

    override fun deleteSurroundingText(before: Int, after: Int): Boolean {
        super.deleteSurroundingText(before, after)
        return send(DELETE_AROUND, before, after)
    }

    override fun deleteSurroundingTextInCodePoints(before: Int, after: Int): Boolean {
        val copy = editable ?: return false
        val (start, end) = Selection.getSelectionStart(copy) to Selection.getSelectionEnd(copy)
        val units = { from: Int, points: Int, ahead: Boolean ->
            var at = from
            repeat(points) {
                if (ahead && at < copy.length) at += Character.charCount(Character.codePointAt(copy, at))
                if (!ahead && at > 0) at -= Character.charCount(Character.codePointBefore(copy, at))
            }
            kotlin.math.abs(at - from)
        }
        return deleteSurroundingText(units(minOf(start, end), before, false), units(maxOf(start, end), after, true))
    }

    override fun setSelection(start: Int, end: Int): Boolean {
        super.setSelection(start, end)
        return send(SELECT, start, end)
    }

    override fun commitCompletion(completion: CompletionInfo): Boolean {
        val text = completion.text?.toString() ?: return false
        editable?.let { it.replace(0, it.length, text) }
        return send(SET_TEXT, text = text)
    }

    override fun performEditorAction(action: Int) = send(ACTION)

    override fun performContextMenuAction(id: Int) = when (id) {
        android.R.id.selectAll -> send(SELECT_ALL)
        android.R.id.copy -> send(COPY)
        android.R.id.cut -> send(CUT)
        android.R.id.paste, android.R.id.pasteAsPlainText -> true.also { paste() }
        else -> false
    }

    override fun performPrivateCommand(action: String?, data: Bundle?) = false

    override fun requestCursorUpdates(mode: Int) = true.also { cursorUpdates(mode) }

    companion object {
        const val INSERT = 0
        const val COMPOSE = 1
        const val END_COMPOSE = 2
        const val DELETE_AROUND = 3
        const val SELECT = 4
        const val SET_TEXT = 6
        const val COPY = 7
        const val CUT = 8
        const val PASTE = 9
        const val SELECT_ALL = 10
        const val ACTION = 11
    }
}
