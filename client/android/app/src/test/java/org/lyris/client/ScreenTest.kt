package org.lyris.client

import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.compose.ui.test.*
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.Role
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
import org.json.JSONObject
import java.util.Base64
import java.security.SecureRandom

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [37], qualifiers = "en-rUS-w411dp-h890dp-normal-long-notround-port-notnight-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ScreenTest {
    @get:Rule val ui = createAndroidComposeRule<MainActivity>()

    private fun tab(title: String) {
        ui.onNode(hasText(title) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)).performClick()
    }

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
        ui.waitUntil(30_000) { ui.onAllNodesWithText("Proxy nodes").fetchSemanticsNodes().isNotEmpty() }
        capture("home")
        ui.onNodeWithContentDescription("Add node").performClick()
        ui.onNodeWithText("I trust this source").assertExists()
        ui.onNodeWithText("Cancel").performClick()
        val pages = listOf("Overview" to "Get started", "Routing" to "Traffic mode",
            "Activity" to "This session", "Settings" to "Connection")
        for ((page, target) in pages) {
            tab(page)
            ui.onNodeWithText(target).assertExists()
            capture(page.lowercase())
        }
        ui.onNodeWithText("Root").performClick()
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
        tab("Nodes")
        ui.onNodeWithText("Proxy nodes").assertExists()
        ui.runOnIdle {
            val model = ViewModelProvider(ui.activity)[AppModel::class.java]
            model.config.value = Profile(theme = "black", language = "zh", accent = "blue")
        }
        ui.onNodeWithText("代理节点").assertExists()
        capture("home-zh-black")
        tab("设置")
        ui.onNodeWithText("性能预设").assertExists()
        capture("settings-zh-black")
        tab("节点")
        // Ephemeral UI fixtures use reserved example names and random invalid DER.
        // No networking, provisioning, simulated latency or stored key material.
        val fixture = fixture()
        ui.runOnIdle { ViewModelProvider(ui.activity)[AppModel::class.java].config.value = fixture }
        ui.onNodeWithText("双跳示例").assertExists()
        capture("nodes")
        // Filtering never changes the active chain or initiates a connection.
        tab("链路")
        ui.onNodeWithText("中继示例").assertDoesNotExist()
        ui.onNodeWithText("双跳示例").assertExists()
        tab("全部")
        ui.onNode(hasSetTextAction()).performTextInput("relay.example")
        ui.onNodeWithText("中继示例").assertExists()
        ui.onNodeWithText("双跳示例").assertDoesNotExist()
        ui.onNodeWithContentDescription("清空").performClick()
        ui.runOnIdle {
            val model = ViewModelProvider(ui.activity)[AppModel::class.java]
            assertEquals(fixture.activeChain, model.config.value?.activeChain)
            assertEquals(Phase.OFF, Engine.state.value.phase)
            model.config.value = fixture.copy(theme = "black")
        }
        capture("nodes-amoled")
        ui.runOnIdle { ViewModelProvider(ui.activity)[AppModel::class.java].config.value = fixture }
        ui.onNodeWithContentDescription("编辑 双跳示例").performClick()
        ui.onNodeWithText("添加中继").performScrollTo().performClick()
        ui.onNodeWithText("选择节点").performClick()
        capture("chain-picker")
        ui.onNodeWithText("中继示例").performClick()
        ui.onNodeWithContentDescription("上移第 2 跳").performClick()
        ui.onNodeWithContentDescription("下移第 1 跳").performClick()
        ui.onNodeWithText("保存并启用").assertIsEnabled()
        capture("chain-editor")
        ui.onNodeWithContentDescription("返回").performClick()
        ui.onNodeWithText("停用链路").assertExists()
        capture("chains")
        ui.onNodeWithContentDescription("返回").performClick()
        tab("路由")
        ui.onNodeWithText("大陆直连").assertExists()
        ui.onNodeWithText("DNS").performClick()
        ui.onNodeWithText("DoH").performClick()
        ui.onNodeWithText("HTTPS URL").assertExists()
        ui.onNodeWithText("取消").performClick()
        ui.runOnIdle {
            ViewModelProvider(ui.activity)[AppModel::class.java].config.value = fixture.copy(reviewRequired = true)
        }
        ui.onNodeWithText("旧版配置需要确认").assertExists()
        ui.onNodeWithText("仅本地模式").assertExists()
        ui.onNodeWithText("启动").assertDoesNotExist()
        assertEquals(Phase.OFF, Engine.state.value.phase)
    }

    private fun fixture(): Profile {
        val random = SecureRandom()
        fun material() = Base64.getUrlEncoder().withoutPadding().encodeToString(ByteArray(48).also(random::nextBytes))
        fun node(name: String, host: String, transport: String, group: String) =
            Node(JSONObject().put("name", name).put("addr", "$host.example:443")
                .put("server_name", "$host.example").put("ca", material()).put("cert", material())
                .put("key", material()).put("transport", transport).toString(), group)
        val nodes = listOf(node("入口示例", "entry", "quic", "测试"),
            node("中继示例", "relay", "tcp", "测试"), node("出口示例", "exit", "quic", "测试"))
        return Profile(nodes = nodes, language = "zh", theme = "light", mode = "mainland")
            .saveChain(null, NodeChain("双跳示例", listOf("入口示例", "出口示例")), true)
    }
}
