package com.lumo.drop

import android.graphics.RenderEffect
import android.graphics.RuntimeShader
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.asComposeRenderEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cbrt
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

enum class WaveMode {
    VERTICAL,
    CENTER
}

enum class WavePalette {
    COLORFUL,
    GREEN
}

data class WaveTrigger(
    val seq: Long = 0L,
    val mode: WaveMode = WaveMode.VERTICAL,
    val palette: WavePalette = WavePalette.COLORFUL
)

data class WaveParams(
    val ring: Boolean,
    val anticipation: Float,
    val travel: Float,
    val linger: Float,
    val rimFade: Float,
    val pull: Float,
    val inhale: Float,
    val gatherGlow: Float,
    val gatherDots: Float,
    val amplitude: Float,
    val lensWidth: Float,
    val aberration: Float,
    val swell: Float,
    val blur: Float,
    val blurAhead: Float,
    val blurBehind: Float,
    val lead: Float,
    val tail: Float,
    val strength: Float,
    val rimWidth: Float,
    val rimUnevenness: Float,
    val rimStrength: Float,
    val rimSoftness: Float,
    val cornerRadius: Float,
    val rimPulse: Float,
    val hairlineWidth: Float,
    val hairlineOpacity: Float,
    val hairlineWhite: Float,
    val hairlineLinger: Float,
    val hairlineFade: Float,
    val particleCount: Int,
    val particleSize: Float,
    val particleReach: Float,
    val particleFlight: Float,
    val particleGap: Float,
    val particleLife: Float,
    val particleSpread: Float,
    val squash: Float
) {
    val totalDuration: Float
        get() = anticipation + maxOf(
            travel * 0.6f,
            linger + rimFade,
            linger + hairlineLinger + hairlineFade,
            particleLife
        )

    companion object {
        fun vertical(): WaveParams = WaveParams(
            ring = false,
            anticipation = 0.5f,
            travel = 2.28f,
            linger = -0.35f,
            rimFade = 3.03f,
            pull = 24f,
            inhale = 56f,
            gatherGlow = 0.33f,
            gatherDots = 1f,
            amplitude = 34f,
            lensWidth = 150f,
            aberration = 0.78f,
            swell = 22f,
            blur = 18f,
            blurAhead = 90f,
            blurBehind = 240f,
            lead = 130f,
            tail = 300f,
            strength = 0.92f,
            rimWidth = 14f,
            rimUnevenness = 1f,
            rimStrength = 0.82f,
            rimSoftness = 343f,
            cornerRadius = 62f,
            rimPulse = 0.6f,
            hairlineWidth = 1.5f,
            hairlineOpacity = 0.9f,
            hairlineWhite = 0.95f,
            hairlineLinger = 0.47f,
            hairlineFade = 3.0f,
            particleCount = 64,
            particleSize = 1.8f,
            particleReach = 150f,
            particleFlight = 30f,
            particleGap = 24f,
            particleLife = 2.19f,
            particleSpread = 1.0f,
            squash = 1.4f
        )

        fun center(): WaveParams = WaveParams(
            ring = true,
            anticipation = 0.25f,
            travel = 3.43f,
            linger = -0.35f,
            rimFade = 2.51f,
            pull = 14.4f,
            inhale = 33.6f,
            gatherGlow = 0f,
            gatherDots = 0f,
            amplitude = 20.4f,
            lensWidth = 90f,
            aberration = 0f,
            swell = 13.2f,
            blur = 10.8f,
            blurAhead = 54f,
            blurBehind = 144f,
            lead = 78f,
            tail = 180f,
            strength = 0.6f,
            rimWidth = 14f,
            rimUnevenness = 1f,
            rimStrength = 0.6f,
            rimSoftness = 205.8f,
            cornerRadius = 48f,
            rimPulse = 0.6f,
            hairlineWidth = 1.5f,
            hairlineOpacity = 0.9f,
            hairlineWhite = 0.95f,
            hairlineLinger = 0.96f,
            hairlineFade = 3.0f,
            particleCount = 89,
            particleSize = 1.8f,
            particleReach = 90f,
            particleFlight = 18f,
            particleGap = 11f,
            particleLife = 3.93f,
            particleSpread = 0.64f,
            squash = 1.0f
        )

        fun forMode(mode: WaveMode): WaveParams = when (mode) {
            WaveMode.VERTICAL -> vertical()
            WaveMode.CENTER -> center()
        }
    }
}

data class Oklab(val l: Float, val a: Float, val b: Float)

data class RgbF(val r: Float, val g: Float, val b: Float)

data class WaveTimeline(
    val elapsed: Float,
    val antProgress: Float,
    val waveProgress: Float,
    val wavePresence: Float,
    val rimClear: Float,
    val hairlineClear: Float,
    val particleProgress: Float,
    val gulpScale: Float
)

data class SparkleParticle(
    val xPx: Float,
    val yPx: Float,
    val radiusPx: Float,
    val alpha: Float,
    val color: RgbF
)

object DistortionWavesMath {
    private const val REFERENCE_AREA = 334836f
    private const val TWO_PI = (2.0 * PI).toFloat()

    // Exact golden-ratio / plastic-constant sequences from libraries.dev/waves (jt / _t)
    private const val C0 = 0.7548776662f
    private const val C1 = 0.8191725134f
    private const val C2 = 0.6710436067f
    private const val C3 = 0.4142135624f
    private const val C4 = 0.7320508076f
    private const val C5 = 0.2360679775f
    private const val C6 = 0.6180339887f
    private const val C7 = 0.6457513111f
    private const val C8 = 0.5497004779f
    private const val C9 = 0.6055512755f
    private const val C10 = 0.1231056256f
    private const val C11 = 0.472135955f

    // Exact dark Oklab palettes (RGB 0..255)
    private val COLORFUL_STOPS_RGB = arrayOf(
        intArrayOf(255, 201, 21),
        intArrayOf(126, 196, 255),
        intArrayOf(180, 40, 230),
        intArrayOf(235, 100, 160),
        intArrayOf(255, 176, 122),
        intArrayOf(154, 160, 255),
        intArrayOf(127, 217, 238)
    )
    private val COLORFUL_AHEAD_RGB = intArrayOf(255, 122, 182)
    private val COLORFUL_BEHIND_RGB = intArrayOf(90, 190, 255)

    private val GREEN_STOPS_RGB = arrayOf(
        intArrayOf(53, 186, 0),
        intArrayOf(140, 235, 90),
        intArrayOf(0, 196, 110),
        intArrayOf(190, 250, 130),
        intArrayOf(40, 160, 60),
        intArrayOf(110, 225, 160),
        intArrayOf(90, 210, 40)
    )
    private val GREEN_AHEAD_RGB = intArrayOf(196, 255, 120)
    private val GREEN_BEHIND_RGB = intArrayOf(0, 150, 70)

