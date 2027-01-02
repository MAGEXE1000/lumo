package com.lumo.drop

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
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
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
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
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

sealed interface ConnectionState {
    data object Checking : ConnectionState
    data class Ready(val host: String, val port: Int, val latencyMs: Long, val viaUdp: Boolean) : ConnectionState
    data class Offline(val reason: String) : ConnectionState
}

private data class UpdateBannerState(
    val info: AppUpdateInfo,
    val downloading: Boolean = false,
    val progress: Float = 0f,
    val downloadedApk: File? = null,
    val needsInstallPermission: Boolean = false,
    val error: String? = null
)

class MainActivity : ComponentActivity() {
    companion object {
        const val EXTRA_OPEN_SCANNER = "com.lumo.drop.EXTRA_OPEN_SCANNER"
    }

    private var pendingDeepLink by mutableStateOf<Pair<Long, QrPairingInfo>?>(null)
    private var openScannerRequest by mutableStateOf(0L)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        // Ensure Direct Share shortcut stays pushed if already paired
        PrefsStore.load(this)?.let { PrefsStore.pushDirectShareShortcut(this, it) }
        handleIncomingIntent(intent)

        setContent {
            LumoTheme {
                MainScreen(
                    pendingDeepLink = pendingDeepLink,
                    onDeepLinkConsumed = { pendingDeepLink = null },
                    openScannerRequest = openScannerRequest,
                    onOpenScannerConsumed = { openScannerRequest = 0L }
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIncomingIntent(intent)
    }

    private fun handleIncomingIntent(intent: Intent?) {
        if (intent?.getBooleanExtra(EXTRA_OPEN_SCANNER, false) == true) {
            openScannerRequest = System.nanoTime()
        }
        if (intent?.action != Intent.ACTION_VIEW) return
        val data = intent.dataString ?: return
        val info = Protocol.parsePairDeepLink(data) ?: return
        pendingDeepLink = System.nanoTime() to info
    }
}

@Composable
private fun MainScreen(
    pendingDeepLink: Pair<Long, QrPairingInfo>? = null,
    onDeepLinkConsumed: () -> Unit = {},
    openScannerRequest: Long = 0L,
    onOpenScannerConsumed: () -> Unit = {}
) {
    val context = LocalContext.current
    val view = LocalView.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val transferState by TransferManager.state.collectAsState()

    var pairedPc by remember { mutableStateOf(PrefsStore.load(context)) }
    var requireQrScan by remember { mutableStateOf(PrefsStore.requiresQrScan(context)) }
    var connectionState by remember { mutableStateOf<ConnectionState>(ConnectionState.Checking) }
    var showScanner by remember { mutableStateOf(false) }
    var showManualDialog by remember { mutableStateOf(false) }
    var showUnpairConfirm by remember { mutableStateOf(false) }
    var isPairing by remember { mutableStateOf(false) }
    var statusNotice by remember { mutableStateOf<Pair<String, Boolean>?>(null) } // message to isError
    var autoSearching by remember { mutableStateOf(false) }
    var updateState by remember { mutableStateOf<UpdateBannerState?>(null) }

    fun triggerUpdateInstall(info: AppUpdateInfo, autoTriggered: Boolean) {
        if (updateState?.downloading == true) return
        val existing = updateState?.downloadedApk?.takeIf { it.exists() && it.length() > 16 * 1024L }
        if (existing != null) {
            if (AppUpdater.launchInstaller(context, existing)) {
                updateState = updateState?.copy(needsInstallPermission = false, error = null)
            } else {
                updateState = updateState?.copy(needsInstallPermission = true, error = null)
                if (!autoTriggered) {
                    AppUpdater.openUnknownSourcesSettings(context)
                }
            }
            return
        }

        updateState = UpdateBannerState(info = info, downloading = true, progress = 0f)
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                AppUpdater.downloadApk(context, info) { p ->
                    updateState = updateState?.copy(progress = p)
                }
            }
            res.onSuccess { apkFile ->
                val launched = AppUpdater.launchInstaller(context, apkFile)
                updateState = UpdateBannerState(
                    info = info,
                    downloading = false,
                    progress = 1f,
                    downloadedApk = apkFile,
                    needsInstallPermission = !launched,
                    error = null
                )
                if (!launched && !autoTriggered) {
                    AppUpdater.openUnknownSourcesSettings(context)
                }
            }.onFailure { err ->
                updateState = UpdateBannerState(
                    info = info,
                    downloading = false,
                    error = err.message ?: "Download failed"
                )
            }
        }
    }

