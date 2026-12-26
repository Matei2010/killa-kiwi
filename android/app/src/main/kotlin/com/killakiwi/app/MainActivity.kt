package com.killakiwi.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.util.Base64
import android.util.LruCache
import android.widget.ImageView
import androidx.compose.ui.viewinterop.AndroidView
import java.nio.ByteBuffer
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

private const val DEFAULT_INVITE =
    "killa://92.5.113.142:7777/killa-4a9178d33b96947bf0ce9f0e#0pWglIeiBR2EWvMlWji9BzRFylYrMhLbXiZSbhUSINs"

data class SavedServerEntry(
    val id: String,
    val name: String,
    val inviteUrl: String,
    val sessionToken: String = "",
    val iconB64: String? = null,
)

private val COSMETICS_LIST = listOf(
    "none" to "None",
    "kiwi_halo" to "Kiwi Halo",
    "crimson_flame" to "Crimson Aura",
    "gold_crown" to "Royal Crown",
    "cyber_neon" to "Cyber Neon",
    "lightning_arc" to "High Voltage",
    "frost_crystal" to "Nordic Frost",
    "cat_ears" to "Cyber Ears",
    "devil_horns" to "Killa Horns",
    "galaxy_orbit" to "Galaxy Orbit",
)

private fun normalizeCosmeticKey(raw: String?): String {
    return when (raw?.trim()?.lowercase()?.replace("_", "") ?: "none") {
        "kiwihalo" -> "kiwi_halo"
        "crimsonflame" -> "crimson_flame"
        "goldcrown" -> "gold_crown"
        "cyberneon" -> "cyber_neon"
        "lightningarc" -> "lightning_arc"
        "frostcrystal" -> "frost_crystal"
        "catears" -> "cat_ears"
        "devilhorns" -> "devil_horns"
        "galaxyorbit" -> "galaxy_orbit"
        else -> "none"
    }
}

private val BITMAP_CACHE = LruCache<Int, ImageBitmap>(64)

private fun isGifHeader(bytes: ByteArray): Boolean {
    return bytes.size >= 6 &&
        bytes[0] == 'G'.code.toByte() &&
        bytes[1] == 'I'.code.toByte() &&
        bytes[2] == 'F'.code.toByte() &&
        bytes[3] == '8'.code.toByte() &&
        (bytes[4] == '7'.code.toByte() || bytes[4] == '9'.code.toByte()) &&
        bytes[5] == 'a'.code.toByte()
}

private fun decodeB64RawBytes(b64: String?): ByteArray? {
    val clean = b64?.trim() ?: return null
    if (clean.isEmpty()) return null
    return try {
        Base64.decode(clean, Base64.DEFAULT)
    } catch (_: Throwable) {
        null
    }
}

private fun decodeB64Bitmap(b64: String?): ImageBitmap? {
    val clean = b64?.trim() ?: return null
    if (clean.isEmpty()) return null
    val key = clean.hashCode()
    BITMAP_CACHE.get(key)?.let { return it }
    return try {
        val bytes = Base64.decode(clean, Base64.DEFAULT)
        val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return null
        val img = bmp.asImageBitmap()
        BITMAP_CACHE.put(key, img)
        img
    } catch (_: Throwable) {
        null
    }
}

private fun readAnimatedGifB64FromUri(ctx: Context, uri: Uri): String? {
    return try {
        val bytes = ctx.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return null
        if (!isGifHeader(bytes)) return null
        // Cap at 740 KB binary (~986 KB base64) to fit cleanly under server's 1 MiB base64 limit.
        if (bytes.size > 740 * 1024) return null
        Base64.encodeToString(bytes, Base64.NO_WRAP)
    } catch (_: Throwable) {
        null
    }
}

@Composable
private fun AvatarMediaContent(
    b64: String?,
    contentDescription: String,
    modifier: Modifier = Modifier,
) {
    val rawBytes = remember(b64) { decodeB64RawBytes(b64) }
    val isAnimGif = rawBytes != null && isGifHeader(rawBytes) && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
    if (isAnimGif && rawBytes != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        AndroidView(
            modifier = modifier,
            factory = { context ->
                ImageView(context).apply {
                    scaleType = ImageView.ScaleType.CENTER_CROP
                }
            },
            update = { view ->
                val tagKey = b64.hashCode()
                if (view.tag != tagKey) {
                    view.tag = tagKey
                    try {
                        val src = ImageDecoder.createSource(ByteBuffer.wrap(rawBytes))
                        val drawable = ImageDecoder.decodeDrawable(src)
                        view.setImageDrawable(drawable)
                        if (drawable is AnimatedImageDrawable) {
                            drawable.repeatCount = AnimatedImageDrawable.REPEAT_INFINITE
                            drawable.start()
                        }
                    } catch (_: Throwable) {
                        val bmp = BitmapFactory.decodeByteArray(rawBytes, 0, rawBytes.size)
                        if (bmp != null) view.setImageBitmap(bmp)
                    }
                }
            },
        )
    } else {
        val bmp = remember(b64) { decodeB64Bitmap(b64) }
        if (bmp != null) {
            Image(
                bitmap = bmp,
                contentDescription = contentDescription,
                contentScale = ContentScale.Crop,
                modifier = modifier,
            )
        }
    }
}

private fun decodeBitmapFromUri(ctx: Context, uri: Uri): Bitmap? {
    return try {
        val raw = ctx.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it) } ?: return null
        val maxDim = maxOf(raw.width, raw.height)
        if (maxDim > 1400) {
            val scale = 1400f / maxDim.toFloat()
            Bitmap.createScaledBitmap(raw, (raw.width * scale).toInt().coerceAtLeast(1), (raw.height * scale).toInt().coerceAtLeast(1), true)
        } else {
            raw
        }
    } catch (_: Throwable) {
        null
    }
}

private fun computeAndroidCropRect(
    srcW: Int,
    srcH: Int,
    zoom: Float,
    offsetX: Float,
    offsetY: Float,
): FloatArray {
    val sw = srcW.coerceAtLeast(1).toFloat()
    val sh = srcH.coerceAtLeast(1).toFloat()
    val baseSide = minOf(sw, sh)
    val z = zoom.coerceIn(1f, 4f)
    val cropSide = (baseSide / z).coerceIn(minOf(16f, baseSide), baseSide)
    val maxDx = ((sw - cropSide) * 0.5f).coerceAtLeast(0f)
    val maxDy = ((sh - cropSide) * 0.5f).coerceAtLeast(0f)
    val ox = offsetX.coerceIn(-maxDx, maxDx)
    val oy = offsetY.coerceIn(-maxDy, maxDy)
    val x0 = (sw * 0.5f - ox - cropSide * 0.5f).coerceIn(0f, (sw - cropSide).coerceAtLeast(0f))
    val y0 = (sh * 0.5f - oy - cropSide * 0.5f).coerceIn(0f, (sh - cropSide).coerceAtLeast(0f))
    return floatArrayOf(x0, y0, cropSide, ox, oy)
}

private fun encodeCroppedBitmapToAvatarB64(
    raw: Bitmap,
    zoom: Float,
    offsetX: Float,
    offsetY: Float,
): String? {
    return try {
        val c = computeAndroidCropRect(raw.width, raw.height, zoom, offsetX, offsetY)
        val side = c[2].toInt().coerceIn(1, minOf(raw.width, raw.height))
        val x0 = c[0].toInt().coerceIn(0, (raw.width - side).coerceAtLeast(0))
        val y0 = c[1].toInt().coerceIn(0, (raw.height - side).coerceAtLeast(0))
        val square = Bitmap.createBitmap(raw, x0, y0, side, side)
        val scaled = Bitmap.createScaledBitmap(square, 128, 128, true)
        val baos = ByteArrayOutputStream()
        scaled.compress(Bitmap.CompressFormat.JPEG, 84, baos)
        Base64.encodeToString(baos.toByteArray(), Base64.NO_WRAP)
    } catch (_: Throwable) {
        null
    }
}

@Composable
private fun ImageCropDialog(
    pal: KillaThemeColors,
    title: String,
    bitmap: Bitmap,
    isServerIcon: Boolean,
    onDismiss: () -> Unit,
    onApply: (String) -> Unit,
) {
    val imgBmp = remember(bitmap) { bitmap.asImageBitmap() }
    var zoom by remember(bitmap) { mutableFloatStateOf(1f) }
    var offsetX by remember(bitmap) { mutableFloatStateOf(0f) }
    var offsetY by remember(bitmap) { mutableFloatStateOf(0f) }

    Dialog(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(16.dp))
                .background(pal.panel)
                .border(1.dp, pal.border, RoundedCornerShape(16.dp))
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(title, fontWeight = FontWeight.Bold, fontSize = 16.sp, color = pal.text)
            Text(
                "Drag to move · Pinch or use slider to zoom",
                fontSize = 11.sp,
                color = pal.textDim,
            )

            Box(
                modifier = Modifier
                    .size(250.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(pal.bg)
                    .pointerInput(bitmap) {
                        detectTransformGestures { _, pan, gestureZoom, _ ->
                            val nextZoom = (zoom * gestureZoom).coerceIn(1f, 4f)
                            val curSide = computeAndroidCropRect(bitmap.width, bitmap.height, nextZoom, offsetX, offsetY)[2]
                            val pxPerPx = curSide / size.width.coerceAtLeast(1).toFloat()
                            val clamped = computeAndroidCropRect(
                                bitmap.width,
                                bitmap.height,
                                nextZoom,
                                offsetX + pan.x * pxPerPx,
                                offsetY + pan.y * pxPerPx,
                            )
                            zoom = nextZoom
                            offsetX = clamped[3]
                            offsetY = clamped[4]
                        }
                    },
            ) {
                Canvas(modifier = Modifier.fillMaxSize()) {
                    val c = computeAndroidCropRect(bitmap.width, bitmap.height, zoom, offsetX, offsetY)
                    val side = c[2].toInt().coerceIn(1, minOf(bitmap.width, bitmap.height))
                    val x0 = c[0].toInt().coerceIn(0, (bitmap.width - side).coerceAtLeast(0))
                    val y0 = c[1].toInt().coerceIn(0, (bitmap.height - side).coerceAtLeast(0))
                    drawImage(
                        image = imgBmp,
                        srcOffset = IntOffset(x0, y0),
                        srcSize = IntSize(side, side),
                        dstOffset = IntOffset.Zero,
                        dstSize = IntSize(size.width.toInt(), size.height.toInt()),
                    )
                    // Translucent border guide showing exact circular or rounded-square cutout
                    val inset = 8f
                    if (isServerIcon) {
                        drawRoundRect(
                            color = pal.accent,
                            topLeft = Offset(inset, inset),
                            size = Size(size.width - inset * 2f, size.height - inset * 2f),
                            cornerRadius = CornerRadius(42f, 42f),
                            style = Stroke(width = 4f),
                        )
                    } else {
                        drawCircle(
                            color = pal.accent,
                            radius = size.minDimension * 0.5f - inset,
                            center = Offset(size.width * 0.5f, size.height * 0.5f),
                            style = Stroke(width = 4f),
                        )
                    }
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("Zoom", fontSize = 11.sp, color = pal.textDim)
                Slider(
                    value = zoom,
                    onValueChange = { z ->
                        val clamped = computeAndroidCropRect(bitmap.width, bitmap.height, z, offsetX, offsetY)
                        zoom = z
                        offsetX = clamped[3]
                        offsetY = clamped[4]
                    },
                    valueRange = 1f..4f,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = {
                    zoom = 1f
                    offsetX = 0f
                    offsetY = 0f
                }) {
                    Text("Reset", fontSize = 11.sp, color = pal.accent)
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = onDismiss,
                    modifier = Modifier.weight(1f),
                ) {
                    Text("Cancel")
                }
                Button(
                    onClick = {
                        val b64 = encodeCroppedBitmapToAvatarB64(bitmap, zoom, offsetX, offsetY)
                        if (b64 != null) onApply(b64)
                    },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = pal.accent,
                        contentColor = if (pal.isLight) Color.White else pal.bg,
                    ),
                    modifier = Modifier.weight(1f),
                ) {
                    Text("Apply & Save", fontWeight = FontWeight.Bold)
                }
            }
        }
    }
}

