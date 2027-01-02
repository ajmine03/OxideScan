package com.fastscan.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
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
import androidx.compose.foundation.border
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.fastscan.app.native.FastScanNative
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.text.SimpleDateFormat
import java.util.*
import java.util.concurrent.Executors
import kotlin.math.max

private val OxidePrimary = Color(0xFFD96B27)
private val OxideContainer = Color(0xFFFFEDE1)
private val SurfaceBg = Color(0xFFF6F7F9)

enum class AppTab { HOME, TOOLS, SETTINGS }
enum class ScanMode(val label: String) {
    SINGLE("Single"),
    BATCH("Batch"),
    ID_CARD("ID Card"),
    COLLAGE("Collage")
}

data class ScanPage(
    val rawBytes: ByteArray,
    val previewSourceBytes: ByteArray,
    val filter: Int,
    val rotateDeg: Int = 0,
    val hd: Boolean = false,
    val manualQuad: FloatArray? = null,
    val bakedOverride: ByteArray? = null
)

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
                    primary = OxidePrimary,
                    onPrimary = Color.White,
                    primaryContainer = OxideContainer,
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
    val rootScansDir = remember { File(context.filesDir, "scans").apply { mkdirs() } }
    val ioExecutor = remember { Executors.newSingleThreadExecutor() }
    val mainHandler = remember { Handler(Looper.getMainLooper()) }
    val runOnMain: (() -> Unit) -> Unit = { block -> mainHandler.post(block) }

    var activeTab by remember { mutableStateOf(AppTab.HOME) }
    var searchQuery by remember { mutableStateOf("") }
    var isGridView by remember { mutableStateOf(false) }

    var activeFolder by remember { mutableStateOf<String?>(null) }
    var folders by remember { mutableStateOf(loadFolders(rootScansDir)) }
    val currentDir = remember(activeFolder) {
        if (activeFolder == null) rootScansDir else File(rootScansDir, activeFolder!!).apply { mkdirs() }
    }
    var docs by remember { mutableStateOf(loadDocs(currentDir)) }
    LaunchedEffect(currentDir) { docs = loadDocs(currentDir) }

    var defaultFilter by remember { mutableIntStateOf(FastScanNative.FILTER_MAGIC_COLOR) }
    var jpegQuality by remember { mutableIntStateOf(78) }
    var autoCrop by remember { mutableStateOf(true) }

    var showCamera by remember { mutableStateOf(false) }
    var activeMode by remember { mutableStateOf(ScanMode.SINGLE) }
    var activeHd by remember { mutableStateOf(false) }

    // Per-page editing state + cached rendered previews for scrollable PDF preview
    var pages by remember { mutableStateOf<List<ScanPage>>(emptyList()) }
    var pagePreviews by remember { mutableStateOf<List<ByteArray?>>(emptyList()) }
    var currentPageIdx by remember { mutableIntStateOf(0) }
    var previewBytes by remember { mutableStateOf<ByteArray?>(null) }
    var isProcessing by remember { mutableStateOf(false) }
    var lastBackPressMs by remember { mutableLongStateOf(0L) }

    var showCropScreen by remember { mutableStateOf(false) }
    var detectedQuad by remember {
        mutableStateOf(floatArrayOf(0.05f, 0.05f, 0.95f, 0.05f, 0.95f, 0.95f, 0.05f, 0.95f))
    }
    var showPrivacyScreen by remember { mutableStateOf(false) }
    var showSignatureScreen by remember { mutableStateOf(false) }
    var renameTarget by remember { mutableStateOf<File?>(null) }
    var renameText by remember { mutableStateOf("") }
    var showNewFolderDialog by remember { mutableStateOf(false) }
    var newFolderName by remember { mutableStateOf("") }
    var showMergeDialog by remember { mutableStateOf(false) }
    var selectedForMerge by remember { mutableStateOf<Set<String>>(emptySet()) }

    fun renderPagePreview(page: ScanPage): ByteArray {
        return if (page.bakedOverride != null) {
            page.bakedOverride
        } else if (page.manualQuad != null) {
            FastScanNative.scanImageWithQuad(
                page.previewSourceBytes,
                page.manualQuad,
                page.filter,
                page.rotateDeg,
                page.hd,
                80
            )
        } else {
            FastScanNative.scanImageToJpeg(
                page.previewSourceBytes,
                autoCrop,
                page.filter,
                page.rotateDeg,
                page.hd,
                80
            )
        } ?: page.previewSourceBytes
    }

    fun renderPreviewAsync(page: ScanPage, idx: Int = currentPageIdx) {
        isProcessing = true
        ioExecutor.execute {
            val out = try {
                renderPagePreview(page)
            } catch (_: Throwable) {
                page.previewSourceBytes
            }
            runOnMain {
                if (idx in pagePreviews.indices) {
                    pagePreviews = pagePreviews.toMutableList().also { it[idx] = out }
                }
                if (idx == currentPageIdx) previewBytes = out
                isProcessing = false
            }
        }
    }

    fun updateCurrentPage(transform: (ScanPage) -> ScanPage) {
        if (currentPageIdx !in pages.indices) return
        val updated = transform(pages[currentPageIdx])
        pages = pages.toMutableList().also { it[currentPageIdx] = updated }
        renderPreviewAsync(updated, currentPageIdx)
    }

    // Back button navigation (prevents closing app unexpectedly; double-tap to exit on Home)
    BackHandler {
        when {
            showCropScreen -> showCropScreen = false
            showPrivacyScreen -> showPrivacyScreen = false
            showSignatureScreen -> showSignatureScreen = false
            showCamera -> showCamera = false
            renameTarget != null -> renameTarget = null
            showNewFolderDialog -> showNewFolderDialog = false
            showMergeDialog -> showMergeDialog = false
            previewBytes != null -> {
                pages = emptyList()
                pagePreviews = emptyList()
                currentPageIdx = 0
                previewBytes = null
            }
            activeTab == AppTab.HOME && activeFolder != null -> activeFolder = null
            activeTab != AppTab.HOME -> activeTab = AppTab.HOME
            else -> {
                val now = System.currentTimeMillis()
                if (now - lastBackPressMs < 2000L) {
                    (context as? ComponentActivity)?.finish()
                } else {
                    lastBackPressMs = now
                    Toast.makeText(context, "Press back again to exit", Toast.LENGTH_SHORT).show()
                }
            }
        }
    }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        if (granted) showCamera = true
        else Toast.makeText(context, "Camera permission required to scan", Toast.LENGTH_SHORT).show()
    }

    val openCamera: (ScanMode, Int, Boolean) -> Unit = { mode, filter, hd ->
        activeMode = mode
        defaultFilter = filter
        activeHd = hd
        val granted = ContextCompat.checkSelfPermission(
            context, Manifest.permission.CAMERA
        ) == PackageManager.PERMISSION_GRANTED
        if (granted) showCamera = true
        else cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
    }

    val galleryLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.GetMultipleContents()
    ) { uris ->
        if (uris.isNotEmpty()) {
            isProcessing = true
            ioExecutor.execute {
                val imported = uris.mapNotNull { uri ->
                    context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                }.map { raw ->
                    val previewSrc = makePreviewBytes(raw, 1280)
                    val mlQuad = if (autoCrop) DocCornerDetector.detectNormalizedQuad(context, previewSrc) else null
                    val rawDims = readImageSize(raw)
                    val prevDims = readImageSize(previewSrc)
                    val detector = when {
                        !autoCrop -> "disabled"
                        mlQuad != null -> "docaligner_ml"
                        else -> "rust_fallback"
                    }
                    android.util.Log.i(
                        "OxideScanDebug",
                        "import detector=$detector conf=%.3f val=%s raw=${rawDims.first}x${rawDims.second} prev=${prevDims.first}x${prevDims.second} quad=${mlQuad?.joinToString(",") { "%.3f".format(it) } ?: "null"}".format(
                            DocCornerDetector.lastConfidence, DocCornerDetector.lastValidation
                        )
                    )
                    ScanPage(
                        rawBytes = raw,
                        previewSourceBytes = previewSrc,
                        filter = defaultFilter,
                        hd = activeHd,
                        manualQuad = mlQuad
                    )
                }
                if (imported.isNotEmpty()) {
                    val renderedAll = imported.map { p ->
                        try { renderPagePreview(p) } catch (_: Throwable) { p.previewSourceBytes }
                    }
                    val lastIdx = imported.lastIndex
                    val mlStatus = DocCornerDetector.lastStatus
                    val anyFallback = autoCrop && imported.any { it.manualQuad == null }
                    runOnMain {
                        if (anyFallback) {
                            Toast.makeText(context, "ML crop fallback: $mlStatus", Toast.LENGTH_SHORT).show()
                        }
                        pages = imported
                        pagePreviews = renderedAll
                        currentPageIdx = lastIdx
                        previewBytes = renderedAll[lastIdx]
                        isProcessing = false
                    }
                } else {
                    runOnMain { isProcessing = false }
                }
            }
        }
    }

    if (showCamera) {
        CameraScanScreen(
            mode = activeMode,
            pageCount = pages.size,
            onClose = {
                showCamera = false
                if (pages.isNotEmpty() && previewBytes == null) {
                    currentPageIdx = pages.lastIndex
                    renderPreviewAsync(pages[currentPageIdx])
                }
            },
            onCaptured = { rawBytes ->
                showCamera = false
                isProcessing = true
                ioExecutor.execute {
                    val previewSrc = makePreviewBytes(rawBytes, 1280)
                    val mlQuad = if (autoCrop) DocCornerDetector.detectNormalizedQuad(context, previewSrc) else null
                    val rawDims = readImageSize(rawBytes)
                    val prevDims = readImageSize(previewSrc)
                    val detector = when {
                        !autoCrop -> "disabled"
                        mlQuad != null -> "docaligner_ml"
                        else -> "rust_fallback"
                    }
                    android.util.Log.i(
                        "OxideScanDebug",
                        "capture detector=$detector conf=%.3f val=%s raw=${rawDims.first}x${rawDims.second} prev=${prevDims.first}x${prevDims.second} quad=${mlQuad?.joinToString(",") { "%.3f".format(it) } ?: "null"}".format(
                            DocCornerDetector.lastConfidence, DocCornerDetector.lastValidation
                        )
                    )
                    val page = ScanPage(
                        rawBytes = rawBytes,
                        previewSourceBytes = previewSrc,
                        filter = defaultFilter,
                        hd = activeHd,
                        manualQuad = mlQuad
                    )
                    val rendered = try { renderPagePreview(page) } catch (_: Throwable) { page.previewSourceBytes }
                    runOnMain {
                        if (autoCrop && mlQuad == null) {
                            Toast.makeText(context, "ML crop fallback: ${DocCornerDetector.lastStatus}", Toast.LENGTH_SHORT).show()
                        }
                        pages = pages + page
                        pagePreviews = pagePreviews + rendered
                        currentPageIdx = pages.lastIndex
                        previewBytes = rendered
                        isProcessing = false
                    }
                }
            }
        )
        return
    }

    val activePage = pages.getOrNull(currentPageIdx)

    if (showCropScreen && activePage != null) {
        CropScreen(
            imageBytes = activePage.previewSourceBytes,
            initialQuad = activePage.manualQuad ?: detectedQuad,
            onCancel = { showCropScreen = false },
            onApply = { quad ->
                showCropScreen = false
                detectedQuad = quad
                updateCurrentPage { it.copy(manualQuad = quad, bakedOverride = null) }
            }
        )
        return
    }

    if (showPrivacyScreen && previewBytes != null && activePage != null) {
        PrivacyToolScreen(
            imageBytes = previewBytes!!,
            onCancel = { showPrivacyScreen = false },
            onApplyRect = { x, y, w, h, mode ->
                showPrivacyScreen = false
                val src = previewBytes ?: return@PrivacyToolScreen
                isProcessing = true
                ioExecutor.execute {
                    val out = FastScanNative.applyPrivacyRect(src, x, y, w, h, mode, 18, jpegQuality)
                    runOnMain {
                        if (out != null) {
                            previewBytes = out
                            pages = pages.toMutableList().also {
                                it[currentPageIdx] = it[currentPageIdx].copy(bakedOverride = out)
                            }
                            pagePreviews = pagePreviews.toMutableList().also {
                                if (currentPageIdx in it.indices) it[currentPageIdx] = out
                            }
                        }
                        isProcessing = false
                    }
                }
            }
        )
        return
    }

    if (showSignatureScreen && previewBytes != null && activePage != null) {
        SignatureScreen(
            onCancel = { showSignatureScreen = false },
            onConfirmPng = { sigPng ->
                showSignatureScreen = false
                val src = previewBytes ?: return@SignatureScreen
                isProcessing = true
                ioExecutor.execute {
                    val out = FastScanNative.stampSignatureOnJpeg(src, sigPng, 0.56f, 0.78f, 0.95f, jpegQuality)
                    runOnMain {
                        if (out != null) {
                            previewBytes = out
                            pages = pages.toMutableList().also {
                                it[currentPageIdx] = it[currentPageIdx].copy(bakedOverride = out)
                            }
                            pagePreviews = pagePreviews.toMutableList().also {
                                if (currentPageIdx in it.indices) it[currentPageIdx] = out
                            }
                        }
                        isProcessing = false
                    }
                }
            }
        )
        return
    }

    if (previewBytes != null && activePage != null) {
        EditPreviewScreen(
            pagePreviews = pagePreviews,
            imageBytes = previewBytes!!,
            pageIndex = currentPageIdx,
            pageCount = pages.size,
            filter = activePage.filter,
            rotateDeg = activePage.rotateDeg,
            hdEnabled = activePage.hd,
            isProcessing = isProcessing,
            onSelectPage = { idx ->
                if (idx in pages.indices) {
                    currentPageIdx = idx
                    val cached = pagePreviews.getOrNull(idx)
                    if (cached != null) {
                        previewBytes = cached
                    } else {
                        renderPreviewAsync(pages[idx], idx)
                    }
                }
            },
            onPrevPage = {
                if (currentPageIdx > 0) {
                    currentPageIdx -= 1
                    val cached = pagePreviews.getOrNull(currentPageIdx)
                    if (cached != null) previewBytes = cached else renderPreviewAsync(pages[currentPageIdx], currentPageIdx)
                }
            },
            onNextPage = {
                if (currentPageIdx < pages.lastIndex) {
                    currentPageIdx += 1
                    val cached = pagePreviews.getOrNull(currentPageIdx)
                    if (cached != null) previewBytes = cached else renderPreviewAsync(pages[currentPageIdx], currentPageIdx)
                }
            },
            onCropClick = {
                ioExecutor.execute {
                    val q = activePage.manualQuad
                        ?: DocCornerDetector.detectNormalizedQuad(context, activePage.previewSourceBytes)
                        ?: FastScanNative.detectDocumentQuad(activePage.previewSourceBytes)
                    runOnMain {
                        if (q != null && q.size == 8) detectedQuad = q
                        showCropScreen = true
                    }
                }
            },
            onPrivacyClick = { showPrivacyScreen = true },
            onSignClick = { showSignatureScreen = true },
            onFilterChange = { newFilter ->
                updateCurrentPage { it.copy(filter = newFilter, bakedOverride = null) }
            },
            onRotate = {
                updateCurrentPage { it.copy(rotateDeg = (it.rotateDeg + 90) % 360, bakedOverride = null) }
            },
            onToggleHd = {
                updateCurrentPage { it.copy(hd = !it.hd, bakedOverride = null) }
            },
            onAddPage = { showCamera = true },
            onDiscard = {
                pages = emptyList()
                pagePreviews = emptyList()
                currentPageIdx = 0
                previewBytes = null
            },
            onSavePdf = {
                val snapshot = pages.toList()
                isProcessing = true
                ioExecutor.execute {
                    val stamp = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
                    val tmpDir = File(context.cacheDir, "tmp_$stamp").apply { mkdirs() }
                    var err = ""
                    val outPdf = File(currentDir, "OxideScan_$stamp.pdf")
                    try {
                        currentDir.mkdirs()
                        val paths = mutableListOf<String>()

                        var previewFallbackPages = mutableListOf<Int>()
                        if (activeMode == ScanMode.ID_CARD && snapshot.size >= 2) {
                            val a4 = FastScanNative.composeIdCardA4(
                                snapshot[0].bakedOverride ?: snapshot[0].rawBytes,
                                snapshot[1].bakedOverride ?: snapshot[1].rawBytes,
                                jpegQuality
                            ) ?: throw IllegalStateException("ID card compose returned null")
                            paths.add(File(tmpDir, "id_a4.jpg").apply { writeBytes(a4) }.absolutePath)
                        } else {
                            snapshot.forEachIndexed { idx, p ->
                                val inputFmt = detectImageFormat(p.rawBytes)
                                val rawDims = readImageSize(p.rawBytes)
                                val prevDims = readImageSize(p.previewSourceBytes)
                                var normDims = 0 to 0
                                var sourceUsed = "unknown"
                                val proc = when {
                                    p.bakedOverride != null -> {
                                        sourceUsed = "bakedOverride"
                                        p.bakedOverride
                                    }
                                    p.manualQuad != null -> {
                                        val fromRaw = FastScanNative.scanImageWithQuad(
                                            p.rawBytes, p.manualQuad, p.filter, p.rotateDeg, p.hd, jpegQuality
                                        )
                                        if (fromRaw != null) {
                                            sourceUsed = "rawBytes_manualQuad"
                                            fromRaw
                                        } else {
                                            val normalized = decodeAndNormalizeForRust(p.rawBytes, 3000)
                                            if (normalized != null) {
                                                normDims = readImageSize(normalized)
                                                val fromNorm = FastScanNative.scanImageWithQuad(
                                                    normalized, p.manualQuad, p.filter, p.rotateDeg, p.hd, jpegQuality
                                                )
                                                if (fromNorm != null) {
                                                    sourceUsed = "android_decoded_max3000_manualQuad"
                                                    fromNorm
                                                } else {
                                                    sourceUsed = "previewSourceBytes_fallback"
                                                    FastScanNative.scanImageWithQuad(
                                                        p.previewSourceBytes, p.manualQuad, p.filter, p.rotateDeg, p.hd, jpegQuality
                                                    )
                                                }
                                            } else {
                                                sourceUsed = "previewSourceBytes_fallback"
                                                FastScanNative.scanImageWithQuad(
                                                    p.previewSourceBytes, p.manualQuad, p.filter, p.rotateDeg, p.hd, jpegQuality
                                                )
                                            }
                                        }
                                    }
                                    else -> {
                                        val fromRaw = FastScanNative.scanImageToJpeg(
                                            p.rawBytes, autoCrop, p.filter, p.rotateDeg, p.hd, jpegQuality
                                        )
                                        if (fromRaw != null) {
                                            sourceUsed = "rawBytes_auto"
                                            fromRaw
                                        } else {
                                            val normalized = decodeAndNormalizeForRust(p.rawBytes, 3000)
                                            if (normalized != null) {
                                                normDims = readImageSize(normalized)
                                                val fromNorm = FastScanNative.scanImageToJpeg(
                                                    normalized, autoCrop, p.filter, p.rotateDeg, p.hd, jpegQuality
                                                )
                                                if (fromNorm != null) {
                                                    sourceUsed = "android_decoded_max3000_auto"
                                                    fromNorm
                                                } else {
                                                    sourceUsed = "previewSourceBytes_fallback"
                                                    FastScanNative.scanImageToJpeg(
                                                        p.previewSourceBytes, autoCrop, p.filter, p.rotateDeg, p.hd, jpegQuality
                                                    )
                                                }
                                            } else {
                                                sourceUsed = "previewSourceBytes_fallback"
                                                FastScanNative.scanImageToJpeg(
                                                    p.previewSourceBytes, autoCrop, p.filter, p.rotateDeg, p.hd, jpegQuality
                                                )
                                            }
                                        }
                                    }
                                } ?: throw IllegalStateException("Failed to process page ${idx + 1}")
                                val outDims = readImageSize(proc)
                                val fellBack = sourceUsed == "previewSourceBytes_fallback"
                                if (fellBack) {
                                    previewFallbackPages.add(idx + 1)
                                    android.util.Log.w(
                                        "OxideScanDebug",
                                        "WARNING export page=${idx + 1} fell back to low-res preview! format=$inputFmt raw=${rawDims.first}x${rawDims.second} rawLen=${p.rawBytes.size}"
                                    )
                                }
                                android.util.Log.i(
                                    "OxideScanDebug",
                                    "export page=${idx + 1} format=$inputFmt rawLen=${p.rawBytes.size} source=$sourceUsed fellBackToPreview=$fellBack raw=${rawDims.first}x${rawDims.second} norm=${normDims.first}x${normDims.second} prev=${prevDims.first}x${prevDims.second} out=${outDims.first}x${outDims.second} filter=${p.filter} quad=${p.manualQuad?.joinToString(",") { "%.3f".format(it) } ?: "auto"}"
                                )
                                paths.add(File(tmpDir, "p_$idx.jpg").apply { writeBytes(proc) }.absolutePath)
                            }
                        }

                        val finalPaths = if (activeMode == ScanMode.COLLAGE && paths.size >= 2) {
                            val col = FastScanNative.composeCollageToJpeg(paths.toTypedArray(), 2, jpegQuality)
                            if (col != null) {
                                listOf(File(tmpDir, "collage.jpg").apply { writeBytes(col) }.absolutePath)
                            } else paths
                        } else paths

                        err = FastScanNative.exportImagesToPdf(
                            finalPaths.toTypedArray(), outPdf.absolutePath, jpegQuality
                        )
                        if (err.isEmpty() && (!outPdf.exists() || outPdf.length() == 0L)) {
                            err = "PDF file was not written"
                        }
                    } catch (t: Throwable) {
                        err = t.message ?: t.javaClass.simpleName
                    } finally {
                        tmpDir.deleteRecursively()
                    }

                    val refreshed = loadDocs(currentDir)
                    runOnMain {
                        isProcessing = false
                        docs = refreshed
                        if (err.isEmpty()) {
                            pages = emptyList()
                            pagePreviews = emptyList()
                            currentPageIdx = 0
                            previewBytes = null
                            activeTab = AppTab.HOME
                            if (previewFallbackPages.isNotEmpty()) {
                                Toast.makeText(
                                    context,
                                    "Warning: page(s) ${previewFallbackPages.joinToString(",")} exported at preview resolution!",
                                    Toast.LENGTH_LONG
                                ).show()
                            } else {
                                Toast.makeText(context, "Saved ${outPdf.name} (${outPdf.length() / 1024} KB)", Toast.LENGTH_SHORT).show()
                            }
                        } else {
                            Toast.makeText(context, "PDF Save Failed: $err", Toast.LENGTH_LONG).show()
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
                            AppTab.HOME -> activeFolder ?: "OxideScan"
                            AppTab.TOOLS -> "All Tools (Free)"
                            AppTab.SETTINGS -> "Settings"
                        },
                        fontWeight = FontWeight.Bold
                    )
                },
                actions = {
                    if (activeTab == AppTab.HOME) {
                        if (docs.size >= 2) {
                            IconButton(onClick = {
                                selectedForMerge = emptySet()
                                showMergeDialog = true
                            }) {
                                Icon(Icons.Default.CallMerge, contentDescription = "Merge PDFs")
                            }
                        }
                        IconButton(onClick = { showNewFolderDialog = true }) {
                            Icon(Icons.Default.CreateNewFolder, contentDescription = "New folder")
                        }
                        IconButton(onClick = { isGridView = !isGridView }) {
                            Icon(
                                if (isGridView) Icons.Default.ViewList else Icons.Default.GridView,
                                contentDescription = "Toggle view"
                            )
                        }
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
                containerColor = OxidePrimary,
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
                    folders = folders,
                    activeFolder = activeFolder,
                    onSelectFolder = { activeFolder = it },
                    docs = docs.filter { it.name.contains(searchQuery, ignoreCase = true) },
                    searchQuery = searchQuery,
                    onSearchChange = { searchQuery = it },
                    isGridView = isGridView,
                    onShare = { file -> sharePdf(context, file) },
                    onRename = { file ->
                        renameTarget = file
                        renameText = file.nameWithoutExtension
                    },
                    onDelete = { file ->
                        file.delete()
                        docs = loadDocs(currentDir)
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
                        val dest = File(currentDir, "$clean.pdf")
                        if (!dest.exists()) target.renameTo(dest)
                        docs = loadDocs(currentDir)
                    }
                    renameTarget = null
                }) { Text("Save") }
            },
            dismissButton = {
                TextButton(onClick = { renameTarget = null }) { Text("Cancel") }
            }
        )
    }

    if (showNewFolderDialog) {
        AlertDialog(
            onDismissRequest = { showNewFolderDialog = false },
            title = { Text("New Folder") },
            text = {
                OutlinedTextField(
                    value = newFolderName,
                    onValueChange = { newFolderName = it },
                    singleLine = true,
                    label = { Text("Folder name") }
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    val clean = newFolderName.trim().replace(Regex("[^a-zA-Z0-9._-]"), "_")
                    if (clean.isNotEmpty()) {
                        File(rootScansDir, clean).mkdirs()
                        folders = loadFolders(rootScansDir)
                        activeFolder = clean
                    }
                    newFolderName = ""
                    showNewFolderDialog = false
                }) { Text("Create") }
            },
            dismissButton = {
                TextButton(onClick = { showNewFolderDialog = false }) { Text("Cancel") }
            }
        )
    }

    if (showMergeDialog) {
        AlertDialog(
            onDismissRequest = { showMergeDialog = false },
            title = { Text("Merge PDFs") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    docs.forEach { file ->
                        val checked = file.absolutePath in selectedForMerge
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable {
                                    selectedForMerge = if (checked) selectedForMerge - file.absolutePath
                                    else selectedForMerge + file.absolutePath
                                }
                                .padding(vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Checkbox(
                                checked = checked,
                                onCheckedChange = {
                                    selectedForMerge = if (it) selectedForMerge + file.absolutePath
                                    else selectedForMerge - file.absolutePath
                                }
                            )
                            Text(file.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(
                    enabled = selectedForMerge.size >= 2,
                    onClick = {
                        val toMerge = docs.filter { it.absolutePath in selectedForMerge }.map { it.absolutePath }
                        showMergeDialog = false
                        isProcessing = true
                        ioExecutor.execute {
                            val stamp = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
                            val outFile = File(currentDir, "Merged_$stamp.pdf")
                            val err = FastScanNative.mergePdfs(toMerge.toTypedArray(), outFile.absolutePath)
                            val refreshed = loadDocs(currentDir)
                            runOnMain {
                                isProcessing = false
                                docs = refreshed
                                if (err.isEmpty()) {
                                    Toast.makeText(context, "Merged -> ${outFile.name}", Toast.LENGTH_SHORT).show()
                                } else {
                                    Toast.makeText(context, "Merge error: $err", Toast.LENGTH_LONG).show()
                                }
                            }
                        }
                    }
                ) { Text("Merge") }
            },
            dismissButton = {
                TextButton(onClick = { showMergeDialog = false }) { Text("Cancel") }
            }
        )
    }
}

@Composable
private fun HomeScreen(
    folders: List<String>,
    activeFolder: String?,
    onSelectFolder: (String?) -> Unit,
    docs: List<File>,
    searchQuery: String,
    onSearchChange: (String) -> Unit,
    isGridView: Boolean,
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
        if (folders.isNotEmpty()) {
            Spacer(Modifier.height(10.dp))
            Row(
                Modifier.horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                FilterChip(
                    selected = activeFolder == null,
                    onClick = { onSelectFolder(null) },
                    label = { Text("All") }
                )
                folders.forEach { folder ->
                    FilterChip(
                        selected = activeFolder == folder,
                        onClick = { onSelectFolder(folder) },
                        leadingIcon = { Icon(Icons.Default.Folder, null, Modifier.size(16.dp)) },
                        label = { Text(folder) }
                    )
                }
            }
        }
        Spacer(Modifier.height(12.dp))
        if (docs.isEmpty()) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Icon(
                        Icons.Default.DocumentScanner,
                        contentDescription = null,
                        tint = OxidePrimary.copy(alpha = 0.5f),
                        modifier = Modifier.size(64.dp)
                    )
                    Spacer(Modifier.height(8.dp))
                    Text("No scans yet", fontWeight = FontWeight.SemiBold)
                    Text("Tap the camera button to scan offline & ad-free", color = Color.Gray)
                }
            }
        } else if (isGridView) {
            LazyVerticalGrid(
                columns = GridCells.Fixed(2),
                verticalArrangement = Arrangement.spacedBy(10.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                items(docs, key = { it.absolutePath }) { file ->
                    Card(
                        colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(14.dp)
                    ) {
                        Column(Modifier.padding(12.dp)) {
                            Box(
                                Modifier.fillMaxWidth().height(72.dp)
                                    .clip(RoundedCornerShape(10.dp)).background(OxideContainer),
                                contentAlignment = Alignment.Center
                            ) {
                                Icon(Icons.Default.PictureAsPdf, null, tint = OxidePrimary, modifier = Modifier.size(34.dp))
                            }
                            Spacer(Modifier.height(8.dp))
                            Text(file.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text("${file.length() / 1024} KB", color = Color.Gray, style = MaterialTheme.typography.bodySmall)
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                                IconButton(onClick = { onRename(file) }, modifier = Modifier.size(32.dp)) {
                                    Icon(Icons.Default.Edit, "Rename", tint = Color.Gray, modifier = Modifier.size(18.dp))
                                }
                                IconButton(onClick = { onShare(file) }, modifier = Modifier.size(32.dp)) {
                                    Icon(Icons.Default.Share, "Share", modifier = Modifier.size(18.dp))
                                }
                                IconButton(onClick = { onDelete(file) }, modifier = Modifier.size(32.dp)) {
                                    Icon(Icons.Default.Delete, "Delete", tint = Color.Gray, modifier = Modifier.size(18.dp))
                                }
                            }
                        }
                    }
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
                            Icon(Icons.Default.PictureAsPdf, null, tint = OxidePrimary, modifier = Modifier.size(36.dp))
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                Text(file.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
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
                        modifier = Modifier.size(44.dp).clip(RoundedCornerShape(12.dp)).background(OxideContainer),
                        contentAlignment = Alignment.Center
                    ) {
                        Icon(tool.icon, null, tint = OxidePrimary)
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
        Card(colors = CardDefaults.cardColors(containerColor = OxideContainer), shape = RoundedCornerShape(14.dp)) {
            Row(Modifier.padding(16.dp).fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Default.VerifiedUser, null, tint = OxidePrimary)
                Spacer(Modifier.width(12.dp))
                Column {
                    Text("100% Offline & Ad-Free", fontWeight = FontWeight.Bold, color = OxidePrimary)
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
    val imageCapture = remember {
        ImageCapture.Builder()
            .setCaptureMode(ImageCapture.CAPTURE_MODE_MINIMIZE_LATENCY)
            .build()
    }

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
                    provider.bindToLifecycle(
                        lifecycleOwner,
                        CameraSelector.DEFAULT_BACK_CAMERA,
                        preview,
                        imageCapture
                    )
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
            Box(Modifier.size(58.dp).clip(CircleShape).background(OxidePrimary))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun EditPreviewScreen(
    pagePreviews: List<ByteArray?>,
    imageBytes: ByteArray,
    pageIndex: Int,
    pageCount: Int,
    filter: Int,
    rotateDeg: Int,
    hdEnabled: Boolean,
    isProcessing: Boolean,
    onSelectPage: (Int) -> Unit,
    onPrevPage: () -> Unit,
    onNextPage: () -> Unit,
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
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Page ${pageIndex + 1}/$pageCount • ${rotateDeg}°") },
                navigationIcon = {
                    IconButton(onClick = onDiscard) { Icon(Icons.Default.Close, "Discard") }
                },
                actions = {
                    IconButton(onClick = onRotate) { Icon(Icons.Default.RotateRight, "Rotate") }
                    IconButton(onClick = onToggleHd) {
                        Icon(Icons.Default.AutoAwesome, "HD", tint = if (hdEnabled) OxidePrimary else Color.Gray)
                    }
                    TextButton(onClick = onSavePdf, enabled = !isProcessing) {
                        Text("Save PDF", fontWeight = FontWeight.Bold)
                    }
                }
            )
        }
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize().background(Color(0xFF1A2026))) {
            Box(Modifier.weight(1f).fillMaxWidth()) {
                val displayList = if (pagePreviews.isNotEmpty()) pagePreviews else listOf(imageBytes)
                LazyColumn(
                    modifier = Modifier.fillMaxSize().padding(horizontal = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                    contentPadding = PaddingValues(vertical = 12.dp)
                ) {
                    items(displayList.size) { idx ->
                        val bytes = if (idx == pageIndex) imageBytes else displayList[idx]
                        val bmp = remember(bytes) {
                            bytes?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }
                        }
                        val isSelected = idx == pageIndex
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(10.dp))
                                .background(Color.White)
                                .border(
                                    width = if (isSelected) 3.dp else 1.dp,
                                    color = if (isSelected) OxidePrimary else Color(0xFF334155),
                                    shape = RoundedCornerShape(10.dp)
                                )
                                .clickable { onSelectPage(idx) }
                        ) {
                            Text(
                                text = "Page ${idx + 1}" + if (isSelected) " (Selected)" else "",
                                color = if (isSelected) OxidePrimary else Color.DarkGray,
                                style = MaterialTheme.typography.labelMedium,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp)
                            )
                            if (bmp != null) {
                                Image(
                                    bitmap = bmp.asImageBitmap(),
                                    contentDescription = "Page ${idx + 1}",
                                    modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp),
                                    contentScale = ContentScale.FillWidth
                                )
                            } else {
                                Box(Modifier.fillMaxWidth().height(200.dp), contentAlignment = Alignment.Center) {
                                    CircularProgressIndicator(color = OxidePrimary)
                                }
                            }
                        }
                    }
                }
                if (isProcessing) {
                    Box(
                        Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.25f)),
                        contentAlignment = Alignment.Center
                    ) {
                        CircularProgressIndicator(color = OxidePrimary)
                    }
                }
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

private fun readImageSize(bytes: ByteArray): Pair<Int, Int> {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    return bounds.outWidth.coerceAtLeast(0) to bounds.outHeight.coerceAtLeast(0)
}

private fun detectImageFormat(bytes: ByteArray): String {
    if (bytes.size >= 2 && (bytes[0].toInt() and 0xFF) == 0xFF && (bytes[1].toInt() and 0xFF) == 0xD8) {
        return "jpeg"
    }
    if (bytes.size >= 8 &&
        (bytes[0].toInt() and 0xFF) == 0x89 && bytes[1] == 'P'.code.toByte() &&
        bytes[2] == 'N'.code.toByte() && bytes[3] == 'G'.code.toByte()
    ) {
        return "png"
    }
    if (bytes.size >= 12 &&
        bytes[0] == 'R'.code.toByte() && bytes[1] == 'I'.code.toByte() &&
        bytes[2] == 'F'.code.toByte() && bytes[3] == 'F'.code.toByte() &&
        bytes[8] == 'W'.code.toByte() && bytes[9] == 'E'.code.toByte() &&
        bytes[10] == 'B'.code.toByte() && bytes[11] == 'P'.code.toByte()
    ) {
        return "webp"
    }
    if (bytes.size >= 12 &&
        bytes[4] == 'f'.code.toByte() && bytes[5] == 't'.code.toByte() &&
        bytes[6] == 'y'.code.toByte() && bytes[7] == 'p'.code.toByte()
    ) {
        val brand = String(bytes, 8, 4, Charsets.US_ASCII)
        return when (brand) {
            "heic", "heix", "hevc", "hevx", "heim", "heis", "mif1", "msf1" -> "heic/heif($brand)"
            "avif", "avis" -> "avif($brand)"
            else -> "isobmff($brand)"
        }
    }
    val head = bytes.take(8).joinToString("") { "%02x".format(it) }
    return "unknown($head)"
}

/**
 * Decodes formats unsupported by Rust (e.g. HEIC/HEIF) on Android, applies EXIF
 * orientation ONCE (all 8 tags including flips), downscales to at most
 * `maxLongSide` (never upscaling), and encodes a high-quality JPEG for Rust.
 */
private fun decodeAndNormalizeForRust(raw: ByteArray, maxLongSide: Int = 3000): ByteArray? {
    val fmt = detectImageFormat(raw)
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(raw, 0, raw.size, bounds)
    val srcMax = maxOf(bounds.outWidth, bounds.outHeight)
    if (srcMax <= 0) {
        android.util.Log.e("OxideScanDebug", "decodeAndNormalizeForRust: invalid bounds fmt=$fmt len=${raw.size}")
        return null
    }

    var sample = 1
    while (srcMax / (sample * 2) >= maxLongSide) {
        sample *= 2
    }

    var bmp: Bitmap? = null
    for (attempt in 0 until 3) {
        try {
            val opts = BitmapFactory.Options().apply { inSampleSize = sample }
            bmp = BitmapFactory.decodeByteArray(raw, 0, raw.size, opts)
            break
        } catch (oom: OutOfMemoryError) {
            android.util.Log.w("OxideScanDebug", "decodeAndNormalizeForRust: OOM at sample=$sample, retrying")
            sample *= 2
        }
    }
    val decoded = bmp ?: run {
        android.util.Log.e("OxideScanDebug", "decodeAndNormalizeForRust: BitmapFactory returned null fmt=$fmt")
        return null
    }

    val orient = try {
        ExifInterface(ByteArrayInputStream(raw))
            .getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
    } catch (_: Exception) {
        ExifInterface.ORIENTATION_NORMAL
    }

    val m = Matrix()
    when (orient) {
        ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> m.setScale(-1f, 1f)
        ExifInterface.ORIENTATION_ROTATE_180 -> m.setRotate(180f)
        ExifInterface.ORIENTATION_FLIP_VERTICAL -> m.setScale(1f, -1f)
        ExifInterface.ORIENTATION_TRANSPOSE -> {
            m.setRotate(90f)
            m.postScale(-1f, 1f)
        }
        ExifInterface.ORIENTATION_ROTATE_90 -> m.setRotate(90f)
        ExifInterface.ORIENTATION_TRANSVERSE -> {
            m.setRotate(270f)
            m.postScale(-1f, 1f)
        }
        ExifInterface.ORIENTATION_ROTATE_270 -> m.setRotate(270f)
    }

    val oriented = if (!m.isIdentity) {
        val rot = Bitmap.createBitmap(decoded, 0, 0, decoded.width, decoded.height, m, true)
        if (rot !== decoded) decoded.recycle()
        rot
    } else decoded

    val curMax = maxOf(oriented.width, oriented.height)
    val scaled = if (curMax > maxLongSide) {
        val ratio = maxLongSide.toFloat() / curMax.toFloat()
        val tw = (oriented.width * ratio).toInt().coerceAtLeast(1)
        val th = (oriented.height * ratio).toInt().coerceAtLeast(1)
        val s = Bitmap.createScaledBitmap(oriented, tw, th, true)
        if (s !== oriented) oriented.recycle()
        s
    } else oriented

    return try {
        val out = ByteArrayOutputStream()
        val ok = scaled.compress(Bitmap.CompressFormat.JPEG, 95, out)
        if (!ok) {
            android.util.Log.e("OxideScanDebug", "decodeAndNormalizeForRust: JPEG compress failed")
            null
        } else {
            android.util.Log.i(
                "OxideScanDebug",
                "decodeAndNormalizeForRust: fmt=$fmt orient=$orient sample=$sample out=${scaled.width}x${scaled.height} jpgLen=${out.size()}"
            )
            out.toByteArray()
        }
    } finally {
        scaled.recycle()
    }
}

private fun makePreviewBytes(raw: ByteArray, maxSide: Int): ByteArray {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(raw, 0, raw.size, bounds)
    val largest = max(bounds.outWidth, bounds.outHeight)
    if (largest <= maxSide || largest <= 0) return raw

    var sample = 1
    while (largest / sample > maxSide * 2) sample *= 2
    val opts = BitmapFactory.Options().apply { inSampleSize = sample }
    val bmp = BitmapFactory.decodeByteArray(raw, 0, raw.size, opts) ?: return raw
    val scale = maxSide.toFloat() / max(bmp.width, bmp.height).toFloat()
    val scaled = if (scale < 1f) {
        Bitmap.createScaledBitmap(
            bmp,
            (bmp.width * scale).toInt().coerceAtLeast(1),
            (bmp.height * scale).toInt().coerceAtLeast(1),
            true
        )
    } else bmp
    val orient = try {
        ExifInterface(ByteArrayInputStream(raw))
            .getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
    } catch (_: Exception) {
        ExifInterface.ORIENTATION_NORMAL
    }
    val rotDeg = when (orient) {
        ExifInterface.ORIENTATION_ROTATE_90 -> 90f
        ExifInterface.ORIENTATION_ROTATE_180 -> 180f
        ExifInterface.ORIENTATION_ROTATE_270 -> 270f
        else -> 0f
    }
    val oriented = if (rotDeg != 0f) {
        val m = Matrix().apply { postRotate(rotDeg) }
        val r = Bitmap.createBitmap(scaled, 0, 0, scaled.width, scaled.height, m, true)
        if (scaled !== bmp) scaled.recycle()
        r
    } else scaled

    val out = ByteArrayOutputStream()
    oriented.compress(Bitmap.CompressFormat.JPEG, 85, out)
    if (oriented !== bmp) oriented.recycle()
    bmp.recycle()
    return out.toByteArray()
}

private fun loadFolders(root: File): List<String> =
    root.listFiles { f -> f.isDirectory }
        ?.map { it.name }
        ?.sorted()
        ?: emptyList()

private fun loadDocs(dir: File): List<File> =
    dir.listFiles { f -> f.isFile && f.extension.equals("pdf", ignoreCase = true) }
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
