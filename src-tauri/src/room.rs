//! Room on the clip drive: a warning before it runs out, and plain words when
//! it has.
//!
//! Deleting a clip frees nothing for thirty days — it waits in Recently
//! deleted (`trash.rs`) — and a full drive used to end in a raw ffmpeg line.
//! So: a warning once per drop below a line, a save that runs out of room
//! first clears the oldest of Recently deleted and tries once more, and what
//! still fails says what to do.
//!
//! Everything here is pure; `lib.rs` reads the drive and does the talking.

/// The line never sits lower than this.
pub const FLOOR_BYTES: u64 = 5 * 1024 * 1024 * 1024;

/// … nor lower than this many clips at the current settings.
pub const CLIPS_ABOVE: u64 = 10;

/// How far above the line the drive has to get again before a new drop below
/// counts as one: a clip saved and deleted right at the line is no second
/// drop.
pub const REARM_BYTES: u64 = 1024 * 1024 * 1024;

/// Room a save needs beyond twice the clip: the picture is written once as
/// an intermediate file and once into the clip, and the sound beside them.
pub const SAVE_SPARE_BYTES: u64 = 256 * 1024 * 1024;

/// What a clip of `seconds` costs at `bitrate_kbps` — the Video page's maths
/// ("about N MB per minute", `clipMegabytes` in `videoPlan.ts`): the picture
/// at the recording bitrate plus one AAC track at 192 kbps.
pub fn clip_bytes(bitrate_kbps: u32, seconds: u32) -> u64 {
    (bitrate_kbps as u64 + 192) * 1024 / 8 * seconds as u64
}

/// Below how much free room the drive counts as low: 5 GB, or ten clips at
/// the current settings, whichever is more.
pub fn low_line(clip_bytes: u64) -> u64 {
    FLOOR_BYTES.max(clip_bytes.saturating_mul(CLIPS_ABOVE))
}

/// The room a save of a clip this size wants free before it starts.
pub fn save_room(clip_bytes: u64) -> u64 {
    clip_bytes
        .saturating_mul(2)
        .saturating_add(SAVE_SPARE_BYTES)
}

/// How much of Recently deleted to clear when a save of a clip this size ran
/// out of room with `free` bytes left: up to [`save_room`]. Already that much
/// free, the estimate fell short — a quality setting writes more than the
/// bitrate says — and a whole save's room on top is asked for.
pub fn to_free(free: u64, clip_bytes: u64) -> u64 {
    let room = save_room(clip_bytes);
    match room.saturating_sub(free) {
        0 => room,
        short => short,
    }
}

/// Once per drop below the line.
#[derive(Debug, Default)]
pub struct LowSpace {
    below: bool,
    drops: u32,
}

impl LowSpace {
    /// One reading of the free room. `true` when it has just dropped below
    /// `line` — the moment to warn. `0` is "not known" and changes nothing.
    pub fn observe(&mut self, free: u64, line: u64) -> bool {
        if free == 0 {
            return false;
        }
        if self.below {
            if free >= line.saturating_add(REARM_BYTES) {
                self.below = false;
            }
            return false;
        }
        if free < line {
            self.below = true;
            self.drops += 1;
            return true;
        }
        false
    }

    /// Below the line right now (and not yet back above it with room to spare).
    pub fn below(&self) -> bool {
        self.below
    }

    /// How many drops so far — the window shows its card once per drop.
    pub fn drops(&self) -> u32 {
        self.drops
    }
}

/// One clip in Recently deleted, as far as making room goes.
#[derive(Debug, Clone)]
pub struct Deleted {
    pub id: String,
    /// When it was deleted, Unix ms.
    pub deleted_at: i64,
    pub bytes: u64,
    /// It had a heart. Never cleared away to make room.
    pub favorite: bool,
    /// Its file lies on the clip folder's drive. One on another drive frees
    /// nothing there.
    pub on_drive: bool,
}

/// Which clips of Recently deleted to delete for good to free `need` bytes:
/// the oldest first, never a favourite, only from the clip folder's drive.
/// Nothing when even all of them together would not free enough — they would
/// be gone and the save would fail all the same.
pub fn to_clear(items: &[Deleted], need: u64) -> Vec<String> {
    if need == 0 {
        return Vec::new();
    }
    let mut candidates: Vec<&Deleted> = items
        .iter()
        .filter(|item| !item.favorite && item.on_drive)
        .collect();
    candidates.sort_by_key(|item| item.deleted_at);
    let mut freed = 0u64;
    let mut out = Vec::new();
    for item in candidates {
        if freed >= need {
            break;
        }
        freed = freed.saturating_add(item.bytes);
        out.push(item.id.clone());
    }
    if freed < need {
        return Vec::new();
    }
    out
}

