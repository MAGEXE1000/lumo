package com.lumo.drop

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat

data class PairedPc(
    val pcId: String,
    val pcName: String,
    val token: String,
    val lastIp: String,
    val port: Int,
    val udpPort: Int,
    val apkVersionCode: Int? = null,
    val apkVersionName: String? = null,
    val apkPath: String? = null
)

object PrefsStore {
    const val PREFS_NAME = "lumo_drop_prefs"
    private const val KEY_PC_ID = "pc_id"
    private const val KEY_PC_NAME = "pc_name"
    private const val KEY_TOKEN = "token"
    private const val KEY_LAST_IP = "last_ip"
    private const val KEY_PORT = "port"
    private const val KEY_UDP_PORT = "udp_port"
    private const val KEY_REQUIRE_QR_SCAN = "require_qr_scan"

    private const val SHORTCUT_ID_PC = "lumo_pc_direct_share"
    private const val SHARE_TARGET_CATEGORY = "com.lumo.drop.category.SHARE_TARGET"

    fun load(context: Context): PairedPc? {
        val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val pcId = prefs.getString(KEY_PC_ID, null)?.takeIf { it.isNotBlank() } ?: return null
        val token = prefs.getString(KEY_TOKEN, null)?.takeIf { it.isNotBlank() } ?: return null
        val pcName = prefs.getString(KEY_PC_NAME, null)?.takeIf { it.isNotBlank() } ?: "Lumo PC"
        val lastIp = prefs.getString(KEY_LAST_IP, "").orEmpty()
        val port = prefs.getInt(KEY_PORT, Protocol.DEFAULT_TCP_PORT)
            .takeIf { it in 1..65535 } ?: Protocol.DEFAULT_TCP_PORT
        val udpPort = prefs.getInt(KEY_UDP_PORT, Protocol.DEFAULT_UDP_PORT)
            .takeIf { it in 1..65535 } ?: Protocol.DEFAULT_UDP_PORT
        return PairedPc(
            pcId = pcId,
            pcName = pcName,
            token = token,
            lastIp = lastIp,
            port = port,
            udpPort = udpPort
        )
    }

    fun requiresQrScan(context: Context): Boolean =
        context.applicationContext
            .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .getBoolean(KEY_REQUIRE_QR_SCAN, false)

    fun save(context: Context, pc: PairedPc) {
        val appCtx = context.applicationContext
        appCtx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putString(KEY_PC_ID, pc.pcId)
            .putString(KEY_PC_NAME, pc.pcName)
            .putString(KEY_TOKEN, pc.token)
            .putString(KEY_LAST_IP, pc.lastIp)
            .putInt(KEY_PORT, pc.port)
            .putInt(KEY_UDP_PORT, pc.udpPort)
            .putBoolean(KEY_REQUIRE_QR_SCAN, false)
            .apply()
        pushDirectShareShortcut(appCtx, pc)
    }

    fun updateEndpoint(context: Context, host: String, port: Int, pcName: String) {
        val current = load(context) ?: return
        val nameChanged = pcName.isNotBlank() && pcName != current.pcName
        if (current.lastIp == host && current.port == port && !nameChanged) return
        val updated = current.copy(
            lastIp = host,
            port = port,
            pcName = pcName.ifBlank { current.pcName }
        )
        save(context, updated)
    }

    fun clear(context: Context, requireQrScan: Boolean = true) {
        val appCtx = context.applicationContext
        appCtx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .remove(KEY_PC_ID)
            .remove(KEY_PC_NAME)
            .remove(KEY_TOKEN)
            .remove(KEY_LAST_IP)
            .remove(KEY_PORT)
            .remove(KEY_UDP_PORT)
            .putBoolean(KEY_REQUIRE_QR_SCAN, requireQrScan)
            .apply()
        runCatching {
            ShortcutManagerCompat.removeDynamicShortcuts(appCtx, listOf(SHORTCUT_ID_PC))
        }
    }

    /**
     * Pushes a long-lived Direct Share shortcut named `<pc_name>` so the paired PC
     * appears directly in Android's top Share row alongside Quick Share.
     */
    fun pushDirectShareShortcut(context: Context, pc: PairedPc) {
        runCatching {
            val appCtx = context.applicationContext
            val label = pc.pcName.ifBlank { appCtx.getString(R.string.shortcut_fallback_label) }
            val intent = Intent(appCtx, ShareReceiverActivity::class.java).apply {
                action = Intent.ACTION_SEND
                type = "*/*"
            }
            val iconBitmap = renderShortcutAvatarBitmap()
            val shortcut = ShortcutInfoCompat.Builder(appCtx, SHORTCUT_ID_PC)
                .setShortLabel(label.take(24))
                .setLongLabel("Drop to $label")
                .setIcon(IconCompat.createWithAdaptiveBitmap(iconBitmap))
                .setCategories(setOf(SHARE_TARGET_CATEGORY))
                .setLongLived(true)
                .setIntent(intent)
                .build()
            ShortcutManagerCompat.pushDynamicShortcut(appCtx, shortcut)
        }
    }

    /**
     * Renders a crisp 192x192 pure AMOLED monochrome Direct Share bitmap:
     * solid black background with minimal pure white upward arrow and dock pill.
     */
    private fun renderShortcutAvatarBitmap(): Bitmap {
        val size = 192
        val bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)

        val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0xFF000000.toInt()
        }
        canvas.drawRect(0f, 0f, size.toFloat(), size.toFloat(), bgPaint)

        val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 14f
            color = 0xFFFFFFFF.toInt()
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
        }
        val arrow = Path().apply {
            moveTo(68f, 88f)
            lineTo(96f, 58f)
            lineTo(124f, 88f)
            moveTo(96f, 60f)
            lineTo(96f, 114f)
        }
        canvas.drawPath(arrow, iconPaint)

        val barPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 11f
            color = 0xFFFFFFFF.toInt()
            strokeCap = Paint.Cap.ROUND
        }
        canvas.drawLine(72f, 134f, 120f, 134f, barPaint)

        return bmp
    }
}
