//! UniFFI surface for the Android app: start the node, join a pairing code,
//! confirm the SAS, send clipboard text; events are pushed to a Kotlin listener.

use std::sync::{Arc, Mutex};

use pb_identity::FilePeerStore;
use pb_protocol::control::{
    ClipboardText, ControlMsg, PairingCode, MAX_CLIPBOARD_IMAGE, MAX_CLIPBOARD_TEXT,
};
use pb_transport::{Joining, Node, NodeConfig, Session, SharedStore};

mod applog;
mod clip_echo;
mod incoming;

uniffi::setup_scaffolding!();

mod audio;
mod opus_enc;
mod rt_threads;
pub use audio::{AudioSink, PbAudioEnd, PbAudioOut};

#[derive(Debug, uniffi::Error)]
pub enum PbError {
    Failed {
        reason: String,
    },
    /// The sealed identity can't be read back (the Android keystore was reset, or the file is
    /// damaged). Retrying never helps: the user must reset and pair again.
    IdentityUnreadable {
        reason: String,
    },
}

impl std::fmt::Display for PbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Failed { reason } | Self::IdentityUnreadable { reason }) = self;
        f.write_str(reason)
    }
}

impl std::error::Error for PbError {}

impl From<uniffi::UnexpectedUniFFICallbackError> for PbError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        fail(e.reason)
    }
}

/// Gives the engine a fresh file descriptor each time it needs to read the file again (a resumed
/// send reads the start once to prove it matches, then the rest).
#[uniffi::export(with_foreign)]
pub trait FileOpener: Send + Sync {
    /// A detached descriptor (ParcelFileDescriptor.detachFd()) the engine takes ownership of, or a
    /// negative number when the file cannot be opened now (moved, permission gone).
    fn open(&self) -> i32;
}

/// Implemented in Kotlin with an Android Keystore AES-GCM key, so the identity
/// seed is never stored in clear.
#[uniffi::export(with_foreign)]
pub trait KeyWrapper: Send + Sync {
    fn wrap(&self, plain: Vec<u8>) -> Result<Vec<u8>, PbError>;
    fn unwrap(&self, sealed: Vec<u8>) -> Result<Vec<u8>, PbError>;
}

struct ForeignWrapper(Arc<dyn KeyWrapper>);

impl pb_identity::vault::SeedWrapper for ForeignWrapper {
    fn wrap(&self, plain: &[u8]) -> std::io::Result<Vec<u8>> {
        self.0.wrap(plain.to_vec()).map_err(std::io::Error::other)
    }
    fn unwrap(&self, sealed: &[u8]) -> std::io::Result<Vec<u8>> {
        self.0
            .unwrap(sealed.to_vec())
            .map_err(std::io::Error::other)
    }
}

/// A start-up failure as the app sees it: an unreadable identity is its own kind.
fn start_error(e: std::io::Error) -> PbError {
    if pb_identity::vault::is_unseal_error(&e) {
        PbError::IdentityUnreadable {
            reason: e.to_string(),
        }
    } else {
        fail(e)
    }
}

/// Starts over: removes this device's identity and pairings from `data_dir` (nothing else there).
/// Call it with no node running; the next [start_node] makes a new identity.
#[uniffi::export]
pub fn reset_identity(data_dir: String) -> Result<(), PbError> {
    pb_identity::vault::reset_identity(std::path::Path::new(&data_dir)).map_err(fail)
}

fn fail(e: impl std::fmt::Display) -> PbError {
    PbError::Failed {
        reason: e.to_string(),
    }
}

/// What this phone knows about one paired PC (see pb-transport `presence`): the one source for every status.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PbLinkState {
    /// Nothing heard from it yet in this run.
    Unknown,
    /// A dial to it is in flight.
    Connecting,
    /// A connection to it is open right now.
    Connected,
    /// Nothing is open; the last thing seen said it is there.
    Ready,
    /// It said it was going away (quit, paused, asleep).
    Away,
    /// The last attempt to reach it failed, or a connection to it went silent.
    CantReach,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct PbLink {
    pub peer_id: String,
    pub state: PbLinkState,
    /// Unix ms of the last sign of life, 0 if none in this run.
    pub last_contact_ms: u64,
    /// The last dial reached a device with another identity.
    pub changed: bool,
    /// The Wi-Fi's name as the PC says it; only while linked.
    #[uniffi(default = None)]
    pub network: Option<String>,
    /// The PC's battery in percent; only while linked.
    #[uniffi(default = None)]
    pub battery: Option<u8>,
    #[uniffi(default = false)]
    pub charging: bool,
    /// The PC's address on an open connection.
    #[uniffi(default = None)]
    pub addr: Option<String>,
}

/// What one `sync_clipboard` did: the PCs that took the copy and those that refused it.
#[derive(uniffi::Record, Clone, Debug, Default, PartialEq, Eq)]
pub struct PbClipSent {
    pub reached: Vec<String>,
    pub refused: Vec<String>,
}

fn links_of(node: &Node) -> Vec<PbLink> {
    use pb_transport::presence::Link;
    node.link_states()
        .into_iter()
        .map(|i| (node.device_state(&i.peer).unwrap_or_default(), i))
        .map(|(said, i)| PbLink {
            network: said.network,
            battery: said.battery.and_then(|b| u8::try_from(b).ok()),
            charging: said.charging,
            addr: node.peer_addr(&i.peer).map(|a| a.ip().to_string()),
            peer_id: i.peer.to_string(),
            state: match i.link {
                Link::Unknown => PbLinkState::Unknown,
                Link::Connecting => PbLinkState::Connecting,
                Link::Connected => PbLinkState::Connected,
                Link::Ready => PbLinkState::Ready,
                Link::Away => PbLinkState::Away,
                Link::CantReach => PbLinkState::CantReach,
            },
            last_contact_ms: i.last_contact_ms.unwrap_or(0),
            changed: node.peer_changed(&i.peer),
        })
        .collect()
}

/// Something the UI should show.
#[derive(uniffi::Enum)]
pub enum PbEvent {
    /// The state of every paired PC, sent whole whenever one of them changes (no ordering to get wrong).
    Links {
        links: Vec<PbLink>,
    },
    Connected {
        peer_name: String,
        peer_id: String,
    },
    Disconnected {
        peer_name: String,
        peer_id: String,
        reason: String,
    },
    /// The person removed this phone on that PC. `removed`: the PC is removed here too (`set_follow_removal`).
    RemovedByPeer {
        peer_name: String,
        peer_id: String,
        removed: bool,
    },
    /// This phone opened a session to the PC to send something (a notification): the PC is reachable now.
    Reached {
        peer_id: String,
    },
    Clipboard {
        peer_name: String,
        peer_id: String,
        text: String,
        sensitive: bool,
    },
    /// The PC asks for what is on this phone's clipboard (only for a PC whose clipboard switch is on). Android lets
    /// only the focused app read it: open a see-through window, read, then answer with `answer_clipboard_pull`,
    /// a picture through `send_clipboard_image_fd`, or `refuse_clipboard_pull`.
    ClipboardPull {
        peer_name: String,
        peer_id: String,
        want_image: bool,
        /// The PC asked by itself (its user came back to it): answer quietly, nothing is shown at the PC.
        auto: bool,
        /// How long ago the PC's own clipboard last changed (0: not known). A clip copied longer ago is older.
        pc_changed_ago_ms: u64,
    },
    /// Universal Clipboard: text copied on the PC (only when sync is on).
    RemoteClipboard {
        peer_name: String,
        peer_id: String,
        text: String,
        /// Marked private on the PC: keep it out of history, hide previews.
        sensitive: bool,
    },
    /// Universal Clipboard: a picture copied on the PC (only when image
    /// sharing is on). `path` is a PNG in the app's private incoming folder;
    /// Kotlin puts it on the clipboard and owns the file from here.
    RemoteImage {
        peer_name: String,
        peer_id: String,
        path: String,
    },
    /// A file offer was refused without asking because this PC is over its quota: `reason` is `too_many`
    /// (more than 30 offers a minute) or `no_space` (its in-flight files would not fit on the disk).
    OfferRefused {
        peer_name: String,
        peer_id: String,
        reason: String,
    },
    /// A file finished arriving; Kotlin moves it into Downloads/Phone Bridge.
    FileReceived {
        peer_name: String,
        peer_id: String,
        path: String,
        name: String,
        size: u64,
        /// Where the file sat in what was sent (`/` between the parts, already safe); empty at the top.
        #[uniffi(default = "")]
        folder: String,
    },
    /// A link or text shared from the PC.
    SharedText {
        peer_name: String,
        peer_id: String,
        text: String,
        is_link: bool,
    },
    /// Asks the UI to accept or decline (only when auto-accept is off);
    /// answer with `PbNode::answer_offer(id, ..)`.
    IncomingOffer {
        id: u64,
        peer_name: String,
        peer_id: String,
        name: String,
        size: u64,
        /// More than 0: the question is about a whole batch of this many files, `batch_total` bytes, and one
        /// answer covers it. 0: about `name` alone.
        #[uniffi(default = 0)]
        batch_count: u32,
        #[uniffi(default = 0)]
        batch_total: u64,
        /// The batch's folder for this file, to name in the question.
        #[uniffi(default = "")]
        folder: String,
    },
    /// A file that showed progress is over, either way: arrived (`failed` empty) or stopped, and why.
    /// Reaching the last byte is not the end: the check after it can still fail.
    TransferEnded {
        /// The same number as its `TransferProgress`; numbers of the two directions are apart.
        transfer: u64,
        failed: Option<String>,
    },
    TransferFailed {
        peer_name: String,
        peer_id: String,
        reason: String,
    },
    /// A paired PC asks to control this phone and "allow control" is off:
    /// ask the user, then answer with `PbNode::answer_offer(id, ..)`.
    ControlRequest {
        id: u64,
        peer_name: String,
        peer_id: String,
    },
    /// A paired PC asks to control this phone and "Relay control" is off, as it is after every
    /// session: send the user to Accessibility settings. The request waits for it to come on.
    ControlServiceNeeded {
        peer_name: String,
    },
    /// A paired PC asks to see this screen. Ask the user (unless `resume`:
    /// the capture from the same PC is still alive, answer at once), run
    /// Android's capture prompt, then call `PbNode::answer_screen(id, ..)`.
    ScreenRequest {
        id: u64,
        peer_name: String,
        peer_id: String,
        /// Long side of the video; 0 = native.
        max_long_side: u32,
        sharp: bool,
        dim: bool,
        /// Codecs the PC decodes, best first (1 H.265 Main10, 2 H.265, 3 H.264).
        codecs: Vec<u8>,
        resume: bool,
        /// The person at this phone asked this PC for it a moment ago ([`PbNode::start_here`]): skip Relay's own
        /// question, but only after *Never* and as "Allow once" (a locked phone still asks).
        #[uniffi(default = false)]
        armed: bool,
    },
    /// A paired PC asks to use this phone's camera. Ask the user (unless
    /// `resume`), make sure the camera permission is held, open the camera,
    /// then call `PbNode::answer_camera(id, ..)`.
    CameraRequest {
        id: u64,
        peer_name: String,
        peer_id: String,
        /// 0 back, 1 front.
        lens: u32,
        /// The 16:9 size wanted (1920x1080 or 1280x720).
        width: u32,
        height: u32,
        /// Codecs the PC decodes, best first (1 H.265 Main10, 2 H.265, 3 H.264).
        codecs: Vec<u8>,
        resume: bool,
        /// The person at this phone asked this PC for it a moment ago ([`PbNode::start_here`]): skip Relay's own
        /// question, but only after *Never* and as "Allow once" (a locked phone still asks).
        #[uniffi(default = false)]
        armed: bool,
    },
    /// A paired PC asks for this phone's audio (phone to PC). Ask the user
    /// (playback: Relay's own dialog unless the skip setting is on, then
    /// Android's projection dialog; microphone: always Relay's dialog and
    /// the RECORD_AUDIO grant), then call `PbNode::answer_audio_accept` with
    /// the format that will be sent, or `answer_audio_refuse`.
    AudioRequest {
        id: u64,
        peer_name: String,
        peer_id: String,
        /// 0 playback (system audio), 1 microphone.
        source: u8,
        sample_rate: u32,
        channels: u32,
        /// The PC's retry after a dead link, within the grace: re-attach the kept capture and accept at once,
        /// without asking. If nothing is kept any more, refuse it (no question).
        resume: bool,
        /// The person at this phone asked this PC for it a moment ago ([`PbNode::start_here`]): skip Relay's own
        /// question, but only after *Never* and as "Allow once" (a locked phone still asks).
        #[uniffi(default = false)]
        armed: bool,
    },
    /// The question `id` is over without an answer from the app (the PC gave
    /// up, the link dropped, the time ran out or `stop_audio(0)`): close the dialog.
    AudioAskEnded {
        id: u64,
    },
    /// The PC has the stream. `direction` 0 phone to PC (start sending),
    /// 1 PC to phone (frames arrive on the `AudioSink`; start the player).
    AudioStarted {
        peer_name: String,
        peer_id: String,
        direction: u8,
        source: u8,
        sample_rate: u32,
        channels: u32,
    },
    /// The PC this phone just asked for its audio says it will not play: no, closed, or nobody answered.
    PcAudioRefused {
        peer_name: String,
        peer_id: String,
    },
    /// An audio session ended (also after a failed start of an accepted one).
    AudioEnded {
        direction: u8,
        cause: PbAudioEnd,
    },
    /// The phone itself refused a request without asking: `reason` is the wire
    /// code (2 unavailable, 3 busy, 4 bad parameters).
    AudioRefused {
        peer_name: String,
        peer_id: String,
        direction: u8,
        source: u8,
        reason: u8,
    },
    /// A file transfer is under way (at most every 0.7 s, and once at the end).
    TransferProgress {
        /// One number for one transfer: the app's own for a file it sends, this library's for one it receives.
        transfer: u64,
        peer_name: String,
        peer_id: String,
        name: String,
        done: u64,
        total: u64,
        incoming: bool,
        /// Its place in the batch the PC sends (`batch_index` from 0); `batch_count` 0: it came alone, or this
        /// phone sends it.
        #[uniffi(default = 0)]
        batch_index: u32,
        #[uniffi(default = 0)]
        batch_count: u32,
    },
    /// The question `id` (`IncomingOffer`, `ControlRequest`, `ScreenRequest`
    /// or `CameraRequest`) is over without an answer from the app: the PC
    /// gave up or went away, or the time ran out. Close its notification and
    /// window; an answer now would do nothing. (Audio has `AudioAskEnded`.)
    AskEnded {
        id: u64,
    },
}

/// Cancel handles of the transfers running now: number, direction (true = incoming), handle.
static CANCELS: Mutex<Vec<(u64, bool, pb_transport::files::Cancel)>> = Mutex::new(Vec::new());
/// Numbers for the files this phone receives; for those it sends the app brings its own.
static INCOMING_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Cancels the running transfers `which` picks, by number and direction.
fn cancel_where(which: impl Fn(u64, bool) -> bool) {
    for (id, incoming, c) in CANCELS.lock().unwrap_or_else(|p| p.into_inner()).iter() {
        if which(*id, *incoming) {
            c.cancel();
        }
    }
}

/// Stops one file this phone sends as a pause: the PC keeps what it has, so sending it again goes on from there.
fn pause_sending(transfer: u64) {
    for (id, incoming, c) in CANCELS.lock().unwrap_or_else(|p| p.into_inner()).iter() {
        if (*id, *incoming) == (transfer, false) {
            c.pause();
        }
    }
}

/// A cancel handle for one transfer, registered until dropped.
struct CancelGuard {
    id: u64,
    incoming: bool,
    cancel: pb_transport::files::Cancel,
}

impl CancelGuard {
    fn new(id: u64, incoming: bool) -> Self {
        let cancel = pb_transport::files::Cancel::new();
        CANCELS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((id, incoming, cancel.clone()));
        Self {
            id,
            incoming,
            cancel,
        }
    }
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        CANCELS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(id, incoming, _)| (*id, *incoming) != (self.id, self.incoming));
    }
}

/// What the person reads when a file did not arrive. One refused for its size was never asked about, so it is named.
fn receive_failure(
    file: &str,
    refusal: Option<pb_transport::files::Refusal>,
    e: &pb_transport::Error,
) -> String {
    use pb_transport::{files::Refusal, Error};
    match (e, refusal) {
        (Error::TooLarge, Some(Refusal::OverCap)) => format!("{file} is over the 4 GB limit"),
        (Error::NoSpace, _) | (Error::TooLarge, Some(Refusal::NoSpace)) => {
            format!("Not enough space on this phone for {file}")
        }
        _ => e.to_string(),
    }
}

/// Progress callback for a transfer, rate-limited so the UI is not flooded.
fn progress_events(
    events: Events,
    transfer: u64,
    peer_name: String,
    peer_id: String,
    name: String,
    incoming: bool,
    (batch_index, batch_count): (u32, u32),
) -> pb_transport::files::Progress {
    let last = Mutex::new(None::<std::time::Instant>);
    Arc::new(move |done, total| {
        let due = {
            let mut l = last.lock().unwrap_or_else(|p| p.into_inner());
            let now = std::time::Instant::now();
            let due = done >= total
                || l.is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_millis(700));
            if due {
                *l = Some(now);
            }
            due
        };
        if due {
            push(
                &events,
                PbEvent::TransferProgress {
                    transfer,
                    peer_name: peer_name.clone(),
                    peer_id: peer_id.clone(),
                    name: name.clone(),
                    done,
                    total,
                    incoming,
                    batch_index,
                    batch_count,
                },
            );
        }
    })
}

#[derive(uniffi::Record)]
pub struct PbPeer {
    pub id: String,
    pub name: String,
    pub fingerprint: String,
}

/// Implemented in Kotlin (the foreground service); called from Rust threads.
///
/// Every callback returns `Result`: if the Kotlin side throws, UniFFI turns
/// it into `PbError` instead of a panic. A unit return would panic, and with
/// `panic = "abort"` that kills the app.
/// One file's place among several sent as one: `id` (any random number) and `index` stay the same for every retry
/// of the file; `folder` is relative, `/` between the parts.
#[derive(uniffi::Record)]
pub struct PbBatch {
    pub id: u64,
    pub index: u32,
    pub count: u32,
    pub total: u64,
    pub folder: String,
}

impl From<PbBatch> for pb_protocol::control::Batch {
    fn from(b: PbBatch) -> Self {
        Self {
            id: b.id,
            index: b.index,
            count: b.count,
            total: b.total,
            folder: b.folder,
        }
    }
}

#[uniffi::export(with_foreign)]
pub trait EventListener: Send + Sync {
    fn on_event(&self, event: PbEvent) -> Result<(), PbError>;
}

type Events = Arc<dyn EventListener>;

/// PC -> phone control: implemented by the Kotlin accessibility service,
/// which exists only while the user has it enabled. Called on a Rust thread.
#[uniffi::export(with_foreign)]
pub trait InputListener: Send + Sync {
    /// `kind`: 0 move (a=dx, b=dy), 1 button (a=button), 2 wheel (a=dx, b=dy),
    /// 3 key (a=scan code), 4 character (a=UTF-16 unit).
    fn on_input(&self, kind: u8, a: i32, b: i32, pressed: bool) -> Result<(), PbError>;
    /// Control started (`active`) or ended, with the controlling device.
    fn on_control(&self, active: bool, peer_name: String, peer_id: String) -> Result<(), PbError>;
}

/// A phone notification handed over by the Android listener.
#[derive(uniffi::Record)]
pub struct PbNotification {
    pub key: String,
    pub package: String,
    pub app_name: String,
    pub title: String,
    pub text: String,
    pub when_ms: i64,
    pub conversation: String,
    pub lines: Vec<String>,
    pub quiet: bool,
    pub private: bool,
    pub call: bool,
    pub actions: Vec<PbNotifyActionDesc>,
    /// The app icon as PNG; only needed the first time per app.
    pub icon_png: Option<Vec<u8>>,
    pub picture_jpeg: Option<Vec<u8>>,
}

