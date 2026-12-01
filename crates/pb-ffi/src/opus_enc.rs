//! Phone to PC audio as Opus, encoded inside this library on the capture
//! thread. Android's own encoder runs in the media process: every 20 ms of
//! sound makes a round trip to it, and on a busy phone its packets came back
//! in bunches 70 to 85 ms apart, which the PC heard as dropouts.
//!
//! libopus itself (transpiled to Rust), the same library and settings the PC
//! decodes with: 48 kHz, 20 ms packets, 160 kbit/s constant bitrate.
#![allow(unsafe_code)]

use std::time::Instant;

/// The only rate the PC takes Opus at (`AudioAccept::validate`).
const SAMPLE_RATE: u32 = 48_000;
/// One packet: 20 ms at 48 kHz, per channel.
const PACKET_SAMPLES: usize = 960;
/// Android's encoder ran at this rate; at 20 ms a packet is 400 bytes.
const BITRATE: i32 = 160_000;
/// The largest packet Opus makes for one frame.
const MAX_PACKET: usize = 1275;

/// Encode times since the last read, for the share's log line.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Timing {
    pub packets: u64,
    pub total_us: u64,
    pub max_us: u64,
}

pub(crate) struct OpusEnc {
    st: *mut unsafe_libopus::OpusEncoder,
    channels: usize,
    /// Capture not yet a whole packet (interleaved).
    pending: Vec<i16>,
    timing: Timing,
}

// SAFETY: the encoder is plain heap memory that only this value points to; it
// has no tie to the thread that made it. `&mut self` on every use keeps it to
// one thread at a time.
unsafe impl Send for OpusEnc {}

fn ctl_ok(r: i32, what: &str) -> Result<(), String> {
    if r == 0 {
        Ok(())
    } else {
        Err(format!("Opus encoder refused {what}: {r}"))
    }
}

impl OpusEnc {
    /// An encoder for what the PC decodes: 48 kHz, mono or stereo.
    pub(crate) fn new(sample_rate: u32, channels: u32) -> Result<Self, String> {
        if sample_rate != SAMPLE_RATE || !(1..=2).contains(&channels) {
            return Err(format!("no Opus for {sample_rate} Hz, {channels} channels"));
        }
        let mut err = 0;
        // SAFETY: `err` outlives the call; rate and channel count were checked above.
        let st = unsafe {
            unsafe_libopus::opus_encoder_create(
                sample_rate as i32,
                channels as i32,
                unsafe_libopus::OPUS_APPLICATION_AUDIO,
                &mut err,
            )
        };
        if st.is_null() || err != 0 {
            return Err(format!("Opus encoder could not start: {err}"));
        }
        let enc = Self {
            st,
            channels: channels as usize,
            pending: Vec::with_capacity(PACKET_SAMPLES * 2 * channels as usize),
            timing: Timing::default(),
        };
        // SAFETY: `st` is the live encoder `enc` owns; each request takes one i32.
        // On an error `enc` is dropped, which destroys it.
        unsafe {
            ctl_ok(
                unsafe_libopus::opus_encoder_ctl!(
                    enc.st,
                    unsafe_libopus::OPUS_SET_BITRATE_REQUEST,
                    BITRATE
                ),
                "the bitrate",
            )?;
            ctl_ok(
                unsafe_libopus::opus_encoder_ctl!(
                    enc.st,
                    unsafe_libopus::OPUS_SET_VBR_REQUEST,
                    0i32
                ),
                "constant bitrate",
            )?;
        }
        Ok(enc)
    }