/// Does this error say the drive is full?
///
/// Windows' own codes — `ERROR_DISK_FULL` (112) and `ERROR_HANDLE_DISK_FULL`
/// (39), as Rust prints them and as HRESULTs — rather than the message text,
/// which comes in the system's language. ffmpeg says `No space left on device`
/// (`ENOSPC`) in English whatever the system speaks.
pub fn out_of_space(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "(os error 112)",
        "(os error 39)",
        "0x80070070",
        "0x80070027",
        "0xc000007f",
        "no space left on device",
        "enospc",
        "there is not enough space on the disk",
    ]
    .iter()
    .any(|sign| lower.contains(sign))
}

/// The drive a folder is on, as the message names it: `D:`, or
/// `\\server\share` for a network folder.
pub fn drive_label(dir: &str) -> String {
    if let Some(rest) = dir.strip_prefix(r"\\") {
        let mut parts = rest.split('\\').filter(|part| !part.is_empty());
        if let (Some(server), Some(share)) = (parts.next(), parts.next()) {
            return format!(r"\\{server}\{share}");
        }
    }
    let mut chars = dir.chars();
    if let (Some(letter), Some(':')) = (chars.next(), chars.next()) {
        if letter.is_ascii_alphabetic() {
            return format!("{}:", letter.to_ascii_uppercase());
        }
    }
    dir.to_string()
}

/// What a save or a recording that ran out of room says.
pub fn no_space(drive: &str) -> String {
    format!(
        "Not enough space on {drive} \u{2014} free up space or pick another folder in Settings \u{2192} Storage."
    )
}

