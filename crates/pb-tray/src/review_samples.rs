//! Made-up data for the offscreen review renders: a paired phone, a few History rows, a transfer in each
//! state. Plain values only, so a render never reads the real install, the clipboard or the screen.

use std::sync::Arc;

use crate::{
    netpath::Path,
    pages::{
        devices::DevicesModel,
        home::{self, Inputs, PhoneIn},
        settings::SettingsModel,
        timeline::{self as tl_page},
        transfers::{Kind, QueuedRow, TransferRow, TransfersModel},
        Model,
    },
    settings::Settings,
    timeline::{self, Dir, Entry},
};

/// The review "now": a fixed instant, so two renders of one shot are the same picture.
pub(crate) const NOW: u64 = 1_800_000_000;

fn entry(kind: timeline::Kind, dir: Dir, name: Option<&str>, size: Option<u64>, at: u64) -> Entry {
    Entry {
        id: timeline::next_id(),
        kind,
        dir,
        peer: "Pixel 8".into(),
        peer_id: None,
        at,
        name: name.map(str::to_owned),
        size,
        path: None,
        chars: None,
        dims: None,
        app: None,
        said: None,
        kept: None,
    }
}

pub(crate) fn history_entries() -> Vec<Entry> {
    vec![
        entry(
            timeline::Kind::File,
            Dir::ToPc,
            Some("IMG_2041.jpg"),
            Some(2_200_000),
            NOW - 600,
        ),
        Entry {
            chars: Some(142),
            said: Some("The train gets in at 5:40, I'll be at the north exit".into()),
            ..entry(
                timeline::Kind::ClipText,
                Dir::ToPhone,
                None,
                None,
                NOW - 3_000,
            )
        },
        entry(
            timeline::Kind::File,
            Dir::ToPhone,
            Some("itinerary.pdf"),
            Some(480_000),
            NOW - 90_000,
        ),
    ]
}

fn transfer(
    id: u64,
    kind: Kind,
    outgoing: bool,
    done: u64,
    total: u64,
    status: &str,
) -> TransferRow {
    TransferRow {
        id,
        name: format!("holiday-{id}.mp4"),
        peer_id: String::new(),
        peer: "Pixel 8".into(),
        outgoing,
        kind,
        done,
        total,
        percent: (done * 100).checked_div(total).unwrap_or(0) as u32,
        status: status.into(),
        can_cancel: matches!(kind, Kind::Running | Kind::Waiting),
        can_retry: kind == Kind::Failed,
        retry_files: 0,
        path: None,
    }
}

pub(crate) fn transfers() -> TransfersModel {
    TransfersModel {
        query: String::new(),
        hidden: 0,
        relay: false,
        rows: vec![
            transfer(
                1,
                Kind::Running,
                true,
                62_000_000,
                140_000_000,
                "Sending to Pixel 8",
            ),
            transfer(2, Kind::Done, false, 4_000_000, 4_000_000, "Received"),
            transfer(
                3,
                Kind::Failed,
                true,
                0,
                9_000_000,
                "Pixel 8 isn't reachable",
            ),
        ],
        queued: vec![QueuedRow {
            peer: "phone-1".into(),
            id: 9,
            name: "queued.zip".into(),
            status: "Waiting for Pixel 8".into(),
            held: false,
            needs_file: false,
        }],
        paused: false,
        selected: vec![],
    }
}

/// The whole main-window model with a connected phone and something in every list.
pub(crate) fn main_model() -> Model {
    let settings = Settings::default();
    let entries = history_entries();
    let home = home::build(Inputs {
        phone: Some(PhoneIn {
            name: "Pixel 8".into(),
            fingerprint: "18CF-F6D8".into(),
            changed: false,
            open: true,
            last_seen: Some(NOW - 5),
            path: Path::Wifi(String::new()),
            link: None,
            here: false,
            own_vpn: false,
        }),
        screen: false,
        screen_live: false,
        camera: false,
        camera_live: false,
        control: false,
        camera_pending: false,
        screen_pending: false,
        audio: Default::default(),
        elsewhere: Vec::new(),
        notes: &[],
        settings: &settings,
        locked: false,
        recent: &entries,
        now: NOW,
    });
    let devices = vec![
        ("Pixel 8".into(), "18CF-F6D8".into(), false),
        ("Galaxy".into(), "AB12-CD34".into(), true),
    ];
    Model {
        was: None,
        home,
        timeline: Arc::new(tl_page::build(&entries, true, NOW, 0)),
        devices: DevicesModel {
            devices: devices.clone(),
            live: (0..devices.len())
                .map(|k| crate::pages::devices::DeviceLive {
                    id: pb_identity::Identity::from_seed([k as u8; 32]).peer_id(),
                    connected: k == 0,
                    battery: (k == 0).then_some((80, false)),
                })
                .collect(),
            default: Some(0),
            relay: false,
            share: true,
            phones: (0..devices.len())
                .map(|k| crate::settings_rows::PhoneShare {
                    id: k.to_string(),
                    on: k == 0,
                })
                .collect(),
        },
        transfers: transfers(),
        settings: SettingsModel {
            rows: crate::settings_rows::Model {
                share: true,
                follow_removal: true,
                notify: true,
                unlock_available: true,
                unlock_reason: "Ask for Windows Hello before sensitive actions",
                apps: vec![("WhatsApp".into(), true), ("Gmail".into(), false)],
                devices,
                ..Default::default()
            },
            ..Default::default()
        },
    }
}
