//! The facecam's store and facts: the cam cut to a clip's window, written as
//! `originals/<id>/cam.mp4` with `facecam.json` beside it.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::buffer::EncodedPacket;
use crate::camera::ClockKind;
use crate::camtrack::CamRing;
use crate::model::{CamLayout, EncoderId};
use crate::muxer::VideoInput;

/// What is cut on either side of the clip, for the delay slider (±300 ms).
const MARGIN_100NS: i64 = 3_000_000;
/// A step between two cam packets longer than this is a hole no cut spans.
/// Shorter ones — pictures an overloaded encoder had no room for — stay in it:
/// the packets carry their times into the file, and the picture before is held.
const HOLE_US: i64 = crate::camtrack::CAM_HOLE_US;

/// The game's window of a clip on the one clock: its first frame and length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CamWindow {
    pub g0_100ns: i64,
    pub length_us: u64,
}

/// The stretch the cam is cut from, QPC in 100 ns.
pub fn cut_window(w: &CamWindow) -> (i64, i64) {
    (
        w.g0_100ns - MARGIN_100NS,
        w.g0_100ns + w.length_us as i64 * 10 + MARGIN_100NS,
    )
}

/// The cam packets for one clip, and where they sit against it.
#[derive(Debug, Clone)]
pub struct CamCut {
    pub packets: Vec<EncodedPacket>,
    /// The first cam packet's time minus the game's first frame.
    pub offset_us: i64,
    pub frames: u32,
    /// Stretches without a camera, in milliseconds of the clip.
    pub gaps_ms: Vec<(u64, u64)>,
}

/// The cam for `window`: from the cam keyframe at or before the window's start
/// to its end. `None` when no cam frame lies in the clip, or a gap covers all
/// of it. A cut never spans a hole in the timestamps (an encoder that took
/// nothing for seconds): it then begins on the first keyframe after the last one.
pub fn cam_cut(ring: &CamRing, window: &CamWindow) -> Option<CamCut> {
    let (from, to) = cut_window(window);
    let origin = ring.origin_100ns;
    let g0 = window.g0_100ns;
    let end = g0 + window.length_us as i64 * 10;
    let mut packets = ring
        .ring
        .snapshot_range((from - origin) / 10, (to - origin) / 10);
    if let Some(after_hole) = packets
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[1].pts_us - pair[0].pts_us > HOLE_US)
        .map(|(i, _)| i + 1)
        .next_back()
    {
        let restart = packets[after_hole..].iter().position(|p| p.keyframe)?;
        packets.drain(..after_hole + restart);
    }
    let at = |p: &EncodedPacket| origin + p.pts_us * 10;
    if !packets.iter().any(|p| (g0..end).contains(&at(p))) {
        return None;
    }
    if ring
        .gaps
        .iter()
        .any(|g| g.from_100ns <= g0 && g.to_100ns.is_none_or(|t| t >= end))
    {
        return None;
    }
    let length_ms = window.length_us / 1000;
    let offset_us = (at(&packets[0]) - g0) / 10;
    let mut gaps_ms: Vec<(u64, u64)> = ring
        .gaps
        .iter()
        .filter(|g| g.from_100ns < end && g.to_100ns.is_none_or(|t| t > g0))
        .map(|g| {
            let from = ((g.from_100ns - g0).max(0) / 10_000) as u64;
            let to = g.to_100ns.map_or(length_ms, |t| {
                (((t - g0) / 10_000).max(0) as u64).min(length_ms)
            });
            (from.min(length_ms), to)
        })
        .collect();
    // A cam that came up after the clip's start has nothing before it: a gap,
    // as in the file, where the overlay begins only with its first frame. The
    // editor held the first frame there instead.
    let late_ms = (offset_us / 1000).max(0) as u64;
    if late_ms > 0 {
        gaps_ms.insert(0, (0, late_ms.min(length_ms)));
    }
    Some(CamCut {
        frames: packets.len() as u32,
        packets,
        offset_us,
        gaps_ms,
    })
}

/// The delay a clip keeps: the setting, and another 40 ms earlier when the
/// cam ran on the arrival clock, which is late by the camera's own latency.
pub fn saved_delay_ms(config_delay: i32, clock: ClockKind) -> i32 {
    let extra = if clock == ClockKind::Arrival { -40 } else { 0 };
    (config_delay + extra).clamp(-300, 300)
}

