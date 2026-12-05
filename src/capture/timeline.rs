//! Keeps the file's timeline in step with real time.
//!
//! Loopback capture delivers no packets while nothing plays. Without this,
//! a minute of silence in the middle of a recording would vanish from the file.

pub const HNS_PER_SEC: u64 = 10_000_000;

/// Timestamp jitter below this is ignored rather than padded or trimmed.
const TOLERANCE_HNS: u64 = 300_000;

/// What to do with one captured packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// Frames of silence to write before the packet.
    pub silence: u64,
    /// Frames at the start of the packet that overlap audio already written.
    pub skip: u32,
}

/// Tracks where the next frame belongs, in 100 ns units of the
/// performance counter (the clock WASAPI stamps packets with).
#[derive(Debug)]
pub struct Timeline {
    rate: u64,
    next_hns: u64,
}

impl Timeline {
    pub fn new(rate: u32, start_hns: u64) -> Self {
        Self {
            rate: u64::from(rate),
            next_hns: start_hns,
        }
    }

    /// Places a packet of `frames` that starts at `start_hns`.
    /// Pass `None` when the device flagged the timestamp as unreliable.
    pub fn place(&mut self, start_hns: Option<u64>, frames: u32) -> Placement {
        let Some(start) = start_hns else {
            self.next_hns += self.hns(u64::from(frames));
            return Placement {
                silence: 0,
                skip: 0,
            };
        };

        let mut placement = Placement {
            silence: 0,
            skip: 0,
        };
        if start > self.next_hns + TOLERANCE_HNS {
            placement.silence = self.frames(start - self.next_hns);
        } else if start + TOLERANCE_HNS < self.next_hns {
            let overlap = self.frames(self.next_hns - start);
            placement.skip = overlap.min(u64::from(frames)) as u32;
        }

        // Follow the device's own timestamps so small clock drift never builds up.
        let end = start + self.hns(u64::from(frames));
        self.next_hns = if placement.skip > 0 {
            self.next_hns.max(end)
        } else {
            end
        };
        placement
    }

    /// Frames of silence needed to reach `now_hns`, e.g. when recording stops
    /// while nothing is playing.
    pub fn pad_to(&mut self, now_hns: u64) -> u64 {
        if now_hns <= self.next_hns + TOLERANCE_HNS {
            return 0;
        }
        let silence = self.frames(now_hns - self.next_hns);
        self.next_hns = now_hns;
        silence
    }

    /// Jumps ahead without padding. Used after the PC slept, so hours of
    /// suspend don't turn into hours of zeros.
    pub fn skip_to(&mut self, now_hns: u64) {
        self.next_hns = self.next_hns.max(now_hns);
    }

    fn frames(&self, hns: u64) -> u64 {
        (u128::from(hns) * u128::from(self.rate) / u128::from(HNS_PER_SEC)) as u64
    }

    fn hns(&self, frames: u64) -> u64 {
        (u128::from(frames) * u128::from(HNS_PER_SEC) / u128::from(self.rate)) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const MS: u64 = 10_000;

    fn packet_hns(frames: u32) -> u64 {
        u64::from(frames) * HNS_PER_SEC / u64::from(RATE)
    }

    #[test]
    fn continuous_audio_gets_no_padding() {
        let mut timeline = Timeline::new(RATE, 0);
        let mut at = 0;
        for _ in 0..1000 {
            let placement = timeline.place(Some(at), 480);
            assert_eq!(
                placement,
                Placement {
                    silence: 0,
                    skip: 0
                }
            );
            at += packet_hns(480);
        }
    }

    #[test]
    fn jitter_is_ignored() {
        let mut timeline = Timeline::new(RATE, 0);
        timeline.place(Some(0), 480);
        let placement = timeline.place(Some(10 * MS + 2 * MS), 480);
        assert_eq!(
            placement,
            Placement {
                silence: 0,
                skip: 0
            }
        );
    }

    #[test]
    fn leading_silence_is_padded() {
        let mut timeline = Timeline::new(RATE, 0);
        let placement = timeline.place(Some(HNS_PER_SEC), 480);
        assert_eq!(placement.silence, 48_000);
    }

    #[test]
    fn gap_between_packets_is_padded() {
        let mut timeline = Timeline::new(RATE, 0);
        timeline.place(Some(0), 480);
        let placement = timeline.place(Some(10 * MS + 2 * HNS_PER_SEC), 480);
        assert_eq!(placement.silence, 96_000);
    }

    #[test]
    fn overlap_is_trimmed() {
        let mut timeline = Timeline::new(RATE, 0);
        timeline.place(Some(0), 48_000);
        let placement = timeline.place(Some(HNS_PER_SEC - 100 * MS), 9_600);
        assert_eq!(placement.skip, 4_800);
        let next = timeline.place(Some(HNS_PER_SEC + 100 * MS), 480);
        assert_eq!(
            next,
            Placement {
                silence: 0,
                skip: 0
            }
        );
    }

    #[test]
    fn untrusted_timestamp_just_advances() {
        let mut timeline = Timeline::new(RATE, 0);
        assert_eq!(
            timeline.place(None, 480),
            Placement {
                silence: 0,
                skip: 0
            }
        );
        let next = timeline.place(Some(10 * MS), 480);
        assert_eq!(
            next,
            Placement {
                silence: 0,
                skip: 0
            }
        );
    }

    #[test]
    fn trailing_silence_is_padded_once() {
        let mut timeline = Timeline::new(RATE, 0);
        timeline.place(Some(0), 480);
        assert_eq!(timeline.pad_to(10 * MS + HNS_PER_SEC), 48_000);
        assert_eq!(timeline.pad_to(10 * MS + HNS_PER_SEC), 0);
    }

    #[test]
    fn suspend_is_skipped() {
        let mut timeline = Timeline::new(RATE, 0);
        timeline.place(Some(0), 480);
        timeline.skip_to(3600 * HNS_PER_SEC);
        let placement = timeline.place(Some(3600 * HNS_PER_SEC), 480);
        assert_eq!(placement.silence, 0);
    }
}