    private val COLORFUL_OKLAB = COLORFUL_STOPS_RGB.map { srgb255ToOklab(it[0], it[1], it[2]) }.toTypedArray()
    private val COLORFUL_AHEAD_OKLAB = srgb255ToOklab(COLORFUL_AHEAD_RGB[0], COLORFUL_AHEAD_RGB[1], COLORFUL_AHEAD_RGB[2])
    private val COLORFUL_BEHIND_OKLAB = srgb255ToOklab(COLORFUL_BEHIND_RGB[0], COLORFUL_BEHIND_RGB[1], COLORFUL_BEHIND_RGB[2])

    private val GREEN_OKLAB = GREEN_STOPS_RGB.map { srgb255ToOklab(it[0], it[1], it[2]) }.toTypedArray()
    private val GREEN_AHEAD_OKLAB = srgb255ToOklab(GREEN_AHEAD_RGB[0], GREEN_AHEAD_RGB[1], GREEN_AHEAD_RGB[2])
    private val GREEN_BEHIND_OKLAB = srgb255ToOklab(GREEN_BEHIND_RGB[0], GREEN_BEHIND_RGB[1], GREEN_BEHIND_RGB[2])

    fun referenceScale(widthPx: Float, heightPx: Float): Float {
        if (widthPx <= 0f || heightPx <= 0f) return 1f
        return sqrt((widthPx * heightPx) / REFERENCE_AREA).coerceIn(0.6f, 2.2f)
    }

    fun smoothstep(x: Float): Float {
        val i = x.coerceIn(0f, 1f)
        return i * i * (3f - 2f * i)
    }

    /**
     * Exact CSS cubic-bezier(x1, y1, x2, y2) solver via Newton-Raphson + bisection fallback.
     */
    fun cubicBezier(x1: Float, y1: Float, x2: Float, y2: Float, tInput: Float): Float {
        val t = tInput.coerceIn(0f, 1f)
        if (t <= 0f) return 0f
        if (t >= 1f) return 1f

        val cx = 3f * x1
        val bx = 3f * (x2 - x1) - cx
        val ax = 1f - cx - bx

        val cy = 3f * y1
        val by = 3f * (y2 - y1) - cy
        val ay = 1f - cy - by

        fun sampleX(u: Float): Float = ((ax * u + bx) * u + cx) * u
        fun sampleY(u: Float): Float = ((ay * u + by) * u + cy) * u
        fun derivX(u: Float): Float = (3f * ax * u + 2f * bx) * u + cx

        var u = t
        for (iter in 0 until 6) {
            val err = sampleX(u) - t
            if (abs(err) < 1e-6f) break
            val d = derivX(u)
            if (abs(d) < 1e-6f) break
            u = (u - err / d).coerceIn(0f, 1f)
        }

        if (abs(sampleX(u) - t) > 1e-4f) {
            var lo = 0f
            var hi = 1f
            u = t
            for (iter in 0 until 14) {
                val x = sampleX(u)
                if (x < t) lo = u else hi = u
                u = 0.5f * (lo + hi)
            }
        }
        return sampleY(u)
    }

    fun travelEase(t: Float): Float = cubicBezier(0.22f, 1f, 0.36f, 1f, t)

    fun clearEase(t: Float): Float = cubicBezier(0.42f, 0f, 0.58f, 1f, t)

    fun gulpReleaseEase(t: Float): Float = cubicBezier(0.34f, 1.35f, 0.64f, 1f, t)

    fun evaluateTimeline(elapsedSec: Float, params: WaveParams): WaveTimeline {
        val t = elapsedSec.coerceAtLeast(0f)
        val antProgress = if (params.anticipation > 1e-4f) {
            (t / params.anticipation).coerceIn(0f, 1f)
        } else 1f

        val after = (t - params.anticipation).coerceAtLeast(0f)
        val rawWave = if (params.travel > 1e-4f) (after / params.travel).coerceIn(0f, 1f) else 1f
        val waveProgress = travelEase(rawWave)

        // Wave presence ramps in cleanly at launch and fades smoothly as sweep finishes
        val launchIn = smoothstep((after / 0.14f).coerceIn(0f, 1f))
        val sweepOut = 1f - clearEase(((rawWave - 0.55f) / 0.45f).coerceIn(0f, 1f))
        val wavePresence = if (t < params.anticipation) 0f else (launchIn * sweepOut)

        val rimClear = if (params.rimFade > 1e-4f) {
            clearEase(((after - params.linger) / params.rimFade).coerceIn(0f, 1f))
        } else 1f

        val hairlineClear = if (params.hairlineFade > 1e-4f) {
            clearEase(((after - (params.linger + params.hairlineLinger)) / params.hairlineFade).coerceIn(0f, 1f))
        } else 1f

        val particleProgress = if (params.particleLife > 1e-4f) {
            (after / params.particleLife).coerceIn(0f, 1f)
        } else 1f

        // Pre-launch pull/gulp: compresses to 0.93 during anticipation, releases with cubic-bezier(.34,1.35,.64,1)
        val gulpDepth = if (params.ring) 0.035f else 0.07f
        val gulpScale = if (t < params.anticipation) {
            1f - gulpDepth * smoothstep(antProgress)
        } else {
            val releaseT = (after / 0.42f).coerceIn(0f, 1f)
            (1f - gulpDepth) + gulpDepth * gulpReleaseEase(releaseT)
        }

        return WaveTimeline(
            elapsed = t,
            antProgress = antProgress,
            waveProgress = waveProgress,
            wavePresence = wavePresence,
            rimClear = rimClear,
            hairlineClear = hairlineClear,
            particleProgress = particleProgress,
            gulpScale = gulpScale
        )
    }

    private fun srgbChannelToLinear(c: Float): Float =
        if (c <= 0.04045f) c / 12.92f else ((c + 0.055f) / 1.055f).pow(2.4f)

    private fun linearToSrgbChannel(c: Float): Float {
        val clamped = c.coerceIn(0f, 1f)
        return if (clamped <= 0.0031308f) {
            12.92f * clamped
        } else {
            1.055f * clamped.pow(1f / 2.4f) - 0.055f
        }
    }

    fun srgbToOklab(r: Float, g: Float, b: Float): Oklab {
        val lr = srgbChannelToLinear(r.coerceIn(0f, 1f))
        val lg = srgbChannelToLinear(g.coerceIn(0f, 1f))
        val lb = srgbChannelToLinear(b.coerceIn(0f, 1f))

        val l = 0.4122214708f * lr + 0.5363325363f * lg + 0.0514459929f * lb
        val m = 0.2119034982f * lr + 0.6806995451f * lg + 0.1073969566f * lb
        val s = 0.0883024619f * lr + 0.2817188376f * lg + 0.6299787005f * lb

        val l_ = cbrt(l.toDouble()).toFloat()
        val m_ = cbrt(m.toDouble()).toFloat()
        val s_ = cbrt(s.toDouble()).toFloat()

        return Oklab(
            l = 0.2104542553f * l_ + 0.7936177850f * m_ - 0.0040720468f * s_,
            a = 1.9779984951f * l_ - 2.4285922050f * m_ + 0.4505937099f * s_,
            b = 0.0259040371f * l_ + 0.7827717662f * m_ - 0.8086757660f * s_
        )
    }

    fun srgb255ToOklab(r: Int, g: Int, b: Int): Oklab =
        srgbToOklab(r / 255f, g / 255f, b / 255f)

