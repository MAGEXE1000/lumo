package com.lumo.drop

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DistortionWavesTest {

    @Test
    fun pureMonochromeParamsHaveZeroAberrationAndSmoothDuration() {
        val p = WaveParams()
        assertEquals(0f, p.aberration, 1e-6f)
        assertEquals(1.55f, p.durationSec, 1e-4f)
        assertEquals(1.5f, p.hairlineWidth, 1e-5f)
        assertEquals(64, p.particleCount)
        assertEquals(0.08f, WaveTrigger().originFracY, 1e-5f)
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
    fun pureMonoLuminanceIsStrictlyAchromatic() {
        for (v in listOf(0f, 0.5f, 0.88f, 1f)) {
            val c = DistortionWavesMath.pureMonoLuminance(v)
            assertEquals(c.r, c.g, 0f)
            assertEquals(c.g, c.b, 0f)
        }
    }

    @Test
    fun continuousRectSdfAndRimAreWellBehaved() {
        assertTrue(DistortionWavesMath.continuousRectSdf(0f, 0f, 200f, 100f, 44f) < -90f)
        assertEquals(0f, DistortionWavesMath.continuousRectSdf(200f, 0f, 200f, 100f, 44f), 1e-3f)
        assertTrue(DistortionWavesMath.continuousRectSdf(200f, 100f, 200f, 100f, 44f) > 10f)

        val p = DistortionWavesMath.perimeterLength(200f, 100f, 44f)
        assertTrue(p > 500f)
        val lump = DistortionWavesMath.rimLumpFactor(p * 0.25f, p, 0.8f, 0.85f, 0.4f)
        assertTrue(lump > 0.2f && lump < 4.5f)
        val sh = DistortionWavesMath.rimShimmer(p * 0.5f, p, 0.8f)
        assertTrue(sh in 0f..1f)
    }

    @Test
    fun topOriginRippleDeceleratesAndFadesSmoothlyToZeroWithAchromaticSparkles() {
        val p = WaveParams()
        val early = DistortionWavesMath.evaluateTimeline(0.30f, p)
        assertTrue(early.waveProgress > 0.4f)
        assertTrue(early.wavePresence > 0.3f)
        assertEquals(1f, early.exitFade, 1e-4f)

        val late = DistortionWavesMath.evaluateTimeline(p.durationSec * 0.85f, p)
        assertTrue(late.exitFade in 0.05f..0.75f)

        val midPts = DistortionWavesMath.computeParticles(1080f, 2400f, 0.55f, 0.08f, p)
        assertTrue(midPts.isNotEmpty())
        assertTrue(midPts.size <= p.particleCount)
        for (pt in midPts) {
            assertEquals(pt.color.r, pt.color.g, 0f)
            assertEquals(pt.color.g, pt.color.b, 0f)
            assertTrue(pt.color.r >= 0.88f)
        }

        val end = DistortionWavesMath.evaluateTimeline(p.durationSec, p)
        assertEquals(0f, end.exitFade, 1e-4f)
        assertEquals(0f, end.wavePresence, 1e-4f)
        assertEquals(0f, end.rimEnvelope, 1e-4f)
        assertEquals(0f, end.hairlineEnvelope, 1e-4f)
        assertTrue(DistortionWavesMath.computeParticles(1080f, 2400f, p.durationSec, 0.08f, p).isEmpty())
    }
}
