# Keep PlutoNative JNI symbols intact under R8/ProGuard shrinking.
-keep class app.pluto.browser.nativebridge.PlutoNative { *; }
