package com.lumo.drop

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.sin

object LumoColors {
    val Bg = Color(0xFF0B0C10)
    val Card = Color(0xFF14161D)
    val CardElevated = Color(0xFF191C26)
    val Border = Color(0xFF232734)
    val BorderAccent = Color(0x5538BDF8)
    val Accent = Color(0xFF38BDF8)
    val AccentDeep = Color(0xFF0284C7)
    val AccentTint = Color(0x1F38BDF8)
    val Success = Color(0xFF34D399)
    val SuccessTint = Color(0x1F34D399)
    val Danger = Color(0xFFF87171)
    val DangerTint = Color(0x1FF87171)
    val TextPrimary = Color(0xFFF3F4F6)
    val TextSecondary = Color(0xFF9CA3AF)
    val TextMuted = Color(0xFF6B7280)
    val Track = Color(0xFF232838)
}

private val LumoDarkScheme = darkColorScheme(
    primary = LumoColors.Accent,
    onPrimary = Color(0xFF041019),
    secondary = LumoColors.Success,
    background = LumoColors.Bg,
    onBackground = LumoColors.TextPrimary,
    surface = LumoColors.Card,
    onSurface = LumoColors.TextPrimary,
    surfaceVariant = LumoColors.CardElevated,
    onSurfaceVariant = LumoColors.TextSecondary,
    error = LumoColors.Danger,
    outline = LumoColors.Border
)

@Composable
fun LumoTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = LumoDarkScheme,
        content = content
    )
}

@Composable
fun LumoBentoCard(
    modifier: Modifier = Modifier,
    borderColor: Color = LumoColors.Border,
    containerColor: Color = LumoColors.Card,
    cornerRadius: Dp = 22.dp,
    content: @Composable () -> Unit
) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(cornerRadius),
        color = containerColor,
        border = BorderStroke(1.dp, borderColor),
        content = content
    )
}

/**
 * Custom animated Material 3 Expressive wavy linear progress bar.
 * Smoothly oscillates in a traveling sine wave while transferring,
 * supports indeterminate sweeping during discovery, and flattens + morphs
 * cleanly into emerald success green on completion.
 */
