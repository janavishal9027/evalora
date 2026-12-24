package dev.dioxus.main

import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Process
import android.provider.MediaStore
import android.util.Base64
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.webkit.WebViewCompat
import org.json.JSONObject

// The generated Kotlin files next to this one expect it here.
typealias BuildConfig = io.github.janavishal9027.evalora.BuildConfig

/** Where Dioxus serves the app's page. */
private const val HOME = "https://dioxus.index.html"

/** Whether this process already has or had a window. */
private var used = false

/**
 * Passes on what the Rust side can't receive from Android: links, the Back
 * button and files to save. The other half is `system` in `browser.js`.
 *
 * The Rust side starts with the first window and can't move to another one, so
 * every window gets a process of its own.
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
        if (used) {
            openAgain()
            endProcess()
        }
        used = true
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

    override fun onDestroy() {
        // Android closes the window only to open it again.
        if (isChangingConfigurations) openAgain()
        // Dioxus would do the same, but while its threads are still running, which
        // Android takes for a crash.
        endProcess()
        super.onDestroy()
    }

    /** Asks Android for a new window, with the link that the page hasn't received yet. */
    private fun openAgain() {
        startActivity(Intent.makeRestartActivityTask(componentName).setData(link?.let(Uri::parse)))
    }

    private fun endProcess() = Process.killProcess(Process.myPid())

    override fun onWebViewCreate(webView: WebView) {
        page = webView
        // Reaches only the app's own page, and not the frame with the code editor.
        WebViewCompat.addWebMessageListener(webView, "evaloraApp", setOf(HOME)) { _, message, _, _, reply ->
            val request = JSONObject(message.data ?: "{}")
            when (request.optString("do")) {
                "ready" -> {
                    listening = true
                    deliver()
                }
                // Keeps the app running, unlike closing it.
                "leave" -> moveTaskToBack(true)
                "save" -> reply.postMessage(if (save(request)) "saved" else "failed")
            }
        }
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

    /** Writes a file to Downloads, which needs no permission from Android 10 on. */
    private fun save(request: JSONObject): Boolean = runCatching {
        val details = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, request.getString("name"))
            put(MediaStore.MediaColumns.MIME_TYPE, request.getString("type"))
        }
        val file = checkNotNull(contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, details))
        val bytes = Base64.decode(request.getString("data"), Base64.DEFAULT)
        checkNotNull(contentResolver.openOutputStream(file)).use { it.write(bytes) }
    }.isSuccess
}
