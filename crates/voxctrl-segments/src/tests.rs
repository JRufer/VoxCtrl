use super::*;

const S: usize = SAMPLE_RATE;

/// Builds a recording from speech and quiet stretches.
struct Audio {
    samples: Vec<f32>,
    noise: f32,
    seed: u32,
}

impl Audio {
    fn new() -> Self {
        Audio { samples: Vec::new(), noise: 0.001, seed: 7 }
    }

    fn with_noise(noise: f32) -> Self {
        Audio { noise, ..Audio::new() }
    }

    fn rand(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    }

    /// `secs` of "speech": a voiced tone with a syllable rhythm.
    fn speech(mut self, secs: f32) -> Self {
        let n = (secs * S as f32) as usize;
        for i in 0..n {
            let t = i as f32 / S as f32;
            let envelope = 0.6 + 0.4 * (t * 4.0 * std::f32::consts::TAU).sin().abs();
            let noise = self.noise * self.rand();
            self.samples.push(0.2 * envelope * (t * 180.0 * std::f32::consts::TAU).sin() + noise);
        }
        self
    }

    fn quiet(mut self, secs: f32) -> Self {
        let n = (secs * S as f32) as usize;
        for _ in 0..n {
            let noise = self.noise * self.rand();
            self.samples.push(noise);
        }
        self
    }

    fn at(&self) -> usize {
        self.samples.len()
    }
}

/// Feeds `audio` in 100 ms chunks, answering each candidate with `heard`.
fn run(audio: &[f32], heard: bool) -> (Segmenter, Vec<Event>) {
    run_with(Segmenter::new(Config::default()), audio, |_| heard)
}

fn run_with(
    mut seg: Segmenter,
    audio: &[f32],
    mut heard: impl FnMut(&Range<usize>) -> bool,
) -> (Segmenter, Vec<Event>) {
    let mut all = Vec::new();
    for chunk in audio.chunks(S / 10) {
        for e in seg.push_f32(chunk) {
            all.push(e.clone());
            if let Event::Candidate { id, island, .. } = e {
                if let Some(cut) = seg.island_heard(id, heard(&island)) {
                    all.push(cut);
                }
            }
        }
    }
    (seg, all)
}

fn cuts(events: &[Event]) -> Vec<Range<usize>> {
    events.iter().filter_map(|e| if let Event::Cut { part, .. } = e { Some(part.clone()) } else { None }).collect()
}

fn candidates(events: &[Event]) -> usize {
    events.iter().filter(|e| matches!(e, Event::Candidate { .. })).count()
}

#[test]
fn a_lone_send_after_a_sentence_cuts_the_part() {
    let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5);
    let island_start = a.at();
    let a = a.speech(0.4);
    let island_end = a.at();
    let a = a.quiet(1.2);
    let (seg, events) = run(&a.samples, true);
    let cuts = cuts(&events);
    assert_eq!(cuts.len(), 1, "{events:?}");
    let part = &cuts[0];
    assert_eq!(part.start, 0);
    // The cut falls just after the island, which the part includes.
    assert!(part.end >= island_end && part.end <= island_end + S / 4, "{part:?} vs {island_end}");
    assert_eq!(seg.part_start(), part.end);
    if let Event::Candidate { island, .. } = &events[0] {
        assert!(island.start <= island_start && island.end >= island_end, "{island:?}");
    } else {
        panic!("{events:?}");
    }
}

#[test]
fn the_island_model_says_no() {
    let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5).speech(0.4).quiet(1.2);
    let (seg, events) = run(&a.samples, false);
    assert_eq!(candidates(&events), 1);
    assert!(cuts(&events).is_empty());
    assert_eq!(seg.pending(), None);
    assert_eq!(seg.part_start(), 0);
}

#[test]
fn speech_inside_the_quiet_window_withdraws() {
    // 0.69 s of quiet after the island: mid-sentence.
    let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5).speech(0.4).quiet(0.6).speech(1.5).quiet(0.3);
    let (_, events) = run(&a.samples, true);
    assert_eq!(candidates(&events), 1, "{events:?}");
    assert!(events.iter().any(|e| matches!(e, Event::Withdrawn { .. })), "{events:?}");
    assert!(cuts(&events).is_empty());
}

#[test]
fn the_quiet_window_edge() {
    // Speech resuming at 0.69 s withdraws; at 0.71 s (plus the frame
    // rounding) it's after the window and the part is cut.
    for (gap, cut) in [(0.62, false), (0.66, false), (0.78, true), (0.9, true)] {
        let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5).speech(0.4).quiet(gap).speech(1.5).quiet(0.2);
        let (_, events) = run(&a.samples, true);
        assert_eq!(!cuts(&events).is_empty(), cut, "gap {gap}: {events:?}");
    }
}

#[test]
fn island_lengths_at_the_edges() {
    for (secs, island) in [(0.1, false), (0.24, true), (0.5, true), (0.95, true), (1.1, false), (2.0, false)] {
        let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5).speech(secs).quiet(1.2);
        let (_, events) = run(&a.samples, true);
        assert_eq!(candidates(&events) == 1, island, "{secs} s: {events:?}");
    }
}