    fun oklabToSrgb(c: Oklab): RgbF {
        val l_ = c.l + 0.3963377774f * c.a + 0.2158037573f * c.b
        val m_ = c.l - 0.1055613458f * c.a - 0.0638541728f * c.b
        val s_ = c.l - 0.0894841775f * c.a - 1.2914855480f * c.b

        val l = l_ * l_ * l_
        val m = m_ * m_ * m_
        val s = s_ * s_ * s_

        val lr = +4.0767416621f * l - 3.3077115913f * m + 0.2309699292f * s
        val lg = -1.2684380046f * l + 2.6097574011f * m - 0.3413193965f * s
        val lb = -0.0041960863f * l - 0.7034186147f * m + 1.7076147010f * s

        return RgbF(
            r = linearToSrgbChannel(lr),
            g = linearToSrgbChannel(lg),
            b = linearToSrgbChannel(lb)
        )
    }

    private fun mixOklab(a: Oklab, b: Oklab, f: Float): Oklab {
        val t = f.coerceIn(0f, 1f)
        return Oklab(
            l = a.l + (b.l - a.l) * t,
            a = a.a + (b.a - a.a) * t,
            b = a.b + (b.b - a.b) * t
        )
    }

    fun samplePaletteOklab(
        palette: WavePalette,
        flow: Float,
        d: Float,
        includeCore: Boolean = true
    ): Oklab {
        val stops = if (palette == WavePalette.GREEN) GREEN_OKLAB else COLORFUL_OKLAB
        val ahead = if (palette == WavePalette.GREEN) GREEN_AHEAD_OKLAB else COLORFUL_AHEAD_OKLAB
        val behind = if (palette == WavePalette.GREEN) GREEN_BEHIND_OKLAB else COLORFUL_BEHIND_OKLAB

        val wrapped = flow - floor(flow)
        val scaled = wrapped * 7f
        val idx = floor(scaled).toInt().mod(7)
        val nextIdx = (idx + 1) % 7
        val frac = smoothstep(scaled - floor(scaled))

        var col = mixOklab(stops[idx], stops[nextIdx], frac)

        // Ahead (+30, sigma 50) & behind (-84, sigma 72) tinting
        val aheadG = exp(-0.5f * ((d - 30f) / 50f).let { it * it })
        val behindG = exp(-0.5f * ((d + 84f) / 72f).let { it * it })
        col = mixOklab(col, ahead, 0.55f * aheadG)
        col = mixOklab(col, behind, 0.55f * behindG)

        // Chroma boost *1.22
        col = Oklab(col.l, col.a * 1.22f, col.b * 1.22f)

        // Bright white core vec3(0.99, 0, 0) at d = -8 (sigma = 26, factor = 0.7)
        if (includeCore) {
            val coreG = exp(-0.5f * ((d + 8f) / 26f).let { it * it })
            col = mixOklab(col, Oklab(0.99f, 0f, 0f), 0.7f * coreG)
        }
        return col
    }

    /**
     * Exact continuous superellipse rounded-rect SDF (n = 3.26, a = min(radius*1.528665, min(hx, hy))).
     * Negative inside rect, 0 on boundary, positive outside.
     */
    fun continuousRectSdf(px: Float, py: Float, hx: Float, hy: Float, radius: Float): Float {
        val ax = abs(px)
        val ay = abs(py)
        val a = min(radius * 1.528665f, min(hx, hy)).coerceAtLeast(1e-3f)
        val vx = ax - (hx - a)
        val vy = ay - (hy - a)
        return if (vx > 0f && vy > 0f) {
            val nx = (vx / a).pow(3.26f)
            val ny = (vy / a).pow(3.26f)
            ((nx + ny).pow(1f / 3.26f) - 1f) * a
        } else {
            max(ax - hx, ay - hy)
        }
    }

    fun perimeterLength(hx: Float, hy: Float, radius: Float): Float {
        val r = min(radius, min(hx, hy)).coerceAtLeast(0f)
        val ex = (hx - r).coerceAtLeast(0f)
        val ey = (hy - r).coerceAtLeast(0f)
        return 4f * (ex + ey + 0.5f * PI.toFloat() * r)
    }

    fun fractHash(h: Float, mul: Float, add: Float): Float {
        val v = sin(h * mul + add) * 43758.5453f
        return v - floor(v)
    }

    /**
     * 7 animated Gaussian rim lumps (je()) around perimeter P.
     */
    fun rimLumpFactor(s: Float, perimeter: Float, time: Float, unevenness: Float, pulse: Float): Float {
        if (perimeter <= 1e-3f) return 1f
        val normS = (s / perimeter) - floor(s / perimeter)
        var acc = 0f
        for (h in 0 until 7) {
            val hf = h.toFloat()
            val pos0 = fractHash(hf, 12.9898f, 1.3f)
            val vel = (fractHash(hf, 78.233f, 4.1f) - 0.5f) * 0.16f
            val weight = 0.45f + 0.55f * fractHash(hf, 39.425f, 2.7f)
            val center = (pos0 + vel * time).let { it - floor(it) }
            var dist = abs(normS - center)
            if (dist > 0.5f) dist = 1f - dist
            val width = 0.055f + 0.04f * fractHash(hf, 19.19f, 0.7f)
            val g = exp(-0.5f * (dist / width) * (dist / width))
            acc += g * weight
        }
        val wavePulse = 1f + pulse * 0.22f * sin(time * 2.6f)
        return (1f - 0.42f * unevenness + 0.92f * unevenness * acc) * wavePulse
    }

    fun rimShimmer(s: Float, perimeter: Float, time: Float): Float {
        if (perimeter <= 1e-3f) return 0.5f
        return 0.5f + 0.5f * sin(time * 3.4f - (s / perimeter) * 4f * PI.toFloat())
    }

    private fun seq(i: Int, c: Float): Float {
        val v = i * c
        return v - floor(v)
    }

