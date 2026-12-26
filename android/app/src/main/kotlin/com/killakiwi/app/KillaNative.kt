package com.killakiwi.app

import org.json.JSONObject

object KillaNative {
    @Volatile
    var loaded: Boolean = false
        private set

    @Volatile
    var loadError: String? = null
        private set

    init {
        try {
            System.loadLibrary("killa_android_core")
            loaded = true
        } catch (t: Throwable) {
            loaded = false
            loadError = t.message ?: "Failed to load native QUIC library"
        }
    }

    external fun nativeAuthLogin(invite: String, email: String, password: String): Boolean
    external fun nativeAuthRegister(invite: String, email: String, username: String, password: String): Boolean
    external fun nativeAuthVerify(invite: String, email: String, code: String): Boolean
    external fun nativeAuthResendCode(invite: String, email: String): Boolean
    external fun nativeAuthResumeSession(invite: String, sessionToken: String): Boolean
    external fun nativeAuthRequestReset(invite: String, email: String): Boolean
    external fun nativeAuthConfirmReset(invite: String, email: String, code: String, newPassword: String): Boolean
    external fun nativeAuthFederated(
        invite: String,
        email: String,
        username: String,
        avatarB64: String,
        cosmeticId: String,
    ): Boolean
    external fun nativeUpdateProfile(
        r: Int,
        g: Int,
        b: Int,
        avatarB64: String,
        updateAvatar: Boolean,
        cosmeticId: String,
    )
    external fun nativeUpdateServerIcon(iconB64: String)
    external fun nativeSignOut(sessionToken: String)
    external fun nativeDisconnect()
    external fun nativeSendMessage(channelId: Long, content: String, encrypted: Boolean)
    external fun nativeSetPresence(presence: String, customStatus: String)
    external fun nativeCallUser(targetUserId: Long)
    external fun nativeAcceptCall(callId: Long)
    external fun nativeDeclineCall(callId: Long)
    external fun nativeEndCall(callId: Long)
    external fun nativePollSnapshot(): String
}

data class KillaCallInfo(
    val callId: Long,
    val peerUserId: Long,
    val peerName: String,
    val channelId: Long = 0L,
)

data class KillaChannel(
    val id: Long,
    val name: String,
    val isVoice: Boolean,
)

data class KillaMessage(
    val id: Long,
    val channelId: Long,
    val authorId: Long,
    val authorName: String,
    val content: String,
    val encrypted: Boolean,
    val timestampUnixMs: Long,
    val edited: Boolean,
)

data class KillaUser(
    val id: Long,
    val name: String,
    val voiceChannel: Long?,
    val isStreaming: Boolean,
    val presence: String,
    val customStatus: String,
    val gameName: String?,
    val spotifyTrack: String?,
    val spotifyArtist: String?,
    val accentRgb: Triple<Int, Int, Int>,
    val avatarB64: String? = null,
    val avatarCosmetic: String = "none",
)

data class KillaOfflineMember(
    val name: String,
    val accentRgb: Triple<Int, Int, Int>,
    val avatarB64: String? = null,
    val avatarCosmetic: String = "none",
)

data class KillaSnapshot(
    val connected: Boolean = false,
    val connecting: Boolean = false,
    val statusError: String? = null,
    val authInfoMsg: String? = null,
    val authStage: String = "signin",
    val authEmail: String = "",
    val authUsername: String = "",
    val authSessionToken: String = "",
    val serverName: String = "",
    val serverIconB64: String? = null,
    val myUserId: Long? = null,
    val rttMs: Float = 0f,
    val monthEgressBytes: Long = 0L,
    val monthQuotaBytes: Long = 10240L * 1024L * 1024L * 1024L,
    val cpuUsagePct: Float = 0f,
    val cpuCores: Int = 1,
    val loadAvg1m: Float = 0f,
    val ramUsedBytes: Long = 0L,
    val ramTotalBytes: Long = 0L,
    val diskUsedBytes: Long = 0L,
    val diskTotalBytes: Long = 0L,
    val netRxKbps: Long = 0L,
    val netTxKbps: Long = 0L,
    val uptimeSecs: Long = 0L,
    val channels: List<KillaChannel> = emptyList(),
    val users: List<KillaUser> = emptyList(),
    val offlineMembers: List<KillaOfflineMember> = emptyList(),
    val messagesByChannel: Map<Long, List<KillaMessage>> = emptyMap(),
    val incomingCall: KillaCallInfo? = null,
    val outgoingCall: KillaCallInfo? = null,
    val activePrivateCall: KillaCallInfo? = null,
    val callNotice: String? = null,
)

