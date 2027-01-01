package com.fastscan.app

import ai.onnxruntime.OnnxTensor
import ai.onnxruntime.OrtEnvironment
import ai.onnxruntime.OrtSession
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import java.io.ByteArrayInputStream
import java.nio.FloatBuffer
import kotlin.math.max

/**
 * On-device ML document 4-corner detector powered by DocsaidLab/DocAligner (LCNet100 ONNX, Apache-2.0).
 *
 * Input:  'img'     float32 NCHW [1, 3, 256, 256], RGB normalized to 0..1
 * Output: 'heatmap' float32      [1, 4, H, W], Sigmoid heatmaps (0=TL, 1=TR, 2=BR, 3=BL)
 */
object DocCornerDetector {
    private const val MODEL_ASSET = "docaligner-lcnet100.onnx"
    private const val INPUT_SIZE = 256
    private const val MIN_CONFIDENCE = 0.25f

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
                        setOptimizationLevel(OrtSession.SessionOptions.OptLevel.ALL_OPT)
                    }
                    val ortSession = ortEnv.createSession(modelBytes, opts)
                    env = ortEnv
                    session = ortSession
                    ortEnv to ortSession
                } catch (_: Throwable) {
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
        val bitmap = decodeOrientedDownscaled(imageBytes, 640) ?: return null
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
            val rawOut = results[0].value
            val quad = extractCorners(rawOut)
            if (quad != null && isSaneQuad(quad)) quad else null
        } catch (_: Throwable) {
            null
        } finally {
            try { results?.close() } catch (_: Throwable) {}
            try { inputTensor?.close() } catch (_: Throwable) {}
        }
    }

    @Suppress("UNCHECKED_CAST")
    private fun extractCorners(rawOut: Any?): FloatArray? {
        val batch = rawOut as? Array<Array<Array<FloatArray>>> ?: return null
        if (batch.isEmpty() || batch[0].size < 4) return null
        val maps = batch[0]
        val out = FloatArray(8)

        for (c in 0 until 4) {
            val hm = maps[c]
            val h = hm.size
            val w = if (h > 0) hm[0].size else 0
            if (h <= 0 || w <= 0) return null

            var maxVal = 0f
            var peakX = 0
            var peakY = 0
            for (y in 0 until h) {
                val row = hm[y]
                for (x in 0 until w) {
                    val v = row[x]
                    if (v > maxVal) {
                        maxVal = v
                        peakX = x
                        peakY = y
                    }
                }
            }
            if (maxVal < MIN_CONFIDENCE) return null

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
                val row = hm[y]
                for (x in x0..x1) {
                    val v = row[x]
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
        return out
    }

    private fun isSaneQuad(q: FloatArray): Boolean {
        if (q.size != 8) return false
        // Shoelace area on normalized 0..1 quad must cover at least 12% of the image
        var area = 0f
        for (i in 0 until 4) {
            val j = (i + 1) % 4
            area += q[i * 2] * q[j * 2 + 1] - q[j * 2] * q[i * 2 + 1]
        }
        val normArea = kotlin.math.abs(area) * 0.5f
        return normArea in 0.12f..0.99f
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
