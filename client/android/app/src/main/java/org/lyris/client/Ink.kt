package org.lyris.client

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// The same pen, rounded ends and optical bounds on every navigation and node action.
private fun line(name: String, d: String, weight: Float = 1.75f) =
    ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f).apply {
        addPath(PathParser().parsePathString(d).toNodes(), stroke = SolidColor(Color.Black),
            strokeLineWidth = weight, strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round)
    }.build()

internal object Ink {
    val globe = line("globe", "M21.5 12A9.5 9.5 0 1 1 2.5 12A9.5 9.5 0 1 1 21.5 12ZM3 12H21M12 2.5C6.2 7 6.2 17 12 21.5C17.8 17 17.8 7 12 2.5Z")
    val direct = line("direct", "M3 12H21M14 5L21 12L14 19")
    val log = line("log", "M6 3H18Q21 3 21 6V18Q21 21 18 21H6Q3 21 3 18V6Q3 3 6 3ZM8 8H16M8 12H16M8 16H12")
    val nodes = line("nodes", "M3 10.6L20 3Q21.4 2.5 21 4L16.4 20.1Q16 21.5 14.9 20.5L9.6 15.4L9.5 20L12.3 17.9M9.6 15.4L16.3 8.4L7.3 13.2L3 12Q1.5 11.3 3 10.6Z")
    val routes = line("routes", "M20 4H11Q9 4 7.6 6L3 12L7.6 18Q9 20 11 20H14M3 12H14M19 12H20M19 20H20")
    val activity = line("activity", "M2 12H6L9.4 3.5L14.1 20.5L17.6 12H22")
    val settings = line("settings", "M10.6 2.5Q12 1.7 13.4 2.5L19.6 6Q21 6.8 21 8.5V15.5Q21 17.2 19.6 18L13.4 21.5Q12 22.3 10.6 21.5L4.4 18Q3 17.2 3 15.5V8.5Q3 6.8 4.4 6ZM15.6 12A3.6 3.6 0 1 1 8.4 12A3.6 3.6 0 1 1 15.6 12Z")
    val copy = line("copy", "M10 7H6Q2.8 7 2.8 10.2V18Q2.8 21.2 6 21.2H14Q17 21.2 17 18V10Q17 7 14 7ZM8 3.4Q8.7 2.8 10 2.8H18Q21.2 2.8 21.2 6V14Q21.2 15.3 20.6 16")
    val edit = line("edit", "M12 4H6Q3 4 3 7V18Q3 21 6 21H17Q20 21 20 18V12M9 15L9.6 11.6L18 3.2Q19.5 1.7 21 3.2Q22.4 4.6 21 6L12.5 14.4Z")
    val delete = line("delete", "M3.5 6.5H20.5M9 6V4.5Q9 3 10.5 3H13.5Q15 3 15 4.5V6M5.4 7L6.3 19Q6.4 21 8.5 21H15.5Q17.6 21 17.7 19L18.6 7M10 10.5V17M14 10.5V17")
    val add = line("add", "M12 3V21M3 12H21", 1.9f)
    val speed = line("speed", "M9 2H15M12 2V5M18 7L20 5M20.4 13.5A8.4 8.4 0 1 1 3.6 13.5A8.4 8.4 0 1 1 20.4 13.5ZM12 13.5L15 9.8")
    val power = line("power", "M12 2.2V11M6.4 5.5A9 9 0 1 0 17.6 5.5", 2f)
    val search = line("search", "M17.4 10.4A7 7 0 1 1 3.4 10.4A7 7 0 1 1 17.4 10.4ZM15.6 15.6L21 21")
    val link = line("link", "M10 7H7A5 5 0 1 0 7 17H10M14 7H17A5 5 0 1 1 17 17H14M8 12H16")
    val down = line("down", "M5 9L12 16L19 9")
    val up = line("up", "M5 15L12 8L19 15")
}

internal fun Modifier.lift(height: Int = 6) = shadow(height.dp, CircleShape, clip = true,
    ambientColor = Color(0x361B2A4A), spotColor = Color(0x2A1B2A4A))

@Composable internal fun RoundAction(
    icon: ImageVector, title: String, active: Boolean = false, onClick: () -> Unit,
) {
    IconButton(onClick = onClick, modifier = Modifier.size(46.dp)) {
        Surface(
            modifier = Modifier.size(40.dp).lift(4),
            shape = CircleShape,
            color = if (active) colors.primaryContainer else colors.surfaceContainerLow,
            border = cardBorder(active),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(icon, title, Modifier.size(20.dp), tint = if (active) colors.primary else colors.onSurface)
            }
        }
    }
}

@Composable internal fun Dock(pages: List<Pair<String, ImageVector>>, current: Int, select: (Int) -> Unit) {
    val width = LocalWindowInfo.current.containerSize.width
    val compact = with(LocalDensity.current) { width.toDp().value / fontScale < 48f + 64f * pages.size }
    Surface(
        modifier = Modifier.navigationBarsPadding().padding(horizontal = 16.dp, vertical = 10.dp)
            .fillMaxWidth().lift(12),
        shape = CircleShape,
        color = colors.surfaceContainerLow,
        border = cardBorder(),
    ) {
        Row(Modifier.padding(5.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            pages.forEachIndexed { i, (name, glyph) ->
                val active = i == current
                val tint by animateColorAsState(if (active) colors.primary else colors.onSurfaceVariant, label = "tab ink")
                val paper by animateColorAsState(if (active) colors.primaryContainer else Color.Transparent, label = "tab tint")
                Column(Modifier.weight(1f).clip(CircleShape).background(paper)
                    .selectable(active, role = Role.Tab) { select(i) }.heightIn(min = 52.dp).padding(vertical = 5.dp),
                    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                    Icon(glyph, if (compact) name else null, Modifier.size(21.dp), tint)
                    if (!compact) {
                        Spacer(Modifier.height(2.dp))
                        Text(name, fontSize = 11.sp, lineHeight = 14.sp, color = tint,
                            fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
    }
}

// Empty-state illustration. Folded paper, one curved flight line, and a matching nav icon.
@Composable internal fun PaperPlane() {
    val blue = colors.primary
    val light = colors.primaryContainer
    val paper = colors.surfaceContainerLow
    Canvas(Modifier.size(196.dp, 120.dp)) {
        scale(size.width / 196f, size.height / 120f, Offset.Zero) {
            fun path(s: String) = PathParser().parsePathString(s).toPath()
            val round = Stroke(width = 1.8f, cap = StrokeCap.Round, join = StrokeJoin.Round)
            drawPath(path("M13 95C36 110 81 94 61 78C46 66 28 114 97 89"), blue.copy(alpha = .6f),
                style = Stroke(1.65f, cap = StrokeCap.Round, pathEffect = PathEffect.dashPathEffect(floatArrayOf(4f, 6f))))
            drawCircle(light, 50f, Offset(109f, 61f))
            val plane = path("M65 55L153 18Q157 16 156 21L131 97Q130 101 127 98L102 76L92 90L89 66L65 59Q60 57 65 55Z")
            drawPath(plane, paper)
            drawPath(path("M89 66L139 34L102 76L92 90Z"), blue)
            drawPath(path("M97 71L139 34L129 99Z"), light)
            drawPath(plane, blue, style = round)
            drawPath(path("M89 66L139 34L97 71L127 98M97 71L92 90"), blue, style = round)
            drawPath(path("M53 27H63M58 22V32M160 78H172M166 72V84"), blue, style = round)
            drawCircle(blue, 2f, Offset(35f, 60f))
            drawCircle(blue, 2f, Offset(173f, 48f))
        }
    }
}
