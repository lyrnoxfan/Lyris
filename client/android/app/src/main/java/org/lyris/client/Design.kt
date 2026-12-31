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
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.core.graphics.toColorInt

private val LocalChinese = staticCompositionLocalOf { false }
@Composable fun t(zh: String, en: String): String = if (LocalChinese.current) zh else en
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
    "auto", "dns_auto" -> t("自动", "Auto")
    "balanced" -> t("均衡", "Balanced")
    "latency" -> t("低延迟", "Low latency")
    "performance" -> t("性能", "Performance")
    "weak" -> t("弱网", "Weak network")
    "power" -> t("省电", "Power saving")
    "custom" -> t("自定义", "Custom")
    "h2" -> "HTTP/2"
    "h3" -> "HTTP/3"
    "https" -> t("HTTPS 自动", "HTTPS auto")
    "quic" -> "QUIC"
    "tcp" -> "TCP"
    "core" -> t("内核无法启动，请检查配置和端口", "Check the configuration and ports")
    "guard_timeout" -> t("Root 请求超时，请检查 KernelSU 授权", "Root timed out. Check KernelSU authorization.")
    "guard_lock" -> t("上一次接管尚未退出，请检查残留进程", "Previous root session still owns the lock")
    "guard_core" -> t("独立内核启动失败，请检查权限与配置", "Detached core startup failed. Check permissions and configuration.")
    "guard_socket" -> t("无法创建双栈透明套接字", "Could not open dual-stack transparent sockets")
    "guard_mangle4" -> t("无法读取 IPv4 mangle 规则，请检查 iptables", "Cannot read IPv4 mangle rules")
    "guard_mangle6" -> t("无法读取 IPv6 mangle 规则，请检查 ip6tables", "Cannot read IPv6 mangle rules")
    "guard_ip_rule" -> t("ip 无法读取策略规则", "Cannot read ip rule")
    "guard_table" -> t("ip 无法读取路由表或找不到空闲表", "Cannot read or allocate a routing table")
    "guard_mark" -> t("系统已占用可用的路由标记，请检查其他代理", "No free routing mark. Check other proxies")
    "guard_conflict" -> t("检测到其他透明代理规则，请先停止它", "Another transparent proxy owns active rules")
    "guard_tunnel" -> t("检测到活动的 VPN 或隧道接口", "An active tunnel or VPN was detected")
    "guard_journal" -> t("Root 无法保存恢复记录，请检查目录权限", "Cannot save the Root recovery journal")
    "guard_share" -> t("无法确认下游接口，请先开启系统网络共享或取消共享选择", "No matching downstream found. Start system tethering or clear sharing")
    "guard_tun" -> t("Root TUN 创建或交接失败。请检查 /dev/tun 和 Root 授权，关闭按应用规则。", "Could not create or transfer the Root TUN. Check /dev/tun, Root access and per-app rules.")
    "guard_bpf" -> t("bpf2socks 检测失败，请检查 cgroup、BPF 文件系统和权限", "bpf2socks probe failed. Check cgroups, bpffs and permissions")
    "guard_bridge" -> t("bpf2socks 桥接进程启动失败", "bpf2socks bridge failed to start")
    "guard_link" -> t("无法获取网络接口列表", "Cannot read network interfaces")
    "guard_check" -> t("路由安装后校验失败，已请求回滚", "Route verification failed. Rollback requested")
    "guard_policy" -> t("策略路由预检失败，请检查 VPN、其他代理或 ip 命令", "Policy preflight failed. Check VPNs, other proxies and ip support.")
    "guard_rules" -> t("TPROXY 规则安装失败，请检查 iptables 和 IPv6 支持", "TPROXY setup failed. Check iptables and IPv6 support.")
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

