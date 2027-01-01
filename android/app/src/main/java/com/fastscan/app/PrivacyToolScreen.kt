package com.fastscan.app

import android.graphics.BitmapFactory
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import com.fastscan.app.native.FastScanNative
import kotlin.math.abs
import kotlin.math.min

/**
 * Interactive blackout redaction & pixel mosaic screen.
 * Drag a rectangle over sensitive text to permanently burn it out in Rust.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PrivacyToolScreen(
    imageBytes: ByteArray,
    onCancel: () -> Unit,
    onApplyRect: (x: Float, y: Float, w: Float, h: Float, mode: Int) -> Unit
) {
    val bitmap = remember(imageBytes) { BitmapFactory.decodeByteArray(imageBytes, 0, imageBytes.size) }
    var mode by remember { mutableIntStateOf(FastScanNative.PRIVACY_REDACT) }
    var boxSize by remember { mutableStateOf(IntSize.Zero) }
    var dragStart by remember { mutableStateOf<Offset?>(null) }
    var dragEnd by remember { mutableStateOf<Offset?>(null) }

    val hasSelection = dragStart != null && dragEnd != null &&
        abs(dragEnd!!.x - dragStart!!.x) > 12f && abs(dragEnd!!.y - dragStart!!.y) > 12f

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Redact / Mosaic") },
                navigationIcon = {
                    IconButton(onClick = onCancel) { Icon(Icons.Default.Close, "Cancel") }
                },
                actions = {
                    IconButton(
                        enabled = hasSelection && boxSize.width > 0 && boxSize.height > 0,
                        onClick = {
                            val s = dragStart!!
                            val e = dragEnd!!
                            val x = min(s.x, e.x) / boxSize.width
                            val y = min(s.y, e.y) / boxSize.height
                            val w = abs(e.x - s.x) / boxSize.width
                            val h = abs(e.y - s.y) / boxSize.height
                            onApplyRect(x, y, w, h, mode)
                        }
                    ) {
                        Icon(Icons.Default.Check, "Apply")
                    }
                }
            )
        },
        bottomBar = {
            Row(
                Modifier.fillMaxWidth().background(Color.White).padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally)
            ) {
                FilterChip(
                    selected = mode == FastScanNative.PRIVACY_REDACT,
                    onClick = { mode = FastScanNative.PRIVACY_REDACT },
                    label = { Text("Blackout Redact") }
                )
                FilterChip(
                    selected = mode == FastScanNative.PRIVACY_MOSAIC,
                    onClick = { mode = FastScanNative.PRIVACY_MOSAIC },
                    label = { Text("Mosaic Blur") }
                )
            }
        }
    ) { padding ->
        Box(
            Modifier
                .padding(padding)
                .fillMaxSize()
                .background(Color(0xFF0F172A))
                .padding(16.dp),
            contentAlignment = Alignment.Center
        ) {
            if (bitmap != null) {
                val imgAspect = bitmap.width.toFloat() / bitmap.height.coerceAtLeast(1).toFloat()
                Box(
                    Modifier
                        .aspectRatio(imgAspect)
                        .fillMaxSize()
                        .onSizeChanged { boxSize = it }
                        .pointerInput(Unit) {
                            detectDragGestures(
                                onDragStart = { start ->
                                    dragStart = start
                                    dragEnd = start
                                },
                                onDrag = { change, _ ->
                                    change.consume()
                                    dragEnd = Offset(
                                        change.position.x.coerceIn(0f, size.width.toFloat()),
                                        change.position.y.coerceIn(0f, size.height.toFloat())
                                    )
                                }
                            )
                        }
                ) {
                    Image(
                        bitmap = bitmap.asImageBitmap(),
                        contentDescription = "Privacy edit source",
                        modifier = Modifier.fillMaxSize(),
                        contentScale = ContentScale.FillBounds
                    )
                    Canvas(Modifier.fillMaxSize()) {
                        val s = dragStart
                        val e = dragEnd
                        if (s != null && e != null) {
                            val tl = Offset(min(s.x, e.x), min(s.y, e.y))
                            val sz = Size(abs(e.x - s.x), abs(e.y - s.y))
                            val fill = if (mode == FastScanNative.PRIVACY_REDACT) {
                                Color.Black.copy(alpha = 0.72f)
                            } else {
                                Color(0xFF38BDF8).copy(alpha = 0.35f)
                            }
                            drawRect(fill, topLeft = tl, size = sz)
                            drawRect(Color.White, topLeft = tl, size = sz, style = Stroke(3f))
                        }
                    }
                }
            }
        }
    }
}
