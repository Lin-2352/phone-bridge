//! The PC timeline: a record of what moved between this PC and its phones.
//! Never stored: copied text that was not sent on purpose, picture bytes, file
//! contents, notification titles or bodies. Notifications keep the app name
//! only. A text sent on purpose is kept sealed on its own entry.
//!
//! The file is `timeline.sealed` in the tray dir, `wrap(encode(entries))` with
//! the same sealing the identity uses. Rewrites are atomic and at most once a
//! second, plus on exit. `encode` / `parse` / `prune` / `summary` are pure.
#![allow(unsafe_code)] // only `replace`'s MoveFileExW, below.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use pb_identity::vault::SeedWrapper;

pub const FILE: &str = "timeline.sealed";
/// Beside [`FILE`] while this PC is known to have no lock.
const NO_LOCK: &str = "no_lock";
const HEADER: &str = "tl1";
pub const MAX_ENTRIES: usize = 1000;
pub const MAX_AGE_SECS: u64 = 30 * 24 * 3600;
/// How many kept texts, and how many bytes of them sealed (that is what every save rewrites).
pub const TEXT_MAX: usize = 5000;
pub const TEXT_BYTES: usize = 8 << 20;

/// "Keep message text for".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    UntilClose,
    Week,
    Month,
    Forever,
}

impl Keep {
    /// As saved in settings.txt; anything unknown is the default, 7 days.
    pub fn from_index(i: u8) -> Keep {
        match i {
            0 => Keep::UntilClose,
            2 => Keep::Month,
            3 => Keep::Forever,
            _ => Keep::Week,
        }
    }

    fn secs(self) -> Option<u64> {
        match self {
            Keep::Week => Some(7 * 24 * 3600),
            Keep::Month => Some(MAX_AGE_SECS),
            Keep::UntilClose | Keep::Forever => None,
        }
    }
}
const WRITE_EVERY: Duration = Duration::from_secs(1);

