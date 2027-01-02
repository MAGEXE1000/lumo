package com.lumo.drop

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.res.AssetFileDescriptor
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
import java.io.FileInputStream
import java.io.IOException
import java.io.InputStream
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

private sealed interface QueuedItem {
    data class FileItem(
        val uri: Uri,
        val name: String,
        val size: Long,
        var afd: AssetFileDescriptor?
    ) : QueuedItem {
        fun closeQuietly() {
            afd?.let { runCatching { it.close() } }
            afd = null
        }
    }

    data class TextItem(val value: String) : QueuedItem
}

/**
 * Bounded, non-closing wrapper around a retained `AssetFileDescriptor`'s `FileDescriptor`.
 * Keeps the underlying descriptor open so a transient IO reset can rewind & retry once cleanly;
 * the caller closes the `AssetFileDescriptor` explicitly once the item finishes or cancels.
 */
private class RetainedAfdInputStream(
    private val afd: AssetFileDescriptor
) : InputStream() {
    private val fis = FileInputStream(afd.fileDescriptor)
    private val declaredLen: Long = afd.declaredLength
    private var remaining: Long = if (declaredLen >= 0L) declaredLen else Long.MAX_VALUE

    init {
        if (afd.startOffset > 0L) {
            runCatching { fis.channel.position(afd.startOffset) }
        } else {
            runCatching { fis.channel.position(0L) }
        }
    }

    override fun read(): Int {
        if (remaining <= 0L) return -1
        val b = fis.read()
        if (b >= 0 && declaredLen >= 0L) remaining -= 1L
        return b
    }

    override fun read(b: ByteArray, off: Int, len: Int): Int {
        if (remaining <= 0L) return -1
        val toRead = if (declaredLen >= 0L) minOf(len.toLong(), remaining).toInt() else len
        if (toRead <= 0) return -1
        val n = fis.read(b, off, toRead)
        if (n > 0 && declaredLen >= 0L) remaining -= n.toLong()
        return n
    }

    override fun close() {
        // Intentionally do NOT close fis/afd here — TransferManager closes afd once finished.
    }
}

object TransferManager {
    private const val IN_FLIGHT_CAP = 0.98f

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val _state = MutableStateFlow(TransferUiState())
    val state: StateFlow<TransferUiState> = _state.asStateFlow()

    private val queueLock = Any()
    private val activeQueue = ArrayDeque<QueuedItem>()
    private var totalQueuedCount = 0
    private var totalQueuedKnownBytes = 0L
    private var allQueuedSizesKnown = true

    private val cancelFlag = AtomicBoolean(false)
    private val activeSocket = AtomicReference<Socket?>(null)
    private var activeJob: Job? = null
    private var lastPayload: SharePayload? = null
    private var sequence = 0L

    fun hasActiveOrRecent(): Boolean {
        val s = _state.value
        return s.id > 0L && (s.isActive || s.isSuccess || s.isError || s.isCanceled || s.isUnpaired || s.needsPairing)
    }

