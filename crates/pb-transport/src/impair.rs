//! Test-only impairment of arriving audio packets, for comparing two playout rules on the same bad link. Built only
//! with the `test-hooks` feature (never in a build users get) and for unit tests.
//!
//! It acts after this end has received a packet: the sender sees no loss, its congestion window does not move, and
//! the control channel keeps running. It can judge what the receiver does with late, missing and bunched packets;
//! it cannot judge anything on the sending side.
//!
//! The script is read from `audio-impair.txt` next to the executable, one rule per line, `#` starts a comment:
//! - `drop every N`: drop every packet whose sequence number is a non-zero multiple of N.
//! - `burst every T len K`: every T ms of the session, drop the next K packets.
//! - `stall every T ms D`: every T ms of the session, hold every packet that arrives in the next D ms; they all
//!   arrive together with the first packet after the stall, as after a real Wi-Fi stall. A stall therefore ends with
//!   the first packet that arrives after it, up to one packet interval (20 ms) late.
//! - `replay FILE`: the stalls and losses of a recorded session (see `record`), at the same times.
//! - `record`: write `seq sent_ms arrival_ms` for every packet as it arrived, before any impairment, to
//!   `audio-trace-<unix ms>.txt` next to the executable.
//! - `playout clock`: the PC conceals on the clock (pb_platform_win::conceal), off otherwise: it failed its A/B on
//!   2026-11-15 and stays a test-only option (read by the tray).
//! - `link down at T`: T ms into the first share, the PC ends it as a dead link (as after 45 s of heartbeat
//!   silence: `AudioEvent::LinkDown`, close code 408), once per run, so the resume can be checked on a real phone
//!   without cutting the link (read by the tray).

use std::collections::HashSet;

/// File next to the executable that holds the script.
pub const SCRIPT_FILE: &str = "audio-impair.txt";
/// A gap between two arrivals this long or longer in a recorded trace is replayed as a stall.
pub const REPLAY_STALL_MS: u64 = 40;

/// What happens to an arriving packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admit {
    /// On to the receiver now (after any packets being held).
    Pass,
    /// Thrown away, as if lost on the air.
    Drop,
    /// Kept until the first packet that passes.
    Hold,
}

/// A parsed script; see the module notes.
#[derive(Debug, Default)]
pub struct Impair {
    drop_every: Option<u32>,
    /// (every ms, packets)
    burst: Option<(u64, u32)>,
    next_burst_ms: u64,
    burst_left: u32,
    /// (every ms, length ms)
    stall_every: Option<(u64, u64)>,
    /// Replayed stalls, `[start, end)` in ms of the session.
    stalls: Vec<(u64, u64)>,
    /// Replayed losses, counted from the session's first packet.
    drops: HashSet<u32>,
    first_seq: Option<u32>,
    /// Whether to record arrivals.
    pub record: bool,
    /// Whether the PC conceals on the clock (test-only; off by default).
    pub playout_clock: bool,
    /// ms into the share at which the PC ends it as a dead link.
    pub link_down_at: Option<u64>,
}

fn number<T: std::str::FromStr>(word: Option<&str>, line: &str) -> Result<T, String> {
    word.and_then(|w| w.parse().ok())
        .ok_or_else(|| format!("bad number in {line:?}"))
}