fun parseKillaSnapshot(rawJson: String): KillaSnapshot {
    if (rawJson.isBlank()) return KillaSnapshot()
    return try {
        val root = JSONObject(rawJson)
        val channels = mutableListOf<KillaChannel>()
        val chArr = root.optJSONArray("channels")
        if (chArr != null) {
            for (i in 0 until chArr.length()) {
                val c = chArr.getJSONObject(i)
                val kind = c.optString("kind", "Text")
                channels.add(
                    KillaChannel(
                        id = c.optLong("id", 0L),
                        name = c.optString("name", "general"),
                        isVoice = kind.equals("Voice", ignoreCase = true),
                    )
                )
            }
        }

        val users = mutableListOf<KillaUser>()
        val uArr = root.optJSONArray("users")
        if (uArr != null) {
            for (i in 0 until uArr.length()) {
                val u = uArr.getJSONObject(i)
                val rgbArr = u.optJSONArray("accent_color")
                val rgb = if (rgbArr != null && rgbArr.length() >= 3) {
                    Triple(rgbArr.optInt(0, 163), rgbArr.optInt(1, 230), rgbArr.optInt(2, 0))
                } else {
                    Triple(163, 230, 0)
                }
                val act = u.optJSONObject("activity")
                val gameName = act?.optString("game_name", "")?.takeIf { it.isNotBlank() && it != "null" }
                val spTrack = act?.optString("spotify_track", "")?.takeIf { it.isNotBlank() && it != "null" }
                val spArtist = act?.optString("spotify_artist", "")?.takeIf { it.isNotBlank() && it != "null" }
                val spPlaying = act?.optBoolean("spotify_playing", false) == true
                users.add(
                    KillaUser(
                        id = u.optLong("id", 0L),
                        name = u.optString("name", "User"),
                        voiceChannel = if (u.isNull("voice_channel")) null else u.optLong("voice_channel"),
                        isStreaming = !u.isNull("streaming"),
                        presence = u.optString("presence", "Online"),
                        customStatus = u.optString("custom_status", ""),
                        gameName = gameName,
                        spotifyTrack = if (spPlaying) spTrack else null,
                        spotifyArtist = if (spPlaying) spArtist else null,
                        accentRgb = rgb,
                        avatarB64 = if (u.isNull("avatar_b64")) null else u.optString("avatar_b64", "").takeIf { it.isNotBlank() },
                        avatarCosmetic = u.optString("avatar_cosmetic", "None"),
                    )
                )
            }
        }

        val offline = mutableListOf<KillaOfflineMember>()
        val offArr = root.optJSONArray("offline_members")
        if (offArr != null) {
            for (i in 0 until offArr.length()) {
                val m = offArr.getJSONObject(i)
                val rgbArr = m.optJSONArray("accent_color")
                val rgb = if (rgbArr != null && rgbArr.length() >= 3) {
                    Triple(rgbArr.optInt(0, 120), rgbArr.optInt(1, 130), rgbArr.optInt(2, 140))
                } else {
                    Triple(120, 130, 140)
                }
                offline.add(
                    KillaOfflineMember(
                        name = m.optString("name", "User"),
                        accentRgb = rgb,
                        avatarB64 = if (m.isNull("avatar_b64")) null else m.optString("avatar_b64", "").takeIf { it.isNotBlank() },
                        avatarCosmetic = m.optString("avatar_cosmetic", "None"),
                    )
                )
            }
        }

        val msgMap = mutableMapOf<Long, List<KillaMessage>>()
        val msgsObj = root.optJSONObject("messages_by_channel")
        if (msgsObj != null) {
            val keys = msgsObj.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                val chId = k.toLongOrNull() ?: continue
                val arr = msgsObj.optJSONArray(k) ?: continue
                val list = mutableListOf<KillaMessage>()
                for (i in 0 until arr.length()) {
                    val m = arr.getJSONObject(i)
                    list.add(
                        KillaMessage(
                            id = m.optLong("id", 0L),
                            channelId = m.optLong("channel_id", chId),
                            authorId = m.optLong("author_id", 0L),
                            authorName = m.optString("author_name", "User"),
                            content = m.optString("content", ""),
                            encrypted = m.optBoolean("encrypted", false),
                            timestampUnixMs = m.optLong("timestamp_unix_ms", 0L),
                            edited = m.optBoolean("edited", false),
                        )
                    )
                }
                msgMap[chId] = list
            }
        }

        fun parseCallObj(key: String): KillaCallInfo? {
            if (root.isNull(key)) return null
            val o = root.optJSONObject(key) ?: return null
            return KillaCallInfo(
                callId = o.optLong("call_id", 0L),
                peerUserId = o.optLong("peer_user_id", 0L),
                peerName = o.optString("peer_name", "Friend"),
                channelId = o.optLong("channel_id", 0L),
            )
        }

        val stats = root.optJSONObject("server_stats")
        KillaSnapshot(
            connected = root.optBoolean("connected", false),
            connecting = root.optBoolean("connecting", false),
            statusError = if (root.isNull("status_error")) null else root.optString("status_error"),
            authInfoMsg = if (root.isNull("auth_info_msg")) null else root.optString("auth_info_msg"),
            authStage = root.optString("auth_stage", "signin"),
            authEmail = root.optString("auth_email", ""),
            authUsername = root.optString("auth_username", ""),
            authSessionToken = root.optString("auth_session_token", ""),
            serverName = root.optString("server_name", "Killa Kiwi HQ"),
            serverIconB64 = if (root.isNull("server_icon_b64")) null else root.optString("server_icon_b64", "").takeIf { it.isNotBlank() },
            myUserId = if (root.isNull("my_user_id")) null else root.optLong("my_user_id"),
            rttMs = root.optDouble("rtt_ms", 0.0).toFloat(),
            monthEgressBytes = stats?.optLong("month_egress_bytes", 0L) ?: 0L,
            monthQuotaBytes = stats?.optLong("month_quota_bytes", 10240L * 1024L * 1024L * 1024L)
                ?: (10240L * 1024L * 1024L * 1024L),
            cpuUsagePct = stats?.optDouble("cpu_usage_pct", 0.0)?.toFloat() ?: 0f,
            cpuCores = stats?.optInt("cpu_cores", 1) ?: 1,
            loadAvg1m = stats?.optDouble("load_avg_1m", 0.0)?.toFloat() ?: 0f,
            ramUsedBytes = stats?.optLong("ram_used_bytes", 0L) ?: 0L,
            ramTotalBytes = stats?.optLong("ram_total_bytes", 0L) ?: 0L,
            diskUsedBytes = stats?.optLong("disk_used_bytes", 0L) ?: 0L,
            diskTotalBytes = stats?.optLong("disk_total_bytes", 0L) ?: 0L,
            netRxKbps = stats?.optLong("net_rx_kbps", 0L) ?: 0L,
            netTxKbps = stats?.optLong("net_tx_kbps", 0L) ?: 0L,
            uptimeSecs = stats?.optLong("uptime_secs", 0L) ?: 0L,
            channels = channels,
            users = users,
            offlineMembers = offline,
            messagesByChannel = msgMap,
            incomingCall = parseCallObj("incoming_call"),
            outgoingCall = parseCallObj("outgoing_call"),
            activePrivateCall = parseCallObj("active_private_call"),
            callNotice = if (root.isNull("call_notice")) null else root.optString("call_notice", "").takeIf { it.isNotBlank() },
        )
    } catch (_: Throwable) {
        KillaSnapshot()
    }
}
