package com.lumo.drop

import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.HapticFeedbackConstants
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

sealed interface ConnectionState {
    data object Checking : ConnectionState
    data class Ready(val host: String, val port: Int, val latencyMs: Long, val viaUdp: Boolean) : ConnectionState
    data class Offline(val reason: String) : ConnectionState
}

class MainActivity : ComponentActivity() {
    private var pendingDeepLink by mutableStateOf<Pair<Long, QrPairingInfo>?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        // Ensure Direct Share shortcut stays pushed if already paired
        PrefsStore.load(this)?.let { PrefsStore.pushDirectShareShortcut(this, it) }
        handleDeepLink(intent)

        setContent {
            LumoTheme {
                MainScreen(
                    pendingDeepLink = pendingDeepLink,
                    onDeepLinkConsumed = { pendingDeepLink = null }
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleDeepLink(intent)
    }

    private fun handleDeepLink(intent: Intent?) {
        if (intent?.action != Intent.ACTION_VIEW) return
        val data = intent.dataString ?: return
        val info = Protocol.parsePairDeepLink(data) ?: return
        pendingDeepLink = System.nanoTime() to info
    }
}

@Composable
private fun MainScreen(
    pendingDeepLink: Pair<Long, QrPairingInfo>? = null,
    onDeepLinkConsumed: () -> Unit = {}
) {
    val context = LocalContext.current
    val view = LocalView.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()

    var pairedPc by remember { mutableStateOf(PrefsStore.load(context)) }
    var connectionState by remember { mutableStateOf<ConnectionState>(ConnectionState.Checking) }
    var showScanner by remember { mutableStateOf(false) }
    var showManualDialog by remember { mutableStateOf(false) }
    var showUnpairConfirm by remember { mutableStateOf(false) }
    var isPairing by remember { mutableStateOf(false) }
    var statusNotice by remember { mutableStateOf<Pair<String, Boolean>?>(null) } // message to isError
    var autoSearching by remember { mutableStateOf(false) }

    fun runConnectionCheck(pc: PairedPc) {
        connectionState = ConnectionState.Checking
        scope.launch {
            val result = withContext(Dispatchers.IO) { LumoClient.discoverFast(pc) }
            result.onSuccess { hit ->
                PrefsStore.updateEndpoint(context, hit.host, hit.port, hit.pcName)
                pairedPc = PrefsStore.load(context) ?: pc.copy(
                    lastIp = hit.host,
                    port = hit.port,
                    pcName = hit.pcName
                )
                connectionState = ConnectionState.Ready(
                    host = hit.host,
                    port = hit.port,
                    latencyMs = hit.latencyMs,
                    viaUdp = hit.viaUdp
                )
            }.onFailure { err ->
                connectionState = ConnectionState.Offline(
                    err.message ?: "PC offline or unreachable"
                )
            }
        }
    }

    fun performPair(info: QrPairingInfo) {
        showScanner = false
        showManualDialog = false
        isPairing = true
        statusNotice = null
        scope.launch {
            val res = withContext(Dispatchers.IO) { LumoClient.pair(info) }
            isPairing = false
            res.onSuccess { pc ->
                PrefsStore.save(context, pc)
                pairedPc = pc
                view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
                statusNotice = "Paired with ${pc.pcName} — Tap Share anywhere!" to false
                runConnectionCheck(pc)
            }.onFailure { err ->
                statusNotice = (err.message ?: "Pairing failed") to true
            }
        }
    }

    val filePicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments()
    ) { uris: List<Uri> ->
        if (uris.isNotEmpty()) {
            // Persist temporary read permission across translucent activity launch
            uris.forEach { uri ->
                runCatching {
                    context.grantUriPermission(
                        context.packageName,
                        uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION
                    )
                }
            }
            val intent = Intent(context, ShareReceiverActivity::class.java).apply {
                action = Intent.ACTION_SEND_MULTIPLE
                type = "*/*"
                putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(uris))
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            context.startActivity(intent)
        }
    }

    LaunchedEffect(pendingDeepLink?.first) {
        val link = pendingDeepLink ?: return@LaunchedEffect
        onDeepLinkConsumed()
        performPair(link.second)
    }

    LaunchedEffect(pairedPc?.pcId) {
        pairedPc?.let { runConnectionCheck(it) }
    }

    // Zero-second-scan auto-pair loop: while unpaired and resumed, broadcast LUMO_DISCOVER:*
    // every ~1.2s and auto-pair as soon as a PC with the QR setup card open replies with its PIN.
    LaunchedEffect(pairedPc, showScanner, showManualDialog, isPairing, pendingDeepLink, lifecycleOwner) {
        if (pairedPc != null || showScanner || showManualDialog || isPairing || pendingDeepLink != null) {
            autoSearching = false
            return@LaunchedEffect
        }
        lifecycleOwner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            autoSearching = true
            try {
                while (isActive && pairedPc == null && !showScanner && !showManualDialog && !isPairing) {
                    val found = withContext(Dispatchers.IO) {
                        LumoClient.discoverPairingPc(timeoutMs = 1200L)
                    }
                    val pin = found?.pin
                    if (found != null && !pin.isNullOrBlank()) {
                        autoSearching = false
                        isPairing = true
                        statusNotice = null
                        val res = withContext(Dispatchers.IO) {
                            LumoClient.pair(QrPairingInfo(found.host, found.port, pin))
                        }
                        isPairing = false
                        res.onSuccess { pc ->
                            PrefsStore.save(context, pc)
                            pairedPc = pc
                            view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
                            statusNotice = "Paired with ${pc.pcName} — Tap Share anywhere!" to false
                            runConnectionCheck(pc)
                            return@repeatOnLifecycle
                        }.onFailure { err ->
                            statusNotice = (err.message ?: "Auto-pairing failed") to true
                            delay(1500L)
                            autoSearching = true
                        }
                    } else {
                        delay(350L)
                    }
                }
            } finally {
                autoSearching = false
            }
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(
                Brush.verticalGradient(
                    colors = listOf(Color(0xFF0E1118), LumoColors.Bg, LumoColors.Bg)
                )
            )
    ) {
        AnimatedContent(
            targetState = pairedPc,
            transitionSpec = { fadeIn() togetherWith fadeOut() },
            label = "pair_state"
        ) { pc ->
            if (pc == null) {
                UnpairedView(
                    isPairing = isPairing,
                    autoSearching = autoSearching,
                    notice = statusNotice,
                    onScanQr = {
                        statusNotice = null
                        showScanner = true
                    },
                    onEnterManually = {
                        statusNotice = null
                        showManualDialog = true
                    }
                )
            } else {
                PairedView(
                    pc = pc,
                    connectionState = connectionState,
                    notice = statusNotice,
                    onTestConnection = {
                        statusNotice = null
                        runConnectionCheck(pc)
                    },
                    onSendFile = {
                        statusNotice = null
                        filePicker.launch(arrayOf("*/*"))
                    },
                    onSendClipboard = {
                        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                        val text = cm?.primaryClip?.takeIf { it.itemCount > 0 }
                            ?.getItemAt(0)
                            ?.coerceToText(context)
                            ?.toString()
                            ?.takeIf { it.isNotBlank() }
                        if (text == null) {
                            statusNotice = "Clipboard is empty" to true
                        } else {
                            statusNotice = null
                            val intent = Intent(context, ShareReceiverActivity::class.java).apply {
                                action = Intent.ACTION_SEND
                                type = "text/plain"
                                putExtra(Intent.EXTRA_TEXT, text)
                            }
                            context.startActivity(intent)
                        }
                    },
                    onUnpair = { showUnpairConfirm = true }
                )
            }
        }

        if (showScanner) {
            QrScannerOverlay(
                onQrScanned = { performPair(it) },
                onEnterManually = {
                    showScanner = false
                    showManualDialog = true
                },
                onClose = { showScanner = false }
            )
        }
    }

    if (showManualDialog) {
        ManualPairDialog(
            onDismiss = { showManualDialog = false },
            onPair = { performPair(it) }
        )
    }

    if (showUnpairConfirm) {
        AlertDialog(
            onDismissRequest = { showUnpairConfirm = false },
            containerColor = LumoColors.Card,
            titleContentColor = LumoColors.TextPrimary,
            textContentColor = LumoColors.TextSecondary,
            title = { Text("Unpair ${pairedPc?.pcName ?: "PC"}?", fontWeight = FontWeight.SemiBold) },
            text = { Text("You can re-pair anytime by scanning the QR code in Lumo's File Shelf.") },
            confirmButton = {
                TextButton(
                    onClick = {
                        showUnpairConfirm = false
                        PrefsStore.clear(context)
                        pairedPc = null
                        statusNotice = null
                    }
                ) {
                    Text("Unpair", color = LumoColors.Danger, fontWeight = FontWeight.SemiBold)
                }
            },
            dismissButton = {
                TextButton(onClick = { showUnpairConfirm = false }) {
                    Text("Cancel", color = LumoColors.TextSecondary)
                }
            }
        )
    }
}

@Composable
private fun UnpairedView(
    isPairing: Boolean,
    autoSearching: Boolean,
    notice: Pair<String, Boolean>?,
    onScanQr: () -> Unit,
    onEnterManually: () -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(horizontal = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.SpaceBetween
    ) {
        Spacer(Modifier.height(48.dp))

        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            LumoLogoMark(modifier = Modifier.size(96.dp))
            Spacer(Modifier.height(28.dp))
            Text(
                text = "Lumo Drop",
                color = LumoColors.TextPrimary,
                fontSize = 32.sp,
                fontWeight = FontWeight.Bold,
                letterSpacing = (-0.6).sp
            )
            Spacer(Modifier.height(10.dp))
            Text(
                text = "Pair once, share from anywhere",
                color = LumoColors.TextSecondary,
                fontSize = 16.sp,
                textAlign = TextAlign.Center
            )
            Spacer(Modifier.height(24.dp))

            if (isPairing) {
                LumoBentoCard(
                    modifier = Modifier.fillMaxWidth(),
                    borderColor = LumoColors.BorderAccent
                ) {
                    Column(
                        modifier = Modifier.padding(horizontal = 20.dp, vertical = 18.dp),
                        horizontalAlignment = Alignment.CenterHorizontally
                    ) {
                        Text(
                            text = "Pairing with your PC…",
                            color = LumoColors.TextPrimary,
                            fontSize = 14.sp,
                            fontWeight = FontWeight.Medium
                        )
                        Spacer(Modifier.height(12.dp))
                        LumoWavyProgressBar(
                            progress = 0f,
                            indeterminate = true,
                            isSuccess = false
                        )
                    }
                }
            } else {
                if (autoSearching) {
                    LumoBentoCard(
                        modifier = Modifier.fillMaxWidth(),
                        borderColor = LumoColors.BorderAccent.copy(alpha = 0.5f)
                    ) {
                        Column(
                            modifier = Modifier.padding(horizontal = 20.dp, vertical = 14.dp),
                            horizontalAlignment = Alignment.CenterHorizontally
                        ) {
                            Text(
                                text = "Finding your PC on Wi-Fi…",
                                color = LumoColors.TextPrimary,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.Medium
                            )
                            Spacer(Modifier.height(10.dp))
                            LumoWavyProgressBar(
                                progress = 0f,
                                indeterminate = true,
                                isSuccess = false,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .height(14.dp)
                            )
                        }
                    }
                    if (notice != null) {
                        Spacer(Modifier.height(10.dp))
                    }
                }
                notice?.let { (msg, isError) ->
                    NoticePill(msg = msg, isError = isError)
                }
            }
        }

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Button(
                onClick = onScanQr,
                enabled = !isPairing,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(56.dp),
                shape = RoundedCornerShape(18.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = LumoColors.Accent,
                    contentColor = Color(0xFF041019),
                    disabledContainerColor = LumoColors.Accent.copy(alpha = 0.4f)
                )
            ) {
                QrCodeIcon(color = Color(0xFF041019), modifier = Modifier.size(20.dp))
                Spacer(Modifier.width(10.dp))
                Text(
                    text = "Scan Lumo QR",
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold
                )
            }

            OutlinedButton(
                onClick = onEnterManually,
                enabled = !isPairing,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp),
                shape = RoundedCornerShape(18.dp),
                border = BorderStroke(1.dp, LumoColors.Border),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = LumoColors.Card,
                    contentColor = LumoColors.TextPrimary
                )
            ) {
                KeyboardIcon(color = LumoColors.TextSecondary, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(10.dp))
                Text(
                    text = "Enter manually",
                    fontSize = 15.sp,
                    fontWeight = FontWeight.Medium
                )
            }

            Spacer(Modifier.height(4.dp))
            Text(
                text = "Local Wi-Fi only · Zero cloud · Zero tracking",
                color = LumoColors.TextMuted,
                fontSize = 12.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth()
            )
        }
    }
}

