package com.lumo.drop

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ProtocolTest {

    @Test
    fun parseQrUrl_validStandardUrl() {
        val info = Protocol.parseQrUrl("http://192.168.1.42:48321/?t=abc123")
        assertNotNull(info)
        assertEquals("192.168.1.42", info!!.host)
        assertEquals(48321, info.port)
        assertEquals("abc123", info.pin)
    }

    @Test
    fun parseQrUrl_defaultPortAndExtraParams() {
        val info = Protocol.parseQrUrl("http://10.0.0.5?foo=bar&t=pin%2099#hash")
        assertNotNull(info)
        assertEquals("10.0.0.5", info!!.host)
        assertEquals(Protocol.DEFAULT_TCP_PORT, info.port)
        assertEquals("pin 99", info.pin)
    }

    @Test
    fun parseQrUrl_rejectsInvalid() {
        assertNull(Protocol.parseQrUrl(""))
        assertNull(Protocol.parseQrUrl("ftp://192.168.1.42:48321/?t=abc"))
        assertNull(Protocol.parseQrUrl("http://192.168.1.42:48321/"))
        assertNull(Protocol.parseQrUrl("http://192.168.1.42:99999/?t=abc"))
        assertNull(Protocol.parseQrUrl("http://192.168.1.42:48321/?t="))
    }

    @Test
    fun parseManualEndpoint_withAndWithoutPort() {
        val a = Protocol.parseManualEndpoint("192.168.1.10:50000", "4821")
        assertNotNull(a)
        assertEquals("192.168.1.10", a!!.host)
        assertEquals(50000, a.port)
        assertEquals("4821", a.pin)

        val b = Protocol.parseManualEndpoint("192.168.1.10", "4821")
        assertNotNull(b)
        assertEquals(Protocol.DEFAULT_TCP_PORT, b!!.port)
    }

    @Test
    fun parseUdpReply_matchesPcIdAndParsesColonInName() {
        val reply = Protocol.parseUdpReply(
            message = "LUMO_HERE:0123456789abcdef:48321:Desk:Studio",
            senderIp = "192.168.1.77",
            expectedPcId = "0123456789ABCDEF"
        )
        assertNotNull(reply)
        assertEquals("192.168.1.77", reply!!.host)
        assertEquals("0123456789abcdef", reply.pcId)
        assertEquals(48321, reply.port)
        assertEquals("Desk:Studio", reply.pcName)
        assertNull(reply.pin)
    }

    @Test
    fun parseUdpReply_fiveFieldPairingReply() {
        val reply = Protocol.parseUdpReply(
            message = "LUMO_HERE:0123456789abcdef:48321:WORKSTATION:pin99x",
            senderIp = "192.168.1.77",
            expectedPcId = "",
            expectPin = true
        )
        assertNotNull(reply)
        assertEquals("192.168.1.77", reply!!.host)
        assertEquals(48321, reply.port)
        assertEquals("WORKSTATION", reply.pcName)
        assertEquals("pin99x", reply.pin)

        // 4-field reply during wildcard pairing has no pin
        val withoutPin = Protocol.parseUdpReply(
            message = "LUMO_HERE:0123456789abcdef:48321:WORKSTATION",
            senderIp = "192.168.1.77",
            expectedPcId = "",
            expectPin = true
        )
        assertNotNull(withoutPin)
        assertNull(withoutPin!!.pin)
    }

    @Test
    fun parsePairDeepLink_validAndInvalid() {
        val standard = Protocol.parsePairDeepLink("lumodrop://pair?host=192.168.1.42&port=48321&t=abc123")
        assertNotNull(standard)
        assertEquals("192.168.1.42", standard!!.host)
        assertEquals(48321, standard.port)
        assertEquals("abc123", standard.pin)

        val defaultPort = Protocol.parsePairDeepLink("lumodrop://pair?host=10.0.0.8&t=pin%2042")
        assertNotNull(defaultPort)
        assertEquals("10.0.0.8", defaultPort!!.host)
        assertEquals(Protocol.DEFAULT_TCP_PORT, defaultPort.port)
        assertEquals("pin 42", defaultPort.pin)

        assertNull(Protocol.parsePairDeepLink(""))
        assertNull(Protocol.parsePairDeepLink("https://pair?host=192.168.1.42&port=48321&t=abc"))
        assertNull(Protocol.parsePairDeepLink("lumodrop://other?host=192.168.1.42&port=48321&t=abc"))
        assertNull(Protocol.parsePairDeepLink("lumodrop://pair?host=192.168.1.42&port=48321"))
        assertNull(Protocol.parsePairDeepLink("lumodrop://pair?port=48321&t=abc"))
        assertNull(Protocol.parsePairDeepLink("lumodrop://pair?host=192.168.1.42&port=99999&t=abc"))
    }

    @Test
    fun parseUdpReply_rejectsMismatchedPcIdOrMalformed() {
        assertNull(
            Protocol.parseUdpReply(
                message = "LUMO_HERE:deadbeef00000000:48321:WrongPC",
                senderIp = "192.168.1.77",
                expectedPcId = "0123456789abcdef"
            )
        )
        assertNull(
            Protocol.parseUdpReply(
                message = "OTHER:0123456789abcdef:48321:PC",
                senderIp = "192.168.1.77",
                expectedPcId = "0123456789abcdef"
            )
        )
        assertNull(
            Protocol.parseUdpReply(
                message = "LUMO_HERE:0123456789abcdef:notaport:PC",
                senderIp = "192.168.1.77",
                expectedPcId = "0123456789abcdef"
            )
        )
    }

    @Test
    fun sanitizeFilename_cleansTraversalForbiddenCharsAndReservedNames() {
        assertEquals("photo.jpg", Protocol.sanitizeFilename("../../dcim/photo.jpg"))
        assertEquals("my_video_1_.mp4", Protocol.sanitizeFilename("my:video<1>.mp4"))
        assertEquals("_CON.txt", Protocol.sanitizeFilename("CON.txt"))
        assertEquals("file.bin", Protocol.sanitizeFilename("   ...  "))
        assertEquals("file.bin", Protocol.sanitizeFilename(null))

        val longName = "a".repeat(180) + ".png"
        val sanitized = Protocol.sanitizeFilename(longName)
        assertTrue(sanitized.length <= 120)
        assertTrue(sanitized.endsWith(".png"))
    }

    @Test
    fun percentEncode_usesRfc3986Spaces() {
        assertEquals("Pixel%209%20Pro", Protocol.percentEncode("Pixel 9 Pro"))
        assertEquals("Pixel 9 Pro", Protocol.percentDecode("Pixel%209%20Pro"))
    }

    @Test
    fun parsePairingResponse_validJson() {
        val json = """
            {"ok":true,"pc_id":"0123456789abcdef","pc_name":"WORKSTATION","token":"00112233445566778899aabbccddeeff","port":48321,"udp_port":48322}
        """.trimIndent()
        val parsed = Protocol.parsePairingResponse(json)
        assertNotNull(parsed)
        assertTrue(parsed!!.ok)
        assertEquals("0123456789abcdef", parsed.pcId)
        assertEquals("WORKSTATION", parsed.pcName)
        assertEquals("00112233445566778899aabbccddeeff", parsed.token)
        assertEquals(48321, parsed.port)
        assertEquals(48322, parsed.udpPort)
    }

    @Test
    fun parsePairingResponse_rejectsFailureOrMissingToken() {
        assertNull(Protocol.parsePairingResponse("""{"ok":false,"error":"bad pin"}"""))
        assertNull(Protocol.parsePairingResponse("""{"ok":true,"pc_id":"abcd"}"""))
    }

    @Test
    fun parsePingAndUploadResponses() {
        val ping = Protocol.parsePingResponse(
            """{"ok":true,"pc_id":"0123456789abcdef","pc_name":"My PC","port":48321}"""
        )
        assertNotNull(ping)
        assertEquals("My PC", ping!!.pcName)

        val upload = Protocol.parseUploadResponse(
            """{"ok":true,"name":"clip.mp4","size":987654321}"""
        )
        assertNotNull(upload)
        assertEquals("clip.mp4", upload!!.name)
        assertEquals(987654321L, upload.size)

        assertTrue(Protocol.parseOkResponse("""{"ok":true}"""))
        assertFalse(Protocol.parseOkResponse("""{"ok":false}"""))
    }

    @Test
    fun truncateUtf8Bytes_preservesValidCharacterBoundary() {
        val emoji = "a".repeat(20) + "🚀".repeat(5) // each rocket = 4 UTF-8 bytes
        val truncated = Protocol.truncateUtf8Bytes(emoji, 22)
        assertEquals(20, truncated.size)
        assertEquals("a".repeat(20), String(truncated, Charsets.UTF_8))
    }

    @Test
    fun batchHeader_onlyForMultiFile() {
        assertNull(Protocol.formatBatchHeader(1, 1))
        assertEquals("2/5", Protocol.formatBatchHeader(2, 5))
        assertNull(Protocol.formatBatchBytesHeader(0L, -1L))
        assertNull(Protocol.formatBatchBytesHeader(0L, 0L))
        assertEquals("1048576/4194304", Protocol.formatBatchBytesHeader(1048576L, 4194304L))
    }

    @Test
    fun isUnpairedHttpResponse_detects401And403Unpaired() {
        assertTrue(Protocol.isUnpairedHttpResponse(401, """{"ok":false,"error":"unpaired"}"""))
        assertTrue(Protocol.isUnpairedHttpResponse(401, ""))
        assertTrue(Protocol.isUnpairedHttpResponse(403, """{"ok":false,"error":"Phone unpaired"}"""))
        assertFalse(Protocol.isUnpairedHttpResponse(403, """{"ok":false,"error":"forbidden"}"""))
        assertFalse(Protocol.isUnpairedHttpResponse(200, """{"ok":true}"""))
        assertFalse(Protocol.isUnpairedHttpResponse(500, "unpaired"))
    }

    @Test
    fun parseUpdateMetadataFromPingAndPair() {
        val pingJson = """
            {"ok":true,"pc_id":"0123456789abcdef","pc_name":"Studio","port":48321,"apk_version_code":7,"apk_version_name":"1.2.3","apk_path":"/download/drop-v1.2.3-abcdef.apk"}
        """.trimIndent()
        val ping = Protocol.parsePingResponse(pingJson)
        assertNotNull(ping)
        assertEquals(7, ping!!.apkVersionCode)
        assertEquals("1.2.3", ping.apkVersionName)
        assertEquals("/download/drop-v1.2.3-abcdef.apk", ping.apkPath)

        val pairJson = """
            {"ok":true,"pc_id":"0123456789abcdef","pc_name":"Studio","token":"00112233445566778899aabbccddeeff","port":48321,"udp_port":48322,"apk_version_code":6,"apk_version_name":"1.2.2","apk_path":"/download/drop-v1.2.2-123456.apk"}
        """.trimIndent()
        val pair = Protocol.parsePairingResponse(pairJson)
        assertNotNull(pair)
        assertEquals(6, pair!!.apkVersionCode)
        assertEquals("1.2.2", pair.apkVersionName)
        assertEquals("/download/drop-v1.2.2-123456.apk", pair.apkPath)

        assertTrue(AppUpdater.isUpdateAvailable(7, currentVersionCode = 6))
        assertFalse(AppUpdater.isUpdateAvailable(6, currentVersionCode = 6))
        assertFalse(AppUpdater.isUpdateAvailable(null, currentVersionCode = 6))

        val offer = AppUpdater.extractUpdate(
            host = "192.168.1.42",
            port = 48321,
            token = "tok",
            apkVersionCode = 7,
            apkVersionName = "1.2.3",
            apkPath = "/download/drop-v1.2.3-abcdef.apk",
            currentVersionCode = 6
        )
        assertNotNull(offer)
        assertEquals(
            "http://192.168.1.42:48321/download/drop-v1.2.3-abcdef.apk",
            AppUpdater.buildUpdateUrl(offer!!.host, offer.port, offer.apkPath)
        )
        assertNull(
            AppUpdater.extractUpdate(
                host = "192.168.1.42",
                port = 48321,
                token = "tok",
                apkVersionCode = 6,
                apkVersionName = "1.2.2",
                apkPath = "/download/drop-v1.2.2-123456.apk",
                currentVersionCode = 6
            )
        )
    }
}
