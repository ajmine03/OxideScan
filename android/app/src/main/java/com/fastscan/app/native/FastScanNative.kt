package com.fastscan.app.native

object FastScanNative {
    init {
        System.loadLibrary("scanner_ffi")
    }

    const val FILTER_ORIGINAL = 0
    const val FILTER_GRAYSCALE = 1
    const val FILTER_BW = 2
    const val FILTER_MAGIC_COLOR = 3
    const val FILTER_LIGHTEN = 4
    const val FILTER_AUTO = 5

    const val PRIVACY_REDACT = 0
    const val PRIVACY_MOSAIC = 1

    external fun detectDocumentQuad(inputBytes: ByteArray): FloatArray?

    external fun scanImageToJpeg(
        inputBytes: ByteArray,
        autoCrop: Boolean,
        filterCode: Int,
        rotateDeg: Int,
        hdSharpen: Boolean,
        quality: Int
    ): ByteArray?

    external fun scanImageWithQuad(
        inputBytes: ByteArray,
        quadNorm: FloatArray,
        filterCode: Int,
        rotateDeg: Int,
        hdSharpen: Boolean,
        quality: Int
    ): ByteArray?

    external fun applyPrivacyRect(
        inputBytes: ByteArray,
        xNorm: Float,
        yNorm: Float,
        wNorm: Float,
        hNorm: Float,
        mode: Int,
        blockSize: Int,
        quality: Int
    ): ByteArray?

    external fun stampSignatureOnJpeg(
        baseBytes: ByteArray,
        signaturePng: ByteArray,
        xNorm: Float,
        yNorm: Float,
        opacity: Float,
        quality: Int
    ): ByteArray?

    external fun composeIdCardA4(
        frontBytes: ByteArray,
        backBytes: ByteArray,
        quality: Int
    ): ByteArray?

    external fun exportImagesToPdf(
        imagePaths: Array<String>,
        outputPath: String,
        quality: Int
    ): String

    external fun mergePdfs(
        pdfPaths: Array<String>,
        outputPath: String
    ): String

    external fun composeCollageToJpeg(
        imagePaths: Array<String>,
        cols: Int,
        quality: Int
    ): ByteArray?
}
