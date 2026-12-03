//! Clip index in SQLite. The video files themselves live in the clip folder;
//! the database only holds metadata so the gallery loads without scanning the
//! file system.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::config;
use crate::model::{Clip, ClipEdit, ClipOriginal, Trashed};

pub struct Library {
    conn: Connection,
}

/// Set when Quit or an update restart begins: the start-up passes over the
/// library stop after the clip they are on.
pub static STOP_PASSES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Is a start-up pass still working through the library?
pub static PASSES_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn passes_stopped() -> bool {
    STOP_PASSES.load(std::sync::atomic::Ordering::SeqCst)
}

/// Run `work` on the library for as long as it takes and not a moment longer.
/// `None` when there is no library. The start-up passes do their file work
/// outside of this, so the lock is never held across a disk that may be asleep.
pub fn with_library<R>(
    library: &parking_lot::Mutex<Option<Library>>,
    work: impl FnOnce(&Library) -> R,
) -> Option<R> {
    library.lock().as_ref().map(work)
}

/// One clip's row as it is now — the list a pass started from may be minutes
/// old by the time a slow disk gets to this clip.
pub fn fresh(library: &parking_lot::Mutex<Option<Library>>, id: &str) -> Option<Clip> {
    with_library(library, |library| library.get(id))
        .and_then(Result::ok)
        .flatten()
}

impl Library {
    pub fn open() -> rusqlite::Result<Self> {
        let dir = config::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let conn = Connection::open(dir.join("clips.db"))?;
        let library = Self { conn };
        library.migrate()?;
        Ok(library)
    }

    #[cfg(test)]
    pub fn in_memory() -> rusqlite::Result<Self> {
        let library = Self {
            conn: Connection::open_in_memory()?,
        };
        library.migrate()?;
        Ok(library)
    }