@Composable
fun LumoWavyProgressBar(
    progress: Float,
    indeterminate: Boolean,
    isSuccess: Boolean,
    isError: Boolean = false,
    modifier: Modifier = Modifier
        .fillMaxWidth()
        .height(20.dp)
) {
    val infinite = rememberInfiniteTransition(label = "wavy_phase")
    val phase by infinite.animateFloat(
        initialValue = 0f,
        targetValue = (2f * PI).toFloat(),
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1150, easing = LinearEasing),
            repeatMode = RepeatMode.Restart
        ),
        label = "phase"
    )
    val sweep by infinite.animateFloat(
        initialValue = -0.35f,
        targetValue = 1.0f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1350, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Restart
        ),
        label = "sweep"
    )

    val animatedProgress by animateFloatAsState(
        targetValue = if (isSuccess) 1f else progress.coerceIn(0f, 1f),
        animationSpec = tween(durationMillis = 180, easing = FastOutSlowInEasing),
        label = "progress"
    )
    val amplitudeFactor by animateFloatAsState(
        targetValue = if (isSuccess || isError) 0f else 1f,
        animationSpec = tween(durationMillis = 260),
        label = "amp"
    )

    val activeColor = when {
        isError -> LumoColors.Danger
        isSuccess -> LumoColors.Success
        else -> LumoColors.Accent
    }
    val glowColor = activeColor.copy(alpha = 0.28f)

    Canvas(modifier = modifier) {
        val w = size.width
        val cy = size.height / 2f
        val strokePx = 4.5.dp.toPx()
        val trackPx = 4.dp.toPx()
        val maxAmpPx = 4.2.dp.toPx() * amplitudeFactor
        val wavelengthPx = 28.dp.toPx()
        val edgePad = strokePx / 2f

        val startFrac: Float
        val endFrac: Float
        if (indeterminate && !isSuccess && !isError) {
            startFrac = sweep.coerceIn(0f, 1f)
            endFrac = (sweep + 0.36f).coerceIn(0f, 1f)
        } else {
            startFrac = 0f
            endFrac = animatedProgress.coerceIn(0f, 1f)
        }

        // Draw strictly from x = stroke/2 to fillX - stroke/2 so both start and end caps
        // remain smoothly rounded at every percentage (including 10% and below).
        val activeStartX = (w * startFrac + edgePad).coerceIn(edgePad, w - edgePad)
        val fillX = w * endFrac
        val activeEndX = (fillX - edgePad).coerceIn(edgePad, w - edgePad)
        val hasProgress = if (indeterminate && !isSuccess && !isError) {
            endFrac - startFrac > 0.005f
        } else {
            endFrac > 0.002f
        }

        // Background track (drawn flat across remaining range with clean cap gap)
        if (indeterminate && !isSuccess && !isError) {
            drawLine(
                color = LumoColors.Track,
                start = Offset(edgePad, cy),
                end = Offset(w - edgePad, cy),
                strokeWidth = trackPx,
                cap = StrokeCap.Round
            )
        } else if (activeEndX < w - edgePad - 4.dp.toPx()) {
            val trackStart = if (hasProgress) {
                (activeEndX + strokePx + 6.dp.toPx()).coerceAtLeast(edgePad)
            } else {
                edgePad
            }
            if (trackStart < w - edgePad) {
                drawLine(
                    color = LumoColors.Track,
                    start = Offset(trackStart, cy),
                    end = Offset(w - edgePad, cy),
                    strokeWidth = trackPx,
                    cap = StrokeCap.Round
                )
            }
        }

        // Active wavy stroke with rounded start & end tails
        if (hasProgress && activeEndX > activeStartX + 1f) {
            val path = Path()
            val stepPx = 2.5f
            val taperPx = 12.dp.toPx()
            var x = activeStartX
            var first = true
            while (x <= activeEndX) {
                val t = ((x - edgePad) / wavelengthPx) * (2f * PI.toFloat()) - phase
                // Taper amplitude gently at both ends so caps align horizontally with zero chop
                val distFromStart = ((x - activeStartX) / taperPx).coerceIn(0f, 1f)
                val distFromEnd = ((activeEndX - x) / taperPx).coerceIn(0f, 1f)
                val env = (distFromStart * distFromEnd).coerceIn(0f, 1f)
                val y = cy + sin(t) * maxAmpPx * env
                if (first) {
                    path.moveTo(x, y)
                    first = false
                } else {
                    path.lineTo(x, y)
                }
                x += stepPx
            }
            path.lineTo(activeEndX, cy)

            // Soft glow underneath
            drawPath(
                path = path,
                color = glowColor,
                style = Stroke(width = strokePx + 5.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
            )
            // Crisp main wave
            drawPath(
                path = path,
                color = activeColor,
                style = Stroke(width = strokePx, cap = StrokeCap.Round, join = StrokeJoin.Round)
            )
        } else if (hasProgress) {
            // Very small progress (fillX <= stroke): draw a smooth rounded glowing droplet
            val dotY = cy + sin(((activeStartX - edgePad) / wavelengthPx) * (2f * PI.toFloat()) - phase) * maxAmpPx * 0.25f
            drawCircle(
                color = glowColor,
                radius = (strokePx + 5.dp.toPx()) / 2f,
                center = Offset(activeStartX, dotY)
            )
            drawCircle(
                color = activeColor,
                radius = strokePx / 2f,
                center = Offset(activeStartX, dotY)
            )
        }
    }
}

@Composable
fun LumoLogoMark(modifier: Modifier = Modifier.size(68.dp)) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val pad = w * 0.04f
        val r = w * 0.27f

        // Outer soft halo
        drawCircle(
            brush = Brush.radialGradient(
                colors = listOf(Color(0x4038BDF8), Color.Transparent),
                center = Offset(w * 0.5f, h * 0.45f),
                radius = w * 0.55f
            ),
            radius = w * 0.55f
        )

        // Obsidian glass badge
        drawRoundRect(
            brush = Brush.linearGradient(
                colors = listOf(Color(0xFF1A1F2B), Color(0xFF0F1218)),
                start = Offset(0f, 0f),
                end = Offset(w, h)
            ),
            topLeft = Offset(pad, pad),
            size = Size(w - pad * 2, h - pad * 2),
            cornerRadius = CornerRadius(r, r)
        )
        drawRoundRect(
            brush = Brush.linearGradient(
                colors = listOf(Color(0x9938BDF8), Color(0x33232734), Color(0x6634D399)),
                start = Offset(0f, 0f),
                end = Offset(w, h)
            ),
            topLeft = Offset(pad, pad),
            size = Size(w - pad * 2, h - pad * 2),
            cornerRadius = CornerRadius(r, r),
            style = Stroke(width = 1.4.dp.toPx())
        )

        // Signal arc
        val arcSize = w * 0.44f
        drawArc(
            color = Color(0x7338BDF8),
            startAngle = 195f,
            sweepAngle = 150f,
            useCenter = false,
            topLeft = Offset((w - arcSize) / 2f, h * 0.29f),
            size = Size(arcSize, arcSize),
            style = Stroke(width = w * 0.052f, cap = StrokeCap.Round)
        )

        // Upward beaming arrow
        val cx = w * 0.5f
        val arrow = Path().apply {
            moveTo(cx, h * 0.25f)
            lineTo(cx + w * 0.16f, h * 0.44f)
            moveTo(cx, h * 0.25f)
            lineTo(cx - w * 0.16f, h * 0.44f)
            moveTo(cx, h * 0.27f)
            lineTo(cx, h * 0.65f)
        }
        drawPath(
            path = arrow,
            brush = Brush.verticalGradient(
                colors = listOf(Color(0xFF7DD3FC), LumoColors.Accent),
                startY = h * 0.24f,
                endY = h * 0.66f
            ),
            style = Stroke(width = w * 0.088f, cap = StrokeCap.Round, join = StrokeJoin.Round)
        )

        // Dock bar in emerald
        drawLine(
            color = LumoColors.Success,
            start = Offset(cx - w * 0.13f, h * 0.74f),
            end = Offset(cx + w * 0.13f, h * 0.74f),
            strokeWidth = w * 0.068f,
            cap = StrokeCap.Round
        )
    }
}

