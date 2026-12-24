//! Markers: "something happened here", set by a key while playing and cut
//! later. Each is a moment on the QPC clock the rings are kept on (100 ns),
//! with the wall clock beside it. They live in memory only, next to the
//! ring, and fall away with the part of the buffer they point into — except
//! while a recording runs, which carries the ones set during it.
//!
//! A saved clip or recording keeps those inside its range as milliseconds
//! from its start (`Clip::markers`), and gets them as MP4 chapters.

use serde::Serialize;

/// One second on the QPC clock.
pub const SECOND_100NS: i64 = 10_000_000;

/// How far a range picked around a marker reaches back and forward.
pub const BEFORE_100NS: i64 = 15 * SECOND_100NS;
pub const AFTER_100NS: i64 = 5 * SECOND_100NS;

/// The shortest range that is saved.
pub const MIN_RANGE_100NS: i64 = SECOND_100NS;

/// More are never kept: a key held down by a stuck macro must not grow the
/// list without end during an hour-long recording. The oldest go first.
pub const MAX_MARKERS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    /// QPC, 100 ns.
    pub at_100ns: i64,
    /// Unix milliseconds.
    pub wall_ms: i64,
}

/// The buffer as the console draws it: its span on the QPC clock, the
/// moment this was read, and the markers inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    pub oldest_100ns: i64,
    pub newest_100ns: i64,
    pub now_100ns: i64,
    pub markers: Vec<Marker>,
}

/// What the Stream Deck key shows: how many markers stand in the buffer, and
/// whole seconds since the newest of them (`None` without one).
pub fn summary(markers: &[Marker], oldest_100ns: i64, now_100ns: i64) -> (usize, Option<u64>) {
    let standing = markers
        .iter()
        .filter(|marker| marker.at_100ns >= oldest_100ns);
    let count = standing.clone().count();
    let age = standing
        .map(|marker| marker.at_100ns)
        .max()
        .map(|newest| ((now_100ns - newest).max(0) / SECOND_100NS) as u64);
    (count, age)
}

/// The range around the newest marker, as the console would pick it, and how
/// long to wait before its after-part is in the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewestCut {
    pub from_100ns: i64,
    pub to_100ns: i64,
    pub wait_100ns: i64,
}

/// [`NewestCut`] for the newest marker still in the buffer (from
/// `oldest_100ns` on), `newest_100ns` being the buffer's newest frame. `None`
/// without such a marker.
pub fn newest_cut(markers: &[Marker], oldest_100ns: i64, newest_100ns: i64) -> Option<NewestCut> {
    let at = markers
        .iter()
        .map(|marker| marker.at_100ns)
        .filter(|&at| at >= oldest_100ns)
        .max()?;
    let to = at + AFTER_100NS;
    Some(NewestCut {
        from_100ns: at - BEFORE_100NS,
        to_100ns: to,
        wait_100ns: (to - newest_100ns).clamp(0, AFTER_100NS),
    })
}

/// From when on markers are still wanted: the buffer's oldest moment, or a
/// running recording's start if that lies further back. `None`: nothing to
/// keep them for.
pub fn keep_from(
    buffer_oldest_100ns: Option<i64>,
    recording_start_100ns: Option<i64>,
) -> Option<i64> {
    match (buffer_oldest_100ns, recording_start_100ns) {
        (Some(buffer), Some(recording)) => Some(buffer.min(recording)),
        (one, other) => one.or(other),
    }
}

/// Drop the markers from before `keep_from`, and the oldest beyond
/// [`MAX_MARKERS`].
pub fn prune(markers: &mut Vec<Marker>, keep_from: Option<i64>) {
    match keep_from {
        Some(from) => markers.retain(|marker| marker.at_100ns >= from),
        None => markers.clear(),
    }
    if markers.len() > MAX_MARKERS {
        let surplus = markers.len() - MAX_MARKERS;
        markers.drain(..surplus);
    }
}

/// A range asked for, put in order and inside `span` (the buffer's oldest and
/// newest moment), at least [`MIN_RANGE_100NS`] long where the span allows.
/// `None` when the span itself is empty.
pub fn clamp_range(from_100ns: i64, to_100ns: i64, span: (i64, i64)) -> Option<(i64, i64)> {
    let (oldest, newest) = span;
    if newest < oldest {
        return None;
    }
    let (from, to) = (from_100ns.min(to_100ns), from_100ns.max(to_100ns));
    let mut from = from.clamp(oldest, newest);
    let mut to = to.clamp(oldest, newest);
    if to - from < MIN_RANGE_100NS {
        // Grown forward where there is room, else backward.
        to = (from + MIN_RANGE_100NS).min(newest);
        from = (to - MIN_RANGE_100NS).max(oldest);
    }
    Some((from, to))
}