    /**
     * Exact deterministic twinkling sparkle particles (`jt()` / `_t()`):
     * 64 particles for Vertical mode (+ gather dots during anticipation), 89 particles for Center mode.
     */
    fun computeParticles(
        widthPx: Float,
        heightPx: Float,
        elapsedSec: Float,
        params: WaveParams,
        palette: WavePalette
    ): List<SparkleParticle> {
        if (widthPx <= 1f || heightPx <= 1f) return emptyList()
        val k = referenceScale(widthPx, heightPx)
        val vw = widthPx / k
        val vh = heightPx / k
        val cx = vw * 0.5f
        val cy = vh * 0.5f

        val tl = evaluateTimeline(elapsedSec, params)
        val after = (elapsedSec - params.anticipation).coerceAtLeast(0f)
        val out = ArrayList<SparkleParticle>(params.particleCount)

        val maxR = hypot(cx, cy) + params.tail + params.swell
        val frontR = tl.waveProgress * maxR
        val frontY = (vh + params.lead * 0.45f) + (-params.tail - params.swell - (vh + params.lead * 0.45f)) * tl.waveProgress

        for (i in 1..params.particleCount) {
            val r0 = seq(i, C0)
            val r1 = seq(i, C1)
            val r2 = seq(i, C2)
            val r3 = seq(i, C3)
            val r4 = seq(i, C4)
            val r5 = seq(i, C5)
            val r6 = seq(i, C6)
            val r7 = seq(i, C7)
            val r8 = seq(i, C8)
            val r9 = seq(i, C9)
            val r10 = seq(i, C10)
            val r11 = seq(i, C11)

            // Anticipation gather dots in vertical mode (gatherDots = 1)
            if (elapsedSec < params.anticipation) {
                if (params.gatherDots <= 0.01f) continue
                val gatherEnv = sin(tl.antProgress * PI.toFloat()).coerceIn(0f, 1f) * params.gatherDots
                val gx = vw * (0.06f + 0.88f * r0)
                val pullUp = params.inhale * (0.25f + 0.75f * r1) * (1f - smoothstep(tl.antProgress))
                val gy = vh - 6f - pullUp
                val twinkle = 0.45f + 0.55f * sin(elapsedSec * (6f + 8f * r8) + r9 * TWO_PI)
                val alpha = (gatherEnv * twinkle * (0.35f + 0.55f * r4)).coerceIn(0f, 1f)
                if (alpha > 0.02f) {
                    val col = oklabToSrgb(
                        samplePaletteOklab(palette, 0.62f + r0 * 0.2f + elapsedSec * 0.13f, 10f, includeCore = false)
                    )
                    out.add(
                        SparkleParticle(
                            xPx = gx * k,
                            yPx = gy * k,
                            radiusPx = params.particleSize * (0.65f + 0.65f * r5) * k,
                            alpha = alpha,
                            color = col
                        )
                    )
                }
                continue
            }

            // Active wave particle birth/life envelope
            val stagger = r2 * 0.34f * params.particleLife
            val lifeSpan = (params.particleLife * (0.48f + 0.52f * r3)).coerceAtLeast(0.25f)
            val localAge = (after - stagger) / lifeSpan
            if (localAge <= 0f || localAge >= 1f) continue

            val fadeIn = smoothstep((localAge / 0.16f).coerceIn(0f, 1f))
            val fadeOut = 1f - clearEase(((localAge - 0.38f) / 0.62f).coerceIn(0f, 1f))
            val twinkleFreq = 7.5f + 11.5f * r8
            val twinkle = 0.38f + 0.62f * (0.5f + 0.5f * sin(elapsedSec * twinkleFreq + r9 * TWO_PI))

            val pxV: Float
            val pyV: Float
            val flow: Float
            if (params.ring) {
                val angle = r0 * TWO_PI + (r10 - 0.5f) * 0.25f * localAge
                val bend = 0.62f * sin(2f * angle + elapsedSec * 1.1f) +
                    0.38f * sin(3f * angle - elapsedSec * 1.5f + 1.7f)
                val baseDist = (r1 * maxR * params.particleSpread) +
                    params.particleGap +
                    params.particleFlight * travelEase(localAge)
                val waveBias = frontR * (0.45f + 0.55f * r6) + bend * params.swell
                val rad = (waveBias * 0.62f + baseDist * 0.38f).coerceAtMost(maxR)
                val tangential = (r11 - 0.5f) * params.particleReach * 0.18f * localAge
                pxV = cx + cos(angle) * rad - sin(angle) * tangential
                pyV = cy + sin(angle) * rad + cos(angle) * tangential
                flow = 0.62f + (angle / TWO_PI) + elapsedSec * 0.13f
            } else {
                val along = 0.04f + 0.92f * r0
                val mx = along * vw - cx
                val bend = 0.62f * sin(mx * 0.0058f + elapsedSec * 1.1f) +
                    0.38f * sin(mx * 0.01218f - elapsedSec * 1.5f + 1.7f)
                val driftX = (r10 - 0.5f) * params.particleReach * 0.24f * sin(localAge * PI.toFloat() + r11 * TWO_PI)
                pxV = along * vw + driftX
                val trailOffset = params.particleGap +
                    (r1 * params.particleReach * params.particleSpread) +
                    params.particleFlight * travelEase(localAge) * params.squash
                val wakeY = frontY + bend * params.swell + trailOffset * (0.35f + 0.65f * r6)
                pyV = wakeY.coerceIn(4f, vh - 4f)
                flow = 0.62f + along * 0.2f + elapsedSec * 0.13f + 0.05f * sin(pyV * 0.009f + elapsedSec)
            }

            if (pxV < -8f || pxV > vw + 8f || pyV < -8f || pyV > vh + 8f) continue

            val alpha = (fadeIn * fadeOut * twinkle * (0.55f + 0.45f * r4)).coerceIn(0f, 1f)
            if (alpha <= 0.015f) continue

            val sizeMul = 0.65f + 0.95f * r5 * (1f - 0.35f * localAge)
            val oklabCol = samplePaletteOklab(palette, flow, (r7 - 0.5f) * 60f, includeCore = r7 > 0.72f)
            val srgb = oklabToSrgb(Oklab((oklabCol.l + 0.12f).coerceAtMost(0.99f), oklabCol.a, oklabCol.b))

            out.add(
                SparkleParticle(
                    xPx = pxV * k,
                    yPx = pyV * k,
                    radiusPx = params.particleSize * sizeMul * k,
                    alpha = alpha,
                    color = srgb
                )
            )
        }
        return out
    }
}

/**
 * Exact AGSL (`RuntimeShader`) implementation of `https://libraries.dev/waves` for Android 13+ (API 33+):
 * - Real-time UI refraction along wave normal `w.n`
 * - Exact 5-band RGB chromatic aberration `spectrum[5]` + wave-crest blur (`blur`, `blurAhead`, `blurBehind`)
 * - Dark Oklab palettes (`colorful` & `green`) with `ahead` (+30/50), `behind` (-84/72), chroma *1.22,
 *   bright white core `vec3(0.99,0,0)` at `d=-8` (`sigma=26`, factor `0.7`), triangular dither
 * - Exact `continuousRectSDF` (n=3.26), 7-lump animated perimeter rim (`je()`), and shimmering `1.5pt`
 *   white inner hairline (`hairlineWhite=0.95`)
 */