@Composable
private fun KillaAvatar(
    name: String,
    accentRgb: Triple<Int, Int, Int>,
    avatarB64: String?,
    cosmetic: String,
    size: Dp,
    presence: String? = null,
    cutoutBg: Color = Color.Black,
) {
    val cosKey = normalizeCosmeticKey(cosmetic)
    val hasImg = !avatarB64.isNullOrBlank()
    val boxSize = if (cosKey != "none") size + 12.dp else size + 4.dp
    val dotCol = when (presence?.lowercase()) {
        "away" -> Color(0xFFF59E0B)
        "donotdisturb", "dnd" -> Color(0xFFEF4444)
        "offline" -> Color(0xFF6B7280)
        null -> null
        else -> Color(0xFF22C55E)
    }

    Box(modifier = Modifier.size(boxSize), contentAlignment = Alignment.Center) {
        Box(
            modifier = Modifier
                .size(size)
                .clip(CircleShape)
                .background(Color(accentRgb.first, accentRgb.second, accentRgb.third)),
            contentAlignment = Alignment.Center,
        ) {
            if (hasImg) {
                AvatarMediaContent(
                    b64 = avatarB64,
                    contentDescription = name,
                    modifier = Modifier.fillMaxSize(),
                )
            } else {
                Text(
                    name.take(1).uppercase(),
                    fontWeight = FontWeight.Bold,
                    color = Color.White,
                    fontSize = (size.value * 0.44f).sp,
                )
            }
        }

        if (cosKey != "none") {
            Canvas(modifier = Modifier.fillMaxSize()) {
                val r = (size.toPx() * 0.5f)
                val cx = this.size.width * 0.5f
                val cy = this.size.height * 0.5f
                val sw = (r * 0.14f).coerceIn(2f, 5f)
                val ringR = r + sw * 0.55f
                when (cosKey) {
                    "kiwi_halo" -> {
                        val kiwi = Color(0xFFA3E600)
                        drawCircle(kiwi.copy(alpha = 0.28f), ringR + 3f, Offset(cx, cy), style = Stroke(sw))
                        drawCircle(kiwi, ringR, Offset(cx, cy), style = Stroke(sw))
                        for (i in 0 until 4) {
                            val a = i * (PI / 2.0) + 0.4
                            drawCircle(Color(0xFFECFFA0), sw * 0.9f, Offset(cx + cos(a).toFloat() * (ringR + 1.5f), cy + sin(a).toFloat() * (ringR + 1.5f)))
                        }
                    }
                    "crimson_flame" -> {
                        val crim = Color(0xFFEF233C)
                        val orange = Color(0xFFFF7A18)
                        drawCircle(crim.copy(alpha = 0.30f), ringR + 3.5f, Offset(cx, cy), style = Stroke(sw * 1.1f))
                        drawCircle(crim, ringR, Offset(cx, cy), style = Stroke(sw))
                        for (i in 0 until 5) {
                            val a = -PI / 2.0 + (i - 2) * 0.42
                            drawCircle(if (i % 2 == 0) orange else crim, sw * 0.85f, Offset(cx + cos(a).toFloat() * (ringR + 3f), cy + sin(a).toFloat() * (ringR + 3f)))
                        }
                    }
                    "gold_crown" -> {
                        val gold = Color(0xFFFACC15)
                        drawCircle(gold.copy(alpha = 0.32f), ringR + 2.5f, Offset(cx, cy), style = Stroke(sw))
                        drawCircle(gold, ringR, Offset(cx, cy), style = Stroke(sw))
                        val cw = r * 0.72f
                        val ch = r * 0.48f
                        val baseY = cy - r * 0.78f
                        val path = Path().apply {
                            moveTo(cx - cw * 0.62f, baseY)
                            lineTo(cx - cw * 0.78f, baseY - ch * 0.82f)
                            lineTo(cx - cw * 0.28f, baseY - ch * 0.36f)
                            lineTo(cx, baseY - ch * 1.05f)
                            lineTo(cx + cw * 0.28f, baseY - ch * 0.36f)
                            lineTo(cx + cw * 0.78f, baseY - ch * 0.82f)
                            lineTo(cx + cw * 0.62f, baseY)
                            close()
                        }
                        drawPath(path, gold)
                        drawCircle(Color(0xFFEF233C), (r * 0.10f).coerceIn(2f, 4.5f), Offset(cx, baseY - ch * 0.34f))
                    }
                    "cyber_neon" -> {
                        val topLeft = Offset(cx - ringR, cy - ringR)
                        val arcSz = Size(ringR * 2f, ringR * 2f)
                        drawArc(Color(0xFF22D3EE), -40f, 145f, false, topLeft, arcSz, style = Stroke(sw, cap = StrokeCap.Round))
                        drawArc(Color(0xFFEC4899), 140f, 145f, false, topLeft, arcSz, style = Stroke(sw, cap = StrokeCap.Round))
                    }
                    "lightning_arc" -> {
                        val volt = Color(0xFFFFD214)
                        drawCircle(Color(0xFF38BDF8).copy(alpha = 0.32f), ringR + 2.5f, Offset(cx, cy), style = Stroke(sw))
                        drawCircle(volt, ringR, Offset(cx, cy), style = Stroke(sw))
                        for (side in listOf(-1f, 1f)) {
                            val bx = cx + side * (ringR + 2f)
                            val s = (r * 0.32f).coerceIn(5f, 14f)
                            val p = Path().apply {
                                moveTo(bx + side * s * 0.1f, cy - s)
                                lineTo(bx - side * s * 0.35f, cy - s * 0.05f)
                                lineTo(bx + side * s * 0.25f, cy + s * 0.05f)
                                lineTo(bx - side * s * 0.15f, cy + s)
                            }
                            drawPath(p, volt, style = Stroke(sw * 0.75f, cap = StrokeCap.Round))
                        }
                    }
                    "frost_crystal" -> {
                        val ice = Color(0xFF7DD3FC)
                        val hi = Color(0xFFE0F2FE)
                        drawCircle(ice.copy(alpha = 0.30f), ringR + 2.5f, Offset(cx, cy), style = Stroke(sw))
                        drawCircle(ice, ringR, Offset(cx, cy), style = Stroke(sw))
                        val sp = (r * 0.20f).coerceIn(3f, 8f)
                        for (i in 0 until 4) {
                            val a = PI / 4.0 + i * (PI / 2.0)
                            val px = cx + cos(a).toFloat() * (ringR + 1.5f)
                            val py = cy + sin(a).toFloat() * (ringR + 1.5f)
                            drawLine(hi, Offset(px - sp, py), Offset(px + sp, py), 2f)
                            drawLine(hi, Offset(px, py - sp), Offset(px, py + sp), 2f)
                        }
                    }
                    "cat_ears" -> {
                        val rim = Color(0xFFF472B6)
                        val outer = Color(0xFF202630)
                        drawCircle(rim, ringR, Offset(cx, cy), style = Stroke(sw))
                        for (side in listOf(-1f, 1f)) {
                            val p = Path().apply {
                                moveTo(cx + side * r * 0.26f, cy - r * 0.86f)
                                lineTo(cx + side * r * 0.88f, cy - r * 1.24f)
                                lineTo(cx + side * r * 0.84f, cy - r * 0.44f)
                                close()
                            }
                            drawPath(p, outer)
                            drawPath(p, rim, style = Stroke(sw * 0.7f))
                        }
                    }
                    "devil_horns" -> {
                        val crim = Color(0xFFEF233C)
                        drawCircle(crim.copy(alpha = 0.30f), ringR + 2f, Offset(cx, cy), style = Stroke(sw))
                        drawCircle(crim, ringR, Offset(cx, cy), style = Stroke(sw))
                        for (side in listOf(-1f, 1f)) {
                            val p = Path().apply {
                                moveTo(cx + side * r * 0.30f, cy - r * 0.86f)
                                lineTo(cx + side * r * 0.66f, cy - r * 1.32f)
                                lineTo(cx + side * r * 0.92f, cy - r * 0.96f)
                                lineTo(cx + side * r * 0.72f, cy - r * 0.56f)
                                close()
                            }
                            drawPath(p, crim)
                        }
                    }
                    "galaxy_orbit" -> {
                        val purp = Color(0xFFA855F7)
                        val sky = Color(0xFF38BDF8)
                        drawCircle(purp.copy(alpha = 0.34f), ringR + 3f, Offset(cx, cy), style = Stroke(sw))
                        drawCircle(purp, ringR, Offset(cx, cy), style = Stroke(sw))
                        for (i in 0 until 3) {
                            val a = i * (2.0 * PI / 3.0) + 0.3
                            drawCircle(if (i == 0) sky else Color.White, sw * 0.95f, Offset(cx + cos(a).toFloat() * (ringR + 2f), cy + sin(a).toFloat() * (ringR + 2f)))
                        }
                    }
                }
            }
        }

        if (dotCol != null) {
            Box(
                modifier = Modifier
                    .size((size.value * 0.32f).coerceIn(9f, 14f).dp)
                    .align(Alignment.BottomEnd)
                    .clip(CircleShape)
                    .background(dotCol)
                    .border(2.dp, cutoutBg, CircleShape)
            )
        }
    }
}