/// `err` in plain words when it is a full drive, unchanged otherwise.
pub fn explain(err: &str, clip_dir: &str) -> String {
    if out_of_space(err) {
        no_space(&drive_label(clip_dir))
    } else {
        err.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn a_clip_costs_what_the_video_page_says() {
        // 19 000 kbps for a minute: (19 000 + 192) / 8 / 1024 * 60 = 140.6 MB,
        // which the page rounds to "about 141 MB per minute".
        let minute = clip_bytes(19_000, 60);
        assert_eq!(minute, (19_000 + 192) * 1024 / 8 * 60);
        assert_eq!((minute as f64 / 1024.0 / 1024.0).round(), 141.0);
        assert_eq!(clip_bytes(19_000, 0), 0);
    }

    #[test]
    fn the_line_is_five_gigabytes_or_ten_clips() {
        // A two-minute clip at 19 Mbit is about 281 MB: ten of them stay
        // under 5 GB, so 5 GB it is.
        assert_eq!(low_line(clip_bytes(19_000, 120)), FLOOR_BYTES);
        // Five minutes at 80 Mbit is about 2.9 GB a clip: ten are 29 GB.
        let big = clip_bytes(80_000, 300);
        assert_eq!(low_line(big), big * 10);
        assert!(low_line(big) > FLOOR_BYTES);
        assert_eq!(low_line(0), FLOOR_BYTES);
        assert_eq!(low_line(u64::MAX), u64::MAX, "no overflow");
    }

    #[test]
    fn a_save_wants_twice_the_clip_and_some() {
        assert_eq!(save_room(GB), 2 * GB + SAVE_SPARE_BYTES);
        assert_eq!(save_room(u64::MAX), u64::MAX);
    }

    #[test]
    fn a_failed_save_clears_what_its_room_lacks() {
        let clip = GB;
        assert_eq!(to_free(GB, clip), save_room(clip) - GB);
        assert_eq!(to_free(0, clip), save_room(clip));
        // The estimate said it fits, and it did not: a whole save's room more.
        assert_eq!(to_free(10 * GB, clip), save_room(clip));
    }

    #[test]
    fn the_warning_comes_once_per_drop() {
        let line = 5 * GB;
        let mut low = LowSpace::default();
        assert!(!low.observe(20 * GB, line));
        assert!(low.observe(4 * GB, line), "dropped below");
        assert!(!low.observe(3 * GB, line), "still below: no second warning");
        assert!(low.below());
        // A clip deleted for good lifts it just over the line: not yet free.
        assert!(!low.observe(line + GB / 2, line));
        assert!(!low.observe(4 * GB, line), "the same drop");
        assert_eq!(low.drops(), 1);
        // Room made for real, and then filled again: a new drop.
        assert!(!low.observe(line + REARM_BYTES, line));
        assert!(!low.below());
        assert!(low.observe(4 * GB, line));
        assert_eq!(low.drops(), 2);
    }

    #[test]
    fn an_unknown_reading_changes_nothing() {
        let mut low = LowSpace::default();
        assert!(!low.observe(0, 5 * GB));
        assert!(!low.below());
        assert!(low.observe(GB, 5 * GB));
        assert!(!low.observe(0, 5 * GB));
        assert!(low.below());
    }

    fn deleted(id: &str, at: i64, gb: u64) -> Deleted {
        Deleted {
            id: id.into(),
            deleted_at: at,
            bytes: gb * GB,
            favorite: false,
            on_drive: true,
        }
    }

    #[test]
    fn the_oldest_go_first_until_there_is_enough() {
        let items = [
            deleted("new", 30, 1),
            deleted("old", 10, 1),
            deleted("mid", 20, 1),
        ];
        assert_eq!(to_clear(&items, GB), vec!["old"]);
        assert_eq!(to_clear(&items, GB + 1), vec!["old", "mid"]);
        assert_eq!(to_clear(&items, 3 * GB), vec!["old", "mid", "new"]);
    }

    #[test]
    fn favourites_and_other_drives_are_never_touched() {
        let mut heart = deleted("heart", 1, 5);
        heart.favorite = true;
        let mut away = deleted("away", 2, 5);
        away.on_drive = false;
        let items = [heart, away, deleted("plain", 3, 1)];
        assert_eq!(to_clear(&items, GB), vec!["plain"]);
    }

    #[test]
    fn nothing_goes_when_it_would_not_be_enough() {
        let items = [deleted("a", 1, 1), deleted("b", 2, 1)];
        assert!(to_clear(&items, 3 * GB).is_empty());
        assert!(to_clear(&items, 0).is_empty());
        assert!(to_clear(&[], GB).is_empty());
    }

    #[test]
    fn a_full_drive_is_recognised_in_every_spelling() {
        // Rust's io::Error on an English and on a German Windows.
        assert!(out_of_space(
            "There is not enough space on the disk. (os error 112)"
        ));
        assert!(out_of_space(
            "Auf dem Datenträger ist nicht genügend Speicherplatz vorhanden. (os error 112)"
        ));
        assert!(out_of_space("The disk is full. (os error 39)"));
        // A Media Foundation or windows-rs HRESULT.
        assert!(out_of_space("Write failed: 0x80070070"));
        assert!(out_of_space("HRESULT 0x80070027"));
        assert!(out_of_space("NTSTATUS 0xC000007F"));
        // ffmpeg's tail, as `muxer::run_reporting` passes it on.
        assert!(out_of_space(
            "ffmpeg failed at 'writing the clip': [mp4 @ 0x1] Error writing trailer / av_interleaved_write_frame(): No space left on device"
        ));
        assert!(out_of_space("write: ENOSPC"));
    }

    #[test]
    fn other_errors_are_not_a_full_drive() {
        assert!(!out_of_space("The replay buffer is not running."));
        assert!(!out_of_space("Access is denied. (os error 5)"));
        assert!(!out_of_space(
            "The system cannot find the path specified. (os error 3)"
        ));
        assert!(!out_of_space("(os error 1120)"));
        assert!(!out_of_space(
            "ffmpeg failed at 'writing the clip': Invalid data found when processing input"
        ));
        assert!(!out_of_space(""));
    }

    #[test]
    fn the_drive_is_named_as_windows_shows_it() {
        assert_eq!(drive_label(r"D:\Clips\ClippiBoy"), "D:");
        assert_eq!(drive_label(r"c:\Users\x\Videos"), "C:");
        assert_eq!(drive_label(r"\\nas\clips\ClippiBoy"), r"\\nas\clips");
        assert_eq!(drive_label(r"\\nas\clips"), r"\\nas\clips");
        assert_eq!(drive_label("clips"), "clips");
    }

    #[test]
    fn a_full_drive_reads_as_what_to_do() {
        assert_eq!(
            explain("No space left on device", r"D:\Clips"),
            "Not enough space on D: \u{2014} free up space or pick another folder in Settings \u{2192} Storage."
        );
        assert_eq!(
            explain("The replay buffer is not running.", r"D:\Clips"),
            "The replay buffer is not running."
        );
    }
}