    fn migrate(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS clips (
                 id          TEXT PRIMARY KEY,
                 path        TEXT NOT NULL UNIQUE,
                 created_at  INTEGER NOT NULL,
                 duration_ms INTEGER NOT NULL,
                 game        TEXT,
                 width       INTEGER NOT NULL,
                 height      INTEGER NOT NULL,
                 size_bytes  INTEGER NOT NULL,
                 thumb_path  TEXT
             );
             CREATE INDEX IF NOT EXISTS clips_created_at ON clips (created_at DESC);
             CREATE TABLE IF NOT EXISTS tags (
                 clip_id TEXT NOT NULL REFERENCES clips(id) ON DELETE CASCADE,
                 tag     TEXT NOT NULL,
                 PRIMARY KEY (clip_id, tag)
             );
             -- Recently deleted (`trash.rs`): the whole clip as JSON, tags
             -- included, so it is out of every query on `clips`.
             CREATE TABLE IF NOT EXISTS trash (
                 id         TEXT PRIMARY KEY,
                 clip       TEXT NOT NULL,
                 deleted_at INTEGER NOT NULL,
                 from_path  TEXT NOT NULL
             );",
        )?;
        // Added later on: an existing database should keep its clips, hence
        // appended instead of a fresh table.
        self.add_column("title", "TEXT")?;
        self.add_column("description", "TEXT")?;
        // Trim and track mix as JSON — a schema of its own for that would only
        // have columns that change again with the editor.
        self.add_column("edit", "TEXT")?;
        // Where the delivered excerpt sits inside the original, as long as the
        // untouched recording is still in the originals store.
        self.add_column("original", "TEXT")?;
        // The heart in the gallery.
        self.add_column("favorite", "INTEGER NOT NULL DEFAULT 0")?;
        // A still instead of a recording. Everything already in the database is
        // a clip, so the default answers the question for them.
        self.add_column("screenshot", "INTEGER NOT NULL DEFAULT 0")?;
        // Started and stopped by hand. Likewise: whatever is already there was
        // cut out of the buffer.
        self.add_column("recording", "INTEGER NOT NULL DEFAULT 0")?;
        // The cam over the clip, its own column: three places rebuild `edit`
        // from scratch and could drop it by accident.
        self.add_column("facecam", "TEXT")?;
        // When a clip came back from Recently deleted (Unix ms). The clean-up
        // by age counts from here rather than from `created_at`, or a restored
        // old clip would go straight back (`cleanup.rs`). Not part of `Clip`:
        // nothing else needs it.
        self.add_column("kept_since", "INTEGER")?;
        // The markers inside the clip, ms as a JSON array (`Clip::markers`).
        self.add_column("markers", "TEXT")?;
        // A clip from a friend not opened yet (`Clip::unseen`). Whatever is
        // there already counts as seen — the Inbox starts empty.
        self.add_column("unseen", "INTEGER NOT NULL DEFAULT 0")?;
        // Reactions (`reactions.rs`): where a clip from a friend came from
        // and one's own reaction to it, and the friends' reactions to one's
        // own — JSON, none for every clip from before.
        self.add_column("received", "TEXT")?;
        self.add_column("reactions", "TEXT")?;
        // Which clip each offer sent, so a reaction naming the offer finds
        // it after a restart. Rows of clips gone for good go at the start;
        // one in Recently deleted may come back.
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sent (
                 offer     TEXT PRIMARY KEY,
                 clip_id   TEXT NOT NULL,
                 friend_id TEXT NOT NULL,
                 at        INTEGER NOT NULL
             );
             DELETE FROM sent WHERE clip_id NOT IN (SELECT id FROM clips)
                 AND clip_id NOT IN (SELECT id FROM trash);",
        )?;
        Ok(())
    }

    /// Add a column if it is missing. `ALTER TABLE … ADD COLUMN` has no
    /// `IF NOT EXISTS`, hence the look into `pragma_table_info`.
    fn add_column(&self, name: &str, decl: &str) -> rusqlite::Result<()> {
        let exists: bool = self
            .conn
            .prepare("SELECT 1 FROM pragma_table_info('clips') WHERE name = ?1")?
            .exists(params![name])?;
        if !exists {
            self.conn
                .execute_batch(&format!("ALTER TABLE clips ADD COLUMN {name} {decl}"))?;
        }
        Ok(())
    }

    pub fn insert(&self, clip: &Clip) -> rusqlite::Result<()> {
        // `OR REPLACE` deletes the old row before writing the new one, and the
        // bundled SQLite runs with foreign keys on — the delete cascades into
        // `tags`. So whatever the clip carried is taken out first and put back
        // afterwards, in one transaction.
        let tx = self.conn.unchecked_transaction()?;
        let kept: Vec<String> = tx
            .prepare("SELECT tag FROM tags WHERE clip_id = ?1")?
            .query_map(params![clip.id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // A column `Clip` does not carry would go with the old row too.
        let kept_since: Option<i64> = tx
            .query_row(
                "SELECT kept_since FROM clips WHERE id = ?1",
                params![clip.id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        put_row(&tx, "INSERT OR REPLACE", clip)?;
        for tag in kept {
            tx.execute(
                "INSERT OR IGNORE INTO tags (clip_id, tag) VALUES (?1, ?2)",
                params![clip.id, tag],
            )?;
        }
        if kept_since.is_some() {
            tx.execute(
                "UPDATE clips SET kept_since = ?2 WHERE id = ?1",
                params![clip.id, kept_since],
            )?;
        }
        tx.commit()
    }

    /// The clips that came back from Recently deleted, and when (Unix ms).
    pub fn kept_since(&self) -> rusqlite::Result<std::collections::HashMap<String, i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, kept_since FROM clips WHERE kept_since IS NOT NULL")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    /// Every clip's id, and nothing else — for telling a store that belongs
    /// to a clip from one a save left behind (`sweep.rs`). The clips in
    /// Recently deleted count too: their stores wait for a restore.
    pub fn ids(&self) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM clips UNION SELECT id FROM trash")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect()
    }

    pub fn list(&self) -> rusqlite::Result<Vec<Clip>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{CLIP_COLUMNS} ORDER BY created_at DESC"))?;
        let rows = stmt.query_map([], row_to_clip)?;
        let mut clips = rows.collect::<rusqlite::Result<Vec<Clip>>>()?;

        // One query for all of them rather than one per clip: the gallery asks
        // for the whole list at once, and there are hundreds.
        let mut tags: std::collections::HashMap<String, Vec<String>> = Default::default();
        let mut stmt = self.conn.prepare("SELECT clip_id, tag FROM tags")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?;
        for row in rows {
            let (id, tag) = row?;
            tags.entry(id).or_default().push(tag);
        }
        for clip in &mut clips {
            if let Some(mut own) = tags.remove(&clip.id) {
                own.sort_by_key(|tag| tag.to_lowercase());
                clip.tags = own;
            }
        }
        Ok(clips)
    }

    /// One clip by id: its row and its tags, nothing else. Same result as the
    /// entry `list` returns for it.
    pub fn get(&self, id: &str) -> rusqlite::Result<Option<Clip>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{CLIP_COLUMNS} WHERE id = ?1"))?;
        let Some(mut clip) = stmt.query_row([id], row_to_clip).optional()? else {
            return Ok(None);
        };
        let mut stmt = self
            .conn
            .prepare("SELECT tag FROM tags WHERE clip_id = ?1")?;
        let mut own = stmt
            .query_map([id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        own.sort_by_key(|tag| tag.to_lowercase());
        clip.tags = own;
        Ok(Some(clip))
    }

    /// Change name, description and game. Empty fields arrive as `None` and
    /// clear the entry again.
    pub fn update_meta(
        &self,
        id: &str,
        title: Option<&str>,
        description: Option<&str>,
        game: Option<&str>,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET title = ?2, description = ?3, game = ?4 WHERE id = ?1",
            params![id, title, description, game],
        )?;
        Ok(())
    }

    /// Change only the game, leaving title and description alone.
    ///
    /// `update_meta` writes all three at once, which a normalisation pass must
    /// not do: it would have to carry title and description along just to put
    /// them back unchanged.
    pub fn set_game(&self, id: &str, game: Option<&str>) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET game = ?2 WHERE id = ?1",
            params![id, game],
        )?;
        Ok(())
    }

    /// Take `game` off every clip that has exactly that game, in one
    /// transaction. Returns those clips as they are now.
    pub fn clear_game(&self, game: &str) -> rusqlite::Result<Vec<Clip>> {
        let tx = self.conn.unchecked_transaction()?;
        let ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM clips WHERE game = ?1")?;
            let rows = stmt.query_map(params![game], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        tx.execute(
            "UPDATE clips SET game = NULL WHERE game = ?1",
            params![game],
        )?;
        tx.commit()?;
        Ok(self
            .list()?
            .into_iter()
            .filter(|c| ids.contains(&c.id))
            .collect())
    }

    /// Replace a clip's tags with these. Cleaned up first (`clean_tags`), so
    /// whatever the page sends, the table holds each label once.
    pub fn set_tags(&self, id: &str, tags: &[String]) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM tags WHERE clip_id = ?1", params![id])?;
        for tag in clean_tags(tags) {
            tx.execute(
                "INSERT INTO tags (clip_id, tag) VALUES (?1, ?2)",
                params![id, tag],
            )?;
        }
        tx.commit()
    }

    /// Marks clips as opened: they leave the Inbox. Returns how many were
    /// unseen until now.
    pub fn mark_seen(&self, ids: &[String]) -> rusqlite::Result<usize> {
        let mut changed = 0;
        for id in ids {
            changed += self.conn.execute(
                "UPDATE clips SET unseen = 0 WHERE id = ?1 AND unseen = 1",
                params![id],
            )?;
        }
        Ok(changed)
    }

    /// Where a clip from a friend came from, with one's own reaction.
    pub fn set_received(
        &self,
        id: &str,
        received: Option<&crate::model::Received>,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET received = ?2 WHERE id = ?1",
            params![id, encode_json(received)],
        )?;
        Ok(())
    }

    /// The friends' reactions to one's own clip.
    pub fn set_reactions(
        &self,
        id: &str,
        reactions: &[crate::model::Reaction],
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET reactions = ?2 WHERE id = ?1",
            params![id, encode_reactions(reactions)],
        )?;
        Ok(())
    }

    /// An offer of `clip_id` went to `friend_id`.
    pub fn note_sent(
        &self,
        offer: &str,
        clip_id: &str,
        friend_id: &str,
        at: i64,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sent (offer, clip_id, friend_id, at) VALUES (?1, ?2, ?3, ?4)",
            params![offer, clip_id, friend_id, at],
        )?;
        Ok(())
    }

    /// The clip an offer to `friend_id` sent — only theirs: an offer id from
    /// someone else names nothing.
    pub fn sent_clip(&self, offer: &str, friend_id: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT clip_id FROM sent WHERE offer = ?1 AND friend_id = ?2",
                params![offer, friend_id],
                |row| row.get(0),
            )
            .optional()
    }

    /// Set or take away the heart.
    pub fn set_favorite(&self, id: &str, favorite: bool) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET favorite = ?2 WHERE id = ?1",
            params![id, favorite],
        )?;
        Ok(())
    }

    /// Record the file path — after a move into a different folder.
    pub fn set_path(&self, id: &str, path: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET path = ?2 WHERE id = ?1",
            params![id, path],
        )?;
        Ok(())
    }

    /// Record the thumbnail. `None` means there is none any more — the gallery
    /// then shows its gradient instead of a dead path.
    pub fn set_thumb(&self, id: &str, thumb_path: Option<&str>) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET thumb_path = ?2 WHERE id = ?1",
            params![id, thumb_path],
        )?;
        Ok(())
    }

    /// Store trim and track mix. `None` clears them again — the clip then
    /// counts as untouched.
    pub fn set_edit(&self, id: &str, edit: Option<&ClipEdit>) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET edit = ?2 WHERE id = ?1",
            params![id, encode_edit(edit)],
        )?;
        Ok(())
    }

    /// Record length and size. Needed as soon as the file has been rewritten —
    /// otherwise the gallery would still show the previous values, and after a
    /// trim the displayed duration would simply be wrong.
    pub fn set_file_state(
        &self,
        id: &str,
        duration_ms: u64,
        size_bytes: u64,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET duration_ms = ?2, size_bytes = ?3 WHERE id = ?1",
            params![id, duration_ms as i64, size_bytes as i64],
        )?;
        Ok(())
    }

    /// Record edges and size. The counterpart to `set_file_state` for a still:
    /// it has no length, but cropping changes exactly what a recording never
    /// does — how big the picture is.
    pub fn set_picture(
        &self,
        id: &str,
        width: u32,
        height: u32,
        size_bytes: u64,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET width = ?2, height = ?3, size_bytes = ?4 WHERE id = ?1",
            params![id, width, height, size_bytes as i64],
        )?;
        Ok(())
    }

    /// The clip's cam; `None` takes it off the row.
    pub fn set_facecam(
        &self,
        id: &str,
        facecam: Option<&crate::model::ClipFacecam>,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET facecam = ?2 WHERE id = ?1",
            params![id, encode_facecam(facecam)],
        )?;
        Ok(())
    }

    /// Note the originals store. `None` means there is no original any more;
    /// the clip is (again, or still) the whole recording.
    pub fn set_original(&self, id: &str, original: Option<&ClipOriginal>) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE clips SET original = ?2 WHERE id = ?1",
            params![id, encode_original(original)],
        )?;
        Ok(())
    }

    /// Removes the record and its tags. The files are the caller's: a file
    /// that cannot be deleted must keep its record (see `remove_file_patiently`).
    pub fn delete(&self, id: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM clips WHERE id = ?1", params![id])?;
        // The cascade on `tags` takes these along already — the bundled SQLite
        // has foreign keys on by default. Said once more by hand, so the tags
        // do not hang on a compile flag of someone else's crate.
        self.conn
            .execute("DELETE FROM tags WHERE clip_id = ?1", params![id])?;
        Ok(())
    }

    /// Moves a clip into Recently deleted: the whole clip, tags and all, into
    /// `trash`, and its row and tags out of `clips`. `clip.path` is where the
    /// file lies now, `from_path` where it lay before.
    pub fn trash(&self, clip: &Clip, from_path: &str, deleted_at: i64) -> rusqlite::Result<()> {
        let json = serde_json::to_string(clip)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO trash (id, clip, deleted_at, from_path) VALUES (?1, ?2, ?3, ?4)",
            params![clip.id, json, deleted_at, from_path],
        )?;
        tx.execute("DELETE FROM clips WHERE id = ?1", params![clip.id])?;
        tx.execute("DELETE FROM tags WHERE clip_id = ?1", params![clip.id])?;
        tx.commit()
    }

    /// Everything in Recently deleted, the latest deletion first.
    pub fn trashed(&self) -> rusqlite::Result<Vec<Trashed>> {
        let mut stmt = self
            .conn
            .prepare("SELECT clip, deleted_at, from_path FROM trash ORDER BY deleted_at DESC")?;
        let rows = stmt.query_map([], row_to_trashed)?;
        rows.collect()
    }

    pub fn trashed_one(&self, id: &str) -> rusqlite::Result<Option<Trashed>> {
        self.conn
            .query_row(
                "SELECT clip, deleted_at, from_path FROM trash WHERE id = ?1",
                params![id],
                row_to_trashed,
            )
            .optional()
    }

    /// Takes a clip out of Recently deleted and back into the library, tags
    /// and all, its file now at `path`. `None` when it is not in there.
    pub fn restore(&self, id: &str, path: &str) -> rusqlite::Result<Option<Clip>> {
        self.restore_at(id, path, crate::trash::now_ms())
    }

    /// [`Self::restore`] at `now` (Unix ms), which the clean-up by age then
    /// counts from.
    pub fn restore_at(&self, id: &str, path: &str, now: i64) -> rusqlite::Result<Option<Clip>> {
        let Some(trashed) = self.trashed_one(id)? else {
            return Ok(None);
        };
        let mut clip = trashed.clip;
        clip.path = path.to_owned();
        let tx = self.conn.unchecked_transaction()?;
        put_row(&tx, "INSERT", &clip)?;
        for tag in &clip.tags {
            tx.execute(
                "INSERT OR IGNORE INTO tags (clip_id, tag) VALUES (?1, ?2)",
                params![clip.id, tag],
            )?;
        }
        tx.execute(
            "UPDATE clips SET kept_since = ?2 WHERE id = ?1",
            params![clip.id, now],
        )?;
        tx.execute("DELETE FROM trash WHERE id = ?1", params![id])?;
        tx.commit()?;
        self.get(id)
    }

    /// Drops a clip from Recently deleted. Its files are the caller's.
    pub fn forget(&self, id: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM trash WHERE id = ?1", params![id])?;
        Ok(())
    }
}

