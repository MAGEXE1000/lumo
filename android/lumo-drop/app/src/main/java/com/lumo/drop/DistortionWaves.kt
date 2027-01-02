package com.lumo.drop

import android.graphics.RuntimeShader
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.compose.foundation.Canvas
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
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import kotlin.math.PI
import kotlin.math.abs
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

data class WaveTrigger(
    val seq: Long = 0L,
    val originFracY: Float = 0.86f
)

data class WaveParams(
    val durationSec: Float = 1.92f,
    val aberration: Float = 0f,
    val swell: Float = 16f,
    val lead: Float = 96f,
    val tail: Float = 220f,
    val strength: Float = 0.78f,
    val rimWidth: Float = 14f,
    val rimUnevenness: Float = 1f,
    val rimStrength: Float = 0.68f,
    val rimSoftness: Float = 240f,
    val cornerRadius: Float = 44f,
    val rimPulse: Float = 0.5f,
    val hairlineWidth: Float = 1.5f,
    val hairlineOpacity: Float = 0.85f,
    val hairlineWhite: Float = 0.98f,
    val particleCount: Int = 72,
    val particleSize: Float = 1.65f,
    val particleReach: Float = 110f,
    val particleFlight: Float = 24f,
    val particleGap: Float = 16f,
    val particleSpread: Float = 0.78f
)

data class Oklab(val l: Float, val a: Float, val b: Float)

data class RgbF(val r: Float, val g: Float, val b: Float)