internal fun accentPreviewColor(key: String): Color? = when (key) {
    "blue" -> Color(0xff2563eb)
    "rose" -> Color(0xffbe2b57)
    "jade" -> Color(0xff0d7a64)
    else -> if (key.matches(Regex("#[0-9a-fA-F]{6}"))) Color(key.toColorInt()) else null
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
                "blue" -> Color(0xff2563eb)
                "rose" -> Color(0xffbe2b57)
                "jade", "dynamic" -> Color(0xff0d7a64)
                else -> Color(profile.accent.toColorInt())
            }
            var primary = base
            repeat(12) {
                if (dark && primary.luminance() < .42f) primary = lerp(primary, Color.White, .16f)
                if (!dark && primary.luminance() > .22f) primary = lerp(primary, Color.Black, .18f)
            }
            val bg = if (dark) Color(0xff0e1116) else Color(0xfff3f5f9)
            val fg = if (dark) Color(0xfff1f4fb) else Color(0xff11161f)
            val faint = if (dark) Color(0xff9aa5b8) else Color(0xff5e6778)
            val tint = lerp(bg, primary, if (dark) .24f else .115f)
            (if (dark) darkColorScheme() else lightColorScheme()).copy(
                primary = primary, onPrimary = if (dark) Color(0xff0b1019) else Color.White,
                primaryContainer = tint, onPrimaryContainer = if (dark) Color(0xffdce7ff) else primary,
                secondary = primary, secondaryContainer = tint, onSecondaryContainer = if (dark) Color(0xffdce7ff) else primary,
                background = bg, onBackground = fg, surface = bg, onSurface = fg,
                surfaceContainerLowest = if (dark) Color(0xff13171f) else Color.White,
                surfaceContainerLow = if (dark) Color(0xff171c25) else Color.White,
                surfaceContainer = bg,
                surfaceContainerHigh = if (dark) Color(0xff212836) else Color(0xffebeef5),
                surfaceContainerHighest = if (dark) Color(0xff2a3345) else Color(0xffe2e7f0),
                surfaceVariant = if (dark) Color(0xff1f2633) else Color(0xffe9edf5),
                onSurfaceVariant = faint,
                outlineVariant = if (dark) Color(0xff273041) else Color(0xffe1e6ef),
                outline = faint,
                surfaceTint = primary,
            )
        }
        if (profile.theme == "black") palette.copy(
            background = Color.Black, surface = Color.Black, surfaceContainer = Color.Black,
            surfaceContainerLowest = Color(0xff0a0c10),
            surfaceContainerLow = Color(0xff11141b),
            surfaceContainerHigh = Color(0xff1b202b),
            surfaceContainerHighest = Color(0xff242b38),
            outlineVariant = Color(0xff232a36),
        ) else palette
    }
    CompositionLocalProvider(LocalChinese provides profile.isChinese()) {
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
val isDarkSurface: Boolean @Composable get() = colors.background.luminance() < 0.5f
val goodColor: Color @Composable get() = if (isDarkSurface) Color(0xff4ade80) else Color(0xff15803d)
val warnColor: Color @Composable get() = if (isDarkSurface) Color(0xfffbbf24) else Color(0xffb45309)

@Composable internal fun cardBorder(highlighted: Boolean = false): BorderStroke {
    val color = if (highlighted) colors.primary.copy(alpha = if (isDarkSurface) 0.55f else 0.42f)
    else colors.outlineVariant.copy(alpha = if (isDarkSurface) 0.9f else 0.8f)
    return BorderStroke(if (highlighted) 1.5.dp else 1.dp, color)
}

@Composable internal fun SectionCard(
    modifier: Modifier = Modifier,
    shape: androidx.compose.ui.graphics.Shape = RoundedCornerShape(22.dp),
    highlighted: Boolean = false,
    color: Color = colors.surfaceContainerLow,
    content: @Composable ColumnScope.() -> Unit,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = shape,
        color = color,
        border = cardBorder(highlighted),
    ) {
        Column(content = content)
    }
}

@Composable internal fun InsetDivider(start: androidx.compose.ui.unit.Dp = 64.dp) {
    HorizontalDivider(
        modifier = Modifier.padding(start = start, end = 16.dp),
        color = colors.outlineVariant.copy(alpha = if (isDarkSurface) 0.75f else 0.65f),
    )
}

@Composable internal fun StatusDot(color: Color, active: Boolean = false, size: androidx.compose.ui.unit.Dp = 8.dp) {
    Box(Modifier.size(size + 6.dp), contentAlignment = Alignment.Center) {
        if (active) Box(Modifier.size(size + 6.dp).background(color.copy(alpha = 0.22f), CircleShape))
        Box(Modifier.size(size).background(color, CircleShape))
    }
}

