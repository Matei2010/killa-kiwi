package com.killakiwi.app

import android.content.Context
import android.content.Intent
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL

const val ANDROID_APP_VERSION = "0.10.1"
private const val GITHUB_REPO = "Matei2010/killa-kiwi"

sealed class AndroidUpdateState {
    data object Idle : AndroidUpdateState()
    data object Checking : AndroidUpdateState()
    data class UpToDate(val version: String) : AndroidUpdateState()
    data class Available(val version: String, val apkUrl: String, val sizeBytes: Long) : AndroidUpdateState()
    data class Downloading(val version: String, val progress: Float) : AndroidUpdateState()
    data class Error(val message: String) : AndroidUpdateState()
}

private fun parseSemver(raw: String): Triple<Int, Int, Int> {
    val clean = raw.trim().removePrefix("v").removePrefix("V").split("-").first()
    val parts = clean.split(".")
    return Triple(
        parts.getOrNull(0)?.toIntOrNull() ?: 0,
        parts.getOrNull(1)?.toIntOrNull() ?: 0,
        parts.getOrNull(2)?.toIntOrNull() ?: 0,
    )
}

private fun isNewer(remote: String, current: String): Boolean {
    val r = parseSemver(remote)
    val c = parseSemver(current)
    if (r.first != c.first) return r.first > c.first
    if (r.second != c.second) return r.second > c.second
    return r.third > c.third
}

suspend fun checkAndroidUpdate(): AndroidUpdateState = withContext(Dispatchers.IO) {
    try {
        val url = URL("https://api.github.com/repos/$GITHUB_REPO/releases/latest")
        val conn = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 10_000
            readTimeout = 10_000
            setRequestProperty("Accept", "application/vnd.github+json")
            setRequestProperty("User-Agent", "KillaKiwi-Android/$ANDROID_APP_VERSION")
        }
        val code = conn.responseCode
        if (code != 200) {
            return@withContext AndroidUpdateState.Error("GitHub HTTP $code")
        }
        val body = conn.inputStream.bufferedReader().use { it.readText() }
        val json = JSONObject(body)
        val tag = json.optString("tag_name", "").removePrefix("v").removePrefix("V")
        if (tag.isBlank()) {
            return@withContext AndroidUpdateState.UpToDate(ANDROID_APP_VERSION)
        }
        if (!isNewer(tag, ANDROID_APP_VERSION)) {
            return@withContext AndroidUpdateState.UpToDate(ANDROID_APP_VERSION)
        }
        val assets = json.optJSONArray("assets")
        var apkUrl: String? = null
        var apkSize = 0L
        if (assets != null) {
            for (i in 0 until assets.length()) {
                val a = assets.getJSONObject(i)
                val name = a.optString("name", "")
                if (name.endsWith(".apk", ignoreCase = true)) {
                    apkUrl = a.optString("browser_download_url", "")
                    apkSize = a.optLong("size", 0L)
                    break
                }
            }
        }
        if (apkUrl.isNullOrBlank()) {
            AndroidUpdateState.UpToDate(ANDROID_APP_VERSION)
        } else {
            AndroidUpdateState.Available(tag, apkUrl, apkSize)
        }
    } catch (t: Throwable) {
        AndroidUpdateState.Error(t.message ?: "Update check failed")
    }
}

suspend fun downloadAndInstallApk(
    context: Context,
    apkUrl: String,
    expectedSize: Long,
    onProgress: (Float) -> Unit,
): Result<Unit> = withContext(Dispatchers.IO) {
    runCatching {
        val updatesDir = File(context.cacheDir, "updates").apply { mkdirs() }
        val outFile = File(updatesDir, "killa-kiwi-update.apk")
        val conn = (URL(apkUrl).openConnection() as HttpURLConnection).apply {
            instanceFollowRedirects = true
            connectTimeout = 15_000
            readTimeout = 30_000
            setRequestProperty("User-Agent", "KillaKiwi-Android/$ANDROID_APP_VERSION")
        }
        val total = conn.contentLengthLong.takeIf { it > 0 } ?: expectedSize.coerceAtLeast(1L)
        conn.inputStream.use { input ->
            FileOutputStream(outFile).use { output ->
                val buf = ByteArray(16 * 1024)
                var copied = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    output.write(buf, 0, n)
                    copied += n
                    onProgress((copied.toFloat() / total.toFloat()).coerceIn(0f, 1f))
                }
            }
        }

        val apkUri = FileProvider.getUriForFile(
            context,
            "${context.packageName}.fileprovider",
            outFile,
        )
        val installIntent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(apkUri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        withContext(Dispatchers.Main) {
            context.startActivity(installIntent)
        }
    }
}
