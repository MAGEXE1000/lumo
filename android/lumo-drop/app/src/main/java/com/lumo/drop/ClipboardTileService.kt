package com.lumo.drop

import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService

/**
 * 1-tap Quick Settings tile ("Send to PC").
 * Launches a tiny focused translucent trampoline (`ClipboardBeamActivity`) so Android 10+
 * grants clipboard read access safely when focused.
 */
class ClipboardTileService : TileService() {

    override fun onStartListening() {
        super.onStartListening()
        val pc = PrefsStore.load(this)
        qsTile?.apply {
            label = pc?.let { "Drop · ${it.pcName.take(12)}" } ?: getString(R.string.qs_clipboard_label)
            state = if (pc != null) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            updateTile()
        }
    }

    override fun onClick() {
        super.onClick()
        val intent = Intent(this, ClipboardBeamActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val pi = PendingIntent.getActivity(
                this,
                0,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            startActivityAndCollapse(pi)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }
}