#[test]
fn needs_a_pause_before_the_island() {
    for (gap, island) in [(0.2, false), (0.3, false), (0.42, true), (1.0, true)] {
        let a = Audio::new().quiet(0.5).speech(2.0).quiet(gap).speech(0.4).quiet(1.2);
        let (_, events) = run(&a.samples, true);
        assert_eq!(candidates(&events) == 1, island, "gap {gap}: {events:?}");
    }
}

#[test]
fn needs_something_before_it() {
    // "send" alone at the start of a recording, or right after a cut.
    let a = Audio::new().quiet(1.0).speech(0.4).quiet(1.2);
    let (_, events) = run(&a.samples, true);
    assert_eq!(candidates(&events), 0, "{events:?}");

    let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5).speech(0.4).quiet(1.2).speech(0.4).quiet(1.2);
    let (_, events) = run(&a.samples, true);
    assert_eq!(cuts(&events).len(), 1, "{events:?}");
}

#[test]
fn two_parts_in_a_row() {
    let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5).speech(0.4).quiet(1.0);
    let a = a.speech(3.0).quiet(0.6).speech(0.35).quiet(1.0).speech(1.0).quiet(0.5);
    let (seg, events) = run(&a.samples, true);
    let cuts = cuts(&events);
    assert_eq!(cuts.len(), 2, "{events:?}");
    assert_eq!(cuts[1].start, cuts[0].end);
    let rest = {
        let mut seg = seg;
        seg.finish()
    };
    assert_eq!(rest.start, cuts[1].end);
    assert_eq!(rest.end, a.at());
}

#[test]
fn a_late_island_result_still_cuts_at_the_island() {
    let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5).speech(0.4).quiet(1.0).speech(1.0).quiet(0.3);
    let mut seg = Segmenter::new(Config::default());
    let mut id = None;
    let mut island_end = 0;
    for chunk in a.samples.chunks(S / 10) {
        for e in seg.push_f32(chunk) {
            assert!(!matches!(e, Event::Withdrawn { .. }), "speech after the window isn't mid-sentence");
            if let Event::Candidate { id: i, island, .. } = e {
                id = Some(i);
                island_end = island.end;
            }
        }
    }
    let Some(Event::Cut { part, .. }) = seg.island_heard(id.unwrap(), true) else {
        panic!("no cut");
    };
    assert_eq!(part.end, island_end);
    // A stale answer does nothing.
    assert_eq!(seg.island_heard(id.unwrap(), true), None);
}

#[test]
fn steady_noise_is_not_speech() {
    // A loud fan: after a moment it's the new quiet, and speech over it still
    // finds the island.
    let a = Audio::with_noise(0.02).quiet(3.0).speech(2.0).quiet(0.6).speech(0.4).quiet(1.2);
    let (_, events) = run(&a.samples, true);
    assert_eq!(cuts(&events).len(), 1, "{events:?}");

    // Noise alone never makes a candidate.
    let a = Audio::with_noise(0.05).quiet(10.0);
    let (_, events) = run(&a.samples, true);
    assert_eq!(candidates(&events), 0);
}

#[test]
fn muted_audio_is_quiet() {
    // The reply is speaking: a short burst in it is not a candidate.
    let mut seg = Segmenter::new(Config::default());
    let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5);
    seg.push_f32(&a.samples);
    seg.mute(true);
    let b = Audio::new().speech(0.4).quiet(0.5).speech(0.4).quiet(1.2);
    let events = seg.push_f32(&b.samples);
    assert!(events.is_empty(), "{events:?}");
    seg.mute(false);
}

#[test]
fn idle_ends_the_recording_once() {
    let mut seg = Segmenter::new(Config { idle_stop_ms: 2_000, ..Config::default() });
    let a = Audio::new().speech(1.0).quiet(5.0);
    let events = seg.push_f32(&a.samples);
    assert_eq!(events.iter().filter(|e| **e == Event::Idle).count(), 1, "{events:?}");
    assert_eq!(Config::with_idle_secs(180).idle_stop_ms, 180_000);
}

#[test]
fn i16_and_odd_chunk_sizes_agree() {
    let a = Audio::new().quiet(0.5).speech(2.0).quiet(0.5).speech(0.4).quiet(1.2);
    let ints: Vec<i16> = a.samples.iter().map(|s| (s * 32_767.0) as i16).collect();
    let mut seg = Segmenter::new(Config::default());
    let mut events = Vec::new();
    for chunk in ints.chunks(777) {
        for e in seg.push_i16(chunk) {
            if let Event::Candidate { id, .. } = e {
                events.extend(seg.island_heard(id, true));
            }
            events.push(e);
        }
    }
    let (_, floats) = run(&a.samples, true);
    assert_eq!(cuts(&events), cuts(&floats));
    assert_eq!(seg.position(), a.at());
}

