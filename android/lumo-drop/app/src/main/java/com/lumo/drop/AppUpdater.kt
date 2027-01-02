package com.lumo.drop

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.atomic.AtomicInteger

data class AppUpdateInfo(
    val versionCode: Int,
    val versionName: String,
    val apkPath: String,
    val host: String,
    val port: Int,
    val token: String
)

object AppUpdater {
    private const val UPDATES_SUBDIR = "updates"
    private val autoTriggeredVersionCode = AtomicInteger(-1)

    fun isUpdateAvailable(
        remoteVersionCode: Int?,
        currentVersionCode: Int = BuildConfig.VERSION_CODE
    ): Boolean = remoteVersionCode != null && remoteVersionCode > currentVersionCode

    fun extractUpdate(
        host: String,
        port: Int,
        token: String,
        apkVersionCode: Int?,
        apkVersionName: String?,
        apkPath: String?,
        currentVersionCode: Int = BuildConfig.VERSION_CODE
    ): AppUpdateInfo? {
        if (!isUpdateAvailable(apkVersionCode, currentVersionCode)) return null
        val path = apkPath?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val code = apkVersionCode ?: return null
        val name = apkVersionName?.trim()?.takeIf { it.isNotEmpty() } ?: code.toString()
        return AppUpdateInfo(
            versionCode = code,
            versionName = name,
            apkPath = path,
            host = host,
            port = port,
            token = token
        )
    }

    fun buildUpdateUrl(host: String, port: Int, apkPath: String): String {
        val trimmed = apkPath.trim()
        if (trimmed.startsWith("http://", ignoreCase = true) ||
            trimmed.startsWith("https://", ignoreCase = true)
        ) {
            return trimmed
        }
        val normalizedPath = if (trimmed.startsWith('/')) trimmed else "/$trimmed"
        return "${Protocol.formatBaseUrl(host, port)}$normalizedPath"
    }

    fun sanitizeVersionForFilename(versionName: String): String =
        versionName.replace(Regex("[^A-Za-z0-9._-]"), "_").ifBlank { "latest" }

    /**
     * Ensures automatic LAN update check/download runs at most once per remote version
     * during the current app process session.
     */
    fun claimSessionAutoUpdate(versionCode: Int): Boolean {
        while (true) {
            val prev = autoTriggeredVersionCode.get()
            if (prev >= versionCode) return false
            if (autoTriggeredVersionCode.compareAndSet(prev, versionCode)) return true
        }
    }

    fun cachedApkFile(context: Context, versionName: String): File {
        val dir = File(context.applicationContext.cacheDir, UPDATES_SUBDIR)
        return File(dir, "drop-v${sanitizeVersionForFilename(versionName)}.apk")
    }

    /**
     * Downloads the APK over LAN into `cacheDir/updates/drop-v<versionName>.apk`,
     * cleaning older update files first and writing atomically via a `.tmp` file.
     */
    fun downloadApk(
        context: Context,
        info: AppUpdateInfo,
        onProgress: (Float) -> Unit = {}
    ): Result<File> = runCatching {
        val dir = File(context.applicationContext.cacheDir, UPDATES_SUBDIR)
        if (!dir.exists() && !dir.mkdirs()) {
            throw IOException("Couldn't create update cache folder")
        }

        val targetFile = cachedApkFile(context, info.versionName)
        // Clean older APK/tmp files in cacheDir/updates/
        dir.listFiles()?.forEach { f ->
            if (f.name != targetFile.name) {
                runCatching { f.delete() }
            }
        }

        val tmpFile = File(dir, "${targetFile.name}.tmp")
        if (tmpFile.exists()) runCatching { tmpFile.delete() }

        val url = URL(buildUpdateUrl(info.host, info.port, info.apkPath))
        val conn = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            instanceFollowRedirects = true
            connectTimeout = 4000
            readTimeout = 20000
            useCaches = false
            setRequestProperty(Protocol.HEADER_TOKEN, info.token)
        }

        try {
            val code = conn.responseCode
            if (code !in 200..299) {
                throw LumoHttpException(code, "Update download failed (HTTP $code)")
            }
            val total = conn.contentLengthLong
            var readTotal = 0L
            var lastEmit = 0L
            val buf = ByteArray(64 * 1024)

            conn.inputStream.use { inp ->
                FileOutputStream(tmpFile).use { out ->
                    while (true) {
                        val n = inp.read(buf)
                        if (n == -1) break
                        if (n == 0) continue
                        out.write(buf, 0, n)
                        readTotal += n
                        if (total > 0L) {
                            val now = System.currentTimeMillis()
                            if (now - lastEmit >= 60L || readTotal >= total) {
                                onProgress((readTotal.toFloat() / total.toFloat()).coerceIn(0f, 1f))
                                lastEmit = now
                            }
                        }
                    }
                    out.flush()
                }
            }

            if (readTotal < 16 * 1024L) {
                runCatching { tmpFile.delete() }
                throw IOException("Downloaded update file is incomplete")
            }

            if (targetFile.exists()) runCatching { targetFile.delete() }
            if (!tmpFile.renameTo(targetFile)) {
                tmpFile.copyTo(targetFile, overwrite = true)
                runCatching { tmpFile.delete() }
            }
            onProgress(1f)
            targetFile
        } catch (e: Exception) {
            runCatching { tmpFile.delete() }
            throw e
        } finally {
            conn.disconnect()
        }
    }

    fun canRequestPackageInstalls(context: Context): Boolean =
        runCatching { context.packageManager.canRequestPackageInstalls() }.getOrDefault(false)

    fun openUnknownSourcesSettings(context: Context) {
        val intent = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES).apply {
            data = Uri.parse("package:${context.packageName}")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(intent)
    }

    /**
     * Launches Android's system package installer for `apkFile` via `FileProvider`.
     * Returns `false` if `canRequestPackageInstalls()` is not granted yet (caller should
     * guide the user to `openUnknownSourcesSettings`).
     */
    fun launchInstaller(context: Context, apkFile: File): Boolean {
        if (!canRequestPackageInstalls(context)) return false
        val uri = FileProvider.getUriForFile(
            context,
            "${context.packageName}.fileprovider",
            apkFile
        )
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(intent)
        return true
    }
}
