package com.lumo.drop

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.HapticFeedbackConstants
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

sealed interface SharePayload {
    data class Files(val uris: List<Uri>) : SharePayload
    data class Text(val value: String) : SharePayload
    data class Empty(val message: String) : SharePayload
}

class ShareReceiverActivity : ComponentActivity() {

    companion object {
        const val EXTRA_EMPTY_MESSAGE = "com.lumo.drop.EXTRA_EMPTY_MESSAGE"
        const val EXTRA_ATTACH_ONLY = "com.lumo.drop.EXTRA_ATTACH_ONLY"
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        handleIntent(intent)

        setContent {
            LumoTheme {
                DynamicIslandSendOverlay(
                    onContinueBackground = { finishNoAnim() },
                    onCancel = { TransferManager.cancelActive() },
                    onRetry = { TransferManager.retry(this) },
                    onOpenApp = { openScanner ->
                        startActivity(
                            Intent(this, MainActivity::class.java).apply {
                                putExtra(MainActivity.EXTRA_OPEN_SCANNER, openScanner)
                                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                            }
                        )
                        finishNoAnim()
                    },
                    onDismiss = { finishNoAnim() }
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIntent(intent)
    }

    private fun handleIntent(intent: Intent?) {
        val attachOnly = intent?.getBooleanExtra(EXTRA_ATTACH_ONLY, false) == true
        if (attachOnly && TransferManager.hasActiveOrRecent()) {
            return
        }
        val payload = extractPayload(intent)
        TransferManager.start(this, payload)
    }

    private fun finishNoAnim() {
        finish()
        @Suppress("DEPRECATION")
        overridePendingTransition(0, 0)
    }

    private fun extractPayload(intent: Intent?): SharePayload {
        if (intent == null) return SharePayload.Empty("Nothing to drop")
        intent.getStringExtra(EXTRA_EMPTY_MESSAGE)?.let { msg ->
            return SharePayload.Empty(msg)
        }

        val uris = LinkedHashSet<Uri>()
        when (intent.action) {
            Intent.ACTION_SEND -> {
                getStreamUri(intent)?.let { uris.add(it) }
                if (uris.isEmpty()) {
                    intent.clipData?.let { clip ->
                        for (i in 0 until clip.itemCount) {
                            clip.getItemAt(i).uri?.let { uris.add(it) }
                        }
                    }
                }
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                getStreamUriList(intent)?.let { uris.addAll(it) }
                if (uris.isEmpty()) {
                    intent.clipData?.let { clip ->
                        for (i in 0 until clip.itemCount) {
                            clip.getItemAt(i).uri?.let { uris.add(it) }
                        }
                    }
                }
            }
        }

        if (uris.isNotEmpty()) {
            return SharePayload.Files(uris.toList())
        }

        val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
            ?: intent.clipData?.takeIf { it.itemCount > 0 }
                ?.getItemAt(0)
                ?.coerceToText(this)
                ?.toString()
        if (!text.isNullOrBlank()) {
            return SharePayload.Text(text)
        }

        return SharePayload.Empty("Nothing to drop")
    }

    private fun getStreamUri(intent: Intent): Uri? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(Intent.EXTRA_STREAM)
        }

    private fun getStreamUriList(intent: Intent): List<Uri>? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
        }
}

/**
 * Apple Dynamic Island-style minimal floating top monochrome pill + silky-smooth
 * pure-white full-screen optical ripple on completion (ZERO bulky bottom card, ZERO dark scrim).
 */
@Composable
private fun DynamicIslandSendOverlay(
    onContinueBackground: () -> Unit,
    onCancel: () -> Unit,
    onRetry: () -> Unit,
    onOpenApp: (openScanner: Boolean) -> Unit,
    onDismiss: () -> Unit
) {
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val uiState by TransferManager.state.collectAsState()

    val pillOffsetY = remember { Animatable(-48f) }
    val pillScale = remember { Animatable(0.92f) }
    val pillAlpha = remember { Animatable(0f) }
    var isExiting by remember { mutableStateOf(false) }

    var waveSeq by remember { mutableLongStateOf(0L) }
    var waveTrigger by remember { mutableStateOf(WaveTrigger(originFracY = 0.08f)) }
    var lastSucceededId by remember { mutableLongStateOf(0L) }

    fun dismissPillSmoothly(callback: () -> Unit) {
        if (isExiting) return
        isExiting = true
        scope.launch {
            val sJob = launch {
                pillScale.animateTo(0.85f, tween(180, easing = FastOutSlowInEasing))
            }
            val aJob = launch {
                pillAlpha.animateTo(0f, tween(180, easing = FastOutSlowInEasing))
            }
            sJob.join()
            aJob.join()
            callback()
        }
    }

    // Crisp spring entrance for the floating top pill
    LaunchedEffect(Unit) {
        launch {
            pillOffsetY.animateTo(
                0f,
                spring(dampingRatio = Spring.DampingRatioMediumBouncy, stiffness = Spring.StiffnessMediumLow)
            )
        }
        launch {
            pillScale.animateTo(
                1f,
                spring(dampingRatio = Spring.DampingRatioMediumBouncy, stiffness = Spring.StiffnessMediumLow)
            )
        }
        launch {
            pillAlpha.animateTo(1f, tween(150))
        }
    }

    // On transfer completion: collapse minimal top pill (180ms scale 1.0->0.85 + alpha->0),
    // fire CONFIRM haptic, and unleash pure-monochrome full-screen ripple from top center (~1.55s)
    LaunchedEffect(uiState.id, uiState.isSuccess) {
        if (uiState.isSuccess && uiState.id > 0L && uiState.id != lastSucceededId) {
            lastSucceededId = uiState.id
            view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
            waveSeq += 1L
            waveTrigger = WaveTrigger(seq = waveSeq, originFracY = 0.08f)
            launch {
                pillScale.animateTo(
                    0.85f,
                    spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMedium)
                )
            }
            launch {
                pillAlpha.animateTo(0f, tween(180, easing = FastOutSlowInEasing))
            }
            delay(Protocol.AUTO_DISMISS_MS)
            onDismiss()
        }
    }