/// The markers inside `from..=to`, as milliseconds from `from`, in order and
/// each moment once — the clip's markers and its chapters.
pub fn offsets_in(markers: &[Marker], from_100ns: i64, to_100ns: i64) -> Vec<u64> {
    let mut offsets: Vec<u64> = markers
        .iter()
        .filter(|marker| (from_100ns..=to_100ns).contains(&marker.at_100ns))
        .map(|marker| ((marker.at_100ns - from_100ns) / 10_000) as u64)
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

/// The markers of a recording, as milliseconds on the finished file: from
/// its first frame, less the holes in the picture before them (`VideoGap`,
/// in µs of real time from that frame), and no further than `span_us`. A
/// marker inside a hole lands where the hole was closed up.
pub fn recording_offsets(
    markers: &[Marker],
    start_100ns: i64,
    gaps: &[crate::recorder::VideoGap],
    span_us: Option<u64>,
) -> Vec<u64> {
    let mut offsets: Vec<u64> = markers
        .iter()
        .filter(|marker| marker.at_100ns >= start_100ns)
        .map(|marker| {
            let real_us = (marker.at_100ns - start_100ns) / 10;
            // As the recording's cam goes (`reccam::recording_time`).
            let file_us = crate::reccam::recording_time(real_us, gaps);
            let mut ms = (file_us.max(0) / 1000) as u64;
            if let Some(span_us) = span_us {
                ms = ms.min(span_us / 1000);
            }
            ms
        })
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

/// The chapters for ffmpeg (`-f ffmetadata`): one per marker, "Marker 1",
/// "Marker 2", … each running to the next one or the end. A marker past the
/// start gets a "Start" chapter before it — the MP4 chapter track begins at
/// 0, and without it players put Marker 1 there. `None` without a marker
/// inside the clip.
pub fn ffmetadata(offsets_ms: &[u64], length_ms: u64) -> Option<String> {
    let inside: Vec<u64> = offsets_ms
        .iter()
        .copied()
        .filter(|ms| *ms < length_ms)
        .collect();
    if inside.is_empty() {
        return None;
    }
    let mut chapters: Vec<(u64, String)> = Vec::new();
    if inside[0] > 0 {
        chapters.push((0, "Start".into()));
    }
    for (index, ms) in inside.iter().enumerate() {
        chapters.push((*ms, format!("Marker {}", index + 1)));
    }
    let mut text = String::from(";FFMETADATA1\n");
    for (index, (start, title)) in chapters.iter().enumerate() {
        let end = chapters
            .get(index + 1)
            .map(|(next, _)| *next)
            .unwrap_or(length_ms);
        text.push_str(&format!(
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART={start}\nEND={end}\ntitle={title}\n"
        ));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::VideoGap;

    const S: i64 = SECOND_100NS;

    fn at(seconds: i64) -> Marker {
        Marker {
            at_100ns: seconds * S,
            wall_ms: seconds * 1000,
        }
    }

    /// The markers and the recording's cam lie on the file by one rule: a
    /// moment after a hole moves back by its length, one inside it lands
    /// where it was closed up.
    #[test]
    fn markers_and_the_cam_close_the_holes_alike() {
        let gaps = [
            VideoGap {
                at_us: 10_000_000,
                len_us: 5_000_000,
            },
            VideoGap {
                at_us: 60_000_000,
                len_us: 600_000_000,
            },
        ];
        let real = [0, 10, 12, 15, 30, 300, 662];
        let file = [0, 10, 10, 10, 25, 55, 57];
        for (real, file) in real.iter().zip(file) {
            assert_eq!(
                crate::reccam::recording_time(real * 1_000_000, &gaps),
                file * 1_000_000
            );
            assert_eq!(
                recording_offsets(&[at(*real)], 0, &gaps, None),
                vec![file as u64 * 1000]
            );
        }
    }

    #[test]
    fn summary_counts_and_ages_the_newest() {
        assert_eq!(summary(&[at(10), at(40)], 0, 52 * S), (2, Some(12)));
    }

    #[test]
    fn summary_skips_markers_before_the_buffer() {
        assert_eq!(summary(&[at(5), at(40)], 20 * S, 50 * S), (1, Some(10)));
        assert_eq!(summary(&[], 0, 50 * S), (0, None));
    }

    #[test]
    fn newest_cut_takes_the_newest_marker() {
        assert_eq!(
            newest_cut(&[at(30), at(100)], 0, 200 * S),
            Some(NewestCut {
                from_100ns: 85 * S,
                to_100ns: 105 * S,
                wait_100ns: 0
            })
        );
    }

    #[test]
    fn newest_cut_waits_for_the_after_part() {
        assert_eq!(
            newest_cut(&[at(100)], 0, 101 * S).map(|cut| cut.wait_100ns),
            Some(4 * S)
        );
        // The buffer's newest frame behind the marker (clock skew): never more than the after-part.
        assert_eq!(
            newest_cut(&[at(100)], 0, 99 * S).map(|cut| cut.wait_100ns),
            Some(5 * S)
        );
    }

    #[test]
    fn newest_cut_without_a_marker_in_the_buffer() {
        assert_eq!(newest_cut(&[], 0, 100 * S), None);
        assert_eq!(newest_cut(&[at(10)], 20 * S, 100 * S), None);
    }

    #[test]
    fn markers_are_kept_from_the_buffer_or_a_recording_reaching_further_back() {
        assert_eq!(keep_from(Some(100 * S), None), Some(100 * S));
        assert_eq!(keep_from(None, Some(40 * S)), Some(40 * S));
        assert_eq!(keep_from(Some(100 * S), Some(40 * S)), Some(40 * S));
        assert_eq!(keep_from(Some(100 * S), Some(140 * S)), Some(100 * S));
        assert_eq!(keep_from(None, None), None);
    }

    #[test]
    fn markers_older_than_the_buffer_fall_away() {
        let mut markers = vec![at(10), at(50), at(90)];
        prune(&mut markers, Some(50 * S));
        assert_eq!(markers, vec![at(50), at(90)]);
        prune(&mut markers, None);
        assert!(markers.is_empty());
    }

    #[test]
    fn only_the_newest_markers_are_kept_beyond_the_limit() {
        let mut markers: Vec<Marker> = (0..MAX_MARKERS as i64 + 5).map(at).collect();
        prune(&mut markers, Some(0));
        assert_eq!(markers.len(), MAX_MARKERS);
        assert_eq!(markers[0], at(5));
    }

    #[test]
    fn a_range_is_put_in_order_and_inside_the_buffer() {
        let span = (100 * S, 200 * S);
        assert_eq!(
            clamp_range(120 * S, 140 * S, span),
            Some((120 * S, 140 * S))
        );
        assert_eq!(
            clamp_range(140 * S, 120 * S, span),
            Some((120 * S, 140 * S))
        );
        assert_eq!(clamp_range(80 * S, 250 * S, span), Some((100 * S, 200 * S)));
        assert_eq!(clamp_range(10 * S, 20 * S, span), Some((100 * S, 101 * S)));
        assert_eq!(
            clamp_range(300 * S, 400 * S, span),
            Some((199 * S, 200 * S))
        );
    }

    #[test]
    fn a_range_is_at_least_a_second_long() {
        let span = (100 * S, 200 * S);
        assert_eq!(
            clamp_range(150 * S, 150 * S, span),
            Some((150 * S, 151 * S))
        );
        assert_eq!(
            clamp_range(200 * S, 200 * S, span),
            Some((199 * S, 200 * S))
        );
        // A buffer shorter than that gives what it has.
        assert_eq!(
            clamp_range(0, 10 * S, (100 * S, 100 * S + S / 2)),
            Some((100 * S, 100 * S + S / 2))
        );
        assert_eq!(clamp_range(0, 10 * S, (100 * S, 90 * S)), None);
    }

    #[test]
    fn the_markers_inside_a_range_count_from_its_start() {
        let markers = [at(5), at(12), at(12), at(30), at(31)];
        assert_eq!(offsets_in(&markers, 10 * S, 30 * S), vec![2_000, 20_000]);
        assert_eq!(offsets_in(&markers, 40 * S, 50 * S), Vec::<u64>::new());
        let unordered = [at(20), at(15)];
        assert_eq!(offsets_in(&unordered, 10 * S, 30 * S), vec![5_000, 10_000]);
    }

    #[test]
    fn a_recordings_markers_skip_the_holes_in_its_picture() {
        let start = 100 * S;
        let markers = [at(90), at(105), at(130), at(118), at(500)];
        // A hole from 10 s to 20 s after the first frame (a sleep).
        let gaps = [VideoGap {
            at_us: 10_000_000,
            len_us: 10_000_000,
        }];
        assert_eq!(
            recording_offsets(&markers, start, &gaps, Some(60_000_000)),
            // 5 s; 30 s less the hole; 18 s inside the hole, at its closing;
            // 500 s beyond the end, at the end. Before the start: none.
            vec![5_000, 10_000, 20_000, 60_000]
        );
        assert_eq!(
            recording_offsets(&markers[..2], start, &[], None),
            vec![5_000]
        );
    }

    #[test]
    fn chapters_run_from_marker_to_marker_after_a_start() {
        assert_eq!(ffmetadata(&[], 30_000), None);
        assert_eq!(
            ffmetadata(&[30_000], 30_000),
            None,
            "a marker at the very end is no chapter"
        );
        let text = ffmetadata(&[4_000, 12_500], 30_000).unwrap();
        assert_eq!(
            text,
            ";FFMETADATA1\n\
             [CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=4000\ntitle=Start\n\
             [CHAPTER]\nTIMEBASE=1/1000\nSTART=4000\nEND=12500\ntitle=Marker 1\n\
             [CHAPTER]\nTIMEBASE=1/1000\nSTART=12500\nEND=30000\ntitle=Marker 2\n"
        );
        let at_zero = ffmetadata(&[0], 10_000).unwrap();
        assert!(!at_zero.contains("Start"), "{at_zero}");
        assert!(
            at_zero.contains("START=0\nEND=10000\ntitle=Marker 1"),
            "{at_zero}"
        );
    }
}
