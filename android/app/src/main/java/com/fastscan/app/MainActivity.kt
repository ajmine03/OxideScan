package com.fastscan.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.fastscan.app.native.FastScanNative
import java.io.File
import java.text.SimpleDateFormat
import java.util.*
import java.util.concurrent.Executors

private val TealPrimary = Color(0xFF0F766E)
private val TealContainer = Color(0xFFCCFBF1)
private val SurfaceBg = Color(0xFFF6F8F8)

enum class AppTab { HOME, TOOLS, SETTINGS }
enum class ScanMode(val label: String) { SINGLE("Single"), BATCH("Batch"), ID_CARD("ID Card"), COLLAGE("Collage") }

data class ToolItem(
    val title: String,
    val subtitle: String,
    val icon: ImageVector,
    val mode: ScanMode = ScanMode.SINGLE,
    val defaultFilter: Int = FastScanNative.FILTER_BW,
    val hd: Boolean = false
)

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            MaterialTheme(
                colorScheme = lightColorScheme(
                    primary = TealPrimary,
                    onPrimary = Color.White,
                    primaryContainer = TealContainer,
                    background = SurfaceBg,
                    surface = Color.White
                )
            ) {
                FastScanApp()
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FastScanApp() {
    val context = LocalContext.current
    val scansDir = remember { File(context.filesDir, "scans").apply { mkdirs() } }
    val ioExecutor = remember { Executors.newSingleThreadExecutor() }

    var activeTab by remember { mutableStateOf(AppTab.HOME) }
    var searchQuery by remember { mutableStateOf("") }
    var docs by remember { mutableStateOf(loadDocs(scansDir)) }

    var defaultFilter by remember { mutableIntStateOf(FastScanNative.FILTER_BW) }
    var jpegQuality by remember { mutableIntStateOf(82) }
    var autoCrop by remember { mutableStateOf(true) }

    var showCamera by remember { mutableStateOf(false) }
    var activeMode by remember { mutableStateOf(ScanMode.SINGLE) }
    var activeHd by remember { mutableStateOf(false) }

    // Active editing session (raw JPEG bytes -> live Rust preview)
    var capturedPages by remember { mutableStateOf<List<ByteArray>>(emptyList()) }
    var previewBytes by remember { mutableStateOf<ByteArray?>(null) }
    var currentFilter by remember { mutableIntStateOf(defaultFilter) }
    var currentRotate by remember { mutableIntStateOf(0) }
    var isProcessing by remember { mutableStateOf(false) }

    var showCropScreen by remember { mutableStateOf(false) }
    var detectedQuad by remember { mutableStateOf(floatArrayOf(0.05f, 0.05f, 0.95f, 0.05f, 0.95f, 0.95f, 0.05f, 0.95f)) }
    var showPrivacyScreen by remember { mutableStateOf(false) }
    var showSignatureScreen by remember { mutableStateOf(false) }
    var renameTarget by remember { mutableStateOf<File?>(null) }
    var renameText by remember { mutableStateOf("") }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        if (granted) showCamera = true
        else Toast.makeText(context, "Camera permission required to scan", Toast.LENGTH_SHORT).show()
    }

    val openCamera: (ScanMode, Int, Boolean) -> Unit = { mode, filter, hd ->
        activeMode = mode
        currentFilter = filter
        activeHd = hd
        currentRotate = 0
        val granted = ContextCompat.checkSelfPermission(
            context, Manifest.permission.CAMERA
        ) == PackageManager.PERMISSION_GRANTED
        if (granted) showCamera = true
        else cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
    }

    // Import from gallery
    val galleryLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.GetMultipleContents()
    ) { uris ->
        if (uris.isNotEmpty()) {
            isProcessing = true
            ioExecutor.execute {
                val loaded = uris.mapNotNull { uri ->
                    context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                }
                if (loaded.isNotEmpty()) {
                    val processed = FastScanNative.scanImageToJpeg(
                        loaded.last(), autoCrop, defaultFilter, 0, activeHd, jpegQuality
                    )
                    capturedPages = loaded
                    previewBytes = processed ?: loaded.last()
                    currentFilter = defaultFilter
                    currentRotate = 0
                }
                isProcessing = false
            }
        }
    }

    if (showCamera) {
        CameraScanScreen(
            mode = activeMode,
            pageCount = capturedPages.size,
            onClose = {
                showCamera = false
                if (capturedPages.isNotEmpty() && previewBytes == null) {
                    previewBytes = capturedPages.last()
                }
            },
            onCaptured = { rawBytes ->
                isProcessing = true
                showCamera = false
                ioExecutor.execute {
                    val updated = capturedPages + rawBytes
                    val enhanced = FastScanNative.scanImageToJpeg(
                        rawBytes, autoCrop, currentFilter, currentRotate, activeHd, jpegQuality
                    )
                    capturedPages = updated
                    previewBytes = enhanced ?: rawBytes
                    isProcessing = false
                }
            }
        )
        return
    }

    if (showCropScreen && capturedPages.isNotEmpty()) {
        CropScreen(
            imageBytes = capturedPages.last(),
            initialQuad = detectedQuad,
            onCancel = { showCropScreen = false },
            onApply = { quad ->
                showCropScreen = false
                detectedQuad = quad
                val raw = capturedPages.last()
                isProcessing = true
                ioExecutor.execute {
                    previewBytes = FastScanNative.scanImageWithQuad(
                        raw, quad, currentFilter, currentRotate, activeHd, jpegQuality
                    ) ?: raw
                    isProcessing = false
                }
            }
        )
        return
    }

    if (showPrivacyScreen && previewBytes != null) {
        PrivacyToolScreen(
            imageBytes = previewBytes!!,
            onCancel = { showPrivacyScreen = false },
            onApplyRect = { x, y, w, h, mode ->
                showPrivacyScreen = false
                val src = previewBytes ?: return@PrivacyToolScreen
                isProcessing = true
                ioExecutor.execute {
                    val out = FastScanNative.applyPrivacyRect(
                        src, x, y, w, h, mode, 18, jpegQuality
                    )
                    if (out != null) {
                        previewBytes = out
                        capturedPages = capturedPages.dropLast(1) + out
                    }
                    isProcessing = false
                }
            }
        )
        return
    }

    if (showSignatureScreen && previewBytes != null) {
        SignatureScreen(
            onCancel = { showSignatureScreen = false },
            onConfirmPng = { sigPng ->
                showSignatureScreen = false
                val src = previewBytes ?: return@SignatureScreen
                isProcessing = true
                ioExecutor.execute {
                    val out = FastScanNative.stampSignatureOnJpeg(
                        src, sigPng, 0.56f, 0.78f, 0.95f, jpegQuality
                    )
                    if (out != null) {
                        previewBytes = out
                        capturedPages = capturedPages.dropLast(1) + out
                    }
                    isProcessing = false
                }
            }
        )
        return
    }

    if (previewBytes != null) {
        EditPreviewScreen(
            imageBytes = previewBytes!!,
            pageCount = capturedPages.size,
            filter = currentFilter,
            rotateDeg = currentRotate,
            hdEnabled = activeHd,
            isProcessing = isProcessing,
            onCropClick = {
                val raw = capturedPages.lastOrNull() ?: return@EditPreviewScreen
                ioExecutor.execute {
                    val q = FastScanNative.detectDocumentQuad(raw)
                    if (q != null && q.size == 8) detectedQuad = q
                    showCropScreen = true
                }
            },
            onPrivacyClick = { showPrivacyScreen = true },
            onSignClick = { showSignatureScreen = true },
            onFilterChange = { newFilter ->
                currentFilter = newFilter
                val raw = capturedPages.lastOrNull() ?: return@EditPreviewScreen
                isProcessing = true
                ioExecutor.execute {
                    previewBytes = FastScanNative.scanImageToJpeg(
                        raw, autoCrop, newFilter, currentRotate, activeHd, jpegQuality
                    ) ?: raw
                    isProcessing = false
                }
            },
            onRotate = {
                currentRotate = (currentRotate + 90) % 360
                val raw = capturedPages.lastOrNull() ?: return@EditPreviewScreen
                isProcessing = true
                ioExecutor.execute {
                    previewBytes = FastScanNative.scanImageToJpeg(
                        raw, autoCrop, currentFilter, currentRotate, activeHd, jpegQuality
                    ) ?: raw
                    isProcessing = false
                }
            },
            onToggleHd = {
                activeHd = !activeHd
                val raw = capturedPages.lastOrNull() ?: return@EditPreviewScreen
                isProcessing = true
                ioExecutor.execute {
                    previewBytes = FastScanNative.scanImageToJpeg(
                        raw, autoCrop, currentFilter, currentRotate, activeHd, jpegQuality
                    ) ?: raw
                    isProcessing = false
                }
            },
            onAddPage = { showCamera = true },
            onDiscard = {
                capturedPages = emptyList()
                previewBytes = null
            },
            onSavePdf = {
                isProcessing = true
                ioExecutor.execute {
                    val stamp = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
                    val tmpDir = File(context.cacheDir, "tmp_$stamp").apply { mkdirs() }
                    val paths = mutableListOf<String>()

                    if (activeMode == ScanMode.ID_CARD && capturedPages.size >= 2) {
                        val a4 = FastScanNative.composeIdCardA4(
                            capturedPages[0], capturedPages[1], jpegQuality
                        )
                        if (a4 != null) {
                            val f = File(tmpDir, "id_a4.jpg").apply { writeBytes(a4) }
                            paths.add(f.absolutePath)
                        }
                    } else {
                        capturedPages.forEachIndexed { idx, bytes ->
                            val proc = FastScanNative.scanImageToJpeg(
                                bytes, autoCrop, currentFilter, currentRotate, activeHd, jpegQuality
                            ) ?: bytes
                            val f = File(tmpDir, "p_$idx.jpg").apply { writeBytes(proc) }
                            paths.add(f.absolutePath)
                        }
                    }

                    val finalPaths = if (activeMode == ScanMode.COLLAGE && paths.size >= 2) {
                        val col = FastScanNative.composeCollageToJpeg(
                            paths.toTypedArray(), 2, jpegQuality
                        )
                        if (col != null) {
                            val f = File(tmpDir, "collage.jpg").apply { writeBytes(col) }
                            listOf(f.absolutePath)
                        } else paths
                    } else paths

                    val outPdf = File(scansDir, "FastScan_$stamp.pdf")
                    val err = FastScanNative.exportImagesToPdf(
                        finalPaths.toTypedArray(), outPdf.absolutePath, jpegQuality
                    )
                    tmpDir.deleteRecursively()

                    isProcessing = false
                    capturedPages = emptyList()
                    previewBytes = null
                    docs = loadDocs(scansDir)
                    (context as? ComponentActivity)?.runOnUiThread {
                        if (err.isEmpty()) {
                            Toast.makeText(context, "Saved ${outPdf.name}", Toast.LENGTH_SHORT).show()
                        } else {
                            Toast.makeText(context, "Error: $err", Toast.LENGTH_LONG).show()
                        }
                    }
                }
            }
        )
        return
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        when (activeTab) {
                            AppTab.HOME -> "FastScan"
                            AppTab.TOOLS -> "All Tools (Free)"
                            AppTab.SETTINGS -> "Settings"
                        },
                        fontWeight = FontWeight.Bold
                    )
                },
                actions = {
                    if (activeTab == AppTab.HOME) {
                        IconButton(onClick = { galleryLauncher.launch("image/*") }) {
                            Icon(Icons.Default.PhotoLibrary, contentDescription = "Import")
                        }
                    }
                }
            )
        },
        floatingActionButton = {
            FloatingActionButton(
                onClick = { openCamera(ScanMode.SINGLE, defaultFilter, false) },
                containerColor = TealPrimary,
                contentColor = Color.White,
                shape = CircleShape
            ) {
                Icon(Icons.Default.PhotoCamera, contentDescription = "Scan")
            }
        },
        bottomBar = {
            NavigationBar(containerColor = Color.White) {
                NavigationBarItem(
                    selected = activeTab == AppTab.HOME,
                    onClick = { activeTab = AppTab.HOME },
                    icon = { Icon(Icons.Default.Description, null) },
                    label = { Text("Docs") }
                )
                NavigationBarItem(
                    selected = activeTab == AppTab.TOOLS,
                    onClick = { activeTab = AppTab.TOOLS },
                    icon = { Icon(Icons.Default.GridView, null) },
                    label = { Text("Tools") }
                )
                NavigationBarItem(
                    selected = activeTab == AppTab.SETTINGS,
                    onClick = { activeTab = AppTab.SETTINGS },
                    icon = { Icon(Icons.Default.Settings, null) },
                    label = { Text("Settings") }
                )
            }
        }
    ) { padding ->
        Box(modifier = Modifier.padding(padding).fillMaxSize().background(SurfaceBg)) {
            when (activeTab) {
                AppTab.HOME -> HomeScreen(
                    docs = docs.filter { it.name.contains(searchQuery, ignoreCase = true) },
                    searchQuery = searchQuery,
                    onSearchChange = { searchQuery = it },
                    onShare = { file -> sharePdf(context, file) },
                    onRename = { file ->
                        renameTarget = file
                        renameText = file.nameWithoutExtension
                    },
                    onDelete = { file ->
                        file.delete()
                        docs = loadDocs(scansDir)
                    }
                )
                AppTab.TOOLS -> ToolsScreen(
                    onPickTool = { tool -> openCamera(tool.mode, tool.defaultFilter, tool.hd) },
                    onImportGallery = { galleryLauncher.launch("image/*") }
                )
                AppTab.SETTINGS -> SettingsScreen(
                    defaultFilter = defaultFilter,
                    onFilterChange = { defaultFilter = it },
                    jpegQuality = jpegQuality,
                    onQualityChange = { jpegQuality = it },
                    autoCrop = autoCrop,
                    onAutoCropChange = { autoCrop = it }
                )
            }
        }
    }

    if (renameTarget != null) {
        AlertDialog(
            onDismissRequest = { renameTarget = null },
            title = { Text("Rename Document") },
            text = {
                OutlinedTextField(
                    value = renameText,
                    onValueChange = { renameText = it },
                    singleLine = true,
                    label = { Text("File name") }
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    val target = renameTarget
                    val clean = renameText.trim().replace(Regex("[^a-zA-Z0-9._-]"), "_")
                    if (target != null && clean.isNotEmpty()) {
                        val dest = File(scansDir, "$clean.pdf")
                        if (!dest.exists()) target.renameTo(dest)
                        docs = loadDocs(scansDir)
                    }
                    renameTarget = null
                }) { Text("Save") }
            },
            dismissButton = {
                TextButton(onClick = { renameTarget = null }) { Text("Cancel") }
            }
        )
    }
}