@Composable
private fun KillaServerIcon(
    name: String,
    iconB64: String?,
    size: Dp,
    bgColor: Color,
    fgColor: Color,
    borderColor: Color,
) {
    val hasIcon = !iconB64.isNullOrBlank()
    val initials = remember(name) {
        val parts = name.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
        if (parts.size >= 2) "${parts[0].first()}${parts[1].first()}".uppercase()
        else name.trim().take(2).uppercase().ifBlank { "KK" }
    }
    Box(
        modifier = Modifier
            .size(size)
            .clip(RoundedCornerShape(8.dp))
            .background(bgColor)
            .border(1.dp, borderColor, RoundedCornerShape(8.dp)),
        contentAlignment = Alignment.Center,
    ) {
        if (hasIcon) {
            AvatarMediaContent(
                b64 = iconB64,
                contentDescription = name,
                modifier = Modifier.fillMaxSize(),
            )
        } else {
            Text(initials, fontWeight = FontWeight.Bold, fontSize = (size.value * 0.36f).sp, color = fgColor)
        }
    }
}

private fun loadSavedServers(raw: String?, fallbackToken: String): List<SavedServerEntry> {
    val list = mutableListOf<SavedServerEntry>()
    if (!raw.isNullOrBlank()) {
        try {
            val arr = JSONArray(raw)
            for (i in 0 until arr.length()) {
                val o = arr.getJSONObject(i)
                list.add(
                    SavedServerEntry(
                        id = o.optString("id", "srv-$i"),
                        name = o.optString("name", "Server"),
                        inviteUrl = o.optString("inviteUrl", DEFAULT_INVITE),
                        sessionToken = o.optString("sessionToken", ""),
                        iconB64 = o.optString("iconB64", "").takeIf { it.isNotBlank() },
                    )
                )
            }
        } catch (_: Throwable) {}
    }
    if (list.isEmpty()) {
        list.add(SavedServerEntry("hq-main", "Killa Kiwi HQ", DEFAULT_INVITE, fallbackToken))
    }
    return list
}

private fun saveSavedServersJson(servers: List<SavedServerEntry>): String {
    val arr = JSONArray()
    servers.forEach { s ->
        arr.put(
            JSONObject()
                .put("id", s.id)
                .put("name", s.name)
                .put("inviteUrl", s.inviteUrl)
                .put("sessionToken", s.sessionToken)
                .put("iconB64", s.iconB64 ?: "")
        )
    }
    return arr.toString()
}

data class KillaThemeColors(
    val name: String,
    val bg: Color,
    val panel: Color,
    val card: Color,
    val border: Color,
    val text: Color,
    val textDim: Color,
    val accent: Color,
    val crimson: Color,
    val isLight: Boolean = false,
)

private val THEMES = listOf(
    KillaThemeColors(
        name = "Killa Charcoal",
        bg = Color(0xFF141518),
        panel = Color(0xFF191B1F),
        card = Color(0xFF212429),
        border = Color(0xFF2E323A),
        text = Color(0xFFECEEF2),
        textDim = Color(0xFF949BA7),
        accent = Color(0xFF6BBF47),
        crimson = Color(0xFFD1434B),
    ),
    KillaThemeColors(
        name = "Graphite Slate",
        bg = Color(0xFF13151A),
        panel = Color(0xFF181B21),
        card = Color(0xFF20242C),
        border = Color(0xFF2D323E),
        text = Color(0xFFEBEFF5),
        textDim = Color(0xFF9099AA),
        accent = Color(0xFF5B8DEF),
        crimson = Color(0xFFD4515E),
    ),
    KillaThemeColors(
        name = "Oxblood Dark",
        bg = Color(0xFF161316),
        panel = Color(0xFF1C181C),
        card = Color(0xFF241F24),
        border = Color(0xFF383039),
        text = Color(0xFFF0EBEF),
        textDim = Color(0xFFA093A1),
        accent = Color(0xFFC95264),
        crimson = Color(0xFFD64550),
    ),
    KillaThemeColors(
        name = "Espresso Amber",
        bg = Color(0xFF171412),
        panel = Color(0xFF1D1916),
        card = Color(0xFF25201C),
        border = Color(0xFF38312B),
        text = Color(0xFFF1EDE9),
        textDim = Color(0xFFA3988E),
        accent = Color(0xFFD68D2E),
        crimson = Color(0xFFCC454A),
    ),
    KillaThemeColors(
        name = "Paper Light",
        bg = Color(0xFFF6F6F4),
        panel = Color(0xFFF1F2EF),
        card = Color(0xFFFFFFFF),
        border = Color(0xFFDCDED9),
        text = Color(0xFF181A1C),
        textDim = Color(0xFF606770),
        accent = Color(0xFF3D8B37),
        crimson = Color(0xFFC5363D),
        isLight = true,
    ),
)

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            KillaKiwiAndroidApp()
        }
    }
}

