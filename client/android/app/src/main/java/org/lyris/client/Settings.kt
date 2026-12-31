package org.lyris.client

import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.net.toUri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings as SystemSettings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import org.json.JSONArray
import org.json.JSONObject

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

internal fun isValidHexColor(value: String): Boolean =
    value.isEmpty() || value.matches(Regex("#[0-9a-fA-F]{6}"))

internal fun isValidLimits(port: String, dnsPort: String, limit: String): Boolean {
    val p = port.toIntOrNull() ?: return false
    val d = dnsPort.toIntOrNull() ?: return false
    val l = limit.toIntOrNull() ?: return false
    return p in 1024..65535 && d in 1024..65535 && p != d && l in 1..65536
}

@Composable fun Settings(p: Profile, model: AppModel, state: EngineState, show: (String) -> Unit) {
    val ctx = model.ctx
    val lan = "android.permission.ACCESS_LOCAL_NETWORK"
    var granted by remember { mutableStateOf(ctx.checkSelfPermission(lan) == PackageManager.PERMISSION_GRANTED) }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it }
    fun openSettings(action: String, appSettings: Boolean = false) {
        runCatching {
            val intent = Intent(action).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            if (appSettings) intent.putExtra(SystemSettings.EXTRA_APP_PACKAGE, ctx.packageName)
            ctx.startActivity(intent)
        }.onFailure { model.message("无法打开系统设置", "System settings unavailable") }
    }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 26.dp)) {
        Heading(t("设置", "Settings"))
        Subhead(t("连接", "Connection"))
        SectionCard {
            Column(Modifier.fillMaxWidth().padding(horizontal = 15.dp, vertical = 14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(t("接管方式", "Network mode"), fontWeight = FontWeight.Medium, fontSize = 15.5.sp)
                val mode = if (p.root) "root_mode" else if (p.vpn) "vpn_mode" else "local_mode"
                val activeBg = if (isDarkSurface) colors.primaryContainer else colors.surfaceContainerLow
                Row(
                    Modifier.fillMaxWidth().selectableGroup()
                        .background(colors.surfaceContainerHigh, CircleShape)
                        .padding(4.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    for (option in networkModes) {
                        val active = mode == option
                        Box(
                            Modifier.weight(1f).heightIn(min = 38.dp).clip(CircleShape)
                                .background(if (active) activeBg else androidx.compose.ui.graphics.Color.Transparent)
                                .then(if (active) Modifier.border(1.dp, colors.primary.copy(alpha = 0.4f), CircleShape) else Modifier)
                                .selectable(active, role = Role.RadioButton) {
                                    when {
                                        mode == option -> Unit
                                        state.running || state.busy -> model.message("切换前请先停止代理", "Stop the current session before switching")
                                        option == "root_mode" -> model.save { it.copy(root = true, vpn = false) }
                                        else -> model.save { it.copy(root = false, vpn = option == "vpn_mode") }
                                    }
                                },
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                label(option), fontSize = 13.5.sp,
                                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                                color = if (active) colors.primary else colors.onSurfaceVariant,
                            )
                        }
                    }
                }
                Hint(when {
                    p.root -> t("Root 透明代理，自动选择最佳接管方式，退出应用后独立运行", "Root transparent proxy with automatic driver selection, stays active after closing the app")
                    p.vpn -> t("启动时请求 VPN 权限，关闭其他 VPN 后使用", "Requests VPN permission on start. Disconnect other VPNs first.")
                    else -> t("本地代理不会修改系统网络", "Local mode leaves system networking unchanged")
                })
            }
            if (p.root && !p.bpf && !p.rootTun) {
                InsetDivider(start = 15.dp)
                Option(Icons.Rounded.Lan, t("网络共享", "Tethering"),
                    if (p.sharing.isEmpty()) t("关闭", "Off") else t("已选 ${p.sharing.size} 项", "${p.sharing.size} selected"),
                    inCard = true) { show("sharing") }
            }
            InsetDivider(start = 15.dp)
            Option(Ink.speed, t("性能预设", "Performance profile"), label(p.preset), inCard = true) { show("preset") }
            InsetDivider()
            if (p.root || p.vpn) {
                Option(Icons.Rounded.Tune, t("连接上限", "Connection limit"), p.limits.toString(),
                    inCard = true) { show("limits") }
            } else {
                Option(Icons.Rounded.Tune, t("端口与连接上限", "Ports and connection limits"),
                    "127.0.0.1:${p.localPort}  ·  DNS ${p.dnsPort}", inCard = true) { show("limits") }
            }
        }
        Subhead(t("应用", "Application"))
        SectionCard {
            Option(Icons.Rounded.Palette, t("外观与语言", "Appearance and language"),
                if (p.theme == "system" && p.language == "system") t("跟随系统", "Use device settings")
                else "${label(p.theme)} · ${label(p.language)}", inCard = true) { show("appearance") }
            InsetDivider()
            Toggle(Icons.Rounded.RestartAlt, t("开机启动", "Start on boot"),
                t("解锁后尝试启动，受系统策略限制", "After unlock, subject to OS policy"), p.startOnBoot, inCard = true) { enabled ->
                model.save(false) { it.copy(startOnBoot = enabled) }
            }
            InsetDivider()
            Option(Icons.Rounded.Notifications, t("前台服务通知", "Foreground notification"), inCard = true) {
                openSettings(SystemSettings.ACTION_APP_NOTIFICATION_SETTINGS, true)
            }
            InsetDivider()
            val unrestricted = ctx.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(ctx.packageName)
            Option(Icons.Rounded.BatterySaver, t("电池优化", "Battery optimization"),
                if (unrestricted) t("无限制", "Unrestricted") else label("system"),
                selected = unrestricted, inCard = true) {
                openSettings(SystemSettings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
            }
            if (Build.VERSION.SDK_INT >= 37) {
                InsetDivider()
                Option(Icons.Rounded.Lan, t("允许访问局域网", "Local network access"),
                    if (granted) t("已授权", "Granted") else t("仅连接局域网节点时需要", "Needed for LAN nodes"),
                    selected = granted, inCard = true) {
                    if (!granted) request.launch(lan)
                    else ctx.startActivity(Intent(SystemSettings.ACTION_APPLICATION_DETAILS_SETTINGS,
                        "package:${ctx.packageName}".toUri()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                }
            }
        }
        Subhead(t("安全与备份", "Security and backup"))
        SectionCard {
            Option(Icons.Rounded.HealthAndSafety, t("紧急恢复", "Emergency recovery"),
                t("停止后清理 Lyris 的 Root 接管规则", "Clean up Lyris root rules after stopping"),
                inCard = true) { show("recover") }
            InsetDivider()
            Option(Icons.Rounded.Lock, t("导出加密备份", "Encrypted backup"), inCard = true) { show("backup") }
            InsetDivider()
            Option(Icons.Rounded.Restore, t("从备份恢复", "Restore backup"), inCard = true) { show("restore") }
            InsetDivider()
            Option(Icons.Rounded.Info, "Lyris · ${BuildConfig.VERSION_NAME}", t("原生 ARM64 · 凭据由 Android Keystore 保护 · 无遥测",
                "Native ARM64 · Credentials protected by Android Keystore · No telemetry"), inCard = true)
        }
    }
}

@Composable fun Editor(sheet: String, p: Profile, model: AppModel, dismiss: () -> Unit) {
    var preset by remember { mutableStateOf(p.preset) }
    var theme by remember { mutableStateOf(p.theme) }
    var language by remember { mutableStateOf(p.language) }
    var accent by remember { mutableStateOf(p.accent) }
    var customColor by remember { mutableStateOf(p.accent.takeIf { it.startsWith("#") } ?: "") }
    var port by remember { mutableStateOf(p.localPort.toString()) }
    var dnsPort by remember { mutableStateOf(p.dnsPort.toString()) }
    var limit by remember { mutableStateOf(p.limits.toString()) }
    var text by remember {
        mutableStateOf(when (sheet) {
            "rules" -> JSONArray(p.rules).toString(2)
            "upstreams" -> JSONObject(p.upstreams).toString(2)
            "preset" -> JSONObject(p.custom.ifBlank {
                """{"mode":"adaptive","cc":"cubic","data_shards":8,"parity_shards":2,"max_extra_percent":30,"window_mib":8,"keepalive_secs":20,"datagram_buffer_kib":256}"""
            }).toString(2)
            else -> ""
        })
    }
    val title = when (sheet) {
        "preset" -> t("性能预设", "Performance")
        "appearance" -> t("外观与语言", "Appearance")
        "rules" -> t("规则编辑器", "Rule editor")
        "upstreams" -> t("其他出站", "Other outbounds")
        else -> t("资源限制", "Resource limits")
    }
    val valid = remember(sheet, preset, customColor, port, dnsPort, limit, text) {
        when (sheet) {
            "appearance" -> isValidHexColor(customColor)
            "limits" -> isValidLimits(port, dnsPort, limit)
            "preset" -> preset != "custom" || runCatching { JSONObject(boundedJson(text)) }.isSuccess
            "rules" -> runCatching {
                val arr = JSONArray(boundedJson(text))
                arr.length() <= 1024 && (0 until arr.length()).all { arr.getJSONObject(it).getString("outbound").isNotBlank() }
            }.getOrDefault(false)
            "upstreams" -> runCatching { JSONObject(boundedJson(text)) }.isSuccess
            else -> true
        }
    }
    Panel(title, dismiss, onApply = {
        model.save(sheet != "appearance", completed = dismiss) {
            when (sheet) {
                "appearance" -> it.copy(theme = theme, language = language, accent = customColor.ifBlank { accent })
                "preset" -> it.copy(preset = preset, custom = if (preset == "custom") text else p.custom)
                "rules" -> it.copy(rules = text)
                "upstreams" -> it.copy(upstreams = text)
                else -> it.copy(localPort = port.toInt(), dnsPort = dnsPort.toInt(), limits = limit.toInt())
            }
        }
    }, enabled = valid) {
        when (sheet) {
            "appearance" -> {
                Subhead(t("主题", "Theme"))
                Choices(listOf("system", "light", "dark", "black"), theme) { theme = it }
                Subhead(t("主题色", "Accent"))
                val palette = if (Build.VERSION.SDK_INT >= 31) listOf("dynamic") else emptyList()
                Choices(listOf("jade", "blue", "rose") + palette, if (customColor.isBlank()) accent else "", swatches = true) {
                    accent = it; customColor = ""
                }
                val preview = accentPreviewColor(customColor)
                OutlinedTextField(
                    customColor, { customColor = it.trim().take(7) }, Modifier.fillMaxWidth(),
                    singleLine = true,
                    placeholder = { Text("#2563EB") },
                    label = { Text(t("自定义色值 #RRGGBB", "Custom color #RRGGBB")) },
                    trailingIcon = preview?.let { color ->
                        {
                            Box(Modifier.size(18.dp).background(color, CircleShape)
                                .border(1.dp, colors.outlineVariant, CircleShape))
                        }
                    },
                )
                if (!valid) Hint(t("请输入完整的 6 位十六进制颜色，例如 #2563EB。", "Enter a full 6-digit hex color such as #2563EB."), true)
                Subhead(t("语言", "Language"))
                Choices(listOf("system", "zh", "en"), language) { language = it }
            }
            "preset" -> {
                Choices(PRESETS, preset) { preset = it }
                Hint(when (preset) {
                    "auto" -> t("BBR（实验性）· 自适应 FEC · 24 MiB 窗口", "BBR (experimental) · Adaptive FEC · 24 MiB window")
                    "balanced" -> t("CUBIC · 冗余预算 20%", "CUBIC · 20% repair budget")
                    "performance" -> t("BBR（实验性）· 32 MiB 窗口", "BBR (experimental) · 32 MiB window")
                    "latency" -> t("CUBIC · 每组 4 个数据分片", "CUBIC · Four data shards per group")
                    "weak" -> t("CUBIC · 冗余预算 50%", "CUBIC · 50% repair budget")
                    "power" -> t("关闭 FEC 和保活", "FEC and keepalive disabled")
                    else -> t("mode 支持 off、fixed、adaptive。cc 支持 cubic、bbr、new_reno。BBR 为实验功能。",
                        "Use off, fixed or adaptive for mode. Choose cubic, bbr or new_reno for cc. BBR is experimental.")
                })
                if (preset == "custom") {
                    JsonField(text, { text = it }, "JSON")
                    if (!valid) Hint(t("自定义参数不是有效的 JSON 对象。", "Custom settings must be a valid JSON object."), true)
                }
                Hint(t("FEC 仅适用于 QUIC 数据报。", "FEC applies only to QUIC datagrams."))
            }
            "limits" -> {
                if (!p.root && !p.vpn) {
                    OutlinedTextField(port, { port = it.filter(Char::isDigit).take(5) }, Modifier.fillMaxWidth(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        label = { Text("SOCKS5 · HTTP") }, singleLine = true)
                    OutlinedTextField(dnsPort, { dnsPort = it.filter(Char::isDigit).take(5) }, Modifier.fillMaxWidth(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        label = { Text("DNS") }, singleLine = true)
                }
                OutlinedTextField(limit, { limit = it.filter(Char::isDigit).take(5) }, Modifier.fillMaxWidth(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    label = { Text(t("连接上限", "Connection limit")) }, singleLine = true)
                if (p.root || p.vpn) {
                    Hint(t("同时连接数范围为 1–65536。", "Choose a connection limit from 1 to 65536."), !valid)
                } else if (!valid) {
                    Hint(t("端口须为 1024–65535 之间两个不同整数，连接上限为 1–65536。",
                        "Ports must be two distinct numbers in 1024–65535; connection limit 1–65536."), true)
                } else {
                    Hint(t("端口仅在本地模式监听。请选择两个不同的端口，范围 1024–65535。", "Ports apply only in local mode. Choose two different ports within 1024–65535."))
                }
            }
            "upstreams" -> {
                Hint(t("键是规则引用的出站名，值为 http://IP:端口 或 socks5://IP:端口。客户端多跳请在节点页选择已有节点。",
                    "Map outbound names to http://IP:port or socks5://IP:port. Build a Lyris chain from existing nodes in Nodes."))
                JsonField(text, { text = it }, "JSON")
                if (!valid) Hint(t("请输入有效的 JSON 对象。", "Enter a valid JSON object."), true)
            }
            else -> {
                Hint(rulePriority(p.mode))
                Hint(t("按数组顺序匹配。支持 all、any、not 及指定节点名的 outbound。", "Ordered array. Use all, any, not and named outbounds."))
                JsonField(text, { text = it }, "JSON")
                if (!valid) Hint(t("请输入有效的规则 JSON 数组，且每项须含非空 outbound。",
                    "Enter a valid JSON array where every rule has a non-empty outbound."), true)
            }
        }
    }
}

@Composable internal fun RootOptions(sheet: String, p: Profile, model: AppModel, state: EngineState, dismiss: () -> Unit) {
    var dnsV6 by remember(p.rootDnsV6) { mutableStateOf(p.rootDnsV6) }
    var selected by remember(p.rootDriver) { mutableStateOf(p.rootDriver) }
    var sharing by remember(p.sharing) { mutableStateOf(p.sharing) }
    val driver = sheet == "driver"
    val editable = p.root && !state.running && !state.busy
    Panel(if (driver) t("Root 兼容模式", "Root compatibility") else t("网络共享", "Tethering"), dismiss,
        enabled = editable, onApply = {
            model.save(completed = dismiss) {
                it.copy(bpf = selected == "bpf2socks", rootTun = selected == "Root TUN", rootDnsV6 = dnsV6,
                    sharing = if (selected == "TPROXY") sharing else emptySet())
            }
        }) {
        if (!editable) Hint(t("请先停止代理再更改接管设置。", "Stop the proxy before changing interception."), true)
        if (driver) {
            Choices(listOf("TPROXY", "Root TUN", "bpf2socks"), selected, caption = {
                when (it) {
                    "Root TUN" -> t("兼容虚拟网卡", "Compatibility TUN")
                    "bpf2socks" -> t("eBPF 桥接", "eBPF bridge")
                    else -> t("自动（推荐）", "Auto (Recommended)")
                }
            }) {
                selected = it
            }
            Hint(when (selected) {
                "Root TUN" -> t("强制由 Root 创建虚拟网卡接管本机 TCP、UDP 和 DNS，无需 VPN 授权。会关闭网络共享，不支持按应用分流。",
                    "Forces a Root virtual interface for device TCP, UDP and DNS without VPN consent. Disables tethering and per-app rules.")
                "bpf2socks" -> t("实验性。需要系统允许 eBPF 和 cgroup 挂载。会关闭网络共享，检测失败时不自动回退。",
                    "Experimental. Requires eBPF and cgroups. Disables tethering and does not auto-fallback.")
                else -> t("优先使用内核透明代理（支持网络共享与按应用分流），环境不兼容时自动回退至虚拟网卡。",
                    "Uses kernel transparent proxy (tethering and per-app rules), automatically falling back to Root TUN if incompatible.")
            })
            if (p.rootDomainDns) {
                Toggle(Icons.Rounded.Lan, t("返回 IPv6 地址", "Return IPv6 addresses"),
                    t("仅影响自动 DNS。双栈网络打开网页慢时，可关闭后重试。仍接管 IPv6 流量。",
                        "Automatic DNS only. If pages stall on dual-stack networks, try turning this off. IPv6 traffic stays intercepted."),
                    dnsV6) { dnsV6 = it }
            }
        } else {
            Hint(t("请先打开系统共享，再启动代理。只接管已识别的下游接口。共享设备会使用你的节点流量。",
                "Enable system tethering before starting. Only confirmed downstream interfaces use your data plan."))
            val names = listOf(t("Wi-Fi 热点", "Wi-Fi hotspot"), t("USB 网络共享", "USB tethering"),
                t("蓝牙网络共享", "Bluetooth tethering"), t("以太网共享", "Ethernet tethering"))
            val patterns = listOf("wlan+ · ap+ · softap+", "rndis+ · usb+ · ncm+", "bnep+ · bt-pan+", "eth+")
            val icons = listOf(Icons.Rounded.Wifi, Icons.Rounded.Usb, Icons.Rounded.Bluetooth, Icons.Rounded.Lan)
            sharingKinds.forEachIndexed { index, kind ->
                Toggle(icons[index], names[index], patterns[index], kind in sharing) {
                    sharing = if (it) sharing + kind else sharing - kind
                }
            }
        }
    }
}

@Composable fun BackupPanel(model: AppModel, restoring: Boolean, dismiss: () -> Unit) {
    var password by remember { mutableStateOf("") }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        if (uri != null) model.backup(uri, password)
        dismiss()
    }
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) model.restore(uri, password)
        dismiss()
    }
    val title = if (restoring) t("恢复备份", "Restore backup") else t("导出备份", "Export backup")
    Panel(title, dismiss, t("选取文件", "Choose file"), {
        if (restoring) open.launch(arrayOf("*/*")) else save.launch("lyris.backup")
    }, enabled = password.length >= 12) {
        Hint(if (restoring) t("将替换现有配置，并关闭 Root 与开机启动。", "Replaces settings. Root and start on boot will be switched off.")
        else t("包含证书和私钥。至少 12 个字符，请单独保存密码。", "Includes credentials. Keep your password separately. Use at least 12 characters."))
        OutlinedTextField(password, { password = it }, Modifier.fillMaxWidth(),
            label = { Text(t("密码", "Password")) },
            supportingText = { Text("${password.length} / 12+") },
            singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
            visualTransformation = PasswordVisualTransformation())
    }
}
