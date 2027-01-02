package com.fastscan.app

import ai.onnxruntime.OnnxTensor
import ai.onnxruntime.OrtEnvironment
import ai.onnxruntime.OrtSession
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.media.ExifInterface
import android.util.Log
import java.io.ByteArrayInputStream
import java.io.File
import java.io.FileOutputStream
import java.nio.FloatBuffer
import kotlin.math.abs
import kotlin.math.acos
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * On-device ML document 4-corner detector powered by DocsaidLab/DocAligner (LCNet100 ONNX, Apache-2.0).
 *
 * Input:  'img'     float32 NCHW [1, 3, 256, 256], RGB normalized to 0..1
 * Output: 'heatmap' float32      [1, 4, H, W], Sigmoid heatmaps (0=TL, 1=TR, 2=BR, 3=BL)
 *
 * Runs 3 padded passes (0%, 10%, 25% black border) and accepts a crop only when
 * at least 2 valid runs agree within 4% of the image diagonal.
 */
object DocCornerDetector {
    private const val TAG = "OxideScanDebug"
    private const val MODEL_ASSET = "docaligner-lcnet100.onnx"
    private const val INPUT_SIZE = 256
    // Reject low-confidence heatmap peaks so doubtful crops fall back to full image.
    private const val MIN_CONFIDENCE = 0.35f
    // Multi-padding fractions around the oriented input bitmap.
    private val PAD_FRACTIONS = floatArrayOf(0.0f, 0.10f, 0.25f)
    // Padding border color (kept black per user's ONNX test; gray comparison requires onnxruntime).
    private const val PAD_COLOR = Color.BLACK
    // Input channel order (RGB per model card; BGR comparison requires onnxruntime).
    private const val USE_BGR = false
    // Two valid runs must agree on all 4 corners within 4% of image diagonal.
    private const val MAX_AGREE_DIAG_FRAC = 0.04f

    private data class PadRunResult(
        val padFrac: Float,
        val minPeak: Float,
        val peaks: FloatArray,
        val quad: FloatArray?,
        val validation: String
    )

    @Volatile
    var lastStatus: String = "uninitialized"
        private set

    @Volatile
    var lastDetector: String = "none"
        private set

    @Volatile
    var lastConfidence: Float = 0f
        private set

    @Volatile
    var lastValidation: String = "none"
        private set

    @Volatile
    var lastPeaks: FloatArray = FloatArray(4)
        private set

    @Volatile
    private var env: OrtEnvironment? = null

    @Volatile
    private var session: OrtSession? = null

    private fun ensureSession(context: Context): Pair<OrtEnvironment, OrtSession>? {
        val existingEnv = env
        val existingSession = session
        if (existingEnv != null && existingSession != null) {
            return existingEnv to existingSession
        }
        return synchronized(this) {
            if (env != null && session != null) {
                env!! to session!!
            } else {
                try {
                    val ortEnv = OrtEnvironment.getEnvironment()
                    val modelBytes = context.assets.open(MODEL_ASSET).use { it.readBytes() }
                    val opts = OrtSession.SessionOptions().apply {
                        setIntraOpNumThreads(2)
                        setOptimizationLevel(OrtSession.SessionOptions.OptLevel.BASIC_OPT)
                    }
                    val ortSession = ortEnv.createSession(modelBytes, opts)
                    env = ortEnv
                    session = ortSession
                    lastStatus = "ready (inputs=${ortSession.inputNames}, outputs=${ortSession.outputNames})"
                    Log.i(TAG, lastStatus)
                    ortEnv to ortSession
                } catch (t: Throwable) {
                    lastStatus = "init_error: ${t.javaClass.simpleName}: ${t.message}"
                    Log.e(TAG, lastStatus, t)
                    null
                }
            }
        }
    }