#[derive(uniffi::Record)]
pub struct PbNotifyActionDesc {
    pub label: String,
    pub reply: bool,
}

#[derive(uniffi::Enum)]
pub enum PbNotifyActionKind {
    Dismiss,
    Button,
    Reply,
    Open,
    Silence,
}

/// Runs what a PC asked for on a notification (Kotlin). An error's reason
/// is shown to the user on the PC.
#[uniffi::export(with_foreign)]
pub trait NotifyHandler: Send + Sync {
    fn on_action(
        &self,
        key: String,
        kind: PbNotifyActionKind,
        index: u32,
        text: String,
    ) -> Result<(), PbError>;
}

/// The wire form of a notification (one-time code filled in) and its icon.
fn to_wire(n: PbNotification) -> (pb_protocol::control::Notification, Option<Vec<u8>>) {
    let otp =
        pb_transport::notify::find_otp(&format!("{} {}", n.title, n.text)).unwrap_or_default();
    let wire = pb_protocol::control::Notification {
        key: n.key,
        package: n.package,
        app_name: n.app_name,
        title: n.title,
        text: n.text,
        when_ms: n.when_ms,
        conversation: n.conversation,
        lines: n.lines,
        quiet: n.quiet,
        private: n.private,
        call: n.call,
        otp,
        actions: n
            .actions
            .into_iter()
            .map(|a| pb_protocol::control::NotifyActionDesc {
                label: a.label,
                reply: a.reply,
            })
            .collect(),
        icon_hash: Vec::new(),
        picture: n.picture_jpeg.unwrap_or_default(),
    };
    (wire, n.icon_png)
}

/// Send → shown-on-the-PC round trips since the last call (ms).
#[derive(uniffi::Record)]
pub struct PbConfirmStats {
    pub samples: u32,
    pub p50: u32,
    pub p95: u32,
}

/// The phone's answer to a screen request.
#[derive(uniffi::Record)]
pub struct PbScreenAccept {
    pub codec: u8,
    pub width: u32,
    pub height: u32,
    pub rotation: u16,
}

/// The phone's answer to a camera request.
#[derive(uniffi::Record)]
pub struct PbCameraAccept {
    pub codec: u8,
    pub width: u32,
    pub height: u32,
    pub rotation: u16,
    pub lens: u8,
}

/// What the encoder should do after a frame.
#[derive(uniffi::Record)]
pub struct PbAdvice {
    pub sent: bool,
    /// Ask the encoder for a key frame now.
    pub request_key: bool,
    /// New encoder bitrate (bits/s); 0 = unchanged.
    pub new_bitrate: u32,
}

fn advice(d: pb_video::Decision) -> PbAdvice {
    PbAdvice {
        sent: d.send,
        request_key: d.request_key,
        new_bitrate: d.new_bitrate.unwrap_or(0),
    }
}

/// What the person at the phone asks a PC to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PbStart {
    Screen,
    Camera,
    PhoneAudio,
    PcAudio,
}

impl PbStart {
    fn wire(self) -> pb_protocol::control::StartKind {
        use pb_protocol::control::StartKind as K;
        match self {
            PbStart::Screen => K::Screen,
            PbStart::Camera => K::Camera,
            PbStart::PhoneAudio => K::PhoneAudio,
            PbStart::PcAudio => K::PcAudio,
        }
    }
}

/// How long the phone's own tap answers for the request it asked for.
const ARM_TIME: std::time::Duration = std::time::Duration::from_secs(15);

/// How long a PC may say no to PC audio: its own question runs 60 s, and the no has to get here.
const PC_ASK_TIME: std::time::Duration = std::time::Duration::from_secs(75);

/// The last tap: that PC and that kind, until then. Only [`PbNode::start_here`] sets it, so nothing a PC sends
/// can. It is used up by the first matching request.
#[derive(Default)]
pub(crate) struct Arm(Mutex<Option<(pb_identity::PeerId, PbStart, std::time::Instant)>>);

impl Arm {
    fn set(&self, peer: pb_identity::PeerId, what: PbStart, now: std::time::Instant) {
        let time = if what == PbStart::PcAudio {
            PC_ASK_TIME
        } else {
            ARM_TIME
        };
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some((peer, what, now + time));
    }

    pub(crate) fn take(
        &self,
        peer: &pb_identity::PeerId,
        what: PbStart,
        now: std::time::Instant,
    ) -> bool {
        let mut slot = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let hit = slot.is_some_and(|(p, w, until)| p == *peer && w == what && now < until);
        if hit {
            *slot = None;
        }
        hit
    }

    fn clear(&self) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

/// Makes the phone ring for a paired PC (Kotlin).
#[uniffi::export(with_foreign)]
pub trait RingListener: Send + Sync {
    /// The PC `peer_id` asks this phone to ring (`on`) or to stop. True when it does; false (or no listener) tells
    /// the PC it is not allowed.
    fn on_ring(&self, peer_id: String, peer_name: String, on: bool) -> Result<bool, PbError>;
}

/// The PC window's state and input during a screen session (Kotlin).
#[uniffi::export(with_foreign)]
pub trait ScreenListener: Send + Sync {
    fn on_state(&self, active: bool, dim: bool) -> Result<(), PbError>;
    /// The PC could not decode: switch to its next codec (`next_codec`).
    fn on_codec_failed(&self) -> Result<(), PbError>;
    /// phase: 0 hover, 1 down, 2 move, 3 up; x, y: 0..=65535.
    fn on_touch(&self, phase: u8, x: u16, y: u16) -> Result<(), PbError>;
    fn on_pinch(&self, out: bool, x: u16, y: u16) -> Result<(), PbError>;
    fn on_key(&self, scancode: u16, pressed: bool) -> Result<(), PbError>;
    fn on_char(&self, unit: u16) -> Result<(), PbError>;
    /// 1 back, 2 home, 4 recents.
    fn on_button(&self, button: u8) -> Result<(), PbError>;
    fn on_wheel(&self, dx: i16, dy: i16) -> Result<(), PbError>;
    /// The session ended. `resumable`: the link dropped; keep capturing
    /// (paused) for 30 s in case the same PC asks again.
    fn on_stopped(&self, resumable: bool) -> Result<(), PbError>;
}

/// The camera session's events for Kotlin.
#[uniffi::export(with_foreign)]
pub trait CameraListener: Send + Sync {
    /// The PC wants the other lens (0 back, 1 front).
    fn on_lens(&self, lens: u8) -> Result<(), PbError>;
    /// The session ended. `resumable`: the link was lost, keep the camera
    /// for 30 s; otherwise close it.
    fn on_stopped(&self, resumable: bool) -> Result<(), PbError>;
}

/// After a dropped link, a new request from the same PC within the grace
/// resumes without asking.
struct Grace {
    peer: pb_identity::PeerId,
    until: std::time::Instant,
}

impl Grace {
    fn new(peer: pb_identity::PeerId, now: std::time::Instant) -> Self {
        Self {
            peer,
            until: now + pb_transport::screen::RESUME_GRACE,
        }
    }

    fn admits(&self, peer: &pb_identity::PeerId, now: std::time::Instant) -> bool {
        self.peer == *peer && now < self.until
    }
}

/// Take the resume grace only if it belongs to this PC and hasn't run out.
fn take_grace(
    slot: &mut Option<Grace>,
    peer: &pb_identity::PeerId,
    now: std::time::Instant,
) -> bool {
    if slot.as_ref().is_some_and(|g| g.admits(peer, now)) {
        *slot = None;
        true
    } else {
        false
    }
}

/// The user pressed Stop while the link was down: nothing to resume, and
/// that PC's retries are declined quietly.
fn stop_during_grace(
    grace: &mut Option<Grace>,
    user_stop: &mut Option<Grace>,
    now: std::time::Instant,
) {
    if let Some(g) = grace.take() {
        *user_stop = Some(Grace::new(g.peer, now));
    }
}

/// A new request from the PC whose session is still running means that
/// session is stale: the PC restarted before the phone noticed the lost link.
fn supersedes(current: Option<&pb_identity::PeerId>, new: &pb_identity::PeerId) -> bool {
    current == Some(new)
}

/// Records kept while the session's streams open (config, first key frame).
const SCREEN_PENDING: usize = 32;

/// Send the records that waited for the streams; stop at the first refused
/// one (the frames after it refer to it). True if one was refused.
fn flush_pending(
    waiting: Vec<pb_video::Record>,
    mut send: impl FnMut(pb_video::Record) -> bool,
) -> bool {
    for r in waiting {
        if !send(r) {
            return true;
        }
    }
    false
}

/// What a phone-screen session leaves for its PC when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndSlot {
    /// The user stopped it: that PC's requests are declined for a while.
    UserStop,
    /// The link dropped: that PC's next request resumes without asking.
    Grace,
}

/// `by_user`: Stop on the phone. `locked`: Android ended the projection as
/// the phone locked. `closed_by_pc`: the PC closed its window on purpose, so
/// its next request is a new share.
fn screen_end_record(by_user: bool, locked: bool, closed_by_pc: bool) -> Option<EndSlot> {
    if by_user {
        Some(EndSlot::UserStop)
    } else if locked || closed_by_pc {
        None
    } else {
        Some(EndSlot::Grace)
    }
}

/// One screen session, phone side: encoded frames go in here.
#[derive(uniffi::Object)]
pub struct PbScreen {
    sink: std::sync::OnceLock<pb_transport::screen::ScreenSink>,
    pending: Mutex<Vec<pb_video::Record>>,
    pacer: Mutex<pb_video::Pacer>,
    stopped: std::sync::atomic::AtomicBool,
    /// Android ended the projection because the phone locked.
    locked: std::sync::atomic::AtomicBool,
    /// A waiting frame was refused when the streams opened: the next
    /// advice asks the encoder for a key frame.
    want_key: std::sync::atomic::AtomicBool,
    /// The last control report (`SCREEN_CONTROL_*`, 0 none): one made before the streams open is sent from
    /// [`PbScreen::ready`].
    control: std::sync::atomic::AtomicU32,
}

impl PbScreen {
    fn new(codec: u8) -> Self {
        let target = if codec == pb_video::Codec::H264 as u8 {
            16_000_000
        } else {
            12_000_000
        };
        Self {
            sink: std::sync::OnceLock::new(),
            pending: Mutex::new(Vec::new()),
            pacer: Mutex::new(pb_video::Pacer::new(target)),
            stopped: std::sync::atomic::AtomicBool::new(false),
            locked: std::sync::atomic::AtomicBool::new(false),
            want_key: std::sync::atomic::AtomicBool::new(false),
            control: std::sync::atomic::AtomicU32::new(0),
        }
    }

    #[cfg(test)]
    fn pending_control(&self) -> u32 {
        self.control.load(std::sync::atomic::Ordering::Acquire)
    }