/// The longest a tag may be. It stands as a chip in the gallery's filter row,
/// and a sentence there pushes every game out of sight.
const TAG_MAX_CHARS: usize = 32;

/// Tags as the table keeps them: trimmed, inner whitespace collapsed, a leading
/// `#` dropped (people type it out of habit, the chip draws its own), cut to
/// [`TAG_MAX_CHARS`], and each once regardless of case — the first spelling wins.
/// The tag a clip gets for a friend who was in it.
pub fn friend_tag(name: &str) -> String {
    format!("with {name}")
}

/// The tag a received clip gets for the friend who sent it.
pub fn from_tag(name: &str) -> String {
    format!("from {name}")
}

/// A tag made by `friend_tag` or `from_tag`. A hand-made "with …" or "from …"
/// counts too — better one tag too few on a public page than a friend's name
/// too many.
pub fn is_friend_tag(tag: &str) -> bool {
    // Any case: `clean_tags` keeps the first spelling of a tag, so a friend
    // tag can live on as a hand-typed "With Luca".
    tag.get(..5).is_some_and(|start| {
        start.eq_ignore_ascii_case("with ") || start.eq_ignore_ascii_case("from ")
    })
}

pub fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in tags {
        let joined = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let bare = joined.trim_start_matches('#').trim();
        let tag: String = bare.chars().take(TAG_MAX_CHARS).collect();
        let tag = tag.trim_end().to_string();
        if tag.is_empty() || !seen.insert(tag.to_lowercase()) {
            continue;
        }
        out.push(tag);
    }
    out.sort_by_key(|tag| tag.to_lowercase());
    out
}

