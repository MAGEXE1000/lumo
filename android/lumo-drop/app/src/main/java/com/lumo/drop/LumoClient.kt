package com.lumo.drop

import android.os.Build
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.URL
import java.nio.charset.StandardCharsets
import java.util.Locale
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

class UnpairedException(
    message: String = "Unpaired on PC — Scan QR code to pair again"
) : IOException(message)

class LumoTransferCanceledException : IOException("Transfer canceled")

object LumoClient {

    private const val SOCKET_SEND_BUFFER_BYTES = 1024 * 1024
    private const val SOCKET_RECV_BUFFER_BYTES = 128 * 1024
    private const val PROGRESS_THROTTLE_MS = 60L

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
                if (Protocol.isUnpairedHttpResponse(code, body)) {
                    throw UnpairedException()
                }
                throw LumoHttpException(
                    code,
                    if (code == 403) "PC rejected request" else "HTTP $code"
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
     * Races cached `last_ip:port` `/api/ping` (100ms connect timeout) IN PARALLEL with
     * UDP broadcast + directed subnet broadcast discovery on `udpPort` (48322).
     *
     * Every UDP `LUMO_HERE` hit is strictly verified via authenticated `/api/ping` before
     * returning, so an unpaired/revoked token NEVER silently passes as Ready and immediately
     * surfaces `UnpairedException`.
     */
    fun discoverFast(pc: PairedPc): Result<DiscoveredPc> {
        val hasCachedIp = pc.lastIp.isNotBlank()
        val winner = AtomicReference<DiscoveredPc?>(null)
        val unpairedError = AtomicReference<UnpairedException?>(null)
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
                        when (err) {
                            is UnpairedException -> {
                                unpairedError.compareAndSet(null, err)
                                cancelled.set(true)
                                done.countDown()
                            }
                            is LumoHttpException -> {
                                if (err.statusCode == 403) {
                                    authError.compareAndSet(null, err)
                                }
                            }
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
                val udpHit = discoverUdp(
                    pcId = pc.pcId,
                    udpPort = pc.udpPort,
                    cancelled = cancelled,
                    timeoutMs = Protocol.UDP_DISCOVERY_TIMEOUT_MS
                )
                if (udpHit != null && !cancelled.get()) {
                    // Verify token via /api/ping before accepting UDP hit
                    val verified = ping(
                        host = udpHit.host,
                        port = udpHit.port,
                        token = pc.token,
                        expectedPcId = pc.pcId,
                        connectTimeoutMs = 250,
                        readTimeoutMs = 450
                    )
                    verified.onSuccess { pingHit ->
                        val combined = pingHit.copy(
                            latencyMs = (udpHit.latencyMs + pingHit.latencyMs).coerceAtLeast(1L),
                            viaUdp = true
                        )
                        if (winner.compareAndSet(null, combined)) {
                            cancelled.set(true)
                            done.countDown()
                        }
                    }.onFailure { err ->
                        when (err) {
                            is UnpairedException -> {
                                unpairedError.compareAndSet(null, err)
                                cancelled.set(true)
                                done.countDown()
                            }
                            is LumoHttpException -> {
                                if (err.statusCode == 403) {
                                    authError.compareAndSet(null, err)
                                }
                            }
                        }
                    }
                }
            } finally {
                allFinished.countDown()
                if (allFinished.count == 0L) done.countDown()
            }
        }

        return try {
            done.await(Protocol.UDP_DISCOVERY_TIMEOUT_MS + 450L, TimeUnit.MILLISECONDS)
            cancelled.set(true)
            val unpaired = unpairedError.get()
            val found = winner.get()
            when {
                unpaired != null -> Result.failure(unpaired)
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
                    if (now - lastResendMs >= Protocol.UDP_BURST_INTERVAL_MS) {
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
                    if (now - lastResendMs >= Protocol.UDP_BURST_INTERVAL_MS) {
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
     * Ultra-fast raw HTTP/1.1 streaming upload over `java.net.Socket`.
     * - `tcpNoDelay = true`, 1 MB send buffer, 128 KB receive buffer, 256 KB buffered output
     * - Supports both `Content-Length` (when size is known) and `Transfer-Encoding: chunked`
     * - Immediate abort (< 10 ms) when `cancelFlag` flips or the caller closes the registered socket
     * - Throttled progress updates (~60 ms) with smoothed throughput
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
        cancelFlag: AtomicBoolean = AtomicBoolean(false),
        onSocketOpen: (Socket?) -> Unit = {},
        onProgress: (bytesSent: Long, totalBytes: Long, speedBytesPerSec: Long) -> Unit = { _, _, _ -> }
    ): Result<UploadResult> = runCatching {
        if (cancelFlag.get()) throw LumoTransferCanceledException()

        val safeName = Protocol.sanitizeFilename(filename)
        val encodedName = Protocol.percentEncode(safeName)
        val hostHeader = if (host.contains(':') && !host.startsWith('[')) "[$host]:$port" else "$host:$port"
        val useChunked = knownSizeBytes < 0L

        val socket = Socket()
        try {
            socket.tcpNoDelay = true
            socket.sendBufferSize = SOCKET_SEND_BUFFER_BYTES
            socket.receiveBufferSize = SOCKET_RECV_BUFFER_BYTES
            socket.soTimeout = 30000
            onSocketOpen(socket)

            if (cancelFlag.get()) throw LumoTransferCanceledException()
            socket.connect(InetSocketAddress(host, port), 3500)
            if (cancelFlag.get()) throw LumoTransferCanceledException()

            val out = BufferedOutputStream(socket.getOutputStream(), Protocol.UPLOAD_CHUNK_BYTES)
            val headers = buildString(256) {
                append("PUT /api/upload?name=").append(encodedName).append(" HTTP/1.1\r\n")
                append("Host: ").append(hostHeader).append("\r\n")
                append(Protocol.HEADER_TOKEN).append(": ").append(token).append("\r\n")
                append("Content-Type: application/octet-stream\r\n")
                Protocol.formatBatchHeader(batchIndex, batchTotal)?.let { batch ->
                    append(Protocol.HEADER_BATCH).append(": ").append(batch).append("\r\n")
                }
                if (useChunked) {
                    append("Transfer-Encoding: chunked\r\n")
                } else {
                    append("Content-Length: ").append(knownSizeBytes).append("\r\n")
                }
                append("Connection: close\r\n\r\n")
            }
            out.write(headers.toByteArray(StandardCharsets.US_ASCII))

            val buffer = ByteArray(Protocol.UPLOAD_CHUNK_BYTES)
            val crlf = "\r\n".toByteArray(StandardCharsets.US_ASCII)
            var totalSent = 0L
            val startNs = System.nanoTime()
            var lastEmitMs = 0L
            var smoothedBps = 0L

            while (true) {
                if (cancelFlag.get()) throw LumoTransferCanceledException()
                val read = inputStream.read(buffer)
                if (read == -1) break
                if (read == 0) continue

                if (useChunked) {
                    val chunkHeader = (read.toString(16) + "\r\n").toByteArray(StandardCharsets.US_ASCII)
                    out.write(chunkHeader)
                    out.write(buffer, 0, read)
                    out.write(crlf)
                } else {
                    out.write(buffer, 0, read)
                }
                totalSent += read

                val elapsedMs = ((System.nanoTime() - startNs) / 1_000_000L).coerceAtLeast(1L)
                if (elapsedMs - lastEmitMs >= PROGRESS_THROTTLE_MS ||
                    (!useChunked && knownSizeBytes > 0L && totalSent >= knownSizeBytes)
                ) {
                    val instantBps = (totalSent * 1000L) / elapsedMs
                    smoothedBps = if (smoothedBps == 0L) instantBps else ((smoothedBps * 3L) + instantBps) / 4L
                    onProgress(totalSent, knownSizeBytes, smoothedBps)
                    lastEmitMs = elapsedMs
                }
            }

            if (cancelFlag.get()) throw LumoTransferCanceledException()

            if (useChunked) {
                out.write("0\r\n\r\n".toByteArray(StandardCharsets.US_ASCII))
            }
            out.flush()

            val finalElapsedMs = ((System.nanoTime() - startNs) / 1_000_000L).coerceAtLeast(1L)
            val finalBps = (totalSent * 1000L) / finalElapsedMs
            onProgress(totalSent, if (useChunked) totalSent else knownSizeBytes, finalBps)

            val (code, body) = readRawHttpResponse(socket.getInputStream())
            if (cancelFlag.get()) throw LumoTransferCanceledException()
            if (code !in 200..299) {
                if (Protocol.isUnpairedHttpResponse(code, body)) {
                    throw UnpairedException()
                }
                val hint = when (code) {
                    403 -> "PC rejected token — try pairing again."
                    else -> "Upload failed (HTTP $code)"
                }
                throw LumoHttpException(code, hint)
            }
            Protocol.parseUploadResponse(body) ?: UploadResult(ok = true, name = safeName, size = totalSent)
        } catch (e: IOException) {
            if (cancelFlag.get()) throw LumoTransferCanceledException()
            throw e
        } finally {
            onSocketOpen(null)
            runCatching { socket.close() }
        }
    }

    private fun readRawHttpResponse(rawIn: InputStream): Pair<Int, String> {
        val inp = BufferedInputStream(rawIn, 8192)
        val headerBuf = ByteArrayOutputStream(512)
        var state = 0
        while (true) {
            val b = inp.read()
            if (b == -1) break
            headerBuf.write(b)
            state = when {
                state == 0 && b == '\r'.code -> 1
                state == 1 && b == '\n'.code -> 2
                state == 2 && b == '\r'.code -> 3
                state == 3 && b == '\n'.code -> 4
                b == '\r'.code -> 1
                else -> 0
            }
            if (state == 4) break
            if (headerBuf.size() > 32 * 1024) throw IOException("Response header too large")
        }

        val headerText = headerBuf.toString(StandardCharsets.US_ASCII.name())
        val lines = headerText.split("\r\n")
        val statusLine = lines.firstOrNull().orEmpty()
        val code = statusLine.split(' ').getOrNull(1)?.toIntOrNull()
            ?: throw IOException("Invalid response from PC")

        var contentLength: Int? = null
        var isChunked = false
        for (i in 1 until lines.size) {
            val line = lines[i]
            val colon = line.indexOf(':')
            if (colon <= 0) continue
            val key = line.substring(0, colon).trim().lowercase(Locale.US)
            val value = line.substring(colon + 1).trim()
            if (key == "content-length") {
                contentLength = value.toIntOrNull()
            } else if (key == "transfer-encoding" && value.contains("chunked", ignoreCase = true)) {
                isChunked = true
            }
        }

        val bodyBytes = when {
            isChunked -> readChunkedBody(inp)
            contentLength != null -> readFixedBody(inp, contentLength.coerceIn(0, 1024 * 1024))
            else -> inp.readBytes()
        }
        return code to String(bodyBytes, StandardCharsets.UTF_8)
    }

    private fun readFixedBody(inp: InputStream, length: Int): ByteArray {
        val out = ByteArray(length)
        var offset = 0
        while (offset < length) {
            val n = inp.read(out, offset, length - offset)
            if (n == -1) break
            offset += n
        }
        return if (offset == length) out else out.copyOf(offset)
    }

    private fun readChunkedBody(inp: InputStream): ByteArray {
        val out = ByteArrayOutputStream()
        val lineBuf = ByteArrayOutputStream()
        while (true) {
            lineBuf.reset()
            while (true) {
                val b = inp.read()
                if (b == -1 || b == '\n'.code) break
                if (b != '\r'.code) lineBuf.write(b)
            }
            val sizeToken = lineBuf.toString(StandardCharsets.US_ASCII.name()).trim().substringBefore(';')
            val chunkSize = sizeToken.toIntOrNull(16) ?: break
            if (chunkSize <= 0) break
            out.write(readFixedBody(inp, chunkSize))
            // Consume trailing CRLF
            val r = inp.read()
            if (r == '\r'.code) inp.read()
        }
        return out.toByteArray()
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
                if (Protocol.isUnpairedHttpResponse(code, body)) {
                    throw UnpairedException()
                }
                val hint = when (code) {
                    403 -> "PC rejected token — try pairing again."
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
