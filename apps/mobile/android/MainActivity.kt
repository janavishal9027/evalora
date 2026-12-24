package dev.dioxus.main

import android.content.ContentValues
import android.content.Intent
import android.os.Bundle
import android.provider.MediaStore
import android.util.Base64
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import org.json.JSONObject

// The generated Kotlin files next to this one expect it here.
typealias BuildConfig = io.github.janavishal9027.evalora.BuildConfig

/**
 * Passes on what the Rust side can't receive from Android: links, the Back
 * button and files to save. The other half is `system` in `browser.js`.
 */
class MainActivity : WryActivity() {
    private var page: WebView? = null
    private var listening = false
    private var link: String? = null

    /** The app keeps its own history, which the web view doesn't know. */
    override val handleBackNavigation = false

    override fun onCreate(savedInstanceState: Bundle?) {
        // A restored app has already followed its link.
        if (savedInstanceState == null) take(intent)
        super.onCreate(savedInstanceState)
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (listening) send("evalora-back", "") else moveTaskToBack(true)
            }
        })
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
    }

    override fun onWebViewCreate(webView: WebView) {
        page = webView
        webView.addJavascriptInterface(Bridge(), "evaloraApp")
    }

    private fun take(intent: Intent?) {
        val fromHistory = (intent?.flags ?: 0) and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (fromHistory) return
        link = intent?.dataString ?: return
        deliver()
    }

    private fun deliver() {
        if (!listening) return
        link?.let { send("evalora-link", it) }
        link = null
    }

    private fun send(event: String, detail: String) {
        val data = JSONObject.quote(detail)
        page?.evaluateJavascript("dispatchEvent(new CustomEvent('$event', { detail: $data }))", null)
    }

    /** What the page can call. Android runs these outside the main thread. */
    private inner class Bridge {
        @JavascriptInterface
        fun ready() = runOnUiThread {
            listening = true
            deliver()
        }

        /** Keeps the app running, unlike closing it. */
        @JavascriptInterface
        fun leave() = runOnUiThread { moveTaskToBack(true) }

        @JavascriptInterface
        fun save(name: String, type: String, data: String): Boolean = runCatching {
            val details = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, name)
                put(MediaStore.MediaColumns.MIME_TYPE, type)
            }
            val file = checkNotNull(contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, details))
            checkNotNull(contentResolver.openOutputStream(file)).use { it.write(Base64.decode(data, Base64.DEFAULT)) }
        }.isSuccess
    }
}
