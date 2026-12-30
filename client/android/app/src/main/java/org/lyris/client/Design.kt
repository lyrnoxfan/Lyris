package org.lyris.client

import android.os.Build
import androidx.compose.foundation.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy

val Chinese = staticCompositionLocalOf { false }
@Composable fun t(zh: String, en: String): String = if (Chinese.current) zh else en
@Composable fun label(value: String) = when (value) {
    "dns_system" -> t("系统", "System")
    "dns_proxy" -> t("代理", "Proxy")
    "doh" -> "DoH"
    "dot" -> "DoT"
    "vpn_tunnel" -> t("VPN 接口无法启动，请检查系统设置", "VPN interface unavailable. Check system settings.")
    "vpn_permission" -> t("请从首页启动并允许系统 VPN 权限", "Start from Home to grant VPN access")
    "local_mode" -> t("本地代理", "Local")
    "root_mode" -> "Root"
    "vpn_mode" -> "VPN"
    "mainland" -> t("大陆直连", "Mainland China")
    "vpn" -> t("检测到其他 VPN，已停止接管", "Stopped interception after detecting a VPN")
    "export" -> t("日志导出", "Report export")
    "suffix" -> t("域名后缀", "Suffix")
    "domain" -> t("域名", "Domain")
    "keyword" -> t("关键词", "Keyword")
    "port" -> t("端口", "Port")
    "ip", "cidr", "udp" -> value.uppercase()
    "ipv4_first" -> t("优先 IPv4", "IPv4 first")
    "ipv6_first" -> t("优先 IPv6", "IPv6 first")
    "ipv4_only" -> t("仅 IPv4", "IPv4 only")
    "ipv6_only" -> t("仅 IPv6", "IPv6 only")
    "system" -> t("跟随系统", "System")
    "dark" -> t("深色", "Dark")
    "light" -> t("浅色", "Light")
    "black" -> "AMOLED"
    "jade" -> t("松绿", "Pine")
    "blue" -> t("靛蓝", "Indigo")
    "rose" -> t("莓红", "Berry")
    "dynamic" -> t("动态取色", "Dynamic")
    "zh" -> "简体中文"
    "en" -> "English"
    "proxy" -> t("全局代理", "Proxy")
    "direct" -> t("全局直连", "Direct")
    "rules" -> t("规则分流", "Rules")
    "block" -> t("拦截", "Block")
    "auto" -> t("自动", "Auto")
    "balanced" -> t("均衡", "Balanced")
    "latency" -> t("低延迟", "Low latency")
    "performance" -> t("性能", "Performance")
    "weak" -> t("弱网", "Weak network")
    "power" -> t("省电", "Power saving")
    "custom" -> t("自定义", "Custom")
    "quic" -> "QUIC"
    "tcp" -> "TCP"
    "core" -> t("内核无法启动，请检查配置和端口", "Check the configuration and ports")
    "guard" -> t("检查 Root、VPN 冲突和双栈 TPROXY", "Check root access, VPN conflicts and dual-stack TPROXY")
    "exit" -> t("内核失去响应，请检查网络并按需恢复", "Core stopped responding. Check networking and recover if needed.")
    "vault" -> t("无法解密配置", "Cannot decrypt settings")
    "foreground" -> t("系统限制后台启动，请从首页连接", "Background launch restricted. Connect from Home.")
    "config" -> t("请先导入节点", "Import a node to get started")
    "network" -> t("网络", "Network")
    "recover" -> t("检查残留规则，必要时执行紧急恢复", "Check for residual rules and run recovery if needed")
    "recovered" -> t("已执行恢复", "Recovery completed")
    "OFF" -> t("未连接", "Disconnected")
    "RUNNING" -> t("运行中", "Running")
    "STARTING" -> t("正在启动", "Starting")
    "STOPPING" -> t("正在停止", "Stopping")
    "ERROR" -> t("需要检查", "Needs attention")
    else -> value
}

@Composable fun LyrisTheme(profile: Profile, content: @Composable (Boolean) -> Unit) {
    val dark = when (profile.theme) {
        "system" -> isSystemInDarkTheme()
        "light" -> false
        else -> true
    }
    val ctx = LocalContext.current
    val colors = remember(profile.accent, profile.theme, dark, ctx) {
        val palette = if (profile.accent == "dynamic" && Build.VERSION.SDK_INT >= 31) {
            if (dark) dynamicDarkColorScheme(ctx) else dynamicLightColorScheme(ctx)
        } else {
            val base = when (profile.accent) {
                "blue" -> Color(0xff2368df)
                "rose" -> Color(0xff9b415a)
                "jade", "dynamic" -> Color(0xff126454)
                else -> Color(android.graphics.Color.parseColor(profile.accent))
            }
            var primary = base
            repeat(12) {
                if (dark && primary.luminance() < .45f) primary = lerp(primary, Color.White, .18f)
                if (!dark && primary.luminance() > .18f) primary = lerp(primary, Color.Black, .2f)
            }
            val bg = if (dark) Color(0xff121418) else Color(0xfff7f8fa)
            val fg = if (dark) Color(0xfff2f4fd) else Color(0xff14171c)
            val faint = if (dark) Color(0xffbac1d0) else Color(0xff656c77)
            val tint = lerp(bg, primary, if (dark) .22f else .105f)
            (if (dark) darkColorScheme() else lightColorScheme()).copy(
                primary = primary, onPrimary = if (dark) Color(0xff121418) else Color.White,
                primaryContainer = tint, onPrimaryContainer = fg,
                secondary = primary, secondaryContainer = tint, onSecondaryContainer = fg,
                background = bg, onBackground = fg, surface = bg, onSurface = fg,
                surfaceContainerLowest = if (dark) Color(0xff16171b) else Color.White,
                surfaceContainerLow = if (dark) Color(0xff202329) else Color.White,
                surfaceContainer = bg, surfaceContainerHigh = lerp(bg, fg, .04f),
                surfaceContainerHighest = lerp(bg, fg, .085f), surfaceVariant = lerp(bg, fg, .07f),
                onSurfaceVariant = faint, outlineVariant = lerp(bg, fg, .09f), outline = faint,
                surfaceTint = primary,
            )
        }
        if (profile.theme == "black") palette.copy(background = Color.Black, surface = Color.Black,
            surfaceContainer = Color.Black, surfaceContainerLow = Color(0xff111313)) else palette
    }
    CompositionLocalProvider(Chinese provides profile.isChinese()) {
        MaterialTheme(colorScheme = colors) { content(dark) }
    }
}