@Composable internal fun BadgePill(
    text: String,
    color: Color = colors.primary,
    container: Color = colors.primaryContainer,
    icon: ImageVector? = null,
) {
    Row(
        modifier = Modifier.background(container, RoundedCornerShape(8.dp))
            .padding(horizontal = 8.dp, vertical = 3.5.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (icon != null) Icon(icon, null, Modifier.size(12.dp), tint = color)
        Text(text, color = color, fontSize = 11.5.sp, lineHeight = 14.sp,
            fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable fun Heading(title: String, action: @Composable RowScope.() -> Unit = {}) {
    Row(Modifier.fillMaxWidth().padding(top = 18.dp, bottom = 10.dp).heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(title, Modifier.weight(1f), fontSize = 29.sp, lineHeight = 36.sp,
            fontWeight = FontWeight.SemiBold, letterSpacing = (-0.5).sp)
        action()
    }
}

@Composable fun Subhead(title: String) {
    Text(title, Modifier.padding(start = 6.dp, top = 18.dp, bottom = 8.dp), color = colors.onSurfaceVariant,
        fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.3.sp)
}

@Composable fun Hint(value: String, error: Boolean = false) {
    Text(value, color = if (error) colors.error else colors.onSurfaceVariant,
        style = MaterialTheme.typography.bodyMedium, fontSize = 13.sp, lineHeight = 19.sp)
}

@Composable fun Option(
    icon: ImageVector, title: String, summary: String = "", selected: Boolean = false,
    trailing: (@Composable () -> Unit)? = null, inCard: Boolean = false, onClick: (() -> Unit)? = null,
) {
    val modifier = if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier
    val hPad = if (inCard) 15.dp else 4.dp
    Row(Modifier.fillMaxWidth().then(modifier).padding(horizontal = hPad, vertical = 13.dp).heightIn(min = 36.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(13.dp)) {
        Box(
            Modifier.size(36.dp).background(
                if (selected) colors.primaryContainer else colors.surfaceContainerHigh,
                RoundedCornerShape(11.dp),
            ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, tint = if (selected) colors.primary else colors.onSurfaceVariant,
                modifier = Modifier.size(19.dp))
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, fontWeight = FontWeight.Medium, fontSize = 15.5.sp, lineHeight = 21.sp,
                maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (summary.isNotEmpty()) Hint(summary)
        }
        if (trailing != null) trailing()
        else if (selected) Icon(Icons.Rounded.CheckCircle, t("已选中", "Selected"), Modifier.size(20.dp), tint = colors.primary)
        else if (onClick != null) Icon(Icons.Rounded.ChevronRight, null, Modifier.size(20.dp), tint = colors.outline.copy(alpha = 0.7f))
    }
}

@Composable fun Toggle(
    icon: ImageVector, title: String, summary: String, checked: Boolean, inCard: Boolean = false, change: (Boolean) -> Unit,
) {
    Option(icon, title, summary, selected = checked, inCard = inCard, trailing = { Switch(checked, null) }) { change(!checked) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable fun Choices(
    values: List<String>, current: String, swatches: Boolean = false,
    caption: @Composable (String) -> String = { label(it) }, choose: (String) -> Unit,
) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        values.forEach { value ->
            val active = value == current
            val swatch = if (swatches) accentPreviewColor(value) else null
            Box(Modifier.clip(CircleShape).selectable(active, role = Role.RadioButton) { choose(value) }
                .heightIn(min = 44.dp), contentAlignment = Alignment.Center) {
                Row(
                    modifier = Modifier
                        .background(if (active) colors.primaryContainer else colors.surfaceContainerLow, CircleShape)
                        .border(
                            width = if (active) 1.25.dp else 1.dp,
                            color = if (active) colors.primary.copy(alpha = 0.45f) else colors.outlineVariant,
                            shape = CircleShape,
                        )
                        .padding(horizontal = 14.dp, vertical = 8.5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(7.dp),
                ) {
                    if (swatch != null) {
                        Box(Modifier.size(11.dp).background(swatch, CircleShape)
                            .border(1.dp, colors.onSurface.copy(alpha = 0.15f), CircleShape))
                    }
                    Text(caption(value), fontSize = 13.5.sp, lineHeight = 18.sp,
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                        color = if (active) colors.primary else colors.onSurface)
                }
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
        Surface(
            modifier = Modifier.widthIn(max = 560.dp).fillMaxWidth().padding(16.dp).imePadding()
                .windowInsetsPadding(WindowInsets.safeDrawing),
            shape = RoundedCornerShape(28.dp),
            color = colors.surfaceContainerLow,
            border = BorderStroke(1.dp, colors.outlineVariant),
            tonalElevation = 2.dp,
        ) {
            Column(Modifier.padding(22.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Text(title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
                Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(10.dp), content = content)
                Row(Modifier.fillMaxWidth().padding(top = 2.dp), horizontalArrangement = Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = dismiss) {
                        Text(if (onApply != null) t("取消", "Cancel") else t("关闭", "Close"))
                    }
                    if (onApply != null) {
                        Spacer(Modifier.width(8.dp))
                        Button(onClick = onApply, enabled = enabled, shape = CircleShape) { Text(action) }
                    }
                }
            }
        }
    }
}

@Composable internal fun LyrisMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismissRequest,
        offset = DpOffset(0.dp, 8.dp),
        shape = RoundedCornerShape(22.dp),
        containerColor = colors.surfaceContainerLow,
        tonalElevation = 0.dp,
        shadowElevation = if (isDarkSurface) 14.dp else 10.dp,
        border = cardBorder(),
        modifier = Modifier.widthIn(min = 228.dp, max = 280.dp),
    ) {
        Column(
            modifier = Modifier.padding(vertical = 4.dp),
            content = content,
        )
    }
}

@Composable internal fun LyrisMenuItem(
    icon: ImageVector,
    title: String,
    accent: Boolean = false,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp, vertical = 2.dp)
            .clip(RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            modifier = Modifier
                .size(34.dp)
                .background(
                    if (accent) colors.primaryContainer else colors.surfaceContainerHigh,
                    RoundedCornerShape(10.dp),
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                icon,
                contentDescription = null,
                modifier = Modifier.size(18.dp),
                tint = if (accent) colors.primary else colors.onSurfaceVariant,
            )
        }
        Text(
            title,
            modifier = Modifier.weight(1f),
            color = colors.onSurface,
            fontSize = 14.5.sp,
            lineHeight = 20.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable internal fun LyrisMenuDivider() {
    HorizontalDivider(
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 5.dp),
        color = colors.outlineVariant.copy(alpha = if (isDarkSurface) 0.75f else 0.7f),
    )
}

