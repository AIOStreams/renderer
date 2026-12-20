package io.github.aiostreams.renderer

import android.text.InputType
import android.text.Selection
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.CompletionInfo
import android.view.inputmethod.EditorInfo

/** The page's focused text field. */
internal class Field(val kind: String, val text: String) {
    fun describe(info: EditorInfo) {
        info.inputType = when (kind) {
            "password" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            "email" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
            "url" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            "tel" -> InputType.TYPE_CLASS_PHONE
            "number" -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL or InputType.TYPE_NUMBER_FLAG_SIGNED
            "decimal" -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL
            "numeric" -> InputType.TYPE_CLASS_NUMBER
            "textarea" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            else -> InputType.TYPE_CLASS_TEXT
        }
        val action = if (kind == "search") EditorInfo.IME_ACTION_SEARCH else EditorInfo.IME_ACTION_DONE
        info.imeOptions = action or EditorInfo.IME_FLAG_NO_FULLSCREEN
        info.initialSelStart = text.length
        info.initialSelEnd = text.length
    }
}

/** A field's text as the keyboard edits it, given to [onChange] whole after each change. */
internal class FieldConnection(
    view: View,
    field: Field,
    private val onChange: (String) -> Unit,
    private val onDone: () -> Unit,
) : BaseInputConnection(view, true) {
    private var depth = 0
    private var told = field.text

    init {
        replaceAll(field.text)
    }

    private fun replaceAll(text: CharSequence) {
        val all = editable ?: return
        all.replace(0, all.length, text)
        Selection.setSelection(all, all.length)
    }

    private fun tell() {
        val text = editable?.toString() ?: return
        if (depth > 0 || text == told) return
        told = text
        onChange(text)
    }

    override fun beginBatchEdit(): Boolean {
        depth++
        return true
    }

    override fun endBatchEdit(): Boolean {
        if (depth > 0) depth--
        tell()
        return depth > 0
    }

    override fun commitText(text: CharSequence, caret: Int) = super.commitText(text, caret).also { tell() }

    override fun setComposingText(text: CharSequence, caret: Int) = super.setComposingText(text, caret).also { tell() }

    override fun deleteSurroundingText(before: Int, after: Int) = super.deleteSurroundingText(before, after).also { tell() }

    override fun commitCompletion(completion: CompletionInfo): Boolean {
        replaceAll(completion.text ?: return false)
        tell()
        return true
    }

    override fun performEditorAction(action: Int): Boolean {
        onDone()
        return true
    }
}