@Composable fun Loading(locked: Boolean) {
    Surface(Modifier.fillMaxSize()) {
        Box(Modifier.padding(32.dp), contentAlignment = Alignment.Center) {
            if (locked) Text(t("无法解密本地配置，原文件已保留。", "Could not unlock settings. Your original file has been preserved."))
            else CircularProgressIndicator()
        }
    }
}

val colors: ColorScheme @Composable get() = MaterialTheme.colorScheme

@Composable fun Heading(title: String, action: @Composable RowScope.() -> Unit = {}) {
    Row(Modifier.fillMaxWidth().padding(top = 20.dp, bottom = 10.dp).heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(title, Modifier.weight(1f), fontSize = 31.sp, lineHeight = 40.sp, fontWeight = FontWeight.Normal, letterSpacing = 0.sp)
        action()
    }
}

@Composable fun Subhead(title: String) {
    Text(title, Modifier.padding(top = 20.dp, bottom = 6.dp), color = colors.onSurfaceVariant,
        fontSize = 13.sp, fontWeight = FontWeight.Medium)
}

@Composable fun Hint(value: String, error: Boolean = false) {
    Text(value, color = if (error) colors.error else colors.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium, fontSize = 13.sp, lineHeight = 19.sp)
}

@Composable fun Option(
    icon: ImageVector, title: String, summary: String = "", selected: Boolean = false,
    trailing: (@Composable () -> Unit)? = null, onClick: (() -> Unit)? = null,
) {
    val modifier = if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier
    Row(Modifier.fillMaxWidth().then(modifier).padding(vertical = 12.dp).heightIn(min = 34.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(15.dp)) {
        Icon(icon, contentDescription = null, tint = if (selected) colors.primary else colors.onSurfaceVariant,
            modifier = Modifier.size(21.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(title, fontWeight = FontWeight.Normal, fontSize = 16.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (summary.isNotEmpty()) Hint(summary)
        }
        if (trailing != null) trailing()
        else if (selected) Icon(Icons.Rounded.CheckCircle, t("已选中", "Selected"), tint = colors.primary)
        else if (onClick != null) Icon(Icons.Rounded.ChevronRight, null, tint = colors.outline)
    }
}

@Composable fun Toggle(icon: ImageVector, title: String, summary: String, checked: Boolean, change: (Boolean) -> Unit) {
    Option(icon, title, summary, trailing = { Switch(checked, null) }) { change(!checked) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable fun Choices(values: List<String>, current: String, choose: (String) -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        values.forEach { value ->
            val active = value == current
            Box(Modifier.clip(CircleShape).selectable(active, role = Role.RadioButton) { choose(value) }
                .heightIn(min = 48.dp), contentAlignment = Alignment.Center) {
                Text(label(value), modifier = Modifier.background(
                    if (active) colors.primaryContainer else colors.surfaceContainerLow, CircleShape)
                    .padding(horizontal = 15.dp, vertical = 9.dp), fontSize = 14.sp, lineHeight = 19.sp,
                    fontWeight = if (active) FontWeight.Medium else FontWeight.Normal,
                    color = if (active) colors.primary else colors.onSurface)
            }
        }
    }
}

@Composable fun Panel(
    title: String, dismiss: () -> Unit, action: String = t("保存", "Save"),
    onApply: (() -> Unit)? = null, enabled: Boolean = true, content: @Composable ColumnScope.() -> Unit,
) {
    Dialog(onDismissRequest = dismiss, properties = DialogProperties(
        usePlatformDefaultWidth = false, securePolicy = SecureFlagPolicy.SecureOn,
    )) {
        Surface(modifier = Modifier.widthIn(max = 560.dp).fillMaxWidth().padding(16.dp).imePadding()
            .windowInsetsPadding(WindowInsets.safeDrawing),
            shape = RoundedCornerShape(28.dp), color = colors.surfaceContainerLow) {
            Column(Modifier.padding(22.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Text(title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
                Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(9.dp), content = content)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = dismiss) {
                        Text(if (onApply != null) t("取消", "Cancel") else t("关闭", "Close"))
                    }
                    if (onApply != null) {
                        Spacer(Modifier.width(8.dp))
                        Button(onClick = onApply, enabled = enabled) { Text(action) }
                    }
                }
            }
        }
    }
}