    fun handleDiscoveredUpdate(
        host: String,
        port: Int,
        token: String,
        apkVersionCode: Int?,
        apkVersionName: String?,
        apkPath: String?
    ) {
        val offer = AppUpdater.extractUpdate(
            host = host,
            port = port,
            token = token,
            apkVersionCode = apkVersionCode,
            apkVersionName = apkVersionName,
            apkPath = apkPath
        ) ?: return

        if (updateState?.info?.versionCode != offer.versionCode) {
            updateState = UpdateBannerState(info = offer)
        }
        if (AppUpdater.claimSessionAutoUpdate(offer.versionCode)) {
            triggerUpdateInstall(offer, autoTriggered = true)
        }
    }

    val notifPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission()
    ) { /* optional — transfers still run cleanly without notification permission */ }

    LaunchedEffect(pairedPc?.pcId) {
        if (pairedPc != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                context, Manifest.permission.POST_NOTIFICATIONS
            ) == PackageManager.PERMISSION_GRANTED
            if (!granted) {
                notifPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }

    fun runConnectionCheck(pc: PairedPc, silent: Boolean = false) {
        if (!silent) {
            connectionState = ConnectionState.Checking
        }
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
                handleDiscoveredUpdate(
                    host = hit.host,
                    port = hit.port,
                    token = pc.token,
                    apkVersionCode = hit.apkVersionCode,
                    apkVersionName = hit.apkVersionName,
                    apkPath = hit.apkPath
                )
            }.onFailure { err ->
                if (err is UnpairedException) {
                    PrefsStore.clear(context, requireQrScan = true)
                    pairedPc = null
                    requireQrScan = true
                    statusNotice = "Unpaired on PC — Scan QR code to pair again" to true
                } else {
                    connectionState = ConnectionState.Offline(
                        err.message ?: "PC offline or unreachable"
                    )
                }
            }
        }
    }

    fun performPair(info: QrPairingInfo) {
        if (isPairing) return
        showScanner = false
        showManualDialog = false
        isPairing = true
        statusNotice = null
        scope.launch {
            val res = try {
                withContext(Dispatchers.IO) { LumoClient.pair(info) }
            } finally {
                isPairing = false
            }
            res.onSuccess { pc ->
                PrefsStore.save(context, pc)
                pairedPc = pc
                requireQrScan = false
                connectionState = ConnectionState.Ready(
                    host = info.host,
                    port = pc.port,
                    latencyMs = 1L,
                    viaUdp = false
                )
                view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
                statusNotice = "Paired with ${pc.pcName} — Tap Share anywhere!" to false
                handleDiscoveredUpdate(
                    host = info.host,
                    port = pc.port,
                    token = pc.token,
                    apkVersionCode = pc.apkVersionCode,
                    apkVersionName = pc.apkVersionName,
                    apkPath = pc.apkPath
                )
                runConnectionCheck(pc, silent = true)
            }.onFailure { err ->
                statusNotice = (err.message ?: "Pairing failed") to true
            }
        }
    }

    val filePicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments()
    ) { uris: List<Uri> ->
        if (uris.isNotEmpty()) {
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

    LaunchedEffect(openScannerRequest) {
        if (openScannerRequest > 0L) {
            onOpenScannerConsumed()
            pairedPc = PrefsStore.load(context)
            requireQrScan = PrefsStore.requiresQrScan(context)
            statusNotice = null
            showScanner = true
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

    // Re-verify silently on ON_RESUME so unpairing on PC syncs immediately with zero Ready flicker,
    // and auto-resume pending APK install if user just granted unknown-app-sources permission.
    DisposableEffect(lifecycleOwner, pairedPc?.pcId) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                val latest = PrefsStore.load(context)
                requireQrScan = PrefsStore.requiresQrScan(context)
                if (latest == null && pairedPc != null) {
                    pairedPc = null
                    statusNotice = "Unpaired on PC — Scan QR code to pair again" to true
                } else if (latest != null) {
                    pairedPc = latest
                    runConnectionCheck(latest, silent = true)
                }
                val pending = updateState
                if (pending != null && pending.needsInstallPermission && pending.downloadedApk != null &&
                    AppUpdater.canRequestPackageInstalls(context)
                ) {
                    if (AppUpdater.launchInstaller(context, pending.downloadedApk)) {
                        updateState = pending.copy(needsInstallPermission = false)
                    }
                }
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    // Zero-second-scan auto-pair loop: ONLY runs on first-time setup (`!requireQrScan`).
    // After unpairing on PC or phone, requireQrScan == true forces a fresh QR scan!
    LaunchedEffect(pairedPc, requireQrScan, showScanner, showManualDialog, isPairing, pendingDeepLink, lifecycleOwner) {
        if (pairedPc != null || requireQrScan || showScanner || showManualDialog || isPairing || pendingDeepLink != null) {
            autoSearching = false
            return@LaunchedEffect
        }
        lifecycleOwner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            autoSearching = true
            try {
                while (isActive && pairedPc == null && !requireQrScan && !showScanner && !showManualDialog && !isPairing) {
                    val found = withContext(Dispatchers.IO) {
                        LumoClient.discoverPairingPc(timeoutMs = 1000L)
                    }
                    val pin = found?.pin
                    if (found != null && !pin.isNullOrBlank()) {
                        autoSearching = false
                        performPair(QrPairingInfo(found.host, found.port, pin))
                        return@repeatOnLifecycle
                    } else {
                        delay(200L)
                    }
                }
            } finally {
                autoSearching = false
            }
        }
    }

    // Pure AMOLED black background — zero blue gradients
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(LumoColors.Bg)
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
                    activeTransfer = transferState.takeIf { it.isActive },
                    updateState = updateState,
                    notice = statusNotice,
                    onClickUpdate = {
                        val st = updateState ?: return@PairedView
                        if (st.needsInstallPermission && !AppUpdater.canRequestPackageInstalls(context)) {
                            AppUpdater.openUnknownSourcesSettings(context)
                        } else {
                            triggerUpdateInstall(st.info, autoTriggered = false)
                        }
                    },
                    onOpenActiveTransfer = {
                        context.startActivity(
                            Intent(context, ShareReceiverActivity::class.java).apply {
                                putExtra(ShareReceiverActivity.EXTRA_ATTACH_ONLY, true)
                                addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
                            }
                        )
                    },
                    onCancelActiveTransfer = { TransferManager.cancelActive() },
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
            title = { Text("Unpair ${pairedPc?.pcName ?: "PC"}?", style = MaterialTheme.typography.titleLarge) },
            text = {
                Text(
                    "You can re-pair anytime by scanning the QR code in Lumo's File Shelf.",
                    style = MaterialTheme.typography.bodyMedium
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        showUnpairConfirm = false
                        PrefsStore.clear(context, requireQrScan = true)
                        pairedPc = null
                        requireQrScan = true
                        statusNotice = null
                    }
                ) {
                    Text("Unpair", color = LumoColors.Danger, style = MaterialTheme.typography.labelLarge)
                }
            },
            dismissButton = {
                TextButton(onClick = { showUnpairConfirm = false }) {
                    Text("Cancel", color = LumoColors.TextSecondary, style = MaterialTheme.typography.labelLarge)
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
            LumoLogoMark(modifier = Modifier.size(92.dp))
            Spacer(Modifier.height(26.dp))
            Text(
                text = "Drop",
                color = LumoColors.TextPrimary,
                style = MaterialTheme.typography.displaySmall
            )
            Spacer(Modifier.height(8.dp))
            Text(
                text = "Pair once, share from anywhere",
                color = LumoColors.TextSecondary,
                style = MaterialTheme.typography.bodyLarge,
                textAlign = TextAlign.Center
            )
            Spacer(Modifier.height(26.dp))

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
                            style = MaterialTheme.typography.titleSmall
                        )
                        Spacer(Modifier.height(14.dp))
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
                        borderColor = LumoColors.Border
                    ) {
                        Column(
                            modifier = Modifier.padding(horizontal = 20.dp, vertical = 16.dp),
                            horizontalAlignment = Alignment.CenterHorizontally
                        ) {
                            Text(
                                text = "Finding your PC on Wi-Fi…",
                                color = LumoColors.TextPrimary,
                                style = MaterialTheme.typography.titleSmall
                            )
                            Spacer(Modifier.height(12.dp))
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
            val scanSrc = remember { MutableInteractionSource() }
            Button(
                onClick = onScanQr,
                enabled = !isPairing,
                interactionSource = scanSrc,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(56.dp)
                    .tactilePress(scanSrc),
                shape = RoundedCornerShape(18.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = LumoColors.Accent,
                    contentColor = LumoColors.OnAccent,
                    disabledContainerColor = LumoColors.Accent.copy(alpha = 0.4f)
                )
            ) {
                QrCodeIcon(color = LumoColors.OnAccent, modifier = Modifier.size(20.dp))
                Spacer(Modifier.width(10.dp))
                Text(
                    text = "Scan QR",
                    style = MaterialTheme.typography.titleMedium
                )
            }

            val manualSrc = remember { MutableInteractionSource() }
            OutlinedButton(
                onClick = onEnterManually,
                enabled = !isPairing,
                interactionSource = manualSrc,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp)
                    .tactilePress(manualSrc),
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
                    style = MaterialTheme.typography.bodyLarge
                )
            }

            Spacer(Modifier.height(4.dp))
            Text(
                text = "Local Wi-Fi only · Zero cloud · Zero tracking",
                color = LumoColors.TextMuted,
                style = MaterialTheme.typography.labelMedium,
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
    activeTransfer: TransferUiState?,
    updateState: UpdateBannerState?,
    notice: Pair<String, Boolean>?,
    onClickUpdate: () -> Unit,
    onOpenActiveTransfer: () -> Unit,
    onCancelActiveTransfer: () -> Unit,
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
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Minimal AMOLED header
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            LumoLogoMark(modifier = Modifier.size(40.dp))
            Column {
                Text(
                    text = "Drop",
                    color = LumoColors.TextPrimary,
                    style = MaterialTheme.typography.headlineSmall
                )
                Text(
                    text = "Paired with ${pc.pcName}",
                    color = LumoColors.TextSecondary,
                    style = MaterialTheme.typography.bodySmall
                )
            }
        }

        Spacer(Modifier.height(2.dp))

        // Live paired PC bento card
        LumoBentoCard(
            modifier = Modifier.fillMaxWidth(),
            borderColor = if (connectionState is ConnectionState.Ready) {
                LumoColors.Success.copy(alpha = 0.25f)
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
                                    style = MaterialTheme.typography.titleMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                                Text(
                                    text = "· $statusText",
                                    color = dotColor,
                                    style = MaterialTheme.typography.labelMedium
                                )
                            }
                            Spacer(Modifier.height(2.dp))
                            Text(
                                text = endpointText,
                                color = LumoColors.TextSecondary,
                                style = MaterialTheme.typography.bodySmall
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
                                style = MaterialTheme.typography.labelMedium,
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
                        style = MaterialTheme.typography.bodySmall
                    )
                }
            }
        }

        // Sleek monochrome LAN update pill ("Update available · v<ver>")
        updateState?.let { upd ->
            val src = remember { MutableInteractionSource() }
            Surface(
                onClick = onClickUpdate,
                interactionSource = src,
                modifier = Modifier
                    .fillMaxWidth()
                    .tactilePress(src),
                shape = RoundedCornerShape(18.dp),
                color = LumoColors.CardElevated,
                border = BorderStroke(1.dp, LumoColors.BorderAccent)
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = "Update available · v${upd.info.versionName}",
                                color = LumoColors.TextPrimary,
                                style = MaterialTheme.typography.titleSmall,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                            Text(
                                text = when {
                                    upd.downloading -> "Downloading over local Wi-Fi…"
                                    upd.needsInstallPermission -> "Allow \"Install unknown apps\" for Drop to update"
                                    upd.error != null -> upd.error
                                    upd.downloadedApk != null -> "Ready — tap to install"
                                    else -> "Tap to download & install over Wi-Fi"
                                },
                                color = if (upd.error != null) LumoColors.Danger else LumoColors.TextSecondary,
                                style = MaterialTheme.typography.bodySmall
                            )
                        }
                        Spacer(Modifier.width(10.dp))
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = LumoColors.Accent
                        ) {
                            Text(
                                text = when {
                                    upd.downloading -> "${(upd.progress * 100f).toInt()}%"
                                    upd.needsInstallPermission -> "Allow"
                                    else -> "Install"
                                },
                                color = LumoColors.OnAccent,
                                style = MaterialTheme.typography.labelMedium,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp)
                            )
                        }
                    }
                    if (upd.downloading) {
                        LumoWavyProgressBar(
                            progress = upd.progress,
                            indeterminate = upd.progress <= 0.01f,
                            isSuccess = false,
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(12.dp)
                        )
                    }
                }
            }
        }

        // Compact live background transfer strip (tap to reopen pill / cancel)
        activeTransfer?.let { tx ->
            LumoBentoCard(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(onClick = onOpenActiveTransfer),
                containerColor = LumoColors.CardElevated,
                borderColor = LumoColors.BorderAccent,
                cornerRadius = 18.dp
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = tx.title,
                                color = LumoColors.TextPrimary,
                                style = MaterialTheme.typography.titleSmall,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                            Text(
                                text = buildString {
                                    append(tx.subtitle)
                                    tx.speedLabel?.let { append(" · ").append(it) }
                                    tx.percentLabel?.let { append(" · ").append(it) }
                                },
                                color = LumoColors.TextSecondary,
                                style = MaterialTheme.typography.bodySmall,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        Spacer(Modifier.width(10.dp))
                        TextButton(
                            onClick = onCancelActiveTransfer,
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp)
                        ) {
                            Text(
                                text = "Cancel",
                                color = LumoColors.Danger,
                                style = MaterialTheme.typography.labelMedium
                            )
                        }
                    }
                    LumoWavyProgressBar(
                        progress = tx.progress,
                        indeterminate = tx.indeterminate,
                        isSuccess = false,
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(12.dp)
                    )
                }
            }
        }

        notice?.let { (msg, isError) ->
            NoticePill(msg = msg, isError = isError)
        }

        // Primary actions bento row (pure AMOLED monochrome cards)
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            ActionTile(
                label = "Send file",
                subtitle = "Photos, docs, any size",
                modifier = Modifier.weight(1f),
                onClick = onSendFile,
                icon = { FileUploadIcon(color = LumoColors.Accent, modifier = Modifier.size(22.dp)) }
            )
            ActionTile(
                label = "Send clipboard",
                subtitle = "Text & links",
                modifier = Modifier.weight(1f),
                onClick = onSendClipboard,
                icon = { ClipboardIcon(color = LumoColors.Accent, modifier = Modifier.size(22.dp)) }
            )
        }

        // Utility row: Test connection + Unpair
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            val testSrc = remember { MutableInteractionSource() }
            OutlinedButton(
                onClick = onTestConnection,
                interactionSource = testSrc,
                modifier = Modifier
                    .weight(1f)
                    .height(48.dp)
                    .tactilePress(testSrc),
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
                Text("Test connection", style = MaterialTheme.typography.labelLarge)
            }

            val unpairSrc = remember { MutableInteractionSource() }
            OutlinedButton(
                onClick = onUnpair,
                interactionSource = unpairSrc,
                modifier = Modifier
                    .height(48.dp)
                    .tactilePress(unpairSrc),
                shape = RoundedCornerShape(16.dp),
                border = BorderStroke(1.dp, LumoColors.Danger.copy(alpha = 0.35f)),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = LumoColors.DangerTint,
                    contentColor = LumoColors.Danger
                ),
                contentPadding = PaddingValues(horizontal = 18.dp)
            ) {
                Text("Unpair", style = MaterialTheme.typography.labelLarge)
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
                    style = MaterialTheme.typography.titleSmall
                )
                Text(
                    text = "Tip: Add the \"Drop clipboard\" Quick Settings tile to send your clipboard in one tap.",
                    color = LumoColors.TextSecondary,
                    style = MaterialTheme.typography.bodySmall
                )
            }
        }
    }
}

