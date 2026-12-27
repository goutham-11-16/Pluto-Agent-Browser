package app.pluto.browser.nativebridge

/**
 * Direct JNI bridge to Pluto's shared Rust core (`libpluto_ffi.so`).
 * Zero HTTP overhead — `shouldBlockRequest` executes in sub-microsecond native code
 * inside `WebViewClient.shouldInterceptRequest`.
 */
object PlutoNative {
    init {
        System.loadLibrary("pluto_ffi")
    }

    external fun shouldBlockRequest(url: String, sourceUrl: String, resourceType: String): Boolean
    external fun cosmeticCss(url: String): String
    external fun inspectUrl(url: String): String
    external fun statsJson(): String
    external fun generatePassword(length: Int): String
}