@Composable
fun KillaKiwiAndroidApp() {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val prefs = remember { ctx.getSharedPreferences("killa_kiwi_prefs", Context.MODE_PRIVATE) }

    var themeIdx by remember { mutableIntStateOf(prefs.getInt("theme_idx", 1).coerceIn(0, THEMES.lastIndex)) }
    val pal = THEMES[themeIdx]

    var savedEmail by remember { mutableStateOf(prefs.getString("auth_email", "") ?: "") }
    var savedUsername by remember { mutableStateOf(prefs.getString("username", "") ?: "") }
    var savedSessionToken by remember { mutableStateOf(prefs.getString("session_token", "") ?: "") }
    var myAvatarB64 by remember { mutableStateOf(prefs.getString("my_avatar_b64", "")?.takeIf { it.isNotBlank() }) }
    var myCosmetic by remember { mutableStateOf(normalizeCosmeticKey(prefs.getString("my_cosmetic", "none"))) }
    var savedServers by remember {
        mutableStateOf(loadSavedServers(prefs.getString("saved_servers", null), savedSessionToken))
    }
    var activeServerId by remember {
        mutableStateOf(prefs.getString("active_server_id", "hq-main") ?: "hq-main")
    }
    var inviteLink by remember {
        mutableStateOf(
            savedServers.find { it.id == activeServerId }?.inviteUrl
                ?: prefs.getString("invite", DEFAULT_INVITE)
                ?: DEFAULT_INVITE
        )
    }

    fun persistServers(next: List<SavedServerEntry>, activeId: String) {
        savedServers = next
        activeServerId = activeId
        prefs.edit()
            .putString("saved_servers", saveSavedServersJson(next))
            .putString("active_server_id", activeId)
            .apply()
    }

    fun switchToServer(server: SavedServerEntry) {
        if (!KillaNative.loaded) return
        inviteLink = server.inviteUrl
        persistServers(savedServers, server.id)
        KillaNative.nativeDisconnect()
        if (server.sessionToken.isNotBlank()) {
            KillaNative.nativeAuthResumeSession(server.inviteUrl, server.sessionToken)
        } else if (savedEmail.isNotBlank() || savedUsername.isNotBlank()) {
            KillaNative.nativeAuthFederated(
                server.inviteUrl,
                savedEmail,
                savedUsername.ifBlank { "KillaMobile" },
                myAvatarB64 ?: "",
                myCosmetic,
            )
        }
    }

    fun updateMyProfile(newAvatar: String?, avatarChanged: Boolean, newCosmetic: String) {
        val cleanCos = normalizeCosmeticKey(newCosmetic)
        if (avatarChanged) {
            myAvatarB64 = newAvatar?.takeIf { it.isNotBlank() }
        }
        myCosmetic = cleanCos
        prefs.edit()
            .putString("my_avatar_b64", myAvatarB64 ?: "")
            .putString("my_cosmetic", cleanCos)
            .apply()
        if (KillaNative.loaded) {
            KillaNative.nativeUpdateProfile(163, 230, 0, myAvatarB64 ?: "", avatarChanged, cleanCos)
        }
    }

    fun updateServerIcon(newIcon: String?) {
        val clean = newIcon?.takeIf { it.isNotBlank() }
        val updated = savedServers.map { s ->
            if (s.id == activeServerId) s.copy(iconB64 = clean) else s
        }
        persistServers(updated, activeServerId)
        if (KillaNative.loaded) {
            KillaNative.nativeUpdateServerIcon(clean ?: "")
        }
    }

    var snapshot by remember { mutableStateOf(KillaSnapshot()) }
    var activeChannelId by remember { mutableStateOf<Long?>(null) }
    var selectedTab by remember { mutableIntStateOf(0) }
    var selectedPresence by remember { mutableStateOf("online") }
    var customStatus by remember { mutableStateOf("On Android") }
    var updateState by remember { mutableStateOf<AndroidUpdateState>(AndroidUpdateState.Idle) }

    fun triggerUpdateCheck() {
        scope.launch {
            updateState = AndroidUpdateState.Checking
            updateState = checkAndroidUpdate()
        }
    }

    fun triggerUpdateInstall(avail: AndroidUpdateState.Available) {
        scope.launch {
            updateState = AndroidUpdateState.Downloading(avail.version, 0f)
            val res = downloadAndInstallApk(ctx, avail.apkUrl, avail.sizeBytes) { prog ->
                updateState = AndroidUpdateState.Downloading(avail.version, prog)
            }
            if (res.isFailure) {
                updateState = AndroidUpdateState.Error(res.exceptionOrNull()?.message ?: "Download failed")
            } else {
                updateState = AndroidUpdateState.Available(avail.version, avail.apkUrl, avail.sizeBytes)
            }
        }
    }

    // Auto-check GitHub Releases for Android APK updates on launch.
    LaunchedEffect(Unit) {
        triggerUpdateCheck()
    }

    // Poll Rust QUIC state snapshot every 120ms & persist fresh session tokens automatically.
    LaunchedEffect(Unit) {
        while (true) {
            if (KillaNative.loaded) {
                val parsed = parseKillaSnapshot(KillaNative.nativePollSnapshot())
                snapshot = parsed
                if (parsed.authSessionToken.isNotBlank() && parsed.authSessionToken != savedSessionToken) {
                    savedSessionToken = parsed.authSessionToken
                    if (parsed.authEmail.isNotBlank()) savedEmail = parsed.authEmail
                    if (parsed.authUsername.isNotBlank()) savedUsername = parsed.authUsername
                    val updated = savedServers.map { s ->
                        if (s.id == activeServerId) s.copy(sessionToken = parsed.authSessionToken) else s
                    }
                    persistServers(updated, activeServerId)
                    prefs.edit()
                        .putString("session_token", savedSessionToken)
                        .putString("auth_email", savedEmail)
                        .putString("username", savedUsername)
                        .apply()
                }
                if (parsed.connected && parsed.serverName.isNotBlank()) {
                    val cur = savedServers.find { it.id == activeServerId }
                    if (cur != null && (cur.name != parsed.serverName || cur.iconB64 != parsed.serverIconB64)) {
                        val updated = savedServers.map { s ->
                            if (s.id == activeServerId) s.copy(name = parsed.serverName, iconB64 = parsed.serverIconB64) else s
                        }
                        persistServers(updated, activeServerId)
                    }
                    val me = parsed.users.find { it.id == parsed.myUserId }
                    if (me != null) {
                        if (me.avatarB64 != null && myAvatarB64 == null) {
                            myAvatarB64 = me.avatarB64
                            prefs.edit().putString("my_avatar_b64", me.avatarB64).apply()
                        }
                        val srvCos = normalizeCosmeticKey(me.avatarCosmetic)
                        if (srvCos != "none" && myCosmetic == "none") {
                            myCosmetic = srvCos
                            prefs.edit().putString("my_cosmetic", srvCos).apply()
                        }
                    }
                }
                if (activeChannelId == null) {
                    activeChannelId = parsed.channels.firstOrNull { !it.isVoice }?.id
                }
            }
            delay(120)
        }
    }

    val colorScheme = if (pal.isLight) {
        lightColorScheme(
            primary = pal.accent,
            background = pal.bg,
            surface = pal.panel,
            onPrimary = Color.White,
            onBackground = pal.text,
            onSurface = pal.text,
        )
    } else {
        darkColorScheme(
            primary = pal.accent,
            background = pal.bg,
            surface = pal.panel,
            onPrimary = pal.bg,
            onBackground = pal.text,
            onSurface = pal.text,
        )
    }

    MaterialTheme(colorScheme = colorScheme) {
        Surface(modifier = Modifier.fillMaxSize(), color = pal.bg) {
            if (!snapshot.connected) {
                AuthConnectScreen(
                    pal = pal,
                    themeIdx = themeIdx,
                    onPickTheme = { idx ->
                        themeIdx = idx
                        prefs.edit().putInt("theme_idx", idx).apply()
                    },
                    initialEmail = savedEmail,
                    initialUsername = savedUsername,
                    savedSessionToken = savedSessionToken,
                    inviteLink = inviteLink,
                    onInviteChange = {
                        inviteLink = it
                        prefs.edit().putString("invite", it.trim()).apply()
                    },
                    snapshot = snapshot,
                    updateState = updateState,
                    onCheckUpdate = { triggerUpdateCheck() },
                    onInstallUpdate = { triggerUpdateInstall(it) },
                )
            } else {
                ConnectedAppScaffold(
                    pal = pal,
                    snapshot = snapshot,
                    activeChannelId = activeChannelId ?: snapshot.channels.firstOrNull { !it.isVoice }?.id ?: 1L,
                    onSelectChannel = { id ->
                        activeChannelId = id
                        selectedTab = 0
                    },
                    selectedTab = selectedTab,
                    onSelectTab = { selectedTab = it },
                    themeIdx = themeIdx,
                    onPickTheme = { idx ->
                        themeIdx = idx
                        prefs.edit().putInt("theme_idx", idx).apply()
                    },
                    selectedPresence = selectedPresence,
                    customStatus = customStatus,
                    onUpdatePresence = { p, cs ->
                        selectedPresence = p
                        customStatus = cs
                        if (KillaNative.loaded) {
                            KillaNative.nativeSetPresence(p, cs)
                        }
                    },
                    inviteLink = inviteLink,
                    savedServers = savedServers,
                    activeServerId = activeServerId,
                    onSwitchServer = { srv -> switchToServer(srv) },
                    onAddServer = { label, invUrl ->
                        val cleanUrl = invUrl.trim()
                        if (cleanUrl.startsWith("killa://")) {
                            val existing = savedServers.find { it.inviteUrl == cleanUrl }
                            if (existing != null) {
                                switchToServer(existing)
                            } else {
                                val newSrv = SavedServerEntry(
                                    id = "srv-${System.currentTimeMillis()}",
                                    name = label.trim().ifBlank { "Custom Server" },
                                    inviteUrl = cleanUrl,
                                )
                                persistServers(savedServers + newSrv, newSrv.id)
                                switchToServer(newSrv)
                            }
                        }
                    },
                    savedEmail = savedEmail,
                    savedUsername = savedUsername,
                    myAvatarB64 = myAvatarB64,
                    myCosmetic = myCosmetic,
                    onUpdateMyProfile = { av, changed, cos -> updateMyProfile(av, changed, cos) },
                    onUpdateServerIcon = { ic -> updateServerIcon(ic) },
                    updateState = updateState,
                    onCheckUpdate = { triggerUpdateCheck() },
                    onInstallUpdate = { triggerUpdateInstall(it) },
                    onDisconnect = {
                        if (KillaNative.loaded) KillaNative.nativeDisconnect()
                    },
                    onSignOut = {
                        if (KillaNative.loaded) KillaNative.nativeSignOut(savedSessionToken)
                        savedSessionToken = ""
                        prefs.edit().remove("session_token").apply()
                    },
                )
            }
        }
    }
}

@Composable
private fun UpdateBanner(
    pal: KillaThemeColors,
    updateState: AndroidUpdateState,
    onCheckUpdate: () -> Unit,
    onInstallUpdate: (AndroidUpdateState.Available) -> Unit,
) {
    when (updateState) {
        is AndroidUpdateState.Available -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(pal.accent.copy(alpha = 0.16f))
                    .border(1.dp, pal.accent.copy(alpha = 0.6f), RoundedCornerShape(10.dp))
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        "Update v${updateState.version} ready!",
                        fontWeight = FontWeight.Bold,
                        fontSize = 12.sp,
                        color = pal.accent,
                    )
                    Text("Tap to download & install APK", fontSize = 10.sp, color = pal.textDim)
                }
                Button(
                    onClick = { onInstallUpdate(updateState) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = pal.accent,
                        contentColor = if (pal.isLight) Color.White else pal.bg,
                    ),
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                ) {
                    Text("Update", fontSize = 11.sp, fontWeight = FontWeight.Bold)
                }
            }
        }
        is AndroidUpdateState.Downloading -> {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(pal.card)
                    .padding(10.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(
                    "Downloading v${updateState.version}... ${(updateState.progress * 100).toInt()}%",
                    fontSize = 11.sp,
                    color = pal.accent,
                    fontWeight = FontWeight.Bold,
                )
                LinearProgressIndicator(
                    progress = { updateState.progress },
                    modifier = Modifier.fillMaxWidth(),
                    color = pal.accent,
                )
            }
        }
        is AndroidUpdateState.Error -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(pal.crimson.copy(alpha = 0.14f))
                    .padding(horizontal = 10.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text("Update check failed", fontSize = 11.sp, color = pal.crimson)
                TextButton(onClick = onCheckUpdate) { Text("Retry", fontSize = 11.sp) }
            }
        }
        else -> {}
    }
}