/// How long to wait before the next write after `failures` failed ones
/// in a row.
pub fn retry_after(failures: u32) -> Duration {
    const CAP: Duration = Duration::from_secs(60);
    match failures {
        0 => WRITE_EVERY,
        n => WRITE_EVERY
            .checked_mul(1u32.checked_shl(n - 1).unwrap_or(u32::MAX))
            .map_or(CAP, |d| d.min(CAP)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    ClipText,
    ClipImage,
    Notification,
    /// An audio session; `chars` holds its length in seconds.
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    ToPhone,
    ToPc,
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Which row this is while Relay runs: given when the entry is made or loaded, never saved.
    pub id: u32,
    pub kind: Kind,
    pub dir: Dir,
    pub peer: String,
    /// Which phone, as hex: two can share a name. None in entries saved before this was kept.
    pub peer_id: Option<String>,
    /// Unix seconds.
    pub at: u64,
    pub name: Option<String>,
    pub size: Option<u64>,
    pub path: Option<String>,
    pub chars: Option<u32>,
    pub dims: Option<(u32, u32)>,
    pub app: Option<String>,
    /// A text sent on purpose, as plain text: on an entry just made, and on a screen's copy while it may show.
    /// [`Store::add`] seals it into `kept`.
    pub said: Option<std::sync::Arc<str>>,
    /// The same text sealed: what the history holds and writes.
    pub kept: Option<std::sync::Arc<[u8]>>,
}

/// Two entries are the same record whatever row each is.
impl PartialEq for Entry {
    fn eq(&self, o: &Self) -> bool {
        (
            self.kind, self.dir, self.at, &self.peer, &self.name, &self.path,
        ) == (o.kind, o.dir, o.at, &o.peer, &o.name, &o.path)
            && (self.size, self.chars, self.dims, &self.app, &self.said)
                == (o.size, o.chars, o.dims, &o.app, &o.said)
            && self.kept == o.kept
            && self.peer_id == o.peer_id
    }
}

impl Eq for Entry {}

pub(crate) fn next_id() -> u32 {
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn blank(kind: Kind, dir: Dir, peer: &str) -> Entry {
    Entry {
        id: next_id(),
        kind,
        dir,
        peer: peer.to_owned(),
        peer_id: None,
        at: now_unix(),
        name: None,
        size: None,
        path: None,
        chars: None,
        dims: None,
        app: None,
        said: None,
        kept: None,
    }
}

impl Entry {
    /// This entry with the text itself, for one that was sent on purpose.
    pub fn saying(mut self, text: &str) -> Self {
        self.said = Some(text.into());
        self
    }
}

pub fn file_entry(peer: &str, dir: Dir, name: &str, size: u64, path: Option<&Path>) -> Entry {
    Entry {
        name: Some(name.to_owned()),
        size: Some(size),
        path: path.map(|p| p.to_string_lossy().into_owned()),
        ..blank(Kind::File, dir, peer)
    }
}

/// Which texts were one web address (by entry id), so History can tell without opening them.
static LINKS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

pub fn was_link(id: u32) -> bool {
    LINKS.lock().is_ok_and(|v| v.contains(&id))
}

/// A text that is one web address.
pub fn is_link(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with("https://") || t.starts_with("http://")) && !t.contains(char::is_whitespace)
}

/// Takes the text only to count its characters; the text itself is dropped.
/// A sensitive clip (a password) keeps not even its length.
pub fn clip_text_entry(peer: &str, dir: Dir, text: &str, sensitive: bool) -> Entry {
    let entry = Entry {
        chars: (!sensitive).then(|| text.chars().count().min(u32::MAX as usize) as u32),
        ..blank(Kind::ClipText, dir, peer)
    };
    if !sensitive && is_link(text) {
        note_link(entry.id);
    }
    entry
}

fn note_link(id: u32) {
    if let Ok(mut v) = LINKS.lock() {
        if v.len() >= MAX_ENTRIES + TEXT_MAX {
            v.remove(0);
        }
        v.push(id);
    }
}

/// The sealed text's column: `l` for a web address or `t`, then the bytes in hex.
fn kept_column(link: bool, sealed: &[u8]) -> String {
    // By table: 16 MB of `write!` per save was too slow.
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut o = String::with_capacity(1 + sealed.len() * 2);
    o.push(if link { 'l' } else { 't' });
    for b in sealed {
        o.push(HEX[usize::from(b >> 4)] as char);
        o.push(HEX[usize::from(b & 15)] as char);
    }
    o
}

fn parse_kept(f: &str) -> Option<(bool, std::sync::Arc<[u8]>)> {
    let link = match f.as_bytes().first()? {
        b'l' => true,
        b't' => false,
        _ => return None,
    };
    let hex = f.as_bytes().get(1..)?;
    if hex.is_empty() || hex.len() % 2 != 0 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16);
    let bytes: Option<Vec<u8>> = hex
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| Some((digit(p[0])? * 16 + digit(p[1])?) as u8))
        .collect();
    Some((link, bytes?.into()))
}

/// Keeps the PNG's size and dimensions (IHDR), never its bytes.
pub fn clip_image_entry(peer: &str, dir: Dir, png: &[u8]) -> Entry {
    let dims = (png.len() >= 24 && png.starts_with(b"\x89PNG\r\n\x1a\n"))
        .then(|| {
            let be = |i: usize| u32::from_be_bytes([png[i], png[i + 1], png[i + 2], png[i + 3]]);
            (be(16), be(20))
        })
        .filter(|&(w, h)| w > 0 && h > 0);
    Entry {
        size: Some(png.len() as u64),
        dims,
        ..blank(Kind::ClipImage, dir, peer)
    }
}

/// Who a notification row names: the session's device name.
pub fn notification_peer(name: &str) -> &str {
    if name.trim().is_empty() {
        "your phone"
    } else {
        name
    }
}