@Composable
private fun ActionTile(
    label: String,
    subtitle: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
    icon: @Composable () -> Unit
) {
    val src = remember { MutableInteractionSource() }
    Surface(
        onClick = onClick,
        interactionSource = src,
        modifier = modifier.tactilePress(src),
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
                color = LumoColors.AccentTint,
                modifier = Modifier.size(42.dp)
            ) {
                Box(contentAlignment = Alignment.Center) { icon() }
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = label,
                    color = LumoColors.TextPrimary,
                    style = MaterialTheme.typography.titleSmall
                )
                Text(
                    text = subtitle,
                    color = LumoColors.TextSecondary,
                    style = MaterialTheme.typography.bodySmall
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
            style = MaterialTheme.typography.bodySmall,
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
        title = { Text("Enter pairing details", style = MaterialTheme.typography.titleLarge) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = "Copy the IP address and session PIN shown under the QR code in Lumo.",
                    color = LumoColors.TextSecondary,
                    style = MaterialTheme.typography.bodySmall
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
                    Text(it, color = LumoColors.Danger, style = MaterialTheme.typography.bodySmall)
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
                    contentColor = LumoColors.OnAccent
                )
            ) {
                Text("Pair", style = MaterialTheme.typography.labelLarge)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("Cancel", color = LumoColors.TextSecondary, style = MaterialTheme.typography.labelLarge)
            }
        }
    )
}
