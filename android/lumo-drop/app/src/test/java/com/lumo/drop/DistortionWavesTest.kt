package com.lumo.drop

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

class DistortionWavesTest {

    @Test
    fun pureMonochromeParamsHaveZeroAberrationAndSmoothDuration() {
        val p = WaveParams()
        assertEquals(0f, p.aberration, 1e-6f)
        assertTrue(p.durationSec in 1.8f..2.1f)
        assertEquals(1.5f, p.hairlineWidth, 1e-5f)
        assertEquals(72, p.particleCount)
    }

    @Test
    fun referenceScaleClampsCorrectly() {
        assertEquals(1f, DistortionWavesMath.referenceScale(578.65f, 578.65f), 0.01f)
        assertEquals(0.6f, DistortionWavesMath.referenceScale(100f, 100f), 1e-5f)
        assertEquals(2.2f, DistortionWavesMath.referenceScale(4000f, 4000f), 1e-5f)
    }

    @Test
    fun cubicBezierCurvesBehaveAsExpected() {
        assertEquals(0f, DistortionWavesMath.travelEase(0f), 1e-5f)
        assertEquals(1f, DistortionWavesMath.travelEase(1f), 1e-5f)
        assertTrue(DistortionWavesMath.travelEase(0.3f) > 0.6f)

        assertEquals(0f, DistortionWavesMath.clearEase(0f), 1e-5f)
        assertEquals(0.5f, DistortionWavesMath.clearEase(0.5f), 0.02f)
        assertEquals(1f, DistortionWavesMath.clearEase(1f), 1e-5f)
    }

    @Test
    fun monochromePaletteIsStrictlyNeutralSilverWhite() {
        val ahead = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.sampleMonoBandOklab(0.3f, 30f, false))
        val core = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.sampleMonoBandOklab(0.5f, -8f, true))
        val behind = DistortionWavesMath.oklabToSrgb(DistortionWavesMath.sampleMonoBandOklab(0.8f, -84f, false))

        // Zero rainbow/green tint: R, G, B channels stay tightly neutral silver-white
        for (c in listOf(ahead, core, behind)) {
            val spread = maxOf(c.r, c.g, c.b) - minOf(c.r, c.g, c.b)
            assertTrue("Expected neutral monochrome spread, got $spread", spread < 0.07f)
            assertTrue(c.r > 0.65f && c.g > 0.65f && c.b > 0.65f)
        }
        assertTrue(core.r > 0.95f && core.g > 0.95f && core.b > 0.95f)
    }

    @Test
    fun continuousRectSdfAndRimAreWellBehaved() {
        assertTrue(DistortionWavesMath.continuousRectSdf(0f, 0f, 200f, 100f, 44f) < -90f)
        assertEquals(0f, DistortionWavesMath.continuousRectSdf(200f, 0f, 200f, 100f, 44f), 1e-3f)
        assertTrue(DistortionWavesMath.continuousRectSdf(200f, 100f, 200f, 100f, 44f) > 10f)

        val p = DistortionWavesMath.perimeterLength(200f, 100f, 44f)
        assertTrue(p > 500f)
        val lump = DistortionWavesMath.rimLumpFactor(p * 0.25f, p, 0.8f, 1f, 0.5f)
        assertTrue(lump > 0.2f && lump < 4.5f)
        val sh = DistortionWavesMath.rimShimmer(p * 0.5f, p, 0.8f)
        assertTrue(sh in 0f..1f)
    }

    @Test
    fun fullScreenRippleDeceleratesAndFadesSmoothlyToZero() {
        val p = WaveParams()
        val early = DistortionWavesMath.evaluateTimeline(0.35f, p)
        assertTrue(early.waveProgress > 0.4f)
        assertTrue(early.wavePresence > 0.3f)
        assertEquals(1f, early.exitFade, 1e-4f)

        val late = DistortionWavesMath.evaluateTimeline(p.durationSec * 0.85f, p)
        assertTrue(late.exitFade in 0.05f..0.75f)

        val midPts = DistortionWavesMath.computeParticles(1080f, 2400f, 0.65f, 0.86f, p)
        assertTrue(midPts.isNotEmpty())
        assertTrue(midPts.size <= p.particleCount)
        // Verify sparkles are strictly neutral white/silver
        for (pt in midPts) {
            val spread = maxOf(pt.color.r, pt.color.g, pt.color.b) - minOf(pt.color.r, pt.color.g, pt.color.b)
            assertTrue(spread < 0.05f)
        }

        val end = DistortionWavesMath.evaluateTimeline(p.durationSec, p)
        assertEquals(0f, end.exitFade, 1e-4f)
        assertEquals(0f, end.wavePresence, 1e-4f)
        assertEquals(0f, end.rimEnvelope, 1e-4f)
        assertEquals(0f, end.hairlineEnvelope, 1e-4f)
        assertTrue(DistortionWavesMath.computeParticles(1080f, 2400f, p.durationSec, 0.86f, p).isEmpty())
    }
}