/// The source app's name only: never the title or text.
pub fn notification_entry(peer: &str, app: &str) -> Entry {
    Entry {
        app: Some(app.to_owned()),
        ..blank(Kind::Notification, Dir::ToPc, peer)
    }
}

/// A finished audio session: who, which way, how long. Never any audio.
/// `name` is the session title; the length goes in `chars`.
pub fn audio_entry(peer: &str, dir: Dir, title: &str, secs: u64) -> Entry {
    Entry {
        name: Some(title.to_owned()),
        chars: Some(secs.min(u64::from(u32::MAX)) as u32),
        ..blank(Kind::Audio, dir, peer)
    }
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c => o.push(c),
        }
    }
    o
}

fn unesc(s: &str) -> Result<String, String> {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('\\') => o.push('\\'),
            Some('t') => o.push('\t'),
            Some('n') => o.push('\n'),
            Some('r') => o.push('\r'),
            _ => return Err("bad escape".into()),
        }
    }
    Ok(o)
}

/// A string field: empty = absent, `=text` = present (so "" survives).
fn opt_s(v: &Option<String>) -> String {
    v.as_deref()
        .map_or(String::new(), |s| format!("={}", esc(s)))
}

fn opt_n<T: ToString>(v: Option<T>) -> String {
    v.map_or(String::new(), |n| n.to_string())
}

fn parse_opt_s(f: &str) -> Result<Option<String>, String> {
    match f.strip_prefix('=') {
        Some(s) => unesc(s).map(Some),
        None if f.is_empty() => Ok(None),
        None => Err("bad text field".into()),
    }
}

fn parse_opt_n<T: std::str::FromStr>(f: &str) -> Result<Option<T>, String> {
    if f.is_empty() {
        Ok(None)
    } else {
        f.parse().map(Some).map_err(|_| "bad number".to_string())
    }
}

/// `tl1` header, then one tab-separated line per entry:
/// kind, dir, at, peer, name, size, path, chars, width, height, app, then the phone's id when it is known, then the
/// sealed text when one is kept (the id column is then there too, empty if unknown).
/// Going back: a Relay from before a column skips the lines that have it, and drops them at its next write.
#[cfg(test)]
pub fn encode(v: &[Entry]) -> Vec<u8> {
    encode_with(v, true)
}

/// `texts`: whether the sealed texts are written too.
fn encode_with(v: &[Entry], texts: bool) -> Vec<u8> {
    let mut o = String::from(HEADER);
    o.push('\n');
    for e in v {
        let kind = match e.kind {
            Kind::File => "F",
            Kind::ClipText => "T",
            Kind::ClipImage => "I",
            Kind::Notification => "N",
            Kind::Audio => "A",
        };
        let dir = match e.dir {
            Dir::ToPhone => "p",
            Dir::ToPc => "c",
        };
        let cols = [
            kind.to_owned(),
            dir.to_owned(),
            e.at.to_string(),
            esc(&e.peer),
            opt_s(&e.name),
            opt_n(e.size),
            opt_s(&e.path),
            opt_n(e.chars),
            opt_n(e.dims.map(|d| d.0)),
            opt_n(e.dims.map(|d| d.1)),
            opt_s(&e.app),
        ];
        o.push_str(&cols.join("\t"));
        let kept = e.kept.as_deref().filter(|_| texts);
        if e.peer_id.is_some() || kept.is_some() {
            o.push('\t');
            o.push_str(&esc(e.peer_id.as_deref().unwrap_or_default()));
        }
        if let Some(k) = kept {
            o.push('\t');
            o.push_str(&kept_column(was_link(e.id), k));
        }
        o.push('\n');
    }
    o.into_bytes()
}

/// Strict: the first bad line fails it. (The store uses [`parse_lossy`].)
#[cfg(test)]
pub fn parse(b: &[u8]) -> Result<Vec<Entry>, String> {
    let (v, bad) = parse_lossy(b)?;
    match bad.into_iter().next() {
        Some(e) => Err(e),
        None => Ok(v),
    }
}

