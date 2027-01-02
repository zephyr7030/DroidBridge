package com.droidbridge.standalone

import com.droidbridge.secondscreen.TypedText
import com.droidbridge.secondscreen.typedInto
import org.junit.Assert.assertEquals
import org.junit.Test

class I8_TypedTextTest {
    @Test
    fun textGoesWhereTheCursorIs() {
        assertEquals(TypedText("你好世界", 2), typedInto("世界", 0, 0, "你好"))
        assertEquals(TypedText("ab🙂", 4), typedInto("ab", 2, 2, "🙂"))
    }

    @Test
    fun aSelectionIsReplacedWhicheverWayItWasMade() {
        assertEquals(TypedText("a中d", 2), typedInto("abcd", 1, 3, "中"))
        assertEquals(TypedText("a中d", 2), typedInto("abcd", 3, 1, "中"))
    }

    @Test
    fun anEditorThatTellsNoCursorIsTypedIntoAtItsEnd() {
        assertEquals(TypedText("ab中", 3), typedInto("ab", -1, -1, "中"))
        assertEquals(TypedText("中", 1), typedInto("", 5, 5, "中"))
    }
}