    // Transparent full-screen container (NO dark scrim!) — tapping outside dismisses overlay immediately
    // while active transfers keep running in the background via TransferForegroundService.
    Box(
        modifier = Modifier
            .fillMaxSize()
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = {
                    if (uiState.isActive) {
                        onContinueBackground()
                    } else if (uiState.isSuccess) {
                        onDismiss()
                    } else {
                        dismissPillSmoothly(onDismiss)
                    }
                }
            )
    ) {
        // Silky-smooth pure-white full-screen optical ripple originating at top center (0.08f)
        DistortionWavesScreenOverlay(
            trigger = waveTrigger,
            modifier = Modifier.fillMaxSize()
        )

        // Compact floating Dynamic Island monochrome top pill
        if (pillAlpha.value > 0.01f) {
            val pillBorder = when {
                uiState.isError || uiState.isUnpaired -> Color(0x55EF4444)
                else -> Color(0xFF262626)
            }

            Surface(
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .statusBarsPadding()
                    .padding(top = 10.dp, start = 16.dp, end = 16.dp)
                    .widthIn(min = 180.dp, max = 360.dp)
                    .heightIn(min = 40.dp)
                    .graphicsLayer {
                        translationY = pillOffsetY.value
                        scaleX = pillScale.value
                        scaleY = pillScale.value
                        alpha = pillAlpha.value
                    }
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = {}
                    ),
                shape = RoundedCornerShape(22.dp),
                color = LumoColors.Sheet,
                border = BorderStroke(1.dp, pillBorder),
                shadowElevation = 16.dp
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(9.dp)
                ) {
                    if (uiState.isActive) {
                        // Compact M3 monochrome progress ring
                        if (uiState.indeterminate) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                color = Color.White,
                                trackColor = Color(0xFF2A2A2A),
                                strokeWidth = 2.2.dp,
                                strokeCap = StrokeCap.Round
                            )
                        } else {
                            CircularProgressIndicator(
                                progress = { uiState.progress.coerceIn(0f, 1f) },
                                modifier = Modifier.size(18.dp),
                                color = Color.White,
                                trackColor = Color(0xFF2A2A2A),
                                strokeWidth = 2.2.dp,
                                strokeCap = StrokeCap.Round
                            )
                        }

                        // Filename (compact, single-line)
                        Text(
                            text = uiState.title,
                            color = LumoColors.TextPrimary,
                            style = MaterialTheme.typography.labelLarge,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false)
                        )

                        // Batch badge if multi-file (e.g. 2/4)
                        uiState.batchLabel?.let { batch ->
                            Text(
                                text = batch,
                                color = LumoColors.TextSecondary,
                                style = MaterialTheme.typography.labelSmall
                            )
                        }

                        // Percentage
                        uiState.percentLabel?.let { pct ->
                            Text(
                                text = pct,
                                color = LumoColors.TextPrimary,
                                style = MaterialTheme.typography.labelMedium
                            )
                        }

                        // Tiny monochrome Cancel tap target
                        Box(
                            modifier = Modifier
                                .size(24.dp)
                                .clip(CircleShape)
                                .background(Color(0xFF1A1A1A))
                                .clickable(onClick = onCancel),
                            contentAlignment = Alignment.Center
                        ) {
                            CloseIcon(color = LumoColors.TextSecondary, modifier = Modifier.size(12.dp))
                        }
                    } else {
                        // Compact monochrome status / error / unpaired pill
                        WarningIcon(
                            color = if (uiState.isError || uiState.isUnpaired) LumoColors.Danger else LumoColors.TextSecondary,
                            modifier = Modifier.size(18.dp)
                        )

                        Text(
                            text = uiState.title,
                            color = LumoColors.TextPrimary,
                            style = MaterialTheme.typography.labelLarge,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false)
                        )

                        if (uiState.isUnpaired || uiState.needsPairing) {
                            Surface(
                                onClick = { onOpenApp(uiState.isUnpaired) },
                                shape = RoundedCornerShape(12.dp),
                                color = LumoColors.Accent
                            ) {
                                Text(
                                    text = "Pair",
                                    color = LumoColors.OnAccent,
                                    style = MaterialTheme.typography.labelMedium,
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp)
                                )
                            }
                        } else if (uiState.canRetry) {
                            Surface(
                                onClick = onRetry,
                                shape = RoundedCornerShape(12.dp),
                                color = LumoColors.Accent
                            ) {
                                Text(
                                    text = "Retry",
                                    color = LumoColors.OnAccent,
                                    style = MaterialTheme.typography.labelMedium,
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp)
                                )
                            }
                        }

                        Box(
                            modifier = Modifier
                                .size(24.dp)
                                .clip(CircleShape)
                                .background(Color(0xFF1A1A1A))
                                .clickable(onClick = { dismissPillSmoothly(onDismiss) }),
                            contentAlignment = Alignment.Center
                        ) {
                            CloseIcon(color = LumoColors.TextSecondary, modifier = Modifier.size(12.dp))
                        }
                    }
                }
            }
        }
    }
}
