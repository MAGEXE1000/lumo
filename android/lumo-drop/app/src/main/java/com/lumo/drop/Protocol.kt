package com.lumo.drop

import java.io.ByteArrayOutputStream
import java.nio.charset.StandardCharsets
import java.util.Locale

data class QrPairingInfo(
    val host: String,
    val port: Int,
    val pin: String
)

data class PairingResult(
    val ok: Boolean,
    val pcId: String,
    val pcName: String,
    val token: String,
    val port: Int,
    val udpPort: Int,
    val apkVersionCode: Int? = null,
    val apkVersionName: String? = null,
    val apkPath: String? = null
)

data class PingResult(
    val ok: Boolean,
    val pcId: String,
    val pcName: String,
    val port: Int,
    val apkVersionCode: Int? = null,
    val apkVersionName: String? = null,
    val apkPath: String? = null
)

data class UdpDiscoveryReply(
    val host: String,
    val pcId: String,
    val port: Int,
    val pcName: String,
    val pin: String? = null
)

data class UploadResult(
    val ok: Boolean,
    val name: String,
    val size: Long
)

object Protocol {
    const val DEFAULT_TCP_PORT = 48321
    const val DEFAULT_UDP_PORT = 48322
    const val UPLOAD_CHUNK_BYTES = 128 * 1024
    const val MAX_TEXT_BYTES = 256 * 1024
    const val CACHED_PING_CONNECT_TIMEOUT_MS = 100
    const val CACHED_PING_READ_TIMEOUT_MS = 220
    const val UDP_DISCOVERY_TIMEOUT_MS = 1000
    const val UDP_BURST_INTERVAL_MS = 140L
    const val AUTO_DISMISS_MS = 1550L
    const val HEADER_DEVICE_NAME = "X-Device-Name"
    const val HEADER_TOKEN = "X-Lumo-Token"
    const val HEADER_BATCH = "X-Lumo-Batch"
    const val HEADER_SIZE = "X-Lumo-Size"
    const val HEADER_BATCH_BYTES = "X-Lumo-Batch-Bytes"
    const val DISCOVER_PREFIX = "LUMO_DISCOVER:"
    const val HERE_PREFIX = "LUMO_HERE:"

    /**
     * Parses `http://<lan_ip>:<tcp_port>/?t=<session_pin>` (also accepts missing port,
     * missing trailing slash, extra query parameters, IPv6 literals `[::1]`, and https).
     */
    fun parseQrUrl(raw: String): QrPairingInfo? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null

        val schemeSep = trimmed.indexOf("://")
        if (schemeSep <= 0) return null
        val scheme = trimmed.substring(0, schemeSep).lowercase(Locale.US)
        if (scheme != "http" && scheme != "https") return null

        val afterScheme = trimmed.substring(schemeSep + 3)
        val fragmentIdx = afterScheme.indexOf('#')
        val withoutFragment = if (fragmentIdx >= 0) afterScheme.substring(0, fragmentIdx) else afterScheme

        val queryIdx = withoutFragment.indexOf('?')
        val authorityAndPath = if (queryIdx >= 0) withoutFragment.substring(0, queryIdx) else withoutFragment
        val query = if (queryIdx >= 0) withoutFragment.substring(queryIdx + 1) else ""
        if (query.isEmpty()) return null

        val slashIdx = authorityAndPath.indexOf('/')
        val authority = if (slashIdx >= 0) authorityAndPath.substring(0, slashIdx) else authorityAndPath
        if (authority.isEmpty() || authority.contains('@')) return null

        val host: String
        val port: Int
        if (authority.startsWith('[')) {
            val closeBracket = authority.indexOf(']')
            if (closeBracket <= 1) return null
            host = authority.substring(1, closeBracket)
            val rest = authority.substring(closeBracket + 1)
            port = if (rest.isEmpty()) {
                DEFAULT_TCP_PORT
            } else if (rest.startsWith(':')) {
                rest.substring(1).toIntOrNull()?.takeIf { it in 1..65535 } ?: return null
            } else {
                return null
            }
        } else {
            val colonIdx = authority.lastIndexOf(':')
            if (colonIdx >= 0) {
                host = authority.substring(0, colonIdx)
                port = authority.substring(colonIdx + 1).toIntOrNull()?.takeIf { it in 1..65535 } ?: return null
            } else {
                host = authority
                port = DEFAULT_TCP_PORT
            }
        }

        if (host.isBlank() || host.any { it.isWhitespace() }) return null

