use anyhow::{Context, Result};
use chrono::Utc;
use killa_protocol::{
    AttachmentMeta, ChannelId, ChannelInfo, ChannelKind, ChatMessage, MessageId, ReactionSummary,
    SoundboardClipInfo, UserId,
};
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

pub struct Database {
    conn: Mutex<Connection>,
    blobs_dir: PathBuf,
}

impl Database {
    pub fn open(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let blobs_dir = data_dir.join("blobs");
        std::fs::create_dir_all(&blobs_dir)?;
        let db_path = data_dir.join("killa.db");
        let conn = Connection::open(&db_path).with_context(|| format!("open {db_path:?}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;",
        )?;
        let db = Self {
            conn: Mutex::new(conn),
            blobs_dir,
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn blobs_dir(&self) -> &Path {
        &self.blobs_dir
    }

    pub fn blob_path(&self, id: &str) -> PathBuf {
        let safe: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        self.blobs_dir.join(safe)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS channels (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                kind TEXT NOT NULL,
                topic TEXT NOT NULL DEFAULT ''
            );

            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                channel_id INTEGER NOT NULL,
                author_id INTEGER NOT NULL,
                author_name TEXT NOT NULL,
                timestamp_unix_ms INTEGER NOT NULL,
                content TEXT NOT NULL,
                encrypted INTEGER NOT NULL DEFAULT 0,
                reply_to INTEGER,
                attachment_id TEXT,
                attachment_filename TEXT,
                attachment_mime TEXT,
                attachment_size INTEGER,
                edited INTEGER NOT NULL DEFAULT 0
            );

            CREATE INDEX IF NOT EXISTS idx_messages_channel_id ON messages(channel_id, id DESC);

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                content,
                author_name,
                content='messages',
                content_rowid='id'
            );

            CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages WHEN new.encrypted = 0 BEGIN
                INSERT INTO messages_fts(rowid, content, author_name) VALUES (new.id, new.content, new.author_name);
            END;

            CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, content, author_name) VALUES('delete', old.id, old.content, old.author_name);
            END;

            CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, content, author_name) VALUES('delete', old.id, old.content, old.author_name);
                INSERT INTO messages_fts(rowid, content, author_name)
                SELECT new.id, new.content, new.author_name WHERE new.encrypted = 0;
            END;

            CREATE TABLE IF NOT EXISTS reactions (
                message_id INTEGER NOT NULL,
                user_id INTEGER NOT NULL,
                emoji TEXT NOT NULL,
                PRIMARY KEY (message_id, user_id, emoji)
            );

            CREATE TABLE IF NOT EXISTS soundboard_clips (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                uploader_name TEXT NOT NULL,
                duration_ms INTEGER NOT NULL,
                size_bytes INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS monthly_egress (
                month_key TEXT PRIMARY KEY,
                egress_bytes INTEGER NOT NULL DEFAULT 0,
                media_relay_bytes INTEGER NOT NULL DEFAULT 0,
                blob_download_bytes INTEGER NOT NULL DEFAULT 0,
                control_bytes INTEGER NOT NULL DEFAULT 0
            );
            ",
        )?;