/// Keeps every line that parses and reports why each other one was skipped. Only a bad header
/// (not UTF-8, unknown version) fails the whole file, so one odd line (another build's row kind,
/// a hand edit) never costs the rest of the history.
pub fn parse_lossy(b: &[u8]) -> Result<(Vec<Entry>, Vec<String>), String> {
    let text = std::str::from_utf8(b).map_err(|_| "not UTF-8".to_string())?;
    let mut lines = text.split('\n');
    if lines.next() != Some(HEADER) {
        return Err("unknown version".into());
    }
    let mut out = Vec::new();
    let mut bad = Vec::new();
    for line in lines.filter(|l| !l.is_empty()) {
        match parse_line(line) {
            Ok(e) => out.push(e),
            Err(e) => bad.push(e),
        }
    }
    Ok((out, bad))
}

fn parse_line(line: &str) -> Result<Entry, String> {
    let f: Vec<&str> = line.split('\t').collect();
    if !(11..=13).contains(&f.len()) {
        return Err("wrong field count".into());
    }
    let kind = match f[0] {
        "F" => Kind::File,
        "T" => Kind::ClipText,
        "I" => Kind::ClipImage,
        "N" => Kind::Notification,
        "A" => Kind::Audio,
        _ => return Err("bad kind".into()),
    };
    let dir = match f[1] {
        "p" => Dir::ToPhone,
        "c" => Dir::ToPc,
        _ => return Err("bad direction".into()),
    };
    let dims = match (parse_opt_n::<u32>(f[8])?, parse_opt_n::<u32>(f[9])?) {
        (Some(w), Some(h)) => Some((w, h)),
        (None, None) => None,
        _ => return Err("half a size".into()),
    };
    let id = next_id();
    // A text column that does not read is dropped; the entry stays.
    let kept = f.get(12).and_then(|k| parse_kept(k)).map(|(link, k)| {
        if link {
            note_link(id);
        }
        k
    });
    Ok(Entry {
        id,
        kind,
        dir,
        at: f[2].parse().map_err(|_| "bad time".to_string())?,
        peer: unesc(f[3])?,
        peer_id: f
            .get(11)
            .filter(|id| !id.is_empty())
            .map(|id| unesc(id))
            .transpose()?,
        name: parse_opt_s(f[4])?,
        size: parse_opt_n(f[5])?,
        path: parse_opt_s(f[6])?,
        chars: parse_opt_n(f[7])?,
        dims,
        app: parse_opt_s(f[10])?,
        said: None,
        kept,
    })
}

#[cfg(test)]
mod peer_id_tests {
    use super::*;

    #[test]
    fn the_phones_id_is_saved_and_older_lines_still_load() {
        let mut e = clip_text_entry("Pixel 8", Dir::ToPc, "x", false);
        e.peer_id = Some("ab12".into());
        assert_eq!(parse(&encode(&[e.clone()])).unwrap(), [e]);
        let old = parse(b"tl1\nT\tc\t5\tPixel 8\t\t\t\t1\t\t\t\n").unwrap();
        assert_eq!(old[0].peer_id, None);
    }
}

/// Newest first. An entry with a kept text stays until that text's own time is up (`keep`), the newest
/// [`TEXT_MAX`] or [`TEXT_BYTES`] of them; then its text goes. Every other entry: 30 days and the newest 1,000.
pub fn prune(v: &mut Vec<Entry>, now: u64, keep: Keep) -> bool {
    let oldest = now.saturating_sub(MAX_AGE_SECS);
    let first_text = keep.secs().map_or(0, |s| now.saturating_sub(s));
    v.sort_by_key(|e| std::cmp::Reverse(e.at)); // stable: ties keep their order
    let (mut texts, mut bytes, mut others, mut full) = (0, 0, 0, false);
    let (len, mut stripped) = (v.len(), false);
    v.retain_mut(|e| {
        if let Some(k) = &e.kept {
            full |= texts >= TEXT_MAX || bytes + k.len() > TEXT_BYTES;
            if !full && e.at >= first_text {
                texts += 1;
                bytes += k.len();
                return true;
            }
            e.kept = None;
            stripped = true;
        }
        let stays = e.at >= oldest && others < MAX_ENTRIES;
        others += usize::from(stays);
        stays
    });
    stripped || v.len() != len
}