    /**
     * Runs DocAligner with 0%, 10%, and 25% black padding, maps corners back to
     * original image coordinates, and accepts a crop only when at least two valid
     * runs agree within 4% of the image diagonal. Returns `null` to keep full image.
     */
    fun detectNormalizedQuad(context: Context, imageBytes: ByteArray): FloatArray? {
        val (ortEnv, ortSession) = ensureSession(context) ?: return null
        val bitmap = decodeOrientedDownscaled(imageBytes, 640) ?: run {
            lastStatus = "decode_null"
            lastDetector = "full_image_fallback"
            lastValidation = "decode_null"
            return null
        }

        return try {
            val origW = bitmap.width
            val origH = bitmap.height
            val diag = hypot(origW.toDouble(), origH.toDouble()).toFloat().coerceAtLeast(1f)
            val runs = mutableListOf<PadRunResult>()

            for (padFrac in PAD_FRACTIONS) {
                val r = runSinglePass(ortEnv, ortSession, bitmap, padFrac)
                runs.add(r)
                val peaksStr = r.peaks.joinToString(",") { "%.3f".format(it) }
                val quadStr = r.quad?.joinToString(",") { "%.3f".format(it) } ?: "null"
                val padPct = (padFrac * 100).roundToInt()
                val colorName = if (USE_BGR) "bgr" else "rgb"
                Log.i(
                    TAG,
                    "detect_run pad=$padPct% color=$colorName conf=${"%.3f".format(r.minPeak)} peaks=[$peaksStr] val=${r.validation} quad=[$quadStr]"
                )
            }

            val validRuns = runs.filter { it.quad != null }
            var bestConsensus: FloatArray? = null
            var bestAgreeLabels = ""
            var bestScore = -1f
            var bestMinPeak = 0f
            var bestPeaks = FloatArray(4)
            var minObservedPairDiag = Float.MAX_VALUE

            // Find all pairs of valid runs that agree on every corner within 4% of diagonal.
            for (i in validRuns.indices) {
                for (j in (i + 1) until validRuns.size) {
                    val ri = validRuns[i]
                    val rj = validRuns[j]
                    val distFrac = maxCornerDistDiagFrac(ri.quad!!, rj.quad!!, origW.toFloat(), origH.toFloat(), diag)
                    if (distFrac < minObservedPairDiag) minObservedPairDiag = distFrac
                    if (distFrac <= MAX_AGREE_DIAG_FRAC) {
                        val group = validRuns.filter { rk ->
                            maxCornerDistDiagFrac(ri.quad, rk.quad!!, origW.toFloat(), origH.toFloat(), diag) <= MAX_AGREE_DIAG_FRAC &&
                                maxCornerDistDiagFrac(rj.quad, rk.quad, origW.toFloat(), origH.toFloat(), diag) <= MAX_AGREE_DIAG_FRAC
                        }
                        val score = group.size * 10f + group.map { it.minPeak }.average().toFloat()
                        if (score > bestScore) {
                            val avgQuad = FloatArray(8)
                            for (k in 0 until 8) {
                                avgQuad[k] = (group.sumOf { it.quad!![k].toDouble() } / group.size).toFloat().coerceIn(0f, 1f)
                            }
                            val ordered = orderQuadCw(avgQuad)
                            val recheck = validateNormalizedQuad(ordered)
                            if (recheck == null) {
                                bestScore = score
                                bestConsensus = ordered
                                bestAgreeLabels = group.joinToString(",") { "${(it.padFrac * 100).roundToInt()}%" }
                                bestMinPeak = group.maxOf { it.minPeak }
                                bestPeaks = group.maxByOrNull { it.minPeak }?.peaks ?: FloatArray(4)
                            }
                        }
                    }
                }
            }

            if (bestConsensus != null) {
                lastDetector = "docaligner_ml"
                lastConfidence = bestMinPeak
                lastPeaks = bestPeaks
                lastValidation = "consensus:$bestAgreeLabels"
                val confStr = "%.3f".format(bestMinPeak)
                val finalQuadStr = bestConsensus.joinToString(",") { "%.3f".format(it) }
                lastStatus = "ok [$bestAgreeLabels] conf=$confStr"
                val overlayPath = saveQuadOverlay(context, bitmap, bestConsensus, true)
                Log.i(
                    TAG,
                    "detect_final decision=ACCEPT agreeing=[$bestAgreeLabels] conf=$confStr quad=[$finalQuadStr] overlay=${overlayPath ?: "none"}"
                )
                bestConsensus
            } else {
                val reason = when {
                    validRuns.isEmpty() -> "no_valid_runs"
                    validRuns.size == 1 -> "single_valid_run"
                    else -> "no_consensus"
                }
                val bestAny = validRuns.maxByOrNull { it.minPeak } ?: runs.maxByOrNull { it.minPeak }
                lastDetector = "full_image_fallback"
                lastConfidence = bestAny?.minPeak ?: 0f
                lastPeaks = bestAny?.peaks ?: FloatArray(4)
                lastValidation = reason
                lastStatus = "rejected:$reason valid=${validRuns.size}/${runs.size}"
                val overlayPath = saveQuadOverlay(context, bitmap, bestAny?.quad, false)
                val pairStr = if (minObservedPairDiag < Float.MAX_VALUE) "%.4f".format(minObservedPairDiag) else "na"
                Log.w(
                    TAG,
                    "detect_final decision=REJECT reason=$reason valid=${validRuns.size}/${runs.size} minPairDiag=$pairStr overlay=${overlayPath ?: "none"}"
                )
                null
            }
        } finally {
            bitmap.recycle()
        }
    }

