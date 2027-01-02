package com.lumo.drop

import android.Manifest
import android.content.pm.PackageManager
import android.view.HapticFeedbackConstants
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.NotFoundException
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import java.util.EnumMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

@Composable
fun QrScannerOverlay(
    onQrScanned: (QrPairingInfo) -> Unit,
    onEnterManually: () -> Unit,
    onClose: () -> Unit
) {
    val context = LocalContext.current
    val view = LocalView.current
    var hasPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED
        )
    }
    var permissionDenied by remember { mutableStateOf(false) }
    var invalidQrBanner by remember { mutableStateOf<String?>(null) }

    val launcher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission()
    ) { granted ->
        hasPermission = granted
        permissionDenied = !granted
    }

    LaunchedEffect(Unit) {
        if (!hasPermission) {
            launcher.launch(Manifest.permission.CAMERA)
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black)
    ) {
        if (hasPermission) {
            CameraQrPreview(
                onRawValue = { raw ->
                    val parsed = Protocol.parseQrUrl(raw)
                    if (parsed != null) {
                        view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
                        onQrScanned(parsed)
                        true
                    } else {
                        invalidQrBanner = "That QR code isn't from Lumo Drop"
                        false
                    }
                }
            )
            ScannerReticleOverlay()
        } else {
            Column(
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(horizontal = 32.dp),
                horizontalAlignment = Alignment.CenterHorizontally
            ) {
                LumoLogoMark(modifier = Modifier.size(64.dp))
                Spacer(Modifier.height(20.dp))
                Text(
                    text = if (permissionDenied) "Camera permission needed" else "Starting camera…",
                    color = LumoColors.TextPrimary,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center
                )
                Spacer(Modifier.height(8.dp))
                Text(
                    text = "Allow camera access to scan Lumo's QR code, or enter your PC IP and PIN manually.",
                    color = LumoColors.TextSecondary,
                    fontSize = 14.sp,
                    textAlign = TextAlign.Center,
                    lineHeight = 20.sp
                )
                Spacer(Modifier.height(24.dp))
                if (permissionDenied) {
                    Button(
                        onClick = { launcher.launch(Manifest.permission.CAMERA) },
                        shape = RoundedCornerShape(16.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = LumoColors.Accent,
                            contentColor = Color(0xFF041019)
                        )
                    ) {
                        Text("Allow camera", fontWeight = FontWeight.SemiBold)
                    }
                }
            }
        }

        // Top header bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .statusBarsPadding()
                .padding(horizontal = 20.dp, vertical = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Text(
                text = "Scan Lumo QR",
                color = LumoColors.TextPrimary,
                fontSize = 18.sp,
                fontWeight = FontWeight.SemiBold
            )
            Box(
                modifier = Modifier
                    .size(40.dp)
                    .clip(CircleShape)
                    .background(Color(0x9914161D))
                    .clickable(onClick = onClose),
                contentAlignment = Alignment.Center
            ) {
                CloseIcon(color = LumoColors.TextPrimary)
            }
        }

        // Bottom hint & manual fallback
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 24.dp, vertical = 28.dp),
            horizontalAlignment = Alignment.CenterHorizontally
        ) {
            invalidQrBanner?.let { msg ->
                LumoBentoCard(
                    containerColor = Color(0xDD1A1416),
                    borderColor = LumoColors.Danger.copy(alpha = 0.4f),
                    cornerRadius = 14.dp,
                    modifier = Modifier.padding(bottom = 14.dp)
                ) {
                    Text(
                        text = msg,
                        color = LumoColors.Danger,
                        fontSize = 13.sp,
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp)
                    )
                }
            }
            Text(
                text = "Open File Shelf → Phone Drop on your PC",
                color = Color(0xFFE5E7EB),
                fontSize = 14.sp,
                fontWeight = FontWeight.Medium,
                textAlign = TextAlign.Center
            )
            Spacer(Modifier.height(10.dp))
            TextButton(onClick = onEnterManually) {
                Text(
                    text = "Enter manually instead",
                    color = LumoColors.Accent,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold
                )
            }
        }
    }
}

@Composable
private fun CameraQrPreview(onRawValue: (String) -> Boolean) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val analyzerExecutor = remember { Executors.newSingleThreadExecutor() }
    val accepted = remember { AtomicBoolean(false) }

    val reader = remember {
        MultiFormatReader().apply {
            setHints(
                EnumMap<DecodeHintType, Any>(DecodeHintType::class.java).apply {
                    put(DecodeHintType.POSSIBLE_FORMATS, listOf(BarcodeFormat.QR_CODE))
                    put(DecodeHintType.TRY_HARDER, true)
                }
            )
        }
    }

    val previewView = remember {
        PreviewView(context).apply {
            implementationMode = PreviewView.ImplementationMode.COMPATIBLE
            scaleType = PreviewView.ScaleType.FILL_CENTER
        }
    }

    DisposableEffect(lifecycleOwner) {
        val mainExecutor = ContextCompat.getMainExecutor(context)
        val cameraProviderFuture = ProcessCameraProvider.getInstance(context)
        var providerRef: ProcessCameraProvider? = null

        cameraProviderFuture.addListener({
            val provider = runCatching { cameraProviderFuture.get() }.getOrNull() ?: return@addListener
            providerRef = provider
            val preview = Preview.Builder().build().also {
                it.surfaceProvider = previewView.surfaceProvider
            }
            val analysis = ImageAnalysis.Builder()
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .build()
                .also { imageAnalysis ->
                    imageAnalysis.setAnalyzer(analyzerExecutor) { image ->
                        if (accepted.get()) {
                            image.close()
                            return@setAnalyzer
                        }
                        val decoded = decodeQrFromImage(reader, image)
                        image.close()
                        if (decoded != null) {
                            mainExecutor.execute {
                                if (!accepted.get() && onRawValue(decoded)) {
                                    accepted.set(true)
                                }
                            }
                        }
                    }
                }
            runCatching {
                provider.unbindAll()
                provider.bindToLifecycle(
                    lifecycleOwner,
                    CameraSelector.DEFAULT_BACK_CAMERA,
                    preview,
                    analysis
                )
            }
        }, mainExecutor)

        onDispose {
            runCatching { providerRef?.unbindAll() }
            analyzerExecutor.shutdownNow()
        }
    }

    AndroidView(
        factory = { previewView },
        modifier = Modifier.fillMaxSize()
    )
}