/// What the clip file shows of the cam.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FacecamApplied {
    pub layout: CamLayout,
    pub delay_ms: i32,
    pub start_ms: u64,
    pub length_ms: u64,
    pub size_bytes: u64,
}

/// `facecam.json`: the facts that go with `cam.mp4`. Written last, as the sign
/// the store is complete.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FacecamFacts {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub cam_offset_us: i64,
    pub frames: u32,
    pub clip_length_us: u64,
    pub gaps_ms: Vec<(u64, u64)>,
    pub clock: ClockKind,
    pub camera: String,
    pub encoder: Option<EncoderId>,
    /// The game's keyframe interval in frames at the save.
    pub game_gop: u32,
    /// The clean clip's real video start, once it was probed.
    #[serde(default)]
    pub video_start_us: Option<i64>,
    #[serde(default)]
    pub applied: Option<FacecamApplied>,
    /// The intent written just before a swap; `applied` once it is done.
    #[serde(default)]
    pub applying: Option<FacecamApplied>,
    /// Unix milliseconds of the first swap that failed (a player held the file).
    #[serde(default)]
    pub swap_failing_since_ms: Option<i64>,
}

/// ffmpeg's arguments for `cam.mp4`: the cam's stream copied into an MP4, each
/// picture at its own time. A raw stream has none; it is spread at its rate.
///
/// The threshold: ffmpeg closes up a hole of more than 10 s in a TS, and the
/// cam after it would run ahead by as much.
pub fn cam_mp4_arguments(cam: &VideoInput, output: &std::path::Path) -> Vec<String> {
    let (input, path) = match cam {
        VideoInput::Timestamped(path) => (
            vec!["-dts_delta_threshold", "1000000", "-f", "mpegts", "-i"],
            path,
        ),
        VideoInput::Raw { path, rate } => (vec!["-f", "h264", "-r", rate, "-i"], path),
    };
    ["-y", "-hide_banner", "-loglevel", "error"]
        .into_iter()
        .chain(crate::child::PROGRESS)
        .chain(input)
        .map(String::from)
        .chain([path.to_string_lossy().into_owned()])
        .chain(
            ["-c:v", "copy", "-an", "-movflags", "+faststart"]
                .into_iter()
                .map(String::from),
        )
        .chain([output.to_string_lossy().into_owned()])
        .collect()
}

/// Writes a cut's packets beside `stem`: as a TS with their times, or — should
/// an encoder reorder its pictures after all — raw, spread over their span.
fn write_cam_stream(stem: &std::path::Path, out: &CamCutOut) -> std::io::Result<VideoInput> {
    use std::io::Write as _;
    let packets = &out.cut.packets;
    let pts: Vec<i64> = packets.iter().map(|p| p.pts_us).collect();
    let step = crate::muxer::largest_step_us(&pts);
    if crate::muxer::keeps_timestamps(&pts, step, HOLE_US) {
        let path = stem.with_extension("ts");
        let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
        let mut ts = crate::ts::TsWriter::new(file);
        for (at, packet) in packets.iter().enumerate() {
            let time = packet.pts_us - pts[0];
            if at == 0 {
                let first = [&out.header[..], &packet.data[..]].concat();
                ts.write_frame(time, packet.keyframe, &first)?;
            } else {
                ts.write_frame(time, packet.keyframe, &packet.data)?;
            }
        }
        ts.finish()?;
        return Ok(VideoInput::Timestamped(path));
    }
    let path = stem.with_extension("h264");
    let mut file = std::io::BufWriter::new(std::fs::File::create(&path)?);
    file.write_all(&out.header)?;
    for packet in packets {
        file.write_all(&packet.data)?;
    }
    file.flush()?;
    let span = pts
        .iter()
        .min()
        .zip(pts.iter().max())
        .and_then(|(first, last)| crate::muxer::span_of(*first, *last, out.fps));
    let timing = crate::muxer::timing(pts.len() as u64, span, Some(step), out.fps);
    Ok(VideoInput::Raw {
        path,
        rate: timing.rate,
    })
}

