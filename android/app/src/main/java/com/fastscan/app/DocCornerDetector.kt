package com.fastscan.app

import ai.onnxruntime.OnnxTensor
import ai.onnxruntime.OrtEnvironment
import ai.onnxruntime.OrtSession
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import android.util.Log
import java.io.ByteArrayInputStream
import java.nio.FloatBuffer
import kotlin.math.abs
import kotlin.math.acos
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min

/**
 * On-device ML document 4-corner detector powered by DocsaidLab/DocAligner (LCNet100 ONNX, Apache-2.0).
 *
 * Input:  'img'     float32 NCHW [1, 3, 256, 256], RGB normalized to 0..1
 * Output: 'heatmap' float32      [1, 4, H, W], Sigmoid heatmaps (0=TL, 1=TR, 2=BR, 3=BL)
 */
object DocCornerDetector {
    private const val TAG = "OxideScanDebug"
    private const val MODEL_ASSET = "docaligner-lcnet100.onnx"
    private const val INPUT_SIZE = 256
    // Reject low-confidence heatmap peaks so doubtful crops fall back to full image.
    private const val MIN_CONFIDENCE = 0.35f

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
     * Runs DocAligner on encoded JPEG/PNG bytes and returns normalized corners
     * `[tlx, tly, trx, try, brx, bry, blx, bly]` in 0..1, or `null` if low confidence.
     */
    fun detectNormalizedQuad(context: Context, imageBytes: ByteArray): FloatArray? {
        val (ortEnv, ortSession) = ensureSession(context) ?: return null
        val bitmap = decodeOrientedDownscaled(imageBytes, 640) ?: run {
            lastStatus = "decode_null"
            return null
        }
        val resized = Bitmap.createScaledBitmap(bitmap, INPUT_SIZE, INPUT_SIZE, true)
        if (resized !== bitmap) bitmap.recycle()

        val pixels = IntArray(INPUT_SIZE * INPUT_SIZE)
        resized.getPixels(pixels, 0, INPUT_SIZE, 0, 0, INPUT_SIZE, INPUT_SIZE)
        resized.recycle()

        val plane = INPUT_SIZE * INPUT_SIZE
        val floatData = FloatArray(3 * plane)
        for (i in 0 until plane) {
            val c = pixels[i]
            floatData[i] = ((c shr 16) and 0xFF) / 255.0f
            floatData[plane + i] = ((c shr 8) and 0xFF) / 255.0f
            floatData[2 * plane + i] = (c and 0xFF) / 255.0f
        }

        val shape = longArrayOf(1, 3, INPUT_SIZE.toLong(), INPUT_SIZE.toLong())
        var inputTensor: OnnxTensor? = null
        var results: OrtSession.Result? = null
        return try {
            inputTensor = OnnxTensor.createTensor(ortEnv, FloatBuffer.wrap(floatData), shape)
            val inputName = ortSession.inputNames.firstOrNull() ?: "img"
            results = ortSession.run(mapOf(inputName to inputTensor))

            val outTensor = results[0] as? OnnxTensor ?: run {
                lastStatus = "output_not_tensor: ${results[0]?.javaClass?.simpleName}"
                return null
            }
            val outShape = outTensor.info.shape
            val fb = outTensor.floatBuffer
            val rawQuad = extractCornersFromBuffer(fb, outShape)
            if (rawQuad != null) {
                val ordered = orderQuadCw(rawQuad)
                val reason = validateNormalizedQuad(ordered)
                val peaksStr = lastPeaks.joinToString(",") { "%.3f".format(it) }
                val quadStr = ordered.joinToString(",") { "%.3f".format(it) }
                if (reason == null) {
                    lastDetector = "docaligner_ml"
                    lastValidation = "ok"
                    lastStatus = "ok conf=%.3f peaks=[%s]".format(lastConfidence, peaksStr)
                    Log.i(TAG, "detect detector=docaligner_ml conf=%.3f peaks=[%s] val=ok quad=[%s] shape=%s".format(
                        lastConfidence, peaksStr, quadStr, outShape.contentToString()
                    ))
                    ordered
                } else {
                    lastDetector = "full_image_fallback"
                    lastValidation = reason
                    lastStatus = "rejected:$reason conf=%.3f peaks=[%s]".format(lastConfidence, peaksStr)
                    Log.w(TAG, "detect detector=full_image_fallback conf=%.3f peaks=[%s] val=%s quad=[%s]".format(
                        lastConfidence, peaksStr, reason, quadStr
                    ))
                    null
                }
            } else {
                lastDetector = "full_image_fallback"
                Log.w(TAG, "detect detector=full_image_fallback conf=%.3f val=%s".format(lastConfidence, lastStatus))
                null
            }
        } catch (t: Throwable) {
            lastStatus = "run_error: ${t.javaClass.simpleName}: ${t.message}"
            Log.e(TAG, lastStatus, t)
            null
        } finally {
            try { results?.close() } catch (_: Throwable) {}
            try { inputTensor?.close() } catch (_: Throwable) {}
        }
    }

    private fun extractCornersFromBuffer(fb: FloatBuffer, shape: LongArray): FloatArray? {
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
        lastPeaks = peaks
        lastConfidence = minPeak
        if (minPeak < MIN_CONFIDENCE) {
            lastValidation = "low_conf"
            lastStatus = "low_conf min=%.3f peaks=[%s]".format(
                minPeak, peaks.joinToString(",") { "%.3f".format(it) }
            )
            return null
        }
        lastStatus = "peaks=${peaks.joinToString(",") { "%.2f".format(it) }}"
        return out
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