@Composable
private fun PairedView(
    pc: PairedPc,
    connectionState: ConnectionState,
    notice: Pair<String, Boolean>?,
    onTestConnection: () -> Unit,
    onSendFile: () -> Unit,
    onSendClipboard: () -> Unit,
    onUnpair: () -> Unit
) {
    val dotColor = when (connectionState) {
        is ConnectionState.Ready -> LumoColors.Success
        is ConnectionState.Checking -> LumoColors.Accent
        is ConnectionState.Offline -> LumoColors.Danger
    }
    val statusText = when (connectionState) {
        is ConnectionState.Ready -> "Ready"
        is ConnectionState.Checking -> "Checking…"
        is ConnectionState.Offline -> "Offline"
    }
    val endpointText = when (connectionState) {
        is ConnectionState.Ready -> "${connectionState.host}:${connectionState.port}"
        else -> if (pc.lastIp.isNotBlank()) "${pc.lastIp}:${pc.port}" else "Searching LAN…"
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .statusBarsPadding()
            .navigationBarsPadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 20.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        // Minimal header
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            LumoLogoMark(modifier = Modifier.size(40.dp))
            Column {
                Text(
                    text = "Lumo Drop",
                    color = LumoColors.TextPrimary,
                    fontSize = 20.sp,
                    fontWeight = FontWeight.Bold
                )
                Text(
                    text = "Connected companion",
                    color = LumoColors.TextSecondary,
                    fontSize = 12.sp
                )
            }
        }

        Spacer(Modifier.height(4.dp))

        // Live paired PC bento card
        LumoBentoCard(
            modifier = Modifier.fillMaxWidth(),
            borderColor = if (connectionState is ConnectionState.Ready) {
                LumoColors.Success.copy(alpha = 0.28f)
            } else {
                LumoColors.Border
            }
        ) {
            Column(
                modifier = Modifier.padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.weight(1f)
                    ) {
                        Surface(
                            shape = RoundedCornerShape(14.dp),
                            color = LumoColors.AccentTint,
                            modifier = Modifier.size(46.dp)
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                MonitorIcon(color = LumoColors.Accent, modifier = Modifier.size(24.dp))
                            }
                        }
                        Spacer(Modifier.width(14.dp))
                        Column {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(7.dp)
                            ) {
                                Box(
                                    modifier = Modifier
                                        .size(8.dp)
                                        .clip(CircleShape)
                                        .background(dotColor)
                                )
                                Text(
                                    text = pc.pcName,
                                    color = LumoColors.TextPrimary,
                                    fontSize = 17.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                                Text(
                                    text = "· $statusText",
                                    color = dotColor,
                                    fontSize = 13.sp,
                                    fontWeight = FontWeight.Medium
                                )
                            }
                            Spacer(Modifier.height(3.dp))
                            Text(
                                text = endpointText,
                                color = LumoColors.TextSecondary,
                                fontSize = 13.sp
                            )
                        }
                    }

                    if (connectionState is ConnectionState.Ready) {
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = LumoColors.SuccessTint
                        ) {
                            Text(
                                text = "${connectionState.latencyMs} ms",
                                color = LumoColors.Success,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp)
                            )
                        }
                    }
                }

                if (connectionState is ConnectionState.Checking) {
                    LumoWavyProgressBar(
                        progress = 0f,
                        indeterminate = true,
                        isSuccess = false,
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(14.dp)
                    )
                }

                if (connectionState is ConnectionState.Offline) {
                    Text(
                        text = connectionState.reason,
                        color = LumoColors.Danger,
                        fontSize = 12.5.sp,
                        lineHeight = 18.sp
                    )
                }
            }
        }

        notice?.let { (msg, isError) ->
            NoticePill(msg = msg, isError = isError)
        }

        // Primary actions bento row
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            ActionTile(
                label = "Send file",
                subtitle = "Photos, docs, any size",
                accent = LumoColors.Accent,
                modifier = Modifier.weight(1f),
                onClick = onSendFile,
                icon = { FileUploadIcon(color = LumoColors.Accent, modifier = Modifier.size(22.dp)) }
            )
            ActionTile(
                label = "Send clipboard",
                subtitle = "Text & links",
                accent = LumoColors.Success,
                modifier = Modifier.weight(1f),
                onClick = onSendClipboard,
                icon = { ClipboardIcon(color = LumoColors.Success, modifier = Modifier.size(22.dp)) }
            )
        }

        // Utility row: Test connection + Unpair
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            OutlinedButton(
                onClick = onTestConnection,
                modifier = Modifier
                    .weight(1f)
                    .height(48.dp),
                shape = RoundedCornerShape(16.dp),
                border = BorderStroke(1.dp, LumoColors.Border),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = LumoColors.Card,
                    contentColor = LumoColors.TextPrimary
                ),
                contentPadding = PaddingValues(horizontal = 12.dp)
            ) {
                PulseIcon(color = LumoColors.Accent, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text("Test connection", fontSize = 14.sp, fontWeight = FontWeight.Medium)
            }

            OutlinedButton(
                onClick = onUnpair,
                modifier = Modifier.height(48.dp),
                shape = RoundedCornerShape(16.dp),
                border = BorderStroke(1.dp, LumoColors.Danger.copy(alpha = 0.35f)),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = LumoColors.DangerTint,
                    contentColor = LumoColors.Danger
                ),
                contentPadding = PaddingValues(horizontal = 18.dp)
            ) {
                Text("Unpair", fontSize = 14.sp, fontWeight = FontWeight.Medium)
            }
        }

        // Clear zero-friction onboarding note
        LumoBentoCard(
            modifier = Modifier.fillMaxWidth(),
            containerColor = LumoColors.CardElevated,
            borderColor = LumoColors.Border
        ) {
            Column(
                modifier = Modifier.padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "You're all set — tap Share in any app to send straight to your PC.",
                    color = LumoColors.TextPrimary,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.Medium,
                    lineHeight = 20.sp
                )
                Text(
                    text = "Tip: Add the \"Send to PC\" Quick Settings tile to beam your clipboard in one tap.",
                    color = LumoColors.TextSecondary,
                    fontSize = 12.5.sp,
                    lineHeight = 18.sp
                )
            }
        }
    }
}

