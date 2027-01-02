package com.lumo.drop

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Shader
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat

data class PairedPc(
    val pcId: String,
    val pcName: String,
    val token: String,
    val lastIp: String,
    val port: Int,
    val udpPort: Int
)

object PrefsStore {
    const val PREFS_NAME = "lumo_drop_prefs"
    private const val KEY_PC_ID = "pc_id"
    private const val KEY_PC_NAME = "pc_name"
    private const val KEY_TOKEN = "token"
    private const val KEY_LAST_IP = "last_ip"
    private const val KEY_PORT = "port"
    private const val KEY_UDP_PORT = "udp_port"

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

    fun clear(context: Context) {
        val appCtx = context.applicationContext
        appCtx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .clear()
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
                .setLongLabel("Send to $label")
                .setIcon(IconCompat.createWithAdaptiveBitmap(iconBitmap))
                .setCategories(setOf(SHARE_TARGET_CATEGORY))
                .setLongLived(true)
                .setIntent(intent)
                .build()
            ShortcutManagerCompat.pushDynamicShortcut(appCtx, shortcut)
        }
    }

    /**
     * Renders a crisp 192x192 adaptive bitmap showing Lumo's obsidian PC emblem with sky-blue accent.
     */
    private fun renderShortcutAvatarBitmap(): Bitmap {
        val size = 192
        val bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)

        // Obsidian background
        val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            shader = LinearGradient(
                0f, 0f, size.toFloat(), size.toFloat(),
                0xFF121620.toInt(), 0xFF090B0F.toInt(),
                Shader.TileMode.CLAMP
            )
        }
        canvas.drawRect(0f, 0f, size.toFloat(), size.toFloat(), bgPaint)

        // Soft sky-blue glow halo
        val glowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0x3338BDF8
        }
        canvas.drawCircle(size * 0.5f, size * 0.5f, size * 0.30f, glowPaint)

        // Minimal monitor outline (inside adaptive safe zone)
        val screenPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 8f
            color = 0xFF38BDF8.toInt()
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
        }
        val screenRect = RectF(60f, 62f, 132f, 112f)
        canvas.drawRoundRect(screenRect, 12f, 12f, screenPaint)

        // Stand base
        canvas.drawLine(96f, 112f, 96f, 128f, screenPaint)
        canvas.drawLine(76f, 128f, 116f, 128f, screenPaint)

        // Center beaming chevron inside screen
        val arrowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 7f
            color = 0xFF34D399.toInt()
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
        }
        val chevron = Path().apply {
            moveTo(84f, 89f)
            lineTo(96f, 77f)
            lineTo(108f, 89f)
            moveTo(96f, 78f)
            lineTo(96f, 98f)
        }
        canvas.drawPath(chevron, arrowPaint)

        return bmp
    }
}