/// The cam cut for one clip, with what the facts need to say about it.
pub struct CamCutOut {
    pub cut: CamCut,
    /// The cam encoder's SPS/PPS.
    pub header: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub clock: ClockKind,
    pub camera: String,
    pub encoder: Option<EncoderId>,
}

/// Writes `cam.mp4` and then `facecam.json` into the clip's store. Any
/// failure removes what was started and costs the cam, never the clip.
pub fn write_phase_one(
    clip_id: &str,
    out: &CamCutOut,
    clip_length_us: u64,
    game_gop: u32,
) -> Result<FacecamFacts, String> {
    let dir = crate::edit::dir(clip_id);
    let part = dir.join("cam.part.mp4");
    let result = (|| {
        std::fs::create_dir_all(&dir).map_err(|err| format!("cam store: {err}"))?;
        let stream = write_cam_stream(&part, out).map_err(|err| format!("cam stream: {err}"))?;
        let run = crate::child::output(
            crate::muxer::command("ffmpeg").args(cam_mp4_arguments(&stream, &part)),
            crate::child::MOVING,
        )
        .map_err(|err| format!("ffmpeg: {err}"))?;
        if !run.status.success() {
            return Err(format!(
                "ffmpeg: {}",
                String::from_utf8_lossy(&run.stderr).trim()
            ));
        }
        crate::muxer::probe_duration_ms(&part).ok_or("cam.mp4 cannot be read back")?;
        std::fs::rename(&part, cam_path(clip_id)).map_err(|err| format!("cam.mp4: {err}"))?;
        let facts = FacecamFacts {
            version: 1,
            width: out.width,
            height: out.height,
            fps: out.fps,
            cam_offset_us: out.cut.offset_us,
            frames: out.cut.frames,
            clip_length_us,
            gaps_ms: out.cut.gaps_ms.clone(),
            clock: out.clock,
            camera: out.camera.clone(),
            encoder: out.encoder,
            game_gop,
            video_start_us: None,
            applied: None,
            applying: None,
            swap_failing_since_ms: None,
        };
        write_facts(clip_id, &facts).map_err(|err| format!("facecam.json: {err}"))?;
        Ok(facts)
    })();
    for kind in ["ts", "h264"] {
        let _ = std::fs::remove_file(part.with_extension(kind));
    }
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(cam_path(clip_id));
        let _ = std::fs::remove_file(facts_path(clip_id));
    }
    result
}

/// What the player needs to show a clip's camera movable: the clean picture,
/// the cam, and where each sits against the clip file's own time
/// (element time = clip time + lead). Asked for on demand when a clip opens —
/// it reads the store, which a list of every clip must not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FacecamView {
    pub clean_path: String,
    pub cam_path: String,
    pub cam_width: u32,
    pub cam_height: u32,
    pub clean_lead_ms: i64,
    pub cam_lead_ms: i64,
    pub gaps_ms: Vec<(u64, u64)>,
    /// The clip file has the cam in it.
    pub shows_cam: bool,
}

/// Does the clip file show the cam? Its facts say what went in; the row says
/// only what is wanted.
pub fn file_shows_cam(clip_id: &str) -> bool {
    read_facts(clip_id).is_some_and(|facts| shows(&facts))
}

fn shows(facts: &FacecamFacts) -> bool {
    facts.applied.as_ref().is_some_and(|a| a.layout.visible)
}

/// The view of `clip`, from its facts and whether a clean copy is stored.
/// `None` without a cam, without a store, once baked, or when the file has
/// the cam in it and no clean copy is left to show.
pub fn view_from(
    clip: &crate::model::Clip,
    facts: Option<&FacecamFacts>,
    clean_stored: bool,
) -> Option<FacecamView> {
    let cam = clip.facecam.as_ref()?;
    if cam.state == crate::model::FacecamState::Baked {
        return None;
    }
    let facts = facts?;
    let shows_cam = shows(facts);
    let start_ms = clip.original.map(|o| o.start_ms).unwrap_or(0);
    let (clean_path, clean_lead_ms) = if clean_stored {
        (
            crate::edit::video_path(&clip.id)
                .to_string_lossy()
                .into_owned(),
            start_ms as i64,
        )
    } else if !shows_cam {
        (clip.path.clone(), 0)
    } else {
        return None;
    };
    // The inverse of `composite::cam_timing`: the composite shows cam time c
    // at clip time c - seek + shift, so c = t + e - video_start.
    let d = facts.cam_offset_us + cam.delay_ms as i64 * 1000;
    let e = start_ms as i64 * 1000 - d;
    let cam_lead_ms = ((e - facts.video_start_us.unwrap_or(0)) as f64 / 1000.0).round() as i64;
    Some(FacecamView {
        clean_path,
        cam_path: cam_path(&clip.id).to_string_lossy().into_owned(),
        cam_width: facts.width,
        cam_height: facts.height,
        clean_lead_ms,
        cam_lead_ms,
        gaps_ms: facts.gaps_ms.clone(),
        shows_cam,
    })
}