impl Impair {
    /// Parses `text`. `read` loads the file a `replay` line names.
    pub fn from_script(
        text: &str,
        read: impl Fn(&str) -> Result<String, String>,
    ) -> Result<Impair, String> {
        let mut imp = Impair::default();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let w: Vec<&str> = line.split_whitespace().collect();
            match w.as_slice() {
                ["drop", "every", n] => {
                    let n: u32 = number(Some(n), line)?;
                    if n == 0 {
                        return Err(format!("{line:?}: N must be at least 1"));
                    }
                    imp.drop_every = Some(n);
                }
                ["burst", "every", t, "len", k] => {
                    let every: u64 = number(Some(t), line)?;
                    if every == 0 {
                        return Err(format!("{line:?}: T must be at least 1"));
                    }
                    imp.burst = Some((every, number(Some(k), line)?));
                    imp.next_burst_ms = every;
                }
                ["stall", "every", t, "ms", d] => {
                    let every: u64 = number(Some(t), line)?;
                    let len: u64 = number(Some(d), line)?;
                    if every == 0 || len >= every {
                        return Err(format!("{line:?}: needs 0 < D < T"));
                    }
                    imp.stall_every = Some((every, len));
                }
                ["replay", ..] => {
                    let path = line["replay".len()..].trim();
                    imp.add_trace(&read(path)?)?;
                }
                ["record"] => imp.record = true,
                ["playout", "clock"] => imp.playout_clock = true,
                ["link", "down", "at", t] => imp.link_down_at = Some(number(Some(t), line)?),
                _ => return Err(format!("unknown rule {line:?}")),
            }
        }
        Ok(imp)
    }

    /// Adds the losses and stalls of a recorded trace (`seq sent_ms arrival_ms` lines).
    fn add_trace(&mut self, text: &str) -> Result<(), String> {
        let mut rows = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut w = line.split_whitespace();
            let seq: u32 = number(w.next(), line)?;
            let _sent: u64 = number(w.next(), line)?;
            let at: u64 = number(w.next(), line)?;
            rows.push((seq, at));
        }
        let Some(first) = rows.iter().map(|r| r.0).min() else {
            return Err("the trace has no packets".into());
        };
        let last = rows.iter().map(|r| r.0).max().unwrap_or(first);
        let seen: HashSet<u32> = rows.iter().map(|r| r.0).collect();
        self.drops.extend(
            (first..=last)
                .filter(|s| !seen.contains(s))
                .map(|s| s - first),
        );
        rows.sort_by_key(|r| r.1);
        for pair in rows.windows(2) {
            let (before, after) = (pair[0].1, pair[1].1);
            if after - before >= REPLAY_STALL_MS {
                self.stalls.push((before + 1, after));
            }
        }
        Ok(())
    }

    fn stalled(&self, now_ms: u64) -> bool {
        let periodic = self
            .stall_every
            .is_some_and(|(every, len)| now_ms >= every && now_ms % every < len);
        periodic || self.stalls.iter().any(|&(a, b)| a <= now_ms && now_ms < b)
    }

    /// What to do with packet `seq`, arriving `now_ms` into the session.
    pub fn admit(&mut self, seq: u32, now_ms: u64) -> Admit {
        let first = *self.first_seq.get_or_insert(seq);
        if self.drops.contains(&seq.wrapping_sub(first)) {
            return Admit::Drop;
        }
        if self
            .drop_every
            .is_some_and(|n| seq != 0 && seq.is_multiple_of(n))
        {
            return Admit::Drop;
        }
        if let Some((every, len)) = self.burst {
            while now_ms >= self.next_burst_ms {
                self.burst_left = len;
                self.next_burst_ms += every;
            }
            if self.burst_left > 0 {
                self.burst_left -= 1;
                return Admit::Drop;
            }
        }
        if self.stalled(now_ms) {
            Admit::Hold
        } else {
            Admit::Pass
        }
    }
}

/// The script next to the executable: `None` when there is no such file, else the parsed script and its text.
#[cfg(feature = "test-hooks")]
pub fn from_exe_dir() -> Option<Result<(Impair, String), String>> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let text = std::fs::read_to_string(dir.join(SCRIPT_FILE)).ok()?;
    let read = |p: &str| {
        let path = std::path::Path::new(p);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            dir.join(path)
        };
        std::fs::read_to_string(&path).map_err(|e| format!("replay {}: {e}", path.display()))
    };
    Some(Impair::from_script(&text, read).map(|i| (i, text.trim().replace(['\r', '\n'], "; "))))
}

