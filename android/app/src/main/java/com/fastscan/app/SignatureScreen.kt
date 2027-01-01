package com.fastscan.app

import android.graphics.Bitmap
import android.graphics.Canvas as AndroidCanvas
import android.graphics.Paint
import android.graphics.Path as AndroidPath
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import java.io.ByteArrayOutputStream

/**
 * Simple finger-draw signature pad that exports a transparent PNG ByteArray.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SignatureScreen(
    onCancel: () -> Unit,
    onConfirmPng: (ByteArray) -> Unit
) {
    val strokes = remember { mutableStateListOf<List<Offset>>() }
    var activeStroke by remember { mutableStateOf<List<Offset>>(emptyList()) }
    var padSize by remember { mutableStateOf(IntSize.Zero) }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Draw Signature") },
                navigationIcon = {
                    IconButton(onClick = onCancel) { Icon(Icons.Default.Close, "Cancel") }
                },
                actions = {
                    IconButton(onClick = {
                        strokes.clear()
                        activeStroke = emptyList()
                    }) {
                        Icon(Icons.Default.DeleteOutline, "Clear")
                    }
                    IconButton(
                        enabled = strokes.isNotEmpty() && padSize.width > 0 && padSize.height > 0,
                        onClick = {
                            val png = renderSignaturePng(strokes, padSize.width, padSize.height)
                            onConfirmPng(png)
                        }
                    ) {
                        Icon(Icons.Default.Check, "Stamp Signature")
                    }
                }
            )
        }
    ) { padding ->
        Column(
            Modifier
                .padding(padding)
                .fillMaxSize()
                .background(Color(0xFFF6F8F8))
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Text(
                "Sign inside the box below. It will be stamped onto the bottom-right corner of the page.",
                style = MaterialTheme.typography.bodyMedium,
                color = Color.DarkGray
            )
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(260.dp)
                    .background(Color.White, RoundedCornerShape(16.dp))
                    .border(1.dp, Color(0xFFCBD5E1), RoundedCornerShape(16.dp))
                    .onSizeChanged { padSize = it }
                    .pointerInput(Unit) {
                        detectDragGestures(
                            onDragStart = { start -> activeStroke = listOf(start) },
                            onDrag = { change, _ ->
                                change.consume()
                                activeStroke = activeStroke + change.position
                            },
                            onDragEnd = {
                                if (activeStroke.size > 1) strokes.add(activeStroke)
                                activeStroke = emptyList()
                            },
                            onDragCancel = { activeStroke = emptyList() }
                        )
                    }
            ) {
                Canvas(Modifier.fillMaxSize()) {
                    val strokeStyle = Stroke(width = 8f, cap = StrokeCap.Round, join = StrokeJoin.Round)
                    (strokes + listOf(activeStroke)).forEach { pts ->
                        if (pts.size > 1) {
                            val path = Path().apply {
                                moveTo(pts[0].x, pts[0].y)
                                for (i in 1 until pts.size) {
                                    lineTo(pts[i].x, pts[i].y)
                                }
                            }
                            drawPath(path, color = Color(0xFF0F172A), style = strokeStyle)
                        }
                    }
                }
            }
        }
    }
}

private fun renderSignaturePng(strokes: List<List<Offset>>, srcW: Int, srcH: Int): ByteArray {
    val targetW = 480
    val targetH = ((targetW.toFloat() / srcW.coerceAtLeast(1)) * srcH).toInt().coerceAtLeast(120)
    val sx = targetW.toFloat() / srcW.coerceAtLeast(1)
    val sy = targetH.toFloat() / srcH.coerceAtLeast(1)

    val bmp = Bitmap.createBitmap(targetW, targetH, Bitmap.Config.ARGB_8888)
    val canvas = AndroidCanvas(bmp)
    val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = android.graphics.Color.rgb(15, 23, 42)
        style = Paint.Style.STROKE
        strokeWidth = 6f
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }

    strokes.forEach { pts ->
        if (pts.size > 1) {
            val path = AndroidPath().apply {
                moveTo(pts[0].x * sx, pts[0].y * sy)
                for (i in 1 until pts.size) {
                    lineTo(pts[i].x * sx, pts[i].y * sy)
                }
            }
            canvas.drawPath(path, paint)
        }
    }

    val out = ByteArrayOutputStream()
    bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
    bmp.recycle()
    return out.toByteArray()
}