@Composable
fun LumoSuccessCheck(modifier: Modifier = Modifier.size(28.dp)) {
    val progress by animateFloatAsState(
        targetValue = 1f,
        animationSpec = tween(durationMillis = 320, easing = FastOutSlowInEasing),
        label = "check_draw"
    )
    Canvas(modifier = modifier) {
        val r = size.minDimension / 2f
        drawCircle(color = LumoColors.SuccessTint, radius = r)
        drawCircle(
            color = LumoColors.Success,
            radius = r - 1.dp.toPx(),
            style = Stroke(width = 1.6.dp.toPx())
        )
        val full = Path().apply {
            moveTo(size.width * 0.29f, size.height * 0.52f)
            lineTo(size.width * 0.44f, size.height * 0.67f)
            lineTo(size.width * 0.72f, size.height * 0.36f)
        }
        val pm = PathMeasure()
        pm.setPath(full, false)
        val partial = Path()
        pm.getSegment(0f, pm.length * progress, partial, true)
        drawPath(
            path = partial,
            color = LumoColors.Success,
            style = Stroke(width = 2.6.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
        )
    }
}

// --- Lean Canvas Vector Icons (saves several MB vs material-icons-extended!) ---

@Composable
fun QrCodeIcon(color: Color, modifier: Modifier = Modifier.size(20.dp)) {
    Canvas(modifier = modifier) {
        val s = size.minDimension
        val sw = s * 0.09f
        val box = s * 0.32f
        val stroke = Stroke(width = sw, cap = StrokeCap.Round, join = StrokeJoin.Round)
        val pad = s * 0.1f
        // Three corner finder squares
        drawRoundRect(color, Offset(pad, pad), Size(box, box), CornerRadius(s * 0.05f), stroke)
        drawRoundRect(color, Offset(s - pad - box, pad), Size(box, box), CornerRadius(s * 0.05f), stroke)
        drawRoundRect(color, Offset(pad, s - pad - box), Size(box, box), CornerRadius(s * 0.05f), stroke)
        // Bottom-right data dots
        val dot = s * 0.12f
        drawRoundRect(color, Offset(s - pad - box, s - pad - box), Size(dot, dot), CornerRadius(2f))
        drawRoundRect(color, Offset(s - pad - dot, s - pad - dot), Size(dot, dot), CornerRadius(2f))
        drawRoundRect(color, Offset(s - pad - dot, s - pad - box), Size(dot, dot), CornerRadius(2f))
        drawRoundRect(color, Offset(s - pad - box, s - pad - dot), Size(dot, dot), CornerRadius(2f))
    }
}

@Composable
fun MonitorIcon(color: Color, modifier: Modifier = Modifier.size(22.dp)) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val stroke = Stroke(width = w * 0.085f, cap = StrokeCap.Round, join = StrokeJoin.Round)
        drawRoundRect(
            color = color,
            topLeft = Offset(w * 0.1f, h * 0.16f),
            size = Size(w * 0.8f, h * 0.52f),
            cornerRadius = CornerRadius(w * 0.1f),
            style = stroke
        )
        drawLine(color, Offset(w * 0.5f, h * 0.68f), Offset(w * 0.5f, h * 0.84f), strokeWidth = stroke.width, cap = StrokeCap.Round)
        drawLine(color, Offset(w * 0.3f, h * 0.84f), Offset(w * 0.7f, h * 0.84f), strokeWidth = stroke.width, cap = StrokeCap.Round)
    }
}

