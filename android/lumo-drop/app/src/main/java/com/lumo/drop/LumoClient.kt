package com.lumo.drop

import android.os.Build
import java.io.IOException
import java.io.InputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.InetAddress
import java.net.NetworkInterface
import java.net.SocketTimeoutException
import java.net.URL
import java.nio.charset.StandardCharsets
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

data class DiscoveredPc(
    val host: String,
    val port: Int,
    val pcName: String,
    val latencyMs: Long,
    val viaUdp: Boolean,
    val pin: String? = null
)

class LumoHttpException(
    val statusCode: Int,
    message: String
) : IOException(message)

object LumoClient {

    fun friendlyDeviceName(): String {
        val manufacturer = Build.MANUFACTURER?.trim().orEmpty()
        val model = Build.MODEL?.trim().orEmpty()
        if (model.isEmpty()) return "Android Phone"
        return if (manufacturer.isNotEmpty() && !model.startsWith(manufacturer, ignoreCase = true)) {
            "${manufacturer.replaceFirstChar { it.uppercase() }} $model"
        } else {
            model
        }
    }

    /**
     * One-time pairing: `POST /api/pair?t=<session_pin>`
     * Sends `X-Device-Name: <percent-encoded model>` and plain UTF-8 device name body.
     */
    fun pair(info: QrPairingInfo, deviceName: String = friendlyDeviceName()): Result<PairedPc> =
        runCatching {
            val url = URL(Protocol.buildPairUrl(info.host, info.port, info.pin))
            val bodyBytes = deviceName.toByteArray(StandardCharsets.UTF_8)
            val conn = (url.openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                connectTimeout = 3500
                readTimeout = 4500
                doOutput = true
                useCaches = false
                setFixedLengthStreamingMode(bodyBytes.size)
                setRequestProperty(Protocol.HEADER_DEVICE_NAME, Protocol.percentEncode(deviceName))
                setRequestProperty("Content-Type", "text/plain; charset=utf-8")
            }
            try {
                conn.outputStream.use { os ->
                    os.write(bodyBytes)
                    os.flush()
                }
                val code = conn.responseCode
                val respBody = readResponseBody(conn, code)
                if (code !in 200..299) {
                    val hint = when (code) {
                        403, 401 -> "Pairing PIN expired or closed on PC. Reopen Phone Drop QR on Lumo."
                        else -> "Pairing failed (HTTP $code)"
                    }
                    throw LumoHttpException(code, hint)
                }
                val parsed = Protocol.parsePairingResponse(respBody)
                    ?: throw IOException("Invalid pairing response from PC")
                PairedPc(
                    pcId = parsed.pcId,
                    pcName = parsed.pcName,
                    token = parsed.token,
                    lastIp = info.host,
                    port = parsed.port,
                    udpPort = parsed.udpPort
                )
            } finally {
                conn.disconnect()
            }
        }