@Composable
private fun ActionTile(
    label: String,
    subtitle: String,
    accent: Color,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
    icon: @Composable () -> Unit
) {
    Surface(
        onClick = onClick,
        modifier = modifier,
        shape = RoundedCornerShape(22.dp),
        color = LumoColors.Card,
        border = BorderStroke(1.dp, LumoColors.Border)
    ) {
        Column(
            modifier = Modifier.padding(18.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = accent.copy(alpha = 0.14f),
                modifier = Modifier.size(42.dp)
            ) {
                Box(contentAlignment = Alignment.Center) { icon() }
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = label,
                    color = LumoColors.TextPrimary,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold
                )
                Text(
                    text = subtitle,
                    color = LumoColors.TextSecondary,
                    fontSize = 12.sp
                )
            }
        }
    }
}

@Composable
private fun NoticePill(msg: String, isError: Boolean) {
    val fg = if (isError) LumoColors.Danger else LumoColors.Success
    val bg = if (isError) LumoColors.DangerTint else LumoColors.SuccessTint
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = bg,
        border = BorderStroke(1.dp, fg.copy(alpha = 0.35f))
    ) {
        Text(
            text = msg,
            color = fg,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp)
        )
    }
}

@Composable
private fun ManualPairDialog(
    onDismiss: () -> Unit,
    onPair: (QrPairingInfo) -> Unit
) {
    var ipPort by remember { mutableStateOf("") }
    var pin by remember { mutableStateOf("") }
    var errorText by remember { mutableStateOf<String?>(null) }

    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedBorderColor = LumoColors.Accent,
        unfocusedBorderColor = LumoColors.Border,
        focusedTextColor = LumoColors.TextPrimary,
        unfocusedTextColor = LumoColors.TextPrimary,
        cursorColor = LumoColors.Accent,
        focusedLabelColor = LumoColors.Accent,
        unfocusedLabelColor = LumoColors.TextSecondary
    )

    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = LumoColors.Card,
        titleContentColor = LumoColors.TextPrimary,
        title = { Text("Enter pairing details", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = "Copy the IP address and session PIN shown under the QR code in Lumo.",
                    color = LumoColors.TextSecondary,
                    fontSize = 13.sp
                )
                OutlinedTextField(
                    value = ipPort,
                    onValueChange = { ipPort = it; errorText = null },
                    label = { Text("PC IP : Port") },
                    placeholder = { Text("192.168.1.42:48321", color = LumoColors.TextMuted) },
                    singleLine = true,
                    colors = fieldColors,
                    shape = RoundedCornerShape(14.dp),
                    modifier = Modifier.fillMaxWidth()
                )
                OutlinedTextField(
                    value = pin,
                    onValueChange = { pin = it; errorText = null },
                    label = { Text("PIN") },
                    placeholder = { Text("Session PIN", color = LumoColors.TextMuted) },
                    singleLine = true,
                    colors = fieldColors,
                    shape = RoundedCornerShape(14.dp),
                    modifier = Modifier.fillMaxWidth()
                )
                errorText?.let {
                    Text(it, color = LumoColors.Danger, fontSize = 12.sp)
                }
            }
        },
        confirmButton = {
            Button(
                onClick = {
                    val info = Protocol.parseManualEndpoint(ipPort, pin)
                    if (info == null) {
                        errorText = "Enter a valid IP (e.g. 192.168.1.42:48321) and PIN."
                    } else {
                        onPair(info)
                    }
                },
                shape = RoundedCornerShape(12.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = LumoColors.Accent,
                    contentColor = Color(0xFF041019)
                )
            ) {
                Text("Pair", fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("Cancel", color = LumoColors.TextSecondary)
            }
        }
    )
}