@Composable
fun FileUploadIcon(color: Color, modifier: Modifier = Modifier.size(20.dp)) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val sw = w * 0.09f
        val path = Path().apply {
            moveTo(w * 0.2f, h * 0.68f)
            lineTo(w * 0.2f, h * 0.82f)
            lineTo(w * 0.8f, h * 0.82f)
            lineTo(w * 0.8f, h * 0.68f)
            moveTo(w * 0.5f, h * 0.62f)
            lineTo(w * 0.5f, h * 0.18f)
            moveTo(w * 0.32f, h * 0.36f)
            lineTo(w * 0.5f, h * 0.18f)
            lineTo(w * 0.68f, h * 0.36f)
        }
        drawPath(path, color, style = Stroke(sw, cap = StrokeCap.Round, join = StrokeJoin.Round))
    }
}

@Composable
fun ClipboardIcon(color: Color, modifier: Modifier = Modifier.size(20.dp)) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val sw = w * 0.09f
        val stroke = Stroke(sw, cap = StrokeCap.Round, join = StrokeJoin.Round)
        drawRoundRect(
            color = color,
            topLeft = Offset(w * 0.2f, h * 0.22f),
            size = Size(w * 0.6f, h * 0.66f),
            cornerRadius = CornerRadius(w * 0.1f),
            style = stroke
        )
        drawRoundRect(
            color = color,
            topLeft = Offset(w * 0.35f, h * 0.12f),
            size = Size(w * 0.3f, h * 0.16f),
            cornerRadius = CornerRadius(w * 0.05f),
            style = stroke
        )
        drawLine(color, Offset(w * 0.36f, h * 0.48f), Offset(w * 0.64f, h * 0.48f), sw, StrokeCap.Round)
        drawLine(color, Offset(w * 0.36f, h * 0.66f), Offset(w * 0.56f, h * 0.66f), sw, StrokeCap.Round)
    }
}

@Composable
fun CloseIcon(color: Color, modifier: Modifier = Modifier.size(18.dp)) {
    Canvas(modifier = modifier) {
        val pad = size.minDimension * 0.22f
        val sw = size.minDimension * 0.11f
        drawLine(color, Offset(pad, pad), Offset(size.width - pad, size.height - pad), sw, StrokeCap.Round)
        drawLine(color, Offset(size.width - pad, pad), Offset(pad, size.height - pad), sw, StrokeCap.Round)
    }
}

@Composable
fun PulseIcon(color: Color, modifier: Modifier = Modifier.size(20.dp)) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val path = Path().apply {
            moveTo(w * 0.08f, h * 0.52f)
            lineTo(w * 0.30f, h * 0.52f)
            lineTo(w * 0.42f, h * 0.22f)
            lineTo(w * 0.58f, h * 0.78f)
            lineTo(w * 0.70f, h * 0.52f)
            lineTo(w * 0.92f, h * 0.52f)
        }
        drawPath(path, color, style = Stroke(w * 0.09f, cap = StrokeCap.Round, join = StrokeJoin.Round))
    }
}

@Composable
fun WarningIcon(color: Color, modifier: Modifier = Modifier.size(24.dp)) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val r = size.minDimension / 2f
        drawCircle(color = color.copy(alpha = 0.16f), radius = r)
        drawCircle(color = color, radius = r - 1.dp.toPx(), style = Stroke(1.6.dp.toPx()))
        drawLine(color, Offset(w * 0.5f, h * 0.28f), Offset(w * 0.5f, h * 0.56f), 2.4.dp.toPx(), StrokeCap.Round)
        drawCircle(color = color, radius = 1.5.dp.toPx(), center = Offset(w * 0.5f, h * 0.72f))
    }
}

@Composable
fun KeyboardIcon(color: Color, modifier: Modifier = Modifier.size(18.dp)) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val sw = w * 0.09f
        drawRoundRect(
            color = color,
            topLeft = Offset(w * 0.08f, h * 0.24f),
            size = Size(w * 0.84f, h * 0.52f),
            cornerRadius = CornerRadius(w * 0.1f),
            style = Stroke(sw)
        )
        drawLine(color, Offset(w * 0.24f, h * 0.42f), Offset(w * 0.30f, h * 0.42f), sw, StrokeCap.Round)
        drawLine(color, Offset(w * 0.47f, h * 0.42f), Offset(w * 0.53f, h * 0.42f), sw, StrokeCap.Round)
        drawLine(color, Offset(w * 0.70f, h * 0.42f), Offset(w * 0.76f, h * 0.42f), sw, StrokeCap.Round)
        drawLine(color, Offset(w * 0.30f, h * 0.60f), Offset(w * 0.70f, h * 0.60f), sw, StrokeCap.Round)
    }
}

@Composable
fun BoxSpacer(size: Dp) {
    Box(modifier = Modifier.size(size))
}