@Composable
private fun AuthConnectScreen(
    pal: KillaThemeColors,
    themeIdx: Int,
    onPickTheme: (Int) -> Unit,
    initialEmail: String,
    initialUsername: String,
    savedSessionToken: String,
    inviteLink: String,
    onInviteChange: (String) -> Unit,
    snapshot: KillaSnapshot,
    updateState: AndroidUpdateState,
    onCheckUpdate: () -> Unit,
    onInstallUpdate: (AndroidUpdateState.Available) -> Unit,
) {
    val ctx = LocalContext.current
    var mode by remember { mutableStateOf("signin") } // signin, register, forgot
    var email by remember(initialEmail) { mutableStateOf(initialEmail) }
    var username by remember(initialUsername) { mutableStateOf(initialUsername) }
    var password by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var newPassword by remember { mutableStateOf("") }
    var showPassword by remember { mutableStateOf(false) }
    var showInviteEditor by remember { mutableStateOf(false) }

    val effectiveStage = when (snapshot.authStage) {
        "verify" -> "verify"
        "confirm_reset" -> "confirm_reset"
        else -> mode
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .systemBarsPadding()
            .verticalScroll(rememberScrollState())
            .padding(20.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("v$ANDROID_APP_VERSION", fontSize = 11.sp, color = pal.textDim)
            OutlinedButton(
                onClick = onCheckUpdate,
                contentPadding = PaddingValues(horizontal = 10.dp, vertical = 2.dp),
                shape = RoundedCornerShape(50),
            ) {
                Text(
                    when (updateState) {
                        is AndroidUpdateState.Checking -> "Checking..."
                        is AndroidUpdateState.UpToDate -> "✓ Up to date"
                        else -> "↻ Check Update"
                    },
                    fontSize = 11.sp,
                    color = pal.text,
                )
            }
        }

        UpdateBanner(pal, updateState, onCheckUpdate, onInstallUpdate)

        Spacer(Modifier.height(6.dp))
        Text("KILLA", fontSize = 40.sp, fontWeight = FontWeight.Black, color = pal.crimson)
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(50))
                    .background(pal.crimson)
                    .padding(horizontal = 10.dp, vertical = 2.dp)
            ) {
                Text("DRY", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = Color.White)
            }
            Text("KIWI ANDROID", fontSize = 13.sp, fontWeight = FontWeight.Bold, color = pal.accent)
        }
        Text("QUIC SFU · E2EE CHAT · EMAIL ACCOUNTS", fontSize = 11.sp, color = pal.textDim)

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(16.dp))
                .background(pal.panel)
                .border(1.dp, pal.border, RoundedCornerShape(16.dp))
                .padding(18.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            // 1-click saved session resume banner
            if (savedSessionToken.isNotBlank() && effectiveStage == "signin") {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(pal.accent.copy(alpha = 0.14f))
                        .border(1.dp, pal.accent.copy(alpha = 0.5f), RoundedCornerShape(10.dp))
                        .padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            "Welcome back, ${initialUsername.ifBlank { "Member" }}",
                            fontWeight = FontWeight.Bold,
                            fontSize = 13.sp,
                            color = pal.text,
                        )
                        if (initialEmail.isNotBlank()) {
                            Text(initialEmail, fontSize = 11.sp, color = pal.textDim)
                        }
                    }
                    Button(
                        onClick = {
                            if (KillaNative.loaded) {
                                KillaNative.nativeAuthResumeSession(inviteLink.trim(), savedSessionToken)
                            }
                        },
                        enabled = !snapshot.connecting,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = pal.accent,
                            contentColor = if (pal.isLight) Color.White else pal.bg,
                        ),
                    ) {
                        Text("Continue", fontWeight = FontWeight.Bold, fontSize = 12.sp)
                    }
                }
            }

            if (effectiveStage != "verify" && effectiveStage != "confirm_reset") {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.fillMaxWidth()) {
                    listOf("signin" to "Sign In", "register" to "Create Account", "forgot" to "Reset").forEach { (m, lbl) ->
                        val sel = mode == m
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .clip(RoundedCornerShape(8.dp))
                                .background(if (sel) pal.accent else pal.card)
                                .clickable { mode = m }
                                .padding(vertical = 8.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                lbl,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = if (sel) (if (pal.isLight) Color.White else pal.bg) else pal.textDim,
                            )
                        }
                    }
                }
            }

            when (effectiveStage) {
                "signin" -> {
                    OutlinedTextField(
                        value = email,
                        onValueChange = { email = it },
                        label = { Text("Email") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                    OutlinedTextField(
                        value = password,
                        onValueChange = { password = it },
                        label = { Text("Password") },
                        singleLine = true,
                        visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
                        trailingIcon = {
                            TextButton(onClick = { showPassword = !showPassword }) {
                                Text(if (showPassword) "Hide" else "Show", fontSize = 11.sp)
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                }
                "register" -> {
                    OutlinedTextField(
                        value = email,
                        onValueChange = { email = it },
                        label = { Text("Email") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                    OutlinedTextField(
                        value = username,
                        onValueChange = { username = it },
                        label = { Text("Username") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                    OutlinedTextField(
                        value = password,
                        onValueChange = { password = it },
                        label = { Text("Password (min 6 chars)") },
                        singleLine = true,
                        visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
                        trailingIcon = {
                            TextButton(onClick = { showPassword = !showPassword }) {
                                Text(if (showPassword) "Hide" else "Show", fontSize = 11.sp)
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                }
                "verify" -> {
                    val verifyEmail = snapshot.authEmail.ifBlank { email }
                    Text("VERIFY YOUR EMAIL", fontWeight = FontWeight.Bold, color = pal.accent, fontSize = 13.sp)
                    Text("Enter the 6-digit code sent to $verifyEmail", fontSize = 12.sp, color = pal.textDim)
                    OutlinedTextField(
                        value = code,
                        onValueChange = { code = it },
                        label = { Text("6-Digit Code") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        TextButton(onClick = {
                            if (KillaNative.loaded) KillaNative.nativeAuthResendCode(inviteLink.trim(), verifyEmail)
                        }) { Text("↻ Resend Code") }
                        TextButton(onClick = {
                            if (KillaNative.loaded) KillaNative.nativeDisconnect()
                            mode = "signin"
                        }) { Text("← Back") }
                    }
                }
                "forgot" -> {
                    OutlinedTextField(
                        value = email,
                        onValueChange = { email = it },
                        label = { Text("Account Email") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                }
                "confirm_reset" -> {
                    Text("RESET PASSWORD", fontWeight = FontWeight.Bold, color = pal.accent, fontSize = 13.sp)
                    OutlinedTextField(
                        value = code,
                        onValueChange = { code = it },
                        label = { Text("6-Digit Reset Code") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                    OutlinedTextField(
                        value = newPassword,
                        onValueChange = { newPassword = it },
                        label = { Text("New Password") },
                        singleLine = true,
                        visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                }
            }

            // Collapsible invite editor
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Server: Killa Kiwi HQ", fontSize = 11.sp, color = pal.textDim)
                TextButton(onClick = { showInviteEditor = !showInviteEditor }) {
                    Text(if (showInviteEditor) "Hide Invite" else "Change Server", fontSize = 11.sp)
                }
            }
            if (showInviteEditor) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(
                        value = inviteLink,
                        onValueChange = onInviteChange,
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                        shape = RoundedCornerShape(10.dp),
                    )
                    OutlinedButton(onClick = {
                        val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                        val pasted = cm.primaryClip?.getItemAt(0)?.text?.toString()
                        if (!pasted.isNullOrBlank()) onInviteChange(pasted.trim())
                    }) { Text("Paste") }
                }
            }

            if (!snapshot.authInfoMsg.isNullOrBlank()) {
                Text(snapshot.authInfoMsg, color = pal.accent, fontSize = 12.sp)
            }
            val errTxt = snapshot.statusError ?: KillaNative.loadError
            if (!errTxt.isNullOrBlank()) {
                Text(errTxt, color = pal.crimson, fontSize = 12.sp)
            }

            val btnLabel = if (snapshot.connecting) {
                "CONNECTING VIA QUIC..."
            } else {
                when (effectiveStage) {
                    "register" -> "CREATE ACCOUNT & SEND CODE"
                    "verify" -> "VERIFY CODE & SIGN IN"
                    "forgot" -> "SEND 6-DIGIT RESET CODE"
                    "confirm_reset" -> "UPDATE PASSWORD"
                    else -> "SIGN IN"
                }
            }

            Button(
                onClick = {
                    if (!KillaNative.loaded) return@Button
                    val inv = inviteLink.trim()
                    when (effectiveStage) {
                        "register" -> KillaNative.nativeAuthRegister(inv, email.trim(), username.trim(), password)
                        "verify" -> KillaNative.nativeAuthVerify(inv, snapshot.authEmail.ifBlank { email.trim() }, code.trim())
                        "forgot" -> KillaNative.nativeAuthRequestReset(inv, email.trim())
                        "confirm_reset" -> KillaNative.nativeAuthConfirmReset(inv, snapshot.authEmail.ifBlank { email.trim() }, code.trim(), newPassword)
                        else -> KillaNative.nativeAuthLogin(inv, email.trim(), password)
                    }
                },
                enabled = !snapshot.connecting && KillaNative.loaded,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(48.dp),
                colors = ButtonDefaults.buttonColors(containerColor = pal.crimson, contentColor = Color.White),
                shape = RoundedCornerShape(12.dp),
            ) {
                Text(btnLabel, fontWeight = FontWeight.Bold)
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                THEMES.forEachIndexed { idx, t ->
                    val sel = idx == themeIdx
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .clip(RoundedCornerShape(8.dp))
                            .background(if (sel) pal.accent else pal.card)
                            .border(1.dp, if (sel) pal.accent else pal.border, RoundedCornerShape(8.dp))
                            .clickable { onPickTheme(idx) }
                            .padding(vertical = 6.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            t.name.split(" ").first(),
                            fontSize = 10.sp,
                            fontWeight = FontWeight.Bold,
                            color = if (sel) (if (pal.isLight) Color.White else pal.bg) else pal.textDim,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ConnectedAppScaffold(
    pal: KillaThemeColors,
    snapshot: KillaSnapshot,
    activeChannelId: Long,
    onSelectChannel: (Long) -> Unit,
    selectedTab: Int,
    onSelectTab: (Int) -> Unit,
    themeIdx: Int,
    onPickTheme: (Int) -> Unit,
    selectedPresence: String,
    customStatus: String,
    onUpdatePresence: (String, String) -> Unit,
    inviteLink: String,
    savedServers: List<SavedServerEntry>,
    activeServerId: String,
    onSwitchServer: (SavedServerEntry) -> Unit,
    onAddServer: (String, String) -> Unit,
    savedEmail: String,
    savedUsername: String,
    myAvatarB64: String?,
    myCosmetic: String,
    onUpdateMyProfile: (String?, Boolean, String) -> Unit,
    onUpdateServerIcon: (String?) -> Unit,
    updateState: AndroidUpdateState,
    onCheckUpdate: () -> Unit,
    onInstallUpdate: (AndroidUpdateState.Available) -> Unit,
    onDisconnect: () -> Unit,
    onSignOut: () -> Unit,
) {
    Scaffold(
        containerColor = pal.bg,
        topBar = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(pal.panel)
                    .statusBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        KillaServerIcon(
                            name = snapshot.serverName,
                            iconB64 = snapshot.serverIconB64,
                            size = 34.dp,
                            bgColor = pal.card,
                            fgColor = pal.accent,
                            borderColor = pal.border,
                        )
                        Column {
                            Text(snapshot.serverName, fontWeight = FontWeight.Bold, fontSize = 16.sp, color = pal.text)
                            Text(
                                "${snapshot.rttMs.toInt()} ms · ${snapshot.users.size} online · E2EE",
                                fontSize = 11.sp,
                                color = pal.accent,
                            )
                        }
                    }
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(50))
                            .background(pal.card)
                            .border(1.dp, pal.border, RoundedCornerShape(50))
                            .clickable { onCheckUpdate() }
                            .padding(horizontal = 10.dp, vertical = 4.dp)
                    ) {
                        Text("v$ANDROID_APP_VERSION ↻", fontSize = 11.sp, color = pal.textDim)
                    }
                }
                UpdateBanner(pal, updateState, onCheckUpdate, onInstallUpdate)
                snapshot.activePrivateCall?.let { call ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .background(pal.accent.copy(alpha = 0.16f))
                            .border(1.dp, pal.accent.copy(alpha = 0.65f), RoundedCornerShape(10.dp))
                            .padding(horizontal = 12.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text("PRIVATE CALL", fontSize = 10.sp, fontWeight = FontWeight.Bold, color = pal.accent)
                            Text(call.peerName, fontSize = 13.sp, fontWeight = FontWeight.Bold, color = pal.text)
                        }
                        Button(
                            onClick = { if (KillaNative.loaded) KillaNative.nativeEndCall(call.callId) },
                            colors = ButtonDefaults.buttonColors(containerColor = pal.crimson, contentColor = Color.White),
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                        ) {
                            Text("Hang Up", fontSize = 11.sp, fontWeight = FontWeight.Bold)
                        }
                    }
                } ?: snapshot.outgoingCall?.let { out ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .background(pal.card)
                            .border(1.dp, pal.border, RoundedCornerShape(10.dp))
                            .padding(horizontal = 12.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text("CALLING...", fontSize = 10.sp, fontWeight = FontWeight.Bold, color = pal.accent)
                            Text(out.peerName, fontSize = 13.sp, fontWeight = FontWeight.Bold, color = pal.text)
                        }
                        OutlinedButton(
                            onClick = { if (KillaNative.loaded) KillaNative.nativeDeclineCall(out.callId) },
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                        ) {
                            Text("Cancel", fontSize = 11.sp, color = pal.crimson)
                        }
                    }
                }
            }
        },
        bottomBar = {
            NavigationBar(containerColor = pal.panel) {
                listOf("Chat", "Channels", "Members", "Settings").forEachIndexed { idx, label ->
                    NavigationBarItem(
                        selected = selectedTab == idx,
                        onClick = { onSelectTab(idx) },
                        icon = {
                            Text(
                                when (idx) {
                                    0 -> "#"
                                    1 -> "☰"
                                    2 -> "●"
                                    else -> "⚙"
                                },
                                fontSize = 16.sp,
                                fontWeight = FontWeight.Bold,
                            )
                        },
                        label = { Text(label, fontSize = 11.sp) },
                        colors = NavigationBarItemDefaults.colors(
                            selectedIconColor = pal.accent,
                            selectedTextColor = pal.accent,
                            indicatorColor = pal.card,
                            unselectedIconColor = pal.textDim,
                            unselectedTextColor = pal.textDim,
                        ),
                    )
                }
            }
        },
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .imePadding()
        ) {
            when (selectedTab) {
                0 -> ChatTab(
                    pal = pal,
                    channel = snapshot.channels.find { it.id == activeChannelId }
                        ?: snapshot.channels.firstOrNull { !it.isVoice },
                    messages = snapshot.messagesByChannel[activeChannelId].orEmpty(),
                    users = snapshot.users,
                    offline = snapshot.offlineMembers,
                    onSend = { text ->
                        if (KillaNative.loaded) {
                            KillaNative.nativeSendMessage(activeChannelId, text, true)
                        }
                    },
                )
                1 -> ChannelsTab(
                    pal = pal,
                    channels = snapshot.channels,
                    users = snapshot.users,
                    activeChannelId = activeChannelId,
                    savedServers = savedServers,
                    activeServerId = activeServerId,
                    onSwitchServer = onSwitchServer,
                    onAddServer = onAddServer,
                    onSelectText = onSelectChannel,
                )
                2 -> MembersTab(
                    pal = pal,
                    myUserId = snapshot.myUserId,
                    users = snapshot.users,
                    offline = snapshot.offlineMembers,
                    activeCall = snapshot.activePrivateCall,
                    outgoingCall = snapshot.outgoingCall,
                    selectedPresence = selectedPresence,
                    customStatus = customStatus,
                    onUpdatePresence = onUpdatePresence,
                    onCallUser = { uid -> if (KillaNative.loaded) KillaNative.nativeCallUser(uid) },
                )
                else -> SettingsTab(
                    pal = pal,
                    snapshot = snapshot,
                    themeIdx = themeIdx,
                    onPickTheme = onPickTheme,
                    inviteLink = inviteLink,
                    savedEmail = savedEmail,
                    savedUsername = savedUsername,
                    myAvatarB64 = myAvatarB64,
                    myCosmetic = myCosmetic,
                    onUpdateMyProfile = onUpdateMyProfile,
                    onUpdateServerIcon = onUpdateServerIcon,
                    updateState = updateState,
                    onCheckUpdate = onCheckUpdate,
                    onInstallUpdate = onInstallUpdate,
                    onDisconnect = onDisconnect,
                    onSignOut = onSignOut,
                )
            }
            snapshot.incomingCall?.let { inc ->
                val caller = snapshot.users.find { it.id == inc.peerUserId }
                Dialog(onDismissRequest = {}) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(16.dp))
                            .background(pal.panel)
                            .border(1.5.dp, pal.accent, RoundedCornerShape(16.dp))
                            .padding(20.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        KillaAvatar(
                            name = inc.peerName,
                            accentRgb = caller?.accentRgb ?: Triple(148, 200, 62),
                            avatarB64 = caller?.avatarB64,
                            cosmetic = caller?.avatarCosmetic ?: "none",
                            size = 56.dp,
                            presence = "online",
                            cutoutBg = pal.panel,
                        )
                        Text("Incoming Private Call", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = pal.accent)
                        Text(inc.peerName, fontSize = 18.sp, fontWeight = FontWeight.Bold, color = pal.text)
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Button(
                                onClick = { if (KillaNative.loaded) KillaNative.nativeDeclineCall(inc.callId) },
                                colors = ButtonDefaults.buttonColors(containerColor = pal.crimson, contentColor = Color.White),
                                modifier = Modifier.weight(1f),
                            ) {
                                Text("Decline", fontWeight = FontWeight.Bold)
                            }
                            Button(
                                onClick = { if (KillaNative.loaded) KillaNative.nativeAcceptCall(inc.callId) },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = pal.accent,
                                    contentColor = if (pal.isLight) Color.White else pal.bg,
                                ),
                                modifier = Modifier.weight(1f),
                            ) {
                                Text("Accept", fontWeight = FontWeight.Bold)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ChatTab(
    pal: KillaThemeColors,
    channel: KillaChannel?,
    messages: List<KillaMessage>,
    users: List<KillaUser>,
    offline: List<KillaOfflineMember>,
    onSend: (String) -> Unit,
) {
    var draft by remember { mutableStateOf("") }
    val listState = rememberLazyListState()
    val timeFmt = remember { SimpleDateFormat("HH:mm", Locale.getDefault()) }

    LaunchedEffect(messages.size) {
        if (messages.isNotEmpty()) {
            listState.animateScrollToItem(messages.lastIndex)
        }
    }

    Column(modifier = Modifier.fillMaxSize()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(pal.card)
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                "# ${channel?.name ?: "general"}",
                fontWeight = FontWeight.Bold,
                fontSize = 15.sp,
                color = pal.text,
            )
            Text("E2EE Encrypted", fontSize = 11.sp, color = pal.accent)
        }

        LazyColumn(
            state = listState,
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .padding(horizontal = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            contentPadding = PaddingValues(vertical = 10.dp),
        ) {
            items(messages, key = { it.id }) { m ->
                val authorUser = users.find { it.id == m.authorId || it.name.equals(m.authorName, ignoreCase = true) }
                val authorOff = if (authorUser == null) offline.find { it.name.equals(m.authorName, ignoreCase = true) } else null
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(pal.panel)
                        .padding(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    KillaAvatar(
                        name = m.authorName,
                        accentRgb = authorUser?.accentRgb ?: authorOff?.accentRgb ?: Triple(163, 230, 0),
                        avatarB64 = authorUser?.avatarB64 ?: authorOff?.avatarB64,
                        cosmetic = authorUser?.avatarCosmetic ?: authorOff?.avatarCosmetic ?: "none",
                        size = 34.dp,
                        cutoutBg = pal.panel,
                    )
                    Column(modifier = Modifier.weight(1f)) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(m.authorName, fontWeight = FontWeight.Bold, fontSize = 13.sp, color = pal.text)
                            Text(
                                timeFmt.format(Date(m.timestampUnixMs)),
                                fontSize = 10.sp,
                                color = pal.textDim,
                            )
                            if (m.encrypted) {
                                Text("E2EE", fontSize = 9.sp, color = pal.accent)
                            }
                        }
                        Spacer(Modifier.height(2.dp))
                        Text(m.content, fontSize = 14.sp, color = pal.text)
                    }
                }
            }
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(pal.panel)
                .padding(10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedTextField(
                value = draft,
                onValueChange = { draft = it },
                placeholder = { Text("Message #${channel?.name ?: "general"}", color = pal.textDim) },
                modifier = Modifier.weight(1f),
                singleLine = true,
                shape = RoundedCornerShape(12.dp),
            )
            Button(
                onClick = {
                    val trimmed = draft.trim()
                    if (trimmed.isNotEmpty()) {
                        onSend(trimmed)
                        draft = ""
                    }
                },
                colors = ButtonDefaults.buttonColors(
                    containerColor = pal.accent,
                    contentColor = if (pal.isLight) Color.White else pal.bg,
                ),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.height(52.dp),
            ) {
                Text("Send", fontWeight = FontWeight.Bold)
            }
        }
    }
}

@Composable
private fun ChannelsTab(
    pal: KillaThemeColors,
    channels: List<KillaChannel>,
    users: List<KillaUser>,
    activeChannelId: Long,
    savedServers: List<SavedServerEntry>,
    activeServerId: String,
    onSwitchServer: (SavedServerEntry) -> Unit,
    onAddServer: (String, String) -> Unit,
    onSelectText: (Long) -> Unit,
) {
    val ctx = LocalContext.current
    var showAddForm by remember { mutableStateOf(false) }
    var newSrvName by remember { mutableStateOf("") }
    var newSrvInvite by remember { mutableStateOf("") }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("SERVERS (SAME ACCOUNT)", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
                TextButton(onClick = { showAddForm = !showAddForm }) {
                    Text(if (showAddForm) "Close" else "+ Add Server", fontSize = 11.sp, color = pal.accent)
                }
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                savedServers.forEach { srv ->
                    val active = srv.id == activeServerId
                    Row(
                        modifier = Modifier
                            .clip(RoundedCornerShape(10.dp))
                            .background(if (active) pal.accent else pal.panel)
                            .border(1.dp, if (active) pal.accent else pal.border, RoundedCornerShape(10.dp))
                            .clickable { if (!active) onSwitchServer(srv) }
                            .padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        KillaServerIcon(
                            name = srv.name,
                            iconB64 = srv.iconB64,
                            size = 24.dp,
                            bgColor = if (active) pal.bg.copy(alpha = 0.25f) else pal.card,
                            fgColor = if (active) (if (pal.isLight) Color.White else pal.bg) else pal.accent,
                            borderColor = if (active) pal.bg.copy(alpha = 0.2f) else pal.border,
                        )
                        Text(
                            srv.name,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Bold,
                            color = if (active) (if (pal.isLight) Color.White else pal.bg) else pal.text,
                            maxLines = 1,
                        )
                    }
                }
            }
            if (showAddForm) {
                Spacer(Modifier.height(8.dp))
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(pal.panel)
                        .border(1.dp, pal.border, RoundedCornerShape(12.dp))
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedTextField(
                        value = newSrvName,
                        onValueChange = { newSrvName = it },
                        label = { Text("Server Label (optional)") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                        OutlinedTextField(
                            value = newSrvInvite,
                            onValueChange = { newSrvInvite = it },
                            label = { Text("killa:// Invite Link") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedButton(onClick = {
                            val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                            val pasted = cm.primaryClip?.getItemAt(0)?.text?.toString()
                            if (!pasted.isNullOrBlank()) newSrvInvite = pasted.trim()
                        }) { Text("Paste") }
                    }
                    Button(
                        onClick = {
                            if (newSrvInvite.trim().startsWith("killa://")) {
                                onAddServer(newSrvName, newSrvInvite)
                                newSrvName = ""
                                newSrvInvite = ""
                                showAddForm = false
                            }
                        },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = pal.accent,
                            contentColor = if (pal.isLight) Color.White else pal.bg,
                        ),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Join & Switch Server", fontWeight = FontWeight.Bold)
                    }
                }
            }
            Spacer(Modifier.height(8.dp))
            Text("TEXT CHANNELS", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
        }
        items(channels.filter { !it.isVoice }) { ch ->
            val sel = ch.id == activeChannelId
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(if (sel) pal.card else pal.panel)
                    .border(1.dp, if (sel) pal.accent else pal.border, RoundedCornerShape(10.dp))
                    .clickable { onSelectText(ch.id) }
                    .padding(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "# ${ch.name}",
                    fontWeight = if (sel) FontWeight.Bold else FontWeight.Medium,
                    color = if (sel) pal.accent else pal.text,
                )
            }
        }
        item {
            Spacer(Modifier.height(8.dp))
            Text("VOICE CHANNELS (LIVE ACTIVITY)", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
        }
        items(channels.filter { it.isVoice }) { ch ->
            val inVoice = users.filter { it.voiceChannel == ch.id }
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(pal.panel)
                    .border(1.dp, pal.border, RoundedCornerShape(12.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text("🔊 ${ch.name} (${inVoice.size})", fontWeight = FontWeight.Bold, color = pal.text)
                inVoice.forEach { u ->
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(u.name, color = pal.text, fontSize = 13.sp)
                        if (u.isStreaming) {
                            Box(
                                modifier = Modifier
                                    .clip(RoundedCornerShape(50))
                                    .background(pal.crimson)
                                    .padding(horizontal = 6.dp, vertical = 1.dp)
                            ) {
                                Text("LIVE", fontSize = 9.sp, fontWeight = FontWeight.Bold, color = Color.White)
                            }
                        }
                        if (!u.gameName.isNullOrBlank()) {
                            Text("🎮 ${u.gameName}", fontSize = 11.sp, color = pal.accent)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MembersTab(
    pal: KillaThemeColors,
    myUserId: Long?,
    users: List<KillaUser>,
    offline: List<KillaOfflineMember>,
    activeCall: KillaCallInfo?,
    outgoingCall: KillaCallInfo?,
    selectedPresence: String,
    customStatus: String,
    onUpdatePresence: (String, String) -> Unit,
    onCallUser: (Long) -> Unit,
) {
    var statusDraft by remember(customStatus) { mutableStateOf(customStatus) }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(pal.panel)
                    .border(1.dp, pal.border, RoundedCornerShape(12.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("YOUR STATUS", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.fillMaxWidth()) {
                    listOf("online" to "Online", "away" to "Away", "dnd" to "DND", "offline" to "Offline").forEach { (key, lbl) ->
                        val sel = selectedPresence == key
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .clip(RoundedCornerShape(8.dp))
                                .background(if (sel) pal.accent else pal.card)
                                .clickable { onUpdatePresence(key, statusDraft) }
                                .padding(vertical = 8.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                lbl,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = if (sel) (if (pal.isLight) Color.White else pal.bg) else pal.text,
                            )
                        }
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = statusDraft,
                        onValueChange = { statusDraft = it },
                        placeholder = { Text("Custom status...", color = pal.textDim) },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    Button(
                        onClick = { onUpdatePresence(selectedPresence, statusDraft) },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = pal.accent,
                            contentColor = if (pal.isLight) Color.White else pal.bg,
                        ),
                    ) {
                        Text("Set")
                    }
                }
            }
        }

        item {
            Spacer(Modifier.height(4.dp))
            Text("ONLINE — ${users.size}", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
        }
        items(users, key = { it.id }) { u ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(pal.panel)
                    .padding(12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                KillaAvatar(
                    name = u.name,
                    accentRgb = u.accentRgb,
                    avatarB64 = u.avatarB64,
                    cosmetic = u.avatarCosmetic,
                    size = 34.dp,
                    presence = u.presence,
                    cutoutBg = pal.panel,
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(u.name, fontWeight = FontWeight.Bold, color = pal.text, fontSize = 14.sp)
                    if (!u.gameName.isNullOrBlank()) {
                        Text("🎮 Playing ${u.gameName}", fontSize = 11.sp, color = pal.accent, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    } else if (!u.spotifyTrack.isNullOrBlank()) {
                        Text(
                            "🎵 ${u.spotifyTrack}${if (!u.spotifyArtist.isNullOrBlank()) " — ${u.spotifyArtist}" else ""}",
                            fontSize = 11.sp,
                            color = Color(0xFF1DB954),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    } else if (u.customStatus.isNotBlank()) {
                        Text(u.customStatus, fontSize = 11.sp, color = pal.textDim, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                val isMe = myUserId != null && u.id == myUserId
                val isDnd = u.presence.equals("DoNotDisturb", ignoreCase = true) || u.presence.equals("dnd", ignoreCase = true)
                val inCallWith = activeCall?.peerUserId == u.id
                val calling = outgoingCall?.peerUserId == u.id
                if (!isMe && !isDnd) {
                    OutlinedButton(
                        onClick = { onCallUser(u.id) },
                        enabled = !inCallWith && !calling && activeCall == null && outgoingCall == null,
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                        shape = RoundedCornerShape(8.dp),
                    ) {
                        Text(
                            if (inCallWith) "In Call" else if (calling) "..." else "Call",
                            fontSize = 11.sp,
                            fontWeight = FontWeight.Bold,
                            color = if (inCallWith) pal.accent else pal.text,
                        )
                    }
                }
            }
        }

        if (offline.isNotEmpty()) {
            item {
                Spacer(Modifier.height(6.dp))
                Text("OFFLINE — ${offline.size}", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
            }
            items(offline) { m ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(pal.panel.copy(alpha = 0.6f))
                        .padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    KillaAvatar(
                        name = m.name,
                        accentRgb = m.accentRgb,
                        avatarB64 = m.avatarB64,
                        cosmetic = m.avatarCosmetic,
                        size = 30.dp,
                        presence = "offline",
                        cutoutBg = pal.panel,
                    )
                    Text(m.name, color = pal.textDim, fontSize = 13.sp)
                }
            }
        }
    }
}

@Composable
private fun SettingsTab(
    pal: KillaThemeColors,
    snapshot: KillaSnapshot,
    themeIdx: Int,
    onPickTheme: (Int) -> Unit,
    inviteLink: String,
    savedEmail: String,
    savedUsername: String,
    myAvatarB64: String?,
    myCosmetic: String,
    onUpdateMyProfile: (String?, Boolean, String) -> Unit,
    onUpdateServerIcon: (String?) -> Unit,
    updateState: AndroidUpdateState,
    onCheckUpdate: () -> Unit,
    onInstallUpdate: (AndroidUpdateState.Available) -> Unit,
    onDisconnect: () -> Unit,
    onSignOut: () -> Unit,
) {
    val ctx = LocalContext.current
    var pendingCropBitmap by remember { mutableStateOf<Bitmap?>(null) }
    var pendingGifB64 by remember { mutableStateOf<String?>(null) }
    var pendingCropIsServer by remember { mutableStateOf(false) }
    val avatarPicker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) {
            val gifB64 = readAnimatedGifB64FromUri(ctx, uri)
            if (gifB64 != null) {
                pendingCropIsServer = false
                pendingGifB64 = gifB64
            } else {
                decodeBitmapFromUri(ctx, uri)?.let { bmp ->
                    pendingCropIsServer = false
                    pendingCropBitmap = bmp
                }
            }
        }
    }
    val serverIconPicker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) {
            val gifB64 = readAnimatedGifB64FromUri(ctx, uri)
            if (gifB64 != null) {
                pendingCropIsServer = true
                pendingGifB64 = gifB64
            } else {
                decodeBitmapFromUri(ctx, uri)?.let { bmp ->
                    pendingCropIsServer = true
                    pendingCropBitmap = bmp
                }
            }
        }
    }
    pendingGifB64?.let { gifB64 ->
        Dialog(onDismissRequest = { pendingGifB64 = null }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .background(pal.panel)
                    .border(1.dp, pal.border, RoundedCornerShape(16.dp))
                    .padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    if (pendingCropIsServer) "Animated GIF Server Picture" else "Animated GIF Profile Picture",
                    fontWeight = FontWeight.Bold,
                    fontSize = 16.sp,
                    color = pal.text,
                )
                Box(
                    modifier = Modifier
                        .size(136.dp)
                        .clip(if (pendingCropIsServer) RoundedCornerShape(22.dp) else CircleShape)
                        .background(pal.bg)
                        .border(2.dp, pal.accent, if (pendingCropIsServer) RoundedCornerShape(22.dp) else CircleShape),
                ) {
                    AvatarMediaContent(
                        b64 = gifB64,
                        contentDescription = "GIF Preview",
                        modifier = Modifier.fillMaxSize(),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    OutlinedButton(
                        onClick = { pendingGifB64 = null },
                        modifier = Modifier.weight(1f),
                    ) { Text("Cancel") }
                    Button(
                        onClick = {
                            if (pendingCropIsServer) {
                                onUpdateServerIcon(gifB64)
                            } else {
                                onUpdateMyProfile(gifB64, true, myCosmetic)
                            }
                            pendingGifB64 = null
                        },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = pal.accent,
                            contentColor = if (pal.isLight) Color.White else pal.bg,
                        ),
                        modifier = Modifier.weight(1f),
                    ) { Text("Use Animated GIF", fontWeight = FontWeight.Bold) }
                }
            }
        }
    }
    pendingCropBitmap?.let { bmp ->
        ImageCropDialog(
            pal = pal,
            title = if (pendingCropIsServer) "Crop Server Picture" else "Crop Profile Picture",
            bitmap = bmp,
            isServerIcon = pendingCropIsServer,
            onDismiss = { pendingCropBitmap = null },
            onApply = { b64 ->
                if (pendingCropIsServer) {
                    onUpdateServerIcon(b64)
                } else {
                    onUpdateMyProfile(b64, true, myCosmetic)
                }
                pendingCropBitmap = null
            },
        )
    }
    val usedGb = snapshot.monthEgressBytes.toDouble() / (1024.0 * 1024.0 * 1024.0)
    val quotaGb = (snapshot.monthQuotaBytes.coerceAtLeast(1L)).toDouble() / (1024.0 * 1024.0 * 1024.0)

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // Profile Picture & Icon Cosmetics Studio
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(pal.panel)
                .border(1.dp, pal.border, RoundedCornerShape(12.dp))
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text("PROFILE PICTURE & ICON COSMETICS", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                KillaAvatar(
                    name = savedUsername.ifBlank { "Member" },
                    accentRgb = Triple(163, 230, 0),
                    avatarB64 = myAvatarB64,
                    cosmetic = myCosmetic,
                    size = 54.dp,
                    presence = "online",
                    cutoutBg = pal.panel,
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        savedUsername.ifBlank { "Member" },
                        fontWeight = FontWeight.Bold,
                        fontSize = 15.sp,
                        color = pal.text,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = { avatarPicker.launch("image/*") },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = pal.accent,
                                contentColor = if (pal.isLight) Color.White else pal.bg,
                            ),
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                        ) {
                            Text("Attach Picture", fontSize = 11.sp, fontWeight = FontWeight.Bold)
                        }
                        if (!myAvatarB64.isNullOrBlank()) {
                            OutlinedButton(
                                onClick = { onUpdateMyProfile(null, true, myCosmetic) },
                                contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                            ) {
                                Text("Remove", fontSize = 11.sp, color = pal.crimson)
                            }
                        }
                    }
                }
            }
            Text("ICON COSMETIC", fontSize = 10.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                COSMETICS_LIST.forEach { (cosId, cosLabel) ->
                    val sel = normalizeCosmeticKey(myCosmetic) == cosId
                    Column(
                        modifier = Modifier
                            .width(88.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(if (sel) pal.accent.copy(alpha = 0.16f) else pal.card)
                            .border(1.5.dp, if (sel) pal.accent else pal.border, RoundedCornerShape(10.dp))
                            .clickable { onUpdateMyProfile(myAvatarB64, false, cosId) }
                            .padding(vertical = 8.dp, horizontal = 4.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        KillaAvatar(
                            name = savedUsername.ifBlank { "K" },
                            accentRgb = Triple(163, 230, 0),
                            avatarB64 = myAvatarB64,
                            cosmetic = cosId,
                            size = 32.dp,
                            cutoutBg = pal.card,
                        )
                        Text(
                            cosLabel,
                            fontSize = 10.sp,
                            fontWeight = FontWeight.Bold,
                            color = if (sel) pal.accent else pal.text,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }

        // Server Profile Picture Card
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(pal.panel)
                .border(1.dp, pal.border, RoundedCornerShape(12.dp))
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text("SERVER PROFILE PICTURE", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                KillaServerIcon(
                    name = snapshot.serverName,
                    iconB64 = snapshot.serverIconB64,
                    size = 44.dp,
                    bgColor = pal.card,
                    fgColor = pal.accent,
                    borderColor = pal.border,
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(snapshot.serverName, fontWeight = FontWeight.Bold, fontSize = 14.sp, color = pal.text)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = { serverIconPicker.launch("image/*") },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = pal.accent,
                                contentColor = if (pal.isLight) Color.White else pal.bg,
                            ),
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                        ) {
                            Text("Server Picture", fontSize = 11.sp, fontWeight = FontWeight.Bold)
                        }
                        if (!snapshot.serverIconB64.isNullOrBlank()) {
                            OutlinedButton(
                                onClick = { onUpdateServerIcon(null) },
                                contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                            ) {
                                Text("Remove", fontSize = 11.sp, color = pal.crimson)
                            }
                        }
                    }
                }
            }
        }
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(pal.panel)
                .border(1.dp, pal.border, RoundedCornerShape(12.dp))
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text("ACCOUNT & UPDATES", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
            Text(
                "${savedUsername.ifBlank { "Member" }} (${savedEmail.ifBlank { "verified" }})",
                fontWeight = FontWeight.Bold,
                color = pal.text,
            )
            UpdateBanner(pal, updateState, onCheckUpdate, onInstallUpdate)
            OutlinedButton(onClick = onCheckUpdate, modifier = Modifier.fillMaxWidth()) {
                Text(
                    when (updateState) {
                        is AndroidUpdateState.Checking -> "Checking GitHub Releases..."
                        is AndroidUpdateState.UpToDate -> "✓ Up to date (v$ANDROID_APP_VERSION)"
                        else -> "↻ Check for Android App Update"
                    }
                )
            }
        }

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(pal.panel)
                .border(1.dp, pal.border, RoundedCornerShape(12.dp))
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text("LIVE VPS SERVER MONITOR", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
            val ramUsedMb = snapshot.ramUsedBytes / (1024L * 1024L)
            val ramTotalMb = snapshot.ramTotalBytes / (1024L * 1024L)
            val diskUsedGb = snapshot.diskUsedBytes.toDouble() / (1024.0 * 1024.0 * 1024.0)
            val diskTotalGb = snapshot.diskTotalBytes.toDouble() / (1024.0 * 1024.0 * 1024.0)
            Text(
                String.format(Locale.US, "CPU: %.1f%% (%dc · load %.2f)", snapshot.cpuUsagePct, snapshot.cpuCores, snapshot.loadAvg1m),
                fontSize = 12.sp,
                color = pal.accent,
                fontWeight = FontWeight.Bold,
            )
            if (ramTotalMb > 0) {
                Text(
                    String.format(Locale.US, "RAM: %d MB / %d MB (%.0f%%)", ramUsedMb, ramTotalMb, ramUsedMb * 100.0 / ramTotalMb),
                    fontSize = 12.sp,
                    color = pal.text,
                )
            }
            if (diskTotalGb > 0.1) {
                Text(
                    String.format(Locale.US, "Disk: %.1f GB / %.1f GB", diskUsedGb, diskTotalGb),
                    fontSize = 12.sp,
                    color = pal.text,
                )
            }
            Text(
                String.format(Locale.US, "Internet: ↓%d / ↑%d kbps  ·  Quota: %.2f / %.0f GB", snapshot.netRxKbps, snapshot.netTxKbps, usedGb, quotaGb),
                fontSize = 11.sp,
                color = pal.textDim,
            )
            OutlinedButton(
                onClick = {
                    val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                    cm.setPrimaryClip(ClipData.newPlainText("Killa Kiwi Invite", inviteLink))
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("Copy Invite Link")
            }
        }

        Text("THEME STYLE", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = pal.textDim)
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            THEMES.forEachIndexed { idx, t ->
                val sel = idx == themeIdx
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(if (sel) pal.card else pal.panel)
                        .border(1.dp, if (sel) pal.accent else pal.border, RoundedCornerShape(10.dp))
                        .clickable { onPickTheme(idx) }
                        .padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(t.name, fontWeight = FontWeight.Bold, color = pal.text)
                    Box(
                        modifier = Modifier
                            .size(16.dp)
                            .clip(CircleShape)
                            .background(t.accent)
                    )
                }
            }
        }

        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.fillMaxWidth()) {
            OutlinedButton(
                onClick = onDisconnect,
                modifier = Modifier
                    .weight(1f)
                    .height(46.dp),
                shape = RoundedCornerShape(12.dp),
            ) {
                Text("Disconnect", fontWeight = FontWeight.Bold)
            }
            Button(
                onClick = onSignOut,
                colors = ButtonDefaults.buttonColors(containerColor = pal.crimson, contentColor = Color.White),
                modifier = Modifier
                    .weight(1f)
                    .height(46.dp),
                shape = RoundedCornerShape(12.dp),
            ) {
                Text("Sign Out", fontWeight = FontWeight.Bold)
            }
        }
    }
}