private const val DISTORTION_WAVE_AGSL = """
uniform shader uContent;
uniform float2 uRes;
uniform float uScale;
uniform float uTime;
uniform float uRing;
uniform float uPalette;
uniform float uAnt;
uniform float uWaveProg;
uniform float uWavePresence;
uniform float uRimClear;
uniform float uHairlineClear;
uniform float uPull;
uniform float uInhale;
uniform float uGatherGlow;
uniform float uAmplitude;
uniform float uLensWidth;
uniform float uAberration;
uniform float uSwell;
uniform float uBlur;
uniform float uBlurAhead;
uniform float uBlurBehind;
uniform float uLead;
uniform float uTail;
uniform float uStrength;
uniform float uRimWidth;
uniform float uRimUnevenness;
uniform float uRimStrength;
uniform float uRimSoftness;
uniform float uCornerRadius;
uniform float uRimPulse;
uniform float uHairlineWidth;
uniform float uHairlineOpacity;
uniform float uHairlineWhite;

const float PI = 3.14159265359;
const float TWO_PI = 6.28318530718;

float sstep(float x) {
    float i = clamp(x, 0.0, 1.0);
    return i * i * (3.0 - 2.0 * i);
}

float srgbToLin(float c) {
    return (c <= 0.04045) ? (c / 12.92) : pow(max((c + 0.055) / 1.055, 0.0), 2.4);
}

float linToSrgb(float c) {
    float v = clamp(c, 0.0, 1.0);
    return (v <= 0.0031308) ? (12.92 * v) : (1.055 * pow(max(v, 0.0), 1.0 / 2.4) - 0.055);
}

float3 rgb255ToOklab(float3 rgb255) {
    float lr = srgbToLin(rgb255.r / 255.0);
    float lg = srgbToLin(rgb255.g / 255.0);
    float lb = srgbToLin(rgb255.b / 255.0);
    float l = 0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb;
    float m = 0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb;
    float s = 0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb;
    float l_ = pow(max(l, 0.0), 1.0 / 3.0);
    float m_ = pow(max(m, 0.0), 1.0 / 3.0);
    float s_ = pow(max(s, 0.0), 1.0 / 3.0);
    return float3(
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_
    );
}

float3 oklabToSrgb(float3 c) {
    float l_ = c.x + 0.3963377774 * c.y + 0.2158037573 * c.z;
    float m_ = c.x - 0.1055613458 * c.y - 0.0638541728 * c.z;
    float s_ = c.x - 0.0894841775 * c.y - 1.2914855480 * c.z;
    float l = l_ * l_ * l_;
    float m = m_ * m_ * m_;
    float s = s_ * s_ * s_;
    float lr =  4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    float lg = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    float lb = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
    return float3(linToSrgb(lr), linToSrgb(lg), linToSrgb(lb));
}

float3 paletteStopRgb(int idx) {
    if (uPalette > 0.5) {
        if (idx == 0) return float3(53.0, 186.0, 0.0);
        if (idx == 1) return float3(140.0, 235.0, 90.0);
        if (idx == 2) return float3(0.0, 196.0, 110.0);
        if (idx == 3) return float3(190.0, 250.0, 130.0);
        if (idx == 4) return float3(40.0, 160.0, 60.0);
        if (idx == 5) return float3(110.0, 225.0, 160.0);
        return float3(90.0, 210.0, 40.0);
    } else {
        if (idx == 0) return float3(255.0, 201.0, 21.0);
        if (idx == 1) return float3(126.0, 196.0, 255.0);
        if (idx == 2) return float3(180.0, 40.0, 230.0);
        if (idx == 3) return float3(235.0, 100.0, 160.0);
        if (idx == 4) return float3(255.0, 176.0, 122.0);
        if (idx == 5) return float3(154.0, 160.0, 255.0);
        return float3(127.0, 217.0, 238.0);
    }
}

float3 sampleBandColor(float flow, float d, float withCore) {
    float f = fract(flow) * 7.0;
    int i0 = int(floor(f));
    int i1 = (i0 + 1);
    if (i1 >= 7) i1 = 0;
    float t = sstep(fract(f));
    float3 c0 = rgb255ToOklab(paletteStopRgb(i0));
    float3 c1 = rgb255ToOklab(paletteStopRgb(i1));
    float3 col = mix(c0, c1, t);

    float3 aheadLab = rgb255ToOklab(uPalette > 0.5 ? float3(196.0, 255.0, 120.0) : float3(255.0, 122.0, 182.0));
    float3 behindLab = rgb255ToOklab(uPalette > 0.5 ? float3(0.0, 150.0, 70.0) : float3(90.0, 190.0, 255.0));

    float aG = exp(-0.5 * ((d - 30.0) / 50.0) * ((d - 30.0) / 50.0));
    float bG = exp(-0.5 * ((d + 84.0) / 72.0) * ((d + 84.0) / 72.0));
    col = mix(col, aheadLab, 0.55 * aG);
    col = mix(col, behindLab, 0.55 * bG);
    col.yz *= 1.22;

    if (withCore > 0.5) {
        float coreG = exp(-0.5 * ((d + 8.0) / 26.0) * ((d + 8.0) / 26.0));
        col = mix(col, float3(0.99, 0.0, 0.0), 0.7 * coreG);
    }
    return oklabToSrgb(col);
}

float3 spectrumWeight(int idx) {
    if (idx == 0) return float3(0.571, 0.0, 0.0);
    if (idx == 1) return float3(0.343, 0.206, 0.0);
    if (idx == 2) return float3(0.086, 0.588, 0.086);
    if (idx == 3) return float3(0.0, 0.206, 0.343);
    return float3(0.0, 0.0, 0.571);
}

float continuousRectSDF(float2 p, float2 halfSize, float radius) {
    float2 ap = abs(p);
    float a = max(min(radius * 1.528665, min(halfSize.x, halfSize.y)), 0.001);
    float2 v = ap - (halfSize - float2(a));
    if (v.x > 0.0 && v.y > 0.0) {
        float nx = pow(v.x / a, 3.26);
        float ny = pow(v.y / a, 3.26);
        return (pow(nx + ny, 1.0 / 3.26) - 1.0) * a;
    }
    return max(ap.x - halfSize.x, ap.y - halfSize.y);
}

float fractHash(float h, float mul, float add) {
    return fract(sin(h * mul + add) * 43758.5453);
}

float perimeterCoord(float2 p, float2 halfSize, float radius) {
    float r = max(min(radius, min(halfSize.x, halfSize.y)), 0.0);
    float ex = max(halfSize.x - r, 0.0);
    float ey = max(halfSize.y - r, 0.0);
    float ang = atan(p.y, p.x);
    float normAng = fract((ang + PI) / TWO_PI);
    float P = 4.0 * (ex + ey + 0.5 * PI * r);
    return normAng * P;
}

float triDither(float2 coord) {
    float r1 = fract(sin(dot(coord, float2(12.9898, 78.233))) * 43758.5453);
    float r2 = fract(sin(dot(coord + 17.3, float2(39.346, 11.135))) * 24634.6345);
    return (r1 + r2 - 1.0) / 255.0;
}

half4 main(float2 fragCoord) {
    float k = max(uScale, 0.1);
    float2 q = fragCoord / k;
    float2 vRes = uRes / k;
    float2 center = vRes * 0.5;
    float2 p = q - center;

    // 1. Exact wave field (ring vs vertical linear)
    float d;
    float2 wn;
    float along;
    float turn;
    if (uRing > 0.5) {
        float r = length(p);
        turn = atan(p.y, p.x);
        wn = (r > 0.001) ? (p / r) : float2(0.0, -1.0);
        float bend = 0.62 * sin(2.0 * turn + uTime * 1.1) + 0.38 * sin(3.0 * turn - uTime * 1.5 + 1.7);
        float maxR = length(center) + uTail + uSwell;
        float frontR = uWaveProg * maxR;
        d = r - (frontR + bend * uSwell);
        along = 0.5;
    } else {
        float mx = p.x;
        along = q.x / max(vRes.x, 1.0);
        turn = 0.0;
        float bend = 0.62 * sin(mx * 0.0058 + uTime * 1.1) + 0.38 * sin(mx * 0.01218 - uTime * 1.5 + 1.7);
        float dbendDx = 0.62 * 0.0058 * cos(mx * 0.0058 + uTime * 1.1) + 0.38 * 0.01218 * cos(mx * 0.01218 - uTime * 1.5 + 1.7);
        wn = normalize(float2(dbendDx * uSwell, -1.0));
        float frontY = mix(vRes.y + uLead * 0.45, -uTail - uSwell, uWaveProg);
        d = (frontY + bend * uSwell) - q.y;
    }

    // 2. Anticipation inhale displacement + active lens refraction
    float antBell = sin(clamp(uAnt, 0.0, 1.0) * PI) * (1.0 - step(0.999, uAnt));
    float2 inhaleDisp = float2(0.0);
    if (antBell > 0.001) {
        if (uRing > 0.5) {
            float rNorm = clamp(length(p) / max(length(center), 1.0), 0.0, 1.0);
            inhaleDisp = -wn * uPull * antBell * (1.0 - rNorm * 0.4);
        } else {
            float bottomProx = exp(-max(vRes.y - q.y, 0.0) / max(uInhale * 2.4, 1.0));
            inhaleDisp = float2(0.0, uPull * antBell * bottomProx);
        }
    }

    float lensSig = max(uLensWidth, 1.0);
    float normD = d / lensSig;
    float lensDisp = -uAmplitude * normD * exp(-0.5 * normD * normD) * uWavePresence;
    float2 baseOffsetPx = (wn * lensDisp + inhaleDisp) * k;

    // Wave-crest blur width using blurAhead & blurBehind
    float blurSigma = (d >= 0.0) ? max(uBlurAhead, 1.0) : max(uBlurBehind, 1.0);
    float blurEnv = exp(-0.5 * (d / blurSigma) * (d / blurSigma)) * uWavePresence;
    float blurSpanPx = uBlur * blurEnv * 0.32 * k;

    // 3. Exact 5-band RGB chromatic aberration spectrum[5] sampling uContent
    float3 refracted = float3(0.0);
    float alphaAcc = 0.0;
    float aberPx = uAberration * lensDisp * 0.55 * k;
    for (int i = 0; i < 5; i++) {
        float fi = float(i) - 2.0;
        float2 samplePos = fragCoord + baseOffsetPx + wn * (fi * aberPx + fi * 0.42 * blurSpanPx);
        float2 safePos = clamp(samplePos, float2(0.5), uRes - float2(0.5));
        half4 tex = uContent.eval(safePos);
        float3 w = spectrumWeight(i);
        refracted += float3(tex.rgb) * w;
        alphaAcc += float(tex.a) * 0.2;
    }

    // 4. Prismatic Oklab wave band (ge) + anticipation gatherGlow
    float flow = 0.62 + (uRing > 0.5 ? (turn / TWO_PI) : (along * 0.2)) + uTime * 0.13 + d * 0.0015 + (uRing > 0.5 ? 0.0 : 0.05 * sin(q.y * 0.009 + uTime));
    float bandSigma = (d >= 0.0) ? max(uLead, 1.0) : max(uTail, 1.0);
    float bandEnv = exp(-0.5 * (d / bandSigma) * (d / bandSigma)) * uWavePresence * uStrength;
    float3 bandColor = sampleBandColor(flow, d, 1.0);

    float gatherEnv = 0.0;
    if (uGatherGlow > 0.001 && antBell > 0.001 && uRing < 0.5) {
        float edgeDist = max(vRes.y - q.y, 0.0);
        gatherEnv = exp(-edgeDist / max(uInhale * 1.4, 1.0)) * antBell * uGatherGlow;
    }

    // 5. Continuous superellipse SDF + 7-lump animated perimeter rim (je) + shimmering white inner hairline
    float sd = continuousRectSDF(p, center, uCornerRadius);
    float insideMask = 1.0 - smoothstep(-1.0, 1.0, sd);
    float distIn = max(-sd, 0.0);

    float rClamp = max(min(uCornerRadius, min(center.x, center.y)), 0.0);
    float P = max(4.0 * (max(center.x - rClamp, 0.0) + max(center.y - rClamp, 0.0) + 0.5 * PI * rClamp), 1.0);
    float s = perimeterCoord(p, center, uCornerRadius);
    float normS = fract(s / P);

    float lumpAcc = 0.0;
    for (int h = 0; h < 7; h++) {
        float hf = float(h);
        float pos0 = fractHash(hf, 12.9898, 1.3);
        float vel = (fractHash(hf, 78.233, 4.1) - 0.5) * 0.16;
        float weight = 0.45 + 0.55 * fractHash(hf, 39.425, 2.7);
        float cPos = fract(pos0 + vel * uTime);
        float dist = abs(normS - cPos);
        dist = min(dist, 1.0 - dist);
        float wid = 0.055 + 0.04 * fractHash(hf, 19.19, 0.7);
        lumpAcc += exp(-0.5 * (dist / wid) * (dist / wid)) * weight;
    }
    float lumpMod = (1.0 - 0.42 * uRimUnevenness + 0.92 * uRimUnevenness * lumpAcc) * (1.0 + uRimPulse * 0.22 * sin(uTime * 2.6));

    // Rim illuminates cleanly behind the wave front and fades with Be (uRimClear)
    float wake = sstep(clamp((-d + 40.0) / 140.0, 0.0, 1.0));
    float rimActive = (1.0 - uRimClear) * max(wake, uWaveProg * 0.85) * insideMask;
    float rimTight = exp(-distIn / max(uRimWidth * lumpMod, 1.0));
    float rimSoft = exp(-distIn / max(uRimSoftness * 0.28 * lumpMod, 1.0)) * 0.34;
    float rimEnv = clamp((rimTight + rimSoft) * rimActive * uRimStrength, 0.0, 1.0);
    float3 rimColor = sampleBandColor(flow + 0.08, -28.0, 0.0);

    // Crisp shimmering inner hairline (1.5pt, hairlineWhite=0.95)
    float shimmer = 0.5 + 0.5 * sin(uTime * 3.4 - (s / P) * 4.0 * PI);
    float hlDist = abs(distIn - uHairlineWidth * 0.65);
    float hlMask = exp(-0.5 * (hlDist / max(uHairlineWidth * 0.55, 0.4)) * (hlDist / max(uHairlineWidth * 0.55, 0.4)));
    float hlActive = (1.0 - uHairlineClear) * max(wake, uWaveProg * 0.9) * insideMask;
    float hlEnv = hlMask * hlActive * uHairlineOpacity * (0.62 + 0.38 * shimmer);
    float3 hlColor = mix(rimColor, float3(1.0), uHairlineWhite);

    // Screen-like luminous composition so dark AMOLED cards glow without muddying text
    float3 waveGlow = bandColor * (bandEnv * 0.72 + gatherEnv) + rimColor * (rimEnv * 0.82);
    float3 outRgb = 1.0 - (1.0 - clamp(refracted, 0.0, 1.0)) * (1.0 - clamp(waveGlow, 0.0, 1.0));
    outRgb = mix(outRgb, hlColor, clamp(hlEnv, 0.0, 0.96));
    outRgb = clamp(outRgb + float3(triDither(fragCoord)), 0.0, 1.0);

    return half4(outRgb * alphaAcc, alphaAcc);
}
"""

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
private fun buildAgslRenderEffect(
    shader: RuntimeShader,
    widthPx: Float,
    heightPx: Float,
    params: WaveParams,
    palette: WavePalette,
    tl: WaveTimeline
): androidx.compose.ui.graphics.RenderEffect? = runCatching {
    val k = DistortionWavesMath.referenceScale(widthPx, heightPx)
    shader.setFloatUniform("uRes", widthPx, heightPx)
    shader.setFloatUniform("uScale", k)
    shader.setFloatUniform("uTime", tl.elapsed)
    shader.setFloatUniform("uRing", if (params.ring) 1f else 0f)
    shader.setFloatUniform("uPalette", if (palette == WavePalette.GREEN) 1f else 0f)
    shader.setFloatUniform("uAnt", tl.antProgress)
    shader.setFloatUniform("uWaveProg", tl.waveProgress)
    shader.setFloatUniform("uWavePresence", tl.wavePresence)
    shader.setFloatUniform("uRimClear", tl.rimClear)
    shader.setFloatUniform("uHairlineClear", tl.hairlineClear)
    shader.setFloatUniform("uPull", params.pull)
    shader.setFloatUniform("uInhale", params.inhale)
    shader.setFloatUniform("uGatherGlow", params.gatherGlow)
    shader.setFloatUniform("uAmplitude", params.amplitude)
    shader.setFloatUniform("uLensWidth", params.lensWidth)
    shader.setFloatUniform("uAberration", params.aberration)
    shader.setFloatUniform("uSwell", params.swell)
    shader.setFloatUniform("uBlur", params.blur)
    shader.setFloatUniform("uBlurAhead", params.blurAhead)
    shader.setFloatUniform("uBlurBehind", params.blurBehind)
    shader.setFloatUniform("uLead", params.lead)
    shader.setFloatUniform("uTail", params.tail)
    shader.setFloatUniform("uStrength", params.strength)
    shader.setFloatUniform("uRimWidth", params.rimWidth)
    shader.setFloatUniform("uRimUnevenness", params.rimUnevenness)
    shader.setFloatUniform("uRimStrength", params.rimStrength)
    shader.setFloatUniform("uRimSoftness", params.rimSoftness)
    shader.setFloatUniform("uCornerRadius", params.cornerRadius)
    shader.setFloatUniform("uRimPulse", params.rimPulse)
    shader.setFloatUniform("uHairlineWidth", params.hairlineWidth)
    shader.setFloatUniform("uHairlineOpacity", params.hairlineOpacity)
    shader.setFloatUniform("uHairlineWhite", params.hairlineWhite)
    RenderEffect.createRuntimeShaderEffect(shader, "uContent").asComposeRenderEffect()
}.getOrNull()

