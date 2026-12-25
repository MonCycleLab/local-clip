package com.localclip.android.clip

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.BitmapFactory
import android.graphics.Bitmap
import android.net.Uri
import android.os.PersistableBundle
import android.util.Log
import androidx.core.content.FileProvider
import com.localclip.android.core.Clip
import com.localclip.android.core.Sensitivity
import java.io.ByteArrayOutputStream
import java.io.File

/**
 * Plan §7.3. Marker = `primaryClipDescription.timestamp`; sensitive = the
 * `IS_SENSITIVE` extra by its string key; images written as FileProvider URIs
 * under `cacheDir/clips/` (last [KEEP_IMAGES] kept).
 */
class AndroidClipboard(
    private val context: Context,
    private val focus: () -> Boolean,
) : ClipboardPort {
    private val cm = context.getSystemService(ClipboardManager::class.java)
    private val authority = "${context.packageName}.fileprovider"
    private val clipsDir get() = File(context.cacheDir, "clips")

    override fun hasFocus() = focus()

    override fun marker(): Long? = runCatching { cm.primaryClipDescription?.timestamp }.getOrNull()

    override fun read(): LocalRead {
        val clip = runCatching { cm.primaryClip }.getOrNull() ?: return LocalRead.Unsupported
        if (clip.itemCount == 0) return LocalRead.Unsupported
        val sensitivity = sensitivityOf(clip.description)
        val item = clip.getItemAt(0)
        val uri = item.uri
        if (uri != null) {
            val mime = runCatching { context.contentResolver.getType(uri) }.getOrNull()
                ?: (0 until clip.description.mimeTypeCount).map { clip.description.getMimeType(it) }.firstOrNull { it.startsWith("image/") }
            if (mime != null && mime.startsWith("image/")) {
                return readImage(uri)?.let { LocalRead.Content(it, sensitivity) } ?: LocalRead.Unsupported
            }
        }
        val text = item.text?.toString() ?: runCatching { item.coerceToText(context)?.toString() }.getOrNull()
        if (text.isNullOrEmpty()) return LocalRead.Unsupported
        return LocalRead.Content(Clip.Text(text), sensitivity)
    }

    override fun write(clip: Clip, sensitive: Boolean): Long? {
        val data = when (clip) {
            is Clip.Text -> ClipData.newPlainText("LocalClip", clip.text)
            is Clip.Image -> ClipData.newUri(context.contentResolver, "LocalClip", saveImage(clip))
        }
        if (sensitive) {
            data.description.extras = PersistableBundle().apply { putBoolean(EXTRA_IS_SENSITIVE, true) }
        }
        cm.setPrimaryClip(data)
        return marker()
    }

    private fun sensitivityOf(d: ClipDescription): Sensitivity = try {
        if (d.extras?.getBoolean(EXTRA_IS_SENSITIVE, false) == true) Sensitivity.Sensitive else Sensitivity.NotSensitive
    } catch (e: Exception) {
        Sensitivity.Unknown
    }

    /** Our own files are read back byte for byte (same hash as what was written). */
    private fun readImage(uri: Uri): Clip.Image? = try {
        val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return null
        val opts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts)
        if (opts.outWidth <= 0 || opts.outHeight <= 0) {
            null
        } else if (uri.authority == authority && opts.outMimeType == "image/png") {
            Clip.Image(bytes, opts.outWidth, opts.outHeight)
        } else {
            val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return null
            val out = ByteArrayOutputStream()
            bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
            Clip.Image(out.toByteArray(), bmp.width, bmp.height)
        }
    } catch (t: Throwable) {
        // OutOfMemoryError on huge images included; never log the content.
        Log.w(TAG, "image read failed: ${t.javaClass.simpleName}")
        null
    }

    private fun saveImage(img: Clip.Image): Uri {
        val dir = clipsDir.apply { mkdirs() }
        val file = File(dir, "${img.contentHash()}.png")
        if (!file.exists()) {
            val tmp = File(dir, "${file.name}.tmp")
            tmp.writeBytes(img.png)
            tmp.renameTo(file)
        }
        file.setLastModified(System.currentTimeMillis())
        dir.listFiles { f -> f.name.endsWith(".png") }
            ?.sortedByDescending { it.lastModified() }
            ?.drop(KEEP_IMAGES)
            ?.forEach { it.delete() }
        return FileProvider.getUriForFile(context, authority, file)
    }

    companion object {
        private const val TAG = "LocalClip"
        /** `ClipDescription.EXTRA_IS_SENSITIVE` (API 33) by value, so older systems match too. */
        const val EXTRA_IS_SENSITIVE = "android.content.extra.IS_SENSITIVE"
        const val KEEP_IMAGES = 3
    }
}