    /// The streams are open: send what waited.
    fn ready(&self, sink: pb_transport::screen::ScreenSink) {
        // Held until the sink is set: a frame sent meanwhile waits here and
        // goes out in order, never into a list nobody flushes again.
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let waiting = std::mem::take(&mut *pending);
        let stamps: Vec<i64> = waiting.iter().map(|r| r.pts_us).collect();
        let mut queued = 0;
        let refused = flush_pending(waiting, |r| {
            let ok = matches!(sink.send(r), pb_transport::screen::SendOutcome::Queued(_));
            queued += usize::from(ok);
            ok
        });
        let _ = self.sink.set(sink);
        drop(pending);
        // A control report made at share start, before the streams opened, goes out now.
        let control = self.control.load(std::sync::atomic::Ordering::Acquire);
        if control != 0 {
            if let Some(s) = self.sink.get() {
                s.control_state(control);
            }
        }
        if refused {
            let mut pacer = self.pacer.lock().unwrap_or_else(|p| p.into_inner());
            for &pts in &stamps[queued..] {
                pacer.unsent(pts);
            }
            pacer.queue_full(std::time::Instant::now());
            drop(pacer);
            self.want_key
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

#[uniffi::export]
impl PbScreen {
    /// An encoded unit (flags: 1 key, 2 codec config, 4 repeat).
    pub fn send_frame(&self, data: Vec<u8>, pts_us: i64, flags: u8) -> PbAdvice {
        let queued = self.sink.get().map_or(0, |s| s.queued_bytes());
        let d = self
            .pacer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .on_frame(std::time::Instant::now(), pts_us, flags, queued);
        if d.send {
            let r = pb_video::Record {
                pts_us,
                flags,
                payload: data,
            };
            let refused = match self.sink.get() {
                Some(sink) => sink.send(r) == pb_transport::screen::SendOutcome::Full,
                None => {
                    let mut p = self.pending.lock().unwrap_or_else(|p| p.into_inner());
                    // `ready` may have set the sink while we waited for the lock.
                    if let Some(sink) = self.sink.get() {
                        sink.send(r) == pb_transport::screen::SendOutcome::Full
                    } else {
                        let full = p.len() >= SCREEN_PENDING;
                        if !full {
                            p.push(r);
                        }
                        full
                    }
                }
            };
            if refused {
                // What follows would lack this frame as its reference:
                // drop up to the next key frame instead.
                let mut pacer = self.pacer.lock().unwrap_or_else(|p| p.into_inner());
                pacer.unsent(pts_us);
                return advice(pacer.queue_full(std::time::Instant::now()));
            }
        }
        let mut a = advice(d);
        if self
            .want_key
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            a.request_key = true;
        }
        a
    }

    /// Round trips measured since the last call (the stats log).
    pub fn take_confirm_stats(&self) -> PbConfirmStats {
        let mut v = self
            .pacer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take_confirm_ms();
        v.sort_unstable();
        let at = |q: f64| {
            v.get(((v.len() as f64 - 1.0) * q) as usize)
                .copied()
                .unwrap_or(0)
        };
        PbConfirmStats {
            samples: v.len() as u32,
            p50: at(0.5),
            p95: at(0.95),
        }
    }

    /// Something for the PC window to say ("Lower quality to save memory").
    pub fn notice(&self, text: String) {
        if let Some(s) = self.sink.get() {
            s.notice(&text);
        }
    }

    /// Whether this phone can act on the PC window's touch and keys now: 1 available, 2 Relay control is off,
    /// 3 this PC is not allowed to control the phone, 4 paused (locked, or a Relay prompt showing).
    pub fn control_state(&self, state: u32) {
        self.control
            .store(state, std::sync::atomic::Ordering::Release);
        if let Some(s) = self.sink.get() {
            s.control_state(state);
        }
    }

    /// Camera sessions: the lens now in use (0 back, 1 front), after a
    /// switch and when streaming starts. Dropped before the streams open
    /// (`CameraAccept` carried the lens then).
    pub fn send_lens(&self, lens: u8) {
        if let Some(s) = self.sink.get() {
            s.send_lens(lens);
        }
    }

    /// Android stopped the projection because the phone locked: not the
    /// user's Stop, so that PC is not declined, and not a dropped link to
    /// resume; the PC is told why.
    pub fn stop_locked(&self) {
        self.locked
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(s) = self.sink.get() {
            s.notice(pb_protocol::SCREEN_LOCKED_NOTICE);
            s.close();
        }
    }

    /// The user stopped sharing on the phone.
    pub fn stop(&self) {
        self.stopped
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(s) = self.sink.get() {
            s.close();
        }
    }
}

/// Encoder size for the phone screen (see `pb_video::size::fit_size`):
/// returns [width, height].
#[uniffi::export]
pub fn fit_size(width: u32, height: u32, max_long: u32, align_w: u32, align_h: u32) -> Vec<u32> {
    let max_long = if max_long == 0 {
        width.max(height)
    } else {
        max_long
    };
    let (w, h) = pb_video::size::fit_size((width, height), max_long, (align_w, align_h));
    vec![w, h]
}

/// Open the structured log at `root` (phone caps: 5 MiB a day, 30 days,
/// `total_cap_bytes` in all; 0 keeps 30 MiB). False if the folder cannot be
/// created. Calling it again replaces the logger.
#[uniffi::export]
pub fn log_init(root: String, total_cap_bytes: u64) -> bool {
    applog::init(&root, total_cap_bytes)
}

/// Append one metadata line. `stream` is events, transfers, network, perf or
/// crash; `fields_json` a flat JSON object (nesting and values over 256
/// characters are rejected and the line is dropped). Never put clipboard
/// text, notification text or file names in it.
#[uniffi::export]
pub fn log_event(stream: String, kind: String, fields_json: String) {
    applog::event(&stream, &kind, &fields_json);
}

/// Delete every day folder (the root stays). False when not initialised or
/// something could not be deleted.
#[uniffi::export]
pub fn log_clear_all() -> bool {
    applog::clear_all()
}

/// Bytes the logs take on disk (0 when not initialised).
#[uniffi::export]
pub fn log_size_bytes() -> u64 {
    applog::size_bytes()
}

/// Off stops writing (what is held is flushed first); on resumes.
#[uniffi::export]
pub fn log_set_enabled(on: bool) {
    applog::set_enabled(on);
}

/// Day folder names (`YYYY-MM-DD`), oldest first.
#[uniffi::export]
pub fn log_days() -> Vec<String> {
    applog::days()
}

/// Write everything held to disk (call when the app goes to the background).
#[uniffi::export]
pub fn log_flush() {
    applog::flush();
}

/// The phone's current UTC offset in seconds (`TimeZone.getOffset / 1000`):
/// the day folder follows local time. Call after `log_init` and when the
/// time zone changes.
#[uniffi::export]
pub fn log_set_tz_offset_secs(secs: i32) {
    applog::set_tz_offset_secs(secs);
}

/// The first of the PC's codecs (best first) the phone can encode.
#[uniffi::export]
pub fn choose_codec(pc: Vec<u8>, phone: Vec<u8>) -> Option<u8> {
    let list = |v: Vec<u8>| -> Vec<pb_video::Codec> {
        v.into_iter()
            .filter_map(|c| pb_video::Codec::from_u32(c.into()))
            .collect()
    };
    pb_video::codec::choose(&list(pc), &list(phone)).map(|c| c as u8)
}

/// The PC's next codec after `failed`, if any.
#[uniffi::export]
pub fn next_codec(failed: u8, pc: Vec<u8>) -> Option<u8> {
    let pc: Vec<pb_video::Codec> = pc
        .into_iter()
        .filter_map(|c| pb_video::Codec::from_u32(c.into()))
        .collect();
    pb_video::codec::next_after(pb_video::Codec::from_u32(failed.into())?, &pc).map(|c| c as u8)
}

type ScreenAnswer = Option<(PbScreenAccept, Arc<PbScreen>)>;
type CameraAnswer = Option<(PbCameraAccept, Arc<PbScreen>)>;

/// How long a control request waits for the user on the phone.
/// How long the phone waits for its own question and Android's prompt for a screen or camera share.
/// Shorter than the PC's wait ([`pb_transport::screen::ACCEPT_TIMEOUT`], counted from its send), so a
/// late yes never starts a share the PC already gave up on (finding BOTH-1 #7).
const SHARE_ANSWER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(35);

const CONTROL_ASK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// How long a control request waits while the user turns "Relay control" back on.
const CONTROL_SETUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(40);

fn push(events: &Events, e: PbEvent) {
    // A failing listener must never take the node down.
    let _ = events.on_event(e);
}

#[derive(uniffi::Object)]
pub struct PbNode {
    node: Node,
    joining: tokio::sync::Mutex<Option<Joining>>,
    /// The pairing [`Self::join_pairing`] started last, also while [`Self::confirm_pairing`] waits for the PC.
    join_watch: Mutex<Option<pb_transport::JoinWatch>>,
    shared: Arc<Shared>,
    spawner: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Sends [`PbEvent::Links`] on every change; holds the node, so it is ended at shutdown.
    link_watch: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

/// Which PCs a switch applies to: everyone (the global switch decides) or only the listed ids.
#[derive(Default)]
struct PeerSet(Mutex<Option<std::collections::HashSet<String>>>);

impl PeerSet {
    fn set(&self, ids: Vec<String>) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(ids.into_iter().collect());
    }

    /// True when any PC may use the feature: a list names at least one, or no list was set and the global is on.
    fn any(&self, global: &std::sync::atomic::AtomicBool) -> bool {
        match &*self.0.lock().unwrap_or_else(|p| p.into_inner()) {
            Some(ids) => !ids.is_empty(),
            None => global.load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// True when `peer` may use the feature: it is listed, or no list was set and the global switch is on.
    fn allows(&self, global: &std::sync::atomic::AtomicBool, peer: &str) -> bool {
        match &*self.0.lock().unwrap_or_else(|p| p.into_inner()) {
            Some(ids) => ids.contains(peer),
            None => global.load(std::sync::atomic::Ordering::Relaxed),
        }
    }
}

/// Whether phone notifications are shared with anyone now (the global switch, or a PC named by its own).
fn notify_wanted(sh: &Shared) -> bool {
    sh.notify_peers.any(&sh.notify_enabled)
}

/// Half-received files from a removed PC are not kept.
fn forget_partials(shared: &Shared, peer: pb_identity::PeerId) {
    if let Some(r) = &shared.resume {
        r.store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .forget_peer(peer);
    }
}

/// State shared between the node object and the session pumps.
struct Shared {
    events: Events,
    incoming_dir: std::path::PathBuf,
    /// Where a file that broke mid-transfer is kept so it can continue (M9.2); `None` when the folder is unusable.
    resume: Option<pb_transport::files::Resume>,
    auto_accept: std::sync::atomic::AtomicBool,
    clipboard_sync: std::sync::atomic::AtomicBool,
    /// Per-device switches. `None` means "use the global switch above"; `Some(ids)` means only these PCs.
    auto_accept_peers: PeerSet,
    clipboard_peers: PeerSet,
    notify_peers: PeerSet,
    /// Apply pictures copied on the PC ("Share copied images").
    clipboard_images: std::sync::atomic::AtomicBool,
    pending: Mutex<std::collections::HashMap<u64, tokio::sync::oneshot::Sender<bool>>>,
    last_remote_clip: Mutex<clip_echo::RemoteEcho>,
    input: Mutex<Option<Arc<dyn InputListener>>>,
    /// Accept PC control without asking (otherwise each request asks).
    allow_control: std::sync::atomic::AtomicBool,
    /// Ends the running control session, if any.
    control: Mutex<Option<pb_transport::SessionCloser>>,
    /// A control request is being asked or a session runs: further requests
    /// are declined (one cursor, one Stop button, one closer).
    control_busy: std::sync::atomic::AtomicBool,
    /// Unix ms of the last control request refused because "Relay control"
    /// was not running (0: none since the node started).
    control_refused: RefusalStamp,

    /// Phone notifications to paired PCs ("Notifications on PC").
    notify: pb_transport::notify::NotifyOutbox,
    notify_enabled: std::sync::atomic::AtomicBool,
    /// The phone's battery as the app last said it: percent, charging.
    battery: Mutex<(Option<u8>, bool)>,
    notify_handler: Mutex<Option<Arc<dyn NotifyHandler>>>,
    /// Kotlin calls in from its own threads; the outbox spawns tasks here.
    rt: tokio::runtime::Handle,
    ring_listener: Mutex<Option<Arc<dyn RingListener>>>,
    screen_listener: Mutex<Option<Arc<dyn ScreenListener>>>,
    /// A screen request is being asked or a session runs.
    screen_busy: std::sync::atomic::AtomicBool,
    screen_pending:
        Mutex<std::collections::HashMap<u64, tokio::sync::oneshot::Sender<ScreenAnswer>>>,
    screen_grace: Mutex<Option<Grace>>,
    /// The PC of the request being asked or the session running, and a way
    /// to end it when that PC asks again.
    screen_current: Mutex<Option<(pb_identity::PeerId, pb_transport::SessionCloser)>>,
    camera_listener: Mutex<Option<Arc<dyn CameraListener>>>,
    camera_busy: std::sync::atomic::AtomicBool,
    camera_pending:
        Mutex<std::collections::HashMap<u64, tokio::sync::oneshot::Sender<CameraAnswer>>>,
    camera_grace: Mutex<Option<Grace>>,
    camera_user_stop: Mutex<Option<Grace>>,
    camera_current: Mutex<Option<(pb_identity::PeerId, pb_transport::SessionCloser)>>,
    /// The user stopped sharing: requests from that PC are declined quietly
    /// for a while (the PC retries after a dropped link).
    screen_user_stop: Mutex<Option<Grace>>,
    audio: Arc<audio::AudioHub>,
    arm: Arc<Arm>,
    /// PC audio this phone's tap asked a PC for: only that PC may say it will not happen.
    pc_asked: Arm,
}

/// A picture from the PC is applied only when the user turned on clipboard
/// sync and, separately, sharing of copied images (both default off).
fn image_accepted(clipboard_sync: bool, clipboard_images: bool) -> bool {
    clipboard_sync && clipboard_images
}

/// What a PC control request meets before anyone is asked.
#[derive(Debug, PartialEq, Eq)]
enum ControlGate {
    /// Another request is being asked or a session runs.
    Busy,
    /// "Relay control" (the accessibility service) is not running.
    NoService,
    /// The user allows control without asking.
    Allowed,
    /// Ask the user (they may decline, or not answer in time).
    Ask,
}

/// `current()` once it has a value; `None` if `closed` finishes or `limit` passes first.
async fn wait_for_listener<T>(
    current: impl Fn() -> Option<T>,
    closed: impl std::future::Future<Output = ()>,
    limit: std::time::Duration,
) -> Option<T> {
    let wait = async {
        loop {
            if let Some(found) = current() {
                return found;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    };
    tokio::select! {
        found = tokio::time::timeout(limit, wait) => found.ok(),
        () = closed => None,
    }
}

fn control_gate(busy: bool, has_listener: bool, allow_control: bool) -> ControlGate {
    match () {
        _ if busy => ControlGate::Busy,
        _ if !has_listener => ControlGate::NoService,
        _ if allow_control => ControlGate::Allowed,
        _ => ControlGate::Ask,
    }
}

impl ControlGate {
    /// Only a refusal because the service was off is remembered for Home
    /// ("Control is off while a control request is waiting"); a busy phone or
    /// a user who declined is not something to fix.
    fn stamps_refusal(&self) -> bool {
        *self == Self::NoService
    }
}

/// When the last PC control request was refused because "Relay control" was
/// not running (unix ms, 0 for none). It must not outlive what it reports:
/// a served request or the service connecting clears it.
#[derive(Default)]
struct RefusalStamp(std::sync::atomic::AtomicU64);

impl RefusalStamp {
    /// A request met `gate`: only a refusal for the service being off counts.
    fn gate(&self, gate: &ControlGate, now_ms: u64) {
        if gate.stamps_refusal() {
            self.0.store(now_ms, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// A control session was accepted.
    fn served(&self) {
        self.0.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// The input listener was registered (`true`) or cleared.
    fn listener(&self, registered: bool) {
        if registered {
            self.served();
        }
    }

    fn get(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Unix time in milliseconds (0 if the clock is before 1970).
fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Whether the paired peer with this hex id was found reinstalled or reset
/// on the last attempt to reach it. Unknown or malformed ids: false.
fn changed_peer(node: &Node, peer_id: &str) -> bool {
    node.paired_peers()
        .into_iter()
        .find(|p| p.id.to_string() == peer_id)
        .is_some_and(|p| node.peer_changed(&p.id))
}

/// Name of a received picture inside the private incoming folder: safe
/// characters only, and the same content gets the same name.
fn image_file_name(png: &[u8]) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(png);
    let hex: String = h[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("clipboard-{hex}.png")
}

/// Folder inside incoming/ for received clipboard pictures. Its dot keeps it
/// apart from received files, whose names never start with one.
const IMAGE_DIR: &str = ".clipboard";

/// The id of a question to the user (the peer's own ids may repeat). None is used twice, by another kind of question or
/// by the next process: the Accept button of a notification left on screen would answer that question instead.
pub(crate) fn next_ask() -> u64 {
    static NEXT: std::sync::LazyLock<std::sync::atomic::AtomicU64> =
        std::sync::LazyLock::new(|| std::sync::atomic::AtomicU64::new(unix_ms()));
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Drop the pending question `id`; if the app never answered it (its entry
/// is still there: answering removes it), tell the app it is over.
fn end_ask<T>(pending: &Mutex<std::collections::HashMap<u64, T>>, id: u64, events: &Events) {
    let unanswered = pending
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&id)
        .is_some();
    if unanswered {
        push(events, PbEvent::AskEnded { id });
    }
}

/// What a killed process left in incoming/, its batches' folders included. A whole received file was
/// already reported "saved" to the sender, so it is returned to be offered
/// to the app again. Leftovers go: unfinished `.name.partial-*` files and
/// clipboard pictures (dot names), empty files (a name reserved just
/// before a rename that never happened; an empty file loses nothing) and empty folders.
fn recover_incoming(dir: &std::path::Path) -> Vec<(std::path::PathBuf, u64)> {
    let mut whole = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return whole;
    };
    for e in entries.flatten() {
        let path = e.path();
        // Of the entry itself: a link is never followed.
        let Ok(meta) = e.metadata() else { continue };
        let junk = e.file_name().to_string_lossy().starts_with('.');
        if meta.is_dir() {
            if junk {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                whole.extend(recover_incoming(&path));
                // Fails, as it should, while something is in it.
                let _ = std::fs::remove_dir(&path);
            }
        } else if junk || meta.len() == 0 {
            let _ = std::fs::remove_file(&path);
        } else {
            whole.push((path, meta.len()));
        }
    }
    whole
}

/// The folder of a received file below `root`, `/` between the parts; empty at the top.
fn folder_of(root: &std::path::Path, file: &std::path::Path) -> String {
    file.parent()
        .and_then(|p| p.strip_prefix(root).ok())
        .map(|p| {
            p.iter()
                .map(|c| c.to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

/// Text the clipboard sync sends: not empty, and within what the wire takes
/// (a longer one would fail after a full connect, on every sync).
fn syncable(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_CLIPBOARD_TEXT
}

/// A peer's codec list as Kotlin gets it: known codecs only (1 H.265
/// Main10, 2 H.265, 3 H.264); a cast would turn 257 into 1.
fn codec_list(codecs: &[u32]) -> Vec<u8> {
    codecs
        .iter()
        .filter(|c| pb_video::Codec::from_u32(**c).is_some())
        .filter_map(|c| u8::try_from(*c).ok())
        .collect()
}

/// A camera size the app supports: the 16:9 sizes the protocol names;
/// anything else asks for 1280x720.
fn camera_size(width: u32, height: u32) -> (u32, u32) {
    match (width, height) {
        (1920, 1080) | (1280, 720) => (width, height),
        _ => (1280, 720),
    }
}

/// A sender-chosen file name as the prompt and progress show it: the name
/// it will be saved under (no hidden or control characters, bounded).
fn shown_name(raw: &str) -> String {
    pb_transport::files::sanitize_file_name(raw)
}

fn clip_hash(text: &str) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(text.as_bytes()).into()
}

/// Start the node. `data_dir` holds the identity seed and the paired-peer list.
#[uniffi::export(async_runtime = "tokio")]
pub async fn start_node(
    data_dir: String,
    device_name: String,
    port: u16,
    key_wrapper: Arc<dyn KeyWrapper>,
    listener: Arc<dyn EventListener>,
) -> Result<Arc<PbNode>, PbError> {
    let dir = std::path::PathBuf::from(data_dir);
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let identity = pb_identity::vault::open_identity(&dir, &ForeignWrapper(key_wrapper))
        .map_err(start_error)?;
    let store: SharedStore = Arc::new(Mutex::new(
        FilePeerStore::open(dir.join("peers.txt")).map_err(fail)?,
    ));
    let config = NodeConfig {
        device_name,
        port: (port != 0).then_some(port),
        discovery_port: Some(pb_transport::discovery::DISCOVERY_PORT),
        tuning: Default::default(),
    };
    // A process the system killed mid-transfer or mid-save left things in
    // incoming/: partial files go, whole files are offered again below.
    let recovered = recover_incoming(&dir.join("incoming"));
    // A taken port falls back to one the system picks: peers learn it from discovery and pairing.
    let (node, ev) = Node::bind_or_any(&identity, store, config)
        .await
        .map_err(fail)?;
    // Which peers speak keyed discovery lives next to the peer list (never inside it).
    node.set_discovery2_path(dir.join("discovery2.txt"));
    // The sender was told "saved": hand each whole file to the app again
    // (it moves it to the save folder). The sender's name was not kept.
    let (sender, sender_id) = match node.paired_peers().as_slice() {
        [only] => (only.name.clone(), only.id.to_string()),
        _ => ("A paired device".to_owned(), String::new()),
    };
    for (path, size) in recovered {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder = folder_of(&dir.join("incoming"), &path);
        push(
            &listener,
            PbEvent::FileReceived {
                peer_name: sender.clone(),
                peer_id: sender_id.clone(),
                path: path.display().to_string(),
                name,
                size,
                folder,
            },
        );
    }
    let arm: Arc<Arm> = Arc::default();
    let shared = Arc::new(Shared {
        events: listener.clone(),
        incoming_dir: dir.join("incoming"),
        resume: pb_transport::files::Resume::open(&dir.join("partials")).ok(),
        auto_accept: std::sync::atomic::AtomicBool::new(true),
        clipboard_sync: std::sync::atomic::AtomicBool::new(false),
        auto_accept_peers: PeerSet::default(),
        clipboard_peers: PeerSet::default(),
        notify_peers: PeerSet::default(),
        clipboard_images: std::sync::atomic::AtomicBool::new(false),
        pending: Mutex::default(),
        last_remote_clip: Mutex::new(clip_echo::RemoteEcho::default()),
        input: Mutex::new(None),
        allow_control: std::sync::atomic::AtomicBool::new(false),
        control: Mutex::new(None),
        control_busy: std::sync::atomic::AtomicBool::new(false),
        control_refused: RefusalStamp::default(),

        notify: pb_transport::notify::NotifyOutbox::new(node.clone()),
        notify_enabled: std::sync::atomic::AtomicBool::new(false),
        battery: Mutex::default(),
        notify_handler: Mutex::new(None),
        rt: tokio::runtime::Handle::current(),
        ring_listener: Mutex::new(None),
        screen_listener: Mutex::new(None),
        screen_busy: std::sync::atomic::AtomicBool::new(false),
        screen_pending: Mutex::default(),
        screen_grace: Mutex::new(None),
        screen_current: Mutex::new(None),
        camera_listener: Mutex::new(None),
        camera_busy: std::sync::atomic::AtomicBool::new(false),
        camera_pending: Mutex::default(),
        camera_grace: Mutex::new(None),
        camera_user_stop: Mutex::new(None),
        camera_current: Mutex::new(None),
        screen_user_stop: Mutex::new(None),
        audio: Arc::new(audio::AudioHub::new(
            listener.clone(),
            node.audio_slots().clone(),
            arm.clone(),
        )),
        arm,
        pc_asked: Arm::default(),
    });
    // A session this phone opens to send notifications is contact too ("last seen" must not lag behind the PC's view).
    {
        let l = listener.clone();
        shared.notify.on_reached(move |id| {
            push(
                &l,
                PbEvent::Reached {
                    peer_id: id.to_string(),
                },
            )
        });
    }
    // The phone only joins pairings; drop host-side requests.
    drop(ev.pairings);
    let mut removals = ev.removals;
    {
        let (l, sh) = (listener.clone(), shared.clone());
        // Ends with the node, which holds the sender.
        tokio::spawn(async move {
            while let Some(r) = removals.recv().await {
                if r.removed {
                    forget_partials(&sh, r.peer);
                }
                push(
                    &l,
                    PbEvent::RemovedByPeer {
                        peer_name: r.name,
                        peer_id: r.peer.to_string(),
                        removed: r.removed,
                    },
                );
            }
        });
    }
    let mut sessions = ev.sessions;
    let sh = shared.clone();
    let spawner = tokio::spawn(async move {
        while let Some(s) = sessions.recv().await {
            tokio::spawn(pump(s, sh.clone()));
        }
    });
    let link_watch = {
        let (node, l) = (node.clone(), listener.clone());
        let notify = shared.notify.clone();
        let mut up = node.connected_peers();
        let mut changes = node.subscribe_links();
        tokio::spawn(async move {
            push(
                &l,
                PbEvent::Links {
                    links: links_of(&node),
                },
            );
            while changes.changed().await.is_ok() {
                push(
                    &l,
                    PbEvent::Links {
                        links: links_of(&node),
                    },
                );
                let now = node.connected_peers();
                for id in now.iter().filter(|id| !up.contains(id)) {
                    notify.catch_up(*id);
                }
                up = now;
            }
        })
    };
    Ok(Arc::new(PbNode {
        node,
        joining: tokio::sync::Mutex::new(None),
        join_watch: Mutex::new(None),
        shared,
        spawner: Mutex::new(Some(spawner)),
        link_watch: Mutex::new(Some(link_watch)),
    }))
}

#[cfg(target_os = "android")]
fn fd_to_file(fd: i32) -> Result<std::fs::File, PbError> {
    android_init::file_from_fd(fd)
}

#[cfg(not(target_os = "android"))]
fn fd_to_file(_fd: i32) -> Result<std::fs::File, PbError> {
    Err(fail("file descriptors are only accepted on Android"))
}

async fn pump(mut s: Session, sh: Arc<Shared>) {
    use pb_transport::files::{receive_offer_with, refused_anyway, Received, DEFAULT_MAX_FILE};
    use pb_transport::quota::{Ask, Verdict};
    let name = s.peer_name.clone();
    let pid = s.peer.to_string();
    applog::session_open();
    push(
        &sh.events,
        PbEvent::Connected {
            peer_name: name.clone(),
            peer_id: pid.clone(),
        },
    );
    let mut actions =
        pb_transport::notify::RateWindow::new(pb_transport::notify::MAX_ACTIONS_PER_SEC);
    let reason = loop {
        match s.recv().await {
            Ok(Some(ControlMsg::ScreenStart(start))) => {
                break screen_session(s, start, sh.clone(), name.clone()).await;
            }
            Ok(Some(ControlMsg::AudioStart(start))) => {
                let audio = sh.audio.clone();
                break audio.serve(s, start, name.clone()).await;
            }
            Ok(Some(ControlMsg::CameraStart(start))) => {
                break camera_session(s, start, sh.clone(), name.clone()).await;
            }
            Ok(Some(ControlMsg::NotifySyncRequest(_))) => {
                // Off: an empty list, so the PC clears what it still shows.
                let answered = if sh.notify_peers.allows(&sh.notify_enabled, &pid) {
                    sh.notify.answer_sync_request(&s).await
                } else {
                    s.send(ControlMsg::NotifySync(Default::default())).await
                };
                if let Err(e) = answered {
                    break e.to_string();
                }
                let _ = s.finish().await;
                break "notifications synced".to_owned();
            }
            Ok(Some(ControlMsg::NotifyAction(a))) => {
                if !actions.hit() {
                    s.closer().close(b"action flood");
                    break "action flood".to_owned();
                }
                let id = a.id;
                let (ok, reason) = match run_notify_action(&sh, &pid, a).await {
                    Ok(()) => (true, String::new()),
                    Err(e) => (false, e.to_string()),
                };
                let result = pb_protocol::control::NotifyActionResult { id, ok, reason };
                if let Err(e) = s.send(ControlMsg::NotifyActionResult(result)).await {
                    break e.to_string();
                }
            }
            Ok(Some(ControlMsg::ClipboardText(c))) => push(
                &sh.events,
                PbEvent::Clipboard {
                    peer_name: name.clone(),
                    peer_id: pid.clone(),
                    text: c.text,
                    sensitive: c.sensitive,
                },
            ),
            Ok(Some(ControlMsg::ClipboardPull(p))) => {
                if sh.clipboard_peers.allows(&sh.clipboard_sync, &pid) {
                    push(
                        &sh.events,
                        PbEvent::ClipboardPull {
                            peer_name: name.clone(),
                            peer_id: pid.clone(),
                            want_image: p.want_image,
                            auto: p.auto,
                            pc_changed_ago_ms: p.pc_changed_ago_ms,
                        },
                    );
                } else {
                    let no = pb_protocol::control::ClipboardPullResult {
                        ok: false,
                        reason: "Share clipboard is off on the phone for this PC".into(),
                    };
                    let _ = s.send(ControlMsg::ClipboardPullResult(no)).await;
                }
                let _ = s.finish().await;
                break "clipboard pull".to_owned();
            }
            Ok(Some(ControlMsg::ClipboardUpdate(u))) => {
                if sh.clipboard_peers.allows(&sh.clipboard_sync, &pid) {
                    sh.last_remote_clip
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .received(clip_hash(&u.text), std::time::Instant::now());
                    push(
                        &sh.events,
                        PbEvent::RemoteClipboard {
                            peer_name: name.clone(),
                            peer_id: pid.clone(),
                            text: u.text,
                            sensitive: u.sensitive,
                        },
                    );
                } else {
                    s.close_declined();
                    break "clipboard refused".to_owned();
                }
            }
            Ok(Some(ControlMsg::StartRefused(r))) => {
                let now = std::time::Instant::now();
                // Taken from anyone, shown only for the PC just asked.
                if r.kind == pb_protocol::control::StartKind::PcAudio as i32
                    && sh.pc_asked.take(&s.peer, PbStart::PcAudio, now)
                {
                    push(
                        &sh.events,
                        PbEvent::PcAudioRefused {
                            peer_name: name.clone(),
                            peer_id: pid.clone(),
                        },
                    );
                }
                s.close_taken();
                break "start refused".to_owned();
            }
            Ok(Some(ControlMsg::Ring(r))) => {
                let listener = sh
                    .ring_listener
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let (peer_id, peer_name) = (pid.clone(), name.clone());
                // Off the async threads: it starts an Android activity.
                let done = tokio::task::spawn_blocking(move || {
                    listener.is_some_and(|l| l.on_ring(peer_id, peer_name, r.on).unwrap_or(false))
                })
                .await
                .unwrap_or(false);
                if done {
                    s.close_taken();
                } else {
                    s.close_declined();
                }
                break "ring".to_owned();
            }
            Ok(Some(ControlMsg::InputStart(start))) => {
                // Possible only while the accessibility service is running;
                // then automatic if the user allows control, else ask.
                let mut listener = sh.input.lock().ok().and_then(|g| g.clone());
                let busy = sh
                    .control_busy
                    .swap(true, std::sync::atomic::Ordering::AcqRel);
                let mut gate = control_gate(
                    busy,
                    listener.is_some(),
                    sh.allow_control.load(std::sync::atomic::Ordering::Relaxed),
                );
                // Home reads the time, in case this request ends up refused.
                sh.control_refused.gate(&gate, unix_ms());
                if gate == ControlGate::NoService {
                    push(
                        &sh.events,
                        PbEvent::ControlServiceNeeded {
                            peer_name: name.clone(),
                        },
                    );
                    listener = wait_for_listener(
                        || sh.input.lock().ok().and_then(|g| g.clone()),
                        s.closed(),
                        CONTROL_SETUP_TIMEOUT,
                    )
                    .await;
                    gate = control_gate(
                        busy,
                        listener.is_some(),
                        sh.allow_control.load(std::sync::atomic::Ordering::Relaxed),
                    );
                }
                let accept = match gate {
                    ControlGate::Busy | ControlGate::NoService => false,
                    ControlGate::Allowed => true,
                    ControlGate::Ask => {
                        let ask = next_ask();
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        sh.pending
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(ask, tx);
                        push(
                            &sh.events,
                            PbEvent::ControlRequest {
                                id: ask,
                                peer_name: name.clone(),
                                peer_id: pid.clone(),
                            },
                        );
                        // No answer in time, or the PC gave up: no.
                        let answer = tokio::select! {
                            r = tokio::time::timeout(CONTROL_ASK_TIMEOUT, rx) => {
                                r.ok().and_then(|r| r.ok()).unwrap_or(false)
                            }
                            () = s.closed() => false,
                        };
                        end_ask(&sh.pending, ask, &sh.events);
                        answer
                    }
                };
                if accept {
                    sh.control_refused.served();
                }
                let listener = listener.filter(|_| accept);
                if let Some(l) = &listener {
                    *sh.control.lock().unwrap_or_else(|p| p.into_inner()) = Some(s.closer());
                    let _ = l.on_control(true, name.clone(), pid.clone());
                }
                let l2 = listener.clone();
                let _ = pb_transport::input::receive_input(&mut s, start, accept, move |e| {
                    use pb_protocol::InputEvent as E;
                    let Some(l) = &l2 else { return };
                    match e {
                        E::MouseMove { dx, dy } => {
                            let _ = l.on_input(0, dx.into(), dy.into(), false);
                        }
                        E::MouseButton { button, pressed } => {
                            let _ = l.on_input(1, button.into(), 0, pressed);
                        }
                        E::Wheel { dx, dy } => {
                            let _ = l.on_input(2, dx.into(), dy.into(), false);
                        }
                        E::Key { scancode, pressed } => {
                            let _ = l.on_input(3, scancode.into(), 0, pressed);
                        }
                        E::Char { unit } => {
                            let _ = l.on_input(4, unit.into(), 0, false);
                        }
                        // Absolute input belongs to screen sessions only.
                        E::Touch { .. } | E::Pinch { .. } => {}
                    }
                })
                .await;
                if let Some(l) = &listener {
                    sh.control.lock().unwrap_or_else(|p| p.into_inner()).take();
                    let _ = l.on_control(false, name.clone(), pid.clone());
                }
                if !busy {
                    sh.control_busy
                        .store(false, std::sync::atomic::Ordering::Release);
                }
                break "input done".to_owned();
            }
            Ok(Some(ControlMsg::Offer(offer))) => {
                let is_image = offer.kind == pb_protocol::control::OfferKind::ClipboardImage as i32;
                let refusal =
                    pb_transport::files::refusal(&sh.incoming_dir, offer.size, DEFAULT_MAX_FILE);
                // The same file again while its old receive still waits on a dead link: that one ends first (it
                // holds the reservation and the partial), and nobody is asked about this file twice.
                let again =
                    match incoming::supersede(&pid, &offer.resume_token, &offer.name, offer.size) {
                        Some(gone) => {
                            let _ =
                                tokio::time::timeout(std::time::Duration::from_secs(2), gone).await;
                            true
                        }
                        None => false,
                    };
                // A PC over its quota is refused before anything asks the person; the reservation is held
                // until the file is done.
                let permit = (offer.kind == pb_protocol::control::OfferKind::File as i32)
                    .then(|| s.admit(&offer, pb_transport::files::free_bytes(&sh.incoming_dir)));
                let over_quota = permit.as_ref().and_then(|r| r.as_ref().err().copied());
                let permit = permit.and_then(|r| r.ok());
                let batch_id = offer.batch.as_ref().map(|b| b.id);
                if let Some(id) = batch_id {
                    incoming::batch_seen(&pid, id, std::time::Instant::now());
                    // Cancelled here: the batch's answer is now no.
                    if incoming::batch_refused(&pid, id) {
                        s.answer_batch(id, false);
                    }
                }
                // What the batch already says about this file.
                let verdict = permit
                    .as_ref()
                    .map(|p| p.verdict(&offer.name))
                    .unwrap_or(Verdict::Ask(Ask::File));
                let batch = offer
                    .batch
                    .clone()
                    .filter(|_| verdict == Verdict::Ask(Ask::Batch));
                let accept = if let Some(why) = over_quota {
                    push(
                        &sh.events,
                        PbEvent::OfferRefused {
                            peer_name: name.clone(),
                            peer_id: pid.clone(),
                            reason: match why {
                                pb_transport::quota::QuotaRefusal::NotEnoughSpace => "no_space",
                                _ => "too_many",
                            }
                            .to_owned(),
                        },
                    );
                    false
                } else if is_image {
                    // Governed by the clipboard switches, never by the file prompt.
                    image_accepted(
                        sh.clipboard_peers.allows(&sh.clipboard_sync, &pid),
                        sh.clipboard_images
                            .load(std::sync::atomic::Ordering::Relaxed),
                    )
                } else if refused_anyway(&offer, &sh.incoming_dir, DEFAULT_MAX_FILE) {
                    // The answer would not count: the person hears why below instead of being asked.
                    false
                } else if verdict == Verdict::Decline {
                    false
                } else if verdict == Verdict::Accept
                    || again
                    || sh.auto_accept_peers.allows(&sh.auto_accept, &pid)
                {
                    // Taken without asking is the batch's yes: its other files are then not counted one by one.
                    if let Some(b) = &batch {
                        s.answer_batch(b.id, true);
                    }
                    true
                } else {
                    let ask = next_ask();
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    sh.pending
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(ask, tx);
                    push(
                        &sh.events,
                        PbEvent::IncomingOffer {
                            id: ask,
                            peer_name: name.clone(),
                            peer_id: pid.clone(),
                            name: shown_name(&offer.name),
                            size: offer.size,
                            batch_count: batch.as_ref().map_or(0, |b| b.count),
                            batch_total: batch.as_ref().map_or(0, |b| b.total),
                            folder: offer.batch.as_ref().map_or_else(String::new, |b| {
                                folder_of(
                                    std::path::Path::new(""),
                                    &pb_transport::files::batch_path(&b.folder).join("file"),
                                )
                            }),
                        },
                    );
                    let answered = tokio::select! {
                        r = tokio::time::timeout(pb_transport::files::OFFER_TIMEOUT, rx) => {
                            r.ok().and_then(|r| r.ok())
                        }
                        () = s.closed() => None,
                    };
                    end_ask(&sh.pending, ask, &sh.events);
                    // Nobody answering is not the batch's answer: its next file asks again.
                    if let (Some(b), Some(yes)) = (&batch, answered) {
                        s.answer_batch(b.id, yes);
                    }
                    answered.unwrap_or(false)
                };
                let file_name = shown_name(&offer.name);
                let started = std::time::Instant::now();
                let transfer = INCOMING_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let guard = CancelGuard::new(transfer, true);
                // Text, links and pictures for the clipboard are no transfers: the app lists none for them.
                let is_file = offer.kind == pb_protocol::control::OfferKind::File as i32;
                let running = (accept && is_file).then(|| {
                    incoming::Running::start(
                        &pid,
                        &offer.resume_token,
                        &offer.name,
                        offer.size,
                        batch_id,
                    )
                });
                let superseded = async {
                    match &running {
                        Some(r) => r.superseded().await,
                        None => std::future::pending().await,
                    }
                };
                let part = offer.batch.as_ref().map_or((0, 0), |b| (b.index, b.count));
                let receiving = receive_offer_with(
                    &mut s,
                    offer,
                    accept,
                    &sh.incoming_dir,
                    DEFAULT_MAX_FILE,
                    {
                        let mut o = pb_transport::files::TransferOpts::new(
                            is_file.then(|| {
                                progress_events(
                                    sh.events.clone(),
                                    transfer,
                                    name.clone(),
                                    pid.clone(),
                                    file_name.clone(),
                                    true,
                                    part,
                                )
                            }),
                            Some(guard.cancel.clone()),
                        );
                        o.no_space = matches!(
                            over_quota,
                            Some(pb_transport::quota::QuotaRefusal::NotEnoughSpace)
                        );
                        match &sh.resume {
                            Some(r) => o.with_resume(r.clone()),
                            None => o,
                        }
                    },
                );
                // Dropped without a cancel, so that the partial stays for the new offer to continue.
                let received = tokio::select! {
                    r = receiving => r,
                    () = superseded => Err(pb_transport::Error::Cancelled),
                };
                drop(guard);
                // The reservation first: the new offer waits for `running` to go.
                drop(permit);
                drop(running);
                if let Some(id) = batch_id {
                    incoming::batch_seen(&pid, id, std::time::Instant::now());
                }
                if is_file {
                    push(
                        &sh.events,
                        PbEvent::TransferEnded {
                            transfer,
                            failed: received
                                .as_ref()
                                .err()
                                .map(|e| receive_failure(&file_name, refusal, e)),
                        },
                    );
                }
                match received {
                    Ok(Received::File { path, size }) => {
                        applog::file_done(
                            "received",
                            &file_name,
                            size,
                            started.elapsed().as_secs_f64(),
                        );
                        push(
                            &sh.events,
                            PbEvent::FileReceived {
                                folder: folder_of(&sh.incoming_dir, &path),
                                peer_name: name.clone(),
                                peer_id: pid.clone(),
                                path: path.display().to_string(),
                                name: path
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or(file_name),
                                size,
                            },
                        );
                    }
                    // A retry of a file already saved and shown: nothing new for the app.
                    Ok(Received::Again) => applog::file_done(
                        "received",
                        &file_name,
                        0,
                        started.elapsed().as_secs_f64(),
                    ),
                    Ok(Received::Text(t)) => push(
                        &sh.events,
                        PbEvent::SharedText {
                            peer_name: name.clone(),
                            peer_id: pid.clone(),
                            text: t,
                            is_link: false,
                        },
                    ),
                    Ok(Received::Link(l)) => push(
                        &sh.events,
                        PbEvent::SharedText {
                            peer_name: name.clone(),
                            peer_id: pid.clone(),
                            text: l,
                            is_link: true,
                        },
                    ),
                    Ok(Received::Image(png)) => {
                        // Apart from received files, so a restart never
                        // takes a picture for one (see `recover_incoming`).
                        let images = sh.incoming_dir.join(IMAGE_DIR);
                        let path = images.join(image_file_name(&png));
                        // Up to 10 MiB: off the async threads (2 on the phone).
                        let p = path.clone();
                        let saved = tokio::task::spawn_blocking(move || {
                            std::fs::create_dir_all(&images).and_then(|()| std::fs::write(&p, &png))
                        })
                        .await
                        .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
                        push(
                            &sh.events,
                            match saved {
                                Ok(()) => PbEvent::RemoteImage {
                                    peer_name: name.clone(),
                                    peer_id: pid.clone(),
                                    path: path.display().to_string(),
                                },
                                Err(e) => PbEvent::TransferFailed {
                                    peer_name: name.clone(),
                                    peer_id: pid.clone(),
                                    reason: e.to_string(),
                                },
                            },
                        );
                    }
                    Err(pb_transport::Error::Declined) => {}
                    Err(e) => {
                        applog::file_failed("received", &file_name, &e.to_string());
                        push(
                            &sh.events,
                            PbEvent::TransferFailed {
                                peer_name: name.clone(),
                                peer_id: pid.clone(),
                                reason: receive_failure(&file_name, refusal, &e),
                            },
                        );
                    }
                }
                break "transfer done".to_owned();
            }
            Ok(Some(_)) => {}
            Ok(None) => {
                // Read to the end: the PC's send is confirmed.
                s.close_taken();
                break "closed".to_owned();
            }
            Err(e) => break e.to_string(),
        }
    };
    applog::session_close(&reason);
    push(
        &sh.events,
        PbEvent::Disconnected {
            peer_name: name,
            peer_id: pid.clone(),
            reason,
        },
    );
}

/// The camera is free for the next request.
fn release_camera(sh: &Shared) {
    *sh.camera_current.lock().unwrap_or_else(|p| p.into_inner()) = None;
    sh.camera_busy
        .store(false, std::sync::atomic::Ordering::Release);
}

/// A PC asked to use this phone's camera: ask (or resume), then run the session.
async fn camera_session(
    s: Session,
    start: pb_protocol::control::CameraStart,
    sh: Arc<Shared>,
    name: String,
) -> String {
    use std::sync::atomic::Ordering;
    let peer = s.peer;
    let pid = peer.to_string();
    if sh.camera_busy.swap(true, Ordering::AcqRel) {
        // The same PC asking again: its old session is stale (it restarted
        // before the phone noticed the lost link).
        let stale = match sh
            .camera_current
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            Some((p, closer)) if supersedes(Some(p), &peer) => {
                closer.close(b"camera superseded");
                true
            }
            _ => false,
        };
        let mut free = false;
        if stale {
            for _ in 0..60 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                if !sh.camera_busy.swap(true, Ordering::AcqRel) {
                    free = true;
                    break;
                }
            }
        }
        if !free {
            let _ = pb_transport::camera::serve_camera(s, start, None).await;
            return "camera busy".into();
        }
    }
    *sh.camera_current.lock().unwrap_or_else(|p| p.into_inner()) = Some((peer, s.closer()));
    let now = std::time::Instant::now();
    let armed = sh.arm.take(&peer, PbStart::Camera, now);
    if armed {
        // A tap on this phone is newer than its Stop.
        sh.camera_user_stop
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take_if(|g| g.peer == peer);
    }
    let stopped_by_user = sh
        .camera_user_stop
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .is_some_and(|g| g.admits(&peer, now));
    if stopped_by_user {
        let _ = pb_transport::camera::serve_camera(s, start, None).await;
        release_camera(&sh);
        return "camera stopped by the user".into();
    }
    let resume = take_grace(
        &mut sh.camera_grace.lock().unwrap_or_else(|p| p.into_inner()),
        &peer,
        now,
    );
    let ask = next_ask();
    let (tx, rx) = tokio::sync::oneshot::channel();
    sh.camera_pending
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(ask, tx);
    push(
        &sh.events,
        PbEvent::CameraRequest {
            id: ask,
            peer_name: name,
            peer_id: pid.clone(),
            lens: start.lens.min(1),
            width: camera_size(start.width, start.height).0,
            height: camera_size(start.width, start.height).1,
            codecs: codec_list(&start.codecs),
            resume,
            armed,
        },
    );
    // Our ask, then the camera permission and opening the camera.
    let answer = tokio::select! {
        r = tokio::time::timeout(SHARE_ANSWER_TIMEOUT, rx) => {
            r.ok().and_then(|r| r.ok()).flatten()
        }
        () = s.closed() => None,
    };
    end_ask(&sh.camera_pending, ask, &sh.events);
    let Some((acc, cam)) = answer else {
        let _ = pb_transport::camera::serve_camera(s, start, None).await;
        release_camera(&sh);
        return "camera declined".into();
    };
    let accept = pb_protocol::control::CameraAccept {
        id: 0,
        codec: acc.codec.into(),
        width: acc.width,
        height: acc.height,
        rotation: acc.rotation.into(),
        lens: acc.lens.into(),
    };
    let server = match pb_transport::camera::serve_camera(s, start, Some(accept)).await {
        Ok(server) => server,
        Err(e) => {
            if let Some(l) = sh.camera_listener.lock().ok().and_then(|g| g.clone()) {
                let _ = l.on_stopped(false);
            }
            release_camera(&sh);
            return e.to_string();
        }
    };
    let (sink, mut events) = server.into_parts();
    cam.ready(sink);
    let mut closed_by_pc = false;
    while let Some(ev) = events.recv().await {
        use pb_transport::camera::CameraEvent as E;
        match ev {
            E::Feedback(pts) => cam
                .pacer
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .on_feedback(std::time::Instant::now(), pts),
            E::Lens(lens) => {
                if let Some(l) = sh.camera_listener.lock().ok().and_then(|g| g.clone()) {
                    let _ = l.on_lens(lens as u8);
                }
            }
            E::Closed { by_peer } => {
                closed_by_pc = by_peer;
                break;
            }
        }
    }
    let by_user = cam.stopped.load(Ordering::Acquire);
    if !closed_by_pc || by_user {
        let slot = if by_user {
            &sh.camera_user_stop
        } else {
            &sh.camera_grace
        };
        *slot.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(Grace::new(peer, std::time::Instant::now()));
    }
    if let Some(l) = sh.camera_listener.lock().ok().and_then(|g| g.clone()) {
        let _ = l.on_stopped(!by_user && !closed_by_pc);
    }
    release_camera(&sh);
    "camera ended".into()
}

/// The screen is free for the next request.
fn release_screen(sh: &Shared) {
    *sh.screen_current.lock().unwrap_or_else(|p| p.into_inner()) = None;
    sh.screen_busy
        .store(false, std::sync::atomic::Ordering::Release);
}

/// A PC asked to see this screen: ask (or resume), then run the session.
async fn screen_session(
    s: Session,
    start: pb_protocol::control::ScreenStart,
    sh: Arc<Shared>,
    name: String,
) -> String {
    use std::sync::atomic::Ordering;
    let peer = s.peer;
    let pid = peer.to_string();
    if sh.screen_busy.swap(true, Ordering::AcqRel) {
        // The same PC asking again: end its stale session as a lost link
        // (the capture waits), so this request resumes it.
        let stale = match sh
            .screen_current
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            Some((p, closer)) if supersedes(Some(p), &peer) => {
                closer.close(b"screen superseded");
                true
            }
            _ => false,
        };
        let mut free = false;
        if stale {
            for _ in 0..60 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                if !sh.screen_busy.swap(true, Ordering::AcqRel) {
                    free = true;
                    break;
                }
            }
        }
        if !free {
            let _ = pb_transport::screen::serve_screen(s, start, None).await;
            return "screen busy".into();
        }
    }
    *sh.screen_current.lock().unwrap_or_else(|p| p.into_inner()) = Some((peer, s.closer()));
    let now = std::time::Instant::now();
    let armed = sh.arm.take(&peer, PbStart::Screen, now);
    if armed {
        // A tap on this phone is newer than its Stop.
        sh.screen_user_stop
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take_if(|g| g.peer == peer);
    }
    let stopped_by_user = sh
        .screen_user_stop
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .is_some_and(|g| g.admits(&peer, now));
    if stopped_by_user {
        let _ = pb_transport::screen::serve_screen(s, start, None).await;
        release_screen(&sh);
        return "screen stopped by the user".into();
    }
    let resume = take_grace(
        &mut sh.screen_grace.lock().unwrap_or_else(|p| p.into_inner()),
        &peer,
        now,
    );
    let ask = next_ask();
    let (tx, rx) = tokio::sync::oneshot::channel();
    sh.screen_pending
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(ask, tx);
    push(
        &sh.events,
        PbEvent::ScreenRequest {
            id: ask,
            peer_name: name,
            peer_id: pid.clone(),
            max_long_side: start.max_long_side,
            sharp: start.sharp,
            dim: start.dim,
            codecs: codec_list(&start.codecs),
            resume,
            armed,
        },
    );
    // Our ask, then Android's capture prompt.
    let answer = tokio::select! {
        r = tokio::time::timeout(SHARE_ANSWER_TIMEOUT, rx) => {
            r.ok().and_then(|r| r.ok()).flatten()
        }
        () = s.closed() => None,
    };
    end_ask(&sh.screen_pending, ask, &sh.events);
    let Some((acc, screen)) = answer else {
        let _ = pb_transport::screen::serve_screen(s, start, None).await;
        release_screen(&sh);
        return "screen declined".into();
    };
    let accept = pb_protocol::control::ScreenAccept {
        id: 0,
        codec: acc.codec.into(),
        width: acc.width,
        height: acc.height,
        rotation: acc.rotation.into(),
    };
    let server = match pb_transport::screen::serve_screen(s, start, Some(accept)).await {
        Ok(server) => server,
        Err(e) => {
            release_screen(&sh);
            if let Some(l) = sh.screen_listener.lock().ok().and_then(|g| g.clone()) {
                let _ = l.on_stopped(false);
            }
            return e.to_string();
        }
    };
    let (sink, mut events) = server.into_parts();
    screen.ready(sink);
    let mut closed_by_pc = false;
    while let Some(ev) = events.recv().await {
        use pb_transport::screen::ScreenEvent as E;
        let listener = sh.screen_listener.lock().ok().and_then(|g| g.clone());
        match ev {
            E::Feedback(pts) => screen
                .pacer
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .on_feedback(std::time::Instant::now(), pts),
            E::State(st) => {
                if let Some(l) = listener {
                    let _ = if st.codec_failed {
                        l.on_codec_failed()
                    } else {
                        l.on_state(st.active, st.dim)
                    };
                }
            }
            E::Input(e) => {
                if let Some(l) = listener {
                    forward_screen_input(&*l, e);
                }
            }
            E::Closed { by_peer } => {
                closed_by_pc = by_peer;
                break;
            }
        }
    }
    let by_user = screen.stopped.load(Ordering::Acquire);
    let record = screen_end_record(by_user, screen.locked.load(Ordering::Acquire), closed_by_pc);
    if let Some(r) = record {
        let slot = match r {
            EndSlot::UserStop => &sh.screen_user_stop,
            EndSlot::Grace => &sh.screen_grace,
        };
        *slot.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(Grace::new(peer, std::time::Instant::now()));
    }
    // Kotlin hears the end before another request can start (it checks
    // which session ended, so a quick resume is never paused by it).
    if let Some(l) = sh.screen_listener.lock().ok().and_then(|g| g.clone()) {
        let _ = l.on_stopped(record == Some(EndSlot::Grace));
    }
    release_screen(&sh);
    "screen ended".into()
}

fn forward_screen_input(l: &dyn ScreenListener, e: pb_protocol::InputEvent) {
    use pb_protocol::{InputEvent as E, TouchPhase};
    let _ = match e {
        E::Touch { phase, x, y } => {
            let p = match phase {
                TouchPhase::Hover => 0,
                TouchPhase::Down => 1,
                TouchPhase::Move => 2,
                TouchPhase::Up => 3,
            };
            l.on_touch(p, x, y)
        }
        E::Pinch { out, x, y } => l.on_pinch(out, x, y),
        E::Key { scancode, pressed } => l.on_key(scancode, pressed),
        E::Char { unit } => l.on_char(unit),
        E::MouseButton {
            button,
            pressed: true,
        } => l.on_button(button),
        E::Wheel { dx, dy } => l.on_wheel(dx, dy),
        E::MouseButton { .. } | E::MouseMove { .. } => Ok(()),
    };
}

/// Hand a PC's notification action to Kotlin (off the async threads: it
/// sends Android intents).
async fn run_notify_action(
    sh: &Shared,
    peer: &str,
    a: pb_protocol::control::NotifyAction,
) -> Result<(), PbError> {
    use pb_protocol::control::{NotifyActionKind as K, MAX_REPLY_TEXT};
    let off = || fail("Notifications on PC is off on the phone");
    if !sh.notify_peers.allows(&sh.notify_enabled, peer) {
        return Err(off());
    }
    let handler = sh
        .notify_handler
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
        .ok_or_else(off)?;
    let kind = match K::try_from(a.kind) {
        Ok(K::Dismiss) => PbNotifyActionKind::Dismiss,
        Ok(K::Button) => PbNotifyActionKind::Button,
        Ok(K::Reply) => PbNotifyActionKind::Reply,
        Ok(K::Open) => PbNotifyActionKind::Open,
        Ok(K::Silence) => PbNotifyActionKind::Silence,
        Err(_) => return Err(fail("Unknown action")),
    };
    let text = pb_transport::notify::truncate_utf8(&a.text, MAX_REPLY_TEXT).to_owned();
    tokio::task::spawn_blocking(move || handler.on_action(a.key, kind, a.index, text))
        .await
        .map_err(fail)?
}

#[uniffi::export(async_runtime = "tokio")]
impl PbNode {
    pub fn peer_id(&self) -> String {
        self.node.peer_id().to_string()
    }

    pub fn fingerprint(&self) -> String {
        self.node.peer_id().fingerprint()
    }

    /// False when another app holds the discovery port: moved peers can't be found automatically.
    pub fn discovery_active(&self) -> bool {
        self.node.discovery_active()
    }

    pub fn addresses(&self) -> Vec<String> {
        self.node.addrs()
    }

    pub fn peers(&self) -> Vec<PbPeer> {
        self.node
            .paired_peers()
            .into_iter()
            .map(|p| PbPeer {
                id: p.id.to_string(),
                fingerprint: p.id.fingerprint(),
                name: p.name,
            })
            .collect()
    }

    /// Start pairing with a code shown by another device. Returns the 6-digit
    /// SAS to show the user; call [`Self::confirm_pairing`] with their answer.
    pub async fn join_pairing(&self, code: String) -> Result<String, PbError> {
        let code: PairingCode = code.parse().map_err(fail)?;
        let joining = self.node.join(&code).await.map_err(fail)?;
        let sas = joining.sas.clone();
        *self.join_watch.lock().unwrap_or_else(|p| p.into_inner()) = Some(joining.watch());
        *self.joining.lock().await = Some(joining);
        Ok(sas)
    }

    /// Returns when the pairing [`Self::join_pairing`] started is over, with why: the PC's user said no, or the
    /// connection was lost.
    pub async fn pairing_ended(&self) -> String {
        let watch = self
            .join_watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        match watch {
            Some(w) => w.ended().await.to_string(),
            None => "no pairing in progress".into(),
        }
    }

    /// The user stopped waiting for the PC's answer.
    pub fn cancel_pairing(&self) {
        let watch = self
            .join_watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(w) = watch {
            w.cancel();
        }
    }

    /// The user's answer to "does the other device show the same code?".
    /// Returns the paired device's name.
    pub async fn confirm_pairing(&self, accept: bool) -> Result<String, PbError> {
        let joining = self
            .joining
            .lock()
            .await
            .take()
            .ok_or_else(|| fail("no pairing in progress"))?;
        let name = joining.decide(accept).await.map(|p| p.name).map_err(fail)?;
        self.share_state();
        Ok(name)
    }
}

impl PbNode {
    /// What each paired PC hears about this phone over the link.
    fn share_state(&self) {
        // Held until every PC has the value, so two callers can't publish out of order. Nothing that holds a lock
        // taken below ever takes this one.
        let held = self
            .shared
            .battery
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (battery, charging) = *held;
        for p in self.node.paired_peers() {
            let passes = self
                .shared
                .notify_peers
                .allows(&self.shared.notify_enabled, &p.id.to_string());
            self.node.set_device_state(
                &p.id,
                pb_protocol::control::DeviceState {
                    network: None,
                    battery: battery.map(u32::from),
                    charging,
                    notifications: Some(passes),
                },
            );
        }
    }

    fn find(&self, peer_id: &str) -> Result<pb_identity::PeerId, PbError> {
        self.node
            .paired_peers()
            .into_iter()
            .find(|p| p.id.to_string() == peer_id)
            .map(|p| p.id)
            .ok_or_else(|| fail("not a paired device"))
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl PbNode {
    /// True when the paired PC with this id answered with another identity
    /// the last time this phone tried to reach it (it was reset or
    /// reinstalled): it no longer recognises this phone. Unknown ids: false.
    pub fn peer_changed(&self, peer_id: String) -> bool {
        changed_peer(&self.node, &peer_id)
    }

    /// Unix ms of the most recent PC control request refused because
    /// "Relay control" was not running on this phone; 0 if none.
    pub fn control_refused_at(&self) -> u64 {
        self.shared.control_refused.get()
    }

    /// Ids of the paired devices that are connected right now.
    pub fn connected_peers(&self) -> Vec<String> {
        self.node
            .connected_peers()
            .into_iter()
            .map(|p| p.to_string())
            .collect()
    }

    /// "Disconnect everything": closes every connection to a paired PC. Pairing is untouched; the app also clears
    /// every "always allow" and pauses itself (Kotlin side).
    pub async fn disconnect_all(&self) {
        self.shared.arm.clear();
        self.shared.pc_asked.clear();
        self.node.close_all(b"disconnect").await;
    }

    pub fn unpair(&self, peer_id: String) -> bool {
        self.try_unpair(peer_id).unwrap_or(false)
    }

    /// [`Self::unpair`] for the Remove button: `false` when it was not
    /// paired; an error when the removal could not be saved, and then the
    /// device is still paired and can still connect: tell the user.
    pub fn try_unpair(&self, peer_id: String) -> Result<bool, PbError> {
        match self
            .node
            .paired_peers()
            .into_iter()
            .find(|p| p.id.to_string() == peer_id)
        {
            Some(p) => {
                let removed = self.node.try_unpair(&p.id).map_err(fail)?;
                forget_partials(&self.shared, p.id);
                Ok(removed)
            }
            None => Ok(false),
        }
    }

    /// Answer a `PbEvent::ClipboardPull` with the clipboard text: the PC puts it on its clipboard. Unlike
    /// `sync_clipboard` it sends even text that matches the last clip received from the PC (the PC asked for it).
    pub async fn answer_clipboard_pull(
        &self,
        peer_id: String,
        text: String,
        sensitive: bool,
    ) -> Result<(), PbError> {
        if text.len() > MAX_CLIPBOARD_TEXT {
            return Err(fail(format!("text is over {MAX_CLIPBOARD_TEXT} bytes")));
        }
        let peer = self
            .node
            .paired_peers()
            .into_iter()
            .find(|p| p.id.to_string() == peer_id)
            .ok_or_else(|| fail("not a paired device"))?;
        let update = pb_protocol::control::ClipboardUpdate {
            hash: clip_hash(&text).to_vec(),
            text,
            sensitive,
        };
        let session = self.node.connect(&peer.id).await.map_err(fail)?;
        session
            .send(ControlMsg::ClipboardUpdate(update))
            .await
            .map_err(fail)?;
        session.finish().await.map_err(fail)
    }

    /// Answer a `PbEvent::ClipboardPull` with a reason nothing was sent (locked, nothing copied, ...).
    /// Answer a `PbEvent::ClipboardPull` with "nothing new": the clip on this phone was already sent, or it is
    /// older than what the PC holds. The PC stays quiet for an automatic pull.
    pub async fn answer_clipboard_unchanged(&self, peer_id: String) -> Result<(), PbError> {
        let peer = self
            .node
            .paired_peers()
            .into_iter()
            .find(|p| p.id.to_string() == peer_id)
            .ok_or_else(|| fail("not a paired device"))?;
        let session = self.node.connect(&peer.id).await.map_err(fail)?;
        session
            .send(ControlMsg::ClipboardPullResult(
                pb_protocol::control::ClipboardPullResult {
                    ok: true,
                    reason: String::new(),
                },
            ))
            .await
            .map_err(fail)?;
        session.finish().await.map_err(fail)
    }

    pub async fn refuse_clipboard_pull(
        &self,
        peer_id: String,
        reason: String,
    ) -> Result<(), PbError> {
        let peer = self
            .node
            .paired_peers()
            .into_iter()
            .find(|p| p.id.to_string() == peer_id)
            .ok_or_else(|| fail("not a paired device"))?;
        let session = self.node.connect(&peer.id).await.map_err(fail)?;
        session
            .send(ControlMsg::ClipboardPullResult(
                pb_protocol::control::ClipboardPullResult {
                    ok: false,
                    reason: reason.chars().take(200).collect(),
                },
            ))
            .await
            .map_err(fail)?;
        session.finish().await.map_err(fail)
    }

    /// Send clipboard text to a paired device (user action only).
    pub async fn send_clipboard(
        &self,
        peer_id: String,
        text: String,
        sensitive: bool,
    ) -> Result<(), PbError> {
        if text.len() > MAX_CLIPBOARD_TEXT {
            return Err(fail(format!("text is over {MAX_CLIPBOARD_TEXT} bytes")));
        }
        let peer = self
            .node
            .paired_peers()
            .into_iter()
            .find(|p| p.id.to_string() == peer_id)
            .ok_or_else(|| fail("not a paired device"))?;
        let session = self.node.connect(&peer.id).await.map_err(fail)?;
        session
            .send(ControlMsg::ClipboardText(ClipboardText { text, sensitive }))
            .await
            .map_err(fail)?;
        session.finish().await.map_err(fail)
    }

    /// Share a file that can be sent again from where a broken link stopped: `token` (16 bytes,
    /// chosen once per file and kept for the retries) lets the PC match what it kept. `opener`
    /// supplies a fresh descriptor whenever the file must be read again. `transfer` is the app's own number for it, in
    /// its events and for `cancel_transfer`; it holds from the call on, so a send can be cancelled before its first byte.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_file_resumable(
        &self,
        transfer: u64,
        peer_id: String,
        opener: Arc<dyn FileOpener>,
        name: String,
        size: u64,
        mime: String,
        token: Vec<u8>,
    ) -> Result<(), PbError> {
        self.send_file_in_batch(transfer, peer_id, opener, name, size, mime, token, None, 0)
            .await
    }

    /// [`PbNode::send_file_resumable`] for one file of a batch (`batch` null for a single file) that keeps the date it
    /// was last changed (`modified`, Unix seconds, 0 unknown). Send the first file of a batch alone until it is
    /// answered; on "declined" stop the batch. A PC without `batch` gets a plain offer.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_file_in_batch(
        &self,
        transfer: u64,
        peer_id: String,
        opener: Arc<dyn FileOpener>,
        name: String,
        size: u64,
        mime: String,
        token: Vec<u8>,
        batch: Option<PbBatch>,
        modified: i64,
    ) -> Result<(), PbError> {
        // Before the first descriptor is asked for: the app looks there whether Cancel was tapped by now.
        let guard = CancelGuard::new(transfer, false);
        // The first descriptor Kotlin hands out is detached and ours to close: take it before any check can
        // fail, and keep it for the first read.
        let first = {
            let fd = opener.open();
            (fd >= 0).then(|| fd_to_file(fd)).transpose()?
        };
        let token: [u8; 16] = token
            .try_into()
            .map_err(|_| fail("the resume token must be 16 bytes"))?;
        let peer = self.find(&peer_id)?;
        let mut first = first;
        let started = std::time::Instant::now();
        let peer_name = self
            .node
            .paired_peers()
            .into_iter()
            .find(|p| p.id == peer)
            .map(|p| p.name)
            .unwrap_or_default();
        let sent = self
            .node
            .send_file_resumable(
                &peer,
                &name,
                size,
                &mime,
                move || {
                    if let Some(f) = first.take() {
                        return Ok(tokio::fs::File::from_std(f));
                    }
                    let fd = opener.open();
                    if fd < 0 {
                        return Err(std::io::Error::other("the file cannot be opened"));
                    }
                    fd_to_file(fd)
                        .map(tokio::fs::File::from_std)
                        .map_err(|e| std::io::Error::other(e.to_string()))
                },
                token,
                pb_transport::files::TransferOpts {
                    batch: batch.map(Into::into),
                    modified,
                    ..pb_transport::files::TransferOpts::new(
                        Some(progress_events(
                            self.shared.events.clone(),
                            transfer,
                            peer_name,
                            peer.to_string(),
                            name.clone(),
                            false,
                            (0, 0),
                        )),
                        Some(guard.cancel.clone()),
                    )
                },
            )
            .await;
        drop(guard);
        match &sent {
            Ok(_) => applog::file_done("sent", &name, size, started.elapsed().as_secs_f64()),
            Err(e) => applog::file_failed("sent", &name, &e.to_string()),
        }
        sent.map(|_| ()).map_err(fail)
    }

    /// Send a picture (PNG, read from the detached `fd`) for the PC to put on
    /// its clipboard. This call takes ownership of the fd. Refused over
    /// `MAX_CLIPBOARD_IMAGE`; the PC declines it when its image switch is off.
    pub async fn send_clipboard_image_fd(&self, peer_id: String, fd: i32) -> Result<(), PbError> {
        use tokio::io::AsyncReadExt;
        let file = fd_to_file(fd)?;
        let peer = self.find(&peer_id)?;
        let mut png = Vec::new();
        tokio::fs::File::from_std(file)
            .take(MAX_CLIPBOARD_IMAGE as u64 + 1)
            .read_to_end(&mut png)
            .await
            .map_err(fail)?;
        if png.len() > MAX_CLIPBOARD_IMAGE {
            return Err(fail("the picture is over 10 MB"));
        }
        self.node
            .send_clipboard_image(&peer, png)
            .await
            .map_err(fail)
    }

    /// Share text or a link with a paired device.
    pub async fn send_text(
        &self,
        peer_id: String,
        text: String,
        is_link: bool,
    ) -> Result<(), PbError> {
        let peer = self.find(&peer_id)?;
        self.node
            .send_text(&peer, &text, is_link)
            .await
            .map_err(fail)
    }

    /// Universal Clipboard, phone -> PC. Skips text that just arrived from
    /// the PC so the two clipboards never bounce the same text. The PCs in
    /// `had` have this copy already. Returns the PCs it reached now and those
    /// that refused it: the app tries again only for the rest.
    pub async fn sync_clipboard(
        &self,
        text: String,
        sensitive: bool,
        had: Vec<String>,
    ) -> Result<PbClipSent, PbError> {
        if !self
            .shared
            .clipboard_sync
            .load(std::sync::atomic::Ordering::Relaxed)
            || !syncable(&text)
        {
            return Err(fail(
                "Clipboard sharing is off or the copied text cannot be shared",
            ));
        }
        let h = clip_hash(&text);
        if self
            .shared
            .last_remote_clip
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .suppresses(h, std::time::Instant::now())
        {
            return Err(fail("The copied text came from the PC"));
        }
        // All peers at once: one that is away must not delay or block the rest.
        let peers: Vec<_> = self
            .node
            .paired_peers()
            .into_iter()
            .filter(|p| {
                self.shared
                    .clipboard_peers
                    .allows(&self.shared.clipboard_sync, &p.id.to_string())
            })
            .collect();
        if peers.is_empty() {
            return Err(fail("No paired PC has clipboard sharing enabled"));
        }
        let tasks: Vec<_> = peers
            .iter()
            .map(|p| p.id)
            .filter(|id| !had.contains(&id.to_string()))
            .map(|id| {
                let node = self.node.clone();
                let update = pb_protocol::control::ClipboardUpdate {
                    text: text.clone(),
                    hash: h.to_vec(),
                    sensitive,
                };
                let sent = tokio::spawn(async move {
                    let s = node.connect(&id).await?;
                    s.send(ControlMsg::ClipboardUpdate(update)).await?;
                    s.finish().await
                });
                (id, sent)
            })
            .collect();
        let mut out = PbClipSent::default();
        for (id, t) in tasks {
            match t.await {
                Ok(Ok(())) => out.reached.push(id.to_string()),
                Ok(Err(pb_transport::Error::Declined)) => out.refused.push(id.to_string()),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Register (service connected) or clear (service gone) the PC-control handler.
    pub fn set_input_listener(&self, listener: Option<Arc<dyn InputListener>>) {
        self.shared.control_refused.listener(listener.is_some());
        if let Ok(mut g) = self.shared.input.lock() {
            *g = listener;
        }
    }

    /// Accept PC control requests without asking.
    pub fn set_allow_control(&self, on: bool) {
        self.shared
            .allow_control
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// End the running PC control session now (the user turned control off).
    pub fn stop_control(&self) {
        if let Some(c) = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            c.close(b"stopped on the phone");
        }
    }

    /// Remove a PC here too when the person removed this phone there (off until set).
    pub fn set_follow_removal(&self, on: bool) {
        self.node.set_follow_removal(on);
    }

    /// Which PCs may send files without a prompt. Replaces the global switch for the PCs it names.
    pub fn set_auto_accept_peers(&self, ids: Vec<String>) {
        self.shared.auto_accept_peers.set(ids);
    }

    /// Which PCs share the clipboard with this phone (both directions).
    pub fn set_clipboard_peers(&self, ids: Vec<String>) {
        self.shared.clipboard_peers.set(ids);
    }

    /// Which PCs get this phone's notifications and may act on them.
    pub fn set_notify_peers(&self, ids: Vec<String>) {
        self.shared.notify.set_allowed(Some(ids.clone()));
        self.shared.notify_peers.set(ids);
        self.share_state();
    }

    /// The phone's battery, told to each linked PC.
    pub fn set_battery(&self, percent: Option<u8>, charging: bool) {
        *self
            .shared
            .battery
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = (percent, charging);
        self.share_state();
    }

    pub fn set_auto_accept(&self, on: bool) {
        self.shared
            .auto_accept
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// A notification was posted or updated (no-op while "Notifications on
    /// PC" is off).
    pub fn notify_posted(&self, n: PbNotification) {
        let (wire, icon) = to_wire(n);
        if !notify_wanted(&self.shared) {
            // Kept track of, so a later sync is right; nothing is sent.
            self.shared.notify.note(wire);
            return;
        }
        let _rt = self.shared.rt.enter();
        self.shared.notify.post(wire, icon);
    }

    pub fn notify_removed(&self, key: String) {
        if !notify_wanted(&self.shared) {
            self.shared.notify.forget(&key);
            return;
        }
        let _rt = self.shared.rt.enter();
        self.shared.notify.remove(&key);
    }

    /// What is on the phone already when the listener connects (not sent).
    pub fn notify_seed(&self, list: Vec<PbNotification>) {
        self.shared
            .notify
            .seed(list.into_iter().map(|n| to_wire(n).0).collect());
    }

    pub fn set_notify_enabled(&self, on: bool) {
        self.shared
            .notify_enabled
            .store(on, std::sync::atomic::Ordering::Relaxed);
        self.share_state();
    }

    /// Answer a `ScreenRequest`: `None` declines. Accepting returns the
    /// session to feed encoded frames into.
    pub fn answer_screen(&self, id: u64, accept: Option<PbScreenAccept>) -> Option<Arc<PbScreen>> {
        let tx = self
            .shared
            .screen_pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id)?;
        match accept {
            Some(a) => {
                let screen = Arc::new(PbScreen::new(a.codec));
                tx.send(Some((a, screen.clone()))).ok()?;
                Some(screen)
            }
            None => {
                let _ = tx.send(None);
                None
            }
        }
    }

    /// Answer a `CameraRequest`: `None` declines. Accepting returns the
    /// session to feed encoded frames into.
    pub fn answer_camera(&self, id: u64, accept: Option<PbCameraAccept>) -> Option<Arc<PbScreen>> {
        let tx = self
            .shared
            .camera_pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id)?;
        match accept {
            Some(a) => {
                let cam = Arc::new(PbScreen::new(a.codec));
                tx.send(Some((a, cam.clone()))).ok()?;
                Some(cam)
            }
            None => {
                let _ = tx.send(None);
                None
            }
        }
    }

    /// Register (the audio player exists) or clear the receiver of PC audio.
    /// Without one, PC to phone requests are refused as unavailable.
    pub fn set_audio_sink(&self, sink: Option<Arc<dyn AudioSink>>) {
        self.shared.audio.set_sink(sink);
    }

    /// Accept an `AudioRequest`: send audio in this format (the request's
    /// rate and channels) with `codec` (0 raw PCM, 1 Opus). Returns the handle
    /// to feed frames into: PCM, or one Opus packet per call.
    pub fn answer_audio_accept(
        &self,
        id: u64,
        sample_rate: u32,
        channels: u32,
        codec: u32,
    ) -> Option<Arc<PbAudioOut>> {
        self.shared.audio.accept(id, sample_rate, channels, codec)
    }

    /// Refuse an `AudioRequest` with a wire reason code (1 declined,
    /// 2 unavailable, 3 busy, 4 bad parameters, 5 no permission,
    /// 6 app blocks capture; others read as declined).
    pub fn answer_audio_refuse(&self, id: u64, reason: u8) {
        self.shared.audio.refuse(id, reason);
    }

    /// The operating-system ids of the threads that carry the network work (the
    /// async runtime's workers), for the app to raise while audio is shared.
    /// Empty off Linux/Android. Holds each worker for a moment (at most 200 ms
    /// when one is busy): call it once, off the main thread, and keep the result.
    pub fn network_thread_ids(&self) -> Vec<i32> {
        let rt = &self.shared.rt;
        let n = rt.metrics().num_workers();
        let mut ids: Vec<i32> = rt_threads::on_each_worker(
            rt,
            n,
            std::time::Duration::from_millis(200),
            rt_threads::this_thread_id,
        )
        .into_iter()
        .flatten()
        .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// End the audio session (or the open question) of `direction` (0 phone to
    /// PC, 1 PC to phone). The PC is told. False when none is running.
    pub fn stop_audio(&self, direction: u8) -> bool {
        self.shared.audio.stop(direction)
    }

    /// One log line about the audio arriving from the PC (counts only).
    pub fn audio_rx_stats(&self) -> String {
        self.shared.audio.rx_stats_line()
    }

    /// Whether `direction` has a question open or a session running.
    pub fn audio_active(&self, direction: u8) -> bool {
        self.shared.audio.active(direction)
    }

    /// Register or clear the camera session handler.
    pub fn set_camera_listener(&self, listener: Option<Arc<dyn CameraListener>>) {
        *self
            .shared
            .camera_listener
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = listener;
    }

    /// The user pressed Stop while the link was down: that PC's camera
    /// requests are declined quietly from now on.
    pub fn camera_user_stopped(&self) {
        stop_during_grace(
            &mut self
                .shared
                .camera_grace
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
            &mut self
                .shared
                .camera_user_stop
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
            std::time::Instant::now(),
        );
    }

    /// The user pressed Stop while the link was down (the capture waited for
    /// a resume): that PC is declined quietly from now on.
    pub fn screen_user_stopped(&self) {
        stop_during_grace(
            &mut self
                .shared
                .screen_grace
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
            &mut self
                .shared
                .screen_user_stop
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
            std::time::Instant::now(),
        );
    }

    /// Register or clear the handler for "Ring my phone".
    pub fn set_ring_listener(&self, listener: Option<Arc<dyn RingListener>>) {
        *self
            .shared
            .ring_listener
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = listener;
    }

    /// The person tapped a start: ask that PC to do what its own button does. For 15 seconds the matching request
    /// from that PC arrives `armed`. Show the button only when [`Self::peer_supports`] says `start-here`. Fails with
    /// "declined" when the PC cannot right now.
    pub async fn start_here(&self, peer_id: String, what: PbStart) -> Result<(), PbError> {
        let peer = self.find(&peer_id)?;
        // PC audio brings no question to this phone, only perhaps a no. All are marked before sending: what the PC
        // sends back can be here before its answer is.
        let mark = if what == PbStart::PcAudio {
            &self.shared.pc_asked
        } else {
            &self.shared.arm
        };
        mark.set(peer, what, std::time::Instant::now());
        let sent = self.node.start_here(&peer, what.wire()).await;
        if sent.is_err() {
            mark.take(&peer, what, std::time::Instant::now());
        }
        sent.map_err(fail)
    }

    /// Ask a paired PC to lock its screen. Fails with "declined" when the PC does not allow it.
    pub async fn lock_pc(&self, peer_id: String) -> Result<(), PbError> {
        let peer = self.find(&peer_id)?;
        self.node.lock_pc(&peer).await.map_err(fail)
    }

    /// Whether this peer's last greeting listed `capability` (`lock-pc`, `batch`): false until connected once.
    pub fn peer_supports(&self, peer_id: String, capability: String) -> bool {
        self.find(&peer_id)
            .is_ok_and(|p| self.node.peer_supports(&p, &capability))
    }

    /// Register (screen capture ready) or clear the screen session handler.
    pub fn set_screen_listener(&self, listener: Option<Arc<dyn ScreenListener>>) {
        *self
            .shared
            .screen_listener
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = listener;
    }

    /// Register (listener connected) or clear the notification action handler.
    pub fn set_notify_handler(&self, handler: Option<Arc<dyn NotifyHandler>>) {
        *self
            .shared
            .notify_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = handler;
    }

    pub fn set_clipboard_sync(&self, on: bool) {
        self.shared
            .clipboard_sync
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// Apply pictures copied on the PC to this phone's clipboard.
    pub fn set_clipboard_images(&self, on: bool) {
        self.shared
            .clipboard_images
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// Stop the file transfers running in one direction (`incoming` true: files from the PC,
    /// false: files this phone sends). Partial files are deleted; the PC is told.
    pub fn cancel_transfers(&self, incoming: bool) {
        if incoming {
            incoming::refuse_batches(std::time::Instant::now());
        }
        cancel_where(|_, inc| inc == incoming);
    }

    /// Stop one file transfer, by the number in its events.
    pub fn cancel_transfer(&self, transfer: u64, incoming: bool) {
        cancel_where(|id, inc| (id, inc) == (transfer, incoming));
    }

    /// Stop one file this phone sends, keeping what the PC has of it: a later resumable send with the same token
    /// continues there. The send ends like a cancelled one.
    pub fn pause_transfer(&self, transfer: u64) {
        pause_sending(transfer);
    }

    /// Reply to an `IncomingOffer` event.
    pub fn answer_offer(&self, id: u64, accept: bool) {
        if let Some(tx) = self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id)
        {
            let _ = tx.send(accept);
        }
    }

    /// Find paired devices again on the current network (call on start and
    /// whenever the phone's network changes).
    pub async fn rediscover(&self) {
        self.node.rediscover().await;
    }

    /// The phone's network changed (a roam, another band): iroh can't see this on Android. A link waiting for an
    /// event tries again.
    pub async fn network_changed(&self) {
        self.node.network_changed().await;
        self.node.kick_links();
    }

    /// The state of every paired PC now (a fresh process reads this before the first [`PbEvent::Links`]).
    pub fn links(&self) -> Vec<PbLink> {
        links_of(&self.node)
    }

    /// `true` while the phone's screen is on and Relay is up: hold one quiet
    /// session to each paired PC. `false` closes them as idle. Safe to call often.
    pub fn set_link_wanted(&self, on: bool) {
        if on {
            // A PC paired since the last change is told too.
            self.share_state();
        }
        self.node.set_link_wanted(on);
    }

    /// Stop the node. (Never name a UniFFI method `close`.)
    pub async fn shutdown(&self) {
        if let Some(h) = self.spawner.lock().ok().and_then(|mut g| g.take()) {
            h.abort();
        }
        if let Some(h) = self.link_watch.lock().ok().and_then(|mut g| g.take()) {
            h.abort();
        }
        if let Ok(mut g) = self.shared.input.lock() {
            *g = None;
        }
        self.node.shutdown().await;
    }

    /// Start using this phone as the PC's touchpad and keyboard. Fails if
    /// the PC declines (control turned off there).
    pub async fn start_input(&self, peer_id: String) -> Result<Arc<PbInput>, PbError> {
        let peer = self.find(&peer_id)?;
        let sender = self.node.open_input(&peer).await.map_err(fail)?;
        Ok(Arc::new(PbInput {
            sender: Mutex::new(Some(sender)),
        }))
    }
}

/// A running touchpad/keyboard session. Every call only queues an event
/// (never blocks the UI thread); moves are merged when the link is busy.
#[derive(uniffi::Object)]
pub struct PbInput {
    sender: Mutex<Option<pb_transport::input::InputSender>>,
}

impl PbInput {
    fn send(&self, e: pb_protocol::InputEvent) -> bool {
        self.sender
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.send(e)))
            .unwrap_or(false)
    }
}

#[uniffi::export]
impl PbInput {
    /// Relative pointer motion in PC pixels (before the PC's acceleration).
    pub fn move_by(&self, dx: i16, dy: i16) -> bool {
        self.send(pb_protocol::InputEvent::MouseMove { dx, dy })
    }

    /// 0 left, 1 right, 2 middle.
    pub fn button(&self, button: u8, pressed: bool) -> bool {
        self.send(pb_protocol::InputEvent::MouseButton { button, pressed })
    }

    /// Scroll in 1/120 notch units; positive `dy` scrolls up.
    pub fn scroll(&self, dx: i16, dy: i16) -> bool {
        self.send(pb_protocol::InputEvent::Wheel { dx, dy })
    }

    /// PC set-1 scan code; 0xE0xx for extended keys.
    pub fn key(&self, scancode: u16, pressed: bool) -> bool {
        self.send(pb_protocol::InputEvent::Key { scancode, pressed })
    }

    /// At most 4096 UTF-16 units per call (a paste, not a document).
    pub fn type_text(&self, text: String) -> bool {
        text.encode_utf16()
            .take(4096)
            .all(|unit| self.send(pb_protocol::InputEvent::Char { unit }))
    }

    pub fn is_open(&self) -> bool {
        self.sender
            .lock()
            .ok()
            .is_some_and(|g| g.as_ref().is_some_and(|s| s.is_open()))
    }

    /// End the session now; queued typing is dropped (the PC releases any
    /// keys still held when the session ends).
    pub fn stop(&self) {
        if let Some(s) = self.sender.lock().ok().and_then(|mut g| g.take()) {
            s.cancel();
        }
    }
}

/// JNI entry point. The only `unsafe` in this crate.
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
mod android_init {
    use std::ffi::c_void;

    use jni::{
        objects::{JClass, JObject},
        JNIEnv,
    };

    /// Take ownership of a detached Android file descriptor.
    pub fn file_from_fd(fd: i32) -> Result<std::fs::File, super::PbError> {
        use std::os::fd::FromRawFd;
        if fd < 0 {
            return Err(super::fail("invalid file descriptor"));
        }
        // SAFETY: Kotlin passes ParcelFileDescriptor.detachFd(), which hands
        // over sole ownership of an open descriptor; File closes it on drop.
        Ok(unsafe { std::fs::File::from_raw_fd(fd) })
    }

    /// Called once from Kotlin with the Application context before
    /// [`super::start_node`]; iroh needs it to read system network settings
    /// (without it iroh aborts under `panic = "abort"`; see DECISIONS.md).
    #[no_mangle]
    pub extern "system" fn Java_dev_phonebridge_app_NativeInit_initContext(
        env: JNIEnv,
        _class: JClass,
        context: JObject,
    ) {
        // ndk-context asserts it is initialised only once per process, and the
        // service can be created several times in one process (Stop, then
        // start again; sticky restarts). A second call must be a no-op.
        static INSTALLED: std::sync::Once = std::sync::Once::new();
        if INSTALLED.is_completed() {
            return;
        }
        // UniFFI's tokio runtime is created lazily on the first async call
        // with one worker per core (8 here). Two are plenty for this
        // network-bound workload and halve idle threads and stacks.
        // SAFETY: runs on the first service start, before any runtime or
        // Rust thread exists; nothing reads the environment concurrently.
        unsafe { std::env::set_var("TOKIO_WORKER_THREADS", "2") };
        let (Ok(vm), Ok(global)) = (env.get_java_vm(), env.new_global_ref(&context)) else {
            return;
        };
        let context_ptr = global.as_obj().as_raw() as *mut c_void;
        // ndk-context requires the reference to live until process exit.
        std::mem::forget(global);
        // SAFETY: `vm` is the process JavaVM and `context_ptr` is a leaked
        // global reference, so both stay valid until the process exits.
        INSTALLED.call_once(|| unsafe {
            iroh::dns::install_android_jni_context(vm.get_java_vm_pointer().cast(), context_ptr);
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_paused_send_keeps_the_pcs_partial_and_no_other_stops() {
        let one = super::CancelGuard::new(9_101, false);
        let other = super::CancelGuard::new(9_102, false);
        let same_number_in = super::CancelGuard::new(9_101, true);
        super::pause_sending(9_101);
        assert!(one.cancel.is_cancelled() && one.cancel.is_paused());
        assert!(!other.cancel.is_cancelled() && !same_number_in.cancel.is_cancelled());
    }

    #[test]
    fn one_transfer_is_cancelled_alone() {
        // Numbers no other test uses: the list of running transfers is one for the process.
        let one = super::CancelGuard::new(9_001, false);
        let other = super::CancelGuard::new(9_002, false);
        let same_number_in = super::CancelGuard::new(9_001, true);
        super::cancel_where(|id, inc| (id, inc) == (9_001, false));
        assert!(one.cancel.is_cancelled());
        assert!(!other.cancel.is_cancelled() && !same_number_in.cancel.is_cancelled());
        drop(one);
        super::cancel_where(|id, inc| id == 9_001 && inc);
        assert!(
            same_number_in.cancel.is_cancelled(),
            "ending one leaves its namesake cancellable"
        );
    }

    #[test]
    fn the_phone_gives_up_on_a_share_before_the_pc_does() {
        assert!(
            super::SHARE_ANSWER_TIMEOUT + std::time::Duration::from_secs(3)
                <= pb_transport::screen::ACCEPT_TIMEOUT,
            "the phone's wait must end a few seconds before the PC's"
        );
    }

    /// Seals fine; unsealing fails once `broken` is set (the keystore was reset).
    struct BrokenKeystore(std::sync::atomic::AtomicBool);
    impl pb_identity::vault::SeedWrapper for BrokenKeystore {
        fn wrap(&self, plain: &[u8]) -> std::io::Result<Vec<u8>> {
            Ok(plain.to_vec())
        }
        fn unwrap(&self, sealed: &[u8]) -> std::io::Result<Vec<u8>> {
            if self.0.load(std::sync::atomic::Ordering::Relaxed) {
                Err(std::io::Error::other(
                    "keystore unwrap failed: AEADBadTagException",
                ))
            } else {
                Ok(sealed.to_vec())
            }
        }
    }

    #[test]
    fn start_error_maps_unseal_failures() {
        let dir = std::env::temp_dir().join(format!("pb-ffi-unseal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let keystore = BrokenKeystore(Default::default());
        pb_identity::vault::open_identity(&dir, &keystore).unwrap();
        keystore.0.store(true, std::sync::atomic::Ordering::Relaxed);
        let e = pb_identity::vault::open_identity(&dir, &keystore).unwrap_err();
        assert!(matches!(start_error(e), PbError::IdentityUnreadable { .. }));
        // Anything else stays a plain failure the service retries.
        assert!(matches!(
            start_error(std::io::Error::other("disk full")),
            PbError::Failed { .. }
        ));
    }

    #[test]
    fn reset_identity_removes_the_identity_and_pairings_only() {
        let dir = std::env::temp_dir().join(format!("pb-ffi-reset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("incoming")).unwrap();
        std::fs::write(dir.join("identity.sealed"), b"x").unwrap();
        std::fs::write(dir.join("peers.txt"), b"x").unwrap();
        std::fs::write(dir.join("incoming").join("f"), b"keep").unwrap();
        reset_identity(dir.display().to_string()).unwrap();
        assert!(!dir.join("identity.sealed").exists() && !dir.join("peers.txt").exists());
        assert!(dir.join("incoming").join("f").exists());
    }

    use super::*;

    #[test]
    fn a_locked_stop_records_no_user_stop_and_no_grace() {
        // Android 15 QPR1+ stops the projection when the phone locks: that
        // PC is neither declined (user stop) nor auto-resumed (grace).
        assert_eq!(screen_end_record(false, true, false), None);
        assert_eq!(
            screen_end_record(true, false, false),
            Some(EndSlot::UserStop)
        );
        assert_eq!(
            screen_end_record(true, false, true),
            Some(EndSlot::UserStop)
        );
        assert_eq!(screen_end_record(false, false, false), Some(EndSlot::Grace));
        assert_eq!(screen_end_record(false, false, true), None, "PC closed it");
    }

    #[derive(Default)]
    struct Seen(Mutex<Vec<u64>>);
    impl EventListener for Seen {
        fn on_event(&self, e: PbEvent) -> Result<(), PbError> {
            if let PbEvent::AskEnded { id } = e {
                self.0.lock().unwrap().push(id);
            }
            Ok(())
        }
    }

    #[test]
    fn any_pc_listed_means_notifications_are_wanted_even_with_the_global_off() {
        use std::sync::atomic::AtomicBool;
        let off = AtomicBool::new(false);
        let set = PeerSet::default();
        assert!(!set.any(&off));
        set.set(vec!["a".to_owned()]);
        assert!(set.any(&off), "a PC with its own switch on is enough");
        set.set(Vec::new());
        assert!(
            !set.any(&AtomicBool::new(true)),
            "an empty list means nobody"
        );
    }

    #[test]
    fn a_peer_list_overrides_the_global_switch() {
        use std::sync::atomic::AtomicBool;
        let on = AtomicBool::new(true);
        let off = AtomicBool::new(false);
        let set = PeerSet::default();
        assert!(set.allows(&on, "a"), "no list: the global switch decides");
        assert!(!set.allows(&off, "a"));
        set.set(vec!["a".to_owned()]);
        assert!(
            set.allows(&off, "a"),
            "listed: allowed whatever the global says"
        );
        assert!(
            !set.allows(&on, "b"),
            "not listed: refused even with the global on"
        );
        set.set(Vec::new());
        assert!(!set.allows(&on, "a"), "an empty list means no PC");
    }

    struct ClipboardTestKey;
    impl KeyWrapper for ClipboardTestKey {
        fn wrap(&self, plain: Vec<u8>) -> Result<Vec<u8>, PbError> {
            Ok(plain)
        }
        fn unwrap(&self, sealed: Vec<u8>) -> Result<Vec<u8>, PbError> {
            Ok(sealed)
        }
    }

    #[tokio::test]
    async fn skipped_clipboard_sync_is_not_reported_as_sent() {
        let dir = std::env::temp_dir().join(format!(
            "relay-clipboard-sync-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let node = start_node(
            dir.to_string_lossy().into_owned(),
            "clipboard test".into(),
            0,
            Arc::new(ClipboardTestKey),
            Arc::new(Seen::default()),
        )
        .await
        .unwrap();
        let disabled = node
            .sync_clipboard("copy while disabled".into(), false, Vec::new())
            .await;
        node.set_clipboard_sync(true);
        node.set_clipboard_peers(Vec::new());
        let no_recipient = node
            .sync_clipboard("copy with nobody enabled".into(), false, Vec::new())
            .await;
        node.shutdown().await;
        assert!(
            disabled.is_err(),
            "a skipped send must not advance the fingerprint"
        );
        assert!(
            no_recipient.is_err(),
            "zero recipients must remain retryable"
        );
    }

    #[test]
    fn clipboard_sync_skips_empty_and_oversized_text() {
        assert!(!syncable(""));
        assert!(syncable("hi"));
        assert!(syncable(&"a".repeat(MAX_CLIPBOARD_TEXT)));
        assert!(!syncable(&"a".repeat(MAX_CLIPBOARD_TEXT + 1)));
    }

    #[test]
    fn peer_codec_lists_keep_only_known_codecs() {
        assert_eq!(codec_list(&[1, 2, 3]), vec![1, 2, 3]);
        assert_eq!(codec_list(&[257, 0, 3, 4, u32::MAX, 1]), vec![3, 1]);
    }

    #[test]
    fn a_file_refused_for_its_size_is_named_with_the_reason() {
        use pb_transport::{files::Refusal, Error};
        let said = |refusal, e| receive_failure("film.mkv", refusal, &e);
        assert_eq!(
            said(Some(Refusal::OverCap), Error::TooLarge),
            "film.mkv is over the 4 GB limit"
        );
        assert_eq!(
            said(Some(Refusal::NoSpace), Error::TooLarge),
            "Not enough space on this phone for film.mkv"
        );
        // A picture over its own, smaller limit.
        assert_eq!(said(None, Error::TooLarge), Error::TooLarge.to_string());
        // The app tells a cancel from a failure by these words (`isCancelled` in TransferText.kt).
        assert_eq!(said(None, Error::Cancelled), "transfer cancelled");
        assert_eq!(
            said(None, Error::PeerCancelled),
            "the other device cancelled the transfer"
        );
    }

    #[test]
    fn the_words_the_app_reads_a_failed_send_by() {
        // `sendProblem` in TransferText.kt looks for these.
        use pb_transport::Error;
        for (e, words) in [
            (Error::Declined, "the other device declined"),
            (Error::TooLarge, "too large to send"),
            (Error::Timeout, "timed out"),
            (Error::Busy, "the other device is busy"),
            (Error::HashMismatch, "hash mismatch"),
            (Error::Io("gone".into()), "file error"),
            (Error::NotPaired, "not paired"),
            (Error::UnknownPeer, "no such paired peer"),
            (Error::PeerChanged, "another device answers"),
            (Error::Unreachable, "could not be reached"),
        ] {
            assert!(e.to_string().contains(words), "{e}");
        }
    }

    #[test]
    fn offer_names_shown_to_the_user_are_safe_and_short() {
        let shown = shown_name(&format!("report\u{202e}fdp.exe{}", "x".repeat(70_000)));
        assert!(!shown.contains('\u{202e}'));
        assert!(shown.starts_with("reportfdp.exe"));
        assert!(shown.len() <= 200);
    }

    #[test]
    fn a_question_dropped_without_an_answer_is_withdrawn() {
        let seen = Arc::new(Seen::default());
        let events: Events = seen.clone();
        let pending: Mutex<std::collections::HashMap<u64, ()>> = Mutex::default();
        pending.lock().unwrap().insert(7, ());
        pending.lock().unwrap().insert(8, ());
        // 8 was answered by the app: its entry is gone already.
        pending.lock().unwrap().remove(&8);
        end_ask(&pending, 7, &events);
        end_ask(&pending, 8, &events);
        assert_eq!(*seen.0.lock().unwrap(), vec![7]);
        assert!(pending.lock().unwrap().is_empty());
    }

    #[test]
    fn whole_received_files_survive_a_restart_and_only_leftovers_go() {
        let dir = std::env::temp_dir().join(format!("pb-ffi-incoming-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(IMAGE_DIR)).unwrap();
        std::fs::write(dir.join("photo.jpg"), b"12345").unwrap();
        std::fs::write(dir.join("clipboard-0011223344556677.png"), b"peer file").unwrap();
        std::fs::write(dir.join(".photo.jpg.partial-00000000000000ab"), b"12").unwrap();
        std::fs::write(dir.join("placeholder.bin"), b"").unwrap();
        std::fs::write(dir.join(IMAGE_DIR).join("clipboard-ab.png"), b"png").unwrap();
        let mut got = recover_incoming(&dir);
        got.sort();
        assert_eq!(
            got,
            vec![
                (dir.join("clipboard-0011223344556677.png"), 9),
                (dir.join("photo.jpg"), 5),
            ]
        );
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, vec!["clipboard-0011223344556677.png", "photo.jpg"]);
        assert!(recover_incoming(&dir.join("missing")).is_empty());
    }

    fn sample(text: &str) -> PbNotification {
        PbNotification {
            key: "0|bank|1|null|1".into(),
            package: "com.bank".into(),
            app_name: "Bank".into(),
            title: "Bank".into(),
            text: text.into(),
            when_ms: 5,
            conversation: String::new(),
            lines: vec!["l1".into()],
            quiet: true,
            private: false,
            call: false,
            actions: vec![PbNotifyActionDesc {
                label: "Copy".into(),
                reply: false,
            }],
            icon_png: Some(vec![1, 2]),
            picture_jpeg: Some(vec![3]),
        }
    }

    #[test]
    fn to_wire_fills_otp_and_maps_fields() {
        let (n, icon) = to_wire(sample("Your OTP is 482913"));
        assert_eq!(n.otp, "482913");
        assert_eq!(n.key, "0|bank|1|null|1");
        assert_eq!(n.package, "com.bank");
        assert_eq!(n.app_name, "Bank");
        assert_eq!(n.when_ms, 5);
        assert_eq!(n.lines, ["l1"]);
        assert!(n.quiet);
        assert_eq!(n.actions[0].label, "Copy");
        assert_eq!(n.picture, [3]);
        assert_eq!(icon, Some(vec![1, 2]));
    }

    #[test]
    fn to_wire_without_code_leaves_otp_empty() {
        let (n, _) = to_wire(sample("Dinner at 8?"));
        assert!(n.otp.is_empty());
    }
}

#[cfg(test)]
mod screen_tests {
    use std::time::{Duration, Instant};

    use pb_identity::Identity;

    use super::*;

    #[test]
    fn grace_admits_same_peer_within_30s() {
        let a = Identity::from_seed([1; 32]).peer_id();
        let b = Identity::from_seed([2; 32]).peer_id();
        let t0 = Instant::now();
        let g = Grace::new(a, t0);
        assert!(g.admits(&a, t0 + Duration::from_secs(29)));
        assert!(!g.admits(&a, t0 + Duration::from_secs(31)));
        assert!(!g.admits(&b, t0 + Duration::from_secs(1)));
    }

    #[test]
    fn another_pc_does_not_take_the_grace() {
        let a = Identity::from_seed([1; 32]).peer_id();
        let b = Identity::from_seed([2; 32]).peer_id();
        let t0 = Instant::now();
        let mut slot = Some(Grace::new(a, t0));
        assert!(!take_grace(&mut slot, &b, t0), "B asks: a new share");
        assert!(slot.is_some(), "A's grace is still there for A");
        assert!(take_grace(&mut slot, &a, t0));
        assert!(slot.is_none());
    }

    #[test]
    fn stop_during_grace_declines_quietly() {
        let a = Identity::from_seed([1; 32]).peer_id();
        let t0 = Instant::now();
        let mut grace = Some(Grace::new(a, t0));
        let mut user_stop = None;
        let t1 = t0 + Duration::from_secs(10);
        stop_during_grace(&mut grace, &mut user_stop, t1);
        assert!(grace.is_none(), "nothing to resume");
        let g = user_stop.expect("that PC is declined quietly");
        assert!(g.admits(&a, t1 + Duration::from_secs(29)));
    }

    #[test]
    fn flush_stops_at_the_first_refusal() {
        let rec = |pts| pb_video::Record {
            pts_us: pts,
            flags: 0,
            payload: vec![0; 10],
        };
        let mut sent = Vec::new();
        let refused = flush_pending(vec![rec(1), rec(2), rec(3)], |r| {
            let ok = r.pts_us != 2;
            if ok {
                sent.push(r.pts_us);
            }
            ok
        });
        // Frame 3 refers to the refused frame 2: not sent; a key is needed.
        assert!(refused);
        assert_eq!(sent, vec![1]);
        assert!(!flush_pending(vec![rec(4)], |_| true));
    }

    #[test]
    fn same_pc_supersedes_its_stale_session() {
        let a = Identity::from_seed([1; 32]).peer_id();
        let b = Identity::from_seed([2; 32]).peer_id();
        // A restarted PC asks before the phone noticed the old link died.
        assert!(supersedes(Some(&a), &a));
        // Another PC never takes over a running session.
        assert!(!supersedes(Some(&a), &b));
        assert!(!supersedes(None, &a));
    }

    #[test]
    fn advice_maps_pacer_decisions() {
        let sent = advice(pb_video::Decision {
            send: true,
            request_key: false,
            new_bitrate: None,
        });
        assert!(sent.sent && !sent.request_key && sent.new_bitrate == 0);
        let drop = advice(pb_video::Decision {
            send: false,
            request_key: true,
            new_bitrate: Some(8_400_000),
        });
        assert!(!drop.sent && drop.request_key && drop.new_bitrate == 8_400_000);
    }

    #[test]
    fn send_lens_before_the_streams_open_is_harmless() {
        // The PC learns the starting lens from `CameraAccept`; a report made
        // before the session is up has nowhere to go and is dropped.
        let cam = PbScreen::new(pb_video::Codec::H264 as u8);
        cam.send_lens(1);
        cam.send_lens(7);
        assert!(cam.sink.get().is_none());
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn a_pc_image_is_applied_only_with_clipboard_sync_and_the_image_switch() {
        assert!(image_accepted(true, true));
        assert!(!image_accepted(true, false));
        assert!(!image_accepted(false, true));
        assert!(!image_accepted(false, false));
    }

    #[test]
    fn a_received_image_gets_a_safe_name_that_follows_its_content() {
        let a = image_file_name(&[1, 2, 3]);
        assert_eq!(a, image_file_name(&[1, 2, 3]));
        assert_ne!(a, image_file_name(&[1, 2, 4]));
        assert!(a.starts_with("clipboard-") && a.ends_with(".png"), "{a}");
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'));
    }
}

#[cfg(test)]
mod arm_tests {
    use super::*;
    use pb_identity::Identity;
    use std::time::{Duration, Instant};

    #[test]
    fn a_tap_covers_one_request_of_that_kind_from_that_pc_for_15_seconds() {
        let a = Identity::from_seed([1; 32]).peer_id();
        let b = Identity::from_seed([2; 32]).peer_id();
        let t0 = Instant::now();
        let arm = Arm::default();
        assert!(!arm.take(&a, PbStart::Screen, t0), "nothing was tapped");
        arm.set(a, PbStart::Screen, t0);
        assert!(!arm.take(&b, PbStart::Screen, t0), "another PC");
        assert!(!arm.take(&a, PbStart::Camera, t0), "another kind");
        let late = t0 + Duration::from_secs(14);
        assert!(arm.take(&a, PbStart::Screen, late));
        assert!(!arm.take(&a, PbStart::Screen, late), "once");
        arm.set(a, PbStart::Screen, t0);
        assert!(!arm.take(&a, PbStart::Screen, t0 + Duration::from_secs(15)));
        arm.set(a, PbStart::Screen, t0);
        arm.clear();
        assert!(!arm.take(&a, PbStart::Screen, t0), "Disconnect everything");
    }
}

#[cfg(test)]
mod screen_control_tests {
    use super::*;

    /// Audit a2: the report sent at share start comes before the streams are open; it must wait, not vanish.
    #[test]
    fn a_control_report_made_before_the_streams_open_is_kept() {
        let s = PbScreen::new(pb_video::Codec::H264 as u8);
        s.control_state(2);
        assert_eq!(s.pending_control(), 2);
        s.control_state(1);
        assert_eq!(
            s.pending_control(),
            1,
            "the newest one is what the PC must see"
        );
    }
}

#[cfg(test)]
mod attention_tests {
    use super::*;
    use pb_identity::{Identity, MemoryPeerStore, PairedPeer};

    async fn bind(seed: u8, store: SharedStore) -> (Node, pb_transport::NodeEvents) {
        let config = NodeConfig {
            device_name: format!("node {seed}"),
            port: None,
            discovery_port: None,
            tuning: Default::default(),
        };
        Node::bind(&Identity::from_seed([seed; 32]), store, config)
            .await
            .unwrap()
    }

    /// Every paired PC is listed, once, and a PC nothing was heard from yet reads Unknown (never Connected).
    #[tokio::test(flavor = "multi_thread")]
    async fn links_name_every_paired_pc_and_start_unknown() {
        let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        let pc = Identity::from_seed([3; 32]).peer_id();
        store.lock().unwrap().pin(PairedPeer {
            id: pc,
            name: "PC".into(),
            addrs: vec![],
        });
        let (node, _ev) = bind(9, store).await;
        let links = links_of(&node);
        assert_eq!(
            links,
            vec![PbLink {
                peer_id: pc.to_string(),
                state: PbLinkState::Unknown,
                last_contact_ms: 0,
                changed: false,
                network: None,
                battery: None,
                charging: false,
                addr: None,
            }]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn peer_changed_is_false_for_a_healthy_peer_and_unknown_ids() {
        let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        let pc = Identity::from_seed([2; 32]).peer_id();
        store.lock().unwrap().pin(PairedPeer {
            id: pc,
            name: "PC".into(),
            addrs: vec![],
        });
        let (node, _ev) = bind(1, store).await;
        assert!(!changed_peer(&node, &pc.to_string()));
        let stranger = Identity::from_seed([3; 32]).peer_id();
        assert!(!changed_peer(&node, &stranger.to_string()));
        assert!(!changed_peer(&node, "not hex"));
        assert!(!changed_peer(&node, ""));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn peer_changed_once_the_pc_answers_with_another_identity() {
        // The PC was reset: a new identity now answers at its saved address.
        let (new_pc, _pc_ev) = bind(4, Arc::new(Mutex::new(MemoryPeerStore::default()))).await;
        let old_pc = Identity::from_seed([2; 32]).peer_id();
        let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        store.lock().unwrap().pin(PairedPeer {
            id: old_pc,
            name: "PC".into(),
            addrs: vec![format!("127.0.0.1:{}", new_pc.port())],
        });
        let (phone, _ev) = bind(1, store).await;
        assert!(!changed_peer(&phone, &old_pc.to_string()));
        assert!(phone.connect(&old_pc).await.is_err());
        assert!(changed_peer(&phone, &old_pc.to_string()));
    }

    /// Relay control switches itself off after each session: a new request waits
    /// while the user turns it back on, instead of being refused on the spot.
    #[tokio::test(start_paused = true)]
    async fn a_control_request_waits_for_the_service_to_be_turned_on() {
        let on = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = on.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        let got = wait_for_listener(
            || on.load(std::sync::atomic::Ordering::SeqCst).then_some(7),
            std::future::pending::<()>(),
            CONTROL_SETUP_TIMEOUT,
        )
        .await;
        assert_eq!(got, Some(7));
    }

    #[tokio::test(start_paused = true)]
    async fn a_control_request_gives_up_when_the_service_stays_off() {
        let got: Option<u8> =
            wait_for_listener(|| None, std::future::pending::<()>(), CONTROL_SETUP_TIMEOUT).await;
        assert_eq!(got, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_control_request_stops_waiting_when_the_pc_gives_up() {
        let began = tokio::time::Instant::now();
        let got: Option<u8> = wait_for_listener(
            || None,
            tokio::time::sleep(std::time::Duration::from_secs(1)),
            CONTROL_SETUP_TIMEOUT,
        )
        .await;
        assert_eq!(got, None);
        assert!(began.elapsed() < CONTROL_SETUP_TIMEOUT);
    }

    #[test]
    fn only_a_request_refused_for_the_service_being_off_is_remembered() {
        assert_eq!(control_gate(false, false, false), ControlGate::NoService);
        assert_eq!(control_gate(false, false, true), ControlGate::NoService);
        assert!(control_gate(false, false, false).stamps_refusal());
        // Busy wins over everything, and is not something to fix.
        assert_eq!(control_gate(true, false, false), ControlGate::Busy);
        assert_eq!(control_gate(true, true, true), ControlGate::Busy);
        assert!(!ControlGate::Busy.stamps_refusal());
        assert_eq!(control_gate(false, true, true), ControlGate::Allowed);
        assert!(!ControlGate::Allowed.stamps_refusal());
        // Asking may end in a decline or a timeout: never stamped.
        assert_eq!(control_gate(false, true, false), ControlGate::Ask);
        assert!(!ControlGate::Ask.stamps_refusal());
    }

    #[test]
    fn the_refusal_stamp_ends_once_a_request_is_served_or_the_service_connects() {
        let stamp = RefusalStamp::default();
        assert_eq!(stamp.get(), 0);
        stamp.gate(&ControlGate::NoService, 1_000);
        assert_eq!(stamp.get(), 1_000);
        // Other outcomes leave it as it is.
        for g in [ControlGate::Busy, ControlGate::Allowed, ControlGate::Ask] {
            stamp.gate(&g, 2_000);
        }
        assert_eq!(stamp.get(), 1_000);
        stamp.listener(false);
        assert_eq!(stamp.get(), 1_000);
        // The service connected (its listener registered): cleared.
        stamp.listener(true);
        assert_eq!(stamp.get(), 0);
        // Refused again, then a later request is accepted: cleared.
        stamp.gate(&ControlGate::NoService, 3_000);
        assert_eq!(stamp.get(), 3_000);
        stamp.served();
        assert_eq!(stamp.get(), 0);
    }

    #[test]
    fn a_question_never_gets_the_id_of_one_an_earlier_process_asked() {
        let started = unix_ms() - 60_000;
        let (a, b) = (next_ask(), next_ask());
        assert!(a > started && b > a, "{a} and {b} may be on screen already");
    }

    #[test]
    fn unix_ms_is_wall_clock_milliseconds() {
        // 2020-01-01 in ms: a real clock is past it; seconds would not be.
        assert!(unix_ms() > 1_577_836_800_000);
    }
}

#[cfg(test)]
mod session_end_tests {
    use super::*;
    use pb_identity::{Identity, MemoryPeerStore};

    struct Plain;
    impl KeyWrapper for Plain {
        fn wrap(&self, plain: Vec<u8>) -> Result<Vec<u8>, PbError> {
            Ok(plain)
        }
        fn unwrap(&self, sealed: Vec<u8>) -> Result<Vec<u8>, PbError> {
            Ok(sealed)
        }
    }

    struct Quiet;
    impl EventListener for Quiet {
        fn on_event(&self, _: PbEvent) -> Result<(), PbError> {
            Ok(())
        }
    }

    /// Keeps what a PC asked for, and whether the phone's own tap had asked for it: (kind, armed, question id).
    #[derive(Default)]
    struct Asks(Mutex<Vec<(PbStart, bool, u64)>>);
    impl EventListener for Asks {
        fn on_event(&self, e: PbEvent) -> Result<(), PbError> {
            let got = match e {
                PbEvent::ScreenRequest { id, armed, .. } => (PbStart::Screen, armed, id),
                PbEvent::CameraRequest { id, armed, .. } => (PbStart::Camera, armed, id),
                _ => return Ok(()),
            };
            self.0.lock().unwrap().push(got);
            Ok(())
        }
    }
    impl Asks {
        async fn nth(&self, n: usize) -> (PbStart, bool, u64) {
            for _ in 0..400 {
                if let Some(a) = self.0.lock().unwrap().get(n) {
                    return *a;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            panic!("no request {n}");
        }
    }

    #[derive(Default)]
    struct Refusals(Mutex<Vec<String>>);
    impl EventListener for Refusals {
        fn on_event(&self, e: PbEvent) -> Result<(), PbError> {
            if let PbEvent::PcAudioRefused { peer_id, .. } = e {
                self.0.lock().unwrap().push(peer_id);
            }
            Ok(())
        }
    }

    /// The PC takes up the phone's start.
    async fn taken(pc_ev: &mut pb_transport::NodeEvents) {
        let mut s = pc_ev.sessions.recv().await.unwrap();
        let got = s.recv().await.unwrap();
        assert!(matches!(got, Some(ControlMsg::StartHere(_))), "{got:?}");
        s.close_taken();
    }

    fn screen_start() -> pb_protocol::control::ScreenStart {
        pb_protocol::control::ScreenStart {
            id: 0,
            codecs: vec![3],
            max_long_side: 1920,
            sharp: false,
            dim: false,
            fps: 30,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_tap_marks_the_next_request_once_and_a_no_is_still_a_no() {
        let asks = Arc::new(Asks::default());
        let (pc, mut pc_ev, phone, dir) = paired_with(97, "start-screen", asks.clone()).await;
        let (pc_id, phone_id) = (pc.peer_id().to_string(), phone.node.peer_id());
        let (sent, ()) = tokio::join!(
            phone.start_here(pc_id.clone(), PbStart::Screen),
            taken(&mut pc_ev)
        );
        sent.unwrap();
        for (n, marked) in [(0, true), (1, false)] {
            let view = {
                let pc = pc.clone();
                tokio::spawn(
                    async move { pc.open_screen(&phone_id, screen_start(), || {}).await.err() },
                )
            };
            let (what, armed, id) = asks.nth(n).await;
            assert_eq!((what, armed), (PbStart::Screen, marked), "request {n}");
            // The mark is a hint: the app still answers, and with *Never* it says no.
            phone.answer_screen(id, None);
            let ended = view.await.unwrap();
            assert!(
                matches!(ended, Some(pb_transport::Error::Declined)),
                "{ended:?}"
            );
        }
        phone.shutdown().await;
        pc.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_tap_after_stop_is_not_declined_quietly() {
        let asks = Arc::new(Asks::default());
        let (pc, mut pc_ev, phone, dir) = paired_with(98, "start-camera", asks.clone()).await;
        let (pc_id, phone_id) = (pc.peer_id().to_string(), phone.node.peer_id());
        *phone.shared.camera_user_stop.lock().unwrap() =
            Some(Grace::new(pc.peer_id(), std::time::Instant::now()));
        let (sent, ()) = tokio::join!(phone.start_here(pc_id, PbStart::Camera), taken(&mut pc_ev));
        sent.unwrap();
        let start = pb_protocol::control::CameraStart {
            id: 0,
            codecs: vec![3],
            lens: 0,
            width: 1280,
            height: 720,
            fps: 30,
        };
        let view = {
            let pc = pc.clone();
            tokio::spawn(async move { pc.open_camera(&phone_id, start, || {}).await.err() })
        };
        let (what, armed, id) = asks.nth(0).await;
        assert_eq!((what, armed), (PbStart::Camera, true));
        phone.answer_camera(id, None);
        view.await.unwrap();
        phone.shutdown().await;
        pc.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_no_to_pc_audio_is_heard_only_from_the_pc_just_asked() {
        let refusals = Arc::new(Refusals::default());
        let (pc, mut pc_ev, phone, dir) = paired_with(100, "start-refused", refusals.clone()).await;
        let (pc_id, phone_id) = (pc.peer_id().to_string(), phone.node.peer_id());
        let kind = pb_protocol::control::StartKind::PcAudio;
        // Nothing was asked yet.
        pc.start_refused(&phone_id, kind).await.unwrap();
        let (sent, ()) = tokio::join!(
            phone.start_here(pc_id.clone(), PbStart::PcAudio),
            taken(&mut pc_ev)
        );
        sent.unwrap();
        // Once for one tap.
        pc.start_refused(&phone_id, kind).await.unwrap();
        pc.start_refused(&phone_id, kind).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(refusals.0.lock().unwrap().as_slice(), [pc_id]);
        phone.shutdown().await;
        pc.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only the phone's own tap arms: a `StartHere` that reaches the phone does nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pc_cannot_mark_its_own_request() {
        let asks = Arc::new(Asks::default());
        let (pc, _pc_ev, phone, dir) = paired_with(99, "start-forged", asks.clone()).await;
        let phone_id = phone.node.peer_id();
        let s = pc.connect(&phone_id).await.unwrap();
        s.send(ControlMsg::StartHere(pb_protocol::control::StartHere {
            kind: pb_protocol::control::StartKind::Screen as i32,
        }))
        .await
        .unwrap();
        let _ = s.finish().await;
        let view = {
            let pc = pc.clone();
            tokio::spawn(
                async move { pc.open_screen(&phone_id, screen_start(), || {}).await.err() },
            )
        };
        let (_, armed, id) = asks.nth(0).await;
        assert!(!armed);
        phone.answer_screen(id, None);
        view.await.unwrap();
        phone.shutdown().await;
        pc.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A PC and a phone as the app starts it, paired, the PC knowing where the phone is.
    async fn paired(
        seed: u8,
        tag: &str,
    ) -> (
        Node,
        pb_transport::NodeEvents,
        Arc<PbNode>,
        std::path::PathBuf,
    ) {
        paired_with(seed, tag, Arc::new(Quiet)).await
    }

    async fn paired_with(
        seed: u8,
        tag: &str,
        events: Arc<dyn EventListener>,
    ) -> (
        Node,
        pb_transport::NodeEvents,
        Arc<PbNode>,
        std::path::PathBuf,
    ) {
        let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        let config = NodeConfig {
            device_name: "Desk PC".into(),
            port: None,
            discovery_port: None,
            tuning: Default::default(),
        };
        let (pc, mut pc_ev) = Node::bind(&Identity::from_seed([seed; 32]), store.clone(), config)
            .await
            .unwrap();
        let dir = std::env::temp_dir().join(format!("pb-ffi-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let phone = start_node(
            dir.display().to_string(),
            "Pixel 8".into(),
            0,
            Arc::new(Plain),
            events,
        )
        .await
        .unwrap();
        let code = pc
            .open_pairing(vec![format!("127.0.0.1:{}", pc.port())])
            .unwrap();
        phone.join_pairing(code.to_string()).await.unwrap();
        let pending = pc_ev.pairings.recv().await.unwrap();
        let (h, j) = tokio::join!(pending.decide(true), phone.confirm_pairing(true));
        assert!(h.is_ok() && j.is_ok());
        let phone_id = phone.node.peer_id();
        {
            let mut store = store.lock().unwrap();
            let mut p = store.get(&phone_id).unwrap();
            p.addrs = vec![format!("127.0.0.1:{}", phone.node.port())];
            store.pin(p);
        }
        (pc, pc_ev, phone, dir)
    }

    /// Two threads that publish at once must not leave an older battery behind: the value stays locked until every
    /// PC has it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_battery_stays_locked_while_it_is_published() {
        let (pc, _pc_ev, phone, dir) = paired(96, "battery").await;
        // Stops the publishing part way, at its look at who gets notifications.
        let stop = phone.shared.notify_peers.0.lock().unwrap();
        let publishing = {
            let phone = phone.clone();
            std::thread::spawn(move || phone.set_battery(Some(50), false))
        };
        std::thread::sleep(std::time::Duration::from_millis(300));
        let free = phone.shared.battery.try_lock().is_ok();
        drop(stop);
        publishing.join().unwrap();
        assert!(!free, "another thread could publish a newer value first");
        phone.shutdown().await;
        pc.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusing_pc_is_returned_apart_from_the_ones_reached() {
        let (pc, mut pc_ev, phone, dir) = paired(94, "declined").await;
        phone.set_clipboard_sync(true);
        phone.set_clipboard_peers(vec![pc.peer_id().to_string()]);
        let serving = tokio::spawn(async move {
            while let Some(mut s) = pc_ev.sessions.recv().await {
                tokio::spawn(async move {
                    // Sharing is off on the PC for this phone.
                    while let Ok(Some(m)) = s.recv().await {
                        if matches!(m, ControlMsg::ClipboardUpdate(_)) {
                            return s.close_declined();
                        }
                    }
                });
            }
        });
        let sent = phone
            .sync_clipboard("a copy".into(), false, Vec::new())
            .await
            .unwrap();
        assert_eq!(sent.refused, vec![pc.peer_id().to_string()]);
        assert!(sent.reached.is_empty());
        serving.abort();
        phone.shutdown().await;
        pc.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_copy_is_reported_to_the_sender() {
        let (pc, mut pc_ev, phone, dir) = paired(95, "refused").await;
        let phone_id = phone.node.peer_id();
        // Clipboard sharing is off on the phone, as on a new pairing.
        let s = pc.connect(&phone_id).await.unwrap();
        s.send(ControlMsg::ClipboardUpdate(
            pb_protocol::control::ClipboardUpdate {
                text: "a copy".into(),
                hash: vec![],
                sensitive: false,
            },
        ))
        .await
        .unwrap();
        let done = s.finish().await;
        assert!(
            matches!(done, Err(pb_transport::Error::Declined)),
            "{done:?}"
        );
        // Allowed, the same copy is read to the end and confirmed.
        phone.set_clipboard_peers(vec![pc.peer_id().to_string()]);
        let s = pc.connect(&phone_id).await.unwrap();
        s.send(ControlMsg::ClipboardUpdate(
            pb_protocol::control::ClipboardUpdate {
                text: "a copy".into(),
                hash: vec![],
                sensitive: false,
            },
        ))
        .await
        .unwrap();
        s.finish().await.expect("the phone took it");
        // Over the link each end hears the other's battery, and the app is told the PC's.
        phone.set_battery(Some(64), true);
        phone.set_notify_peers(vec![pc.peer_id().to_string()]);
        pc.set_device_state(
            &phone_id,
            pb_protocol::control::DeviceState {
                network: Some("Campus WiFi".into()),
                battery: Some(31),
                ..Default::default()
            },
        );
        let serving = tokio::spawn(async move {
            while let Some(mut s) = pc_ev.sessions.recv().await {
                tokio::spawn(async move { while let Ok(Some(_)) = s.recv().await {} });
            }
        });
        phone.set_link_wanted(true);
        let pc_id = pc.peer_id();
        let (said, shown) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let shown = phone.links().remove(0);
                match pc.device_state(&phone_id) {
                    Some(said) if shown.battery.is_some() => break (said, shown),
                    _ => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                }
            }
        })
        .await
        .expect("the link carries both states");
        assert_eq!(said.battery, Some(64));
        assert!(said.charging);
        assert_eq!(said.notifications, Some(true));
        assert_eq!(shown.peer_id, pc_id.to_string());
        assert_eq!(shown.network.as_deref(), Some("Campus WiFi"));
        assert_eq!(shown.battery, Some(31));
        // Which of this machine's addresses the path settles on differs from machine to machine.
        assert!(shown
            .addr
            .is_some_and(|a| a.parse::<std::net::IpAddr>().is_ok()));
        serving.abort();
        phone.shutdown().await;
        pc.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod log_tests {
    use super::*;

    #[test]
    fn the_log_surface_round_trips() {
        let (root, _g) = crate::applog::tests::fresh("surface");
        assert!(log_init(root.display().to_string(), 10 * 1024 * 1024));
        log_set_tz_offset_secs(19_800);
        log_event("events".into(), "hello".into(), r#"{"a":1}"#.into());
        log_flush();
        assert!(log_size_bytes() > 10);
        let days = log_days();
        assert_eq!(days.len(), 1, "{days:?}");
        assert_eq!(days[0].len(), 10);
        log_set_enabled(false);
        let before = log_size_bytes();
        log_event("events".into(), "ignored".into(), "{}".into());
        log_flush();
        assert_eq!(log_size_bytes(), before);
        log_set_enabled(true);
        assert!(log_clear_all());
        assert_eq!(log_size_bytes(), 0);
        assert!(log_days().is_empty());
    }

    #[test]
    fn uninitialised_calls_are_harmless() {
        let _g = crate::applog::tests::SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::applog::reset();
        assert_eq!(log_size_bytes(), 0);
        assert!(log_days().is_empty());
        assert!(!log_clear_all());
        log_event("events".into(), "x".into(), "{}".into());
        log_flush();
        log_set_enabled(true);
    }

    /// Files already reported "saved" sit in the batch's folders: they are handed over again too.
    #[test]
    fn a_restart_finds_the_files_in_their_folders() {
        let dir = std::env::temp_dir().join(format!("pb-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let day = dir.join("Holiday").join("Day 1");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(dir.join("Empty")).unwrap();
        std::fs::write(day.join("a.jpg"), b"abc").unwrap();
        std::fs::write(day.join(".b.jpg.partial-0123456789abcdef"), b"x").unwrap();
        assert_eq!(recover_incoming(&dir), vec![(day.join("a.jpg"), 3)]);
        assert!(!day.join(".b.jpg.partial-0123456789abcdef").exists());
        assert!(!dir.join("Empty").exists());
        assert_eq!(folder_of(&dir, &day.join("a.jpg")), "Holiday/Day 1");
        assert_eq!(folder_of(&dir, &dir.join("c.jpg")), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// C5: a disk that fills while the file arrives is named.
    #[test]
    fn a_full_disk_on_the_phone_is_named() {
        assert_eq!(
            receive_failure("a.zip", None, &pb_transport::Error::NoSpace),
            "Not enough space on this phone for a.zip"
        );
    }
}
