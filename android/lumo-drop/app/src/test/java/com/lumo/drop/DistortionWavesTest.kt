package com.lumo.drop

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

class DistortionWavesTest {

    @Test
    fun defaultsAndTotalDurationMatchSpec() {
        val v = WaveParams.vertical()
        assertEquals(0.5f, v.anticipation, 1e-5f)
        assertEquals(2.28f, v.travel, 1e-5f)
        assertEquals(64, v.particleCount)
        assertEquals(0.78f, v.aberration, 1e-5f)
        assertEquals(0.95f, v.hairlineWhite, 1e-5f)
        // anticipation (0.5) + max(2.28*0.6=1.368, -0.35+3.03=2.68, -0.35+0.47+3.0=3.12, 2.19) = 3.62
        assertEquals(3.62f, v.totalDuration, 1e-4f)

        val c = WaveParams.center()
        assertEquals(0.25f, c.anticipation, 1e-5f)
        assertEquals(3.43f, c.travel, 1e-5f)
        assertEquals(89, c.particleCount)
        assertEquals(0f, c.aberration, 1e-5f)
        assertEquals(0.64f, c.particleSpread, 1e-5f)
        // anticipation (0.25) + max(3.43*0.6=2.058, -0.35+2.51=2.16, -0.35+0.96+3.0=3.61, 3.93) = 4.18
        assertEquals(4.18f, c.totalDuration, 1e-4f)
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

        // Gulp release cubic-bezier(0.34, 1.35, 0.64, 1) overshoots 1.0 slightly mid-curve
        assertTrue(DistortionWavesMath.gulpReleaseEase(0.5f) > 1.0f)
        assertEquals(1f, DistortionWavesMath.gulpReleaseEase(1f), 1e-5f)
    }

    @Test
    fun oklabRoundTripAccurateAcrossPaletteColors() {
        val samples = listOf(
            Triple(255, 201, 21),
            Triple(126, 196, 255),
            Triple(180, 40, 230),
            Triple(53, 186, 0),
            Triple(0, 196, 110),
            Triple(255, 255, 255)
        )
        for ((r, g, b) in samples) {
            val lab = DistortionWavesMath.srgb255ToOklab(r, g, b)
            val back = DistortionWavesMath.oklabToSrgb(lab)
            assertTrue(abs(back.r - r / 255f) < 0.01f)
            assertTrue(abs(back.g - g / 255f) < 0.01f)
            assertTrue(abs(back.b - b / 255f) < 0.01f)
        }
    }

    @Test
    fun continuousRectSdfAndRimAreWellBehaved() {
        assertTrue(DistortionWavesMath.continuousRectSdf(0f, 0f, 200f, 100f, 48f) < -90f)
        assertEquals(0f, DistortionWavesMath.continuousRectSdf(200f, 0f, 200f, 100f, 48f), 1e-3f)
        // Corner of bounding box is outside the superellipse rounded corner -> positive SDF
        assertTrue(DistortionWavesMath.continuousRectSdf(200f, 100f, 200f, 100f, 48f) > 10f)

        val p = DistortionWavesMath.perimeterLength(200f, 100f, 48f)
        assertTrue(p > 500f)
        val lump = DistortionWavesMath.rimLumpFactor(p * 0.25f, p, 0.8f, 1f, 0.6f)
        assertTrue(lump > 0.2f && lump < 4.5f)
        val sh = DistortionWavesMath.rimShimmer(p * 0.5f, p, 0.8f)
        assertTrue(sh in 0f..1f)
    }

    @Test
    fun timelineAndParticlesProgressCleanlyFromAnticipationToFinish() {
        val v = WaveParams.vertical()
        val atAntEnd = DistortionWavesMath.evaluateTimeline(v.anticipation - 0.001f, v)
        assertEquals(0.93f, atAntEnd.gulpScale, 0.005f)
        assertEquals(0f, atAntEnd.wavePresence, 1e-4f)

        // Gather dots appear during vertical anticipation
        val gatherPts = DistortionWavesMath.computeParticles(1080f, 600f, 0.25f, v, WavePalette.COLORFUL)
        assertTrue(gatherPts.isNotEmpty())
        assertTrue(gatherPts.size <= v.particleCount)

        // Active sweep particles
        val midPts = DistortionWavesMath.computeParticles(1080f, 600f, 1.1f, v, WavePalette.COLORFUL)
        assertTrue(midPts.isNotEmpty())

        // Center mode particles
        val c = WaveParams.center()
        val centerPts = DistortionWavesMath.computeParticles(1080f, 600f, 1.2f, c, WavePalette.GREEN)
        assertTrue(centerPts.isNotEmpty())
        assertTrue(centerPts.size <= c.particleCount)

        // Clean clear after totalDuration
        val afterDone = DistortionWavesMath.evaluateTimeline(v.totalDuration + 0.1f, v)
        assertEquals(1f, afterDone.rimClear, 1e-4f)
        assertEquals(1f, afterDone.hairlineClear, 1e-4f)
        assertEquals(1f, afterDone.gulpScale, 1e-4f)
    }
}