    private fun runSinglePass(
        ortEnv: OrtEnvironment,
        ortSession: OrtSession,
        src: Bitmap,
        padFrac: Float
    ): PadRunResult {
        val origW = src.width
        val origH = src.height
        val padX = (origW * padFrac).roundToInt()
        val padY = (origH * padFrac).roundToInt()
        val paddedW = origW + 2 * padX
        val paddedH = origH + 2 * padY

        val padded = if (padX > 0 || padY > 0) {
            Bitmap.createBitmap(paddedW, paddedH, Bitmap.Config.ARGB_8888).also { bmp ->
                val canvas = Canvas(bmp)
                canvas.drawColor(PAD_COLOR)
                canvas.drawBitmap(src, padX.toFloat(), padY.toFloat(), null)
            }
        } else {
            src
        }

        val resized = Bitmap.createScaledBitmap(padded, INPUT_SIZE, INPUT_SIZE, true)
        if (padded !== src) padded.recycle()

        val pixels = IntArray(INPUT_SIZE * INPUT_SIZE)
        resized.getPixels(pixels, 0, INPUT_SIZE, 0, 0, INPUT_SIZE, INPUT_SIZE)
        if (resized !== src) resized.recycle()

        val plane = INPUT_SIZE * INPUT_SIZE
        val floatData = FloatArray(3 * plane)
        for (i in 0 until plane) {
            val c = pixels[i]
            val r = ((c shr 16) and 0xFF) / 255.0f
            val g = ((c shr 8) and 0xFF) / 255.0f
            val b = (c and 0xFF) / 255.0f
            if (USE_BGR) {
                floatData[i] = b
                floatData[plane + i] = g
                floatData[2 * plane + i] = r
            } else {
                floatData[i] = r
                floatData[plane + i] = g
                floatData[2 * plane + i] = b
            }
        }

        val shape = longArrayOf(1, 3, INPUT_SIZE.toLong(), INPUT_SIZE.toLong())
        var inputTensor: OnnxTensor? = null
        var results: OrtSession.Result? = null
        return try {
            inputTensor = OnnxTensor.createTensor(ortEnv, FloatBuffer.wrap(floatData), shape)
            val inputName = ortSession.inputNames.firstOrNull() ?: "img"
            results = ortSession.run(mapOf(inputName to inputTensor))

            val outTensor = results[0] as? OnnxTensor
                ?: return PadRunResult(padFrac, 0f, FloatArray(4), null, "output_not_tensor")
            val outShape = outTensor.info.shape
            val fb = outTensor.floatBuffer
            val extracted = extractCornersWithPeaks(fb, outShape)
                ?: return PadRunResult(padFrac, 0f, FloatArray(4), null, "bad_output")

            val (paddedQuad, peaks, minPeak) = extracted
            if (minPeak < MIN_CONFIDENCE) {
                return PadRunResult(padFrac, minPeak, peaks, null, "low_conf")
            }

            // Map corners back from padded image coordinates into original 0..1 coordinates and clamp.
            val unpadded = FloatArray(8)
            for (i in 0 until 4) {
                val px = paddedQuad[i * 2] * paddedW - padX
                val py = paddedQuad[i * 2 + 1] * paddedH - padY
                unpadded[i * 2] = (px / origW).coerceIn(0f, 1f)
                unpadded[i * 2 + 1] = (py / origH).coerceIn(0f, 1f)
            }
            val ordered = orderQuadCw(unpadded)
            val reason = validateNormalizedQuad(ordered)
            if (reason == null) {
                PadRunResult(padFrac, minPeak, peaks, ordered, "ok")
            } else {
                PadRunResult(padFrac, minPeak, peaks, null, reason)
            }
        } catch (t: Throwable) {
            Log.e(TAG, "detect_run pad=${(padFrac * 100).roundToInt()}% error: ${t.javaClass.simpleName}: ${t.message}", t)
            PadRunResult(padFrac, 0f, FloatArray(4), null, "run_error")
        } finally {
            try { results?.close() } catch (_: Throwable) {}
            try { inputTensor?.close() } catch (_: Throwable) {}
        }
    }

