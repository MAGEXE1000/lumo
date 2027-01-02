package com.lumo.drop

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Typography
import androidx.compose.material3.WavyProgressIndicatorDefaults
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

object LumoColors {
    val Bg = Color(0xFF000000)
    val Card = Color(0xFF0D0D0D)
    val CardElevated = Color(0xFF161616)
    val Sheet = Color(0xFF0A0A0A)
    val Border = Color(0xFF1F1F1F)
    val BorderAccent = Color(0x40FFFFFF)
    val Accent = Color(0xFFFFFFFF)
    val OnAccent = Color(0xFF000000)
    val AccentTint = Color(0x14FFFFFF)
    val Success = Color(0xFF34D399)
    val SuccessTint = Color(0x1A34D399)
    val Danger = Color(0xFFEF4444)
    val DangerTint = Color(0x1AEF4444)
    val TextPrimary = Color(0xFFFFFFFF)
    val TextSecondary = Color(0xFFA3A3A3)
    val TextMuted = Color(0xFF666666)
    val Track = Color(0xFF242424)
}

/**
 * Tactile spring press scale (`0.965f` pressed -> `1.0f` bouncy release) for AMOLED buttons & tiles.
 */
fun Modifier.tactilePress(
    interactionSource: MutableInteractionSource,
    pressedScale: Float = 0.965f
): Modifier = composed {
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) pressedScale else 1f,
        animationSpec = spring(
            dampingRatio = Spring.DampingRatioMediumBouncy,
            stiffness = Spring.StiffnessMedium
        ),
        label = "tactile_press_scale"
    )
    this.graphicsLayer {
        scaleX = scale
        scaleY = scale
    }
}

private val LumoDarkScheme = darkColorScheme(
    primary = LumoColors.Accent,
    onPrimary = LumoColors.OnAccent,
    secondary = LumoColors.Success,
    onSecondary = Color(0xFF000000),
    background = LumoColors.Bg,
    onBackground = LumoColors.TextPrimary,
    surface = LumoColors.Card,
    onSurface = LumoColors.TextPrimary,
    surfaceVariant = LumoColors.CardElevated,
    onSurfaceVariant = LumoColors.TextSecondary,
    error = LumoColors.Danger,
    onError = Color(0xFFFFFFFF),
    outline = LumoColors.Border
)

val LumoTypography = Typography(
    displaySmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Bold,
        fontSize = 32.sp,
        lineHeight = 38.sp,
        letterSpacing = (-0.6).sp
    ),
    headlineSmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 20.sp,
        lineHeight = 26.sp,
        letterSpacing = (-0.3).sp
    ),
    titleLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 18.sp,
        lineHeight = 24.sp,
        letterSpacing = (-0.2).sp
    ),
    titleMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 16.sp,
        lineHeight = 22.sp,
        letterSpacing = (-0.1).sp
    ),
    titleSmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp
    ),
    bodyLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 22.sp
    ),
    bodyMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 13.5.sp,
        lineHeight = 19.sp
    ),
    bodySmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 12.sp,
        lineHeight = 17.sp
    ),
    labelLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp
    ),
    labelMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 12.sp,
        lineHeight = 16.sp
    ),
    labelSmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 11.sp,
        lineHeight = 14.sp,
        letterSpacing = 0.2.sp
    )
)