/// [`view_from`] off the disk.
pub fn view_of(clip: &crate::model::Clip) -> Option<FacecamView> {
    clip.facecam.as_ref()?;
    let facts = read_facts(&clip.id)?;
    view_from(
        clip,
        Some(&facts),
        crate::edit::video_path(&clip.id).is_file(),
    )
}

pub fn cam_path(clip_id: &str) -> PathBuf {
    crate::edit::dir(clip_id).join("cam.mp4")
}

pub fn facts_path(clip_id: &str) -> PathBuf {
    crate::edit::dir(clip_id).join("facecam.json")
}

/// Has the clip a facecam store? The facts file says so.
pub fn has_store(clip_id: &str) -> bool {
    facts_path(clip_id).exists()
}

/// The facts, provided `cam.mp4` is there too.
pub fn read_facts(clip_id: &str) -> Option<FacecamFacts> {
    if !cam_path(clip_id).exists() {
        return None;
    }
    let text = std::fs::read_to_string(facts_path(clip_id)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write_facts(clip_id: &str, facts: &FacecamFacts) -> std::io::Result<()> {
    std::fs::create_dir_all(crate::edit::dir(clip_id))?;
    let text = serde_json::to_string_pretty(facts)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let temp = facts_path(clip_id).with_extension("part");
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, facts_path(clip_id))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::buffer::EncodedPacket;
    use crate::camera::grid::pts_of;
    use crate::camtrack::CamRing;

    const S: i64 = 10_000_000; // a second in 100 ns

    /// A ring at 30 fps with a keyframe every 30 frames, slots `from..to`.
    fn ring(origin: i64, from: i64, to: i64, skip: Option<i64>) -> CamRing {
        let mut ring = CamRing::new(600, u64::MAX);
        ring.reset(origin);
        let session = ring.session;
        for k in from..to {
            if Some(k) == skip {
                continue;
            }
            ring.push(
                session,
                EncodedPacket {
                    track: 0,
                    pts_us: pts_of(k, 30) / 10,
                    duration_us: 33_333,
                    keyframe: k % 30 == 0,
                    data: vec![k as u8; 10].into(),
                },
            );
        }
        ring
    }

    fn window(g0: i64, length_s: f64) -> CamWindow {
        CamWindow {
            g0_100ns: g0,
            length_us: (length_s * 1_000_000.0) as u64,
        }
    }

    #[test]
    fn the_cut_starts_on_the_keyframe_before_the_delay_range() {
        let ring = ring(0, 0, 30 * 30, None);
        let cut = cam_cut(&ring, &window(105_000_000, 5.0)).unwrap();
        assert!(cut.packets[0].keyframe);
        assert_eq!(cut.packets[0].pts_us, 10_000_000);
        assert!(cut.packets.last().unwrap().pts_us <= 15_800_000);
        assert_eq!(cut.offset_us, -500_000);
        assert_eq!(cut.frames as usize, cut.packets.len());
    }

    #[test]
    fn the_offset_is_measured_against_the_games_first_frame() {
        let origin = 5_000_000_000;
        let ring = ring(origin, 0, 30 * 30, None);
        let cut = cam_cut(&ring, &window(origin + 105_000_000, 5.0)).unwrap();
        assert_eq!(cut.offset_us, -500_000);
    }

    #[test]
    fn a_cam_that_started_after_the_clip_gives_a_positive_offset() {
        let ring = ring(12 * S, 0, 30 * 30, None);
        let cut = cam_cut(&ring, &window(105_000_000, 5.0)).unwrap();
        assert_eq!(cut.offset_us, 1_500_000);
        // Facecam #4: until then the clip has no cam, in the editor too.
        assert_eq!(cut.gaps_ms, vec![(0, 1500)]);
    }

    #[test]
    fn no_cam_frame_in_the_window_means_no_facecam() {
        let ended = ring(0, 0, 9 * 30, None);
        assert!(cam_cut(&ended, &window(10 * S, 5.0)).is_none());
        let late = ring(16 * S, 0, 300, None);
        assert!(cam_cut(&late, &window(10 * S, 5.0)).is_none());
    }

    #[test]
    fn a_window_covered_by_a_gap_has_no_facecam() {
        let mut ring = ring(0, 0, 30 * 30, None);
        ring.open_gap(9 * S);
        ring.close_gap(16 * S);
        assert!(cam_cut(&ring, &window(10 * S, 5.0)).is_none());
    }

    #[test]
    fn a_gap_is_carried_in_clip_coordinates() {
        let mut ring = ring(0, 0, 30 * 30, None);
        ring.open_gap(12 * S);
        ring.close_gap(135_000_000);
        let cut = cam_cut(&ring, &window(105_000_000, 5.0)).unwrap();
        assert_eq!(cut.gaps_ms, vec![(1500, 3000)]);

        let mut ring = ring_with_gap_from(9 * S);
        ring.close_gap(11 * S);
        let cut = cam_cut(&ring, &window(105_000_000, 5.0)).unwrap();
        assert_eq!(cut.gaps_ms, vec![(0, 500)]);

        let ring = ring_with_gap_from(14 * S);
        let cut = cam_cut(&ring, &window(105_000_000, 5.0)).unwrap();
        assert_eq!(cut.gaps_ms, vec![(3500, 5000)]);
    }

    fn ring_with_gap_from(from: i64) -> CamRing {
        let mut r = ring(0, 0, 30 * 30, None);
        r.open_gap(from);
        r
    }

    #[test]
    fn a_picture_left_out_does_not_cost_the_cam_before_it() {
        let ring = ring(0, 0, 30 * 30, Some(150));
        let cut = cam_cut(&ring, &window(4 * S, 4.0)).unwrap();
        assert_eq!(cut.packets[0].pts_us, 3_000_000);
        assert!(cut.gaps_ms.is_empty());
        assert!(cut.packets.iter().all(|p| p.pts_us != 5_000_000));
    }

    /// The clip of 2026-12-19 that lost its first 67 s: pictures missing near
    /// its end, here for longer than any stall seen so far.
    #[test]
    fn a_stall_of_seconds_does_not_cost_the_cam_before_it() {
        let mut ring = ring(0, 0, 70 * 30, None);
        for k in (75 * 30)..(100 * 30) {
            ring.push(
                ring.session,
                EncodedPacket {
                    track: 0,
                    pts_us: pts_of(k, 30) / 10,
                    duration_us: 33_333,
                    keyframe: k % 30 == 0,
                    data: vec![0u8; 10].into(),
                },
            );
        }
        let cut = cam_cut(&ring, &window(4 * S, 90.0)).unwrap();
        assert_eq!(cut.packets[0].pts_us, 3_000_000);
        assert_eq!(cut.offset_us, -1_000_000);
        assert!(cut.gaps_ms.is_empty());
    }

    #[test]
    fn a_cut_never_spans_a_hole_in_the_pts() {
        // Into a ring that does not cut such a jump itself.
        let mut ring = ring(0, 0, 100, None);
        ring.ring.set_jump_limit_us(i64::MAX);
        for k in 370..900 {
            ring.push(
                ring.session,
                EncodedPacket {
                    track: 0,
                    pts_us: pts_of(k, 30) / 10,
                    duration_us: 33_333,
                    keyframe: k % 30 == 0,
                    data: vec![0u8; 10].into(),
                },
            );
        }
        let cut = cam_cut(&ring, &window(4 * S, 12.0)).unwrap();
        assert_eq!(cut.packets[0].pts_us, 13_000_000);
        assert_eq!(cut.offset_us, 9_000_000);
        assert_eq!(cut.gaps_ms, vec![(0, 9000)]);
    }

    #[test]
    fn steps_of_33333_and_33334_us_are_no_hole() {
        let ring = ring(0, 0, 30 * 30, None);
        let cut = cam_cut(&ring, &window(4 * S, 4.0)).unwrap();
        assert_eq!(cut.packets[0].pts_us, 3_000_000);
    }

    fn cut_out(pts_us: &[i64]) -> CamCutOut {
        let packets: Vec<EncodedPacket> = pts_us
            .iter()
            .enumerate()
            .map(|(at, pts)| EncodedPacket {
                track: 0,
                pts_us: *pts,
                duration_us: 33_333,
                keyframe: at == 0,
                data: vec![0, 0, 0, 1, 0x41, at as u8].into(),
            })
            .collect();
        CamCutOut {
            cut: CamCut {
                frames: packets.len() as u32,
                packets,
                offset_us: 0,
                gaps_ms: Vec::new(),
            },
            header: vec![0, 0, 0, 1, 0x67],
            width: 1280,
            height: 720,
            fps: 30,
            clock: ClockKind::Arrival,
            camera: String::new(),
            encoder: None,
        }
    }

    /// Spread at 30 fps, every picture left out moved the cam after it a
    /// thirtieth of a second ahead of the sound.
    #[test]
    fn a_picture_left_out_leaves_the_others_at_their_time() {
        let stem = std::env::temp_dir().join("clippiboy-test-cam-stream.mp4");
        let out = cut_out(&[7_000_000, 7_033_333, 7_500_000, 7_533_333]);
        let VideoInput::Timestamped(path) = write_cam_stream(&stem, &out).unwrap() else {
            panic!("in order, so with their times");
        };
        let pts = crate::ts::read_pts(&std::fs::read(&path).unwrap());
        let _ = std::fs::remove_file(&path);
        let after: Vec<u64> = pts.iter().map(|p| p - pts[0]).collect();
        assert_eq!(after, [0, 3_000, 45_000, 48_000]);
    }

    #[test]
    fn a_cam_with_b_frames_stays_raw_over_its_span() {
        let stem = std::env::temp_dir().join("clippiboy-test-cam-raw.mp4");
        let out = cut_out(&[0, 100_000, 33_333, 66_667]);
        let VideoInput::Raw { path, rate } = write_cam_stream(&stem, &out).unwrap() else {
            panic!("no DTS in the TS");
        };
        let _ = std::fs::remove_file(&path);
        assert_eq!(rate, "4000000/133333");
    }

    /// Copied, never re-encoded or cut.
    #[test]
    fn the_cam_file_is_copied_with_its_times() {
        let args = cam_mp4_arguments(
            &VideoInput::Timestamped("cam.part.ts".into()),
            std::path::Path::new("cam.part.mp4"),
        );
        let input = args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(
            &args[input - 4..input],
            ["-dts_delta_threshold", "1000000", "-f", "mpegts"]
        );
        let raw = cam_mp4_arguments(
            &VideoInput::Raw {
                path: "cam.0.h264".into(),
                rate: "30".into(),
            },
            std::path::Path::new("cam.part.mp4"),
        );
        assert!(raw.windows(4).any(|w| w == ["-f", "h264", "-r", "30"]));
        assert!(
            args.windows(3).any(|w| w == crate::child::PROGRESS),
            "a stuck copy is ended: {args:?}"
        );
        assert!(args.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(!args.iter().any(|a| a == "-filter_complex" || a == "-ss"));
        assert_eq!(args.last().map(String::as_str), Some("cam.part.mp4"));
    }

    #[test]
    fn the_arrival_clock_shifts_the_cam_another_40_ms_earlier() {
        use crate::camera::ClockKind;
        assert_eq!(saved_delay_ms(-40, ClockKind::Device), -40);
        assert_eq!(saved_delay_ms(-40, ClockKind::Arrival), -80);
        assert_eq!(saved_delay_ms(-300, ClockKind::Arrival), -300);
    }

    pub(crate) fn facts() -> FacecamFacts {
        FacecamFacts {
            version: 1,
            width: 1280,
            height: 720,
            fps: 30,
            cam_offset_us: -412_000,
            frames: 912,
            clip_length_us: 30_000_000,
            gaps_ms: vec![(1500, 3000)],
            clock: crate::camera::ClockKind::Device,
            camera: "HD Pro Webcam C920".into(),
            encoder: Some(crate::model::EncoderId::Nvenc),
            game_gop: 120,
            video_start_us: None,
            applied: None,
            applying: None,
            swap_failing_since_ms: None,
        }
    }

    fn facecam_clip(
        state: crate::model::FacecamState,
        start_ms: Option<u64>,
    ) -> crate::model::Clip {
        let mut clip = crate::edit::tests::plain_clip(None, None);
        clip.facecam = Some(crate::model::ClipFacecam {
            layout: crate::model::CamLayout::default(),
            portrait: Default::default(),
            delay_ms: -40,
            state,
        });
        clip.original = start_ms.map(|start| crate::model::ClipOriginal {
            duration_ms: 60_000,
            start_ms: start,
            end_ms: start + 30_000,
        });
        clip
    }

    fn shown(facts: FacecamFacts) -> FacecamFacts {
        let layout = crate::model::CamLayout::default();
        FacecamFacts {
            applied: Some(FacecamApplied {
                layout,
                delay_ms: -40,
                start_ms: 0,
                length_ms: 30_000,
                size_bytes: 1,
            }),
            ..facts
        }
    }

    #[test]
    fn the_view_takes_its_leads_from_cam_timing() {
        let facts = FacecamFacts {
            cam_offset_us: 120_000,
            video_start_us: Some(21_333),
            ..shown(facts())
        };
        let clip = facecam_clip(crate::model::FacecamState::Ready, Some(5_000));
        let view = view_from(&clip, Some(&facts), true).expect("a view");
        let timing = crate::composite::cam_timing(120_000, -40, 21_333, 5_000, 30_000);
        for t in [0.0, 3.0] {
            // The composite shows cam time c at clip time c - seek + shift.
            let c = t + timing.seek_s.unwrap_or(0.0) - timing.shift_s;
            let ours = t + view.cam_lead_ms as f64 / 1000.0;
            assert!((ours - c).abs() < 0.001, "t={t}: {ours} vs {c}");
        }
        assert_eq!(
            view.clean_lead_ms, 5_000,
            "the stored clean picture is the whole recording"
        );
        assert!(view.shows_cam);
    }

    #[test]
    fn a_clip_without_facecam_reads_as_none() {
        let mut clip = facecam_clip(crate::model::FacecamState::Ready, None);
        clip.facecam = None;
        assert_eq!(view_from(&clip, Some(&shown(facts())), true), None);
    }

    #[test]
    fn the_view_is_none_once_the_store_is_gone() {
        let clip = facecam_clip(crate::model::FacecamState::Ready, None);
        assert_eq!(view_from(&clip, None, true), None);
    }

    #[test]
    fn a_baked_clip_has_no_view() {
        let clip = facecam_clip(crate::model::FacecamState::Baked, None);
        assert_eq!(view_from(&clip, Some(&shown(facts())), true), None);
    }

    #[test]
    fn a_clip_saved_with_the_cam_hidden_plays_its_own_file_as_the_clean_picture() {
        let clip = facecam_clip(crate::model::FacecamState::Ready, None);
        let view = view_from(&clip, Some(&facts()), false).expect("a view");
        assert_eq!(view.clean_path, clip.path);
        assert_eq!(view.clean_lead_ms, 0);
        assert!(!view.shows_cam);
        // A file with the cam in it and no clean copy: nothing clean to show.
        assert_eq!(view_from(&clip, Some(&shown(facts())), false), None);
    }

    #[test]
    fn facts_survive_the_roundtrip() {
        let id = "clippiboy-test-facecam-roundtrip";
        let _ = std::fs::remove_dir_all(crate::edit::dir(id));
        std::fs::create_dir_all(crate::edit::dir(id)).unwrap();
        std::fs::write(cam_path(id), b"cam").unwrap();
        write_facts(id, &facts()).unwrap();
        assert!(has_store(id));
        assert_eq!(read_facts(id), Some(facts()));
        let _ = std::fs::remove_dir_all(crate::edit::dir(id));
    }

    #[test]
    fn a_store_without_cam_mp4_does_not_count() {
        let id = "clippiboy-test-facecam-no-cam";
        let _ = std::fs::remove_dir_all(crate::edit::dir(id));
        write_facts(id, &facts()).unwrap();
        assert!(has_store(id));
        assert_eq!(read_facts(id), None);
        let _ = std::fs::remove_dir_all(crate::edit::dir(id));
    }
}