        val pin = query.split('&')
            .asSequence()
            .mapNotNull { pair ->
                val eq = pair.indexOf('=')
                if (eq <= 0) return@mapNotNull null
                val k = pair.substring(0, eq)
                if (k == "t") percentDecode(pair.substring(eq + 1)) else null
            }
            .firstOrNull()
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: return null

        return QrPairingInfo(host = host, port = port, pin = pin)
    }

    /**
     * Parses manual entry fields: `ipPort` (e.g. `192.168.1.42` or `192.168.1.42:48321`) and `pin`.
     */
    fun parseManualEndpoint(ipPort: String, pin: String): QrPairingInfo? {
        val cleanPin = pin.trim()
        if (cleanPin.isEmpty()) return null
        val raw = ipPort.trim()
            .removePrefix("http://")
            .removePrefix("https://")
            .substringBefore('/')
            .substringBefore('?')
        if (raw.isEmpty()) return null
        return parseQrUrl("http://$raw/?t=${percentEncode(cleanPin)}")
    }

    /**
     * Parses a deep link `lumodrop://pair?host=<ip>&port=<port>&t=<pin>`.
     * Pure Kotlin so JVM unit tests run without `android.net.Uri`.
     */
    fun parsePairDeepLink(raw: String): QrPairingInfo? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null

        val schemeSep = trimmed.indexOf("://")
        if (schemeSep <= 0) return null
        val scheme = trimmed.substring(0, schemeSep).lowercase(Locale.US)
        if (scheme != "lumodrop") return null

        val afterScheme = trimmed.substring(schemeSep + 3)
        val withoutFragment = afterScheme.substringBefore('#')
        val queryIdx = withoutFragment.indexOf('?')
        if (queryIdx < 0) return null

        val authorityAndPath = withoutFragment.substring(0, queryIdx)
        val hostPart = authorityAndPath.substringBefore('/').lowercase(Locale.US)
        if (hostPart != "pair") return null

        val query = withoutFragment.substring(queryIdx + 1)
        if (query.isEmpty()) return null

        var targetHost: String? = null
        var targetPort: Int = DEFAULT_TCP_PORT
        var hasExplicitPort = false
        var targetPin: String? = null

        for (pair in query.split('&')) {
            val eq = pair.indexOf('=')
            if (eq <= 0) continue
            val key = pair.substring(0, eq).lowercase(Locale.US)
            val value = percentDecode(pair.substring(eq + 1)).trim()
            when (key) {
                "host" -> targetHost = value.takeIf { it.isNotEmpty() && it.none(Char::isWhitespace) }
                "port" -> {
                    if (value.isNotEmpty()) {
                        hasExplicitPort = true
                        targetPort = value.toIntOrNull()?.takeIf { it in 1..65535 } ?: return null
                    }
                }
                "t" -> targetPin = value.takeIf { it.isNotEmpty() }
            }
        }

        val host = targetHost ?: return null
        val pin = targetPin ?: return null
        if (hasExplicitPort && targetPort !in 1..65535) return null

        return QrPairingInfo(host = host, port = targetPort, pin = pin)
    }

    /**
     * Parses UDP discovery replies:
     * - 4-field (paired `LUMO_DISCOVER:<pc_id>`): `LUMO_HERE:<pc_id>:<tcp_port>:<pc_name>`
     * - 5-field (pairing `LUMO_DISCOVER:*` when `expectPin = true`):
     *   `LUMO_HERE:<pc_id>:<tcp_port>:<pc_name>:<session_pin>`
     */
    fun parseUdpReply(
        message: String,
        senderIp: String,
        expectedPcId: String,
        expectPin: Boolean = false
    ): UdpDiscoveryReply? {
        val trimmed = message.trim()
        if (!trimmed.startsWith(HERE_PREFIX)) return null
        val ip = senderIp.trim().removePrefix("/")
        if (ip.isEmpty()) return null

        val parts = trimmed.removePrefix(HERE_PREFIX).split(':', limit = if (expectPin) 4 else 3)
        if (parts.size < 2) return null

        val pcId = parts[0].trim()
        if (pcId.isEmpty()) return null
        if (expectedPcId.isNotBlank() && !pcId.equals(expectedPcId, ignoreCase = true)) {
            return null
        }

        val port = parts[1].trim().toIntOrNull()?.takeIf { it in 1..65535 } ?: return null
        val pcName = parts.getOrNull(2)?.trim()?.takeIf { it.isNotEmpty() } ?: "Lumo PC"
        val pin = if (expectPin && parts.size >= 4) {
            parts[3].trim().takeIf { it.isNotEmpty() }
        } else {
            null
        }

        return UdpDiscoveryReply(
            host = ip,
            pcId = pcId,
            port = port,
            pcName = pcName,
            pin = pin
        )
    }

    /**
     * Sanitizes any incoming display name into a safe cross-platform filename.
     * Strips path segments, control characters, and Windows-reserved characters while
     * keeping extensions intact and limiting length to 120 characters.
     */
    fun sanitizeFilename(raw: String?): String {
        if (raw.isNullOrBlank()) return "file.bin"

        var base = raw.trim()
            .substringAfterLast('/')
            .substringAfterLast('\\')
            .replace(Regex("[\\u0000-\\u001F\\u007F]"), "")
            .replace(Regex("[<>:\"/\\\\|?*]"), "_")
            .replace(Regex("\\s+"), " ")
            .trim(' ', '.')

        if (base.isEmpty() || base == "." || base == "..") {
            return "file.bin"
        }

        // Prevent Windows reserved device names like CON, PRN, NUL, COM1
        val dotIdx = base.lastIndexOf('.')
        val stem = if (dotIdx > 0) base.substring(0, dotIdx) else base
        val ext = if (dotIdx > 0) base.substring(dotIdx) else ""
        val reserved = setOf(
            "CON", "PRN", "AUX", "NUL",
            "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
            "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"
        )
        val safeStem = if (stem.uppercase(Locale.US) in reserved) "_$stem" else stem
        base = safeStem + ext

        val maxLen = 120
        if (base.length > maxLen) {
            val safeExt = if (ext.length in 1..16) ext else ""
            val takeStem = (maxLen - safeExt.length).coerceAtLeast(1)
            base = safeStem.take(takeStem).trimEnd(' ', '.') + safeExt
        }

        return base.ifBlank { "file.bin" }
    }

    /**
     * RFC 3986 percent-encoding for UTF-8 strings (encodes spaces as `%20`, never `+`).
     */
    fun percentEncode(value: String): String {
        val bytes = value.toByteArray(StandardCharsets.UTF_8)
        val sb = StringBuilder(bytes.size * 2)
        val hex = "0123456789ABCDEF"
        for (b in bytes) {
            val u = b.toInt() and 0xFF
            val isUnreserved = (u in 'A'.code..'Z'.code) ||
                (u in 'a'.code..'z'.code) ||
                (u in '0'.code..'9'.code) ||
                u == '-'.code || u == '_'.code || u == '.'.code || u == '~'.code
            if (isUnreserved) {
                sb.append(u.toChar())
            } else {
                sb.append('%')
                sb.append(hex[(u ushr 4) and 0x0F])
                sb.append(hex[u and 0x0F])
            }
        }
        return sb.toString()
    }

    fun percentDecode(value: String): String {
        val out = ByteArrayOutputStream(value.length)
        var i = 0
        while (i < value.length) {
            val c = value[i]
            if (c == '%' && i + 2 < value.length) {
                val hi = value[i + 1].digitToIntOrNull(16)
                val lo = value[i + 2].digitToIntOrNull(16)
                if (hi != null && lo != null) {
                    out.write((hi shl 4) or lo)
                    i += 3
                    continue
                }
            }
            out.write(c.toString().toByteArray(StandardCharsets.UTF_8))
            i++
        }
        return out.toString(StandardCharsets.UTF_8.name())
    }

    /**
     * Encodes UTF-8 bytes capped at `maxBytes` without splitting any multi-byte character.
     */
    fun truncateUtf8Bytes(text: String, maxBytes: Int = MAX_TEXT_BYTES): ByteArray {
        val full = text.toByteArray(StandardCharsets.UTF_8)
        if (full.size <= maxBytes) return full
        var end = maxBytes
        // Back up past UTF-8 continuation bytes (10xxxxxx)
        while (end > 0 && (full[end].toInt() and 0xC0) == 0x80) {
            end--
        }
        return full.copyOf(end)
    }

    fun buildPairUrl(host: String, port: Int, pin: String): String =
        "${formatBaseUrl(host, port)}/api/pair?t=${percentEncode(pin)}"

    fun buildPingUrl(host: String, port: Int): String =
        "${formatBaseUrl(host, port)}/api/ping"

    fun buildUploadUrl(host: String, port: Int, filename: String): String =
        "${formatBaseUrl(host, port)}/api/upload?name=${percentEncode(sanitizeFilename(filename))}"

    fun buildTextUrl(host: String, port: Int): String =
        "${formatBaseUrl(host, port)}/api/text"

    fun formatBaseUrl(host: String, port: Int): String {
        val formattedHost = if (host.contains(':') && !host.startsWith('[')) "[$host]" else host
        return "http://$formattedHost:$port"
    }

    fun formatBatchHeader(indexOneBased: Int, total: Int): String? =
        if (total > 1) "$indexOneBased/$total" else null

    fun formatBatchBytesHeader(doneBeforeFile: Long, totalBatchBytes: Long): String? =
        if (totalBatchBytes > 0L) "${doneBeforeFile.coerceAtLeast(0L)}/$totalBatchBytes" else null

    fun parsePairingResponse(json: String): PairingResult? {
        val obj = parseJsonObject(json) ?: return null
        val ok = obj["ok"] as? Boolean ?: return null
        if (!ok) return null
        val pcId = (obj["pc_id"] as? String)?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val token = (obj["token"] as? String)?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val pcName = (obj["pc_name"] as? String)?.trim()?.takeIf { it.isNotEmpty() } ?: "PC"
        val port = ((obj["port"] as? Number)?.toInt() ?: DEFAULT_TCP_PORT)
            .takeIf { it in 1..65535 } ?: DEFAULT_TCP_PORT
        val udpPort = ((obj["udp_port"] as? Number)?.toInt() ?: DEFAULT_UDP_PORT)
            .takeIf { it in 1..65535 } ?: DEFAULT_UDP_PORT
        val apkVersionCode = (obj["apk_version_code"] as? Number)?.toInt()?.takeIf { it > 0 }
        val apkVersionName = (obj["apk_version_name"] as? String)?.trim()?.takeIf { it.isNotEmpty() }
        val apkPath = (obj["apk_path"] as? String)?.trim()?.takeIf { it.isNotEmpty() }
        return PairingResult(
            ok = true,
            pcId = pcId,
            pcName = pcName,
            token = token,
            port = port,
            udpPort = udpPort,
            apkVersionCode = apkVersionCode,
            apkVersionName = apkVersionName,
            apkPath = apkPath
        )
    }

    fun parsePingResponse(json: String): PingResult? {
        val obj = parseJsonObject(json) ?: return null
        val ok = obj["ok"] as? Boolean ?: return null
        if (!ok) return null
        val pcId = (obj["pc_id"] as? String)?.trim().orEmpty()
        val pcName = (obj["pc_name"] as? String)?.trim()?.takeIf { it.isNotEmpty() } ?: "PC"
        val port = ((obj["port"] as? Number)?.toInt() ?: DEFAULT_TCP_PORT)
            .takeIf { it in 1..65535 } ?: DEFAULT_TCP_PORT
        val apkVersionCode = (obj["apk_version_code"] as? Number)?.toInt()?.takeIf { it > 0 }
        val apkVersionName = (obj["apk_version_name"] as? String)?.trim()?.takeIf { it.isNotEmpty() }
        val apkPath = (obj["apk_path"] as? String)?.trim()?.takeIf { it.isNotEmpty() }
        return PingResult(
            ok = true,
            pcId = pcId,
            pcName = pcName,
            port = port,
            apkVersionCode = apkVersionCode,
            apkVersionName = apkVersionName,
            apkPath = apkPath
        )
    }

    fun parseUploadResponse(json: String): UploadResult? {
        val obj = parseJsonObject(json) ?: return null
        val ok = obj["ok"] as? Boolean ?: return null
        if (!ok) return null
        val name = (obj["name"] as? String).orEmpty()
        val size = (obj["size"] as? Number)?.toLong() ?: 0L
        return UploadResult(ok = true, name = name, size = size)
    }

    fun parseOkResponse(json: String): Boolean {
        val obj = parseJsonObject(json) ?: return false
        return obj["ok"] as? Boolean ?: false
    }

    /**
     * Returns true when an HTTP error response indicates the PC revoked/unpaired this phone.
     * Matches HTTP 401 Unauthorized or HTTP 403 whose body mentions "unpaired".
     */
    fun isUnpairedHttpResponse(statusCode: Int, body: String): Boolean =
        statusCode == 401 || (statusCode == 403 && body.contains("unpaired", ignoreCase = true))

    fun formatBytes(bytes: Long): String {
        val b = bytes.coerceAtLeast(0L)
        return when {
            b < 1024L -> "$b B"
            b < 1024L * 1024L -> String.format(Locale.US, "%.1f KB", b / 1024.0)
            b < 1024L * 1024L * 1024L -> String.format(Locale.US, "%.1f MB", b / (1024.0 * 1024.0))
            else -> String.format(Locale.US, "%.2f GB", b / (1024.0 * 1024.0 * 1024.0))
        }
    }

    fun formatSpeed(bytesPerSec: Long): String {
        val bps = bytesPerSec.coerceAtLeast(0L)
        return when {
            bps < 1024L -> "$bps B/s"
            bps < 1024L * 1024L -> String.format(Locale.US, "%.0f KB/s", bps / 1024.0)
            else -> String.format(Locale.US, "%.1f MB/s", bps / (1024.0 * 1024.0))
        }
    }

    /**
     * Minimal dependency-free JSON object parser for flat API payloads.
     * Supports strings (with full escape handling), booleans, numbers, null, and skips nested objects/arrays.
     */
    internal fun parseJsonObject(raw: String): Map<String, Any?>? {
        val p = MiniJsonParser(raw)
        return p.readObject()
    }

    private class MiniJsonParser(private val s: String) {
        private var i = 0

        fun readObject(): Map<String, Any?>? {
            skipWs()
            if (!consume('{')) return null
            val map = LinkedHashMap<String, Any?>()
            skipWs()
            if (peek() == '}') {
                i++
                return map
            }
            while (i < s.length) {
                skipWs()
                val key = readString() ?: return null
                skipWs()
                if (!consume(':')) return null
                skipWs()
                val value = readValue()
                if (value === INVALID) return null
                map[key] = value
                skipWs()
                when (peek()) {
                    ',' -> i++
                    '}' -> {
                        i++
                        return map
                    }
                    else -> return null
                }
            }
            return null
        }

        private fun readValue(): Any? {
            skipWs()
            return when (peek()) {
                '"' -> readString() ?: INVALID
                't' -> if (s.startsWith("true", i)) { i += 4; true } else INVALID
                'f' -> if (s.startsWith("false", i)) { i += 5; false } else INVALID
                'n' -> if (s.startsWith("null", i)) { i += 4; null } else INVALID
                '{', '[' -> { skipNested(); null }
                '-', in '0'..'9' -> readNumber() ?: INVALID
                else -> INVALID
            }
        }

        private fun readString(): String? {
            if (!consume('"')) return null
            val sb = StringBuilder()
            while (i < s.length) {
                val c = s[i++]
                when (c) {
                    '"' -> return sb.toString()
                    '\\' -> {
                        if (i >= s.length) return null
                        when (val e = s[i++]) {
                            '"', '\\', '/' -> sb.append(e)
                            'b' -> sb.append('\b')
                            'f' -> sb.append('\u000C')
                            'n' -> sb.append('\n')
                            'r' -> sb.append('\r')
                            't' -> sb.append('\t')
                            'u' -> {
                                if (i + 4 > s.length) return null
                                val code = s.substring(i, i + 4).toIntOrNull(16) ?: return null
                                sb.append(code.toChar())
                                i += 4
                            }
                            else -> return null
                        }
                    }
                    else -> sb.append(c)
                }
            }
            return null
        }

        private fun readNumber(): Number? {
            val start = i
            if (peek() == '-') i++
            while (i < s.length && s[i].isDigit()) i++
            var isFloat = false
            if (peek() == '.') {
                isFloat = true
                i++
                while (i < s.length && s[i].isDigit()) i++
            }
            if (peek() == 'e' || peek() == 'E') {
                isFloat = true
                i++
                if (peek() == '+' || peek() == '-') i++
                while (i < s.length && s[i].isDigit()) i++
            }
            val token = s.substring(start, i)
            return if (isFloat) token.toDoubleOrNull() else token.toLongOrNull() ?: token.toDoubleOrNull()
        }

        private fun skipNested() {
            var depth = 0
            var inStr = false
            while (i < s.length) {
                val c = s[i++]
                if (inStr) {
                    if (c == '\\') i++ else if (c == '"') inStr = false
                } else {
                    when (c) {
                        '"' -> inStr = true
                        '{', '[' -> depth++
                        '}', ']' -> {
                            depth--
                            if (depth == 0) return
                        }
                    }
                }
            }
        }

        private fun skipWs() {
            while (i < s.length && s[i].isWhitespace()) i++
        }

        private fun peek(): Char = if (i < s.length) s[i] else '\u0000'

        private fun consume(expected: Char): Boolean {
            if (peek() == expected) {
                i++
                return true
            }
            return false
        }

        private companion object {
            val INVALID = Any()
        }
    }
}