private fun decodeQrFromImage(reader: MultiFormatReader, image: ImageProxy): String? {
    return try {
        val yPlane = image.planes.firstOrNull() ?: return null
        val buffer = yPlane.buffer
        val data = ByteArray(buffer.remaining())
        buffer.get(data)
        val rowStride = yPlane.rowStride
        val width = image.width
        val height = image.height

        // Compact tightly if rowStride has padding
        val luminance = if (rowStride == width) {
            data
        } else {
            ByteArray(width * height).also { out ->
                for (row in 0 until height) {
                    val srcOffset = row * rowStride
                    val dstOffset = row * width
                    if (srcOffset + width <= data.size) {
                        System.arraycopy(data, srcOffset, out, dstOffset, width)
                    }
                }
            }
        }

        val source = PlanarYUVLuminanceSource(
            luminance, width, height, 0, 0, width, height, false
        )
        val bitmap = BinaryBitmap(HybridBinarizer(source))
        try {
            reader.decodeWithState(bitmap).text
        } catch (_: NotFoundException) {
            // Try inverted QR (light-on-dark screens)
            reader.decodeWithState(BinaryBitmap(HybridBinarizer(source.invert()))).text
        } finally {
            reader.reset()
        }
    } catch (_: Exception) {
        null
    }
}

@Composable
private fun ScannerReticleOverlay() {
    val infinite = rememberInfiniteTransition(label = "scan_line")
    val lineFrac by infinite.animateFloat(
        initialValue = 0.08f,
        targetValue = 0.92f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1900),
            repeatMode = RepeatMode.Reverse
        ),
        label = "line_frac"
    )

    Canvas(modifier = Modifier.fillMaxSize()) {
        val frameSize = (size.minDimension * 0.66f).coerceAtMost(280.dp.toPx())
        val left = (size.width - frameSize) / 2f
        val top = (size.height - frameSize) / 2f - 20.dp.toPx()
        val right = left + frameSize
        val bottom = top + frameSize
        val corner = 24.dp.toPx()

        val holePath = Path().apply {
            addRoundRect(
                RoundRect(
                    rect = Rect(left, top, right, bottom),
                    cornerRadius = CornerRadius(corner, corner)
                )
            )
        }
        clipPath(holePath, clipOp = ClipOp.Difference) {
            drawRect(Color(0xAA07080C))
        }

        // Crisp sky-blue corner brackets
        val bLen = 28.dp.toPx()
        val sw = 3.5.dp.toPx()
        val c = LumoColors.Accent
        // Top-left
        drawLine(c, Offset(left, top + bLen), Offset(left, top + corner * 0.6f), sw, StrokeCap.Round)
        drawLine(c, Offset(left + corner * 0.6f, top), Offset(left + bLen, top), sw, StrokeCap.Round)
        // Top-right
        drawLine(c, Offset(right - bLen, top), Offset(right - corner * 0.6f, top), sw, StrokeCap.Round)
        drawLine(c, Offset(right, top + corner * 0.6f), Offset(right, top + bLen), sw, StrokeCap.Round)
        // Bottom-left
        drawLine(c, Offset(left, bottom - bLen), Offset(left, bottom - corner * 0.6f), sw, StrokeCap.Round)
        drawLine(c, Offset(left + corner * 0.6f, bottom), Offset(left + bLen, bottom), sw, StrokeCap.Round)
        // Bottom-right
        drawLine(c, Offset(right - bLen, bottom), Offset(right - corner * 0.6f, bottom), sw, StrokeCap.Round)
        drawLine(c, Offset(right, bottom - corner * 0.6f), Offset(right, bottom - bLen), sw, StrokeCap.Round)

        // Animated scan beam inside viewfinder
        val scanY = top + frameSize * lineFrac
        drawLine(
            color = LumoColors.Accent.copy(alpha = 0.28f),
            start = Offset(left + 16.dp.toPx(), scanY),
            end = Offset(right - 16.dp.toPx(), scanY),
            strokeWidth = 6.dp.toPx(),
            cap = StrokeCap.Round
        )
        drawLine(
            color = LumoColors.Accent,
            start = Offset(left + 18.dp.toPx(), scanY),
            end = Offset(right - 18.dp.toPx(), scanY),
            strokeWidth = 2.dp.toPx(),
            cap = StrokeCap.Round
        )
    }
}
