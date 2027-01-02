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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp

/**
 * Interactive 4-corner manual crop screen.
 * Corners are normalized [tlx, tly, trx, try, brx, bry, blx, bly] in 0..1.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CropScreen(
    imageBytes: ByteArray,
    initialQuad: FloatArray,
    onCancel: () -> Unit,
    onApply: (FloatArray) -> Unit
) {
    val bitmap = remember(imageBytes) { BitmapFactory.decodeByteArray(imageBytes, 0, imageBytes.size) }
    val corners = remember(initialQuad) {
        mutableStateListOf(
            Offset(initialQuad.getOrElse(0) { 0.05f }, initialQuad.getOrElse(1) { 0.05f }),
            Offset(initialQuad.getOrElse(2) { 0.95f }, initialQuad.getOrElse(3) { 0.05f }),
            Offset(initialQuad.getOrElse(4) { 0.95f }, initialQuad.getOrElse(5) { 0.95f }),
            Offset(initialQuad.getOrElse(6) { 0.05f }, initialQuad.getOrElse(7) { 0.95f })
        )
    }
    var boxSize by remember { mutableStateOf(IntSize.Zero) }
    var activeCorner by remember { mutableIntStateOf(-1) }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Adjust Crop Corners") },
                navigationIcon = {
                    IconButton(onClick = onCancel) { Icon(Icons.Default.Close, "Cancel") }
                },
                actions = {
                    TextButton(onClick = {
                        corners[0] = Offset(0f, 0f)
                        corners[1] = Offset(1f, 0f)
                        corners[2] = Offset(1f, 1f)
                        corners[3] = Offset(0f, 1f)
                    }) {
                        Text("Reset")
                    }
                    IconButton(onClick = {
                        onApply(
                            floatArrayOf(
                                corners[0].x, corners[0].y,
                                corners[1].x, corners[1].y,
                                corners[2].x, corners[2].y,
                                corners[3].x, corners[3].y
                            )
                        )
                    }) {
                        Icon(Icons.Default.Check, "Apply")
                    }
                }
            )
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
                        .pointerInput(boxSize) {
                            detectDragGestures(
                                onDragStart = { start ->
                                    if (boxSize.width == 0 || boxSize.height == 0) return@detectDragGestures
                                    var best = -1
                                    var bestDist = 110f
                                    corners.forEachIndexed { idx, c ->
                                        val px = Offset(c.x * boxSize.width, c.y * boxSize.height)
                                        val d = (px - start).getDistance()
                                        if (d < bestDist) {
                                            bestDist = d
                                            best = idx
                                        }
                                    }
                                    activeCorner = best
                                },
                                onDragEnd = { activeCorner = -1 },
                                onDragCancel = { activeCorner = -1 },
                                onDrag = { change, _ ->
                                    if (activeCorner in 0..3 && boxSize.width > 0 && boxSize.height > 0) {
                                        change.consume()
                                        val nx = (change.position.x / boxSize.width).coerceIn(0f, 1f)
                                        val ny = (change.position.y / boxSize.height).coerceIn(0f, 1f)
                                        corners[activeCorner] = Offset(nx, ny)
                                    }
                                }
                            )
                        }
                ) {
                    Image(
                        bitmap = bitmap.asImageBitmap(),
                        contentDescription = "Crop source",
                        modifier = Modifier.fillMaxSize(),
                        contentScale = ContentScale.FillBounds
                    )
                    Canvas(Modifier.fillMaxSize()) {
                        val pts = corners.map { Offset(it.x * size.width, it.y * size.height) }
                        val path = Path().apply {
                            moveTo(pts[0].x, pts[0].y)
                            lineTo(pts[1].x, pts[1].y)
                            lineTo(pts[2].x, pts[2].y)
                            lineTo(pts[3].x, pts[3].y)
                            close()
                        }
                        drawPath(path, color = Color(0xFFF28D49).copy(alpha = 0.22f))
                        drawPath(path, color = Color(0xFFF28D49), style = Stroke(width = 6f))
                        pts.forEach { p ->
                            drawCircle(Color.White, radius = 22f, center = p)
                            drawCircle(Color(0xFFD96B27), radius = 14f, center = p)
                        }
                    }
                }
            }
        }
    }
}
