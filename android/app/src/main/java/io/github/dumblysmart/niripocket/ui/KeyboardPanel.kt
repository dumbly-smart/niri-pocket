package io.github.dumblysmart.niripocket.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key.Companion.Backspace
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.dumblysmart.niripocket.Core

/** Linux key codes, from `input-event-codes.h`. */
private object Code {
    const val ESC = 1
    const val BACKSPACE = 14
    const val TAB = 15
    const val ENTER = 28
    const val CTRL = 29
    const val SHIFT = 42
    const val ALT = 56
    const val SUPER = 125
}

private val modifierKeys =
    listOf("Ctrl" to Code.CTRL, "Alt" to Code.ALT, "Shift" to Code.SHIFT, "Super" to Code.SUPER)
private val editingKeys = listOf(
    "Esc" to Code.ESC, "Tab" to Code.TAB, "Enter" to Code.ENTER, "⌫" to Code.BACKSPACE,
    "Del" to 111,
)
private val movementKeys = listOf(
    "←" to 105, "↓" to 108, "↑" to 103, "→" to 106, "Home" to 102, "End" to 107, "PgUp" to 104,
    "PgDn" to 109,
)
private val functionKeys = (1..12).map { "F$it" to if (it <= 10) 58 + it else 76 + it }

/** Keys for shortcuts such as Ctrl+C, where a character has to be a key press. */
private val characterKeys: Map<Char, Int> = buildMap {
    fun row(characters: String, first: Int) =
        characters.forEachIndexed { i, c -> put(c, first + i) }
    row("1234567890-=", 2)
    row("qwertyuiop[]", 16)
    row("asdfghjkl;'`", 30)
    row("\\zxcvbnm,./", 43)
    put(' ', 57)
}

/** Modifiers held for the next key, shared by the keys and the typing field. */
private class Modifiers {
    val held = mutableStateListOf<Int>()

    fun toggle(code: Int) {
        val down = code !in held
        if (down) held += code else held -= code
        Core.key(code, down)
    }

    fun release() {
        held.forEach { Core.key(it, false) }
        held.clear()
    }

    fun tap(code: Int) {
        Core.tap(code)
        release()
    }

    fun type(text: String) {
        if (held.isEmpty()) {
            Core.text(text)
            return
        }
        for (c in text) characterKeys[c.lowercaseChar()]?.let(Core::tap)
        release()
    }
}

@Composable
private fun rememberModifiers(): Modifiers {
    val modifiers = remember { Modifiers() }
    // Never leave Ctrl held on the desktop after this panel is gone.
    DisposableEffect(modifiers) { onDispose(modifiers::release) }
    return modifiers
}

@Composable
fun KeyboardPanel() {
    val modifiers = rememberModifiers()
    Column(
        Modifier.fillMaxSize().padding(8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        // First, so that it stays in view above the phone's keyboard.
        TypingField(Modifier.fillMaxWidth(), modifiers)
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            KeyRow {
                for ((label, code) in modifierKeys) {
                    Key(
                        { modifiers.toggle(code) },
                        Modifier.weight(1f),
                        label = label,
                        lit = code in modifiers.held,
                    )
                }
            }
            KeyRow {
                for ((label, code) in editingKeys) {
                    Key({ modifiers.tap(code) }, Modifier.weight(1f), label = label)
                }
            }
            for (row in listOf(movementKeys, functionKeys)) {
                Row(
                    Modifier.horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    for ((label, code) in row) {
                        Key({ modifiers.tap(code) }, Modifier.widthIn(min = 52.dp), label = label)
                    }
                }
            }
        }
    }
}

@Composable
private fun KeyRow(content: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit) {
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        content = content,
    )
}

@Composable
fun TypingField(modifier: Modifier = Modifier) = TypingField(modifier, rememberModifiers())

/**
 * Mirrors a text field onto the desktop. Sending only what changed keeps swipe typing,
 * suggestions and autocorrect working: a corrected word arrives as backspaces and new text.
 */
@Composable
private fun TypingField(modifier: Modifier, modifiers: Modifiers) {
    var field by remember { mutableStateOf(TextFieldValue()) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    BasicTextField(
        value = field,
        onValueChange = { new ->
            val old = field.text
            var same = old.commonPrefixWith(new.text).length
            val removed = old.substring(same)
            repeat(removed.codePointCount(0, removed.length)) { Core.tap(Code.BACKSPACE) }
            val added = new.text.substring(same)
            val shortcut = modifiers.held.isNotEmpty()
            if (added.isNotEmpty()) modifiers.type(added)
            field = when {
                // A finished line cannot be corrected any more, and a shortcut is not text.
                added.endsWith('\n') || shortcut -> TextFieldValue()
                // Edits elsewhere in the field would not match the desktop's cursor.
                else -> new.copy(selection = TextRange(new.text.length))
            }
        },
        modifier = modifier
            .background(Ink.panel)
            .border(1.dp, Ink.line)
            .padding(14.dp)
            .focusRequester(focus)
            .onPreviewKeyEvent {
                val erase = it.key == Backspace && field.text.isEmpty()
                if (erase && it.type == KeyEventType.KeyDown) modifiers.tap(Code.BACKSPACE)
                erase
            },
        textStyle = TextStyle(color = Ink.text, fontSize = 16.sp),
        cursorBrush = SolidColor(Ink.accent),
        maxLines = 2,
        decorationBox = { inner ->
            Box {
                if (field.text.isEmpty()) {
                    Text("Type on the desktop", color = Ink.muted, fontSize = 16.sp)
                }
                inner()
            }
        },
    )
}
