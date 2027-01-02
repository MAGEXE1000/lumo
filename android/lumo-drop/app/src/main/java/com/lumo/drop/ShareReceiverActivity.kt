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
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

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
                ShareBottomSheet(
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
        if (intent == null) return SharePayload.Empty("Nothing to send")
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

        return SharePayload.Empty("Nothing to send")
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

@Composable
private fun ShareBottomSheet(
    onContinueBackground: () -> Unit,
    onCancel: () -> Unit,
    onRetry: () -> Unit,
    onOpenApp: (openScanner: Boolean) -> Unit,
    onDismiss: () -> Unit
) {
    val view = LocalView.current
    val uiState by TransferManager.state.collectAsState()

    val sheetOffset = remember { Animatable(220f) }
    val scrimAlpha = remember { Animatable(0f) }
    var waveSeq by remember { mutableLongStateOf(0L) }
    var waveTrigger by remember { mutableStateOf(WaveTrigger()) }
    var lastLaunchedId by remember { mutableLongStateOf(0L) }
    var lastSucceededId by remember { mutableLongStateOf(0L) }

    LaunchedEffect(Unit) {
        scrimAlpha.animateTo(1f, tween(150))
    }
    LaunchedEffect(Unit) {
        sheetOffset.animateTo(
            targetValue = 0f,
            animationSpec = spring(
                dampingRatio = Spring.DampingRatioLowBouncy,
                stiffness = Spring.StiffnessMediumLow
            )
        )
    }

    // Trigger Distortion Waves (Vertical colorful with pre-launch gulp) when a transfer starts
    LaunchedEffect(uiState.id, uiState.isActive) {
        if (uiState.isActive && uiState.id > 0L && uiState.id != lastLaunchedId) {
            lastLaunchedId = uiState.id
            waveSeq += 1L
            waveTrigger = WaveTrigger(
                seq = waveSeq,
                mode = WaveMode.VERTICAL,
                palette = WavePalette.COLORFUL
            )
        }
    }

    // Trigger Distortion Waves (Center green) on completion + haptic + 2.0s hold (tap to dismiss)
    LaunchedEffect(uiState.id, uiState.isSuccess) {
        if (uiState.isSuccess && uiState.id > 0L && uiState.id != lastSucceededId) {
            lastSucceededId = uiState.id
            waveSeq += 1L
            waveTrigger = WaveTrigger(
                seq = waveSeq,
                mode = WaveMode.CENTER,
                palette = WavePalette.GREEN
            )
            view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
            delay(Protocol.AUTO_DISMISS_MS)
            onDismiss()
        }
    }

    val sheetShape = RoundedCornerShape(28.dp)
    val borderColor = when {
        uiState.isSuccess -> LumoColors.Success.copy(alpha = 0.45f)
        uiState.isError || uiState.isUnpaired -> LumoColors.Danger.copy(alpha = 0.45f)
        else -> LumoColors.Border
    }

    // Tapping outside dismisses ONLY the UI; active transfers keep running in the background!
    // Tapping anywhere on the success card dismisses immediately.
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.64f * scrimAlpha.value))
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = if (uiState.isActive) onContinueBackground else onDismiss
            ),
        contentAlignment = Alignment.BottomCenter
    ) {
        DistortionWaveContainer(
            trigger = waveTrigger,
            clipShape = sheetShape,
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 12.dp, vertical = 12.dp)
                .graphicsLayer { translationY = sheetOffset.value }
        ) {
            Surface(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = { if (uiState.isSuccess) onDismiss() }
                    ),
                shape = sheetShape,
                color = LumoColors.Sheet,
                border = BorderStroke(1.dp, borderColor),
                shadowElevation = 24.dp
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 20.dp, vertical = 14.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp)
                ) {
                    // Subtle AMOLED drag handle pill
                    Box(
                        modifier = Modifier
                            .align(Alignment.CenterHorizontally)
                            .width(36.dp)
                            .height(4.dp)
                            .clip(RoundedCornerShape(2.dp))
                            .background(Color(0xFF2E2E2E))
                    )

                    // File / batch header row
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier.weight(1f)
                        ) {
                            when {
                                uiState.isSuccess -> LumoSuccessCheck(modifier = Modifier.size(38.dp))
                                uiState.isError || uiState.isUnpaired -> WarningIcon(
                                    color = LumoColors.Danger,
                                    modifier = Modifier.size(36.dp)
                                )
                                uiState.isCanceled -> WarningIcon(
                                    color = LumoColors.TextSecondary,
                                    modifier = Modifier.size(36.dp)
                                )
                                else -> LumoLogoMark(modifier = Modifier.size(38.dp))
                            }
                            Spacer(Modifier.width(12.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = uiState.title,
                                    color = LumoColors.TextPrimary,
                                    style = MaterialTheme.typography.titleMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                                Spacer(Modifier.height(2.dp))
                                Text(
                                    text = uiState.pcName,
                                    color = LumoColors.TextMuted,
                                    style = MaterialTheme.typography.labelSmall,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                        }

                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            uiState.batchLabel?.let { batch ->
                                Surface(
                                    shape = RoundedCornerShape(8.dp),
                                    color = LumoColors.AccentTint,
                                    border = BorderStroke(1.dp, LumoColors.Border)
                                ) {
                                    Text(
                                        text = batch,
                                        color = LumoColors.TextPrimary,
                                        style = MaterialTheme.typography.labelMedium,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp)
                                    )
                                }
                            }
                            uiState.speedLabel?.takeIf { uiState.isActive }?.let { spd ->
                                Surface(
                                    shape = RoundedCornerShape(8.dp),
                                    color = LumoColors.CardElevated,
                                    border = BorderStroke(1.dp, LumoColors.Border)
                                ) {
                                    Text(
                                        text = spd,
                                        color = LumoColors.TextPrimary,
                                        style = MaterialTheme.typography.labelMedium,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp)
                                    )
                                }
                            }
                        }
                    }

                    // Native Material 3 Expressive wavy progress indicator
                    if (!uiState.needsPairing && !uiState.isCanceled && !uiState.isUnpaired) {
                        LumoWavyProgressBar(
                            progress = uiState.progress,
                            indeterminate = uiState.indeterminate,
                            isSuccess = uiState.isSuccess,
                            isError = uiState.isError,
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(14.dp)
                        )
                    }

                    // Stats row: sent / total · ETA  <->  %
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        val detailText = buildString {
                            append(uiState.subtitle)
                            uiState.etaLabel?.takeIf { uiState.isActive }?.let {
                                append(" · ")
                                append(it)
                            }
                        }
                        Text(
                            text = detailText,
                            color = LumoColors.TextSecondary,
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f)
                        )
                        uiState.percentLabel
                            ?.takeIf { !uiState.isCanceled && !uiState.needsPairing && !uiState.isUnpaired }
                            ?.let { pct ->
                                Spacer(Modifier.width(10.dp))
                                Text(
                                    text = pct,
                                    color = if (uiState.isSuccess) LumoColors.Success else LumoColors.TextPrimary,
                                    style = MaterialTheme.typography.labelLarge
                                )
                            }
                    }

                    // Action pills
                    if (uiState.isActive) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp)
                        ) {
                            val bgSrc = remember { MutableInteractionSource() }
                            OutlinedButton(
                                onClick = onContinueBackground,
                                interactionSource = bgSrc,
                                modifier = Modifier
                                    .weight(1f)
                                    .height(46.dp)
                                    .tactilePress(bgSrc),
                                shape = RoundedCornerShape(14.dp),
                                border = BorderStroke(1.dp, LumoColors.Border),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = LumoColors.Card,
                                    contentColor = LumoColors.TextPrimary
                                ),
                                contentPadding = PaddingValues(horizontal = 12.dp)
                            ) {
                                Text(
                                    text = "Continue in background",
                                    style = MaterialTheme.typography.labelLarge,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                            val cancelSrc = remember { MutableInteractionSource() }
                            OutlinedButton(
                                onClick = onCancel,
                                interactionSource = cancelSrc,
                                modifier = Modifier
                                    .height(46.dp)
                                    .tactilePress(cancelSrc),
                                shape = RoundedCornerShape(14.dp),
                                border = BorderStroke(1.dp, LumoColors.Danger.copy(alpha = 0.45f)),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = LumoColors.DangerTint,
                                    contentColor = LumoColors.Danger
                                ),
                                contentPadding = PaddingValues(horizontal = 18.dp)
                            ) {
                                Text(text = "Cancel", style = MaterialTheme.typography.labelLarge)
                            }
                        }
                    } else if (uiState.isUnpaired || uiState.needsPairing || uiState.isError || uiState.isCanceled) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp)
                        ) {
                            val closeSrc = remember { MutableInteractionSource() }
                            OutlinedButton(
                                onClick = onDismiss,
                                interactionSource = closeSrc,
                                modifier = Modifier
                                    .weight(1f)
                                    .height(46.dp)
                                    .tactilePress(closeSrc),
                                shape = RoundedCornerShape(14.dp),
                                border = BorderStroke(1.dp, LumoColors.Border),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = LumoColors.Card,
                                    contentColor = LumoColors.TextSecondary
                                )
                            ) {
                                Text("Close", style = MaterialTheme.typography.labelLarge)
                            }
                            if (uiState.isUnpaired) {
                                val scanSrc = remember { MutableInteractionSource() }
                                Button(
                                    onClick = { onOpenApp(true) },
                                    interactionSource = scanSrc,
                                    modifier = Modifier
                                        .weight(1.3f)
                                        .height(46.dp)
                                        .tactilePress(scanSrc),
                                    shape = RoundedCornerShape(14.dp),
                                    colors = ButtonDefaults.buttonColors(
                                        containerColor = LumoColors.Accent,
                                        contentColor = LumoColors.OnAccent
                                    )
                                ) {
                                    QrCodeIcon(color = LumoColors.OnAccent, modifier = Modifier.size(18.dp))
                                    Spacer(Modifier.width(8.dp))
                                    Text("Scan QR", style = MaterialTheme.typography.labelLarge)
                                }
                            } else if (uiState.needsPairing) {
                                val openSrc = remember { MutableInteractionSource() }
                                Button(
                                    onClick = { onOpenApp(false) },
                                    interactionSource = openSrc,
                                    modifier = Modifier
                                        .weight(1.3f)
                                        .height(46.dp)
                                        .tactilePress(openSrc),
                                    shape = RoundedCornerShape(14.dp),
                                    colors = ButtonDefaults.buttonColors(
                                        containerColor = LumoColors.Accent,
                                        contentColor = LumoColors.OnAccent
                                    )
                                ) {
                                    Text("Open Lumo Drop", style = MaterialTheme.typography.labelLarge)
                                }
                            } else if (uiState.canRetry) {
                                val retrySrc = remember { MutableInteractionSource() }
                                Button(
                                    onClick = onRetry,
                                    interactionSource = retrySrc,
                                    modifier = Modifier
                                        .weight(1f)
                                        .height(46.dp)
                                        .tactilePress(retrySrc),
                                    shape = RoundedCornerShape(14.dp),
                                    colors = ButtonDefaults.buttonColors(
                                        containerColor = LumoColors.Accent,
                                        contentColor = LumoColors.OnAccent
                                    )
                                ) {
                                    Text("Retry", style = MaterialTheme.typography.labelLarge)
                                }
                            }
                        }
                    }
                    Spacer(Modifier.height(2.dp))
                }
            }
        }
    }
}
