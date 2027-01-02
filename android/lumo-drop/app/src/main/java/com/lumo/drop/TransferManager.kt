package com.lumo.drop

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.io.IOException
import java.net.Socket
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

data class TransferUiState(
    val pcName: String = "Lumo PC",
    val title: String = "Connecting…",
    val subtitle: String = "Finding your PC on Wi-Fi",
    val batchLabel: String? = null,
    val speedLabel: String? = null,
    val percentLabel: String? = null,
    val etaLabel: String? = null,
    val progress: Float = 0f,
    val indeterminate: Boolean = true,
    val isActive: Boolean = false,
    val isSuccess: Boolean = false,
    val isCanceled: Boolean = false,
    val isError: Boolean = false,
    val isUnpaired: Boolean = false,
    val needsPairing: Boolean = false,
    val bytesSent: Long = 0L,
    val totalBytes: Long = -1L,
    val canRetry: Boolean = false,
    val id: Long = 0L
)

private data class TransferFileMeta(val name: String, val size: Long)

object TransferManager {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val _state = MutableStateFlow(TransferUiState())
    val state: StateFlow<TransferUiState> = _state.asStateFlow()

    private val cancelFlag = AtomicBoolean(false)
    private val activeSocket = AtomicReference<Socket?>(null)
    private var activeJob: Job? = null
    private var lastPayload: SharePayload? = null
    private var sequence = 0L

    fun hasActiveOrRecent(): Boolean {
        val s = _state.value
        return s.id > 0L && (s.isActive || s.isSuccess || s.isError || s.isCanceled || s.isUnpaired || s.needsPairing)
    }

    fun start(context: Context, payload: SharePayload) {
        val appCtx = context.applicationContext
        lastPayload = payload

        if (payload is SharePayload.Empty) {
            cancelActiveInternal()
            _state.value = TransferUiState(
                pcName = PrefsStore.load(appCtx)?.pcName ?: "Lumo Drop",
                title = payload.message,
                subtitle = "Copy some text or pick a file to send.",
                indeterminate = false,
                isError = true,
                canRetry = false,
                id = ++sequence
            )
            return
        }

        val pc = PrefsStore.load(appCtx)
        if (pc == null) {
            cancelActiveInternal()
            _state.value = TransferUiState(
                pcName = "Lumo Drop",
                title = "Pair your PC first",
                subtitle = "Open Lumo Drop once to pair with your PC.",
                indeterminate = false,
                needsPairing = true,
                canRetry = false,
                id = ++sequence
            )
            return
        }

        cancelActiveInternal()
        cancelFlag.set(false)
        val transferId = ++sequence

        val initialTitle = when (payload) {
            is SharePayload.Files -> if (payload.uris.size == 1) "Preparing file…" else "Preparing ${payload.uris.size} files…"
            is SharePayload.Text -> "Sending text…"
            is SharePayload.Empty -> ""
        }
        _state.value = TransferUiState(
            pcName = pc.pcName,
            title = initialTitle,
            subtitle = "Finding ${pc.pcName}…",
            batchLabel = if (payload is SharePayload.Files && payload.uris.size > 1) "1/${payload.uris.size}" else null,
            indeterminate = true,
            isActive = true,
            canRetry = true,
            id = transferId
        )

        startForegroundServiceSafe(appCtx)

        activeJob = scope.launch {
            runTransfer(appCtx, pc, payload, transferId)
        }
    }

    fun retry(context: Context) {
        val payload = lastPayload ?: return
        start(context, payload)
    }

    fun cancelActive() {
        val current = _state.value
        if (!current.isActive) return
        cancelActiveInternal()
        _state.value = current.copy(
            title = "Transfer canceled",
            subtitle = "Stopped before finishing.",
            speedLabel = null,
            etaLabel = null,
            indeterminate = false,
            isActive = false,
            isCanceled = true,
            isError = false,
            canRetry = lastPayload != null && lastPayload !is SharePayload.Empty
        )
    }

