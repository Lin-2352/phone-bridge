//! AirDrop-style transfers over a session: offer, accept/decline, then the
//! file bytes on their own QUIC stream with an end-to-end SHA-256 check.
//!
//! Sender: [`Node::send_file`] / [`Node::send_text`] open a fresh session per
//! transfer. Receiver: the app's session loop calls [`receive_offer`] when an
//! [`Offer`] arrives. Files are written to `.<name>.partial-<random>` and only
//! renamed into place after the hash matches; any failure deletes the partial.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use pb_identity::PeerId;
use pb_protocol::control::{
    Batch, ControlMsg, FileHeader, Offer, OfferKind, OfferReply, TransferDone, MAX_CLIPBOARD_IMAGE,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::{tx, write_frame, Error, FrameReader, Node, Session};

/// Default largest file we accept (4 GiB); apps can pass a different cap.
pub const DEFAULT_MAX_FILE: u64 = 4 << 30;
/// How long a sender waits for the receiver's accept/decline.
pub const OFFER_TIMEOUT: Duration = Duration::from_secs(120);
const CHUNK: usize = 256 * 1024;

/// How long a receiver waits for the next bytes of a file: as long as the link itself is kept, so a Wi-Fi gap
/// the link survives does not end the file.
const STALL: Duration = crate::tuning::IDLE_TIMEOUT;

/// The next read size: what is left, at most `chunk`. Compared as `u64`, so
/// a remainder of 4 GiB or more is never cut to its low 32 bits on 32-bit.
fn chunk_len(remaining: u64, chunk: usize) -> usize {
    usize::try_from(remaining.min(chunk as u64)).unwrap_or(chunk)
}
/// Received bytes are hashed and written in batches of this size.
const BATCH: usize = 1024 * 1024;
/// Bytes, not characters: file systems limit names to 255 bytes (ext4) and
/// the partial file adds 26 more.
const MAX_NAME_BYTES: usize = 200;
/// Receiver close code: the file did not arrive intact or could not be saved.
pub(crate) const CLOSE_TRANSFER_FAILED: u32 = 400;
/// Receiver close code: its disk is full. Sent only to a sender with `batch`; an older one gets
/// [`CLOSE_TRANSFER_FAILED`], which it reports without trying again.
pub const CLOSE_NO_SPACE: u32 = 507;
/// The reason sent with [`CLOSE_TRANSFER_FAILED`] when the receiver could not write the file.
const REASON_NOT_SAVED: &[u8] = b"not saved";
/// Receiver close code: the file is saved under its final name. Not 0: the
/// QUIC stack also closes with 0 when a connection is dropped or the
/// endpoint shuts down, which must not read as success.
pub(crate) const CLOSE_SAVED: u32 = 200;

/// Close code of whichever side cancelled the transfer on purpose.
pub(crate) const CLOSE_CANCELLED: u32 = 300;
/// Close code of a sender that paused a transfer (Part 10): the connection ends but nothing is final. The receiver
/// reads it as a connection that went away, so a resumable receive keeps its partial for the Resume (an older
/// receiver sees an unknown code and does what it does for any lost link).
pub(crate) const CLOSE_PAUSED: u32 = 301;

/// Progress callback: `(bytes_done, bytes_total)`.
pub type Progress = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// Cancels one in-flight send or receive. Cloneable; any clone can cancel.
///
/// Cancelling is cooperative and clean: the transfer stops at its next wait
/// (connecting, waiting for the accept, each chunk), tells the other device
/// (the connection closes with a dedicated code, so it reports
/// [`Error::PeerCancelled`] instead of a transport error) and returns
/// [`Error::Cancelled`]. A cancelled receive deletes its partial file; only a
/// dropped link keeps one, for resuming (see `partials`).
#[derive(Clone, Default)]
pub struct Cancel(Arc<CancelInner>);

#[derive(Default)]
struct CancelInner {
    /// Set by [`Cancel::pause`] before the flag: the stop is a pause, not a final cancel.
    paused: std::sync::atomic::AtomicBool,
    flag: std::sync::atomic::AtomicBool,
    wake: tokio::sync::Notify,
}

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the transfer to stop. Safe from any thread, any number of times.
    pub fn cancel(&self) {
        self.0.flag.store(true, std::sync::atomic::Ordering::SeqCst);
        self.0.wake.notify_waiters();
    }

    /// Stop the transfer like [`Cancel::cancel`], but as a pause: the receiver is not told it was cancelled, so it
    /// keeps what it has and a later resumable send of the same file continues from there.
    pub fn pause(&self) {
        self.0
            .paused
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.cancel();
    }

    /// Whether the stop was a [`Cancel::pause`].
    pub fn is_paused(&self) -> bool {
        self.0.paused.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.flag.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Resolves once cancelled (immediately if it already was).
    pub async fn cancelled(&self) {
        loop {
            let notified = self.0.wake.notified();
            tokio::pin!(notified);
            // Registered before the flag check, so a cancel in between is not lost.
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

impl std::fmt::Debug for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cancel({})", self.is_cancelled())
    }
}

/// Optional extras of a transfer: progress reports and a cancel handle.
#[derive(Clone, Default)]
pub struct TransferOpts {
    pub progress: Option<Progress>,
    pub cancel: Option<Cancel>,
    /// Receiver: where to keep a partial file so a broken transfer can continue (needs the `resume` capability
    /// on both sides). `None` keeps the old behaviour: a failed receive deletes what it has.
    pub resume: Option<Resume>,
    /// Sender: this file's place in a batch. Sent only to a peer with `batch`; the receiver ignores it.
    pub batch: Option<Batch>,
    /// Sender: when the file was last changed (Unix seconds, 0 unknown). Sent like `batch`.
    pub modified: i64,
    /// Receiver: the offer is being refused because the disk has no room (a whole batch, say), so the sender is
    /// told that and not that the person said no.
    pub no_space: bool,
}

/// The receiver's partial-file store and a clock (unix seconds), shared by every transfer of the node.
#[derive(Clone)]
pub struct Resume {
    pub store: std::sync::Arc<std::sync::Mutex<crate::partials::PartialStore>>,
    pub now: fn() -> u64,
}

impl Resume {
    /// The store in `dir` (created if missing), private to the app, on the system clock.
    pub fn open(dir: &Path) -> std::io::Result<Self> {
        let store = crate::partials::PartialStore::open(dir, unix_now())?;
        Ok(Self {
            store: std::sync::Arc::new(std::sync::Mutex::new(store)),
            now: unix_now,
        })
    }
}

impl TransferOpts {
    pub fn new(progress: Option<Progress>, cancel: Option<Cancel>) -> Self {
        Self {
            progress,
            cancel,
            resume: None,
            batch: None,
            modified: 0,
            no_space: false,
        }
    }

    /// The same options with a partial-file store, so a broken receive is kept and can be continued.
    pub fn with_resume(mut self, resume: Resume) -> Self {
        self.resume = Some(resume);
        self
    }
}

/// Seconds since the Unix epoch (the clock [`Resume::now`] normally is).
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Run `f`, or give up with [`Error::Cancelled`] as soon as `cancel` fires.
async fn or_cancel<T>(
    cancel: &Option<Cancel>,
    f: impl std::future::Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    match cancel {
        None => f.await,
        Some(c) => tokio::select! {
            biased;
            _ = c.cancelled() => Err(Error::Cancelled),
            r = f => r,
        },
    }
}

/// What made a receive refuse a file before taking it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Over the size cap.
    OverCap,
    /// Not enough free space in the destination folder.
    NoSpace,
}

/// Whether a file of `size` bytes would be refused (cap, then disk space).
/// The same check [`receive_offer`] makes, so an app can warn first.
pub fn refusal(dir: &Path, size: u64, max_size: u64) -> Option<Refusal> {
    if size > max_size {
        Some(Refusal::OverCap)
    } else if !room_for(dir, size) {
        Some(Refusal::NoSpace)
    } else {
        None
    }
}

/// Whether [`receive_offer_with`] refuses `offer` whatever is answered: a kind this build does not know, or a size over
/// its cap or the disk. An app checks it before it asks, so nobody is asked a question whose answer does not count.
pub fn refused_anyway(offer: &Offer, dir: &Path, max_size: u64) -> bool {
    match OfferKind::try_from(offer.kind) {
        Ok(OfferKind::File) => refusal(dir, offer.size, max_size).is_some(),
        Ok(OfferKind::ClipboardImage) => offer.size > MAX_CLIPBOARD_IMAGE as u64,
        Ok(OfferKind::Text | OfferKind::Link) => false,
        Err(_) => true,
    }
}

/// A stream can stop (STOP_SENDING / reset) a moment before the close frame
/// that says why arrives: wait briefly for it, so a cancel is told apart
/// from a failure.
async fn settle(conn: &iroh::endpoint::Connection) {
    if conn.close_reason().is_none() {
        let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
    }
}

/// A failed write, with a full disk told apart.
pub(crate) fn disk(e: std::io::Error) -> Error {
    match e.kind() {
        std::io::ErrorKind::StorageFull => Error::NoSpace,
        _ => Error::Io(e.to_string()),
    }
}

/// What a sender says when the receiver closed with [`CLOSE_TRANSFER_FAILED`].
fn not_saved() -> Error {
    Error::Io("the other device could not save the file".into())
}

/// If the connection was closed by the other side's deliberate cancel.
fn peer_cancelled(conn: &iroh::endpoint::Connection) -> bool {
    matches!(
        conn.close_reason(),
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
            if c.error_code == CLOSE_CANCELLED.into()
    )
}

/// What a completed receive produced.
#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    /// A retry of a file already saved (its "saved" answer was lost): nothing new arrived.
    Again,
    File {
        path: PathBuf,
        size: u64,
    },
    Text(String),
    Link(String),
    /// A clipboard image (PNG bytes), kept in memory: never written to the
    /// receive folder.
    Image(Vec<u8>),
}