    /// Takes one capture frame (16-bit LE, interleaved, whole samples for every
    /// channel) and returns the packets it completed: one for every 20 ms.
    pub(crate) fn push(&mut self, pcm: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        if !pcm.len().is_multiple_of(2 * self.channels) {
            return Err(format!("a frame of {} bytes splits a sample", pcm.len()));
        }
        self.pending.extend(
            pcm.as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b)),
        );
        let per_packet = PACKET_SAMPLES * self.channels;
        let mut packets = Vec::new();
        let mut at = 0;
        while self.pending.len() - at >= per_packet {
            let mut out = vec![0u8; MAX_PACKET];
            let began = Instant::now();
            // SAFETY: `st` is the live encoder. The input holds PACKET_SAMPLES
            // samples for each channel the encoder was made with, and `out`
            // has the MAX_PACKET bytes the call is told it may write.
            let n = unsafe {
                unsafe_libopus::opus_encode(
                    self.st,
                    self.pending[at..].as_ptr(),
                    PACKET_SAMPLES as i32,
                    out.as_mut_ptr(),
                    MAX_PACKET as i32,
                )
            };
            let us = began.elapsed().as_micros() as u64;
            self.timing.packets += 1;
            self.timing.total_us += us;
            self.timing.max_us = self.timing.max_us.max(us);
            at += per_packet;
            if n <= 0 {
                self.pending.drain(..at);
                return Err(format!("Opus encoding failed: {n}"));
            }
            out.truncate(n as usize);
            packets.push(out);
        }
        self.pending.drain(..at);
        Ok(packets)
    }

    /// Encode times since the last call.
    pub(crate) fn take_timing(&mut self) -> Timing {
        std::mem::take(&mut self.timing)
    }
}

impl Drop for OpusEnc {
    fn drop(&mut self) {
        // SAFETY: `st` came from `opus_encoder_create` and is destroyed once, here.
        unsafe { unsafe_libopus::opus_encoder_destroy(self.st) };
    }
}

/// Shared with the session tests in `audio.rs`.
#[cfg(test)]
pub(crate) mod testing {
    /// The PC's decoder calls (`pb_platform_win::opus::OpusDec`), so these
    /// tests hear what the PC will.
    pub(crate) struct Dec(*mut unsafe_libopus::OpusDecoder);

    impl Dec {
        pub(crate) fn new() -> Self {
            let mut err = 0;
            let d = unsafe { unsafe_libopus::opus_decoder_create(48_000, 2, &mut err) };
            assert_eq!(err, 0);
            Self(d)
        }

        pub(crate) fn decode(&mut self, p: &[u8]) -> Vec<i16> {
            let mut pcm = vec![0i16; 5760 * 2];
            let n = unsafe {
                unsafe_libopus::opus_decode(
                    self.0,
                    p.as_ptr(),
                    p.len() as i32,
                    pcm.as_mut_ptr(),
                    5760,
                    0,
                )
            };
            assert!(n > 0, "the PC could not decode it: {n}");
            pcm.truncate(n as usize * 2);
            pcm
        }
    }

    impl Drop for Dec {
        fn drop(&mut self) {
            unsafe { unsafe_libopus::opus_decoder_destroy(self.0) };
        }
    }

