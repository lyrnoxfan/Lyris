package org.lyris.client

import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.compose.ui.test.*
import androidx.lifecycle.ViewModelProvider
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [37], qualifiers = "en-rUS-w411dp-h890dp-normal-long-notround-port-notnight-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ScreenTest {
    @get:Rule val ui = createAndroidComposeRule<MainActivity>()

    private fun capture(page: String) {
        ui.waitForIdle()
        val bitmap = ui.runOnIdle {
            val decor = ui.activity.window.decorView
            val image = Bitmap.createBitmap(decor.width, decor.height, Bitmap.Config.ARGB_8888)
            decor.draw(Canvas(image))
            image
        }
        val dir = File("build/reports/lyris-ui").apply { mkdirs() }
        File(dir, "$page.png").outputStream().use { assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) }
        val tones = mutableSetOf<Int>()
        for (y in 0 until bitmap.height step 8) for (x in 0 until bitmap.width step 8) tones += bitmap.getPixel(x, y)
        assertTrue("Expected a rendered UI, found ${tones.size} colors", tones.size > 8)
        bitmap.recycle()
    }

    @Test fun firstRunNavigationAndLifecycle() {
        ui.waitUntil(30_000) { ui.onAllNodesWithText("Get started").fetchSemanticsNodes().isNotEmpty() }
        capture("home")
        ui.onNodeWithText("Add node").performClick()
        ui.onNodeWithText("I trust this source").assertExists()
        ui.onNodeWithText("Cancel").performClick()
        val pages = listOf("Nodes" to "Add a trusted node", "Routing" to "Traffic mode",
            "Activity" to "This session", "Settings" to "Connection")
        for ((page, target) in pages) {
            ui.onNodeWithText(page).performClick()
            ui.onNodeWithText(target).assertExists()
            capture(page.lowercase())
        }
        ui.onNodeWithText("Root · TPROXY").performClick()
        ui.onNodeWithText("Enable").assertExists()
        ui.onNodeWithText("Cancel").performClick()
        ui.runOnIdle {
            val model = ViewModelProvider(ui.activity)[AppModel::class.java]
            assertFalse(checkNotNull(model.config.value).root)
        }
        ui.onNodeWithText("Performance profile").performClick()
        ui.onAllNodesWithText("Auto").onFirst().assertExists()
        ui.onNodeWithText("Cancel").performClick()
        ui.activityRule.scenario.recreate()
        ui.waitUntil(30_000) { ui.onAllNodesWithText("Connection").fetchSemanticsNodes().isNotEmpty() }
        ui.onNodeWithText("Home").performClick()
        ui.onNodeWithText("Get started").assertExists()
        ui.runOnIdle {
            val model = ViewModelProvider(ui.activity)[AppModel::class.java]
            model.config.value = Profile(theme = "black", language = "zh", accent = "blue")
        }
        ui.onNodeWithText("开始使用").assertExists()
        capture("home-zh-black")
        ui.onNodeWithText("设置").performClick()
        ui.onNodeWithText("性能预设").assertExists()
        capture("settings-zh-black")
        assertEquals(Phase.OFF, Engine.state.value.phase)
    }
}