    /**
     * Starts a transfer, OR appends new items directly to the active transfer queue if one is
     * already running (never cancels an in-flight transfer!).
     * Opens & retains `AssetFileDescriptor` handles upfront BEFORE `ShareReceiverActivity` can
     * background/finish so multi-file batches NEVER lose transient URI read permissions.
     */
    fun start(context: Context, payload: SharePayload) {
        val appCtx = context.applicationContext

        if (payload is SharePayload.Empty) {
            if (_state.value.isActive) return
            cancelActiveInternal()
            lastPayload = payload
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
            lastPayload = payload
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

        // Retain file descriptors immediately using caller context (while URI grants are alive!)
        val items = prepareItemsUpfront(context, payload)

        // If a transfer is already running, append cleanly instead of canceling!
        synchronized(queueLock) {
            if (_state.value.isActive && activeJob?.isActive == true && !cancelFlag.get()) {
                for (item in items) {
                    activeQueue.addLast(item)
                    totalQueuedCount += 1
                    if (item is QueuedItem.FileItem) {
                        if (item.size >= 0L && allQueuedSizesKnown) {
                            totalQueuedKnownBytes += item.size
                        } else {
                            allQueuedSizesKnown = false
                        }
                    } else {
                        allQueuedSizesKnown = false
                    }
                }
                lastPayload = mergePayloads(lastPayload, payload)
                return
            }
        }

        // Fresh transfer run
        cancelActiveInternal()
        cancelFlag.set(false)
        lastPayload = payload
        val transferId = ++sequence

        var firstFileName: String? = null
        synchronized(queueLock) {
            drainAndCloseQueueLocked()
            totalQueuedCount = items.size
            totalQueuedKnownBytes = 0L
            allQueuedSizesKnown = true
            for (item in items) {
                activeQueue.addLast(item)
                if (item is QueuedItem.FileItem) {
                    if (firstFileName == null) firstFileName = item.name
                    if (item.size >= 0L && allQueuedSizesKnown) {
                        totalQueuedKnownBytes += item.size
                    } else {
                        allQueuedSizesKnown = false
                    }
                } else {
                    allQueuedSizesKnown = false
                }
            }
        }

        val initialTitle = when (payload) {
            is SharePayload.Files -> if (items.size == 1) (firstFileName ?: "Preparing file…") else "Preparing ${items.size} files…"
            is SharePayload.Text -> "Sending text…"
            is SharePayload.Empty -> ""
        }
        _state.value = TransferUiState(
            pcName = pc.pcName,
            title = initialTitle,
            subtitle = "Finding ${pc.pcName}…",
            batchLabel = if (items.size > 1) "1/${items.size}" else null,
            indeterminate = true,
            isActive = true,
            canRetry = true,
            id = transferId
        )

        startForegroundServiceSafe(appCtx)

        activeJob = scope.launch {
            runTransferQueue(appCtx, pc, transferId)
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
        synchronized(queueLock) {
            drainAndCloseQueueLocked()
        }
    }

    private fun drainAndCloseQueueLocked() {
        while (activeQueue.isNotEmpty()) {
            val item = activeQueue.removeFirst()
            if (item is QueuedItem.FileItem) item.closeQuietly()
        }
        totalQueuedCount = 0
        totalQueuedKnownBytes = 0L
        allQueuedSizesKnown = true
    }

    private fun startForegroundServiceSafe(context: Context) {
        runCatching {
            val intent = Intent(context, TransferForegroundService::class.java)
            ContextCompat.startForegroundService(context, intent)
        }
    }

    private fun mergePayloads(existing: SharePayload?, incoming: SharePayload): SharePayload {
        if (existing is SharePayload.Files && incoming is SharePayload.Files) {
            return SharePayload.Files(existing.uris + incoming.uris)
        }
        return incoming
    }

    private fun prepareItemsUpfront(context: Context, payload: SharePayload): List<QueuedItem> =
        when (payload) {
            is SharePayload.Text -> listOf(QueuedItem.TextItem(payload.value))
            is SharePayload.Files -> {
                val resolver = context.contentResolver
                payload.uris.map { uri -> openQueuedFile(resolver, uri) }
            }
            is SharePayload.Empty -> emptyList()
        }

    private fun openQueuedFile(resolver: ContentResolver, uri: Uri): QueuedItem.FileItem {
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
        val afd = runCatching { resolver.openAssetFileDescriptor(uri, "r") }.getOrNull()
        if (size < 0L && afd != null && afd.length >= 0L) {
            size = afd.length
        }
        val fallback = uri.lastPathSegment?.substringAfterLast('/') ?: "file.bin"
        return QueuedItem.FileItem(
            uri = uri,
            name = Protocol.sanitizeFilename(name ?: fallback),
            size = size,
            afd = afd
        )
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

    private suspend fun runTransferQueue(
        context: Context,
        pc: PairedPc,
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

            val resolver = context.contentResolver
            var completedItems = 0
            var completedBytes = 0L
            var lastSingleLabel = ""

            while (true) {
                if (cancelFlag.get()) throw LumoTransferCanceledException()

                val nextItem: QueuedItem?
                val snapTotalCount: Int
                val snapKnownSum: Long
                synchronized(queueLock) {
                    nextItem = if (activeQueue.isNotEmpty()) activeQueue.removeFirst() else null
                    snapTotalCount = totalQueuedCount
                    snapKnownSum = if (allQueuedSizesKnown && totalQueuedKnownBytes > 0L) totalQueuedKnownBytes else -1L
                }
                if (nextItem == null) break

                val indexOneBased = completedItems + 1
                val batchLabel = Protocol.formatBatchHeader(indexOneBased, snapTotalCount)

                when (nextItem) {
                    is QueuedItem.TextItem -> {
                        val preview = nextItem.value.trim().replace('\n', ' ').take(48)
                        lastSingleLabel = preview
                        _state.value = _state.value.copy(
                            pcName = target.pcName,
                            title = "Sending to ${target.pcName}",
                            subtitle = preview,
                            batchLabel = batchLabel,
                            indeterminate = true,
                            isActive = true
                        )

                        var res = LumoClient.sendText(target.host, target.port, pc.token, nextItem.value)
                        if (res.isFailure && !cancelFlag.get() && isTransientRetryable(res.exceptionOrNull())) {
                            val refreshedRes = LumoClient.discoverFast(pc.copy(lastIp = ""))
                            val refreshedErr = refreshedRes.exceptionOrNull()
                            if (refreshedErr is UnpairedException) {
                                handleUnpaired(context, pc.pcName, transferId)
                                return
                            }
                            refreshedRes.getOrNull()?.let { refreshed ->
                                target = refreshed
                                PrefsStore.updateEndpoint(context, target.host, target.port, target.pcName)
                            }
                            res = LumoClient.sendText(target.host, target.port, pc.token, nextItem.value)
                        }

                        res.onFailure { err ->
                            if (err is UnpairedException) {
                                handleUnpaired(context, target.pcName, transferId)
                                return
                            }
                            _state.value = _state.value.copy(
                                title = "Send failed",
                                subtitle = err.message ?: "Try again.",
                                speedLabel = null,
                                etaLabel = null,
                                indeterminate = false,
                                isActive = false,
                                isError = true,
                                canRetry = true
                            )
                            return
                        }
                        completedItems += 1
                    }

                    is QueuedItem.FileItem -> {
                        lastSingleLabel = nextItem.name
                        try {
                            val initialFrac = if (snapKnownSum > 0L) {
                                (completedBytes.toFloat() / snapKnownSum.toFloat()).coerceIn(0f, IN_FLIGHT_CAP)
                            } else 0f

                            _state.value = _state.value.copy(
                                pcName = target.pcName,
                                title = nextItem.name,
                                subtitle = if (nextItem.size >= 0L) Protocol.formatBytes(nextItem.size) else "Streaming…",
                                batchLabel = batchLabel,
                                indeterminate = nextItem.size < 0L && snapKnownSum < 0L,
                                progress = initialFrac,
                                percentLabel = if (snapKnownSum > 0L) {
                                    "${(initialFrac * 100f).toInt().coerceIn(0, 98)}%"
                                } else null,
                                isActive = true,
                                totalBytes = if (snapKnownSum > 0L) snapKnownSum else nextItem.size
                            )

                            var uploadRes = attemptFileUpload(
                                resolver = resolver,
                                item = nextItem,
                                target = target,
                                token = pc.token,
                                indexZeroBased = completedItems,
                                totalCount = snapTotalCount,
                                knownSum = snapKnownSum,
                                completedBytes = completedBytes,
                                forceReopenUri = false
                            )

                            // Auto-retry once on ANY transient socket/IO reset (rediscovering PC if needed)
                            if (uploadRes.isFailure && !cancelFlag.get() && isTransientRetryable(uploadRes.exceptionOrNull())) {
                                val refreshedRes = LumoClient.discoverFast(pc.copy(lastIp = ""))
                                val refreshedErr = refreshedRes.exceptionOrNull()
                                if (refreshedErr is UnpairedException) {
                                    handleUnpaired(context, pc.pcName, transferId)
                                    return
                                }
                                refreshedRes.getOrNull()?.let { refreshed ->
                                    target = refreshed
                                    PrefsStore.updateEndpoint(context, target.host, target.port, target.pcName)
                                }
                                uploadRes = attemptFileUpload(
                                    resolver = resolver,
                                    item = nextItem,
                                    target = target,
                                    token = pc.token,
                                    indexZeroBased = completedItems,
                                    totalCount = snapTotalCount,
                                    knownSum = snapKnownSum,
                                    completedBytes = completedBytes,
                                    forceReopenUri = false
                                )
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

                            completedItems += 1
                            completedBytes += if (nextItem.size >= 0L) nextItem.size else uploaded.size
                        } finally {
                            nextItem.closeQuietly()
                        }
                    }
                }
            }

            // All queued items completed and acknowledged with 200 OK!
            val summaryTitle = if (completedItems <= 1) {
                "Sent to ${target.pcName}"
            } else {
                "Sent $completedItems files to ${target.pcName}"
            }
            val summarySubtitle = if (completedItems <= 1) {
                lastSingleLabel
            } else {
                Protocol.formatBytes(completedBytes)
            }
            _state.value = TransferUiState(
                pcName = target.pcName,
                title = summaryTitle,
                subtitle = summarySubtitle,
                batchLabel = if (completedItems > 1) "$completedItems/$completedItems" else null,
                progress = 1f,
                percentLabel = "100%",
                indeterminate = false,
                isActive = false,
                isSuccess = true,
                bytesSent = completedBytes,
                totalBytes = completedBytes,
                id = transferId
            )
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
            synchronized(queueLock) {
                drainAndCloseQueueLocked()
            }
            if (_state.value.id == transferId) {
                activeJob = null
            }
        }
    }

    private fun openStreamForItem(
        resolver: ContentResolver,
        item: QueuedItem.FileItem,
        forceReopenUri: Boolean
    ): InputStream? {
        if (!forceReopenUri) {
            val retained = item.afd
            if (retained != null) {
                val wrapped = runCatching { RetainedAfdInputStream(retained) }.getOrNull()
                if (wrapped != null) return wrapped
            }
        }
        return runCatching { resolver.openInputStream(item.uri) }.getOrNull()
    }

    private fun attemptFileUpload(
        resolver: ContentResolver,
        item: QueuedItem.FileItem,
        target: DiscoveredPc,
        token: String,
        indexZeroBased: Int,
        totalCount: Int,
        knownSum: Long,
        completedBytes: Long,
        forceReopenUri: Boolean
    ): Result<UploadResult> {
        val input = openStreamForItem(resolver, item, forceReopenUri)
            ?: return Result.failure(IOException("Couldn't open ${item.name}"))
        return input.use { stream ->
            LumoClient.uploadStream(
                host = target.host,
                port = target.port,
                token = token,
                filename = item.name,
                inputStream = stream,
                knownSizeBytes = item.size,
                batchIndex = indexZeroBased + 1,
                batchTotal = totalCount,
                batchBytesBefore = completedBytes,
                batchBytesTotal = knownSum,
                cancelFlag = cancelFlag,
                onSocketOpen = { sock -> activeSocket.set(sock) }
            ) { sent, total, bps ->
                if (cancelFlag.get()) return@uploadStream

                val liveTotalCount: Int
                val liveKnownSum: Long
                synchronized(queueLock) {
                    liveTotalCount = totalQueuedCount.coerceAtLeast(totalCount)
                    liveKnownSum = if (allQueuedSizesKnown && totalQueuedKnownBytes > 0L) {
                        totalQueuedKnownBytes
                    } else {
                        knownSum
                    }
                }

                val overallSent = completedBytes + sent
                val rawFrac = when {
                    liveKnownSum > 0L -> (overallSent.toFloat() / liveKnownSum.toFloat())
                    total > 0L -> (indexZeroBased.toFloat() + (sent.toFloat() / total.toFloat())) / liveTotalCount.toFloat()
                    else -> 0f
                }
                // Cap in-flight progress strictly at 0.98f (98%) until 200 OK returns from PC
                val cappedFrac = rawFrac.coerceIn(0f, IN_FLIGHT_CAP)

                val pctText = if (liveKnownSum > 0L || total > 0L) {
                    "${(cappedFrac * 100f).toInt().coerceIn(0, 98)}%"
                } else null

                val etaText = if (liveKnownSum > 0L && bps > 1024L && overallSent < liveKnownSum) {
                    formatEta((liveKnownSum - overallSent) / bps)
                } else if (total > 0L && bps > 1024L && sent < total) {
                    formatEta((total - sent) / bps)
                } else null

                _state.value = _state.value.copy(
                    batchLabel = Protocol.formatBatchHeader(indexZeroBased + 1, liveTotalCount),
                    progress = cappedFrac,
                    indeterminate = total <= 0L && liveKnownSum <= 0L,
                    percentLabel = pctText,
                    speedLabel = if (bps > 0L) Protocol.formatSpeed(bps) else null,
                    etaLabel = etaText,
                    bytesSent = overallSent,
                    totalBytes = if (liveKnownSum > 0L) liveKnownSum else total,
                    subtitle = if (total > 0L) {
                        "${Protocol.formatBytes(sent.coerceAtMost(total))} / ${Protocol.formatBytes(total)}"
                    } else {
                        "${Protocol.formatBytes(sent)} sent"
                    }
                )
            }
        }
    }

    private fun isTransientRetryable(err: Throwable?): Boolean {
        if (err == null) return false
        if (err is UnpairedException || err is LumoHttpException || err is LumoTransferCanceledException) {
            return false
        }
        return err is IOException
    }

    private fun formatEta(seconds: Long): String {
        val s = seconds.coerceAtLeast(1L)
        return when {
            s < 60L -> "${s}s left"
            s < 3600L -> String.format(Locale.US, "%dm %02ds left", s / 60L, s % 60L)
            else -> String.format(Locale.US, "%dh %dm left", s / 3600L, (s % 3600L) / 60L)
        }
    }
}