/// A line for the log at the start of a share when a script is in place.
#[cfg(feature = "test-hooks")]
pub fn banner() -> Option<String> {
    Some(match from_exe_dir()? {
        Ok((_, text)) => format!("AUDIO impairment ON: {text}"),
        Err(e) => format!("AUDIO impairment script refused, none applied: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(text: &str) -> Impair {
        Impair::from_script(text, |_| Err("no files here".into())).unwrap()
    }

    #[test]
    fn a_stall_holds_every_packet_in_its_window_and_passes_the_rest() {
        let mut i = script("stall every 20000 ms 300");
        assert_eq!(
            i.admit(1, 300),
            Admit::Pass,
            "no stall before the first period"
        );
        assert_eq!(i.admit(2, 19_999), Admit::Pass);
        assert_eq!(i.admit(3, 20_000), Admit::Hold);
        assert_eq!(i.admit(4, 20_299), Admit::Hold);
        assert_eq!(i.admit(5, 20_300), Admit::Pass);
        assert_eq!(i.admit(6, 40_100), Admit::Hold, "and again every 20 s");
    }

    #[test]
    fn drop_every_n_drops_the_multiples_of_n() {
        let mut i = script("drop every 50");
        let dropped: Vec<u32> = (0..=150)
            .filter(|&s| i.admit(s, u64::from(s) * 20) == Admit::Drop)
            .collect();
        assert_eq!(dropped, vec![50, 100, 150]);
    }

    #[test]
    fn a_burst_drops_the_next_k_packets_each_period() {
        let mut i = script("burst every 1000 len 3");
        let dropped: Vec<u32> = (0..120)
            .filter(|&s| i.admit(s, u64::from(s) * 20) == Admit::Drop)
            .collect();
        assert_eq!(dropped, vec![50, 51, 52, 100, 101, 102]);
    }

    #[test]
    fn a_replayed_trace_drops_what_was_lost_and_stalls_where_it_stalled() {
        // Packets every 20 ms; seq 15 never came; 17 and 18 arrived together 300 ms late.
        let mut trace = String::from("# seq sent_ms arrival_ms\n");
        for s in 10u32..20 {
            let at = match s {
                15 => continue,
                17 | 18 => 1_380,
                _ => 1_000 + u64::from(s - 10) * 20,
            };
            trace += &format!("{s} {} {at}\n", u64::from(s) * 20);
        }
        let mut i = Impair::from_script("replay t.txt", |p| {
            assert_eq!(p, "t.txt");
            Ok(trace.clone())
        })
        .unwrap();
        // A new session, numbered from 500, at the recorded times.
        assert_eq!(i.admit(500, 1_000), Admit::Pass);
        assert_eq!(i.admit(505, 1_100), Admit::Drop, "the lost packet");
        assert_eq!(i.admit(506, 1_120), Admit::Pass);
        assert_eq!(i.admit(507, 1_140), Admit::Hold, "inside the stall");
        assert_eq!(i.admit(508, 1_379), Admit::Hold);
        assert_eq!(
            i.admit(509, 1_380),
            Admit::Pass,
            "the stall ends with the burst"
        );
    }

    #[test]
    fn comments_and_blank_lines_are_skipped_and_record_is_a_rule() {
        let i = script("# A/B arm\n\nrecord   # keep a trace\nplayout clock\n");
        assert!(i.record && i.playout_clock);
        assert!(!script("record").playout_clock, "off unless asked");
    }

    /// Device check for resume after a dead link without cutting the link: the PC ends its share as a dead link.
    #[test]
    fn link_down_at_t_is_a_rule() {
        assert_eq!(script("link down at 60000").link_down_at, Some(60_000));
        assert_eq!(script("record").link_down_at, None);
    }

    #[test]
    fn a_wrong_script_is_refused_with_the_line() {
        let bad = |t: &str| Impair::from_script(t, |_| Ok(String::new())).unwrap_err();
        assert!(bad("stall every 300 ms 300").contains("0 < D < T"));
        assert!(bad("drop every 0").contains("at least 1"));
        assert!(bad("drop sometimes").contains("unknown rule"));
        assert!(bad("burst every x len 3").contains("bad number"));
        assert!(bad("replay empty.txt").contains("no packets"));
    }
}
