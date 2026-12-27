package app.pluto.browser

import android.annotation.SuppressLint
import android.app.UiModeManager
import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.util.TypedValue
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import app.pluto.browser.nativebridge.PlutoNative
import java.io.ByteArrayInputStream

/**
 * Pluto for Android & Android TV.
 * - Uses OS Android WebView (0 bundled Chromium bytes)
 * - Blocks ads, trackers, crypto-miners & cookie banners directly in Rust (`PlutoNative`)
 * - Automatically switches to 10-foot D-pad focus mode on Android TV Leanback devices
 * - Styled with Rustyfiles dark Liquid Glass surfaces (#202020 wash + #60CDFF accent)
 */
class MainActivity : AppCompatActivity() {

    private lateinit var webView: WebView
    private lateinit var omnibox: EditText
    private lateinit var shieldBadge: TextView
    private var isTvMode: Boolean = false
    private var currentPageUrl: String = "https://search.brave.com"

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val uiModeManager = getSystemService(Context.UI_MODE_SERVICE) as UiModeManager
        isTvMode = uiModeManager.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#10131A"))
        }

        // Rustyfiles Liquid Glass top bar
        val pad = if (isTvMode) 18 else 10
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(pad * 2, pad, pad * 2, pad)
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#CC202024"))
                setStroke(1, Color.parseColor("#24FFFFFF"))
            }
        }

        val brand = TextView(this).apply {
            text = "Pluto"
            setTextColor(Color.parseColor("#60CDFF"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (isTvMode) 20f else 15f)
            setPadding(0, 0, pad * 2, 0)
        }

        omnibox = EditText(this).apply {
            hint = "Search privately or enter URL..."
            setHintTextColor(Color.parseColor("#88FFFFFF"))
            setTextColor(Color.parseColor("#F0FFFFFF"))
            setSingleLine(true)
            imeOptions = EditorInfo.IME_ACTION_GO
            isFocusable = true
            isFocusableInTouchMode = true
            background = GradientDrawable().apply {
                cornerRadius = 999f
                setColor(Color.parseColor("#73141418"))
                setStroke(2, Color.parseColor("#3360CDFF"))
            }
            setPadding(32, 16, 32, 16)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            setOnEditorActionListener { _, actionId, event ->
                if (actionId == EditorInfo.IME_ACTION_GO || event?.keyCode == KeyEvent.KEYCODE_ENTER) {
                    navigate(text.toString())
                    true
                } else {
                    false
                }
            }
        }

        shieldBadge = TextView(this).apply {
            text = "🛡 0"
            setTextColor(Color.parseColor("#60CDFF"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (isTvMode) 16f else 13f)
            setPadding(pad * 2, 0, pad, 0)
        }

        val goBtn = Button(this).apply {
            text = "Go"
            isAllCaps = false
            setTextColor(Color.parseColor("#E6000000"))
            background = GradientDrawable().apply {
                cornerRadius = 999f
                setColor(Color.parseColor("#60CDFF"))
            }
            isFocusable = true
            setOnClickListener { navigate(omnibox.text.toString()) }
        }

        bar.addView(brand)
        bar.addView(omnibox)
        bar.addView(shieldBadge)
        bar.addView(goBtn)

        webView = WebView(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
            setBackgroundColor(Color.parseColor("#0D1016"))
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                databaseEnabled = false
                mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                allowFileAccess = false
                allowContentAccess = false
                cacheMode = WebSettings.LOAD_DEFAULT
                if (isTvMode) {
                    useWideViewPort = true
                    loadWithOverviewMode = true
                }
            }
            webChromeClient = WebChromeClient()
            webViewClient = object : WebViewClient() {
                override fun shouldInterceptRequest(
                    view: WebView?,
                    request: WebResourceRequest
                ): WebResourceResponse? {
                    val reqUrl = request.url.toString()
                    val rtype = if (request.isForMainFrame) "document" else "other"
                    val blocked = try {
                        PlutoNative.shouldBlockRequest(reqUrl, currentPageUrl, rtype)
                    } catch (_: UnsatisfiedLinkError) {
                        false
                    }
                    return if (blocked) {
                        WebResourceResponse(
                            "text/plain",
                            "utf-8",
                            ByteArrayInputStream(ByteArray(0))
                        )
                    } else {
                        null
                    }
                }

                override fun onPageFinished(view: WebView?, url: String?) {
                    super.onPageFinished(view, url)
                    if (url != null) {
                        currentPageUrl = url
                        omnibox.setText(url)
                        injectCosmeticCss(url)
                        updateShieldCounter()
                    }
                }
            }
        }

        root.addView(bar)
        root.addView(webView)
        setContentView(root)

        val initial = intent?.dataString ?: "https://search.brave.com"
        navigate(initial)
    }

    private fun navigate(raw: String) {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return
        val candidate = when {
            trimmed.startsWith("https://") || trimmed.startsWith("http://") -> trimmed
            !trimmed.contains(' ') && trimmed.contains('.') -> "https://$trimmed"
            else -> "https://search.brave.com/search?q=${android.net.Uri.encode(trimmed)}"
        }
        val clean = try {
            PlutoNative.inspectUrl(candidate)
        } catch (_: UnsatisfiedLinkError) {
            candidate
        }
        currentPageUrl = clean
        webView.loadUrl(clean)
    }

    private fun injectCosmeticCss(url: String) {
        val css = try {
            PlutoNative.cosmeticCss(url)
        } catch (_: UnsatisfiedLinkError) {
            ""
        }
        if (css.isNotEmpty()) {
            val escaped = css.replace("\\", "\\\\").replace("'", "\\'")
            val js = "(function(){var s=document.createElement('style');s.textContent='$escaped';document.head&&document.head.appendChild(s);})();"
            webView.evaluateJavascript(js, null)
        }
    }

    private fun updateShieldCounter() {
        runOnUiThread {
            val stats = try {
                PlutoNative.statsJson()
            } catch (_: UnsatisfiedLinkError) {
                ""
            }
            val total = Regex("\"totalBlocked\":(\\d+)").find(stats)?.groupValues?.get(1) ?: "0"
            shieldBadge.text = "🛡 $total"
        }
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK && webView.canGoBack()) {
            webView.goBack()
            return true
        }
        // D-pad Menu key focuses omnibox on Android TV remotes.
        if (keyCode == KeyEvent.KEYCODE_MENU || keyCode == KeyEvent.KEYCODE_SEARCH) {
            omnibox.requestFocus()
            return true
        }
        return super.onKeyDown(keyCode, event)
    }
}