/// The editor state as JSON. If serializing fails, a missing trim is better
/// than a clip that can no longer be saved.
fn encode_edit(edit: Option<&ClipEdit>) -> Option<String> {
    edit.and_then(|value| serde_json::to_string(value).ok())
}

/// Unreadable JSON (from an older version, say) is discarded rather than
/// letting the whole gallery fail.
fn decode_edit(raw: Option<String>) -> Option<ClipEdit> {
    let raw = raw?;
    match serde_json::from_str(&raw) {
        Ok(edit) => Some(edit),
        Err(err) => {
            log::warn!("editor state unreadable ({err}) — discarding it");
            None
        }
    }
}

fn encode_facecam(facecam: Option<&crate::model::ClipFacecam>) -> Option<String> {
    facecam.and_then(|value| serde_json::to_string(value).ok())
}

/// An unreadable entry costs the clip its cam data, never the gallery.
fn decode_facecam(raw: Option<String>) -> Option<crate::model::ClipFacecam> {
    match serde_json::from_str(&raw?) {
        Ok(facecam) => Some(facecam),
        Err(err) => {
            log::warn!("facecam entry unreadable ({err}) — discarding it");
            None
        }
    }
}

/// The originals store as JSON.
fn encode_original(original: Option<&ClipOriginal>) -> Option<String> {
    original.and_then(|value| serde_json::to_string(value).ok())
}

/// Unreadable JSON is discarded. The clip then counts as untrimmed — the file
/// alongside it is found again by [`crate::edit::repair`] on the next start.
fn decode_original(raw: Option<String>) -> Option<ClipOriginal> {
    let raw = raw?;
    match serde_json::from_str(&raw) {
        Ok(original) => Some(original),
        Err(err) => {
            log::warn!("originals store unreadable ({err}) — discarding it");
            None
        }
    }
}

