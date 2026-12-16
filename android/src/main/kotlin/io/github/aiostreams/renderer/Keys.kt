package io.github.aiostreams.renderer

import android.view.KeyEvent

/** A key as a page knows it, by `KeyboardEvent.key` and `keyCode`. */
internal class Key(val name: String, val code: Int) {
    companion object {
        private val NAMED = mapOf(
            KeyEvent.KEYCODE_DPAD_UP to Key("ArrowUp", 38),
            KeyEvent.KEYCODE_DPAD_DOWN to Key("ArrowDown", 40),
            KeyEvent.KEYCODE_DPAD_LEFT to Key("ArrowLeft", 37),
            KeyEvent.KEYCODE_DPAD_RIGHT to Key("ArrowRight", 39),
            KeyEvent.KEYCODE_DPAD_CENTER to Key("Enter", 13),
            KeyEvent.KEYCODE_ENTER to Key("Enter", 13),
            KeyEvent.KEYCODE_NUMPAD_ENTER to Key("Enter", 13),
            KeyEvent.KEYCODE_DEL to Key("Backspace", 8),
            KeyEvent.KEYCODE_FORWARD_DEL to Key("Delete", 46),
            KeyEvent.KEYCODE_TAB to Key("Tab", 9),
            KeyEvent.KEYCODE_ESCAPE to Key("Escape", 27),
            KeyEvent.KEYCODE_SPACE to Key(" ", 32),
            KeyEvent.KEYCODE_PAGE_UP to Key("PageUp", 33),
            KeyEvent.KEYCODE_PAGE_DOWN to Key("PageDown", 34),
            KeyEvent.KEYCODE_MOVE_HOME to Key("Home", 36),
            KeyEvent.KEYCODE_MOVE_END to Key("End", 35),
        )

        /** Nothing for the keys that stay with Android, such as Back and those for volume. */
        fun of(event: KeyEvent): Key? {
            NAMED[event.keyCode]?.let { return it }
            val char = event.unicodeChar.takeIf { event.isPrintingKey && it > 0 }?.toChar() ?: return null
            return Key(char.toString(), if (char.isLetterOrDigit()) char.uppercaseChar().code else 0)
        }
    }
}