/// How a received file's name could hurt on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRisk {
    Normal,
    /// Runs code or mounts something when opened: always asked about.
    Risky,
    /// A shortcut type Explorer reads by itself (its icon can point at a
    /// remote share, which leaks the password hash): refused unless allowed.
    Shortcut,
}

const SHORTCUT_EXTS: &[&str] = &[
    "lnk",
    "url",
    "scf",
    "library-ms",
    "searchconnector-ms",
    "search-ms",
];
/// Files whose whole name Explorer reads by itself when a folder is shown (its icon path can point at a
/// remote share).
const SHORTCUT_NAMES: &[&str] = &["desktop.ini"];
const RISKY_EXTS: &[&str] = &[
    "exe",
    "msi",
    "msix",
    "appx",
    "com",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "hta",
    "jar",
    "reg",
    "cpl",
    "scr",
    "pif",
    "msc",
    "chm",
    "appref-ms",
    "settingcontent-ms",
    "iso",
    "img",
    "vhd",
    "vhdx",
    "xll",
    "dll",
    "sys",
    "ocx",
    "drv",
    "inf",
    "ws",
    "wsh",
    "wsc",
    "sct",
    "ps1xml",
    "psc1",
    "psd1",
    "application",
    "xbap",
    "gadget",
    "msp",
    "mst",
    "diagcab",
    "rdp",
    "website",
    "iqy",
    "slk",
    "jnlp",
    "hlp",
    "py",
    "pyw",
    "vb",
    "msixbundle",
    "appxbundle",
    "appinstaller",
    "theme",
    "themepack",
    "deskthemepack",
];

/// The class of `name` by the extension Windows acts on: case-insensitive,
/// after the trailing dots and spaces Windows drops ("a.exe." runs as "a.exe").
pub fn classify(name: &str) -> FileRisk {
    let trimmed = name.trim_end_matches(['.', ' ']);
    if SHORTCUT_NAMES.contains(&trimmed.to_ascii_lowercase().as_str()) {
        return FileRisk::Shortcut;
    }
    let Some((_, ext)) = trimmed.rsplit_once('.') else {
        return FileRisk::Normal;
    };
    let ext = ext.to_ascii_lowercase();
    if SHORTCUT_EXTS.contains(&ext.as_str()) {
        FileRisk::Shortcut
    } else if RISKY_EXTS.contains(&ext.as_str()) {
        FileRisk::Risky
    } else {
        FileRisk::Normal
    }
}

/// Whether one answer for a batch never covers `name`: what runs code (an Android package too) and shortcuts.
pub fn asked_alone(name: &str) -> bool {
    let name = sanitize_file_name(name);
    classify(&name) != FileRisk::Normal || name.to_ascii_lowercase().ends_with(".apk")
}