/// Deletes a file, trying again for a while when something holds it (a player,
/// a scanner). A file that is not there counts as gone.
pub fn remove_file_patiently(path: &Path, attempts: u32) -> std::io::Result<()> {
    let mut last = None;
    for attempt in 0..attempts.max(1) {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                last = Some(err);
                if attempt + 1 < attempts {
                    std::thread::sleep(std::time::Duration::from_millis(50 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(last.expect("at least one attempt ran"))
}

const CLIP_COLUMNS: &str = "SELECT id, path, created_at, duration_ms, game, width, height,
    size_bytes, thumb_path, title, description, edit, original, favorite, screenshot, recording,
    facecam, markers, unseen, received, reactions FROM clips";

/// One `CLIP_COLUMNS` row as a clip, tags left empty. Shared by `list` and
/// `get`, so the two cannot drift apart. It costs a file check per row
/// (`original_available`): a new flag that has to ask the disk must not be
/// added here for every row of `list` — look it up on demand instead.
/// Writes a clip's row (not its tags). `verb` is `INSERT` or `INSERT OR
/// REPLACE` — a restore must not replace anything that took the path meanwhile.
fn put_row(conn: &Connection, verb: &str, clip: &Clip) -> rusqlite::Result<()> {
    conn.execute(
        &format!(
            "{verb} INTO clips
             (id, path, created_at, duration_ms, game, width, height, size_bytes,
              thumb_path, title, description, edit, original, favorite, screenshot,
              recording, facecam, markers, unseen, received, reactions)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
                     ?19, ?20, ?21)"
        ),
        params![
            clip.id,
            clip.path,
            clip.created_at,
            clip.duration_ms as i64,
            clip.game,
            clip.width,
            clip.height,
            clip.size_bytes as i64,
            clip.thumb_path,
            clip.title,
            clip.description,
            encode_edit(clip.edit.as_ref()),
            encode_original(clip.original.as_ref()),
            clip.favorite,
            clip.screenshot,
            clip.recording,
            encode_facecam(clip.facecam.as_ref()),
            encode_markers(&clip.markers),
            clip.unseen,
            encode_json(clip.received.as_ref()),
            encode_reactions(&clip.reactions),
        ],
    )?;
    Ok(())
}

fn row_to_trashed(row: &rusqlite::Row) -> rusqlite::Result<Trashed> {
    let json: String = row.get(0)?;
    let clip: Clip = serde_json::from_str(&json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let deleted_at: i64 = row.get(1)?;
    Ok(Trashed {
        clip,
        deleted_at,
        expires_at: crate::trash::expires_at(deleted_at),
        from_path: row.get(2)?,
    })
}

fn row_to_clip(row: &rusqlite::Row) -> rusqlite::Result<Clip> {
    let id: String = row.get(0)?;
    Ok(Clip {
        // Not in the database: the file can disappear without the row
        // hearing about it, so it is asked rather than remembered.
        original_available: crate::edit::has_original(&id),
        id,
        path: row.get(1)?,
        created_at: row.get(2)?,
        duration_ms: row.get::<_, i64>(3)? as u64,
        game: row.get(4)?,
        width: row.get(5)?,
        height: row.get(6)?,
        size_bytes: row.get::<_, i64>(7)? as u64,
        thumb_path: row.get(8)?,
        title: row.get(9)?,
        description: row.get(10)?,
        edit: decode_edit(row.get::<_, Option<String>>(11)?),
        original: decode_original(row.get::<_, Option<String>>(12)?),
        favorite: row.get(13)?,
        screenshot: row.get(14)?,
        recording: row.get(15)?,
        facecam: decode_facecam(row.get::<_, Option<String>>(16)?),
        // Filled in by the caller, from the table of their own.
        tags: Vec::new(),
        markers: decode_markers(row.get::<_, Option<String>>(17)?),
        unseen: row.get(18)?,
        received: decode_json(row.get::<_, Option<String>>(19)?),
        reactions: decode_json(row.get::<_, Option<String>>(20)?).unwrap_or_default(),
    })
}

/// A value as JSON in a column; none is no value.
fn encode_json<T: serde::Serialize>(value: Option<&T>) -> Option<String> {
    value.and_then(|value| serde_json::to_string(value).ok())
}

/// Reactions as stored: none is no value, as with the markers.
fn encode_reactions(reactions: &[crate::model::Reaction]) -> Option<String> {
    (!reactions.is_empty()).then(|| serde_json::to_string(reactions).unwrap_or_default())
}

/// Unreadable is none: it must never cost the clip its row.
fn decode_json<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
    text.and_then(|text| serde_json::from_str(&text).ok())
}

/// Markers as stored: none is no value, so a row without them stays as small
/// as before.
fn encode_markers(markers: &[u64]) -> Option<String> {
    (!markers.is_empty()).then(|| serde_json::to_string(markers).unwrap_or_default())
}

/// Unreadable markers are none: they must never cost the clip its row.
fn decode_markers(text: Option<String>) -> Vec<u64> {
    text.and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_friend_tag_is_known_in_any_case() {
        assert!(is_friend_tag(&friend_tag("Luca")));
        assert!(is_friend_tag("With Luca"));
        assert!(!is_friend_tag("without"));
        assert!(!is_friend_tag("wit"));
        assert!(is_friend_tag(&from_tag("Luca")));
        assert!(is_friend_tag("From Luca"));
        assert!(!is_friend_tag("fromage"));
        assert!(!is_friend_tag("ẞwith x"));
    }

    fn clip(id: &str, created_at: i64) -> Clip {
        Clip {
            id: id.into(),
            path: format!("C:/clips/{id}.mp4"),
            created_at,
            duration_ms: 30_000,
            game: Some("CS2".into()),
            width: 1920,
            height: 1080,
            size_bytes: 1234,
            thumb_path: None,
            title: None,
            description: None,
            edit: None,
            original: None,
            original_available: false,
            facecam: None,
            favorite: false,
            screenshot: false,
            recording: false,
            tags: Vec::new(),
            markers: Vec::new(),
            unseen: false,
            received: None,
            reactions: Vec::new(),
        }
    }

    #[test]
    fn clearing_a_game_takes_it_off_its_clips_only() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1000)).unwrap();
        lib.insert(&clip("b", 2000)).unwrap();
        lib.insert(&clip("c", 3000)).unwrap();
        lib.set_game("a", Some("Chrome")).unwrap();
        lib.set_game("b", Some("Chrome")).unwrap();

        let cleared = lib.clear_game("Chrome").unwrap();
        assert_eq!(cleared.len(), 2);
        assert!(cleared.iter().all(|c| c.game.is_none()));
        assert!(lib
            .list()
            .unwrap()
            .iter()
            .all(|c| c.game.as_deref() != Some("Chrome")));
        assert_eq!(lib.get("c").unwrap().unwrap().game.as_deref(), Some("CS2"));
    }

    #[test]
    fn newest_clip_comes_first() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("alt", 1000)).unwrap();
        lib.insert(&clip("neu", 2000)).unwrap();

        let clips = lib.list().unwrap();
        assert_eq!(clips[0].id, "neu");
        assert_eq!(clips.len(), 2);
    }

    fn delete_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("clippiboy-delete-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_clip_file_goes_and_a_missing_one_counts_as_gone() {
        let dir = delete_dir();
        let file = dir.join("clip.mp4");
        std::fs::write(&file, b"x").unwrap();
        assert!(remove_file_patiently(&file, 1).is_ok());
        assert!(!file.exists());
        assert!(
            remove_file_patiently(&file, 1).is_ok(),
            "already gone is fine"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_will_not_go_is_reported() {
        let dir = delete_dir();
        // A folder where the clip should be stands in for a file a player holds.
        let blocked = dir.join("clip.mp4");
        std::fs::create_dir_all(&blocked).unwrap();
        assert!(remove_file_patiently(&blocked, 2).is_err());
        assert!(blocked.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deleted_clip_comes_back_with_its_tags() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        lib.insert(&clip("b", 2)).unwrap();
        lib.set_tags("a", &["ace".to_string(), "with Mika".to_string()])
            .unwrap();
        lib.set_favorite("a", true).unwrap();
        let mut gone = lib.get("a").unwrap().unwrap();
        let from = gone.path.clone();
        gone.path = "/clips/.deleted/a.mp4".into();
        lib.trash(&gone, &from, 500).unwrap();

        assert!(lib.get("a").unwrap().is_none(), "out of every lookup by id");
        assert_eq!(lib.list().unwrap().len(), 1);
        let trashed = lib.trashed().unwrap();
        assert_eq!(trashed.len(), 1);
        assert_eq!(trashed[0].from_path, from);
        assert_eq!(trashed[0].deleted_at, 500);
        assert_eq!(trashed[0].expires_at, crate::trash::expires_at(500));
        let mut ids = lib.ids().unwrap();
        ids.sort();
        assert_eq!(ids, ["a", "b"], "its stores still belong to a clip");

        let back = lib.restore("a", &from).unwrap().unwrap();
        assert_eq!(back.path, from);
        assert_eq!(back.tags, ["ace", "with Mika"]);
        assert!(back.favorite);
        assert!(lib.trashed().unwrap().is_empty());
        assert!(lib.restore("a", &from).unwrap().is_none(), "only once");
    }

    #[test]
    fn a_restored_clip_is_kept_from_its_restore_on() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        lib.insert(&clip("b", 2)).unwrap();
        assert!(
            lib.kept_since().unwrap().is_empty(),
            "a clip never deleted counts from its creation"
        );
        let gone = lib.get("a").unwrap().unwrap();
        lib.trash(&gone, &gone.path, 10).unwrap();
        lib.restore_at("a", &gone.path, 9_000).unwrap().unwrap();
        assert_eq!(lib.kept_since().unwrap().get("a"), Some(&9_000));
        // A save writes the whole row again; the moment stays.
        let mut renamed = lib.get("a").unwrap().unwrap();
        renamed.title = Some("ace".into());
        lib.insert(&renamed).unwrap();
        assert_eq!(lib.kept_since().unwrap().get("a"), Some(&9_000));
        assert_eq!(lib.kept_since().unwrap().len(), 1);
    }

    #[test]
    fn a_restore_does_not_push_out_a_clip_on_the_same_path() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        let gone = lib.get("a").unwrap().unwrap();
        lib.trash(&gone, &gone.path, 1).unwrap();
        let mut newer = clip("n", 2);
        newer.path = gone.path.clone();
        lib.insert(&newer).unwrap();

        assert!(lib.restore("a", &gone.path).is_err());
        assert!(lib.get("n").unwrap().is_some());
        assert_eq!(
            lib.trashed().unwrap().len(),
            1,
            "still waiting in the trash"
        );
    }

    #[test]
    fn forgetting_empties_the_trash() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        let gone = lib.get("a").unwrap().unwrap();
        lib.trash(&gone, &gone.path, 1).unwrap();
        lib.forget("a").unwrap();
        assert!(lib.trashed().unwrap().is_empty());
        assert!(lib.ids().unwrap().is_empty());
    }

    #[test]
    fn delete_removes_the_entry() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        lib.delete("a").unwrap();
        assert!(lib.list().unwrap().is_empty());
    }

    #[test]
    fn metadata_survives_the_roundtrip() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        lib.update_meta("a", Some("Ace"), Some("4k with the Deagle"), Some("CS2"))
            .unwrap();

        let stored = lib.get("a").unwrap().unwrap();
        assert_eq!(stored.title.as_deref(), Some("Ace"));
        assert_eq!(stored.description.as_deref(), Some("4k with the Deagle"));

        // Get rid of an empty name again.
        lib.update_meta("a", None, None, None).unwrap();
        assert!(lib.get("a").unwrap().unwrap().title.is_none());
    }

    #[test]
    fn edit_survives_the_roundtrip() {
        use crate::model::TrackMix;

        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        assert!(lib.get("a").unwrap().unwrap().edit.is_none());

        let edit = ClipEdit {
            start_ms: 2_500,
            end_ms: 9_000,
            tracks: vec![TrackMix {
                index: 1,
                gain_db: -6.0,
                muted: true,
            }],
            baked: true,
        };
        lib.set_edit("a", Some(&edit)).unwrap();
        assert_eq!(lib.get("a").unwrap().unwrap().edit, Some(edit));

        // Resetting makes the clip untouched again.
        lib.set_edit("a", None).unwrap();
        assert!(lib.get("a").unwrap().unwrap().edit.is_none());
    }

    /// The record carries the offset of the individual tracks. If it were lost
    /// on restart, the preview of a trimmed clip would run out of sync and
    /// "Undo trim" would no longer be findable.
    #[test]
    fn the_original_survives_the_roundtrip() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        assert!(lib.get("a").unwrap().unwrap().original.is_none());

        let original = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        lib.set_original("a", Some(&original)).unwrap();
        assert_eq!(lib.get("a").unwrap().unwrap().original, Some(original));

        lib.set_original("a", None).unwrap();
        assert!(lib.get("a").unwrap().unwrap().original.is_none());
    }

    fn sample_facecam() -> crate::model::ClipFacecam {
        crate::model::ClipFacecam {
            layout: crate::model::CamLayout {
                x: 0.0,
                ..Default::default()
            },
            portrait: Default::default(),
            delay_ms: -80,
            state: crate::model::FacecamState::Pending,
        }
    }

    #[test]
    fn the_facecam_survives_the_roundtrip() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        assert!(lib.get("a").unwrap().unwrap().facecam.is_none());
        lib.set_facecam("a", Some(&sample_facecam())).unwrap();
        assert_eq!(
            lib.get("a").unwrap().unwrap().facecam,
            Some(sample_facecam())
        );
        lib.set_facecam("a", None).unwrap();
        assert!(lib.get("a").unwrap().unwrap().facecam.is_none());
    }

    /// `insert` is `INSERT OR REPLACE`: a column missing from its list would be
    /// wiped by every re-insert.
    #[test]
    fn the_facecam_column_survives_a_reinsert() {
        let lib = Library::in_memory().unwrap();
        let mut with_cam = clip("a", 1);
        with_cam.facecam = Some(sample_facecam());
        lib.insert(&with_cam).unwrap();
        let back = lib.get("a").unwrap().unwrap();
        lib.insert(&back).unwrap();
        assert_eq!(
            lib.get("a").unwrap().unwrap().facecam,
            Some(sample_facecam())
        );
    }

    #[test]
    fn a_broken_facecam_entry_is_dropped_not_fatal() {
        assert!(decode_facecam(Some("{broken".into())).is_none());
    }

    /// Otherwise the gallery still shows the old length after a trim.
    #[test]
    fn length_and_size_move_together() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        lib.set_file_state("a", 12_000, 4_711).unwrap();

        let stored = lib.get("a").unwrap().unwrap();
        assert_eq!(stored.duration_ms, 12_000);
        assert_eq!(stored.size_bytes, 4_711);
    }

    /// A clip's markers come back with it; one without keeps none, and a
    /// broken entry costs the markers, not the row.
    #[test]
    fn markers_survive_the_roundtrip() {
        let lib = Library::in_memory().unwrap();
        let mut marked = clip("a", 1);
        marked.markers = vec![4_000, 12_500];
        lib.insert(&marked).unwrap();
        lib.insert(&clip("b", 2)).unwrap();

        assert_eq!(lib.get("a").unwrap().unwrap().markers, vec![4_000, 12_500]);
        assert!(lib.get("b").unwrap().unwrap().markers.is_empty());
        assert_eq!(encode_markers(&[]), None);
        assert!(decode_markers(Some("[1,".into())).is_empty());
    }

    /// A recording has to come back as one, or it would be filed with the clips.
    /// Reactions outlast a restart: the clip from a friend keeps the offer
    /// it came with and one's own reaction, one's own clip the friends'
    /// reactions, and an offer still names its clip — for that friend only.
    #[test]
    fn reactions_and_the_offers_they_name_are_kept() {
        use crate::model::{Reaction, Received};
        let lib = Library::in_memory().unwrap();
        let mut got = clip("from-friend", 2);
        got.received = Some(Received {
            friend_id: "luca".into(),
            offer: "o9".into(),
            reaction: None,
        });
        lib.insert(&got).unwrap();
        lib.insert(&clip("own", 1)).unwrap();
        assert_eq!(
            lib.get("from-friend").unwrap().unwrap().received,
            got.received
        );
        assert_eq!(lib.get("own").unwrap().unwrap().received, None);

        let reacted = Received {
            reaction: Some("😂".into()),
            ..got.received.clone().unwrap()
        };
        lib.set_received("from-friend", Some(&reacted)).unwrap();
        assert_eq!(
            lib.get("from-friend").unwrap().unwrap().received,
            Some(reacted)
        );

        lib.note_sent("o1", "own", "luca", 5).unwrap();
        assert_eq!(lib.sent_clip("o1", "luca").unwrap().as_deref(), Some("own"));
        assert_eq!(lib.sent_clip("o1", "marvin").unwrap(), None);
        assert_eq!(lib.sent_clip("o2", "luca").unwrap(), None);
        let reactions = vec![Reaction {
            friend_id: "luca".into(),
            name: "Luca".into(),
            emoji: "🔥".into(),
            at: 6,
        }];
        lib.set_reactions("own", &reactions).unwrap();
        assert_eq!(lib.get("own").unwrap().unwrap().reactions, reactions);
        assert!(lib.list().unwrap().iter().any(|c| c.reactions == reactions));
        lib.set_reactions("own", &[]).unwrap();
        assert!(lib.get("own").unwrap().unwrap().reactions.is_empty());
        // In Recently deleted the clip may come back: its offers stay.
        let own = lib.get("own").unwrap().unwrap();
        lib.trash(&own, &own.path, 7).unwrap();
        lib.migrate().unwrap();
        assert_eq!(lib.sent_clip("o1", "luca").unwrap().as_deref(), Some("own"));
        // Gone for good: the offer goes at the next start.
        lib.forget("own").unwrap();
        lib.migrate().unwrap();
        assert_eq!(lib.sent_clip("o1", "luca").unwrap(), None);
    }

    /// A received clip stays unseen until it is opened; one saved here never
    /// is, and neither is anything a database from before the Inbox holds.
    #[test]
    fn a_received_clip_is_unseen_until_it_is_opened() {
        let lib = Library::in_memory().unwrap();
        let mut received = clip("from-friend", 2);
        received.unseen = true;
        lib.insert(&received).unwrap();
        lib.insert(&clip("own", 1)).unwrap();
        assert!(lib.get("from-friend").unwrap().unwrap().unseen);
        assert!(!lib.get("own").unwrap().unwrap().unseen);
        assert_eq!(
            lib.mark_seen(&["from-friend".into(), "own".into()])
                .unwrap(),
            1
        );
        assert!(!lib.get("from-friend").unwrap().unwrap().unseen);
        assert_eq!(
            lib.mark_seen(&["from-friend".into()]).unwrap(),
            0,
            "once is enough"
        );
    }

    #[test]
    fn a_database_from_before_the_inbox_opens_with_every_clip_seen() {
        let lib = Library {
            conn: Connection::open_in_memory().unwrap(),
        };
        // The table as 1.0.2 left it: everything up to the markers.
        lib.conn
            .execute_batch(
                "CREATE TABLE clips (
                     id TEXT PRIMARY KEY, path TEXT NOT NULL UNIQUE,
                     created_at INTEGER NOT NULL, duration_ms INTEGER NOT NULL,
                     game TEXT, width INTEGER NOT NULL, height INTEGER NOT NULL,
                     size_bytes INTEGER NOT NULL, thumb_path TEXT, title TEXT,
                     description TEXT, edit TEXT, original TEXT,
                     favorite INTEGER NOT NULL DEFAULT 0,
                     screenshot INTEGER NOT NULL DEFAULT 0,
                     recording INTEGER NOT NULL DEFAULT 0,
                     facecam TEXT, kept_since INTEGER, markers TEXT);
                 INSERT INTO clips (id, path, created_at, duration_ms, width, height, size_bytes)
                 VALUES ('old', 'C:/clips/old.mp4', 1, 1000, 1920, 1080, 10);",
            )
            .unwrap();
        lib.migrate().unwrap();
        let old = lib.get("old").unwrap().unwrap();
        assert!(!old.unseen);
        assert_eq!(lib.list().unwrap().len(), 1);
    }

    #[test]
    fn the_recording_flag_survives_the_roundtrip() {
        let lib = Library::in_memory().unwrap();
        let mut long = clip("a", 1);
        long.recording = true;
        lib.insert(&long).unwrap();
        lib.insert(&clip("b", 2)).unwrap();

        assert!(lib.get("a").unwrap().unwrap().recording);
        assert!(!lib.get("b").unwrap().unwrap().recording);
    }

    /// Unreadable JSON must not take the whole gallery down with it.
    #[test]
    fn a_broken_entry_is_dropped_not_fatal() {
        assert!(decode_original(Some("{kaputt".into())).is_none());
        assert!(decode_edit(Some("{kaputt".into())).is_none());
    }

    #[test]
    fn get_reads_one_clip_with_its_tags() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        lib.insert(&clip("b", 2)).unwrap();
        lib.set_tags("b", &tags(&["Zed", "alpha"])).unwrap();
        let got = lib.get("b").unwrap().unwrap();
        assert_eq!(got.id, "b");
        assert_eq!(got.tags, tags(&["alpha", "Zed"]));
        assert!(lib.get("missing").unwrap().is_none());
    }

    #[test]
    fn get_and_list_agree_on_every_field() {
        let lib = Library::in_memory().unwrap();
        let mut c = clip("x", 5);
        c.title = Some("T".into());
        c.recording = true;
        lib.insert(&c).unwrap();
        lib.set_tags("x", &tags(&["b", "A"])).unwrap();
        let from_list = lib
            .list()
            .unwrap()
            .into_iter()
            .find(|c| c.id == "x")
            .unwrap();
        assert_eq!(
            format!("{:?}", lib.get("x").unwrap().unwrap()),
            format!("{from_list:?}")
        );
    }

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|tag| tag.to_string()).collect()
    }

    /// The first spelling wins, and no amount of case or `#` makes a second one.
    #[test]
    fn tags_are_cleaned_up_before_they_are_kept() {
        assert_eq!(
            clean_tags(&tags(&[
                "  Clutch ",
                "#clutch",
                "ace",
                "",
                "  ",
                "ACE",
                "funny   moment"
            ])),
            tags(&["ace", "Clutch", "funny moment"]),
        );
        let long = "x".repeat(40);
        assert_eq!(clean_tags(&[long])[0].chars().count(), TAG_MAX_CHARS);
    }

    /// Setting replaces, the list carries them, and a deleted clip leaves none
    /// behind.
    #[test]
    fn tags_roundtrip_and_go_with_the_clip() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        lib.insert(&clip("b", 2)).unwrap();

        lib.set_tags("a", &tags(&["clutch", "ace"])).unwrap();
        lib.set_tags("a", &tags(&["ace", "Funny"])).unwrap();
        assert_eq!(lib.get("a").unwrap().unwrap().tags, tags(&["ace", "Funny"]));
        assert!(lib.get("b").unwrap().unwrap().tags.is_empty());

        lib.delete("a").unwrap();
        let left: i64 = lib
            .conn
            .query_row("SELECT COUNT(*) FROM tags", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    /// `insert` is `INSERT OR REPLACE`, and with foreign keys on the replace
    /// cascades into `tags`. A re-inserted clip must keep them anyway.
    #[test]
    fn reinserting_a_clip_keeps_its_tags() {
        let lib = Library::in_memory().unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        lib.set_tags("a", &tags(&["ace"])).unwrap();
        lib.insert(&clip("a", 1)).unwrap();
        assert_eq!(lib.get("a").unwrap().unwrap().tags, tags(&["ace"]));
    }
}