/**
 * Wraps any Compose surface (e.g., `ShareReceiverActivity`'s bottom sheet) with the live
 * `libraries.dev/waves` Distortion Waves engine:
 * - API 33+: real GPU AGSL `RuntimeShader` refracting & splitting live UI + Canvas sparkle particles
 * - API 26–32: high-precision Compose Canvas rendering the exact Oklab wave band, 7-lump rim,
 *   shimmering inner hairline, and sparkle particles
 * - Zero CPU/GPU cost when idle (`renderEffect = null`, no frame callback running).
 */
@Composable
fun DistortionWaveContainer(
    trigger: WaveTrigger,
    clipShape: Shape,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit
) {
    var boxSize by remember { mutableStateOf(IntSize.Zero) }
    var isPlaying by remember { mutableStateOf(false) }
    var elapsedSec by remember { mutableFloatStateOf(0f) }

    val params = remember(trigger.mode) { WaveParams.forMode(trigger.mode) }
    val runtimeShader = remember {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            runCatching { RuntimeShader(DISTORTION_WAVE_AGSL) }.getOrNull()
        } else {
            null
        }
    }

    LaunchedEffect(trigger.seq) {
        if (trigger.seq <= 0L) {
            isPlaying = false
            elapsedSec = 0f
            return@LaunchedEffect
        }
        val total = params.totalDuration
        isPlaying = true
        elapsedSec = 0f
        var startNanos = -1L
        try {
            while (true) {
                val frameNanos = withFrameNanos { it }
                if (startNanos < 0L) startNanos = frameNanos
                val sec = ((frameNanos - startNanos) / 1_000_000_000.0).toFloat()
                if (sec >= total) {
                    elapsedSec = total
                    break
                }
                elapsedSec = sec
            }
        } finally {
            isPlaying = false
        }
    }

    val timeline = if (isPlaying) {
        DistortionWavesMath.evaluateTimeline(elapsedSec, params)
    } else {
        null
    }

    val agslEffect = if (
        isPlaying &&
        timeline != null &&
        runtimeShader != null &&
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
        boxSize.width > 0 &&
        boxSize.height > 0
    ) {
        buildAgslRenderEffect(
            shader = runtimeShader,
            widthPx = boxSize.width.toFloat(),
            heightPx = boxSize.height.toFloat(),
            params = params,
            palette = trigger.palette,
            tl = timeline
        )
    } else {
        null
    }

    Box(
        modifier = modifier
            .onSizeChanged { boxSize = it }
            .graphicsLayer {
                if (timeline != null) {
                    scaleX = timeline.gulpScale
                    scaleY = timeline.gulpScale
                }
                if (agslEffect != null) {
                    renderEffect = agslEffect
                }
            }
    ) {
        content()

        if (isPlaying && timeline != null && boxSize.width > 0 && boxSize.height > 0) {
            val useCanvasWaveFallback = agslEffect == null
            Canvas(
                modifier = Modifier
                    .matchParentSize()
                    .clip(clipShape)
            ) {
                val w = size.width
                val h = size.height
                val k = DistortionWavesMath.referenceScale(w, h)
                val vw = w / k
                val vh = h / k
                val cx = vw * 0.5f
                val cy = vh * 0.5f

                // API 26–32 fallback: draw exact Oklab wave band, 7-lump rim, and shimmering hairline
                if (useCanvasWaveFallback) {
                    drawCanvasFallbackWave(
                        w = w,
                        h = h,
                        k = k,
                        vw = vw,
                        vh = vh,
                        cx = cx,
                        cy = cy,
                        params = params,
                        palette = trigger.palette,
                        tl = timeline
                    )
                }

                // Twinkling sparkle particles on ALL API levels (64 vertical / 89 center)
                val particles = DistortionWavesMath.computeParticles(
                    widthPx = w,
                    heightPx = h,
                    elapsedSec = timeline.elapsed,
                    params = params,
                    palette = trigger.palette
                )
                for (pt in particles) {
                    val col = Color(pt.color.r, pt.color.g, pt.color.b, pt.alpha)
                    val halo = Color(pt.color.r, pt.color.g, pt.color.b, pt.alpha * 0.28f)
                    val c = Offset(pt.xPx, pt.yPx)
                    drawCircle(
                        color = halo,
                        radius = pt.radiusPx * 2.4f,
                        center = c,
                        blendMode = BlendMode.Plus
                    )
                    drawCircle(
                        color = col,
                        radius = pt.radiusPx,
                        center = c,
                        blendMode = BlendMode.Plus
                    )
                    // Subtle crisp white diamond core on brightest sparkles
                    if (pt.alpha > 0.55f) {
                        val arm = pt.radiusPx * 2.2f
                        drawLine(
                            color = Color.White.copy(alpha = pt.alpha * 0.7f),
                            start = Offset(c.x - arm, c.y),
                            end = Offset(c.x + arm, c.y),
                            strokeWidth = (pt.radiusPx * 0.45f).coerceAtLeast(0.8f),
                            blendMode = BlendMode.Plus
                        )
                        drawLine(
                            color = Color.White.copy(alpha = pt.alpha * 0.7f),
                            start = Offset(c.x, c.y - arm),
                            end = Offset(c.x, c.y + arm),
                            strokeWidth = (pt.radiusPx * 0.45f).coerceAtLeast(0.8f),
                            blendMode = BlendMode.Plus
                        )
                    }
                }
            }
        }
    }
}