fn human_size(n: u64) -> String {
    crate::transfers::fmt_bytes(n)
}

pub fn summary(e: &Entry) -> String {
    match e.kind {
        Kind::File => {
            let name = e.name.as_deref().unwrap_or("File");
            match e.size {
                Some(s) => format!("{name}, {}", human_size(s)),
                None => name.to_owned(),
            }
        }
        Kind::ClipText => match e.chars {
            Some(1) => "Text, 1 character".into(),
            Some(n) => format!("Text, {n} characters"),
            None => "Text".into(),
        },
        Kind::ClipImage => {
            let mut s = String::from("Picture");
            if let Some((w, h)) = e.dims {
                s += &format!(", {w} \u{d7} {h}");
            }
            if let Some(n) = e.size {
                s += &format!(", {}", human_size(n));
            }
            s
        }
        Kind::Notification => format!("{} notification", e.app.as_deref().unwrap_or("App")),
        Kind::Audio => {
            let title = e.name.as_deref().unwrap_or("Audio");
            match e.chars {
                Some(s) => format!(
                    "{title}, {}",
                    crate::audio_state::duration_text(u64::from(s))
                ),
                None => title.to_owned(),
            }
        }
    }
}

/// `.tmp` beside the target, flushed to disk, then swapped in so a crash
/// leaves the old file or the new one, never half of one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = tmp_path(path);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?; // FlushFileBuffers on Windows
    }
    let r = replace(&tmp, path);
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Where unreadable history files are kept: the first one and the latest one after it.
fn set_aside(path: &std::path::Path) -> [PathBuf; 2] {
    [".bad", ".bad2"].map(|end| {
        let mut p = path.as_os_str().to_owned();
        p.push(end);
        PathBuf::from(p)
    })
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".tmp");
    PathBuf::from(s)
}

#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    use windows::{
        core::HSTRING,
        Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        },
    };
    // SAFETY: both HSTRINGs are valid NUL-terminated wide strings that outlive the call.
    unsafe {
        MoveFileExW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|_| io::Error::last_os_error())
}

#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

/// The history file's writes, in order: each is numbered, and an older one never lands on a newer one.
#[derive(Default)]
struct Disk {
    last: Mutex<u64>,
    /// Background writes that failed and were not yet counted.
    failed: std::sync::atomic::AtomicU32,
}

impl Disk {
    fn write(&self, seq: u64, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut last = self.last.lock().unwrap_or_else(|p| p.into_inner());
        if seq > *last {
            write_atomic(path, bytes)?;
            *last = seq;
        }
        Ok(())
    }
}

pub struct Store {
    disk: std::sync::Arc<Disk>,
    /// The number of the newest write made or wiped.
    seq: u64,
    behind: Option<std::sync::mpsc::Sender<(u64, Vec<u8>)>>,
    /// A write was handed to the thread and not confirmed by one of our own since.
    unsure: bool,
    path: PathBuf,
    wrapper: Box<dyn SeedWrapper>,
    entries: Vec<Entry>,
    enabled: bool,
    keep: Keep,
    /// This PC has a lock; without one no text is written.
    lock: bool,
    /// The file could not be read (not just unsealed): never overwrite it this session.
    write_locked: bool,
    dirty: bool,
    /// Bumped whenever `entries` changes, so readers copy them only then.
    version: u64,
    last_write: Option<Instant>,
    /// Failed writes in a row (0 after a success); spaces out retries.
    pub(crate) write_failures: u32,
    /// Deleted entries while their undo time runs: already out of `entries` (and so of the file).
    removed: Vec<Entry>,
    log: Box<dyn Fn(&str) + Send>,
    pending_log: Vec<String>,
}