    /**
     * Fast authenticated ping: `GET /api/ping` with `X-Lumo-Token`.
     */
    fun ping(
        host: String,
        port: Int,
        token: String,
        expectedPcId: String? = null,
        connectTimeoutMs: Int = Protocol.CACHED_PING_CONNECT_TIMEOUT_MS,
        readTimeoutMs: Int = Protocol.CACHED_PING_READ_TIMEOUT_MS
    ): Result<DiscoveredPc> = runCatching {
        val startedNs = System.nanoTime()
        val url = URL(Protocol.buildPingUrl(host, port))
        val conn = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = connectTimeoutMs
            readTimeout = readTimeoutMs
            useCaches = false
            setRequestProperty(Protocol.HEADER_TOKEN, token)
        }
        try {
            val code = conn.responseCode
            val body = readResponseBody(conn, code)
            if (code !in 200..299) {
                throw LumoHttpException(
                    code,
                    if (code == 401 || code == 403) "PC unpaired or token revoked" else "HTTP $code"
                )
            }
            val parsed = Protocol.parsePingResponse(body)
                ?: throw IOException("Invalid ping response")
            if (!expectedPcId.isNullOrBlank() && parsed.pcId.isNotBlank() &&
                !parsed.pcId.equals(expectedPcId, ignoreCase = true)
            ) {
                throw IOException("Different PC responded at $host:$port")
            }
            val latencyMs = ((System.nanoTime() - startedNs) / 1_000_000L).coerceAtLeast(1L)
            DiscoveredPc(
                host = host,
                port = parsed.port,
                pcName = parsed.pcName,
                latencyMs = latencyMs,
                viaUdp = false
            )
        } finally {
            conn.disconnect()
        }
    }

    /**
     * Races cached `last_ip:port` `/api/ping` (150ms connect timeout) IN PARALLEL with
     * UDP broadcast + directed subnet broadcast discovery on `udpPort` (48322).
     * Returns whichever responds first!
     */
    fun discoverFast(pc: PairedPc): Result<DiscoveredPc> {
        val hasCachedIp = pc.lastIp.isNotBlank()
        val winner = AtomicReference<DiscoveredPc?>(null)
        val authError = AtomicReference<Throwable?>(null)
        val cancelled = AtomicBoolean(false)
        val done = CountDownLatch(1)
        val pendingCount = if (hasCachedIp) 2 else 1
        val allFinished = CountDownLatch(pendingCount)
        val pool = Executors.newFixedThreadPool(pendingCount)

        if (hasCachedIp) {
            pool.execute {
                try {
                    val res = ping(
                        host = pc.lastIp,
                        port = pc.port,
                        token = pc.token,
                        expectedPcId = pc.pcId,
                        connectTimeoutMs = Protocol.CACHED_PING_CONNECT_TIMEOUT_MS,
                        readTimeoutMs = Protocol.CACHED_PING_READ_TIMEOUT_MS
                    )
                    res.onSuccess { hit ->
                        if (winner.compareAndSet(null, hit)) {
                            cancelled.set(true)
                            done.countDown()
                        }
                    }.onFailure { err ->
                        if (err is LumoHttpException && (err.statusCode == 401 || err.statusCode == 403)) {
                            authError.compareAndSet(null, err)
                        }
                    }
                } finally {
                    allFinished.countDown()
                    if (allFinished.count == 0L) done.countDown()
                }
            }
        }

        pool.execute {
            try {
                val hit = discoverUdp(
                    pcId = pc.pcId,
                    udpPort = pc.udpPort,
                    cancelled = cancelled,
                    timeoutMs = Protocol.UDP_DISCOVERY_TIMEOUT_MS
                )
                if (hit != null && winner.compareAndSet(null, hit)) {
                    cancelled.set(true)
                    done.countDown()
                }
            } finally {
                allFinished.countDown()
                if (allFinished.count == 0L) done.countDown()
            }
        }

        return try {
            done.await(Protocol.UDP_DISCOVERY_TIMEOUT_MS + 250L, TimeUnit.MILLISECONDS)
            cancelled.set(true)
            val found = winner.get()
            when {
                found != null -> Result.success(found)
                authError.get() != null -> Result.failure(authError.get()!!)
                else -> Result.failure(
                    IOException("Could not reach ${pc.pcName}. Make sure Lumo is running on the same Wi-Fi.")
                )
            }
        } finally {
            pool.shutdownNow()
        }
    }

    /**
     * Zero-second-scan auto-pair discovery: broadcasts `LUMO_DISCOVER:*` to `255.255.255.255:48322`
     * and active non-loopback IPv4 subnet broadcasts. Returns the first PC that is actively
     * showing the pairing QR and includes a non-blank `session_pin`.
     */
    fun discoverPairingPc(
        udpPort: Int = Protocol.DEFAULT_UDP_PORT,
        timeoutMs: Long = 1200L
    ): DiscoveredPc? {
        val startedNs = System.nanoTime()
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        val payload = "${Protocol.DISCOVER_PREFIX}*".toByteArray(StandardCharsets.UTF_8)
        val targets = collectBroadcastTargets()

        return try {
            DatagramSocket().use { socket ->
                socket.broadcast = true
                socket.soTimeout = 150

                fun sendBurst() {
                    for (addr in targets) {
                        runCatching {
                            socket.send(DatagramPacket(payload, payload.size, addr, udpPort))
                        }
                    }
                }

                sendBurst()
                var lastResendMs = System.currentTimeMillis()
                val buf = ByteArray(1024)
                val reply = DatagramPacket(buf, buf.size)

                while (System.currentTimeMillis() < deadlineMs) {
                    val now = System.currentTimeMillis()
                    if (now - lastResendMs >= 320L) {
                        sendBurst()
                        lastResendMs = now
                    }
                    try {
                        socket.receive(reply)
                        val msg = String(reply.data, reply.offset, reply.length, StandardCharsets.UTF_8)
                        val senderIp = reply.address?.hostAddress.orEmpty()
                        val parsed = Protocol.parseUdpReply(
                            message = msg,
                            senderIp = senderIp,
                            expectedPcId = "",
                            expectPin = true
                        )
                        val pin = parsed?.pin
                        if (parsed != null && !pin.isNullOrBlank()) {
                            val latencyMs = ((System.nanoTime() - startedNs) / 1_000_000L).coerceAtLeast(1L)
                            return DiscoveredPc(
                                host = parsed.host,
                                port = parsed.port,
                                pcName = parsed.pcName,
                                latencyMs = latencyMs,
                                viaUdp = true,
                                pin = pin
                            )
                        }
                    } catch (_: SocketTimeoutException) {
                        // Continue listening until deadline
                    }
                }
                null
            }
        } catch (_: Exception) {
            null
        }
    }

    private fun discoverUdp(
        pcId: String,
        udpPort: Int,
        cancelled: AtomicBoolean,
        timeoutMs: Int
    ): DiscoveredPc? {
        val startedNs = System.nanoTime()
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        val payload = (Protocol.DISCOVER_PREFIX + pcId).toByteArray(StandardCharsets.UTF_8)
        val targets = collectBroadcastTargets()

        return try {
            DatagramSocket().use { socket ->
                socket.broadcast = true
                socket.soTimeout = 120

                fun sendBurst() {
                    for (addr in targets) {
                        if (cancelled.get()) return
                        runCatching {
                            socket.send(DatagramPacket(payload, payload.size, addr, udpPort))
                        }
                    }
                }

                sendBurst()
                var lastResendMs = System.currentTimeMillis()
                val buf = ByteArray(1024)
                val reply = DatagramPacket(buf, buf.size)

                while (!cancelled.get() && System.currentTimeMillis() < deadlineMs) {
                    val now = System.currentTimeMillis()
                    if (now - lastResendMs >= 220L) {
                        sendBurst()
                        lastResendMs = now
                    }
                    try {
                        socket.receive(reply)
                        val msg = String(reply.data, reply.offset, reply.length, StandardCharsets.UTF_8)
                        val senderIp = reply.address?.hostAddress.orEmpty()
                        val parsed = Protocol.parseUdpReply(msg, senderIp, pcId)
                        if (parsed != null) {
                            val latencyMs = ((System.nanoTime() - startedNs) / 1_000_000L).coerceAtLeast(1L)
                            return DiscoveredPc(
                                host = parsed.host,
                                port = parsed.port,
                                pcName = parsed.pcName,
                                latencyMs = latencyMs,
                                viaUdp = true
                            )
                        }
                    } catch (_: SocketTimeoutException) {
                        // Retry receive until deadline or cancelled
                    }
                }
                null
            }
        } catch (_: Exception) {
            null
        }
    }

    /**
     * Collects `255.255.255.255` AND directed subnet broadcast addresses on all active
     * non-loopback IPv4 interfaces (Wi-Fi, hotspot, USB tether).
     */
    private fun collectBroadcastTargets(): List<InetAddress> {
        val set = LinkedHashSet<InetAddress>()
        runCatching { set.add(InetAddress.getByName("255.255.255.255")) }
        runCatching {
            val interfaces = NetworkInterface.getNetworkInterfaces() ?: return@runCatching
            while (interfaces.hasMoreElements()) {
                val nif = interfaces.nextElement()
                if (!nif.isUp || nif.isLoopback) continue
                for (ia in nif.interfaceAddresses) {
                    if (ia.address !is Inet4Address) continue
                    ia.broadcast?.let { set.add(it) }
                }
            }
        }
        return set.toList()
    }

    /**
     * Streaming file upload: `PUT /api/upload?name=<percent-encoded-filename>`
     * Streams directly from `inputStream` in 64 KB chunks with zero full-file RAM buffering.
     */
    fun uploadStream(
        host: String,
        port: Int,
        token: String,
        filename: String,
        inputStream: InputStream,
        knownSizeBytes: Long,
        batchIndex: Int = 1,
        batchTotal: Int = 1,
        onProgress: (bytesSent: Long, totalBytes: Long, speedBytesPerSec: Long) -> Unit = { _, _, _ -> }
    ): Result<UploadResult> = runCatching {
        val safeName = Protocol.sanitizeFilename(filename)
        val url = URL(Protocol.buildUploadUrl(host, port, safeName))
        val conn = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = "PUT"
            connectTimeout = 4000
            readTimeout = 30000
            doOutput = true
            useCaches = false
            setRequestProperty(Protocol.HEADER_TOKEN, token)
            setRequestProperty("Content-Type", "application/octet-stream")
            Protocol.formatBatchHeader(batchIndex, batchTotal)?.let {
                setRequestProperty(Protocol.HEADER_BATCH, it)
            }
            if (knownSizeBytes >= 0L) {
                setFixedLengthStreamingMode(knownSizeBytes)
            } else {
                setChunkedStreamingMode(Protocol.UPLOAD_CHUNK_BYTES)
            }
        }

        try {
            val buffer = ByteArray(Protocol.UPLOAD_CHUNK_BYTES)
            var totalSent = 0L
            val startNs = System.nanoTime()
            var lastEmitMs = 0L
            var smoothedBps = 0L

            conn.outputStream.use { os ->
                while (true) {
                    val read = inputStream.read(buffer)
                    if (read == -1) break
                    if (read == 0) continue
                    os.write(buffer, 0, read)
                    totalSent += read

                    val elapsedMs = ((System.nanoTime() - startNs) / 1_000_000L).coerceAtLeast(1L)
                    if (elapsedMs - lastEmitMs >= 50L || (knownSizeBytes > 0L && totalSent >= knownSizeBytes)) {
                        val instantBps = (totalSent * 1000L) / elapsedMs
                        smoothedBps = if (smoothedBps == 0L) instantBps else ((smoothedBps * 3L) + instantBps) / 4L
                        onProgress(totalSent, knownSizeBytes, smoothedBps)
                        lastEmitMs = elapsedMs
                    }
                }
                os.flush()
            }

            val finalElapsedMs = ((System.nanoTime() - startNs) / 1_000_000L).coerceAtLeast(1L)
            val finalBps = (totalSent * 1000L) / finalElapsedMs
            onProgress(totalSent, if (knownSizeBytes >= 0L) knownSizeBytes else totalSent, finalBps)

            val code = conn.responseCode
            val body = readResponseBody(conn, code)
            if (code !in 200..299) {
                val hint = when (code) {
                    401, 403 -> "PC rejected token — try pairing again."
                    else -> "Upload failed (HTTP $code)"
                }
                throw LumoHttpException(code, hint)
            }
            Protocol.parseUploadResponse(body) ?: UploadResult(ok = true, name = safeName, size = totalSent)
        } finally {
            conn.disconnect()
        }
    }

    /**
     * Text / URL / clipboard beam: `POST /api/text` with UTF-8 body up to 256 KB.
     */
    fun sendText(
        host: String,
        port: Int,
        token: String,
        text: String
    ): Result<Unit> = runCatching {
        val bodyBytes = Protocol.truncateUtf8Bytes(text, Protocol.MAX_TEXT_BYTES)
        val url = URL(Protocol.buildTextUrl(host, port))
        val conn = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            connectTimeout = 3500
            readTimeout = 5000
            doOutput = true
            useCaches = false
            setFixedLengthStreamingMode(bodyBytes.size)
            setRequestProperty(Protocol.HEADER_TOKEN, token)
            setRequestProperty("Content-Type", "text/plain; charset=utf-8")
        }
        try {
            conn.outputStream.use { os ->
                os.write(bodyBytes)
                os.flush()
            }
            val code = conn.responseCode
            val body = readResponseBody(conn, code)
            if (code !in 200..299) {
                val hint = when (code) {
                    401, 403 -> "PC rejected token — try pairing again."
                    else -> "Send failed (HTTP $code)"
                }
                throw LumoHttpException(code, hint)
            }
            if (body.isNotBlank() && !Protocol.parseOkResponse(body)) {
                throw IOException("PC did not accept text")
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun readResponseBody(conn: HttpURLConnection, statusCode: Int): String {
        val stream = if (statusCode in 200..299) conn.inputStream else conn.errorStream
        return stream?.bufferedReader(StandardCharsets.UTF_8)?.use { it.readText() }.orEmpty()
    }
}