    private fun cancelActiveInternal() {
        cancelFlag.set(true)
        activeSocket.getAndSet(null)?.let { socket ->
            runCatching { socket.close() }
        }
        activeJob?.cancel()
        activeJob = null
    }

    private fun startForegroundServiceSafe(context: Context) {
        runCatching {
            val intent = Intent(context, TransferForegroundService::class.java)
            ContextCompat.startForegroundService(context, intent)
        }
    }

    private fun handleUnpaired(context: Context, pcName: String, transferId: Long) {
        PrefsStore.clear(context, requireQrScan = true)
        cancelActiveInternal()
        runCatching {
            context.stopService(Intent(context, TransferForegroundService::class.java))
        }
        _state.value = TransferUiState(
            pcName = pcName,
            title = "Unpaired on PC",
            subtitle = "Scan the QR code in Lumo to pair again.",
            indeterminate = false,
            isActive = false,
            isUnpaired = true,
            isError = false,
            canRetry = false,
            id = transferId
        )
    }

    private suspend fun runTransfer(
        context: Context,
        pc: PairedPc,
        payload: SharePayload,
        transferId: Long
    ) {
        try {
            val discovered = LumoClient.discoverFast(pc)
            if (cancelFlag.get()) throw LumoTransferCanceledException()

            var target = discovered.getOrElse { err ->
                if (err is UnpairedException) {
                    handleUnpaired(context, pc.pcName, transferId)
                    return
                }
                _state.value = _state.value.copy(
                    title = "Couldn't reach ${pc.pcName}",
                    subtitle = err.message ?: "Make sure Lumo is running on the same Wi-Fi.",
                    speedLabel = null,
                    etaLabel = null,
                    indeterminate = false,
                    isActive = false,
                    isError = true,
                    canRetry = true
                )
                return
            }

            PrefsStore.updateEndpoint(context, target.host, target.port, target.pcName)

            when (payload) {
                is SharePayload.Text -> {
                    val preview = payload.value.trim().replace('\n', ' ').take(48)
                    _state.value = _state.value.copy(
                        pcName = target.pcName,
                        title = "Sending to ${target.pcName}",
                        subtitle = preview,
                        indeterminate = true,
                        isActive = true
                    )

                    var res = LumoClient.sendText(target.host, target.port, pc.token, payload.value)
                    if (res.isFailure && !cancelFlag.get() && isConnectFailure(res.exceptionOrNull())) {
                        val refreshedRes = LumoClient.discoverFast(pc.copy(lastIp = ""))
                        val refreshedErr = refreshedRes.exceptionOrNull()
                        if (refreshedErr is UnpairedException) {
                            handleUnpaired(context, pc.pcName, transferId)
                            return
                        }
                        val refreshed = refreshedRes.getOrNull()
                        if (refreshed != null) {
                            target = refreshed
                            PrefsStore.updateEndpoint(context, target.host, target.port, target.pcName)
                            res = LumoClient.sendText(target.host, target.port, pc.token, payload.value)
                        }
                    }

                    res.onSuccess {
                        _state.value = TransferUiState(
                            pcName = target.pcName,
                            title = "Sent to ${target.pcName}",
                            subtitle = preview,
                            progress = 1f,
                            percentLabel = "100%",
                            indeterminate = false,
                            isActive = false,
                            isSuccess = true,
                            id = transferId
                        )
                    }.onFailure { err ->
                        if (err is UnpairedException) {
                            handleUnpaired(context, target.pcName, transferId)
                            return
                        }
                        _state.value = _state.value.copy(
                            title = "Send failed",
                            subtitle = err.message ?: "Try again.",
                            indeterminate = false,
                            isActive = false,
                            isError = true,
                            canRetry = true
                        )
                    }
                }

                is SharePayload.Files -> {
                    val resolver = context.contentResolver
                    val totalCount = payload.uris.size
                    val metas = payload.uris.map { queryFileMeta(resolver, it) }
                    val knownSum = if (metas.all { it.size >= 0L }) metas.sumOf { it.size } else -1L
                    var completedBytes = 0L

                    for (index in payload.uris.indices) {
                        if (cancelFlag.get()) throw LumoTransferCanceledException()
                        val uri = payload.uris[index]
                        val meta = metas[index]
                        val batchLabel = Protocol.formatBatchHeader(index + 1, totalCount)

                        _state.value = _state.value.copy(
                            pcName = target.pcName,
                            title = meta.name,
                            subtitle = if (meta.size >= 0L) Protocol.formatBytes(meta.size) else "Streaming…",
                            batchLabel = batchLabel,
                            indeterminate = meta.size < 0L && knownSum < 0L,
                            progress = if (knownSum > 0L) (completedBytes.toFloat() / knownSum.toFloat()) else 0f,
                            percentLabel = if (knownSum > 0L) {
                                "${((completedBytes * 100L) / knownSum).coerceIn(0L, 100L)}%"
                            } else null,
                            isActive = true,
                            totalBytes = if (knownSum >= 0L) knownSum else meta.size
                        )

                        var attemptTarget = target
                        var uploadRes = attemptFileUpload(
                            resolver = resolver,
                            uri = uri,
                            meta = meta,
                            target = attemptTarget,
                            token = pc.token,
                            index = index,
                            totalCount = totalCount,
                            knownSum = knownSum,
                            completedBytes = completedBytes
                        )

                        // Auto-rediscover and retry once if cached IP refused/failed to connect
                        if (uploadRes.isFailure && !cancelFlag.get() && isConnectFailure(uploadRes.exceptionOrNull())) {
                            val refreshedRes = LumoClient.discoverFast(pc.copy(lastIp = ""))
                            val refreshedErr = refreshedRes.exceptionOrNull()
                            if (refreshedErr is UnpairedException) {
                                handleUnpaired(context, pc.pcName, transferId)
                                return
                            }
                            val refreshed = refreshedRes.getOrNull()
                            if (refreshed != null) {
                                attemptTarget = refreshed
                                target = refreshed
                                PrefsStore.updateEndpoint(context, target.host, target.port, target.pcName)
                                uploadRes = attemptFileUpload(
                                    resolver = resolver,
                                    uri = uri,
                                    meta = meta,
                                    target = attemptTarget,
                                    token = pc.token,
                                    index = index,
                                    totalCount = totalCount,
                                    knownSum = knownSum,
                                    completedBytes = completedBytes
                                )
                            }
                        }

                        val uploaded = uploadRes.getOrElse { err ->
                            if (err is UnpairedException) {
                                handleUnpaired(context, target.pcName, transferId)
                                return
                            }
                            if (err is LumoTransferCanceledException || cancelFlag.get()) {
                                throw LumoTransferCanceledException()
                            }
                            _state.value = _state.value.copy(
                                title = "Upload failed",
                                subtitle = err.message ?: "Lost connection to ${target.pcName}",
                                speedLabel = null,
                                etaLabel = null,
                                indeterminate = false,
                                isActive = false,
                                isError = true,
                                canRetry = true
                            )
                            return
                        }

                        completedBytes += if (meta.size >= 0L) meta.size else uploaded.size
                    }

                    val summaryTitle = if (totalCount == 1) {
                        "Sent to ${target.pcName}"
                    } else {
                        "Sent $totalCount files to ${target.pcName}"
                    }
                    _state.value = TransferUiState(
                        pcName = target.pcName,
                        title = summaryTitle,
                        subtitle = if (totalCount == 1) metas.first().name else Protocol.formatBytes(completedBytes),
                        batchLabel = if (totalCount > 1) "$totalCount/$totalCount" else null,
                        progress = 1f,
                        percentLabel = "100%",
                        indeterminate = false,
                        isActive = false,
                        isSuccess = true,
                        bytesSent = completedBytes,
                        totalBytes = completedBytes,
                        id = transferId
                    )
                }

                is SharePayload.Empty -> Unit
            }
        } catch (_: UnpairedException) {
            handleUnpaired(context, pc.pcName, transferId)
        } catch (_: LumoTransferCanceledException) {
            if (!_state.value.isCanceled) {
                _state.value = _state.value.copy(
                    title = "Transfer canceled",
                    subtitle = "Stopped before finishing.",
                    speedLabel = null,
                    etaLabel = null,
                    indeterminate = false,
                    isActive = false,
                    isCanceled = true,
                    isError = false,
                    canRetry = true
                )
            }
        } catch (_: CancellationException) {
            // Cancelled cleanly
        } catch (err: Exception) {
            _state.value = _state.value.copy(
                title = "Transfer failed",
                subtitle = err.message ?: "Unexpected error",
                speedLabel = null,
                etaLabel = null,
                indeterminate = false,
                isActive = false,
                isError = true,
                canRetry = true
            )
        } finally {
            activeSocket.set(null)
            if (_state.value.id == transferId) {
                activeJob = null
            }
        }
    }