private fun androidx.compose.ui.graphics.drawscope.DrawScope.drawCanvasFallbackWave(
    w: Float,
    h: Float,
    k: Float,
    vw: Float,
    vh: Float,
    cx: Float,
    cy: Float,
    params: WaveParams,
    palette: WavePalette,
    tl: WaveTimeline
) {
    val flowBase = 0.62f + tl.elapsed * 0.13f
    val cLead = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.samplePaletteOklab(palette, flowBase, 30f, false))
    val cCore = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.samplePaletteOklab(palette, flowBase + 0.15f, -8f, true))
    val cTail = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.samplePaletteOklab(palette, flowBase + 0.35f, -84f, false))

    val bandAlpha = (tl.wavePresence * params.strength * 0.7f).coerceIn(0f, 1f)
    if (bandAlpha > 0.01f) {
        if (params.ring) {
            val maxR = hypot(w * 0.5f, h * 0.5f) + (params.tail + params.swell) * k
            val frontR = (tl.waveProgress * maxR).coerceAtLeast(4f)
            val brush = Brush.radialGradient(
                colorStops = arrayOf(
                    0.0f to Color.Transparent,
                    0.52f to Color(cTail.r, cTail.g, cTail.b, bandAlpha * 0.45f),
                    0.82f to Color(cCore.r, cCore.g, cCore.b, bandAlpha),
                    0.94f to Color(cLead.r, cLead.g, cLead.b, bandAlpha * 0.55f),
                    1.0f to Color.Transparent
                ),
                center = Offset(w * 0.5f, h * 0.5f),
                radius = (frontR + params.lead * k).coerceAtLeast(8f)
            )
            drawRect(brush = brush, size = Size(w, h), blendMode = BlendMode.Plus)
        } else {
            val frontY = ((vh + params.lead * 0.45f) + (-params.tail - params.swell - (vh + params.lead * 0.45f)) * tl.waveProgress) * k
            val topY = (frontY - params.lead * k).coerceIn(-h, h * 1.5f)
            val botY = (frontY + params.tail * k).coerceIn(-h, h * 2f)
            if (botY > topY + 2f) {
                val brush = Brush.verticalGradient(
                    colors = listOf(
                        Color.Transparent,
                        Color(cLead.r, cLead.g, cLead.b, bandAlpha * 0.55f),
                        Color(cCore.r, cCore.g, cCore.b, bandAlpha),
                        Color(cTail.r, cTail.g, cTail.b, bandAlpha * 0.45f),
                        Color.Transparent
                    ),
                    startY = topY,
                    endY = botY
                )
                drawRect(brush = brush, size = Size(w, h), blendMode = BlendMode.Plus)
            }
        }
    }

    // 7-lump perimeter rim glow + shimmering 1.5pt white inner hairline
    val rimAlpha = ((1f - tl.rimClear) * tl.waveProgress.coerceAtLeast(0.15f) * params.rimStrength).coerceIn(0f, 1f)
    val hlAlpha = ((1f - tl.hairlineClear) * tl.waveProgress.coerceAtLeast(0.15f) * params.hairlineOpacity).coerceIn(0f, 1f)
    val cornerPx = min(params.cornerRadius * k, min(w, h) * 0.48f)
    val perimeter = DistortionWavesMath.perimeterLength(cx, cy, params.cornerRadius)

    if (rimAlpha > 0.01f) {
        val rimCol0 = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.samplePaletteOklab(palette, flowBase, -28f, false))
        val rimCol1 = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.samplePaletteOklab(palette, flowBase + 0.33f, -28f, false))
        val rimCol2 = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.samplePaletteOklab(palette, flowBase + 0.66f, -28f, false))
        val lump = DistortionWavesMath.rimLumpFactor(perimeter * 0.25f, perimeter, tl.elapsed, params.rimUnevenness, params.rimPulse)
        val strokeW = (params.rimWidth * k * 0.85f * lump).coerceAtLeast(2f)
        drawRoundRect(
            brush = Brush.sweepGradient(
                colors = listOf(
                    Color(rimCol0.r, rimCol0.g, rimCol0.b, rimAlpha * 0.72f),
                    Color(rimCol1.r, rimCol1.g, rimCol1.b, rimAlpha * 0.85f),
                    Color(rimCol2.r, rimCol2.g, rimCol2.b, rimAlpha * 0.72f),
                    Color(rimCol0.r, rimCol0.g, rimCol0.b, rimAlpha * 0.72f)
                )
            ),
            topLeft = Offset(strokeW * 0.25f, strokeW * 0.25f),
            size = Size((w - strokeW * 0.5f).coerceAtLeast(1f), (h - strokeW * 0.5f).coerceAtLeast(1f)),
            cornerRadius = CornerRadius(cornerPx, cornerPx),
            style = Stroke(width = strokeW),
            blendMode = BlendMode.Plus
        )
    }

    if (hlAlpha > 0.01f) {
        val shimmer = DistortionWavesMath.rimShimmer(perimeter * 0.1f, perimeter, tl.elapsed)
        val hlW = (params.hairlineWidth * k).coerceAtLeast(1.2f)
        val whiteMix = params.hairlineWhite
        val hlTint = Color(
            red = whiteMix + (1f - whiteMix) * cCore.r,
            green = whiteMix + (1f - whiteMix) * cCore.g,
            blue = whiteMix + (1f - whiteMix) * cCore.b,
            alpha = (hlAlpha * (0.62f + 0.38f * shimmer)).coerceIn(0f, 1f)
        )
        drawRoundRect(
            color = hlTint,
            topLeft = Offset(hlW * 0.5f, hlW * 0.5f),
            size = Size((w - hlW).coerceAtLeast(1f), (h - hlW).coerceAtLeast(1f)),
            cornerRadius = CornerRadius(cornerPx, cornerPx),
            style = Stroke(width = hlW)
        )
    }
}