data class WaveTimeline(
    val elapsed: Float,
    val normProgress: Float,
    val waveProgress: Float,
    val wavePresence: Float,
    val rimEnvelope: Float,
    val hairlineEnvelope: Float,
    val exitFade: Float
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

    // Exact deterministic golden-ratio / plastic-constant sequences (jt / _t)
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

    // 100% pure luminous silver-white monochrome Oklab palette (ZERO rainbow / ZERO green)
    private val MONO_STOPS_RGB = arrayOf(
        intArrayOf(240, 240, 245),
        intArrayOf(255, 255, 255),
        intArrayOf(236, 238, 244),
        intArrayOf(252, 252, 255),
        intArrayOf(242, 244, 248),
        intArrayOf(255, 255, 255),
        intArrayOf(238, 240, 246)
    )
    private val MONO_AHEAD_RGB = intArrayOf(255, 255, 255)
    private val MONO_BEHIND_RGB = intArrayOf(165, 170, 180)

    private val MONO_OKLAB = MONO_STOPS_RGB.map { srgb255ToOklab(it[0], it[1], it[2]) }.toTypedArray()
    private val MONO_AHEAD_OKLAB = srgb255ToOklab(MONO_AHEAD_RGB[0], MONO_AHEAD_RGB[1], MONO_AHEAD_RGB[2])
    private val MONO_BEHIND_OKLAB = srgb255ToOklab(MONO_BEHIND_RGB[0], MONO_BEHIND_RGB[1], MONO_BEHIND_RGB[2])

    fun referenceScale(widthPx: Float, heightPx: Float): Float {
        if (widthPx <= 0f || heightPx <= 0f) return 1f
        return sqrt((widthPx * heightPx) / REFERENCE_AREA).coerceIn(0.6f, 2.2f)
    }

    fun smoothstep(x: Float): Float {
        val i = x.coerceIn(0f, 1f)
        return i * i * (3f - 2f * i)
    }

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

    /**
     * Smooth deceleration across ~1.92s with a guaranteed gradual exit fade over the final 35%
     * so wave band, rim, inner hairline, and sparkles all dissolve smoothly to alpha = 0.0.
     */
    fun evaluateTimeline(elapsedSec: Float, params: WaveParams = WaveParams()): WaveTimeline {
        val total = params.durationSec.coerceAtLeast(0.2f)
        val t = elapsedSec.coerceIn(0f, total)
        val norm = (t / total).coerceIn(0f, 1f)

        // Smooth ease-out deceleration across the entire screen
        val waveProgress = travelEase(norm)

        // Smooth final-35% exit envelope guaranteeing zero abrupt cutoff
        val exitFade = 1f - clearEase(((norm - 0.65f) / 0.35f).coerceIn(0f, 1f))

        val fadeIn = smoothstep((norm / 0.08f).coerceIn(0f, 1f))
        val bandClear = 1f - clearEase(((norm - 0.42f) / 0.58f).coerceIn(0f, 1f))
        val wavePresence = (fadeIn * bandClear * exitFade).coerceIn(0f, 1f)

        val rimIn = smoothstep(((norm - 0.06f) / 0.22f).coerceIn(0f, 1f))
        val rimEnvelope = (rimIn * exitFade).coerceIn(0f, 1f)

        val hlIn = smoothstep(((norm - 0.08f) / 0.20f).coerceIn(0f, 1f))
        val hairlineEnvelope = (hlIn * exitFade).coerceIn(0f, 1f)

        return WaveTimeline(
            elapsed = t,
            normProgress = norm,
            waveProgress = waveProgress,
            wavePresence = wavePresence,
            rimEnvelope = rimEnvelope,
            hairlineEnvelope = hairlineEnvelope,
            exitFade = exitFade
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

    fun sampleMonoBandOklab(flow: Float, d: Float, includeCore: Boolean = true): Oklab {
        val wrapped = flow - floor(flow)
        val scaled = wrapped * 7f
        val idx = floor(scaled).toInt().mod(7)
        val nextIdx = (idx + 1) % 7
        val frac = smoothstep(scaled - floor(scaled))

        var col = mixOklab(MONO_OKLAB[idx], MONO_OKLAB[nextIdx], frac)
        val aheadG = exp(-0.5f * ((d - 30f) / 50f).let { it * it })
        val behindG = exp(-0.5f * ((d + 84f) / 72f).let { it * it })
        col = mixOklab(col, MONO_AHEAD_OKLAB, 0.55f * aheadG)
        col = mixOklab(col, MONO_BEHIND_OKLAB, 0.55f * behindG)

        if (includeCore) {
            val coreG = exp(-0.5f * ((d + 8f) / 26f).let { it * it })
            col = mixOklab(col, Oklab(0.99f, 0f, 0f), 0.7f * coreG)
        }
        return col
    }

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
     * Pure white twinkling micro-sparkles radiating smoothly from the bottom transfer sheet
     * across the full phone screen, dissolving cleanly to 0.0 with `tl.exitFade`.
     */
    fun computeParticles(
        widthPx: Float,
        heightPx: Float,
        elapsedSec: Float,
        originFracY: Float = 0.86f,
        params: WaveParams = WaveParams()
    ): List<SparkleParticle> {
        if (widthPx <= 1f || heightPx <= 1f) return emptyList()
        val tl = evaluateTimeline(elapsedSec, params)
        if (tl.exitFade <= 0.005f) return emptyList()

        val k = referenceScale(widthPx, heightPx)
        val vw = widthPx / k
        val vh = heightPx / k
        val ox = vw * 0.5f
        val oy = vh * originFracY.coerceIn(0.15f, 0.95f)
        val maxR = hypot(max(ox, vw - ox), max(oy, vh - oy)) + params.tail * 0.45f
        val frontR = tl.waveProgress * maxR

        val out = ArrayList<SparkleParticle>(params.particleCount)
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

            val stagger = r2 * 0.24f
            val lifeSpan = (0.58f + 0.42f * r3)
            val localAge = (tl.normProgress - stagger) / lifeSpan
            if (localAge <= 0f || localAge >= 1f) continue

            val fadeIn = smoothstep((localAge / 0.14f).coerceIn(0f, 1f))
            val fadeOut = 1f - clearEase(((localAge - 0.35f) / 0.65f).coerceIn(0f, 1f))
            val twinkleFreq = 7.5f + 10.5f * r8
            val twinkle = 0.42f + 0.58f * (0.5f + 0.5f * sin(elapsedSec * twinkleFreq + r9 * TWO_PI))

            // Favor upward/outward hemisphere from the bottom transfer sheet while still reaching all edges
            val angle = r0 * TWO_PI + (r10 - 0.5f) * 0.20f * localAge
            val bend = 0.62f * sin(2f * angle + elapsedSec * 1.1f) +
                0.38f * sin(3f * angle - elapsedSec * 1.5f + 1.7f)
            val baseDist = (r1 * maxR * params.particleSpread) +
                params.particleGap +
                params.particleFlight * travelEase(localAge)
            val waveBias = frontR * (0.48f + 0.52f * r6) + bend * params.swell
            val rad = (waveBias * 0.66f + baseDist * 0.34f).coerceAtMost(maxR)
            val tangential = (r11 - 0.5f) * params.particleReach * 0.16f * localAge

            val pxV = ox + cos(angle) * rad - sin(angle) * tangential
            val pyV = oy + sin(angle) * rad + cos(angle) * tangential
            if (pxV < 2f || pxV > vw - 2f || pyV < 2f || pyV > vh - 2f) continue

            val alpha = (fadeIn * fadeOut * twinkle * tl.exitFade * (0.48f + 0.44f * r4)).coerceIn(0f, 0.92f)
            if (alpha <= 0.015f) continue

            val lum = (0.86f + 0.14f * r7).coerceIn(0.85f, 1f)
            val sizeMul = 0.62f + 0.85f * r5 * (1f - 0.3f * localAge)

            out.add(
                SparkleParticle(
                    xPx = pxV * k,
                    yPx = pyV * k,
                    radiusPx = params.particleSize * sizeMul * k,
                    alpha = alpha,
                    color = RgbF(lum * 0.985f, lum * 0.99f, lum)
                )
            )
        }
        return out
    }
}

/**
 * Pure-monochrome full-screen AGSL `RuntimeShader` (used strictly via `ShaderBrush` on a full-screen
 * `Canvas` — NEVER via `RenderEffect` on a child card!).
 * - Strict bounds check prevents any Skia outside-bounds smearing or vertical stripes.
 * - Zero rainbow / zero green / zero chromatic aberration (`aberration = 0`).
 * - Luminous silver-white radial wave band sweeping outward from the bottom transfer sheet,
 *   soft 7-lump monochrome perimeter rim, and shimmering `1.5pt` white inner screen hairline,
 *   dissolving smoothly to `alpha = 0.0` via `uExitFade`.
 */
private const val FULLSCREEN_MONO_WAVE_AGSL = """
uniform float2 uSize;
uniform float uScale;
uniform float uTime;
uniform float uOriginFracY;
uniform float uWaveProg;
uniform float uWavePresence;
uniform float uRimEnv;
uniform float uHairlineEnv;
uniform float uExitFade;
uniform float uSwell;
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

const float PI = 3.14159265359;
const float TWO_PI = 6.28318530718;

float sstep(float x) {
    float i = clamp(x, 0.0, 1.0);
    return i * i * (3.0 - 2.0 * i);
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
    if (fragCoord.x < 0.0 || fragCoord.y < 0.0 || fragCoord.x > uSize.x || fragCoord.y > uSize.y) {
        return half4(0.0);
    }
    if (uExitFade <= 0.002) {
        return half4(0.0);
    }

    float k = max(uScale, 0.1);
    float2 q = fragCoord / k;
    float2 vRes = uSize / k;
    float2 center = vRes * 0.5;
    float2 pCenter = q - center;

    // 1. Outward monochrome wave originating from bottom transfer sheet (0.5, uOriginFracY)
    float2 origin = float2(vRes.x * 0.5, vRes.y * uOriginFracY);
    float2 pOrg = q - origin;
    float r = length(pOrg);
    float turn = atan(pOrg.y, pOrg.x);
    float bend = 0.62 * sin(2.0 * turn + uTime * 1.1) + 0.38 * sin(3.0 * turn - uTime * 1.5 + 1.7);

    float maxDx = max(origin.x, vRes.x - origin.x);
    float maxDy = max(origin.y, vRes.y - origin.y);
    float maxR = length(float2(maxDx, maxDy)) + uTail * 0.45;
    float frontR = uWaveProg * maxR;
    float d = r - (frontR + bend * uSwell);

    // Asymmetric luminous silver-white wave band (ahead = pure white, behind = cool silver)
    float bandSigma = (d >= 0.0) ? max(uLead, 1.0) : max(uTail, 1.0);
    float bandEnv = exp(-0.5 * (d / bandSigma) * (d / bandSigma)) * uWavePresence * uStrength;
    float coreG = exp(-0.5 * ((d + 8.0) / 26.0) * ((d + 8.0) / 26.0));
    float behindG = exp(-0.5 * ((d + 84.0) / 72.0) * ((d + 84.0) / 72.0));

    float3 silverBase = float3(0.945, 0.950, 0.968);
    float3 behindSilver = float3(0.647, 0.667, 0.706);
    float3 pureWhite = float3(1.0, 1.0, 1.0);
    float3 bandColor = mix(silverBase, behindSilver, 0.48 * behindG);
    bandColor = mix(bandColor, pureWhite, 0.72 * coreG);

    // 2. Full-screen continuous superellipse SDF + 7-lump monochrome rim + shimmering 1.5pt inner hairline
    float sd = continuousRectSDF(pCenter, center, uCornerRadius);
    float insideMask = 1.0 - smoothstep(-1.0, 1.0, sd);
    float distIn = max(-sd, 0.0);

    float rClamp = max(min(uCornerRadius, min(center.x, center.y)), 0.0);
    float P = max(4.0 * (max(center.x - rClamp, 0.0) + max(center.y - rClamp, 0.0) + 0.5 * PI * rClamp), 1.0);
    float s = perimeterCoord(pCenter, center, uCornerRadius);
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

    // Rim illuminates as the wave wake reaches each screen edge and dissolves smoothly with uRimEnv
    float wake = sstep(clamp((-d + 60.0) / 160.0, 0.0, 1.0));
    float rimTight = exp(-distIn / max(uRimWidth * lumpMod, 1.0));
    float rimSoft = exp(-distIn / max(uRimSoftness * 0.26 * lumpMod, 1.0)) * 0.28;
    float rimAlpha = clamp((rimTight + rimSoft) * wake * uRimEnv * uRimStrength * insideMask, 0.0, 0.85);

    float shimmer = 0.5 + 0.5 * sin(uTime * 3.4 - (s / P) * 4.0 * PI);
    float hlDist = abs(distIn - uHairlineWidth * 0.65);
    float hlMask = exp(-0.5 * (hlDist / max(uHairlineWidth * 0.55, 0.4)) * (hlDist / max(uHairlineWidth * 0.55, 0.4)));
    float hlAlpha = clamp(hlMask * wake * uHairlineEnv * uHairlineOpacity * (0.62 + 0.38 * shimmer) * insideMask, 0.0, 0.92);

    // Combine pure monochrome luminous layers (premultiplied alpha, strictly bounded)
    float totalAlpha = clamp(bandEnv * 0.46 + rimAlpha * 0.62 + hlAlpha, 0.0, 0.94);
    float3 combined = bandColor * (bandEnv * 0.46) + silverBase * (rimAlpha * 0.62) + pureWhite * hlAlpha;
    float3 rgb = (totalAlpha > 0.001) ? clamp(combined / max(totalAlpha, 0.001) + float3(triDither(fragCoord)), 0.0, 1.0) : float3(0.0);

    return half4(rgb * totalAlpha, totalAlpha);
}
"""

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
private fun configureMonoShader(
    shader: RuntimeShader,
    widthPx: Float,
    heightPx: Float,
    originFracY: Float,
    params: WaveParams,
    tl: WaveTimeline
) {
    val k = DistortionWavesMath.referenceScale(widthPx, heightPx)
    shader.setFloatUniform("uSize", widthPx, heightPx)
    shader.setFloatUniform("uScale", k)
    shader.setFloatUniform("uTime", tl.elapsed)
    shader.setFloatUniform("uOriginFracY", originFracY)
    shader.setFloatUniform("uWaveProg", tl.waveProgress)
    shader.setFloatUniform("uWavePresence", tl.wavePresence)
    shader.setFloatUniform("uRimEnv", tl.rimEnvelope)
    shader.setFloatUniform("uHairlineEnv", tl.hairlineEnvelope)
    shader.setFloatUniform("uExitFade", tl.exitFade)
    shader.setFloatUniform("uSwell", params.swell)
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
}

/**
 * Full-screen (`Modifier.fillMaxSize()`) pure-monochrome Distortion Waves ripple overlay.
 * - API 33+: AGSL `RuntimeShader` rendered strictly via `ShaderBrush` on a full-screen `Canvas`
 *   (ZERO `RenderEffect` on child cards, ZERO border smearing, ZERO vertical stripes, ZERO RGB split).
 * - API 26–32: exact pure-monochrome radial wave band, 7-lump screen rim, and shimmering `1.5pt`
 *   white inner screen hairline on Compose `Canvas`.
 * - Crisp white twinkling micro-sparkles on ALL API levels.
 * - Zero CPU/GPU cost when idle (`isPlaying == false`).
 */
@Composable
fun DistortionWavesScreenOverlay(
    trigger: WaveTrigger,
    modifier: Modifier = Modifier
) {
    var screenSize by remember { mutableStateOf(IntSize.Zero) }
    var isPlaying by remember { mutableStateOf(false) }
    var elapsedSec by remember { mutableFloatStateOf(0f) }

    val params = remember { WaveParams() }
    val runtimeShader = remember {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            runCatching { RuntimeShader(FULLSCREEN_MONO_WAVE_AGSL) }.getOrNull()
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
        val total = params.durationSec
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

    if (!isPlaying) return

    val timeline = DistortionWavesMath.evaluateTimeline(elapsedSec, params)

    Canvas(
        modifier = modifier
            .fillMaxSize()
            .onSizeChanged { screenSize = it }
    ) {
        val w = size.width
        val h = size.height
        if (w <= 1f || h <= 1f || timeline.exitFade <= 0.002f) return@Canvas

        var drewAgsl = false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && runtimeShader != null) {
            val ok = runCatching {
                configureMonoShader(
                    shader = runtimeShader,
                    widthPx = w,
                    heightPx = h,
                    originFracY = trigger.originFracY,
                    params = params,
                    tl = timeline
                )
                drawRect(brush = ShaderBrush(runtimeShader), size = Size(w, h))
            }.isSuccess
            drewAgsl = ok
        }

        if (!drewAgsl) {
            drawMonoCanvasFallback(
                w = w,
                h = h,
                originFracY = trigger.originFracY,
                params = params,
                tl = timeline
            )
        }

        // Crisp white twinkling micro-sparkles across the full screen
        val particles = DistortionWavesMath.computeParticles(
            widthPx = w,
            heightPx = h,
            elapsedSec = timeline.elapsed,
            originFracY = trigger.originFracY,
            params = params
        )
        for (pt in particles) {
            val col = Color(pt.color.r, pt.color.g, pt.color.b, pt.alpha)
            val halo = Color(pt.color.r, pt.color.g, pt.color.b, pt.alpha * 0.24f)
            val center = Offset(pt.xPx, pt.yPx)
            drawCircle(
                color = halo,
                radius = pt.radiusPx * 2.4f,
                center = center,
                blendMode = BlendMode.Plus
            )
            drawCircle(
                color = col,
                radius = pt.radiusPx,
                center = center,
                blendMode = BlendMode.Plus
            )
            if (pt.alpha > 0.55f) {
                val arm = pt.radiusPx * 2.1f
                val sw = (pt.radiusPx * 0.45f).coerceAtLeast(0.8f)
                drawLine(
                    color = Color.White.copy(alpha = pt.alpha * 0.72f),
                    start = Offset(center.x - arm, center.y),
                    end = Offset(center.x + arm, center.y),
                    strokeWidth = sw,
                    blendMode = BlendMode.Plus
                )
                drawLine(
                    color = Color.White.copy(alpha = pt.alpha * 0.72f),
                    start = Offset(center.x, center.y - arm),
                    end = Offset(center.x, center.y + arm),
                    strokeWidth = sw,
                    blendMode = BlendMode.Plus
                )
            }
        }
    }
}

private fun DrawScope.drawMonoCanvasFallback(
    w: Float,
    h: Float,
    originFracY: Float,
    params: WaveParams,
    tl: WaveTimeline
) {
    val k = DistortionWavesMath.referenceScale(w, h)
    val vw = w / k
    val vh = h / k
    val oxPx = w * 0.5f
    val oyPx = h * originFracY.coerceIn(0.15f, 0.95f)

    val maxRPx = hypot(max(oxPx, w - oxPx), max(oyPx, h - oyPx)) + params.tail * 0.45f * k
    val frontRPx = (tl.waveProgress * maxRPx).coerceAtLeast(6f)
    val bandAlpha = (tl.wavePresence * params.strength * 0.46f).coerceIn(0f, 0.65f)

    if (bandAlpha > 0.008f) {
        val outerR = (frontRPx + params.lead * k).coerceAtLeast(10f)
        val innerStop = ((frontRPx - params.tail * k) / outerR).coerceIn(0f, 0.85f)
        val peakStop = (frontRPx / outerR).coerceIn(innerStop + 0.05f, 0.96f)
        val brush = Brush.radialGradient(
            colorStops = arrayOf(
                0f to Color.Transparent,
                innerStop to Color(0.65f, 0.67f, 0.71f, bandAlpha * 0.35f),
                peakStop to Color(1f, 1f, 1f, bandAlpha),
                1f to Color.Transparent
            ),
            center = Offset(oxPx, oyPx),
            radius = outerR
        )
        drawRect(brush = brush, size = Size(w, h), blendMode = BlendMode.Plus)
    }

    val cornerPx = min(params.cornerRadius * k, min(w, h) * 0.14f)
    val perimeter = DistortionWavesMath.perimeterLength(vw * 0.5f, vh * 0.5f, params.cornerRadius)

    val rimAlpha = (tl.rimEnvelope * params.rimStrength * 0.55f).coerceIn(0f, 0.75f)
    if (rimAlpha > 0.008f) {
        val lump = DistortionWavesMath.rimLumpFactor(
            perimeter * 0.25f, perimeter, tl.elapsed, params.rimUnevenness, params.rimPulse
        )
        val strokeW = (params.rimWidth * k * 0.85f * lump).coerceAtLeast(2f)
        drawRoundRect(
            color = Color(0.95f, 0.955f, 0.97f, rimAlpha),
            topLeft = Offset(strokeW * 0.3f, strokeW * 0.3f),
            size = Size((w - strokeW * 0.6f).coerceAtLeast(1f), (h - strokeW * 0.6f).coerceAtLeast(1f)),
            cornerRadius = CornerRadius(cornerPx, cornerPx),
            style = Stroke(width = strokeW),
            blendMode = BlendMode.Plus
        )
    }

    val hlAlpha = (tl.hairlineEnvelope * params.hairlineOpacity).coerceIn(0f, 0.9f)
    if (hlAlpha > 0.008f) {
        val shimmer = DistortionWavesMath.rimShimmer(perimeter * 0.1f, perimeter, tl.elapsed)
        val hlW = (params.hairlineWidth * k).coerceAtLeast(1.2f)
        drawRoundRect(
            color = Color.White.copy(alpha = (hlAlpha * (0.62f + 0.38f * shimmer)).coerceIn(0f, 0.92f)),
            topLeft = Offset(hlW * 0.5f, hlW * 0.5f),
            size = Size((w - hlW).coerceAtLeast(1f), (h - hlW).coerceAtLeast(1f)),
            cornerRadius = CornerRadius(cornerPx, cornerPx),
            style = Stroke(width = hlW)
        )
    }
}