impl Store {
    pub fn open(dir: &Path, w: Box<dyn SeedWrapper>) -> Store {
        let path = dir.join(FILE);
        let _ = std::fs::remove_file(tmp_path(&path)); // a crash mid-write
        let mut s = Store {
            disk: Default::default(),
            seq: 0,
            behind: None,
            unsure: false,
            path,
            wrapper: w,
            entries: Vec::new(),
            enabled: true,
            // Nothing is dropped before the settings are in (`set_keep`).
            keep: Keep::Forever,
            // The last definite answer: a start over Remote Desktop gets none.
            lock: !dir.join(NO_LOCK).exists(),
            write_locked: false,
            dirty: false,
            version: 0,
            last_write: None,
            write_failures: 0,
            removed: Vec::new(),
            log: Box::new(|_| {}),
            pending_log: Vec::new(),
        };
        match std::fs::read(&s.path) {
            Ok(sealed) => {
                let parsed = s
                    .wrapper
                    .unwrap(&sealed)
                    .map_err(|e| e.to_string())
                    .and_then(|plain| parse_lossy(&plain));
                match parsed {
                    Ok((v, bad)) => {
                        if !bad.is_empty() {
                            s.pending_log.push(format!(
                                "TIMELINE skipped {} unreadable line(s), kept {}: {}",
                                bad.len(),
                                v.len(),
                                bad[0]
                            ));
                        }
                        s.entries = v;
                        s.dirty = prune(&mut s.entries, now_unix(), Keep::Forever);
                    }
                    Err(e) => {
                        // Keep the old file for a build that can read it; never delete history.
                        // A second one must not replace the first (a rename overwrites on Windows).
                        let [first, second] = set_aside(&s.path);
                        let bad = if first.exists() { second } else { first };
                        let kept = std::fs::rename(&s.path, bad).is_ok();
                        s.pending_log.push(format!(
                            "TIMELINE unreadable, starting empty (old file {}): {e}",
                            if kept {
                                "kept as .bad"
                            } else {
                                "left in place"
                            }
                        ));
                        if !kept {
                            s.write_locked = true;
                        }
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            // A sharing violation or similar: the history may be fine on disk.
            Err(e) => {
                s.write_locked = true;
                s.pending_log.push(format!("TIMELINE read failed: {e}"));
            }
        }
        s
    }

    /// Where `TIMELINE ...` lines go; messages queued during `open` come out now.
    pub fn set_logger(&mut self, f: impl Fn(&str) + Send + 'static) {
        for m in self.pending_log.drain(..) {
            f(&m);
        }
        self.log = Box::new(f);
    }

    /// Newest first.
    /// When the newest notification from `peer` was recorded (Unix seconds).
    pub fn newest_notification(&self, peer: &str) -> Option<u64> {
        self.entries
            .iter()
            .filter(|e| e.kind == Kind::Notification && e.peer == peer)
            .map(|e| e.at)
            .max()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Changes whenever `entries` does (add, prune, clear, history off).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The phone was renamed: its entries follow, so its conversation stays whole.
    pub fn relabel(&mut self, old: &str, new: &str) {
        for e in self.entries.iter_mut().filter(|e| e.peer == old) {
            e.peer = new.to_owned();
            self.dirty = true;
            self.version += 1;
        }
    }

    pub fn add(&mut self, mut e: Entry) {
        if !self.enabled {
            return;
        }
        if let Some(text) = e.said.take() {
            match self.wrapper.wrap(text.as_bytes()) {
                Ok(sealed) => {
                    if is_link(&text) && !was_link(e.id) {
                        note_link(e.id);
                    }
                    e.kept = Some(sealed.into());
                }
                Err(err) => (self.log)(&format!("TIMELINE couldn't keep a text: {err}")),
            }
        }
        self.entries.insert(0, e);
        prune(&mut self.entries, now_unix(), self.keep);
        self.dirty = true;
        self.version += 1;
    }

    /// `add` only marks the entry; the file is written by this (from the
    /// tray's 1 s timer) or by `flush`, never on the caller's thread.
    /// Writes if something changed and the last write was over a second ago.
    /// From now on `flush_if_due` leaves the writing to a thread: the caller is the one that draws.
    pub fn write_in_background(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel::<(u64, Vec<u8>)>();
        let (disk, path) = (self.disk.clone(), self.path.clone());
        std::thread::spawn(move || {
            while let Ok(mut job) = rx.recv() {
                // Only the newest of what piled up.
                while let Ok(newer) = rx.try_recv() {
                    job = newer;
                }
                if disk.write(job.0, &path, &job.1).is_err() {
                    disk.failed
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });
        self.behind = Some(tx);
    }

    /// Takes in the writes the thread could not do: their data is written again later.
    fn count_failures(&mut self) {
        let failed = self
            .disk
            .failed
            .swap(0, std::sync::atomic::Ordering::SeqCst);
        if failed > 0 {
            if self.write_failures == 0 {
                (self.log)("TIMELINE write failed");
            }
            self.write_failures = self.write_failures.saturating_add(failed);
            self.dirty = true;
        }
    }

    pub fn flush_if_due(&mut self, now: Instant) {
        self.count_failures();
        if self.dirty
            && self.last_write.is_none_or(|t| {
                now.saturating_duration_since(t) >= retry_after(self.write_failures)
            })
        {
            self.write_at(now, true);
        }
    }

    /// An add is not written yet and could be (the tray's timer runs
    /// only while this or a window needs it).
    pub fn wants_flush(&self) -> bool {
        self.dirty && self.enabled && !self.write_locked
    }

    pub fn flush(&mut self) {
        self.count_failures();
        // At quit: what the thread was handed may not be written when the process ends.
        self.dirty |= self.unsure;
        self.write_at(Instant::now(), false);
    }

    /// Writes now; `now` is when (the back-off counts from it).
    fn write_at(&mut self, now: Instant, may_wait: bool) {
        if !self.dirty || !self.enabled || self.write_locked {
            return;
        }
        self.last_write = Some(now);
        self.seq += 1;
        let r = self
            .wrapper
            .wrap(&encode_with(&self.entries, self.writes_texts()))
            .and_then(|sealed| match self.behind.as_ref().filter(|_| may_wait) {
                Some(tx) => {
                    self.unsure = true;
                    tx.send((self.seq, sealed))
                        .map_err(|_| io::Error::other("the history writer stopped"))
                }
                None => {
                    self.disk.write(self.seq, &self.path, &sealed)?;
                    self.unsure = false;
                    Ok(())
                }
            });
        match r {
            Ok(()) => {
                self.dirty = false;
                self.write_failures = 0;
            }
            // The data stays in memory; `flush_if_due` tries again later
            // and later (`retry_after`). One line per failure streak.
            Err(e) => {
                if self.write_failures == 0 {
                    (self.log)(&format!("TIMELINE write failed: {e}"));
                }
                self.write_failures = self.write_failures.saturating_add(1);
            }
        }
    }

    fn writes_texts(&self) -> bool {
        self.lock && self.keep != Keep::UntilClose
    }

    /// "Keep message text for" changed: a shorter choice deletes at once, from disk too.
    pub fn set_keep(&mut self, keep: Keep) {
        if self.keep == keep {
            return;
        }
        self.keep = keep;
        let pruned = prune(&mut self.entries, now_unix(), keep);
        self.rewrite(pruned);
    }

    pub fn has_lock(&self) -> bool {
        self.lock
    }

    /// Whether this PC has a lock.
    pub fn set_lock(&mut self, lock: bool) {
        if self.lock != lock {
            self.lock = lock;
            let marker = self.path.with_file_name(NO_LOCK);
            let noted = if lock {
                std::fs::remove_file(marker)
            } else {
                write_atomic(&marker, b"")
            };
            if let Err(e) = noted {
                (self.log)(&format!("TIMELINE couldn't note the PC's lock: {e}"));
            }
            self.rewrite(false);
        }
    }

    /// What is over by `now` goes, from disk too: an idle PC prunes only when asked.
    pub fn expire(&mut self, now: u64) {
        if prune(&mut self.entries, now, self.keep) {
            self.rewrite(true);
        }
    }

    fn rewrite(&mut self, pruned: bool) {
        self.version += 1;
        if pruned || self.entries.iter().any(|e| e.kept.is_some()) {
            self.dirty = true;
            self.flush();
        }
    }

    /// The kept text of the entry `id`. One that does not open is dropped; the entry stays.
    pub fn open_text(&mut self, id: u32) -> Option<std::sync::Arc<str>> {
        let e = self.entries.iter_mut().find(|e| e.id == id)?;
        let opened = self.wrapper.unwrap(e.kept.as_deref()?);
        match opened.ok().and_then(|b| String::from_utf8(b).ok()) {
            Some(t) => Some(t.into()),
            None => {
                e.kept = None;
                self.dirty = true;
                self.version += 1;
                (self.log)("TIMELINE a kept text would not open and was dropped");
                None
            }
        }
    }

    /// Removes the entries `gone` says yes to (the Timeline's delete);
    /// returns how many.
    pub fn remove_where(&mut self, gone: impl Fn(&Entry) -> bool) -> usize {
        let (taken, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| gone(e));
        self.entries = kept;
        let n = taken.len();
        if n > 0 {
            self.removed.extend(taken);
            self.dirty = true;
            self.version += 1;
        }
        n
    }

    /// Puts back what `remove_where` took out (Undo).
    pub fn restore_removed(&mut self) {
        if !self.enabled || self.removed.is_empty() {
            return;
        }
        self.entries.append(&mut self.removed);
        prune(&mut self.entries, now_unix(), self.keep);
        self.dirty = true;
        self.version += 1;
    }

    /// The undo time passed: what was removed is gone for good.
    pub fn forget_removed(&mut self) {
        self.removed.clear();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.removed.clear();
        self.version += 1;
        self.dirty = false;
        self.write_locked = false; // the user asked for it gone
                                   // A write on its way must not bring it back: it is numbered below this wipe.
        self.seq += 1;
        self.unsure = false;
        let mut last = self.disk.last.lock().unwrap_or_else(|p| p.into_inner());
        *last = self.seq;
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(tmp_path(&self.path));
        // And the unreadable history an earlier start set aside: it is history too.
        for bad in set_aside(&self.path) {
            let _ = std::fs::remove_file(bad);
        }
    }

    /// Off clears and stops recording; on starts again.
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if !on {
            self.clear();
        }
    }
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

/// Opens the global store. Call once at startup.
pub fn init(
    dir: &Path,
    w: Box<dyn SeedWrapper>,
    keep_history: bool,
    keep_text: Keep,
    log: impl Fn(&str) + Send + 'static,
) {
    let mut s = Store::open(dir, w);
    s.set_logger(log);
    s.set_keep(keep_text);
    s.set_enabled(keep_history);
    s.flush(); // what was over at load, whatever the "keep" choice
    s.write_in_background();
    *STORE.lock().unwrap_or_else(|p| p.into_inner()) = Some(s);
}

/// Runs `f` on the global store; does nothing before `init`.
pub fn with(f: impl FnOnce(&mut Store)) {
    if let Some(s) = STORE.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        f(s);
    }
}

#[cfg(test)]
#[path = "timeline_tests.rs"]
mod tests;