@Composable
fun LumoTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = LumoDarkScheme,
        typography = LumoTypography,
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
 * Official Material 3 Expressive wavy linear progress indicator (`androidx.compose.material3`).
 * Renders in crisp AMOLED monochrome white while transferring, emerald on success, and red on error,
 * flattening smoothly to amplitude 0 on completion or failure.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun LumoWavyProgressBar(
    progress: Float,
    indeterminate: Boolean,
    isSuccess: Boolean,
    isError: Boolean = false,
    modifier: Modifier = Modifier
        .fillMaxWidth()
        .height(14.dp)
) {
    val activeColor = when {
        isError -> LumoColors.Danger
        isSuccess -> LumoColors.Success
        else -> LumoColors.Accent
    }
    val density = LocalDensity.current
    val strokePx = with(density) { 4.dp.toPx() }
    val stroke = Stroke(width = strokePx, cap = StrokeCap.Round, join = StrokeJoin.Round)
    val animatedProgress by animateFloatAsState(
        targetValue = if (isSuccess) 1f else progress.coerceIn(0f, 1f),
        animationSpec = tween(durationMillis = 160, easing = FastOutSlowInEasing),
        label = "m3_wavy_progress"
    )

    if (indeterminate && !isSuccess && !isError) {
        LinearWavyProgressIndicator(
            modifier = modifier,
            color = activeColor,
            trackColor = LumoColors.Track,
            stroke = stroke,
            trackStroke = stroke,
            gapSize = 6.dp,
            amplitude = 1f,
            wavelength = WavyProgressIndicatorDefaults.LinearIndeterminateWavelength
        )
    } else {
        LinearWavyProgressIndicator(
            progress = { animatedProgress },
            modifier = modifier,
            color = activeColor,
            trackColor = LumoColors.Track,
            stroke = stroke,
            trackStroke = stroke,
            gapSize = 6.dp,
            stopSize = if (isSuccess) 0.dp else 4.dp,
            amplitude = { if (isSuccess || isError) 0f else 1f },
            wavelength = WavyProgressIndicatorDefaults.LinearDeterminateWavelength
        )
    }
}

/**
 * Pure AMOLED monochromatic Lumo Drop emblem:
 * clean solid white upward arrow over a short rounded dock pill on pure black.
 */
@Composable
fun LumoLogoMark(modifier: Modifier = Modifier.size(64.dp)) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val pad = w * 0.03f

        // Minimal matte black rounded square tile with subtle hairline border
        drawRoundRect(
            color = LumoColors.Card,
            topLeft = Offset(pad, pad),
            size = Size(w - pad * 2, h - pad * 2),
            cornerRadius = CornerRadius(w * 0.27f, w * 0.27f)
        )
        drawRoundRect(
            color = LumoColors.Border,
            topLeft = Offset(pad, pad),
            size = Size(w - pad * 2, h - pad * 2),
            cornerRadius = CornerRadius(w * 0.27f, w * 0.27f),
            style = Stroke(width = (w * 0.022f).coerceAtLeast(1.dp.toPx()))
        )

        // Pure white upward arrow
        val cx = w * 0.5f
        val arrowStroke = (w * 0.092f).coerceAtLeast(2.dp.toPx())
        val arrow = Path().apply {
            moveTo(cx - w * 0.175f, h * 0.45f)
            lineTo(cx, h * 0.26f)
            lineTo(cx + w * 0.175f, h * 0.45f)
            moveTo(cx, h * 0.275f)
            lineTo(cx, h * 0.625f)
        }
        drawPath(
            path = arrow,
            color = Color.White,
            style = Stroke(width = arrowStroke, cap = StrokeCap.Round, join = StrokeJoin.Round)
        )

        // Short clean rounded dock pill
        drawLine(
            color = Color.White,
            start = Offset(cx - w * 0.145f, h * 0.745f),
            end = Offset(cx + w * 0.145f, h * 0.745f),
            strokeWidth = (w * 0.072f).coerceAtLeast(2.dp.toPx()),
            cap = StrokeCap.Round
        )
    }
}

@Composable
fun LumoSuccessCheck(modifier: Modifier = Modifier.size(28.dp)) {
    val progress by animateFloatAsState(
        targetValue = 1f,
        animationSpec = tween(durationMillis = 280, easing = FastOutSlowInEasing),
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
        drawRoundRect(color, Offset(pad, pad), Size(box, box), CornerRadius(s * 0.05f), stroke)
        drawRoundRect(color, Offset(s - pad - box, pad), Size(box, box), CornerRadius(s * 0.05f), stroke)
        drawRoundRect(color, Offset(pad, s - pad - box), Size(box, box), CornerRadius(s * 0.05f), stroke)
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
