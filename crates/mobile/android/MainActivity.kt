package fr.anneraud.fronde.mobile

import android.net.Uri
import android.os.Bundle
import android.view.WindowManager
import android.webkit.WebSettings
import android.webkit.WebView
import androidx.activity.addCallback
import androidx.activity.enableEdgeToEdge
import androidx.appcompat.app.AlertDialog
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

class MainActivity : TauriActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        webView.settings.apply {
            allowFileAccess = false
            allowContentAccess = false
            javaScriptCanOpenWindowsAutomatically = false
            setSupportMultipleWindows(true) // Wry does not create child windows.
            setGeolocationEnabled(false)
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
        }
        // Wry registers this listener after onWebViewCreate, on the same UI thread.
        // Remove it before leaving the local launcher. Tauri grants no IPC permissions either.
        webView.post {
            if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
                WebViewCompat.removeWebMessageListener(webView, "ipc")
            } else {
                webView.removeJavascriptInterface("ipc")
            }
        }

        // The system Back action lets the user check the host outside the remote page.
        // Never show a path or a query: a central handover can include a one-use token.
        onBackPressedDispatcher.addCallback(this) {
            val page = webView.url?.let { Uri.parse(it) }
            val host = page?.host
            if (page?.scheme != "https" || host == null || host == "tauri.localhost") {
                finishAndRemoveTask()
                return@addCallback
            }
            val port = if (page.port < 0 || page.port == 443) "" else ":${page.port}"
            val dialog = AlertDialog.Builder(this@MainActivity)
                .setTitle("Serveur ouvert dans Fronde")
                .setMessage("https://$host$port")
                .setPositiveButton("Continuer", null)
                .setNegativeButton("Fermer Fronde") { _, _ -> finishAndRemoveTask() }
            if (webView.canGoBack()) {
                dialog.setNeutralButton("Page précédente") { _, _ -> webView.goBack() }
            }
            dialog.show().window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }
}