    private fun attemptFileUpload(
        resolver: ContentResolver,
        uri: Uri,
        meta: TransferFileMeta,
        target: DiscoveredPc,
        token: String,
        index: Int,
        totalCount: Int,
        knownSum: Long,
        completedBytes: Long
    ): Result<UploadResult> {
        val input = resolver.openInputStream(uri)
            ?: return Result.failure(IOException("Couldn't open ${meta.name}"))
        return input.use { stream ->
            LumoClient.uploadStream(
                host = target.host,
                port = target.port,
                token = token,
                filename = meta.name,
                inputStream = stream,
                knownSizeBytes = meta.size,
                batchIndex = index + 1,
                batchTotal = totalCount,
                cancelFlag = cancelFlag,
                onSocketOpen = { sock -> activeSocket.set(sock) }
            ) { sent, total, bps ->
                if (cancelFlag.get()) return@uploadStream
                val overallSent = completedBytes + sent
                val frac = when {
                    knownSum > 0L -> (overallSent.toFloat() / knownSum.toFloat())
                    total > 0L -> (index.toFloat() + (sent.toFloat() / total.toFloat())) / totalCount.toFloat()
                    else -> 0f
                }.coerceIn(0f, 1f)

                val pctText = if (knownSum > 0L || total > 0L) {
                    "${(frac * 100f).toInt().coerceIn(0, 100)}%"
                } else null

                val etaText = if (knownSum > 0L && bps > 1024L && overallSent < knownSum) {
                    formatEta((knownSum - overallSent) / bps)
                } else if (total > 0L && bps > 1024L && sent < total) {
                    formatEta((total - sent) / bps)
                } else null

                _state.value = _state.value.copy(
                    progress = frac,
                    indeterminate = total <= 0L && knownSum <= 0L,
                    percentLabel = pctText,
                    speedLabel = if (bps > 0L) Protocol.formatSpeed(bps) else null,
                    etaLabel = etaText,
                    bytesSent = overallSent,
                    totalBytes = if (knownSum >= 0L) knownSum else total,
                    subtitle = if (total > 0L) {
                        "${Protocol.formatBytes(sent)} / ${Protocol.formatBytes(total)}"
                    } else {
                        "${Protocol.formatBytes(sent)} sent"
                    }
                )
            }
        }
    }

    private fun isConnectFailure(err: Throwable?): Boolean {
        if (err == null) return false
        if (err is LumoHttpException || err is LumoTransferCanceledException || err is UnpairedException) return false
        return err is java.net.ConnectException ||
            err is java.net.SocketTimeoutException ||
            err is java.net.NoRouteToHostException ||
            err is java.net.UnknownHostException
    }

    private fun formatEta(seconds: Long): String {
        val s = seconds.coerceAtLeast(1L)
        return when {
            s < 60L -> "${s}s left"
            s < 3600L -> String.format(Locale.US, "%dm %02ds left", s / 60L, s % 60L)
            else -> String.format(Locale.US, "%dh %dm left", s / 3600L, (s % 3600L) / 60L)
        }
    }

    private fun queryFileMeta(resolver: ContentResolver, uri: Uri): TransferFileMeta {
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
        return TransferFileMeta(name = Protocol.sanitizeFilename(name ?: fallback), size = size)
    }
}