@Composable
private fun HomeScreen(
    docs: List<File>,
    searchQuery: String,
    onSearchChange: (String) -> Unit,
    onShare: (File) -> Unit,
    onRename: (File) -> Unit,
    onDelete: (File) -> Unit
) {
    Column(modifier = Modifier.fillMaxSize().padding(16.dp)) {
        OutlinedTextField(
            value = searchQuery,
            onValueChange = onSearchChange,
            modifier = Modifier.fillMaxWidth(),
            placeholder = { Text("Search scanned PDFs...") },
            leadingIcon = { Icon(Icons.Default.Search, null) },
            singleLine = true,
            shape = RoundedCornerShape(14.dp)
        )
        Spacer(Modifier.height(12.dp))
        if (docs.isEmpty()) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Icon(
                        Icons.Default.DocumentScanner,
                        contentDescription = null,
                        tint = TealPrimary.copy(alpha = 0.5f),
                        modifier = Modifier.size(64.dp)
                    )
                    Spacer(Modifier.height(8.dp))
                    Text("No scans yet", fontWeight = FontWeight.SemiBold)
                    Text("Tap the camera button to scan offline & ad-free", color = Color.Gray)
                }
            }
        } else {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                items(docs, key = { it.absolutePath }) { file ->
                    Card(
                        modifier = Modifier.fillMaxWidth(),
                        colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(14.dp)
                    ) {
                        Row(
                            modifier = Modifier.padding(14.dp).fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Icon(Icons.Default.PictureAsPdf, null, tint = TealPrimary, modifier = Modifier.size(36.dp))
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                Text(file.name, fontWeight = FontWeight.SemiBold, maxLines = 1)
                                Text("${file.length() / 1024} KB • PDF", color = Color.Gray, style = MaterialTheme.typography.bodySmall)
                            }
                            IconButton(onClick = { onRename(file) }) {
                                Icon(Icons.Default.Edit, contentDescription = "Rename", tint = Color.Gray)
                            }
                            IconButton(onClick = { onShare(file) }) {
                                Icon(Icons.Default.Share, contentDescription = "Share")
                            }
                            IconButton(onClick = { onDelete(file) }) {
                                Icon(Icons.Default.Delete, contentDescription = "Delete", tint = Color.Gray)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ToolsScreen(
    onPickTool: (ToolItem) -> Unit,
    onImportGallery: () -> Unit
) {
    val tools = listOf(
        ToolItem("Single Scan", "Auto crop + B&W", Icons.Default.DocumentScanner, ScanMode.SINGLE, FastScanNative.FILTER_BW),
        ToolItem("Batch Scan", "Multi-page PDF", Icons.Default.FilterNone, ScanMode.BATCH, FastScanNative.FILTER_BW),
        ToolItem("ID Card A4", "Front + back", Icons.Default.Badge, ScanMode.ID_CARD, FastScanNative.FILTER_MAGIC_COLOR),
        ToolItem("HD Enhance", "Crisp text sharpen", Icons.Default.AutoAwesome, ScanMode.SINGLE, FastScanNative.FILTER_MAGIC_COLOR, hd = true),
        ToolItem("Magic Color", "Remove shadows", Icons.Default.WbSunny, ScanMode.SINGLE, FastScanNative.FILTER_MAGIC_COLOR),
        ToolItem("Collage Grid", "Combine pages", Icons.Default.ViewModule, ScanMode.COLLAGE, FastScanNative.FILTER_ORIGINAL),
        ToolItem("Grayscale", "Clean mono scan", Icons.Default.Gradient, ScanMode.SINGLE, FastScanNative.FILTER_GRAYSCALE),
        ToolItem("Import Photo", "From gallery", Icons.Default.PhotoLibrary)
    )

    LazyVerticalGrid(
        columns = GridCells.Fixed(2),
        modifier = Modifier.fillMaxSize().padding(16.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        items(tools) { tool ->
            Card(
                modifier = Modifier.fillMaxWidth().clickable {
                    if (tool.title == "Import Photo") onImportGallery() else onPickTool(tool)
                },
                colors = CardDefaults.cardColors(containerColor = Color.White),
                shape = RoundedCornerShape(16.dp)
            ) {
                Column(Modifier.padding(16.dp)) {
                    Box(
                        modifier = Modifier.size(44.dp).clip(RoundedCornerShape(12.dp)).background(TealContainer),
                        contentAlignment = Alignment.Center
                    ) {
                        Icon(tool.icon, null, tint = TealPrimary)
                    }
                    Spacer(Modifier.height(10.dp))
                    Text(tool.title, fontWeight = FontWeight.SemiBold)
                    Text(tool.subtitle, color = Color.Gray, style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}

@Composable
private fun SettingsScreen(
    defaultFilter: Int,
    onFilterChange: (Int) -> Unit,
    jpegQuality: Int,
    onQualityChange: (Int) -> Unit,
    autoCrop: Boolean,
    onAutoCropChange: (Boolean) -> Unit
) {
    Column(Modifier.fillMaxSize().padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Card(colors = CardDefaults.cardColors(containerColor = TealContainer), shape = RoundedCornerShape(14.dp)) {
            Row(Modifier.padding(16.dp).fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Default.VerifiedUser, null, tint = TealPrimary)
                Spacer(Modifier.width(12.dp))
                Column {
                    Text("100% Offline & Ad-Free", fontWeight = FontWeight.Bold, color = TealPrimary)
                    Text("No INTERNET permission • Zero trackers • Rust core", style = MaterialTheme.typography.bodySmall)
                }
            }
        }
        Card(colors = CardDefaults.cardColors(containerColor = Color.White), shape = RoundedCornerShape(14.dp)) {
            Row(
                Modifier.padding(16.dp).fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Text("Auto Edge Crop & Warp", fontWeight = FontWeight.Medium)
                Switch(checked = autoCrop, onCheckedChange = onAutoCropChange)
            }
        }
        Card(colors = CardDefaults.cardColors(containerColor = Color.White), shape = RoundedCornerShape(14.dp)) {
            Column(Modifier.padding(16.dp)) {
                Text("PDF Compression: $jpegQuality%", fontWeight = FontWeight.Medium)
                Spacer(Modifier.height(6.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(52 to "Compact", 78 to "Balanced", 90 to "High").forEach { (q, label) ->
                        FilterChip(
                            selected = jpegQuality == q,
                            onClick = { onQualityChange(q) },
                            label = { Text(label) }
                        )
                    }
                }
                Slider(
                    value = jpegQuality.toFloat(),
                    onValueChange = { onQualityChange(it.toInt()) },
                    valueRange = 40f..95f
                )
            }
        }
        Card(colors = CardDefaults.cardColors(containerColor = Color.White), shape = RoundedCornerShape(14.dp)) {
            Column(Modifier.padding(16.dp)) {
                Text("Default Filter", fontWeight = FontWeight.Medium)
                Spacer(Modifier.height(8.dp))
                val filters = listOf(
                    FastScanNative.FILTER_BW to "B&W",
                    FastScanNative.FILTER_MAGIC_COLOR to "Magic",
                    FastScanNative.FILTER_GRAYSCALE to "Gray",
                    FastScanNative.FILTER_LIGHTEN to "Lighten",
                    FastScanNative.FILTER_ORIGINAL to "Original"
                )
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    filters.forEach { (code, name) ->
                        FilterChip(
                            selected = defaultFilter == code,
                            onClick = { onFilterChange(code) },
                            label = { Text(name) }
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun CameraScanScreen(
    mode: ScanMode,
    pageCount: Int,
    onClose: () -> Unit,
    onCaptured: (ByteArray) -> Unit
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val imageCapture = remember { ImageCapture.Builder().setCaptureMode(ImageCapture.CAPTURE_MODE_MINIMIZE_LATENCY).build() }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { ctx ->
                val previewView = PreviewView(ctx)
                val future = ProcessCameraProvider.getInstance(ctx)
                future.addListener({
                    val provider = future.get()
                    val preview = Preview.Builder().build().also {
                        it.setSurfaceProvider(previewView.surfaceProvider)
                    }
                    provider.unbindAll()
                    provider.bindToLifecycle(lifecycleOwner, CameraSelector.DEFAULT_BACK_CAMERA, preview, imageCapture)
                }, ContextCompat.getMainExecutor(ctx))
                previewView
            }
        )
        Row(
            Modifier.fillMaxWidth().padding(16.dp).align(Alignment.TopCenter),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            IconButton(onClick = onClose) {
                Icon(Icons.Default.Close, contentDescription = "Close", tint = Color.White)
            }
            Text("${mode.label} • $pageCount page(s)", color = Color.White, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.size(48.dp))
        }
        Box(
            Modifier.align(Alignment.BottomCenter).padding(bottom = 36.dp)
                .size(74.dp).clip(CircleShape).background(Color.White)
                .clickable {
                    val tmp = File(context.cacheDir, "cap_${System.currentTimeMillis()}.jpg")
                    val opts = ImageCapture.OutputFileOptions.Builder(tmp).build()
                    imageCapture.takePicture(
                        opts,
                        ContextCompat.getMainExecutor(context),
                        object : ImageCapture.OnImageSavedCallback {
                            override fun onImageSaved(res: ImageCapture.OutputFileResults) {
                                val bytes = tmp.readBytes()
                                tmp.delete()
                                onCaptured(bytes)
                            }
                            override fun onError(exc: ImageCaptureException) {
                                Toast.makeText(context, "Capture failed: ${exc.message}", Toast.LENGTH_SHORT).show()
                            }
                        }
                    )
                },
            contentAlignment = Alignment.Center
        ) {
            Box(Modifier.size(58.dp).clip(CircleShape).background(TealPrimary))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun EditPreviewScreen(
    imageBytes: ByteArray,
    pageCount: Int,
    filter: Int,
    rotateDeg: Int,
    hdEnabled: Boolean,
    isProcessing: Boolean,
    onCropClick: () -> Unit,
    onPrivacyClick: () -> Unit,
    onSignClick: () -> Unit,
    onFilterChange: (Int) -> Unit,
    onRotate: () -> Unit,
    onToggleHd: () -> Unit,
    onAddPage: () -> Unit,
    onDiscard: () -> Unit,
    onSavePdf: () -> Unit
) {
    val bitmap = remember(imageBytes) { BitmapFactory.decodeByteArray(imageBytes, 0, imageBytes.size) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Preview ($pageCount page(s) • ${rotateDeg}°)") },
                navigationIcon = {
                    IconButton(onClick = onDiscard) { Icon(Icons.Default.Close, "Discard") }
                },
                actions = {
                    IconButton(onClick = onRotate) { Icon(Icons.Default.RotateRight, "Rotate") }
                    IconButton(onClick = onToggleHd) {
                        Icon(Icons.Default.AutoAwesome, "HD", tint = if (hdEnabled) TealPrimary else Color.Gray)
                    }
                    TextButton(onClick = onSavePdf, enabled = !isProcessing) {
                        Text("Save PDF", fontWeight = FontWeight.Bold)
                    }
                }
            )
        }
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize().background(Color(0xFF111827))) {
            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                if (bitmap != null) {
                    Image(
                        bitmap = bitmap.asImageBitmap(),
                        contentDescription = "Scan preview",
                        modifier = Modifier.fillMaxSize().padding(12.dp),
                        contentScale = ContentScale.Fit
                    )
                }
                if (isProcessing) CircularProgressIndicator(color = TealContainer)
            }
            Row(
                Modifier.fillMaxWidth().background(Color.White).horizontalScroll(rememberScrollState()).padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                listOf(
                    FastScanNative.FILTER_BW to "B&W",
                    FastScanNative.FILTER_MAGIC_COLOR to "Magic",
                    FastScanNative.FILTER_GRAYSCALE to "Gray",
                    FastScanNative.FILTER_LIGHTEN to "Lighten",
                    FastScanNative.FILTER_ORIGINAL to "Original"
                ).forEach { (code, label) ->
                    FilterChip(
                        selected = filter == code,
                        onClick = { onFilterChange(code) },
                        label = { Text(label) }
                    )
                }
                AssistChip(
                    onClick = onCropClick,
                    label = { Text("Crop") },
                    leadingIcon = { Icon(Icons.Default.Crop, null, Modifier.size(18.dp)) }
                )
                AssistChip(
                    onClick = onPrivacyClick,
                    label = { Text("Redact") },
                    leadingIcon = { Icon(Icons.Default.BlurOn, null, Modifier.size(18.dp)) }
                )
                AssistChip(
                    onClick = onSignClick,
                    label = { Text("Sign") },
                    leadingIcon = { Icon(Icons.Default.Draw, null, Modifier.size(18.dp)) }
                )
                AssistChip(
                    onClick = onAddPage,
                    label = { Text("+ Page") },
                    leadingIcon = { Icon(Icons.Default.AddAPhoto, null, Modifier.size(18.dp)) }
                )
            }
        }
    }
}

private fun loadDocs(dir: File): List<File> =
    dir.listFiles { f -> f.extension.equals("pdf", ignoreCase = true) }
        ?.sortedByDescending { it.lastModified() }
        ?: emptyList()

private fun sharePdf(context: android.content.Context, file: File) {
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
    val intent = Intent(Intent.ACTION_SEND).apply {
        type = "application/pdf"
        putExtra(Intent.EXTRA_STREAM, uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(Intent.createChooser(intent, "Share PDF"))
}
