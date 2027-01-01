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
import kotlin.math.max

/**
 * On-device ML document 4-corner detector powered by DocsaidLab/DocAligner (LCNet100 ONNX, Apache-2.0).
 *
 * Input:  'img'     float32 NCHW [1, 3, 256, 256], RGB normalized to 0..1
 * Output: 'heatmap' float32      [1, 4, H, W], Sigmoid heatmaps (0=TL, 1=TR, 2=BR, 3=BL)
 */
object DocCornerDetector {
    private const val TAG = "OxideScanML"
    private const val MODEL_ASSET = "docaligner-lcnet100.onnx"
    private const val INPUT_SIZE = 256
    private const val MIN_CONFIDENCE = 0.12f

    @Volatile
    var lastStatus: String = "uninitialized"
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
            val quad = extractCornersFromBuffer(fb, outShape)
            if (quad != null && isSaneQuad(quad)) {
                lastStatus = "ok (shape=${outShape.contentToString()})"
                Log.i(TAG, lastStatus)
                quad
            } else {
                Log.w(TAG, "fallback: $lastStatus")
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
            if (maxVal < MIN_CONFIDENCE) {
                lastStatus = "low_conf: c=$c peak=$maxVal"
                return null
            }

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
        lastStatus = "peaks=${peaks.joinToString(",") { "%.2f".format(it) }}"
        return out
    }

    private fun isSaneQuad(q: FloatArray): Boolean {
        if (q.size != 8) return false
        var area = 0f
        for (i in 0 until 4) {
            val j = (i + 1) % 4
            area += q[i * 2] * q[j * 2 + 1] - q[j * 2] * q[i * 2 + 1]
        }
        val normArea = abs(area) * 0.5f
        if (normArea !in 0.12f..0.99f) {
            lastStatus = "bad_area=$normArea"
            return false
        }
        return true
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
