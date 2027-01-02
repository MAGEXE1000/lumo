package com.lumo.drop

import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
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
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.io.IOException

sealed interface SharePayload {
    data class Files(val uris: List<Uri>) : SharePayload
    data class Text(val value: String) : SharePayload
    data class Empty(val message: String) : SharePayload
}

private data class TransferUiState(
    val pcName: String = "Lumo PC",
    val title: String = "Connecting…",
    val subtitle: String = "Finding your PC on Wi-Fi",
    val batchLabel: String? = null,
    val speedLabel: String? = null,
    val progress: Float = 0f,
    val indeterminate: Boolean = true,
    val isSuccess: Boolean = false,
    val isError: Boolean = false,
    val needsPairing: Boolean = false
)

class ShareReceiverActivity : ComponentActivity() {

    companion object {
        const val EXTRA_EMPTY_MESSAGE = "com.lumo.drop.EXTRA_EMPTY_MESSAGE"
    }

    private var payloadState by mutableStateOf<SharePayload>(SharePayload.Empty("Nothing to send"))
    private var attemptCounter by mutableStateOf(0)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        payloadState = extractPayload(intent)

        setContent {
            LumoTheme {
                ShareBottomSheet(
                    payload = payloadState,
                    attempt = attemptCounter,
                    contentResolver = contentResolver,
                    onRetry = { attemptCounter++ },
                    onOpenApp = {
                        startActivity(
                            Intent(this, MainActivity::class.java).apply {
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
        payloadState = extractPayload(intent)
        attemptCounter++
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

private data class FileMeta(val name: String, val size: Long)

private fun queryFileMeta(resolver: ContentResolver, uri: Uri): FileMeta {
    var name: String? = null
    var size = -1L
    runCatching {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)
            ?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
                    if (nameIdx >= 0 && !cursor.isNull(nameIdx)) {
                        name = cursor.getString(nameIdx)
                    }
                    if (sizeIdx >= 0 && !cursor.isNull(sizeIdx)) {
                        size = cursor.getLong(sizeIdx)
                    }
                }
            }
    }
    if (size < 0L) {
        runCatching {
            resolver.openAssetFileDescriptor(uri, "r")?.use { afd ->
                if (afd.length >= 0L) size = afd.length
            }
        }
    }
    val fallback = uri.lastPathSegment?.substringAfterLast('/') ?: "file.bin"
    return FileMeta(name = Protocol.sanitizeFilename(name ?: fallback), size = size)
}

@Composable
private fun ShareBottomSheet(
    payload: SharePayload,
    attempt: Int,
    contentResolver: ContentResolver,
    onRetry: () -> Unit,
    onOpenApp: () -> Unit,
    onDismiss: () -> Unit
) {
    val view = LocalView.current
    val context = view.context
    var uiState by remember { mutableStateOf(TransferUiState()) }

    val sheetOffset = remember { Animatable(220f) }
    val scrimAlpha = remember { Animatable(0f) }

    LaunchedEffect(Unit) {
        scrimAlpha.animateTo(1f, tween(180))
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

    LaunchedEffect(payload, attempt) {
        if (payload is SharePayload.Empty) {
            uiState = TransferUiState(
                pcName = PrefsStore.load(context)?.pcName ?: "Lumo Drop",
                title = payload.message,
                subtitle = "Copy some text or pick a file to send.",
                indeterminate = false,
                isError = true
            )
            return@LaunchedEffect
        }

        val pc = PrefsStore.load(context)
        if (pc == null) {
            uiState = TransferUiState(
                pcName = "Lumo Drop",
                title = "Pair your PC first",
                subtitle = "Open Lumo Drop once to scan the QR code.",
                indeterminate = false,
                needsPairing = true
            )
            return@LaunchedEffect
        }

        uiState = TransferUiState(
            pcName = pc.pcName,
            title = when (payload) {
                is SharePayload.Files -> if (payload.uris.size == 1) "Preparing file…" else "Preparing ${payload.uris.size} files…"
                is SharePayload.Text -> "Sending text…"
                is SharePayload.Empty -> ""
            },
            subtitle = "Finding ${pc.pcName}…",
            batchLabel = if (payload is SharePayload.Files && payload.uris.size > 1) "1/${payload.uris.size}" else null,
            indeterminate = true
        )

        val discovered = withContext(Dispatchers.IO) { LumoClient.discoverFast(pc) }
        val target = discovered.getOrElse { err ->
            uiState = uiState.copy(
                title = "Couldn't reach ${pc.pcName}",
                subtitle = err.message ?: "Make sure Lumo is running on the same Wi-Fi.",
                indeterminate = false,
                isError = true
            )
            return@LaunchedEffect
        }

        PrefsStore.updateEndpoint(context, target.host, target.port, target.pcName)

        when (payload) {
            is SharePayload.Text -> {
                val preview = payload.value.trim().replace('\n', ' ').take(48)
                uiState = uiState.copy(
                    pcName = target.pcName,
                    title = "Beaming to ${target.pcName}",
                    subtitle = preview,
                    indeterminate = true
                )
                val res = withContext(Dispatchers.IO) {
                    LumoClient.sendText(target.host, target.port, pc.token, payload.value)
                }
                res.onSuccess {
                    view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
                    uiState = TransferUiState(
                        pcName = target.pcName,
                        title = "Sent to ${target.pcName}",
                        subtitle = preview,
                        progress = 1f,
                        indeterminate = false,
                        isSuccess = true
                    )
                    delay(Protocol.AUTO_DISMISS_MS)
                    onDismiss()
                }.onFailure { err ->
                    uiState = uiState.copy(
                        title = "Send failed",
                        subtitle = err.message ?: "Try again.",
                        indeterminate = false,
                        isError = true
                    )
                }
            }

            is SharePayload.Files -> {
                val totalCount = payload.uris.size
                val metas = withContext(Dispatchers.IO) {
                    payload.uris.map { queryFileMeta(contentResolver, it) }
                }
                val knownSum = if (metas.all { it.size >= 0L }) metas.sumOf { it.size } else -1L
                var completedBytes = 0L

                for (index in payload.uris.indices) {
                    val uri = payload.uris[index]
                    val meta = metas[index]
                    val batchLabel = Protocol.formatBatchHeader(index + 1, totalCount)

                    uiState = uiState.copy(
                        pcName = target.pcName,
                        title = meta.name,
                        subtitle = if (meta.size >= 0L) Protocol.formatBytes(meta.size) else "Streaming…",
                        batchLabel = batchLabel,
                        indeterminate = meta.size < 0L && knownSum < 0L,
                        progress = if (knownSum > 0L) (completedBytes.toFloat() / knownSum.toFloat()) else 0f
                    )

                    val uploadRes = withContext(Dispatchers.IO) {
                        val input = contentResolver.openInputStream(uri)
                            ?: return@withContext Result.failure<UploadResult>(
                                IOException("Couldn't open ${meta.name}")
                            )
                        input.use { stream ->
                            LumoClient.uploadStream(
                                host = target.host,
                                port = target.port,
                                token = pc.token,
                                filename = meta.name,
                                inputStream = stream,
                                knownSizeBytes = meta.size,
                                batchIndex = index + 1,
                                batchTotal = totalCount
                            ) { sent, total, bps ->
                                val frac = when {
                                    knownSum > 0L -> ((completedBytes + sent).toFloat() / knownSum.toFloat())
                                    total > 0L -> (index.toFloat() + (sent.toFloat() / total.toFloat())) / totalCount.toFloat()
                                    else -> 0f
                                }
                                uiState = uiState.copy(
                                    progress = frac.coerceIn(0f, 1f),
                                    indeterminate = total <= 0L && knownSum <= 0L,
                                    speedLabel = if (bps > 0L) Protocol.formatSpeed(bps) else null,
                                    subtitle = if (total > 0L) {
                                        "${Protocol.formatBytes(sent)} / ${Protocol.formatBytes(total)}"
                                    } else {
                                        "${Protocol.formatBytes(sent)} sent"
                                    }
                                )
                            }
                        }
                    }

                    val uploaded = uploadRes.getOrElse { err ->
                        uiState = uiState.copy(
                            title = "Upload failed",
                            subtitle = err.message ?: "Lost connection to ${target.pcName}",
                            indeterminate = false,
                            speedLabel = null,
                            isError = true
                        )
                        return@LaunchedEffect
                    }

                    completedBytes += if (meta.size >= 0L) meta.size else uploaded.size
                }

                view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
                val summaryTitle = if (totalCount == 1) {
                    "Sent to ${target.pcName}"
                } else {
                    "Sent $totalCount files to ${target.pcName}"
                }
                uiState = TransferUiState(
                    pcName = target.pcName,
                    title = summaryTitle,
                    subtitle = if (totalCount == 1) metas.first().name else Protocol.formatBytes(completedBytes),
                    batchLabel = if (totalCount > 1) "$totalCount/$totalCount" else null,
                    progress = 1f,
                    indeterminate = false,
                    isSuccess = true
                )
                delay(Protocol.AUTO_DISMISS_MS)
                onDismiss()
            }

            is SharePayload.Empty -> Unit
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.46f * scrimAlpha.value))
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = onDismiss
            ),
        contentAlignment = Alignment.BottomCenter
    ) {
        Surface(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 14.dp, vertical = 14.dp)
                .graphicsLayer { translationY = sheetOffset.value }
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = {}
                ),
            shape = RoundedCornerShape(26.dp),
            color = Color(0xF214161D),
            border = BorderStroke(
                1.dp,
                when {
                    uiState.isSuccess -> LumoColors.Success.copy(alpha = 0.45f)
                    uiState.isError -> LumoColors.Danger.copy(alpha = 0.4f)
                    else -> LumoColors.Border
                }
            ),
            shadowElevation = 24.dp
        ) {
            Column(
                modifier = Modifier.padding(horizontal = 20.dp, vertical = 20.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp)
            ) {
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
                            uiState.isSuccess -> LumoSuccessCheck(modifier = Modifier.size(34.dp))
                            uiState.isError || uiState.needsPairing -> WarningIcon(
                                color = if (uiState.needsPairing) LumoColors.Accent else LumoColors.Danger,
                                modifier = Modifier.size(32.dp)
                            )
                            else -> LumoLogoMark(modifier = Modifier.size(34.dp))
                        }
                        Spacer(Modifier.width(12.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = uiState.title,
                                color = LumoColors.TextPrimary,
                                fontSize = 15.5.sp,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                            Spacer(Modifier.height(2.dp))
                            Text(
                                text = uiState.subtitle,
                                color = LumoColors.TextSecondary,
                                fontSize = 12.5.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        uiState.batchLabel?.let { batch ->
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                color = LumoColors.AccentTint
                            ) {
                                Text(
                                    text = batch,
                                    color = LumoColors.Accent,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp)
                                )
                            }
                        }
                        uiState.speedLabel?.takeIf { !uiState.isSuccess && !uiState.isError }?.let { spd ->
                            Text(
                                text = spd,
                                color = LumoColors.Accent,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold
                            )
                        }
                    }
                }

                if (!uiState.needsPairing && !(uiState.isError && payload is SharePayload.Empty)) {
                    LumoWavyProgressBar(
                        progress = uiState.progress,
                        indeterminate = uiState.indeterminate,
                        isSuccess = uiState.isSuccess,
                        isError = uiState.isError,
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(18.dp)
                    )
                }

                if (uiState.needsPairing || uiState.isError) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        TextButton(onClick = onDismiss) {
                            Text("Close", color = LumoColors.TextSecondary)
                        }
                        Spacer(Modifier.width(6.dp))
                        if (uiState.needsPairing) {
                            Button(
                                onClick = onOpenApp,
                                shape = RoundedCornerShape(12.dp),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = LumoColors.Accent,
                                    contentColor = Color(0xFF041019)
                                )
                            ) {
                                Text("Open Lumo Drop", fontWeight = FontWeight.SemiBold)
                            }
                        } else if (payload !is SharePayload.Empty) {
                            Button(
                                onClick = onRetry,
                                shape = RoundedCornerShape(12.dp),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = LumoColors.Accent,
                                    contentColor = Color(0xFF041019)
                                )
                            ) {
                                Text("Retry", fontWeight = FontWeight.SemiBold)
                            }
                        }
                    }
                }
            }
        }
    }
}
