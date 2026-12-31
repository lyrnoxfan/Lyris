package org.lyris.client

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.inspector.WindowInspector
import androidx.compose.ui.test.*
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.SemanticsActions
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
            val canvas = Canvas(image)
            val baseLoc = IntArray(2).also { decor.getLocationOnScreen(it) }
            val views = runCatching { WindowInspector.getGlobalWindowViews() }.getOrDefault(listOf(decor))
            if (views.isEmpty()) {
                decor.draw(canvas)
            } else {
                for (view in views) {
                    if (view.width <= 0 || view.height <= 0) continue
                    val loc = IntArray(2).also { view.getLocationOnScreen(it) }
                    canvas.save()
                    canvas.translate((loc[0] - baseLoc[0]).toFloat(), (loc[1] - baseLoc[1]).toFloat())
                    view.draw(canvas)
                    canvas.restore()
                }
            }
            image
        }
        val dir = File("build/reports/lyris-ui").apply { mkdirs() }
        File(dir, "$page.png").outputStream().use { assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) }
        val tones = mutableSetOf<Int>()
        for (y in 0 until bitmap.height step 8) for (x in 0 until bitmap.width step 8) tones += bitmap.getPixel(x, y)
        assertTrue("Expected a rendered UI, found ${tones.size} colors", tones.size > 8)
        bitmap.recycle()
    }

    @Test fun noticesCanBeDismissedWithoutWaiting() {
        ui.waitUntil(30_000) { ui.onAllNodesWithText("Proxy nodes").fetchSemanticsNodes().isNotEmpty() }
        val model = ui.runOnIdle { ViewModelProvider(ui.activity)[AppModel::class.java] }
        ui.runOnIdle { model.message("提示", "First message") }
        ui.onNodeWithText("First message").assertExists()
        ui.runOnIdle { model.message("重试", "Retry message") }
        ui.onNodeWithText("Retry message").assertExists()
        ui.onNodeWithText("First message").assertDoesNotExist()
        ui.onNodeWithContentDescription("Dismiss message").performClick()
        ui.onNodeWithText("Retry message").assertDoesNotExist()
    }

    @Test fun firstRunNavigationAndLifecycle() {
        ui.waitUntil(30_000) { ui.onAllNodesWithText("Proxy nodes").fetchSemanticsNodes().isNotEmpty() }
        ui.runOnIdle { assertTrue(checkNotNull(ViewModelProvider(ui.activity)[AppModel::class.java].config.value).vpn) }
        capture("home")
        ui.onNodeWithContentDescription("Add node").performClick()
        ui.onNodeWithText("Import from file").assertExists()
        ui.onNodeWithText("Read QR from image").assertExists()
        ui.onNodeWithText("Add subscription").assertExists()
        ui.onNodeWithText("New chain").assertDoesNotExist()
        ui.onNodeWithText("Enter link or JSON").performClick()
        ui.onNodeWithText("I trust this source").assertExists()
        ui.onNodeWithText("Cancel").performClick()
        ui.onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)).assertCountEquals(4)
        tab("Status")
        ui.onNodeWithText("Get started").assertExists()
        ui.onNodeWithText("Waiting for samples").assertDoesNotExist()
        ui.onNodeWithText("Session log").assertExists()
        ui.onNodeWithText("Core and diagnostics").assertExists()
        capture("overview")
        ui.onNodeWithText("Live connections").assertDoesNotExist()
        // Only the lifecycle signal is injected. Capture the real disconnected
        // screen after a stop, without generating samples or opening sockets.
        try {
            ui.runOnIdle { Engine.state.value = EngineState(Phase.RUNNING) }
            ui.onNodeWithText("Live connections").performScrollTo().performClick()
            ui.onNodeWithText("No active connections.").assertExists()
        } finally {
            ui.runOnIdle { Engine.state.value = EngineState() }
        }
        ui.onNodeWithText("Start the proxy to see live destinations, protocols and outbounds.").assertExists()
        capture("activity")
        ui.onNodeWithContentDescription("Back").performClick()
        ui.onNodeWithText("Get started").assertExists()
        tab("Routing")
        ui.onNodeWithText("Choose what to proxy").assertExists()
        ui.onNodeWithText("Add rule").assertDoesNotExist()
        ui.onNodeWithText("Other outbounds").assertDoesNotExist()
        capture("routing")
        ui.onNodeWithText("Connection diagnostics").assertExists()
        ui.onNodeWithContentDescription("Toggle advanced settings").performScrollTo().performClick()
        ui.onNodeWithText("Edit JSON").assertDoesNotExist()
        ui.onNodeWithContentDescription("Toggle rules").performScrollTo().performClick()
        ui.onNodeWithText("Edit JSON").assertExists()
        ui.onNodeWithText("Other outbounds").assertExists()
        tab("Settings")
        ui.onNodeWithText("Connection").assertExists()
        ui.onNodeWithText("Session log").assertDoesNotExist()
        ui.onNodeWithText("Emergency recovery").assertExists()
        capture("settings")
        ui.onNodeWithText("Root").performClick()
        ui.onNodeWithText("Enable").assertDoesNotExist()
        ui.onNodeWithText("Cancel").assertDoesNotExist()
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
        val rootProfile = Profile(nodes = fixture().nodes, root = true, language = "zh")
        val model = ViewModelProvider(ui.activity)[AppModel::class.java]
        fun setConfig(value: Profile) = ui.runOnIdle { model.config.value = value }

        setConfig(rootProfile)
        ui.onNodeWithText("Root 接管方式").assertDoesNotExist()
        ui.onNodeWithText("兼容模式").assertDoesNotExist()
        ui.onNodeWithText("网络共享").assertDoesNotExist()
        ui.onNodeWithText("Root · bpf2socks，退出应用后独立运行").assertExists()

        setConfig(rootProfile)
        ui.onNodeWithText("紧急恢复").performScrollTo().performClick()
        ui.onNodeWithText("底层接管与 IPv6 DNS 选项").assertDoesNotExist()
        ui.onNodeWithText("恢复").assertIsEnabled()
        ui.onNodeWithText("取消").performClick()
        capture("settings-root")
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
        ui.onNodeWithText("代理节点").assertExists()
        ui.onNodeWithContentDescription("添加节点").performClick()
        capture("nodes-menu")
        ui.onNodeWithText("链式代理").performClick()
        ui.onNodeWithText("停用链路").assertExists()
        capture("chains")
        ui.onNodeWithContentDescription("返回").performClick()
        tab("路由")
        ui.onNodeWithText("大陆直连").assertExists()
        ui.onNodeWithText("优先匹配，未命中时按大陆直连处理").assertExists()
        ui.onNodeWithContentDescription("展开或收起规则").performScrollTo().performClick()
        ui.onNodeWithText("添加规则").performScrollTo().performClick()
        ui.onNode(hasText("端口") and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.RadioButton)).performClick()
        ui.onNodeWithText("保存").assertIsNotEnabled()
        ui.onNode(hasText("网络") and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.RadioButton)).performClick()
        ui.onNodeWithText("保存").assertIsEnabled()
        ui.onNodeWithText("取消").performClick()
        ui.onNodeWithText("域名解析").performScrollTo().performClick()
        ui.onNodeWithText("地址策略").assertDoesNotExist()
        ui.onNodeWithText("DoH").performClick()
        ui.onNodeWithText("HTTPS URL").assertExists()
        ui.onNodeWithText("地址策略").assertExists()
        ui.onNodeWithText("取消").performClick()
        tab("设置")
        ui.onNodeWithText("外观与语言").performScrollTo().performClick()
        ui.onNodeWithText("自定义色值 #RRGGBB").performTextInput("#12")
        ui.onNodeWithText("保存").assertIsNotEnabled()
        ui.onNodeWithText("取消").performClick()
        ui.runOnIdle { ViewModelProvider(ui.activity)[AppModel::class.java].config.value = fixture.copy(vpn = true) }
        ui.onNodeWithText("连接上限").performScrollTo().performClick()
        ui.onNodeWithText("SOCKS5 · HTTP").assertDoesNotExist()
        ui.onNodeWithText("DNS").assertDoesNotExist()
        ui.onNodeWithText("取消").performClick()
        ui.runOnIdle {
            ViewModelProvider(ui.activity)[AppModel::class.java].config.value = fixture.copy(reviewRequired = true)
        }
        ui.onNodeWithText("旧版配置需要确认").assertExists()
        ui.onNodeWithText("仅本地模式").assertExists()
        ui.onNodeWithText("启动").assertDoesNotExist()
        assertEquals(Phase.OFF, Engine.state.value.phase)
    }

    @Test
    @Config(qualifiers = "en-rUS-w340dp-h740dp-normal-long-notround-port-notnight-xhdpi")
    fun narrowNodeListAndBatchSelection() {
        ui.waitUntil(30_000) { ui.onAllNodesWithText("Proxy nodes").fetchSemanticsNodes().isNotEmpty() }
        val initial = fixture()
        val first = initial.nodes.first()
        val name = "华南中转线路 · 备用入口 03 · IPv6 优先"
        val profile = initial.edited(first.name, first.edited(name,
            "an-unusually-long-subdomain-for-layout-checks.example:8443", first.transport, first.group))
        ui.runOnIdle { ViewModelProvider(ui.activity)[AppModel::class.java].config.value = profile }
        ui.onNode(hasText("设置") and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)).assertIsDisplayed()
        ui.onNodeWithContentDescription("编辑 $name").assertIsDisplayed()
        ui.onNodeWithContentDescription("启动").assertIsDisplayed()
        val list = ui.onNodeWithTag("node-list")
        val controls = ui.onNodeWithTag("node-controls")
        fun checkClearance() {
            assertTrue("Controls must not cover any part of the list",
                list.fetchSemanticsNode().boundsInRoot.bottom <= controls.fetchSemanticsNode().boundsInRoot.top)
        }
        checkClearance()
        capture("nodes-narrow")
        list.performScrollToIndex(3)
        ui.onNodeWithContentDescription("删除 出口示例").assertIsDisplayed()
        checkClearance()
        list.performScrollToIndex(0)
        ui.onNodeWithText(name).performSemanticsAction(SemanticsActions.OnLongClick)
        ui.onNodeWithContentDescription("测试所选节点").assertIsDisplayed()
        ui.onNodeWithContentDescription("删除所选").assertIsDisplayed()
        ui.onNodeWithContentDescription("启动").assertDoesNotExist()
        ui.onNodeWithContentDescription("取消选择").performClick()
        ui.onNodeWithContentDescription("启动").assertIsDisplayed()
        ui.runOnIdle {
            val model = ViewModelProvider(ui.activity)[AppModel::class.java]
            assertEquals(profile, model.config.value)
            assertEquals(Phase.OFF, Engine.state.value.phase)
        }
    }

    @Test fun ordinaryRulesAreEditableWithoutOpeningJsonOrSwitchingModes() {
        ui.waitUntil(30_000) { ui.onAllNodesWithText("Proxy nodes").fetchSemanticsNodes().isNotEmpty() }
        val profile = fixture().saveRule("suffix", "example.org", "direct").saveRule("port", "853", "block")
        ui.runOnIdle { ViewModelProvider(ui.activity)[AppModel::class.java].config.value = profile }
        tab("路由")
        ui.onNodeWithContentDescription("展开或收起规则").performScrollTo().performClick()
        val condition = "域名后缀 · example.org"
        ui.onNodeWithText(condition).performScrollTo()
        capture("routing-zh")
        ui.onNodeWithText(condition).performClick()
        ui.onNodeWithText("编辑路由规则").assertExists()
        ui.onNodeWithText("example.org").assertExists()
        ui.onNodeWithText("入口示例").assertDoesNotExist()
        ui.onNodeWithText("指定节点或其他出站").performScrollTo().performClick()
        ui.onNodeWithText("入口示例").performScrollTo().performClick()
        ui.onNodeWithText("取消").performClick()
        ui.onNodeWithContentDescription("删除规则 1").performScrollTo().performClick()
        ui.onNodeWithText("删除规则").assertExists()
        ui.onNodeWithText("取消").performClick()
        ui.onNodeWithText(condition).assertExists()
        ui.runOnIdle {
            val model = ViewModelProvider(ui.activity)[AppModel::class.java]
            assertEquals(profile, model.config.value)
            assertEquals(Phase.OFF, Engine.state.value.phase)
            model.config.value = profile.copy(mode = "direct")
        }
        tab("节点")
        for (target in listOf("双跳示例", "入口示例")) {
            ui.onNodeWithText(target).performClick()
            ui.onNodeWithText("切换到全局代理").assertExists()
            ui.onNodeWithText("取消").performClick()
        }
        ui.runOnIdle {
            assertEquals(profile.copy(mode = "direct"), ViewModelProvider(ui.activity)[AppModel::class.java].config.value)
            assertEquals(Phase.OFF, Engine.state.value.phase)
        }
    }

    @Test fun chainDraftStartsInSelectionOrderAndCancelLeavesSessionUntouched() {
        ui.waitUntil(30_000) { ui.onAllNodesWithText("Proxy nodes").fetchSemanticsNodes().isNotEmpty() }
        val profile = fixture().copy(activeChain = null, chains = emptyList())
        ui.runOnIdle { ViewModelProvider(ui.activity)[AppModel::class.java].config.value = profile }
        ui.onNodeWithContentDescription("添加节点").performClick()
        ui.onNodeWithText("新建链路").performClick()
        ui.onAllNodesWithText("选择节点").assertCountEquals(2)
        ui.onNodeWithContentDescription("返回").performClick()
        ui.onNodeWithText("中继示例").performSemanticsAction(SemanticsActions.OnLongClick)
        ui.onNodeWithContentDescription("按选择顺序新建链路").assertDoesNotExist()
        ui.onNodeWithText("入口示例").performClick()
        ui.onNodeWithContentDescription("按选择顺序新建链路").performClick()
        val entry = ui.onNodeWithText("中继示例").fetchSemanticsNode().boundsInRoot
        val exit = ui.onNodeWithText("入口示例").fetchSemanticsNode().boundsInRoot
        assertTrue(entry.top < exit.top)
        ui.onNodeWithText("仅保存").assertIsNotEnabled()
        ui.onNode(hasSetTextAction()).performTextInput("新链路")
        ui.onNodeWithText("仅保存").assertIsEnabled()
        ui.onNodeWithText("保存并启用").assertIsEnabled()
        ui.onNodeWithContentDescription("返回").performClick()
        ui.onNodeWithText("代理节点").assertExists()
        ui.runOnIdle {
            assertEquals(profile, ViewModelProvider(ui.activity)[AppModel::class.java].config.value)
            assertEquals(Phase.OFF, Engine.state.value.phase)
        }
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