#[test]
fn in_order_holds_back_later_parts() {
    let mut order = InOrder::new();
    assert!(order.put(2, "c").is_empty());
    assert_eq!(order.waiting(), 1);
    assert_eq!(order.put(0, "a"), ["a"]);
    assert_eq!(order.put(1, "b"), ["b", "c"]);
    assert_eq!(order.waiting(), 0);
    assert_eq!(order.put(3, "d"), ["d"]);
    // A repeat of a delivered part is dropped.
    assert!(order.put(1, "again").is_empty());
}

fn paused(events: &[Event]) -> Vec<Range<usize>> {
    events.iter().filter_map(|e| if let Event::Paused { part } = e { Some(part.clone()) } else { None }).collect()
}

#[test]
fn a_pause_ends_the_turn_when_asked() {
    let mut seg = Segmenter::new(Config::default());
    seg.set_pause_end(1_500);
    let a = Audio::new().quiet(0.5).speech(1.5).quiet(1.0).speech(1.0).quiet(2.0);
    let spoken_end = (0.5 + 1.5 + 1.0 + 1.0) * S as f32;
    let (seg, events) = run_with(seg, &a.samples, |_| false);
    let parts = paused(&events);
    assert_eq!(parts.len(), 1, "{events:?}");
    // A second of quiet inside the turn doesn't end it; the part runs to just
    // after the last word.
    assert_eq!(parts[0].start, 0);
    assert!(parts[0].end >= spoken_end as usize && parts[0].end <= spoken_end as usize + S / 4, "{parts:?}");
    assert_eq!(seg.part_start(), parts[0].end);
}

#[test]
fn no_pause_end_unless_asked() {
    let a = Audio::new().quiet(0.5).speech(1.5).quiet(3.0);
    let (_, events) = run(&a.samples, false);
    assert!(paused(&events).is_empty(), "{events:?}");
}

#[test]
fn a_pause_needs_something_said() {
    let mut seg = Segmenter::new(Config::default());
    seg.set_pause_end(1_500);
    // A click is not a turn.
    let a = Audio::new().quiet(0.5).speech(0.1).quiet(3.0);
    let (_, events) = run_with(seg, &a.samples, |_| false);
    assert!(paused(&events).is_empty(), "{events:?}");
}

#[test]
fn a_pause_cuts_once_then_waits_for_the_next_turn() {
    let mut seg = Segmenter::new(Config::default());
    seg.set_pause_end(1_000);
    let a = Audio::new().quiet(0.5).speech(1.2).quiet(4.0).speech(1.2).quiet(1.5);
    let (_, events) = run_with(seg, &a.samples, |_| false);
    let parts = paused(&events);
    assert_eq!(parts.len(), 2, "{events:?}");
    assert_eq!(parts[0].end, parts[1].start);
}

#[test]
fn send_still_cuts_before_the_pause() {
    let mut seg = Segmenter::new(Config::default());
    seg.set_pause_end(1_500);
    let a = Audio::new().quiet(0.5).speech(1.5).quiet(0.6).speech(0.4).quiet(2.5);
    let (_, events) = run_with(seg, &a.samples, |_| true);
    assert_eq!(cuts(&events).len(), 1, "{events:?}");
    assert!(paused(&events).is_empty(), "{events:?}");
}

#[test]
fn talking_over_an_echo_cancelled_reply_interrupts_once() {
    let mut seg = Segmenter::new(Config::default());
    seg.set_pause_end(1_500);
    let quiet = Audio::new().quiet(1.0);
    seg.push_f32(&quiet.samples);
    seg.hear_over_reply(true);
    let a = Audio::new().speech(1.5).quiet(0.3).speech(1.0);
    let events = seg.push_f32(&a.samples);
    assert_eq!(events.iter().filter(|e| **e == Event::Interrupt).count(), 1, "{events:?}");
    // A new reply can be interrupted again.
    seg.hear_over_reply(false);
    seg.push_f32(&Audio::new().quiet(0.5).samples);
    seg.hear_over_reply(true);
    let events = seg.push_f32(&Audio::new().speech(0.8).samples);
    assert!(events.contains(&Event::Interrupt), "{events:?}");
}

#[test]
fn a_short_sound_over_the_reply_is_not_an_interruption() {
    let mut seg = Segmenter::new(Config::default());
    seg.push_f32(&Audio::new().quiet(1.0).samples);
    seg.hear_over_reply(true);
    let events = seg.push_f32(&Audio::new().speech(0.2).quiet(1.0).samples);
    assert!(!events.contains(&Event::Interrupt), "{events:?}");
}

#[test]
fn a_muted_reply_is_never_interrupted() {
    let mut seg = Segmenter::new(Config::default());
    seg.push_f32(&Audio::new().quiet(1.0).samples);
    seg.mute(true);
    let events = seg.push_f32(&Audio::new().speech(2.0).quiet(3.0).samples);
    assert!(events.is_empty(), "{events:?}");
}
