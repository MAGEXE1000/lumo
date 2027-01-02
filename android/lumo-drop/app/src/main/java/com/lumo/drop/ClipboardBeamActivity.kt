package com.lumo.drop

import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity

/**
 * Tiny translucent trampoline activity that waits for window focus (required on Android 10+
 * to read `ClipboardManager.primaryClip`) and immediately hands off to `ShareReceiverActivity`.
 */
class ClipboardBeamActivity : ComponentActivity() {

    private var dispatched = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || dispatched) return
        dispatched = true

        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        val clip = cm?.primaryClip
        val item = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
        val uri = item?.uri
        val text = item?.coerceToText(this)?.toString()?.takeIf { it.isNotBlank() }

        val forward = when {
            text != null -> Intent(this, ShareReceiverActivity::class.java).apply {
                action = Intent.ACTION_SEND
                type = "text/plain"
                putExtra(Intent.EXTRA_TEXT, text)
            }
            uri != null -> Intent(this, ShareReceiverActivity::class.java).apply {
                action = Intent.ACTION_SEND
                type = contentResolver.getType(uri) ?: "*/*"
                putExtra(Intent.EXTRA_STREAM, uri)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            else -> Intent(this, ShareReceiverActivity::class.java).apply {
                putExtra(ShareReceiverActivity.EXTRA_EMPTY_MESSAGE, "Clipboard is empty")
            }
        }
        startActivity(forward)
        finish()
        @Suppress("DEPRECATION")
        overridePendingTransition(0, 0)
    }
}
