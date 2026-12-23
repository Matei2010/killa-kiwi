package com.killakiwi.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

private const val DEFAULT_INVITE =
    "killa://92.5.113.142:7777/killa-4a9178d33b96947bf0ce9f0e#0pWglIeiBR2EWvMlWji9BzRFylYrMhLbXiZSbhUSINs"

data class SavedServerEntry(
    val id: String,
    val name: String,
    val inviteUrl: String,
    val sessionToken: String = "",
)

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
        name = "Kiwi Dark",
        bg = Color(0xFF0A0C0D),
        panel = Color(0xFF121619),
        card = Color(0xFF181D21),
        border = Color(0xFF262E35),
        text = Color(0xFFF3F5F7),
        textDim = Color(0xFF8E9AA4),
        accent = Color(0xFFA3E600),
        crimson = Color(0xFFEF233C),
    ),
    KillaThemeColors(
        name = "Midnight Cyan",
        bg = Color(0xFF0A0E1A),
        panel = Color(0xFF101728),
        card = Color(0xFF172036),
        border = Color(0xFF253455),
        text = Color(0xFFF0F4FF),
        textDim = Color(0xFF8B9DC3),
        accent = Color(0xFF22D3EE),
        crimson = Color(0xFFF43F5E),
    ),
    KillaThemeColors(
        name = "Cyber Crimson",
        bg = Color(0xFF0E090C),
        panel = Color(0xFF181016),
        card = Color(0xFF22161F),
        border = Color(0xFF3A2434),
        text = Color(0xFFFFF1F6),
        textDim = Color(0xFFB593A8),
        accent = Color(0xFFFF2E63),
        crimson = Color(0xFFFF4D6D),
    ),
    KillaThemeColors(
        name = "Killa Energy",
        bg = Color(0xFF0E0B09),
        panel = Color(0xFF17120E),
        card = Color(0xFF211A14),
        border = Color(0xFF3B2E23),
        text = Color(0xFFFFF8F0),
        textDim = Color(0xFFB8A494),
        accent = Color(0xFFFFB703),
        crimson = Color(0xFFE63946),
    ),
    KillaThemeColors(
        name = "Dry Light",
        bg = Color(0xFFF5F6F4),
        panel = Color(0xFFEFEFED),
        card = Color(0xFFFFFFFF),
        border = Color(0xFFDCE0DA),
        text = Color(0xFF141816),
        textDim = Color(0xFF5F6B64),
        accent = Color(0xFF5A9A00),
        crimson = Color(0xFFDC2626),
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
            KillaNative.nativeAuthFederated(server.inviteUrl, savedEmail, savedUsername.ifBlank { "KillaMobile" })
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
                    if (cur != null && cur.name != parsed.serverName) {
                        val updated = savedServers.map { s ->
                            if (s.id == activeServerId) s.copy(name = parsed.serverName) else s
                        }
                        persistServers(updated, activeServerId)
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
                    Column {
                        Text(snapshot.serverName, fontWeight = FontWeight.Bold, fontSize = 16.sp, color = pal.text)
                        Text(
                            "${snapshot.rttMs.toInt()} ms · ${snapshot.users.size} online · E2EE",
                            fontSize = 11.sp,
                            color = pal.accent,
                        )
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
                    users = snapshot.users,
                    offline = snapshot.offlineMembers,
                    selectedPresence = selectedPresence,
                    customStatus = customStatus,
                    onUpdatePresence = onUpdatePresence,
                )
                else -> SettingsTab(
                    pal = pal,
                    snapshot = snapshot,
                    themeIdx = themeIdx,
                    onPickTheme = onPickTheme,
                    inviteLink = inviteLink,
                    savedEmail = savedEmail,
                    savedUsername = savedUsername,
                    updateState = updateState,
                    onCheckUpdate = onCheckUpdate,
                    onInstallUpdate = onInstallUpdate,
                    onDisconnect = onDisconnect,
                    onSignOut = onSignOut,
                )
            }
        }
    }
}

@Composable
private fun ChatTab(
    pal: KillaThemeColors,
    channel: KillaChannel?,
    messages: List<KillaMessage>,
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
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(pal.panel)
                        .padding(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(34.dp)
                            .clip(CircleShape)
                            .background(pal.accent),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            m.authorName.take(1).uppercase(),
                            fontWeight = FontWeight.Bold,
                            color = if (pal.isLight) Color.White else pal.bg,
                        )
                    }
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
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                savedServers.forEach { srv ->
                    val active = srv.id == activeServerId
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(10.dp))
                            .background(if (active) pal.accent else pal.panel)
                            .border(1.dp, if (active) pal.accent else pal.border, RoundedCornerShape(10.dp))
                            .clickable { if (!active) onSwitchServer(srv) }
                            .padding(horizontal = 12.dp, vertical = 8.dp),
                    ) {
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
    users: List<KillaUser>,
    offline: List<KillaOfflineMember>,
    selectedPresence: String,
    customStatus: String,
    onUpdatePresence: (String, String) -> Unit,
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
            val dotCol = when (u.presence.lowercase()) {
                "away" -> Color(0xFFF59E0B)
                "donotdisturb", "dnd" -> Color(0xFFEF4444)
                "offline" -> Color(0xFF6B7280)
                else -> Color(0xFF22C55E)
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(pal.panel)
                    .padding(12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Box(modifier = Modifier.size(36.dp)) {
                    Box(
                        modifier = Modifier
                            .size(34.dp)
                            .clip(CircleShape)
                            .background(Color(u.accentRgb.first, u.accentRgb.second, u.accentRgb.third)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(u.name.take(1).uppercase(), fontWeight = FontWeight.Bold, color = Color.Black)
                    }
                    Box(
                        modifier = Modifier
                            .size(11.dp)
                            .align(Alignment.BottomEnd)
                            .clip(CircleShape)
                            .background(dotCol)
                            .border(2.dp, pal.panel, CircleShape)
                    )
                }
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
                    Box(
                        modifier = Modifier
                            .size(30.dp)
                            .clip(CircleShape)
                            .background(pal.border),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(m.name.take(1).uppercase(), color = pal.textDim, fontWeight = FontWeight.Bold)
                    }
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
    updateState: AndroidUpdateState,
    onCheckUpdate: () -> Unit,
    onInstallUpdate: (AndroidUpdateState.Available) -> Unit,
    onDisconnect: () -> Unit,
    onSignOut: () -> Unit,
) {
    val ctx = LocalContext.current
    val usedGb = snapshot.monthEgressBytes.toDouble() / (1024.0 * 1024.0 * 1024.0)
    val quotaGb = (snapshot.monthQuotaBytes.coerceAtLeast(1L)).toDouble() / (1024.0 * 1024.0 * 1024.0)

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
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