        let count: i64 = conn.query_row("SELECT COUNT(*) FROM channels", [], |r| r.get(0))?;
        if count == 0 {
            let seeds = [
                ("general", "Text", "Main squad chat — E2EE supported."),
                ("clips-and-media", "Text", "Drop 30s 120fps .mkv replays & screenshots."),
                ("Killa Lounge", "Voice", "Chill high-bitrate voice (up to 510 kbps)."),
                ("Gaming 120Hz", "Voice", "Low-latency 120fps game streams."),
            ];
            for (name, kind, topic) in seeds {
                conn.execute(
                    "INSERT INTO channels (name, kind, topic) VALUES (?1, ?2, ?3)",
                    params![name, kind, topic],
                )?;
            }
        }
        Ok(())
    }

    pub fn list_channels(&self) -> Result<Vec<ChannelInfo>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT id, name, kind, topic FROM channels ORDER BY id ASC")?;
        let rows = stmt.query_map([], |r| {
            let kind_str: String = r.get(2)?;
            let kind = if kind_str == "Voice" {
                ChannelKind::Voice
            } else {
                ChannelKind::Text
            };
            Ok(ChannelInfo {
                id: r.get::<_, i64>(0)? as ChannelId,
                name: r.get(1)?,
                kind,
                topic: r.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn create_channel(&self, name: &str, kind: ChannelKind, topic: &str) -> Result<ChannelInfo> {
        let conn = self.conn.lock();
        let kind_str = match kind {
            ChannelKind::Text => "Text",
            ChannelKind::Voice => "Voice",
        };
        let clean = name.trim();
        conn.execute(
            "INSERT INTO channels (name, kind, topic) VALUES (?1, ?2, ?3)",
            params![clean, kind_str, topic.trim()],
        )?;
        let id = conn.last_insert_rowid() as ChannelId;
        Ok(ChannelInfo {
            id,
            name: clean.to_string(),
            kind,
            topic: topic.trim().to_string(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_message(
        &self,
        channel_id: ChannelId,
        author_id: UserId,
        author_name: &str,
        content: &str,
        encrypted: bool,
        reply_to: Option<MessageId>,
        attachment: Option<&AttachmentMeta>,
    ) -> Result<ChatMessage> {
        let conn = self.conn.lock();
        let now_ms = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO messages (
                channel_id, author_id, author_name, timestamp_unix_ms,
                content, encrypted, reply_to,
                attachment_id, attachment_filename, attachment_mime, attachment_size, edited
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0)",
            params![
                channel_id as i64,
                author_id as i64,
                author_name,
                now_ms,
                content,
                encrypted as i64,
                reply_to.map(|v| v as i64),
                attachment.map(|a| a.id.as_str()),
                attachment.map(|a| a.filename.as_str()),
                attachment.map(|a| a.mime_type.as_str()),
                attachment.map(|a| a.size_bytes as i64),
            ],
        )?;
        let id = conn.last_insert_rowid() as MessageId;
        Ok(ChatMessage {
            id,
            channel_id,
            author_id,
            author_name: author_name.to_string(),
            timestamp_unix_ms: now_ms,
            content: content.to_string(),
            encrypted,
            reply_to,
            attachment: attachment.cloned(),
            edited: false,
            reactions: Vec::new(),
        })
    }

    pub fn edit_message(
        &self,
        message_id: MessageId,
        author_id: UserId,
        content: &str,
        encrypted: bool,
    ) -> Result<Option<ChannelId>> {
        let conn = self.conn.lock();
        let ch: Option<i64> = conn
            .query_row(
                "SELECT channel_id FROM messages WHERE id = ?1 AND author_id = ?2",
                params![message_id as i64, author_id as i64],
                |r| r.get(0),
            )
            .ok();
        if let Some(channel_id) = ch {
            conn.execute(
                "UPDATE messages SET content = ?1, encrypted = ?2, edited = 1 WHERE id = ?3",
                params![content, encrypted as i64, message_id as i64],
            )?;
            Ok(Some(channel_id as ChannelId))
        } else {
            Ok(None)
        }
    }

    pub fn delete_message(&self, message_id: MessageId, author_id: UserId) -> Result<Option<ChannelId>> {
        let conn = self.conn.lock();
        let ch: Option<i64> = conn
            .query_row(
                "SELECT channel_id FROM messages WHERE id = ?1 AND author_id = ?2",
                params![message_id as i64, author_id as i64],
                |r| r.get(0),
            )
            .ok();
        if let Some(channel_id) = ch {
            conn.execute("DELETE FROM reactions WHERE message_id = ?1", params![message_id as i64])?;
            conn.execute("DELETE FROM messages WHERE id = ?1", params![message_id as i64])?;
            Ok(Some(channel_id as ChannelId))
        } else {
            Ok(None)
        }
    }

    pub fn toggle_reaction(
        &self,
        message_id: MessageId,
        user_id: UserId,
        emoji: &str,
    ) -> Result<Option<(ChannelId, Vec<ReactionSummary>)>> {
        let conn = self.conn.lock();
        let ch: Option<i64> = conn
            .query_row(
                "SELECT channel_id FROM messages WHERE id = ?1",
                params![message_id as i64],
                |r| r.get(0),
            )
            .ok();
        let Some(channel_id) = ch else {
            return Ok(None);
        };
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM reactions WHERE message_id = ?1 AND user_id = ?2 AND emoji = ?3",
            params![message_id as i64, user_id as i64, emoji],
            |r| r.get(0),
        )?;
        if exists > 0 {
            conn.execute(
                "DELETE FROM reactions WHERE message_id = ?1 AND user_id = ?2 AND emoji = ?3",
                params![message_id as i64, user_id as i64, emoji],
            )?;
        } else {
            conn.execute(
                "INSERT INTO reactions (message_id, user_id, emoji) VALUES (?1, ?2, ?3)",
                params![message_id as i64, user_id as i64, emoji],
            )?;
        }
        let reactions = Self::query_reactions_locked(&conn, message_id)?;
        Ok(Some((channel_id as ChannelId, reactions)))
    }

    fn query_reactions_locked(conn: &Connection, message_id: MessageId) -> Result<Vec<ReactionSummary>> {
        let mut stmt = conn.prepare(
            "SELECT emoji, user_id FROM reactions WHERE message_id = ?1 ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map(params![message_id as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as UserId))
        })?;
        let mut grouped: Vec<ReactionSummary> = Vec::new();
        for row in rows {
            let (emoji, uid) = row?;
            if let Some(entry) = grouped.iter_mut().find(|g| g.emoji == emoji) {
                entry.users.push(uid);
            } else {
                grouped.push(ReactionSummary {
                    emoji,
                    users: vec![uid],
                });
            }
        }
        Ok(grouped)
    }

    pub fn fetch_history(
        &self,
        channel_id: ChannelId,
        before_id: Option<MessageId>,
        limit: u32,
    ) -> Result<Vec<ChatMessage>> {
        let conn = self.conn.lock();
        let lim = limit.clamp(1, 200) as i64;
        let sql = if before_id.is_some() {
            "SELECT id, channel_id, author_id, author_name, timestamp_unix_ms, content, encrypted,
                    reply_to, attachment_id, attachment_filename, attachment_mime, attachment_size, edited
             FROM messages WHERE channel_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3"
        } else {
            "SELECT id, channel_id, author_id, author_name, timestamp_unix_ms, content, encrypted,
                    reply_to, attachment_id, attachment_filename, attachment_mime, attachment_size, edited
             FROM messages WHERE channel_id = ?1 ORDER BY id DESC LIMIT ?2"
        };
        let mut stmt = conn.prepare(sql)?;
        let mapper = |r: &rusqlite::Row<'_>| {
            let att_id: Option<String> = r.get(8)?;
            let attachment = att_id.map(|id| AttachmentMeta {
                id,
                filename: r.get::<_, Option<String>>(9).ok().flatten().unwrap_or_default(),
                mime_type: r.get::<_, Option<String>>(10).ok().flatten().unwrap_or_default(),
                size_bytes: r.get::<_, Option<i64>>(11).ok().flatten().unwrap_or(0) as u64,
            });
            Ok(ChatMessage {
                id: r.get::<_, i64>(0)? as MessageId,
                channel_id: r.get::<_, i64>(1)? as ChannelId,
                author_id: r.get::<_, i64>(2)? as UserId,
                author_name: r.get(3)?,
                timestamp_unix_ms: r.get(4)?,
                content: r.get(5)?,
                encrypted: r.get::<_, i64>(6)? != 0,
                reply_to: r.get::<_, Option<i64>>(7)?.map(|v| v as MessageId),
                attachment,
                edited: r.get::<_, i64>(12)? != 0,
                reactions: Vec::new(),
            })
        };

        let mut msgs: Vec<ChatMessage> = if let Some(bid) = before_id {
            stmt.query_map(params![channel_id as i64, bid as i64, lim], mapper)?
                .collect::<std::result::Result<Vec<_>, _>>()?
        } else {
            stmt.query_map(params![channel_id as i64, lim], mapper)?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        msgs.reverse();
        for m in &mut msgs {
            m.reactions = Self::query_reactions_locked(&conn, m.id)?;
        }
        Ok(msgs)
    }

    pub fn search_messages(&self, channel_id: Option<ChannelId>, query: &str) -> Result<Vec<ChatMessage>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock();
        // Quote tokens safely for FTS5 prefix matching.
        let fts_query = q
            .split_whitespace()
            .map(|t| format!("\"{}\"*", t.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" ");

        let mapper = |r: &rusqlite::Row<'_>| {
            let att_id: Option<String> = r.get(8)?;
            let attachment = att_id.map(|id| AttachmentMeta {
                id,
                filename: r.get::<_, Option<String>>(9).ok().flatten().unwrap_or_default(),
                mime_type: r.get::<_, Option<String>>(10).ok().flatten().unwrap_or_default(),
                size_bytes: r.get::<_, Option<i64>>(11).ok().flatten().unwrap_or(0) as u64,
            });
            Ok(ChatMessage {
                id: r.get::<_, i64>(0)? as MessageId,
                channel_id: r.get::<_, i64>(1)? as ChannelId,
                author_id: r.get::<_, i64>(2)? as UserId,
                author_name: r.get(3)?,
                timestamp_unix_ms: r.get(4)?,
                content: r.get(5)?,
                encrypted: r.get::<_, i64>(6)? != 0,
                reply_to: r.get::<_, Option<i64>>(7)?.map(|v| v as MessageId),
                attachment,
                edited: r.get::<_, i64>(12)? != 0,
                reactions: Vec::new(),
            })
        };

        let mut msgs = if let Some(cid) = channel_id {
            let mut stmt = conn.prepare(
                "SELECT m.id, m.channel_id, m.author_id, m.author_name, m.timestamp_unix_ms,
                        m.content, m.encrypted, m.reply_to, m.attachment_id,
                        m.attachment_filename, m.attachment_mime, m.attachment_size, m.edited
                 FROM messages_fts f
                 JOIN messages m ON m.id = f.rowid
                 WHERE messages_fts MATCH ?1 AND m.channel_id = ?2
                 ORDER BY m.id DESC LIMIT 50",
            )?;
            let rows = stmt
                .query_map(params![fts_query, cid as i64], mapper)?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows
        } else {
            let mut stmt = conn.prepare(
                "SELECT m.id, m.channel_id, m.author_id, m.author_name, m.timestamp_unix_ms,
                        m.content, m.encrypted, m.reply_to, m.attachment_id,
                        m.attachment_filename, m.attachment_mime, m.attachment_size, m.edited
                 FROM messages_fts f
                 JOIN messages m ON m.id = f.rowid
                 WHERE messages_fts MATCH ?1
                 ORDER BY m.id DESC LIMIT 50",
            )?;
            let rows = stmt
                .query_map(params![fts_query], mapper)?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows
        };
        msgs.reverse();
        Ok(msgs)
    }

    pub fn add_soundboard_clip(&self, clip: &SoundboardClipInfo) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO soundboard_clips (id, name, uploader_name, duration_ms, size_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![clip.id, clip.name, clip.uploader_name, clip.duration_ms, clip.size_bytes as i64],
        )?;
        Ok(())
    }

    pub fn list_soundboard_clips(&self) -> Result<Vec<SoundboardClipInfo>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, uploader_name, duration_ms, size_bytes FROM soundboard_clips ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SoundboardClipInfo {
                id: r.get(0)?,
                name: r.get(1)?,
                uploader_name: r.get(2)?,
                duration_ms: r.get(3)?,
                size_bytes: r.get::<_, i64>(4)? as u64,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn load_month_egress(&self, month_key: &str) -> Result<MonthlyEgressRow> {
        let conn = self.conn.lock();
        let row = conn.query_row(
            "SELECT month_key, egress_bytes, media_relay_bytes, blob_download_bytes, control_bytes
             FROM monthly_egress WHERE month_key = ?1",
            params![month_key],
            |r| {
                Ok(MonthlyEgressRow {
                    month_key: r.get(0)?,
                    egress_bytes: r.get::<_, i64>(1)?.max(0) as u64,
                    media_relay_bytes: r.get::<_, i64>(2)?.max(0) as u64,
                    blob_download_bytes: r.get::<_, i64>(3)?.max(0) as u64,
                    control_bytes: r.get::<_, i64>(4)?.max(0) as u64,
                })
            },
        );
        match row {
            Ok(r) => Ok(r),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(MonthlyEgressRow {
                month_key: month_key.to_string(),
                egress_bytes: 0,
                media_relay_bytes: 0,
                blob_download_bytes: 0,
                control_bytes: 0,
            }),
            Err(e) => Err(e.into()),
        }
    }

    pub fn add_month_egress(
        &self,
        month_key: &str,
        total: u64,
        media: u64,
        blob: u64,
        ctrl: u64,
    ) -> Result<MonthlyEgressRow> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO monthly_egress (month_key, egress_bytes, media_relay_bytes, blob_download_bytes, control_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(month_key) DO UPDATE SET
               egress_bytes = egress_bytes + excluded.egress_bytes,
               media_relay_bytes = media_relay_bytes + excluded.media_relay_bytes,
               blob_download_bytes = blob_download_bytes + excluded.blob_download_bytes,
               control_bytes = control_bytes + excluded.control_bytes",
            params![
                month_key,
                total as i64,
                media as i64,
                blob as i64,
                ctrl as i64
            ],
        )?;
        let r = conn.query_row(
            "SELECT month_key, egress_bytes, media_relay_bytes, blob_download_bytes, control_bytes
             FROM monthly_egress WHERE month_key = ?1",
            params![month_key],
            |row| {
                Ok(MonthlyEgressRow {
                    month_key: row.get(0)?,
                    egress_bytes: row.get::<_, i64>(1)?.max(0) as u64,
                    media_relay_bytes: row.get::<_, i64>(2)?.max(0) as u64,
                    blob_download_bytes: row.get::<_, i64>(3)?.max(0) as u64,
                    control_bytes: row.get::<_, i64>(4)?.max(0) as u64,
                })
            },
        )?;
        Ok(r)
    }
}

#[derive(Debug, Clone)]
pub struct MonthlyEgressRow {
    pub month_key: String,
    pub egress_bytes: u64,
    pub media_relay_bytes: u64,
    pub blob_download_bytes: u64,
    pub control_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_wal_and_fts5_search() {
        let tmp = std::env::temp_dir().join(format!("killa_db_test_{}", uuid::Uuid::new_v4()));
        let db = Database::open(&tmp).unwrap();
        let chans = db.list_channels().unwrap();
        assert!(chans.len() >= 4);
        let msg = db
            .insert_message(chans[0].id, 1, "matei", "testing 120fps hevc nvenc stream!", false, None, None)
            .unwrap();
        db.insert_message(chans[0].id, 2, "alex", "encrypted_blob_xyz", true, None, None)
            .unwrap();
        let found = db.search_messages(None, "nvenc").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, msg.id);
        // Encrypted messages must NOT leak into FTS5.
        assert!(db.search_messages(None, "encrypted_blob").unwrap().is_empty());
        let (cid, rx) = db.toggle_reaction(msg.id, 1, "🥝").unwrap().unwrap();
        assert_eq!(cid, chans[0].id);
        assert_eq!(rx[0].users, vec![1]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn monthly_egress_persists_and_accumulates() {
        let tmp = std::env::temp_dir().join(format!("killa_egress_test_{}", uuid::Uuid::new_v4()));
        {
            let db = Database::open(&tmp).unwrap();
            let row = db.add_month_egress("2026-12", 1_500, 1_000, 400, 100).unwrap();
            assert_eq!(row.egress_bytes, 1_500);
            assert_eq!(row.media_relay_bytes, 1_000);
            assert_eq!(row.blob_download_bytes, 400);
            assert_eq!(row.control_bytes, 100);
            db.add_month_egress("2026-12", 500, 200, 200, 100).unwrap();
        }
        // Reopen DB to prove persistence across server restarts.
        let db2 = Database::open(&tmp).unwrap();
        let loaded = db2.load_month_egress("2026-12").unwrap();
        assert_eq!(loaded.egress_bytes, 2_000);
        assert_eq!(loaded.media_relay_bytes, 1_200);
        assert_eq!(loaded.blob_download_bytes, 600);
        assert_eq!(loaded.control_bytes, 200);
        let empty = db2.load_month_egress("2027-01").unwrap();
        assert_eq!(empty.egress_bytes, 0);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