    private fun maxCornerDistDiagFrac(
        a: FloatArray,
        b: FloatArray,
        origW: Float,
        origH: Float,
        diag: Float
    ): Float {
        var maxD = 0f
        for (i in 0 until 4) {
            val dx = (a[i * 2] - b[i * 2]) * origW
            val dy = (a[i * 2 + 1] - b[i * 2 + 1]) * origH
            val d = hypot(dx.toDouble(), dy.toDouble()).toFloat() / diag
            if (d > maxD) maxD = d
        }
        return maxD
    }

    private fun saveQuadOverlay(
        context: Context,
        src: Bitmap,
        quad: FloatArray?,
        accepted: Boolean
    ): String? {
        return try {
            val dir = File(context.getExternalFilesDir(null) ?: context.cacheDir, "debug_overlays")
            dir.mkdirs()
            val out = src.copy(Bitmap.Config.ARGB_8888, true)
            val canvas = Canvas(out)
            val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.STROKE
                strokeWidth = (max(out.width, out.height) / 160f).coerceIn(3f, 8f)
                color = if (accepted) Color.rgb(242, 120, 40) else Color.rgb(80, 200, 120)
            }
            if (quad != null && quad.size == 8) {
                val path = Path().apply {
                    moveTo(quad[0] * out.width, quad[1] * out.height)
                    lineTo(quad[2] * out.width, quad[3] * out.height)
                    lineTo(quad[4] * out.width, quad[5] * out.height)
                    lineTo(quad[6] * out.width, quad[7] * out.height)
                    close()
                }
                canvas.drawPath(path, stroke)
                val dotColors = intArrayOf(
                    Color.rgb(40, 220, 80),   // TL green
                    Color.rgb(250, 220, 40),  // TR yellow
                    Color.rgb(235, 60, 60),   // BR red
                    Color.rgb(60, 140, 245)   // BL blue
                )
                val r = stroke.strokeWidth * 2f
                val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
                for (i in 0 until 4) {
                    fill.color = dotColors[i]
                    canvas.drawCircle(quad[i * 2] * out.width, quad[i * 2 + 1] * out.height, r, fill)
                }
            } else {
                canvas.drawRect(0f, 0f, out.width.toFloat(), out.height.toFloat(), stroke)
            }
            val file = File(dir, "overlay_${System.currentTimeMillis()}_${if (accepted) "accept" else "reject"}.png")
            FileOutputStream(file).use { out.compress(Bitmap.CompressFormat.PNG, 90, it) }
            out.recycle()
            file.absolutePath
        } catch (_: Throwable) {
            null
        }
    }

    private fun extractCornersWithPeaks(fb: FloatBuffer, shape: LongArray): Triple<FloatArray, FloatArray, Float>? {
        if (shape.size != 4 || shape[1] < 4L) {
            lastStatus = "bad_shape: ${shape.contentToString()}"
            return null
        }
        val h = shape[2].toInt()
        val w = shape[3].toInt()
        val mapSize = h * w
        if (mapSize <= 0 || fb.remaining() < 4 * mapSize) {
            lastStatus = "bad_buffer: rem=${fb.remaining()} need=${4 * mapSize}"
            return null
        }

        val data = FloatArray(4 * mapSize)
        fb.get(data)

        val out = FloatArray(8)
        val peaks = FloatArray(4)
        var minPeak = 1f
        for (c in 0 until 4) {
            val offset = c * mapSize
            var maxVal = -1f
            var peakX = 0
            var peakY = 0
            for (y in 0 until h) {
                val rowOff = offset + y * w
                for (x in 0 until w) {
                    val v = data[rowOff + x]
                    if (v > maxVal) {
                        maxVal = v
                        peakX = x
                        peakY = y
                    }
                }
            }
            peaks[c] = maxVal
            if (maxVal < minPeak) minPeak = maxVal

            // Sub-pixel centroid refinement in 5x5 window around peak
            var sumW = 0f
            var sumX = 0f
            var sumY = 0f
            val y0 = (peakY - 2).coerceAtLeast(0)
            val y1 = (peakY + 2).coerceAtMost(h - 1)
            val x0 = (peakX - 2).coerceAtLeast(0)
            val x1 = (peakX + 2).coerceAtMost(w - 1)
            val thr = maxVal * 0.5f
            for (y in y0..y1) {
                val rowOff = offset + y * w
                for (x in x0..x1) {
                    val v = data[rowOff + x]
                    if (v >= thr) {
                        sumW += v
                        sumX += x * v
                        sumY += y * v
                    }
                }
            }
            val cx = if (sumW > 0f) sumX / sumW else peakX.toFloat()
            val cy = if (sumW > 0f) sumY / sumW else peakY.toFloat()

            out[c * 2] = (cx / (w - 1).coerceAtLeast(1)).coerceIn(0f, 1f)
            out[c * 2 + 1] = (cy / (h - 1).coerceAtLeast(1)).coerceIn(0f, 1f)
        }
        return Triple(out, peaks, minPeak)
    }

    /**
     * Orders 4 normalized corner points clockwise around their centroid starting
     * from the top-left vertex (smallest x + y), matching Rust Quad::from_points.
     */
    private fun orderQuadCw(q: FloatArray): FloatArray {
        val pts = (0 until 4).map { q[it * 2] to q[it * 2 + 1] }
        val cx = pts.map { it.first }.average().toFloat()
        val cy = pts.map { it.second }.average().toFloat()
        val sorted = pts.sortedBy { atan2((it.second - cy).toDouble(), (it.first - cx).toDouble()) }
        var tlIdx = 0
        var minSum = Float.MAX_VALUE
        sorted.forEachIndexed { idx, p ->
            val s = p.first + p.second
            if (s < minSum) {
                minSum = s
                tlIdx = idx
            }
        }
        val rotated = (0 until 4).map { sorted[(tlIdx + it) % 4] }.toMutableList()
        var signedArea = 0f
        for (i in 0 until 4) {
            val j = (i + 1) % 4
            signedArea += rotated[i].first * rotated[j].second - rotated[j].first * rotated[i].second
        }
        if (signedArea < 0f) {
            val tmp = rotated[1]
            rotated[1] = rotated[3]
            rotated[3] = tmp
        }
        return floatArrayOf(
            rotated[0].first, rotated[0].second,
            rotated[1].first, rotated[1].second,
            rotated[2].first, rotated[2].second,
            rotated[3].first, rotated[3].second
        )
    }

    private fun cross2d(ax: Float, ay: Float, bx: Float, by: Float, cx: Float, cy: Float): Float =
        (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)

    private fun angleDeg(
        ax: Float, ay: Float, vx: Float, vy: Float, bx: Float, by: Float
    ): Float {
        val v1x = ax - vx
        val v1y = ay - vy
        val v2x = bx - vx
        val v2y = by - vy
        val n1 = hypot(v1x.toDouble(), v1y.toDouble()).toFloat()
        val n2 = hypot(v2x.toDouble(), v2y.toDouble()).toFloat()
        if (n1 < 1e-4f || n2 < 1e-4f) return 0f
        val cos = ((v1x * v2x + v1y * v2y) / (n1 * n2)).coerceIn(-1f, 1f)
        return Math.toDegrees(acos(cos.toDouble())).toFloat()
    }

    /**
     * Validates a normalized quad with the same tilt-friendly rules as Rust validate_quad.
     * Returns null when valid, or a short rejection reason string.
     */
    private fun validateNormalizedQuad(q: FloatArray): String? {
        if (q.size != 8) return "bad_size"
        if (q.any { !it.isFinite() }) return "non_finite_coord"

        var sign = 0
        for (i in 0 until 4) {
            val j = (i + 1) % 4
            val k = (i + 2) % 4
            val c = cross2d(q[i * 2], q[i * 2 + 1], q[j * 2], q[j * 2 + 1], q[k * 2], q[k * 2 + 1])
            if (abs(c) < 1e-5f) return "collinear_or_degenerate"
            val s = if (c > 0f) 1 else -1
            if (sign == 0) sign = s else if (sign != s) return "not_convex"
        }

        var area = 0f
        for (i in 0 until 4) {
            val j = (i + 1) % 4
            area += q[i * 2] * q[j * 2 + 1] - q[j * 2] * q[i * 2 + 1]
        }
        val normArea = abs(area) * 0.5f
        if (normArea < 0.15f) return "area_too_small"
        if (normArea > 0.995f) return "area_full_image"

        val top = hypot((q[2] - q[0]).toDouble(), (q[3] - q[1]).toDouble()).toFloat()
        val right = hypot((q[4] - q[2]).toDouble(), (q[5] - q[3]).toDouble()).toFloat()
        val bottom = hypot((q[6] - q[4]).toDouble(), (q[7] - q[5]).toDouble()).toFloat()
        val left = hypot((q[0] - q[6]).toDouble(), (q[1] - q[7]).toDouble()).toFloat()
        if (min(top, bottom) < 0.10f || min(left, right) < 0.10f) return "side_too_short"

        val hRatio = max(top, bottom) / min(top, bottom)
        val vRatio = max(left, right) / min(left, right)
        if (hRatio > 2.2f || vRatio > 2.2f) return "side_ratio_extreme"

        val angles = listOf(
            angleDeg(q[6], q[7], q[0], q[1], q[2], q[3]),
            angleDeg(q[0], q[1], q[2], q[3], q[4], q[5]),
            angleDeg(q[2], q[3], q[4], q[5], q[6], q[7]),
            angleDeg(q[4], q[5], q[6], q[7], q[0], q[1])
        )
        if (angles.any { it < 35f || it > 145f }) return "angle_out_of_range"

        val w = max(top, bottom)
        val h = max(left, right)
        val aspect = max(w, h) / min(w, h).coerceAtLeast(1e-4f)
        if (aspect > 4.5f) return "aspect_too_extreme"

        return null
    }

    private fun decodeOrientedDownscaled(bytes: ByteArray, maxSide: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        val largest = max(bounds.outWidth, bounds.outHeight)
        if (largest <= 0) return null
        var sample = 1
        while (largest / sample > maxSide * 2) sample *= 2
        val bmp = BitmapFactory.decodeByteArray(
            bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample }
        ) ?: return null

        val orient = try {
            ExifInterface(ByteArrayInputStream(bytes))
                .getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
        } catch (_: Exception) {
            ExifInterface.ORIENTATION_NORMAL
        }
        val deg = when (orient) {
            ExifInterface.ORIENTATION_ROTATE_90 -> 90f
            ExifInterface.ORIENTATION_ROTATE_180 -> 180f
            ExifInterface.ORIENTATION_ROTATE_270 -> 270f
            else -> 0f
        }
        return if (deg != 0f) {
            val m = Matrix().apply { postRotate(deg) }
            val rot = Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height, m, true)
            bmp.recycle()
            rot
        } else bmp
    }
}