    /// 10 ms of a stereo tone from sample `at`, peak 8000: one capture frame
    /// as the app hands it over (16-bit LE, interleaved).
    pub(crate) fn frame(at: usize) -> Vec<u8> {
        (at..at + 480)
            .flat_map(|i| {
                let v = ((i as f32 / 109.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
                [v, v]
            })
            .flat_map(i16::to_le_bytes)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{frame, Dec};
    use super::*;

    /// 10 ms that is hard to compress, like dense music: tones plus noise.
    fn dense(at: usize, seed: &mut u32) -> Vec<u8> {
        (at..at + 480)
            .flat_map(|i| {
                *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (*seed >> 16) as i16 / 8;
                let t = i as f32 / 48_000.0 * std::f32::consts::TAU;
                let v = ((t * 220.0).sin() + (t * 1760.0).sin() + (t * 7040.0).sin()) * 3000.0;
                [v as i16 + noise, (v * 0.7) as i16 - noise]
            })
            .flat_map(i16::to_le_bytes)
            .collect()
    }

    #[test]
    fn two_capture_frames_make_one_packet_the_pc_decodes_at_full_length() {
        let (mut e, mut d) = (OpusEnc::new(48_000, 2).unwrap(), Dec::new());
        let mut last = Vec::new();
        let mut packets = 0;
        for f in 0..40 {
            let out = e.push(&frame(f * 480)).unwrap();
            assert_eq!(
                out.len(),
                f % 2,
                "one packet for every second frame (frame {f})"
            );
            for p in out {
                last = d.decode(&p);
                assert_eq!(last.len(), 1920, "20 ms of stereo");
                packets += 1;
            }
        }
        assert_eq!(packets, 20);
        let peak = last.iter().map(|v| i32::from(*v).abs()).max().unwrap_or(0);
        assert!((6000..=10000).contains(&peak), "peak {peak}, sent 8000");
    }

    /// A phone at low volume hands over sound this quiet (the PC showed peaks near 190).
    #[test]
    fn quiet_sound_is_still_sound_on_the_pc() {
        let (mut e, mut d) = (OpusEnc::new(48_000, 2).unwrap(), Dec::new());
        let mut peak = 0;
        for f in 0..100usize {
            let quiet: Vec<u8> = (f * 480..f * 480 + 480)
                .flat_map(|i| {
                    let v = ((i as f32 / 109.0 * std::f32::consts::TAU).sin() * 190.0) as i16;
                    [v, v]
                })
                .flat_map(i16::to_le_bytes)
                .collect();
            for p in e.push(&quiet).unwrap() {
                peak = peak.max(
                    d.decode(&p)
                        .iter()
                        .map(|v| i32::from(*v).abs())
                        .max()
                        .unwrap_or(0),
                );
            }
        }
        assert!((120..=260).contains(&peak), "peak {peak}, sent 190");
    }

    #[test]
    fn packets_hold_the_constant_160_kbit_rate_of_androids_encoder() {
        let mut e = OpusEnc::new(48_000, 2).unwrap();
        let mut seed = 1;
        let mut sizes = Vec::new();
        for f in 0..100 {
            sizes.extend(
                e.push(&dense(f * 480, &mut seed))
                    .unwrap()
                    .iter()
                    .map(Vec::len),
            );
        }
        assert_eq!(sizes.len(), 50);
        // 160 kbit/s for 20 ms is 400 bytes.
        assert!(sizes.iter().all(|&n| n == 400), "{sizes:?}");
    }

    #[test]
    fn a_frame_that_splits_a_sample_is_refused() {
        let mut e = OpusEnc::new(48_000, 2).unwrap();
        assert!(e.push(&[0u8; 1919]).is_err(), "half a 16-bit sample");
        assert!(e.push(&[0u8; 1922]).is_err(), "half a stereo pair");
        assert_eq!(
            e.push(&[0u8; 1920]).unwrap().len(),
            0,
            "whole frames still work"
        );
    }

    #[test]
    fn only_formats_the_pc_decodes_are_accepted() {
        assert!(
            OpusEnc::new(44_100, 2).is_err(),
            "the PC takes Opus at 48 kHz only"
        );
        assert!(OpusEnc::new(48_000, 0).is_err());
        assert!(OpusEnc::new(48_000, 3).is_err());
        assert!(OpusEnc::new(48_000, 1).is_ok());
    }

    #[test]
    fn encode_times_are_counted_and_reset_when_read() {
        let mut e = OpusEnc::new(48_000, 2).unwrap();
        for f in 0..6 {
            e.push(&frame(f * 480)).unwrap();
        }
        let t = e.take_timing();
        assert_eq!(t.packets, 3);
        assert!(t.max_us >= t.total_us / 3, "{t:?}");
        assert_eq!(e.take_timing().packets, 0, "a read starts the next window");
    }

    #[test]
    #[ignore = "timing, run with a release profile"]
    fn encoding_dense_music_is_far_faster_than_real_time() {
        let mut e = OpusEnc::new(48_000, 2).unwrap();
        let mut seed = 1;
        let frames: Vec<Vec<u8>> = (0..1000).map(|f| dense(f * 480, &mut seed)).collect();
        let t = std::time::Instant::now();
        let mut packets = 0;
        for f in &frames {
            packets += e.push(f).unwrap().len();
        }
        let per = t.elapsed() / 500;
        eprintln!("encode {per:?} per 20 ms packet");
        assert_eq!(packets, 500);
        assert!(per.as_millis() < 5, "{per:?}");
    }
}