/// Make a sender-supplied name safe for any file system: no directories, no
/// `..`, no control or reserved characters, no Windows device names, no
/// trailing dots/spaces, bounded length. Never returns an empty name.
pub fn sanitize_file_name(raw: &str) -> String {
    // Keep only the last path component, whatever separator the sender used.
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = base
        .chars()
        // Bidi overrides would show `fdp.exe` reversed as `exe.pdf`.
        .filter(|c| !pb_identity::is_hidden_format(*c))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    s = s
        .trim()
        .trim_end_matches(['.', ' '])
        .trim_start_matches('.')
        .to_owned();
    if s.len() > MAX_NAME_BYTES {
        // Keep the extension when shortening; cut on a character boundary.
        let (stem, ext) = match s.rfind('.') {
            Some(i) if s.len() - i <= 16 => (s[..i].to_owned(), s[i..].to_owned()),
            _ => (s.clone(), String::new()),
        };
        let mut keep = MAX_NAME_BYTES - ext.len();
        while !stem.is_char_boundary(keep) {
            keep -= 1;
        }
        s = stem[..keep].to_owned() + &ext;
    }
    // Windows reserves these before the first dot, even with spaces after them.
    let stem_upper = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |p: &str| {
        let mut rest = stem_upper.strip_prefix(p).unwrap_or("").chars();
        matches!(
            (rest.next(), rest.next()),
            (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
        )
    };
    if matches!(
        stem_upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
    {
        s = format!("_{s}");
    }
    if s.is_empty() {
        s = "file".to_owned();
    }
    s
}

/// Most folder levels a batch may ask for.
pub const MAX_FOLDER_DEPTH: usize = 8;

/// A sender's folder as a relative path that stays below the save folder: empty, `.` and `..` parts are dropped,
/// every other part is sanitised like a file name, and only the first [`MAX_FOLDER_DEPTH`] are kept.
pub fn batch_path(folder: &str) -> PathBuf {
    folder
        .split(['/', '\\'])
        .filter(|p| !matches!(p.trim(), "" | "." | ".."))
        .take(MAX_FOLDER_DEPTH)
        // `name.{CLSID}` is a system folder to Explorer, which then hides what is in it.
        .map(|p| sanitize_file_name(p).replace(['{', '}'], "_"))
        .collect()
}

/// Makes [`batch_path`] under `root` one level at a time. A link, a junction or a file in the way is left alone and
/// the folder gets a number instead, the same one for every file of the batch.
pub fn make_folder(root: &Path, folder: &str) -> std::io::Result<PathBuf> {
    let mut dir = root.to_owned();
    for part in batch_path(folder).iter() {
        let part = part.to_string_lossy();
        let mut n = 1u32;
        dir = loop {
            let next = match n {
                1 => dir.join(&*part),
                _ => dir.join(format!("{part} ({n})")),
            };
            match std::fs::symlink_metadata(&next) {
                Ok(m) if m.is_dir() && !m.is_symlink() => break next,
                Ok(_) if n < 100 => n += 1,
                Ok(_) => return Err(std::io::Error::other("no folder name is free")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    match std::fs::create_dir(&next) {
                        Ok(()) => break next,
                        // Another file of the batch made it just now: look again.
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(e),
                    }
                }
                Err(e) => return Err(e),
            }
        };
    }
    Ok(dir)
}

/// How old a partial left in a save folder must be before it is removed: younger ones may still be written, or be
/// the only full copy of a file being moved into place.
const LEFTOVER_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// `.name.partial-<16 hex>`, as this module names them.
fn is_partial_name(name: &str) -> bool {
    name.starts_with('.')
        && name
            .rsplit_once(".partial-")
            .is_some_and(|(_, id)| id.len() == 16 && id.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// Removes the old partials a killed process, or a copy that could not remove its source, left in `dir`.
fn sweep_leftovers(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = || {
            e.metadata().is_ok_and(|m| {
                m.is_file()
                    && m.modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age >= LEFTOVER_AGE)
            })
        };
        if is_partial_name(&e.file_name().to_string_lossy()) && old() {
            // Still held by a scanner: the next sweep gets it.
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// [`sweep_leftovers`], at most once an hour for a folder: a batch of thousands must not list it for every file.
fn sweep_now_and_then(dir: &Path) {
    static SWEPT: std::sync::Mutex<Vec<(PathBuf, std::time::Instant)>> =
        std::sync::Mutex::new(Vec::new());
    {
        let mut swept = SWEPT.lock().unwrap_or_else(|p| p.into_inner());
        swept.retain(|(_, at)| at.elapsed() < Duration::from_secs(60 * 60));
        if swept.iter().any(|(d, _)| d == dir) {
            return;
        }
        swept.push((dir.to_owned(), std::time::Instant::now()));
    }
    sweep_leftovers(dir);
}

/// Claim a free name in `dir` by creating it empty (so two transfers of the
/// same name at once cannot both pick it); the caller renames over it.
fn reserve_unique(dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    loop {
        let p = unique_path(dir, name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
        {
            Ok(_) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// `dir/name`, or `dir/name (2).ext`, `(3)`... if taken.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("unbounded range")
}

pub(crate) fn new_id() -> u64 {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    u64::from_le_bytes(b)
}

/// Wait for the reply to `id`, skipping anything else.
pub(crate) async fn await_reply(s: &mut Session, id: u64) -> Result<bool, Error> {
    Ok(await_answer(s, id).await?.0)
}

/// The reply to `id`: accepted, and if not, whether it was too large.
async fn await_answer(s: &mut Session, id: u64) -> Result<(bool, bool), Error> {
    let r = await_full_reply(s, id).await?;
    Ok((r.accept, r.too_large))
}

/// The whole reply to `id` (it may carry `resume_from` and its prefix hash).
async fn await_full_reply(s: &mut Session, id: u64) -> Result<OfferReply, Error> {
    tokio::time::timeout(OFFER_TIMEOUT, async {
        loop {
            match s.recv().await? {
                Some(ControlMsg::OfferReply(r)) if r.id == id => return Ok(r),
                Some(_) => continue,
                None => return Err(Error::Closed),
            }
        }
    })
    .await
    .map_err(|_| Error::Timeout)?
}

/// Receiver side: let the sender close after reading our last reply.
pub(crate) async fn wait_for_close(session: &Session) {
    let _ = tokio::time::timeout(Duration::from_secs(10), session.conn.closed()).await;
}

/// How long a sender waits for "saved" after its last byte: a minute, plus the time a receiver may spend
/// copying the file to a save folder on another drive (at 5 MiB/s, a slow USB stick), at most 30 minutes.
pub(crate) fn close_wait(size: u64) -> Duration {
    Duration::from_secs((60 + size / (5 << 20)).min(30 * 60))
}

/// After our last message, wait until the receiver closes, so nothing we
/// sent is discarded by an early close.
pub(crate) async fn await_peer_close(s: &mut Session, wait: Duration) {
    let _ = tokio::time::timeout(wait, async { while let Ok(Some(_)) = s.recv().await {} }).await;
}

impl Node {
    /// Send a file (any reader of exactly `size` bytes) to a paired peer.
    /// Returns the SHA-256 the receiver verified.
    pub async fn send_file<R: AsyncRead + Unpin>(
        &self,
        peer: &PeerId,
        name: &str,
        size: u64,
        mime: &str,
        reader: R,
        progress: Option<Progress>,
    ) -> Result<[u8; 32], Error> {
        self.send_file_with(
            peer,
            name,
            size,
            mime,
            reader,
            TransferOpts::new(progress, None),
        )
        .await
    }

    /// [`Node::send_file`] with progress and a [`Cancel`] handle. On cancel
    /// the receiver is told, deletes its partial file and returns
    /// [`Error::PeerCancelled`]; this returns [`Error::Cancelled`].
    pub async fn send_file_with<R: AsyncRead + Unpin>(
        &self,
        peer: &PeerId,
        name: &str,
        size: u64,
        mime: &str,
        reader: R,
        opts: TransferOpts,
    ) -> Result<[u8; 32], Error> {
        self.send_stream(peer, OfferKind::File, name, size, mime, reader, opts)
            .await
    }

    /// Send a PNG for the peer to put on its clipboard. Refuses anything over
    /// [`MAX_CLIPBOARD_IMAGE`] before connecting. Accepts an owned vector or a
    /// shared immutable buffer, so fanout does not duplicate the whole picture.
    pub async fn send_clipboard_image<B>(&self, peer: &PeerId, png: B) -> Result<(), Error>
    where
        B: AsRef<[u8]> + Send + Unpin,
    {
        if png.as_ref().len() > MAX_CLIPBOARD_IMAGE {
            return Err(Error::TooLarge);
        }
        let size = png.as_ref().len() as u64;
        self.send_stream(
            peer,
            OfferKind::ClipboardImage,
            "clipboard.png",
            size,
            "image/png",
            std::io::Cursor::new(png),
            TransferOpts::default(),
        )
        .await
        .map(|_| ())
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_stream<R: AsyncRead + Unpin>(
        &self,
        peer: &PeerId,
        kind: OfferKind,
        name: &str,
        size: u64,
        mime: &str,
        reader: R,
        opts: TransferOpts,
    ) -> Result<[u8; 32], Error> {
        self.send_stream_with(peer, kind, name, size, mime, reader, opts, None)
            .await
    }

    /// Send a file that can continue after a break. `token` (16 random bytes) must stay the same for every retry
    /// of this file; `open` returns a fresh reader positioned at byte 0 each time it is called (the first call
    /// supplies the reader, a later call happens only when the receiver's kept bytes are not this file's prefix).
    /// With a peer that lacks the `resume` capability this is an ordinary [`Node::send_file_with`].
    #[allow(clippy::too_many_arguments)]
    pub async fn send_file_resumable<R, F>(
        &self,
        peer: &PeerId,
        name: &str,
        size: u64,
        mime: &str,
        mut open: F,
        token: [u8; 16],
        opts: TransferOpts,
    ) -> Result<[u8; 32], Error>
    where
        R: AsyncRead + Unpin,
        F: FnMut() -> std::io::Result<R> + Send,
    {
        let reader = open().map_err(|e| Error::Io(e.to_string()))?;
        self.send_stream_with(
            peer,
            OfferKind::File,
            name,
            size,
            mime,
            reader,
            opts,
            Some((token, &mut open)),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_stream_with<R: AsyncRead + Unpin>(
        &self,
        peer: &PeerId,
        kind: OfferKind,
        name: &str,
        size: u64,
        mime: &str,
        reader: R,
        opts: TransferOpts,
        resume: Option<ResumeSource<'_, R>>,
    ) -> Result<[u8; 32], Error> {
        // A large batch waits for a slot rather than having its 31st file in a minute refused by the receiver; it
        // waits before it connects, so no session sits open with nothing said on it.
        if kind == OfferKind::File {
            // A batch is one request to a peer that knows batches, so it takes one slot; a program or shortcut in it
            // is asked about by itself and takes its own.
            let batch =
                opts.batch.as_ref().map(|b| b.id).filter(|_| {
                    self.peer_supports(peer, pb_protocol::CAP_BATCH) && !asked_alone(name)
                });
            or_cancel(&opts.cancel, async {
                match batch {
                    Some(id) => crate::quota::outgoing_batch_slot(*peer, id).await,
                    None => crate::quota::outgoing_offer_slot(*peer).await,
                }
                Ok(())
            })
            .await?;
        }
        let mut s = or_cancel(&opts.cancel, self.connect(peer)).await?;
        match send_on(&mut s, kind, name, size, mime, reader, &opts, resume).await {
            Err(Error::Cancelled) => {
                if opts.cancel.as_ref().is_some_and(|c| c.is_paused()) {
                    // A pause: not final. The receiver sees the stream end early and keeps its partial; give it a
                    // moment to say so before the connection goes.
                    let _ = tokio::time::timeout(Duration::from_secs(2), s.conn.closed()).await;
                    s.conn.close(CLOSE_PAUSED.into(), b"paused");
                } else {
                    // Tell the receiver on purpose, so it cleans up and says why.
                    s.conn.close(CLOSE_CANCELLED.into(), b"cancelled");
                }
                Err(Error::Cancelled)
            }
            Err(e @ (Error::Transport(_) | Error::Closed)) => {
                settle(&s.conn).await;
                Err(match s.conn.close_reason() {
                    _ if peer_cancelled(&s.conn) => Error::PeerCancelled,
                    Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
                        if c.error_code == CLOSE_NO_SPACE.into() =>
                    {
                        Error::NoSpace
                    }
                    // It gave up while the bytes were still going out.
                    Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
                        if c.error_code == CLOSE_TRANSFER_FAILED.into()
                            && c.reason.as_ref() == REASON_NOT_SAVED =>
                    {
                        not_saved()
                    }
                    _ => e,
                })
            }
            other => other,
        }
    }

    /// Send text or a link (small, inline in the offer).
    pub async fn send_text(&self, peer: &PeerId, text: &str, link: bool) -> Result<(), Error> {
        if text.len() > pb_protocol::control::MAX_CLIPBOARD_TEXT {
            return Err(Error::TooLarge);
        }
        let mut s = self.connect(peer).await?;
        let id = new_id();
        let kind = if link {
            OfferKind::Link
        } else {
            OfferKind::Text
        };
        s.send(ControlMsg::Offer(Offer {
            id,
            kind: kind as i32,
            name: String::new(),
            size: text.len() as u64,
            mime: "text/plain".into(),
            text: text.to_owned(),
            ..Default::default()
        }))
        .await?;
        let accepted = await_reply(&mut s, id).await?;
        // We have read the reply, which is the last message: we close.
        s.conn.close(0u32.into(), b"done");
        if accepted {
            Ok(())
        } else {
            Err(Error::Declined)
        }
    }
}

/// A resume token and the way to reopen the source from byte 0.
type ResumeSource<'a, R> = ([u8; 16], &'a mut (dyn FnMut() -> std::io::Result<R> + Send));

#[allow(clippy::too_many_arguments)]
pub(crate) async fn send_on<R: AsyncRead + Unpin>(
    s: &mut Session,
    kind: OfferKind,
    name: &str,
    size: u64,
    mime: &str,
    mut reader: R,
    opts: &TransferOpts,
    mut resume: Option<ResumeSource<'_, R>>,
) -> Result<[u8; 32], Error> {
    let (cancel, progress) = (&opts.cancel, &opts.progress);
    let id = new_id();
    // A token goes only to a peer that says it can resume, and only for a file.
    let peer_resumes = s
        .remote_hello
        .capabilities
        .iter()
        .any(|c| c == pb_protocol::CAP_RESUME);
    if !(peer_resumes && kind == OfferKind::File) {
        resume = None;
    }
    let keeps = kind == OfferKind::File && s.remote_hello.supports(pb_protocol::CAP_BATCH);
    or_cancel(
        cancel,
        s.send(ControlMsg::Offer(Offer {
            id,
            kind: kind as i32,
            name: name.to_owned(),
            size,
            mime: mime.to_owned(),
            text: String::new(),
            resume_token: resume.as_ref().map(|(t, _)| t.to_vec()).unwrap_or_default(),
            batch: opts.batch.clone().filter(|_| keeps),
            modified: if keeps { opts.modified } else { 0 },
        })),
    )
    .await?;
    let reply = or_cancel(cancel, await_full_reply(s, id)).await?;
    if !reply.accept {
        s.conn.close(0u32.into(), b"declined");
        return Err(if reply.too_large {
            Error::TooLarge
        } else {
            Error::Declined
        });
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    // The receiver kept the first `resume_from` bytes: check they are this file's, by hash, before seeking.
    if let Some((_, open)) = resume.as_mut() {
        let n = reply.resume_from;
        if n > 0 && n <= size && reply.prefix_sha256.len() == 32 {
            while done < n {
                let want = chunk_len(n - done, CHUNK);
                let got = reader
                    .read(&mut buf[..want])
                    .await
                    .map_err(|e| Error::Io(e.to_string()))?;
                if got == 0 {
                    return Err(Error::Io(format!("source ended after {done} of {n} bytes")));
                }
                hasher.update(&buf[..got]);
                done += got as u64;
            }
            let same = hasher.clone().finalize().as_slice() == reply.prefix_sha256.as_slice();
            if !same {
                // Not the same file any more: start again from the first byte.
                reader = open().map_err(|e| Error::Io(e.to_string()))?;
                hasher = Sha256::new();
                done = 0;
            }
        }
    }
    let mut out = s.conn.open_uni().await.map_err(tx)?;
    or_cancel(
        cancel,
        write_frame(&mut out, &FileHeader { id, offset: done }),
    )
    .await?;
    let streamed: Result<(), Error> = async {
        while done < size {
            let want = chunk_len(size - done, CHUNK);
            let n = reader
                .read(&mut buf[..want])
                .await
                .map_err(|e| Error::Io(e.to_string()))?;
            if n == 0 {
                return Err(Error::Io(format!(
                    "source ended after {done} of {size} bytes"
                )));
            }
            hasher.update(&buf[..n]);
            // Cancel also interrupts a write stalled by flow control.
            or_cancel(cancel, async { out.write_all(&buf[..n]).await.map_err(tx) }).await?;
            done += n as u64;
            if let Some(p) = progress {
                p(done, size);
            }
        }
        Ok(())
    }
    .await;
    if let Err(e) = streamed {
        if matches!(e, Error::Cancelled) && cancel.as_ref().is_some_and(|c| c.is_paused()) {
            // A pause: end the stream cleanly, so everything already written still reaches the receiver and is kept.
            let _ = out.finish();
        }
        return Err(e);
    }
    out.finish().map_err(tx)?;
    let sha: [u8; 32] = hasher.finalize().into();
    or_cancel(
        cancel,
        s.send(ControlMsg::TransferDone(TransferDone {
            id,
            sha256: sha.to_vec(),
        })),
    )
    .await?;
    // Our last message is out: waiting for the receiver's close is
    // cancellable too (a cancel here still closes with the cancel code).
    or_cancel(cancel, async {
        await_peer_close(s, close_wait(size)).await;
        // A quiet link ends that wait after the session's watchdog; the connection itself is kept as long as a
        // file waits for its next bytes, so a short Wi-Fi gap does not lose the answer.
        let _ = tokio::time::timeout(STALL, s.conn.closed()).await;
        Ok(())
    })
    .await?;
    // The receiver closes with CLOSE_SAVED only once the file is saved.
    match s.conn.close_reason() {
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
            if c.error_code == CLOSE_SAVED.into() =>
        {
            Ok(sha)
        }
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
            if c.error_code == CLOSE_NO_SPACE.into() =>
        {
            Err(Error::NoSpace)
        }
        // Only "not saved" is final: a receiver that gave up waiting may be sent the file again. One without
        // `batch` may be Relay 0.2.0, which gives no such reason for its own disk, so all its 400s stay final.
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
            if c.error_code == CLOSE_TRANSFER_FAILED.into()
                && (c.reason.as_ref() == REASON_NOT_SAVED
                    || !s.remote_hello.supports(pb_protocol::CAP_BATCH)) =>
        {
            Err(not_saved())
        }
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
            if c.error_code == CLOSE_CANCELLED.into() =>
        {
            Err(Error::PeerCancelled)
        }
        None => Err(Error::Timeout),
        Some(_) => Err(Error::Closed),
    }
}

/// Free space left after a transfer, at minimum.
const KEEP_FREE: u64 = 256 * 1024 * 1024;

/// Free bytes on the disk that holds `dir` (its parent when it does not exist yet); `u64::MAX` when the
/// query fails, so an unknown size never refuses a file.
pub fn free_bytes(dir: &Path) -> u64 {
    let probe = if dir.exists() {
        dir
    } else {
        dir.parent().unwrap_or(dir)
    };
    fs4::available_space(probe).unwrap_or(u64::MAX)
}

/// How many times a received file takes its size on the save folder's drive: Android copies it once more, into
/// MediaStore, after "saved". The PC writes it once, or renames it there.
const COPIES: u64 = if cfg!(target_os = "android") { 2 } else { 1 };

/// The file, as often as it is written, plus room for the disk to stay usable.
fn room_for(dir: &Path, size: u64) -> bool {
    // The directory may not exist yet; its parent is on the same volume.
    let probe = if dir.exists() {
        dir
    } else {
        dir.parent().unwrap_or(dir)
    };
    match fs4::available_space(probe) {
        Ok(free) => free >= size.saturating_mul(COPIES).saturating_add(KEEP_FREE),
        // Unknown: do not refuse on a failed query.
        Err(_) => true,
    }
}

/// Handle an incoming [`Offer`] on `session`: reply, and for files receive
/// the bytes into `dir`, verify the hash, and move into place.
pub async fn receive_offer(
    session: &mut Session,
    offer: Offer,
    accept: bool,
    dir: &Path,
    max_size: u64,
    progress: Option<Progress>,
) -> Result<Received, Error> {
    receive_offer_with(
        session,
        offer,
        accept,
        dir,
        max_size,
        TransferOpts::new(progress, None),
    )
    .await
}

/// [`receive_offer`] with progress and a [`Cancel`] handle. On cancel the
/// partial file is deleted, the sender is told (it returns
/// [`Error::PeerCancelled`]) and this returns [`Error::Cancelled`]. If the
/// sender cancels, this returns [`Error::PeerCancelled`] and also leaves
/// nothing behind.
pub async fn receive_offer_with(
    session: &mut Session,
    offer: Offer,
    accept: bool,
    dir: &Path,
    max_size: u64,
    opts: TransferOpts,
) -> Result<Received, Error> {
    let progress = opts.progress.clone();
    let cancel = opts.cancel.clone();
    let id = offer.id;
    // A kind this build does not know is refused, whatever the person or a setting answered: read as a plain file it
    // would skip the checks each side makes per kind (risky file types, the quota).
    let Ok(kind) = OfferKind::try_from(offer.kind) else {
        session
            .send(ControlMsg::OfferReply(OfferReply {
                id,
                accept: false,
                ..Default::default()
            }))
            .await?;
        wait_for_close(session).await;
        return Err(Error::Protocol(format!(
            "unknown offer kind {}",
            offer.kind
        )));
    };
    let too_big = refused_anyway(&offer, dir, max_size);
    if !accept || too_big {
        session
            .send(ControlMsg::OfferReply(OfferReply {
                id,
                accept: false,
                too_large: too_big || (!accept && opts.no_space),
                ..Default::default()
            }))
            .await?;
        // The sender closes once it has read the reply; closing first could
        // discard the reply (same rule as the pairing close handshake).
        wait_for_close(session).await;
        return Err(if too_big {
            Error::TooLarge
        } else {
            Error::Declined
        });
    }
    let name = sanitize_file_name(&offer.name);
    // A file its sender may retry under the same token.
    let can_resume = session
        .remote_hello
        .capabilities
        .iter()
        .any(|c| c == pb_protocol::CAP_RESUME);
    let retry: Option<(Resume, [u8; 16])> = opts
        .resume
        .clone()
        .filter(|_| kind == OfferKind::File && can_resume)
        .zip(offer.resume_token.as_slice().try_into().ok());
    // Saved before, and the sender never learnt it: offered back as a complete partial, so nothing is sent again.
    // shortcut: a retry that arrives while the first receive is still moving the file is saved twice; the sender
    // waits `close_wait(size)` for "saved" (an older one 60 s), so that needs a dropped link or a very slow copy.
    let saved: Option<[u8; 32]> = retry.as_ref().and_then(|(r, token)| {
        r.store.lock().unwrap_or_else(|p| p.into_inner()).done(
            session.peer,
            *token,
            &name,
            offer.size,
            (r.now)(),
        )
    });
    // A kept partial of this exact file (same peer, token, name and size) is offered back as `resume_from`.
    let resume_plan = match &retry {
        Some((r, token)) if saved.is_none() => {
            plan_resume(r.clone(), session.peer, *token, name.clone(), offer.size).await
        }
        _ => None,
    };
    let mut reply = OfferReply {
        id,
        accept: true,
        ..Default::default()
    };
    if let Some(sha) = saved {
        reply.resume_from = offer.size;
        reply.prefix_sha256 = sha.to_vec();
    }
    if let Some(plan) = &resume_plan {
        reply.resume_from = plan.len;
        if let Some(h) = &plan.prefix {
            reply.prefix_sha256 = h.clone().finalize().to_vec();
        }
    }
    session.send(ControlMsg::OfferReply(reply)).await?;
    match kind {
        OfferKind::Text | OfferKind::Link => {
            wait_for_close(session).await;
            // Only a web address gets a one-tap "open": a peer's upi: or tel: stays plain text.
            let link = (kind == OfferKind::Link)
                .then(|| normalize_web_link(&offer.text))
                .flatten();
            return Ok(match link {
                Some(l) => Received::Link(l),
                None => Received::Text(offer.text),
            });
        }
        OfferKind::ClipboardImage => {
            // In memory only (bounded by MAX_CLIPBOARD_IMAGE above): the
            // receive folder is the user's, often synced or indexed.
            return match receive_bytes(
                session, id, offer.size, None, progress, &cancel, 0, None, None,
            )
            .await
            {
                Ok((png, ..)) => {
                    session.conn.close(CLOSE_SAVED.into(), b"saved");
                    Ok(Received::Image(png))
                }
                Err(e) => Err(fail_receive(session, e).await),
            };
        }
        OfferKind::File => {}
    }

    // The sender is told. A kept partial stays: nothing is wrong with it.
    let folder = offer.batch.as_ref().map(|b| b.folder.clone());
    let root = dir.to_owned();
    let made = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&root)?;
        let dir = make_folder(&root, folder.as_deref().unwrap_or(""))?;
        sweep_now_and_then(&dir);
        Ok::<_, std::io::Error>(dir)
    })
    .await;
    let dir = match made.map_err(|e| Error::Io(e.to_string())) {
        Ok(Ok(dir)) => dir,
        Ok(Err(e)) => return Err(fail_receive(session, disk(e)).await),
        Err(e) => return Err(fail_receive(session, e).await),
    };
    let modified = u64::try_from(offer.modified)
        .ok()
        .filter(|m| *m > 0)
        .and_then(|m| std::time::UNIX_EPOCH.checked_add(Duration::from_secs(m)));
    // A local random suffix: the offer id is the peer's choice and may repeat. With a kept partial the store
    // owns the path (named from the peer and the token, never from the name the peer sent).
    let partial = match &resume_plan {
        Some(plan) => plan.path.clone(),
        None => dir.join(format!(".{name}.partial-{:016x}", new_id())),
    };
    let (start, seed) = match &resume_plan {
        Some(plan) => (plan.len, plan.prefix.clone()),
        None => (saved.map_or(0, |_| offer.size), None),
    };
    let result = async {
        let (_, sha, again) = receive_bytes(
            session,
            id,
            offer.size,
            Some(&partial),
            progress,
            &cancel,
            start,
            seed,
            saved,
        )
        .await?;
        if again {
            return Ok(None);
        }
        let dir = dir.clone();
        let (src, n) = (partial.clone(), name.clone());
        tokio::task::spawn_blocking(move || {
            let dest = save_into_place(&src, &dir, &n, |a, b| std::fs::rename(a, b))?;
            // After the last rename, or a staged copy would look old enough to sweep. The date is extra: a file
            // system that refuses it still has the file.
            if let Some(t) = modified {
                if let Ok(f) = std::fs::File::options().write(true).open(&dest) {
                    let _ = f.set_modified(t);
                }
            }
            Ok::<_, std::io::Error>(dest)
        })
        .await
        .map_err(|e| Error::Io(e.to_string()))?
        .map_err(disk)
        .map(|dest| Some((dest, sha)))
    }
    .await;
    match result {
        Ok(None) => {
            session.conn.close(CLOSE_SAVED.into(), b"saved");
            Ok(Received::Again)
        }
        Ok(Some((dest, sha))) => {
            if let Some(b) = &offer.batch {
                session
                    .quotas
                    .batch_saved(session.peer, b.id, b.index);
            }
            // Before the answer: it is exactly the answer that may get lost.
            if let Some((r, token)) = &retry {
                let mut store = r.store.lock().unwrap_or_else(|p| p.into_inner());
                store.remember_done(session.peer, *token, &name, offer.size, sha, (r.now)());
                store.saved_at(session.peer, *token, &dest);
            }
            if let Some(plan) = &resume_plan {
                plan.forget();
            }
            // We read the sender's TransferDone; closing now discards nothing.
            session.conn.close(CLOSE_SAVED.into(), b"saved");
            Ok(Received::File {
                path: dest,
                size: offer.size,
            })
        }
        Err(e) => {
            // The cancel (ours or the sender's) is recognised first: a sender that cancelled for good must not
            // leave a partial for a resume that will never come. Only a connection that broke or went quiet
            // keeps its partial for the next attempt; a hash mismatch, a protocol error or a disk error deletes it.
            let e = fail_receive(session, e).await;
            let keep = resume_plan.is_some()
                && matches!(e, Error::Transport(_) | Error::Closed | Error::Timeout);
            if !keep {
                let _ = tokio::fs::remove_file(&partial).await;
                if let Some(plan) = &resume_plan {
                    plan.forget();
                }
            }
            Err(e)
        }
    }
}

/// How often, and how long apart, a refused last rename is tried before the bytes are copied instead.
const RENAME_TRIES: u32 = 5;
const RENAME_WAIT: Duration = Duration::from_millis(100);

/// The bytes come into `dir` under a partial name first, so a cut-off copy (the partial may be on another drive)
/// never sits under the real name.
fn save_into_place(
    src: &Path,
    dir: &Path,
    name: &str,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    let staged = dir.join(format!(".{name}.partial-{:016x}", new_id()));
    move_into_place_with(src, &staged, &mut rename)?;
    // From here `staged` may be the only full copy: nothing deletes it until the bytes are under the real name.
    let dest = reserve_unique(dir, name)?;
    // A scanner or sync client may hold the new file for a moment, which refuses a rename but not a read.
    for _ in 0..RENAME_TRIES {
        if rename(&staged, &dest).is_ok() {
            return Ok(dest);
        }
        std::thread::sleep(RENAME_WAIT);
    }
    move_into_place_with(&staged, &dest, rename)?;
    Ok(dest)
}

/// Puts a finished partial at its destination. The partial lives in the private data folder and the
/// destination in the save folder, which may be on another drive, where a rename fails; then the bytes are
/// copied and the partial removed. A failed copy leaves no half file at the destination.
fn move_into_place_with(
    src: &Path,
    dest: &Path,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    // `src` was flushed by the handle that wrote it; a rename only moves its name.
    if rename(src, dest).is_ok() {
        return Ok(());
    }
    // A copy is new bytes on another disk: they are flushed too before the sender is told "saved".
    let copied = (|| {
        let mut out = std::fs::File::create(dest)?;
        std::io::copy(&mut std::fs::File::open(src)?, &mut out)?;
        out.sync_all()
    })();
    match copied {
        Ok(()) => {
            let _ = std::fs::remove_file(src);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(dest);
            Err(e)
        }
    }
}

/// What a receiver does for a resumable file: where its partial is, how many bytes it holds, and the hasher
/// already fed with them (so the final SHA-256 still covers the whole file).
/// It holds the store's lock on (peer, token) until it is dropped, however the receive ends.
struct ResumePlan {
    path: PathBuf,
    len: u64,
    prefix: Option<Sha256>,
    peer: PeerId,
    token: [u8; 16],
    resume: Resume,
}

impl ResumePlan {
    /// The transfer ended for good: no later attempt continues this partial.
    fn forget(&self) {
        self.resume
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .forget(self.peer, self.token);
    }
}

impl Drop for ResumePlan {
    fn drop(&mut self) {
        self.resume
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .unlock(self.peer, self.token);
    }
}

/// Claims the kept partial for this file or starts a new one (`None` when it cannot be kept: the transfer then
/// is not resumable and behaves as before). Reads the kept bytes to hash them, never trusting a stored hash.
async fn plan_resume(
    r: Resume,
    peer: PeerId,
    token: [u8; 16],
    name: String,
    size: u64,
) -> Option<ResumePlan> {
    tokio::task::spawn_blocking(move || -> Option<ResumePlan> {
        use std::io::Read;
        let now = (r.now)();
        let claim = {
            let mut store = r.store.lock().unwrap_or_else(|p| p.into_inner());
            // Another receive with the same peer and token owns the partial: this one is not resumable.
            if !store.lock(peer, token) {
                return None;
            }
            // Expired partials and the disk's margin are checked at every resumable offer. The margin is the
            // free space where the partials live, which is not the save folder's drive when they differ.
            let free = free_bytes(store.dir());
            store.sweep(now, free);
            match store.claim(peer, token, &name, size) {
                Some(c) => c,
                None => {
                    // A partial of another name or size under this token is of no use any more.
                    store.forget(peer, token);
                    return match store.create(peer, token, &name, size, now, free) {
                        Ok(path) => Some(ResumePlan {
                            path,
                            len: 0,
                            prefix: None,
                            peer,
                            token,
                            resume: r.clone(),
                        }),
                        Err(_) => {
                            store.unlock(peer, token);
                            None
                        }
                    };
                }
            }
            // The guard ends here: hashing up to 2 GiB must not hold every other transfer's lock.
        };
        let hashed = (|| -> Option<Sha256> {
            let mut hasher = Sha256::new();
            let mut f = std::fs::File::open(&claim.path).ok()?;
            let mut buf = vec![0u8; 1 << 20];
            let mut left = claim.len;
            while left > 0 {
                let want = chunk_len(left, buf.len());
                let n = f.read(&mut buf[..want]).ok()?;
                if n == 0 {
                    return None;
                }
                hasher.update(&buf[..n]);
                left -= n as u64;
            }
            Some(hasher)
        })();
        match hashed {
            Some(hasher) => Some(ResumePlan {
                path: claim.path,
                len: claim.len,
                prefix: (claim.len > 0).then_some(hasher),
                peer,
                token,
                resume: r,
            }),
            None => {
                r.store
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .unlock(peer, token);
                None
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// End a failed receive: tell the sender why (cancelled or failed) and
/// return the error to report.
pub(crate) async fn fail_receive(session: &Session, e: Error) -> Error {
    if matches!(e, Error::Transport(_) | Error::Closed) {
        settle(&session.conn).await;
    }
    // Read before closing ourselves: our own close would replace it.
    let theirs = peer_cancelled(&session.conn);
    if matches!(e, Error::Cancelled) {
        session.conn.close(CLOSE_CANCELLED.into(), b"cancelled");
        Error::Cancelled
    } else if theirs {
        Error::PeerCancelled
    } else if matches!(e, Error::NoSpace) && session.remote_hello.supports(pb_protocol::CAP_BATCH) {
        session.conn.close(CLOSE_NO_SPACE.into(), b"no space");
        e
    } else {
        // Only its own disk or folder is "not saved"; anything else may be tried again.
        let reason: &[u8] = if matches!(e, Error::Io(_) | Error::NoSpace) {
            REASON_NOT_SAVED
        } else {
            b"transfer failed"
        };
        session.conn.close(CLOSE_TRANSFER_FAILED.into(), reason);
        e
    }
}

/// Receive the offered bytes into `partial`, or into memory (returned) when
/// it is `None`; either way the size and the sender's SHA-256 are checked.
/// How long the receiver waits for the data stream. A sender that resumes first hashes the bytes the receiver
/// already holds (`start`) before it opens the stream, so a slow source (a USB 2 stick, a network share) needs
/// longer; 20 MB/s is assumed as the slowest worth waiting for.
fn stream_wait(start: u64) -> Duration {
    Duration::from_secs(30 + start / 20_000_000)
}

#[allow(clippy::too_many_arguments)]
async fn receive_bytes(
    session: &mut Session,
    id: u64,
    size: u64,
    partial: Option<&Path>,
    progress: Option<Progress>,
    cancel: &Option<Cancel>,
    mut start: u64,
    mut seed: Option<Sha256>,
    saved: Option<[u8; 32]>,
) -> Result<(Vec<u8>, [u8; 32], bool), Error> {
    let stream = or_cancel(cancel, async {
        tokio::time::timeout(stream_wait(start).max(STALL), session.conn.accept_uni())
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(tx)
    })
    .await?;
    let mut reader = FrameReader::new(stream);
    let header: FileHeader = or_cancel(cancel, async {
        tokio::time::timeout(STALL, reader.next())
            .await
            .map_err(|_| Error::Timeout)??
            .ok_or(Error::Closed)
    })
    .await?;
    if header.id != id {
        return Err(Error::Protocol("file stream for a different offer".into()));
    }
    // The sender continues at the offset we offered, or starts over at 0 (its source differs from our bytes).
    if header.offset != start {
        if header.offset != 0 {
            return Err(Error::Protocol(
                "file stream at an offset never offered".into(),
            ));
        }
        start = 0;
        seed = None;
    }
    // Hashing and disk writes run on a blocking thread, overlapped with the
    // network reads, in batches of about 1 MiB: QUIC hands over a few KB at a
    // time, and one hash + write + thread hop per piece capped receives at
    // ~27 MB/s on the phone.
    let (chunks, mut queue) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
    // A sender that starts at the end of a file already saved has nothing to send: only the hashes are compared.
    let known = saved.filter(|_| header.offset == size);
    let path = partial.filter(|_| known.is_none()).map(Path::to_owned);
    let writer = tokio::task::spawn_blocking(move || -> std::io::Result<([u8; 32], Vec<u8>)> {
        use std::io::Write;
        let mut file = match &path {
            Some(p) => Some(std::io::BufWriter::with_capacity(
                BATCH,
                if start > 0 {
                    // Continue the kept bytes (the file holds exactly `start` of them).
                    let f = std::fs::OpenOptions::new().append(true).open(p)?;
                    if f.metadata()?.len() != start {
                        return Err(std::io::Error::other("the kept partial changed"));
                    }
                    f
                } else {
                    std::fs::File::create(p)?
                },
            )),
            None => None,
        };
        let mut mem = Vec::new();
        let mut hasher = seed.take().unwrap_or_default();
        // The bytes go to the disk as they are written (every 128 MiB) and at the end, through the handle that
        // wrote them: "saved" is said only for bytes that are there, and the last flush stays short on a slow
        // disk (the sender waits `close_wait(size)` for that answer).
        const SYNC_EVERY: usize = 128 * 1024 * 1024;
        let mut unsynced = 0;
        while let Some(chunk) = queue.blocking_recv() {
            hasher.update(&chunk);
            match &mut file {
                Some(f) => {
                    f.write_all(&chunk)?;
                    unsynced += chunk.len();
                    if unsynced >= SYNC_EVERY {
                        f.flush()?;
                        f.get_ref().sync_data()?;
                        unsynced = 0;
                    }
                }
                None => mem.extend_from_slice(&chunk),
            }
        }
        if let Some(f) = &mut file {
            f.flush()?;
            f.get_ref().sync_all()?;
        }
        Ok((hasher.finalize().into(), mem))
    });
    let mut done = start;
    // Bytes that arrived in the same packet as the header.
    let mut batch = std::mem::take(&mut reader.buf);
    let mut buf = vec![0u8; CHUNK];
    let read: Result<(), Error> = async {
        loop {
            if done + batch.len() as u64 > size {
                return Err(Error::Protocol(
                    "sender sent more bytes than offered".into(),
                ));
            }
            if batch.len() >= BATCH {
                done += batch.len() as u64;
                let full = std::mem::replace(&mut batch, Vec::with_capacity(BATCH + CHUNK));
                if chunks.send(full).await.is_err() {
                    // The writer stopped (disk error): its result says why.
                    return Ok(());
                }
                if let Some(p) = &progress {
                    p(done, size);
                }
            }
            // A sender that stops sending must not hold the partial file forever.
            let chunk = or_cancel(cancel, async {
                tokio::time::timeout(STALL, reader.recv.read(&mut buf))
                    .await
                    .map_err(|_| Error::Timeout)?
                    .map_err(tx)
            })
            .await?;
            match chunk {
                Some(n) => batch.extend_from_slice(&buf[..n]),
                None => break,
            }
        }
        if !batch.is_empty() {
            done += batch.len() as u64;
            let _ = chunks.send(std::mem::take(&mut batch)).await;
            if let Some(p) = &progress {
                p(done, size);
            }
        }
        Ok(())
    }
    .await;
    drop(chunks);
    // Always wait for the writer, so the file is closed before any cleanup.
    let written = writer.await.map_err(|e| Error::Io(e.to_string()))?;
    read?;
    let (ours, mem) = written.map_err(disk)?;
    let ours = known.unwrap_or(ours);
    if done != size {
        // The stream ended before the whole file arrived: a break (the sender stopped, or the link dropped), not
        // a protocol violation. A kept partial can continue it.
        return Err(Error::Closed);
    }
    // The hash follows the bytes: the session's own watchdog, shorter and last fed before the file began, would end
    // a gap the link itself survives.
    session.set_watchdog(STALL);
    session.last_rx = std::time::Instant::now();
    let theirs = or_cancel(cancel, async {
        tokio::time::timeout(STALL, async {
            loop {
                match session.recv().await? {
                    Some(ControlMsg::TransferDone(d)) if d.id == id => return Ok(d.sha256),
                    Some(_) => continue,
                    None => return Err(Error::Closed),
                }
            }
        })
        .await
        .map_err(|_| Error::Timeout)?
    })
    .await?;
    if theirs.as_slice() != ours.as_slice() {
        return Err(Error::HashMismatch);
    }
    Ok((mem, ours, known.is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offer_no_answer_can_save_is_known_before_anyone_is_asked() {
        let dir = std::env::temp_dir();
        let refused = |kind: i32, size: u64| {
            let offer = Offer {
                kind,
                size,
                ..Default::default()
            };
            refused_anyway(&offer, &dir, 1000)
        };
        assert!(!refused(OfferKind::File as i32, 1000));
        assert!(refused(OfferKind::File as i32, 1001), "over the cap");
        assert!(refused(99, 1), "a kind this build does not know");
        assert!(!refused(OfferKind::Text as i32, u64::MAX));
        let picture = OfferKind::ClipboardImage as i32;
        assert!(!refused(picture, MAX_CLIPBOARD_IMAGE as u64));
        assert!(refused(picture, MAX_CLIPBOARD_IMAGE as u64 + 1));
    }

    /// C8: the file is written once, so its size is asked of the drive once.
    #[cfg(not(target_os = "android"))]
    #[test]
    fn a_file_that_fits_once_is_not_too_big() {
        let dir = std::env::temp_dir();
        let size = (free_bytes(&dir) - KEEP_FREE) / 4 * 3;
        assert_eq!(refusal(&dir, size, u64::MAX), None);
    }

    #[test]
    fn a_leftover_partial_goes_with_the_next_receive_once_it_is_old() {
        let d = std::env::temp_dir().join(format!("pb-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dir.partial-0123456789abcdef")).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
        let make = |name: &str, aged: bool| {
            let f = std::fs::File::create(d.join(name)).unwrap();
            if aged {
                f.set_modified(old).unwrap();
            }
        };
        make(".a.bin.partial-0123456789abcdef", true);
        make(".new.bin.partial-0123456789abcdef", false);
        make(".a.bin.partial-notes", true);
        make("a.bin.partial-0123456789abcdef", true);
        sweep_leftovers(&d);
        let mut left: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                ".a.bin.partial-notes",
                ".dir.partial-0123456789abcdef",
                ".new.bin.partial-0123456789abcdef",
                "a.bin.partial-0123456789abcdef",
            ]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_resume_waits_for_the_sender_to_hash_what_was_kept() {
        assert_eq!(stream_wait(0), Duration::from_secs(30));
        // 2 GiB kept: the sender needs up to ~107 s to read it from a slow source.
        assert!(stream_wait(2 << 30) >= Duration::from_secs(30 + 100));
        assert!(
            stream_wait(2 << 30) < Duration::from_secs(300),
            "still bounded"
        );
    }

    #[test]
    fn a_partial_on_another_drive_is_copied_into_place_when_rename_fails() {
        let d = std::env::temp_dir().join(format!("pb-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (src, dest) = (d.join("a.part"), d.join("a.bin"));
        std::fs::write(&src, b"hello").unwrap();
        // The OS refuses to rename across volumes (ERROR_NOT_SAME_DEVICE); the file must still arrive.
        let cross =
            |_: &Path, _: &Path| Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices));
        move_into_place_with(&src, &dest, cross).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello");
        assert!(!src.exists(), "the partial is gone once it is copied");
    }

    /// The bytes are brought into the save folder under a partial name; the real name appears only when they are
    /// all there.
    #[test]
    fn a_copy_never_shows_the_final_name_early() {
        let d = std::env::temp_dir().join(format!("pb-move3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("save")).unwrap();
        let (src, save) = (d.join("kept.part"), d.join("save"));
        std::fs::write(&src, b"hello").unwrap();
        let mut seen = None;
        let dest = save_into_place(&src, &save, "a.bin", |from, to| {
            // Only the first step crosses drives.
            if !from.ends_with("kept.part") {
                return std::fs::rename(from, to);
            }
            seen = Some((to.to_owned(), save.join("a.bin").exists()));
            Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices))
        })
        .unwrap();
        let (copied_to, shown_early) = seen.unwrap();
        let copied_to = copied_to
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(copied_to.starts_with(".a.bin.partial-"), "{copied_to}");
        assert!(!shown_early, "the real name was there before the bytes");
        assert_eq!(dest, save.join("a.bin"));
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello");
        assert_eq!(std::fs::read_dir(&save).unwrap().count(), 1);
        assert!(!src.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    fn save_dirs(tag: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("pb-held-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("save")).unwrap();
        std::fs::write(d.join("kept.part"), b"hello").unwrap();
        (d.join("kept.part"), d.join("save"))
    }

    /// Opened as a scanner or a sync client may: others can read it, but not rename or delete it.
    #[cfg(windows)]
    fn hold_open(p: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_SHARE_READ: u32 = 1;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(p)
            .unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn a_received_file_held_open_for_a_moment_is_still_saved() {
        let (src, save) = save_dirs("moment");
        let dest = save_into_place(&src, &save, "a.bin", |from, to| {
            std::fs::rename(from, to)?;
            if from.ends_with("kept.part") {
                let held = hold_open(to);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(150));
                    drop(held);
                });
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read(dest).unwrap(), b"hello");
        assert_eq!(std::fs::read_dir(&save).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_received_file_that_stays_held_open_is_copied_into_place() {
        let (src, save) = save_dirs("stays");
        let mut held = None;
        let dest = save_into_place(&src, &save, "a.bin", |from, to| {
            std::fs::rename(from, to)?;
            if from.ends_with("kept.part") {
                held = Some(hold_open(to));
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(dest, save.join("a.bin"));
        assert_eq!(std::fs::read(dest).unwrap(), b"hello");
    }

    #[test]
    fn a_full_copy_is_kept_when_it_cannot_be_put_in_place() {
        let (src, save) = save_dirs("kept");
        let mut staged = None;
        let saved = save_into_place(&src, &save, "a.bin", |from, to| {
            if from.ends_with("kept.part") {
                staged = Some(to.to_owned());
                return std::fs::rename(from, to);
            }
            // Neither a rename nor a copy can write there now.
            let _ = std::fs::remove_file(to);
            let _ = std::fs::create_dir(to);
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        });
        assert!(saved.is_err(), "{saved:?}");
        assert_eq!(std::fs::read(staged.unwrap()).unwrap(), b"hello");
    }

    #[test]
    fn a_failed_move_leaves_no_half_file_at_the_destination() {
        let d = std::env::temp_dir().join(format!("pb-move2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (src, dest) = (d.join("missing.part"), d.join("b.bin"));
        let cross =
            |_: &Path, _: &Path| Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices));
        assert!(move_into_place_with(&src, &dest, cross).is_err());
        assert!(!dest.exists());
    }

    #[test]
    fn a_received_file_is_flushed_by_the_handle_that_wrote_it() {
        // A flush cannot be seen from a test, so this guards the two calls: as the file is written (so the last
        // flush stays short: the sender waits `close_wait(size)` for "saved") and at its end, before it is moved into place.
        let code = include_str!("files.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        assert!(code.contains("f.get_ref().sync_data()?"), "as it goes");
        assert!(code.contains("f.get_ref().sync_all()?"), "at the end");
    }

    fn plan_store(tag: &str) -> Resume {
        let d = std::env::temp_dir().join(format!("pb-plan-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Resume {
            store: std::sync::Arc::new(std::sync::Mutex::new(
                crate::partials::PartialStore::open(&d, unix_now()).unwrap(),
            )),
            now: unix_now,
        }
    }

    #[tokio::test]
    async fn a_receive_that_ends_early_releases_its_partial() {
        let r = plan_store("early");
        let peer = PeerId::from_hex(&"11".repeat(32)).unwrap();
        // The reply could not be sent (the sender went away): the plan is just dropped.
        drop(
            plan_resume(r.clone(), peer, [1; 16], "a.bin".into(), 10)
                .await
                .unwrap(),
        );
        assert!(r.store.lock().unwrap().lock(peer, [1; 16]), "free again");
    }

    #[tokio::test]
    async fn a_retry_of_a_changed_file_still_gets_a_partial() {
        let r = plan_store("changed");
        let peer = PeerId::from_hex(&"11".repeat(32)).unwrap();
        drop(
            plan_resume(r.clone(), peer, [1; 16], "a.bin".into(), 10)
                .await
                .unwrap(),
        );
        let again = plan_resume(r.clone(), peer, [1; 16], "a.bin".into(), 20).await;
        assert!(
            again.is_some_and(|p| p.len == 0),
            "a new partial for the new size"
        );
    }

    #[test]
    fn close_wait_grows_with_size() {
        assert_eq!(close_wait(0), Duration::from_secs(60));
        // A 4 GiB copy to a slow stick (5 MiB/s) takes about 820 s: the sender waits that long, not 60 s.
        assert_eq!(close_wait(4 << 30), Duration::from_secs(60 + 819));
        assert_eq!(close_wait(u64::MAX), Duration::from_secs(30 * 60), "capped");
    }

    #[test]
    fn the_sender_waits_for_saved_by_the_files_size() {
        let code = include_str!("files.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        assert!(code.contains("await_peer_close(s, close_wait(size))"));
    }

    #[test]
    fn the_resume_index_and_the_peer_cache_are_flushed_when_written() {
        for (name, src) in [
            ("partials.rs", include_str!("partials.rs")),
            ("discovery2.rs", include_str!("discovery2.rs")),
        ] {
            let code = src.split("#[cfg(test)]").next().unwrap();
            assert!(
                !code.contains("fs::write(&tmp"),
                "{name} writes a state file and renames it without a flush"
            );
        }
    }

    #[test]
    fn app_bundles_installers_and_themes_are_risky() {
        for n in [
            "a.msixbundle",
            "a.AppxBundle",
            "a.appinstaller",
            "a.theme",
            "a.themepack",
            "a.deskthemepack",
        ] {
            assert_eq!(classify(n), FileRisk::Risky, "{n}");
        }
    }

    #[test]
    fn disguised_executables_are_risky() {
        for n in [
            "photo.jpg.exe",
            "A.EXE.",
            "a.exe ",
            "x.Ps1",
            "setup.MSI",
            "b.iso",
        ] {
            assert_eq!(classify(n), FileRisk::Risky, "{n}");
        }
        for n in ["photo.jpg", "notes.txt", "exe", "a.exe.txt", "report.pdf"] {
            assert_eq!(classify(n), FileRisk::Normal, "{n}");
        }
    }

    #[test]
    fn shortcuts_are_shortcuts() {
        for n in [
            "a.lnk",
            "B.URL",
            "c.scf",
            "d.library-ms",
            "e.searchConnector-ms",
            "f.LNK. ",
        ] {
            assert_eq!(classify(n), FileRisk::Shortcut, "{n}");
        }
    }

    /// A file that is auto-accepted is saved without a question, so every type Windows runs, loads or reads by
    /// itself must be asked about (or refused), not only the common ones.
    #[test]
    fn auto_accept_never_covers_types_windows_runs_or_reads_by_itself() {
        for n in [
            "a.dll",
            "a.sys",
            "a.ocx",
            "a.drv",
            "a.inf",
            "a.ws",
            "a.wsh",
            "a.wsc",
            "a.sct",
            "a.ps1xml",
            "a.psc1",
            "a.psd1",
            "a.application",
            "a.xbap",
            "a.gadget",
            "a.msp",
            "a.mst",
            "a.diagcab",
            "a.rdp",
            "a.website",
            "a.iqy",
            "a.slk",
            "a.jnlp",
            "a.hlp",
            "a.py",
            "a.pyw",
            "a.vb",
            "a.docm.exe",
            "A.DLL ",
            "a.exe...",
        ] {
            assert_eq!(classify(n), FileRisk::Risky, "{n}");
        }
        for n in [
            "a.search-ms",
            "desktop.ini",
            "Desktop.INI",
            "DESKTOP.INI. ",
            "a.SEARCH-MS",
        ] {
            assert_eq!(classify(n), FileRisk::Shortcut, "{n}");
        }
        for n in ["notes.ini", "mydesktop.ini.txt", "a.search", "dll", "a.pdf"] {
            assert_eq!(classify(n), FileRisk::Normal, "{n}");
        }
    }

    #[test]
    fn chunk_len_never_truncates_large_remainders() {
        // On 32-bit Android, `(remaining as usize)` keeps only the low 32
        // bits: 4 GiB left read as 0 bytes, which failed the send.
        assert_eq!(chunk_len(1 << 32, CHUNK), CHUNK);
        assert_eq!(chunk_len((1 << 32) + 5, CHUNK), CHUNK);
        assert_eq!(chunk_len(5, CHUNK), 5);
        assert_eq!(chunk_len(0, CHUNK), 0);
    }

    #[test]
    fn hidden_bidi_and_zero_width_characters_are_removed_from_names() {
        assert_eq!(sanitize_file_name("report\u{202e}fdp.exe"), "reportfdp.exe");
        assert_eq!(
            sanitize_file_name("\u{feff}a\u{200b}b\u{2066}c\u{2069}.txt"),
            "abc.txt"
        );
        assert_eq!(sanitize_file_name("\u{202e}"), "file");
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(sanitize_file_name("photo.jpg"), "photo.jpg");
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(
            sanitize_file_name("C:\\Windows\\system32\\evil.dll"),
            "evil.dll"
        );
        assert_eq!(
            sanitize_file_name("a<b>c:d\"e|f?g*h.txt"),
            "a_b_c_d_e_f_g_h.txt"
        );
        assert_eq!(sanitize_file_name("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_file_name("lpt1"), "_lpt1");
        assert_eq!(sanitize_file_name("trailing.  . "), "trailing");
        for n in [
            "COM0.txt",
            "lpt0",
            "CONIN$",
            "conout$.log",
            "COM\u{b9}.txt",
            "LPT\u{b2}",
            "COM\u{b3}",
            "con .txt",
        ] {
            assert!(sanitize_file_name(n).starts_with('_'), "{n}");
        }
        assert_eq!(sanitize_file_name("COM10.txt"), "COM10.txt");
        assert_eq!(sanitize_file_name(".hidden"), "hidden");
        assert_eq!(sanitize_file_name(""), "file");
        assert_eq!(sanitize_file_name(".."), "file");
        assert_eq!(sanitize_file_name("bell\u{7}\nname"), "bell__name");
        let long = format!("{}.jpeg", "x".repeat(500));
        let s = sanitize_file_name(&long);
        assert_eq!(s.len(), MAX_NAME_BYTES);
        assert!(s.ends_with(".jpeg"));
        // Multi-byte names are limited by bytes, never split inside a character.
        let s = sanitize_file_name(&format!("{}.txt", "\u{1F600}".repeat(100)));
        assert!(
            s.len() <= MAX_NAME_BYTES && s.ends_with(".txt"),
            "{}",
            s.len()
        );
    }

    #[test]
    fn sanitizer_never_returns_a_path_on_random_input() {
        // Deterministic pseudo-random names built from awkward characters.
        let alphabet: Vec<char> = "ab./\\:*?\"<>|\u{0}\u{7}  .C0N\u{202e}é".chars().collect();
        let mut seed = 0x1234_5678_9abc_def0u64;
        for _ in 0..5000 {
            let len = (seed % 40) as usize;
            let mut name = String::new();
            for _ in 0..len {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                name.push(alphabet[(seed >> 33) as usize % alphabet.len()]);
            }
            let s = sanitize_file_name(&name);
            assert!(!s.is_empty());
            assert!(
                !s.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']),
                "{s:?}"
            );
            assert!(!s.chars().any(char::is_control), "{s:?}");
            assert!(
                !s.starts_with('.') && !s.ends_with('.') && !s.ends_with(' '),
                "{s:?}"
            );
            assert_ne!(s, "..");
        }
    }

    #[test]
    fn unique_path_appends_a_counter() {
        let dir = std::env::temp_dir().join(format!("pb-unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_path(&dir, "a.txt"), dir.join("a.txt"));
        std::fs::write(dir.join("a.txt"), b"1").unwrap();
        assert_eq!(unique_path(&dir, "a.txt"), dir.join("a (2).txt"));
        std::fs::write(dir.join("a (2).txt"), b"2").unwrap();
        assert_eq!(unique_path(&dir, "a.txt"), dir.join("a (3).txt"));
        std::fs::write(dir.join("noext"), b"1").unwrap();
        assert_eq!(unique_path(&dir, "noext"), dir.join("noext (2)"));
    }
}

/// The web address a shared link stands for, in the form both devices open: trimmed, with the
/// scheme in lower case (Android matches schemes case-sensitively). `None` when it is not an
/// `http(s)` address, has no host, or has whitespace or control characters inside.
pub fn normalize_web_link(text: &str) -> Option<String> {
    let t = text.trim();
    let (scheme, rest) = t.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    if rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{rest}"))
}

#[cfg(test)]
mod link_tests {
    use super::normalize_web_link;

    fn is_web_link(t: &str) -> bool {
        normalize_web_link(t).is_some()
    }

    #[test]
    fn web_addresses_are_links() {
        assert!(is_web_link("https://example.com/a?b=c"));
        assert!(is_web_link("http://example.com"));
        assert!(is_web_link("  HTTPS://EXAMPLE.COM"));
    }

    /// The phone opens exactly what was checked: Android matches schemes case-sensitively.
    #[test]
    fn the_checked_link_is_normalized() {
        assert_eq!(
            normalize_web_link("  HTTPS://Example.com/A \n").as_deref(),
            Some("https://Example.com/A")
        );
        assert_eq!(
            normalize_web_link("Http://x.y").as_deref(),
            Some("http://x.y")
        );
    }

    #[test]
    fn broken_links_are_only_text() {
        for t in [
            "https://a b",
            "https://",
            "http:///path",
            "https://a\u{7}b",
            "https://a\tb",
        ] {
            assert_eq!(normalize_web_link(t), None, "{t:?}");
        }
    }

    /// One tap on a "link" must not pay, call or open local files.
    #[test]
    fn other_schemes_are_only_text() {
        for t in [
            "upi://pay?pa=x",
            "tel:123",
            "intent://x#Intent;end",
            "file:///c:/x",
            "ms-settings:",
            "javascript:alert(1)",
            "https",
            "",
        ] {
            assert!(!is_web_link(t), "{t}");
        }
    }
}

/// A fresh random resume token for one transfer (never derived from the offer id).
pub fn new_resume_token() -> [u8; 16] {
    let mut t = [0u8; 16];
    getrandom::fill(&mut t).expect("the OS random source");
    t
}
