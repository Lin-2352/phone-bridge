//! In-process tests: two real iroh nodes on loopback.

use std::sync::{Arc, Mutex};

use pb_identity::{Identity, MemoryPeerStore, PairedPeer};
use pb_protocol::control::{ClipboardText, ControlMsg};

use super::*;

async fn node(seed: u8, name: &str) -> (Node, NodeEvents, SharedStore) {
    let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
    let (n, ev) = Node::bind(
        &Identity::from_seed([seed; 32]),
        store.clone(),
        NodeConfig {
            device_name: name.into(),
            port: None,
            discovery_port: None,
            tuning: Default::default(),
        },
    )
    .await
    .unwrap();
    (n, ev, store)
}

/// Whether a new node can take `port`, as restarting the app needs (the old socket may take a moment).
async fn port_comes_free(port: u16) -> bool {
    for _ in 0..15 {
        let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        let bound = Node::bind(
            &Identity::from_seed([99; 32]),
            store,
            NodeConfig {
                device_name: "next start".into(),
                port: Some(port),
                discovery_port: None,
                tuning: Default::default(),
            },
        )
        .await;
        if let Ok((n, _)) = bound {
            n.shutdown().await;
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    false
}

fn loopback(n: &Node) -> Vec<String> {
    vec![format!("127.0.0.1:{}", n.port())]
}

/// Pair `joiner` with `host`; both users answer with the given decisions.
async fn pair(
    host: &Node,
    host_ev: &mut NodeEvents,
    joiner: &Node,
    host_ok: bool,
    joiner_ok: bool,
) -> (
    Result<PairedPeer, Error>,
    Result<PairedPeer, Error>,
    String,
    String,
) {
    let code = host.open_pairing(loopback(host)).unwrap();
    let joining = joiner.join(&code).await.unwrap();
    let pending = host_ev.pairings.recv().await.unwrap();
    let (sas_h, sas_j) = (pending.sas.clone(), joining.sas.clone());
    assert_eq!(pending.peer, joiner.peer_id());
    let (h, j) = tokio::join!(pending.decide(host_ok), joining.decide(joiner_ok));
    (h, j, sas_h, sas_j)
}

#[test]
fn iroh_key_matches_our_identity() {
    let id = Identity::from_seed([7; 32]);
    let iroh_pub = SecretKey::from_bytes(&id.seed()).public();
    assert_eq!(iroh_pub.as_bytes(), id.peer_id().as_bytes());
}

#[tokio::test(flavor = "multi_thread")]
async fn pair_then_exchange_clipboard_both_ways() {
    let (pc, mut pc_ev, pc_store) = node(1, "PC").await;
    let (phone, mut phone_ev, phone_store) = node(2, "Phone").await;

    let (h, j, sas_h, sas_j) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert_eq!(sas_h, sas_j, "both users must see the same code");
    assert_eq!(h.unwrap().name, "Phone");
    assert_eq!(j.unwrap().name, "PC");
    assert!(lock(&pc_store).get(&phone.peer_id()).is_some());
    assert!(lock(&phone_store).get(&pc.peer_id()).is_some());

    // phone -> PC (phone dials the address from the pairing code)
    let mut out = phone.connect(&pc.peer_id()).await.unwrap();
    let mut inc = pc_ev.sessions.recv().await.unwrap();
    assert_eq!(inc.peer, phone.peer_id());
    assert_eq!(inc.remote_hello.device_name, "Phone");
    out.send(ControlMsg::ClipboardText(ClipboardText {
        text: "from phone".into(),
        sensitive: false,
    }))
    .await
    .unwrap();
    match inc.recv().await.unwrap() {
        Some(ControlMsg::ClipboardText(c)) => assert_eq!(c.text, "from phone"),
        other => panic!("unexpected {other:?}"),
    }
    // and back on the same session
    inc.send(ControlMsg::ClipboardText(ClipboardText {
        text: "from pc".into(),
        sensitive: true,
    }))
    .await
    .unwrap();
    match out.recv().await.unwrap() {
        Some(ControlMsg::ClipboardText(c)) => assert!(c.sensitive && c.text == "from pc"),
        other => panic!("unexpected {other:?}"),
    }

    // PC -> phone using the address the phone sent during pairing; replace it
    // with loopback because the test machine's LAN addresses may be firewalled.
    let mut p = lock(&pc_store).get(&phone.peer_id()).unwrap();
    p.addrs = loopback(&phone);
    lock(&pc_store).pin(p);
    let _s = pc.connect(&phone.peer_id()).await.unwrap();
    let s2 = phone_ev.sessions.recv().await.unwrap();
    assert_eq!(s2.peer, pc.peer_id());
}

/// What the phone thread can be told to do.
enum PhoneCmd {
    /// Freeze the phone's whole runtime until the second channel hears something.
    Freeze(
        tokio::sync::oneshot::Sender<()>,
        std::sync::mpsc::Receiver<()>,
    ),
    /// Keep the next session and never read it.
    Hold,
    /// Wait a moment on the next session, then close it as going away, unread.
    Leave,
    Stop,
}

/// A text reads as delivered only when the peer took it; one written to a phone that has stopped does not.
#[tokio::test(flavor = "multi_thread")]
async fn finish_is_ok_only_for_a_text_the_reader_took() {
    let (pc, mut pc_ev, pc_store) = node(71, "PC").await;
    let code = pc.open_pairing(loopback(&pc)).unwrap();
    let (code_tx, code_rx) = tokio::sync::oneshot::channel();
    let (up_tx, up_rx) = tokio::sync::oneshot::channel();
    let (cmd, mut cmds) = tokio::sync::mpsc::unbounded_channel::<PhoneCmd>();
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let list = heard.clone();
    let (taken_tx, mut taken) = tokio::sync::mpsc::unbounded_channel::<()>();
    // The phone has a thread and runtime of its own, so that it can be stopped cold.
    let phone_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let (phone, mut ev, _) = node(72, "Phone").await;
            up_tx.send((phone.peer_id(), phone.port())).unwrap();
            let joining = phone.join(&code_rx.await.unwrap()).await.unwrap();
            joining.decide(true).await.unwrap();
            // What to do with the next session instead of reading it, and the sessions held.
            let (mut next, mut held) = (None, Vec::new());
            loop {
                tokio::select! {
                    Some(mut s) = ev.sessions.recv() => {
                        let _ = taken_tx.send(());
                        match next.take() {
                            Some(PhoneCmd::Hold) => {
                                held.push(s);
                                continue;
                            }
                            Some(PhoneCmd::Leave) => {
                                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                                s.closer().close_going_away(b"leaving");
                                continue;
                            }
                            _ => {}
                        }
                        let list = list.clone();
                        tokio::spawn(async move {
                            loop {
                                match s.recv().await {
                                    Ok(Some(ControlMsg::ClipboardText(c))) => lock(&list).push(c.text),
                                    Ok(Some(_)) => {}
                                    Ok(None) => return s.close_taken(),
                                    Err(_) => return,
                                }
                            }
                        });
                    }
                    cmd = cmds.recv() => match cmd {
                        Some(PhoneCmd::Freeze(frozen, thaw)) => {
                            let _ = frozen.send(());
                            let _ = thaw.recv();
                        }
                        Some(c @ (PhoneCmd::Hold | PhoneCmd::Leave)) => next = Some(c),
                        _ => break,
                    },
                }
            }
            phone.shutdown().await;
        });
    });
    let (phone_id, phone_port) = up_rx.await.unwrap();
    assert!(code_tx.send(code).is_ok());
    pc_ev
        .pairings
        .recv()
        .await
        .unwrap()
        .decide(true)
        .await
        .unwrap();
    let mut p = lock(&pc_store).get(&phone_id).unwrap();
    p.addrs = vec![format!("127.0.0.1:{phone_port}")];
    lock(&pc_store).pin(p);
    let say = |t: &str| {
        ControlMsg::ClipboardText(ClipboardText {
            text: t.into(),
            sensitive: false,
        })
    };

    // 1: a phone that reads confirms, and it has the text.
    let s = pc.connect(&phone_id).await.unwrap();
    s.send(say("taken")).await.unwrap();
    s.finish().await.expect("a phone that reads confirms");
    for _ in 0..50 {
        if !lock(&heard).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(*lock(&heard), ["taken"]);

    // 2: a phone that stopped after connecting: an error, and nothing arrived.
    let s = pc.connect(&phone_id).await.unwrap();
    // Both sessions so far are in the phone's hands, so neither can arrive after what comes next.
    taken.recv().await.unwrap();
    taken.recv().await.unwrap();
    let (frozen_tx, frozen_rx) = tokio::sync::oneshot::channel();
    let (thaw_tx, thaw_rx) = std::sync::mpsc::channel();
    assert!(cmd.send(PhoneCmd::Freeze(frozen_tx, thaw_rx)).is_ok());
    frozen_rx.await.unwrap();
    s.send(say("lost")).await.unwrap();
    assert!(
        s.finish().await.is_err(),
        "a text to a stopped phone reads as delivered"
    );
    assert_eq!(*lock(&heard), ["taken"]);
    thaw_tx.send(()).unwrap();

    // 3: a phone that holds the session and never reads it: delivered to it, but never taken.
    // 4: a phone that goes away with it unread.
    for (what, never_reads) in [("held", PhoneCmd::Hold), ("left", PhoneCmd::Leave)] {
        assert!(cmd.send(never_reads).is_ok());
        // The command is taken before the session arrives.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let s = pc.connect(&phone_id).await.unwrap();
        s.send(say(what)).await.unwrap();
        assert!(
            s.finish().await.is_err(),
            "a text the phone {what} unread reads as delivered"
        );
    }
    // The thawed phone may still read case 2's text from its buffer; the unread two never show.
    assert!(!lock(&heard).iter().any(|t| t == "held" || t == "left"));

    assert!(cmd.send(PhoneCmd::Stop).is_ok());
    phone_thread.join().unwrap();
    pc.shutdown().await;
}

/// An older Relay closes with 0 whether it read or not: that still counts, from it only.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_peer_that_closes_with_zero_counts_as_taken() {
    let (pc, mut pc_ev, _) = node(73, "PC").await;
    let (phone, _pev, _) = node(74, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    for older in [true, false] {
        let mut s = phone.connect(&pc.peer_id()).await.unwrap();
        if older {
            s.remote_hello.capabilities.clear();
        }
        let mut inc = pc_ev.sessions.recv().await.unwrap();
        // Reads to the end and drops the session, as 0.2.0 does.
        let reader = tokio::spawn(async move { while let Ok(Some(_)) = inc.recv().await {} });
        assert_eq!(s.finish().await.is_ok(), older, "older: {older}");
        reader.await.unwrap();
    }
}

/// A pull ends on the session it was asked on: the phone answers and finishes, the PC closes with "taken".
#[tokio::test(flavor = "multi_thread")]
async fn both_ends_of_a_pull_are_done_within_two_seconds() {
    use pb_protocol::control::{ClipboardPull, ClipboardPullResult};
    let (pc, mut pc_ev, _) = node(75, "PC").await;
    let (phone, _pev, _) = node(76, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    // The dialling side plays the PC, which asks.
    let mut asking = phone.connect(&pc.peer_id()).await.unwrap();
    let mut answering = pc_ev.sessions.recv().await.unwrap();
    let phone_side = async move {
        assert!(matches!(
            answering.recv().await,
            Ok(Some(ControlMsg::ClipboardPull(_)))
        ));
        let no = ClipboardPullResult {
            ok: false,
            reason: "Nothing copied".into(),
        };
        answering
            .send(ControlMsg::ClipboardPullResult(no))
            .await
            .unwrap();
        answering.finish().await
    };
    let pc_side = async move {
        asking
            .send(ControlMsg::ClipboardPull(ClipboardPull::default()))
            .await
            .unwrap();
        assert!(matches!(
            asking.recv().await,
            Ok(Some(ControlMsg::ClipboardPullResult(_)))
        ));
        asking.close_taken();
    };
    let (done, ()) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(phone_side, pc_side)
    })
    .await
    .expect("both ends are done");
    done.expect("the answer reads as taken");
}

#[tokio::test(flavor = "multi_thread")]
async fn adding_a_second_pc_keeps_the_first() {
    let (pc1, mut pc1_ev, _) = node(1, "PC").await;
    let (pc2, mut pc2_ev, _) = node(3, "PC").await; // same name on purpose
    let (phone, _pev, phone_store) = node(2, "Phone").await;

    let (h, j, _, _) = pair(&pc1, &mut pc1_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let (h, j, _, _) = pair(&pc2, &mut pc2_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");

    let ids: Vec<_> = lock(&phone_store).list().iter().map(|p| p.id).collect();
    assert!(ids.contains(&pc1.peer_id()), "the first PC is still paired");
    assert!(ids.contains(&pc2.peer_id()), "the second PC is paired");
    assert_eq!(phone.paired_peers().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_second_pairing_keeps_the_first_pc() {
    let (pc1, mut pc1_ev, _) = node(1, "PC").await;
    let (pc2, mut pc2_ev, _) = node(3, "PC2").await;
    let (phone, _pev, phone_store) = node(2, "Phone").await;

    let (h, j, _, _) = pair(&pc1, &mut pc1_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok());
    // The person says "no, the codes differ" on the phone.
    let (_h, j, _, _) = pair(&pc2, &mut pc2_ev, &phone, true, false).await;
    assert!(j.is_err());
    assert!(lock(&phone_store).get(&pc1.peer_id()).is_some());
    assert!(lock(&phone_store).get(&pc2.peer_id()).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_admits_offers_only_within_the_peers_quota() {
    use crate::quota::{QuotaRefusal, MAX_OFFERS_PER_PEER_PER_MIN};
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok());
    let _out = phone.connect(&pc.peer_id()).await.unwrap();
    let inc = pc_ev.sessions.recv().await.unwrap();

    // Not enough room: refused with the space answer.
    assert_eq!(
        inc.offer_permit(1 << 40, 1 << 30).err(),
        Some(QuotaRefusal::NotEnoughSpace)
    );
    let mut held = Vec::new();
    for _ in 0..MAX_OFFERS_PER_PEER_PER_MIN {
        held.push(inc.offer_permit(1, u64::MAX).unwrap());
    }
    assert_eq!(
        inc.offer_permit(1, u64::MAX).err(),
        Some(QuotaRefusal::TooManyOffers)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unpaired_peer_is_refused() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (stranger, _sev, stranger_store) = node(9, "Stranger").await;
    // The stranger knows the PC's id and address, but the PC never paired it.
    lock(&stranger_store).pin(PairedPeer {
        id: pc.peer_id(),
        name: "PC".into(),
        addrs: loopback(&pc),
    });
    assert!(stranger.connect(&pc.peer_id()).await.is_err());
    assert!(
        tokio::time::timeout(Duration::from_millis(500), pc_ev.sessions.recv())
            .await
            .is_err(),
        "no session may be delivered for an unpaired peer"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn declining_on_either_side_pins_nothing() {
    for (host_ok, joiner_ok) in [(false, true), (true, false)] {
        let (pc, mut pc_ev, pc_store) = node(1, "PC").await;
        let (phone, _pev, phone_store) = node(2, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, host_ok, joiner_ok).await;
        assert!(
            matches!(h, Err(Error::Rejected)),
            "host {host_ok} joiner {joiner_ok}"
        );
        assert!(matches!(j, Err(Error::Rejected)));
        assert!(lock(&pc_store).list().is_empty());
        assert!(lock(&phone_store).list().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_code_is_single_use() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (other, _oev, _) = node(3, "Other").await;
    let code = pc.open_pairing(loopback(&pc)).unwrap();
    let joining = phone.join(&code).await.unwrap();
    let pending = pc_ev.pairings.recv().await.unwrap();
    // A second device replaying the same code is refused.
    assert!(other.join(&code).await.is_err());
    let (h, j) = tokio::join!(pending.decide(true), joining.decide(true));
    assert!(h.is_ok() && j.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn revoked_peer_can_no_longer_connect() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    assert!(pc.unpair(&phone.peer_id()));
    let err = phone.connect(&pc.peer_id()).await.err();
    assert!(matches!(err, Some(Error::NotPaired)), "{err:?}");
}

fn link_of(n: &Node, peer: &pb_identity::PeerId) -> crate::presence::Link {
    n.link_states()
        .into_iter()
        .find(|i| i.peer == *peer)
        .map_or(crate::presence::Link::Unknown, |i| i.link)
}

async fn wait_link(n: &Node, peer: &pb_identity::PeerId, want: crate::presence::Link) {
    let ok = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while link_of(n, peer) != want {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .is_ok();
    assert!(ok, "link stayed {:?}, wanted {want:?}", link_of(n, peer));
}

#[test]
fn close_reasons_map_to_how_the_connection_ended() {
    use crate::presence::End;
    let app = |code: u32| {
        ConnectionError::ApplicationClosed(iroh::endpoint::ApplicationClose {
            error_code: code.into(),
            reason: Default::default(),
        })
    };
    assert_eq!(end_of(&app(CLOSE_IDLE)), End::PeerIdle);
    assert_eq!(end_of(&app(CLOSE_GOING_AWAY)), End::PeerAway);
    assert_eq!(end_of(&app(CLOSE_DISCONNECTED)), End::PeerAway);
    assert_eq!(end_of(&app(CLOSE_NOT_PAIRED)), End::PeerRefused);
    assert_eq!(end_of(&app(CLOSE_BUSY)), End::PeerRefused);
    assert_eq!(end_of(&app(CLOSE_INCOMPATIBLE)), End::PeerRefused);
    assert_eq!(end_of(&app(0)), End::PeerDone);
    assert_eq!(
        end_of(&app(408)),
        End::PeerDone,
        "the peer's own watchdog closing is still the peer speaking"
    );
    assert_eq!(end_of(&ConnectionError::LocallyClosed), End::Local);
    assert_eq!(end_of(&ConnectionError::TimedOut), End::Lost);
    assert_eq!(end_of(&ConnectionError::Reset), End::Lost);
}

/// Presence from real connections: a session either way reads Connected on both ends once its Hello is done, and
/// one that finishes in the ordinary way leaves both ends Ready, with subscribers told on each change.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_either_way_reads_connected_on_both_and_finishing_it_reads_ready() {
    use crate::presence::Link;
    let (pc, mut pc_ev, _) = node(41, "PC").await;
    let (phone, _phone_ev, _) = node(42, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    // Let the pairing connection finish before looking.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let mut changes = phone.subscribe_links();
    let mut contact = pc.subscribe_contact();
    let s = phone.connect(&pc.peer_id()).await.unwrap();
    let mut incoming = pc_ev.sessions.recv().await.unwrap();
    assert_eq!(link_of(&phone, &pc.peer_id()), Link::Connected);
    assert_eq!(link_of(&pc, &phone.peer_id()), Link::Connected);
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(2), changes.changed())
            .await
            .is_ok(),
        "subscribers are told"
    );
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), contact.recv())
            .await
            .expect("an inbound session is a contact")
            .unwrap(),
        phone.peer_id()
    );
    // The phone finishes; the PC reads the end of the stream and closes its side.
    let pc_side = tokio::spawn(async move {
        let _ = incoming.recv().await;
        incoming.closer().close(b"done");
    });
    let _ = s.finish().await;
    let _ = pc_side.await;
    wait_link(&phone, &pc.peer_id(), Link::Ready).await;
    wait_link(&pc, &phone.peer_id(), Link::Ready).await;
    // Unpairing forgets what was known.
    assert!(pc.unpair(&phone.peer_id()));
    assert!(pc.link_states().is_empty());
}

/// A node that shuts down says so: the other side reads Away at once, not Ready and not a timeout a minute later.
#[tokio::test(flavor = "multi_thread")]
async fn shutdown_reads_away_on_the_other_side() {
    use crate::presence::Link;
    let (pc, mut pc_ev, _) = node(43, "PC").await;
    let (phone, _phone_ev, _) = node(44, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let _s = phone.connect(&pc.peer_id()).await.unwrap();
    let _incoming = pc_ev.sessions.recv().await.unwrap();
    assert_eq!(link_of(&phone, &pc.peer_id()), Link::Connected);
    pc.shutdown().await;
    wait_link(&phone, &pc.peer_id(), Link::Away).await;
}

/// Pausing closes the sessions that are open from the app's side: the other end must read Away, not an ordinary
/// end (audit b3, 2026-12-01).
#[tokio::test(flavor = "multi_thread")]
async fn a_session_closed_as_going_away_reads_away() {
    use crate::presence::Link;
    let (pc, mut pc_ev, _) = node(49, "PC").await;
    let (phone, _phone_ev, _) = node(50, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let _s = phone.connect(&pc.peer_id()).await.unwrap();
    let incoming = pc_ev.sessions.recv().await.unwrap();
    incoming.closer().close_going_away(b"paused");
    wait_link(&phone, &pc.peer_id(), Link::Away).await;
}

/// A peer that is away (the PC is paused) refuses before Hello: the dialer reads Away and is never shown
/// Connected. When it is back, the next connect works.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_that_is_away_refuses_before_hello_and_never_reads_connected() {
    use crate::presence::Link;
    let (pc, mut pc_ev, _) = node(45, "PC").await;
    let (phone, _phone_ev, _) = node(46, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    pc.set_away(Some(b"paused"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (watch_node, watch_seen, pc_id) = (phone.clone(), seen.clone(), pc.peer_id());
    let mut changes = phone.subscribe_links();
    let watcher = tokio::spawn(async move {
        while changes.changed().await.is_ok() {
            watch_seen
                .lock()
                .unwrap()
                .push(link_of(&watch_node, &pc_id));
        }
    });
    assert!(phone.connect(&pc.peer_id()).await.is_err());
    wait_link(&phone, &pc.peer_id(), Link::Away).await;
    assert!(
        !seen.lock().unwrap().contains(&Link::Connected),
        "a refused connection was shown as Connected: {:?}",
        seen.lock().unwrap()
    );
    pc.set_away(None);
    let _s = phone.connect(&pc.peer_id()).await.unwrap();
    let _incoming = pc_ev.sessions.recv().await.unwrap();
    assert_eq!(link_of(&phone, &pc.peer_id()), Link::Connected);
    watcher.abort();
}

/// A session whose peer goes silent reads Can't reach when its watchdog gives up, although QUIC still holds the
/// connection open (it would only time out a minute later).
#[tokio::test(flavor = "multi_thread")]
async fn a_session_whose_peer_went_silent_reads_cant_reach_at_the_watchdog() {
    use crate::presence::Link;
    let (pc, mut pc_ev, _) = node(47, "PC").await;
    let (phone, _phone_ev, _) = node(48, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let mut s = phone.connect(&pc.peer_id()).await.unwrap();
    let _incoming = pc_ev.sessions.recv().await.unwrap();
    // Shorter than the first heartbeat (5 s): the PC is silent for the whole watchdog.
    s.set_watchdog(std::time::Duration::from_millis(300));
    assert!(matches!(s.recv().await, Err(Error::Timeout)));
    assert_eq!(link_of(&phone, &pc.peer_id()), Link::CantReach);
    assert!(
        phone.connected_peers().contains(&pc.peer_id()),
        "the connection itself is still open"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn close_all_closes_every_live_connection() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone_a, _a_ev, _) = node(2, "PhoneA").await;
    let (phone_b, _b_ev, _) = node(3, "PhoneB").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone_a, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone_b, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let sa = phone_a.connect(&pc.peer_id()).await.unwrap();
    let sb = phone_b.connect(&pc.peer_id()).await.unwrap();
    let _pa = pc_ev.sessions.recv().await.unwrap();
    let _pb = pc_ev.sessions.recv().await.unwrap();
    assert!(pc.live_count() >= 2);
    pc.close_all(b"disconnect").await;
    // Both phones see their session end, and the PC keeps nothing open.
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        sa.closed().await;
        sb.closed().await;
    })
    .await
    .expect("both sessions were closed");
    assert_eq!(pc.live_count(), 0);
    // Pairing is untouched: disconnecting is not unpairing.
    assert!(
        phone_a.connect(&pc.peer_id()).await.is_ok(),
        "the phone can connect again later"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn connected_peers_lists_each_peer_with_an_open_connection_once() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone_a, _a_ev, _) = node(2, "PhoneA").await;
    let (phone_b, _b_ev, _) = node(3, "PhoneB").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone_a, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone_b, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    assert!(pc.connected_peers().is_empty(), "nobody connected yet");
    let _s1 = phone_a.connect(&pc.peer_id()).await.unwrap();
    let _s2 = phone_a.connect(&pc.peer_id()).await.unwrap();
    let _pa1 = pc_ev.sessions.recv().await.unwrap();
    let _pa2 = pc_ev.sessions.recv().await.unwrap();
    assert_eq!(pc.connected_peers(), vec![phone_a.peer_id()]);
    pc.close_all(b"disconnect").await;
    assert!(pc.connected_peers().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_session_past_the_quota_from_one_peer_is_refused_as_busy() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let mut held = Vec::new();
    for _ in 0..crate::quota::MAX_SESSIONS_PER_PEER {
        let s = phone
            .connect(&pc.peer_id())
            .await
            .expect("within the quota");
        held.push((s, pc_ev.sessions.recv().await.unwrap()));
    }
    let err = phone.connect(&pc.peer_id()).await.err();
    assert!(
        matches!(err, Some(Error::Busy)),
        "one past the quota is refused as busy: {err:?}"
    );
    // One session ends and its slot frees: the PC sees the close, then a new one opens.
    drop(held.pop());
    let mut again = None;
    for _ in 0..50 {
        match phone.connect(&pc.peer_id()).await {
            Ok(s) => {
                again = Some(s);
                break;
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
        }
    }
    assert!(again.is_some(), "a closed session frees its slot");
}

/// The quota must only watch the connection: while it held it, an app that dropped its session left the connection
/// open and its slot taken.
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_incoming_session_closes_its_connection_and_frees_its_slot() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let mut held = Vec::new();
    for _ in 0..crate::quota::MAX_SESSIONS_PER_PEER {
        held.push(phone.connect(&pc.peer_id()).await.expect("within"));
        // The PC's side of it is dropped at once.
        drop(pc_ev.sessions.recv().await.unwrap());
    }
    for s in &held {
        tokio::time::timeout(Duration::from_secs(5), s.closed())
            .await
            .expect("the phone sees the connection close");
    }
    let again = phone.connect(&pc.peer_id()).await;
    assert!(again.is_ok(), "its slot is free: {:?}", again.err());
}

#[tokio::test(flavor = "multi_thread")]
async fn unpairing_ends_a_session_that_is_open() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let mut s = phone.connect(&pc.peer_id()).await.unwrap();
    let _held = pc_ev.sessions.recv().await.unwrap();
    assert!(pc.unpair(&phone.peer_id()));
    let r = tokio::time::timeout(Duration::from_secs(5), s.recv()).await;
    assert!(
        matches!(r, Ok(Err(_) | Ok(None))),
        "the phone's session must end at once"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_on_the_pc_ends_the_phones_question_at_once() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _ph_ev, ph_store) = node(2, "Phone").await;
    let code = pc.open_pairing(loopback(&pc)).unwrap();
    let joining = phone.join(&code).await.unwrap();
    let pending = pc_ev.pairings.recv().await.unwrap();
    let answered = tokio::time::timeout(Duration::from_secs(5), pending.decide(false)).await;
    assert!(matches!(
        answered.expect("the PC does not wait"),
        Err(Error::Rejected)
    ));
    let ended = tokio::time::timeout(Duration::from_secs(5), joining.watch().ended()).await;
    assert!(
        matches!(ended, Ok(Error::Rejected)),
        "the phone hears the no"
    );
    assert!(matches!(joining.decide(true).await, Err(Error::Rejected)));
    assert!(lock(&ph_store).list().is_empty());
}

/// The PC goes away while the codes are on screen: the phone must not say its user refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_pc_is_not_a_no() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _ph_ev, _) = node(2, "Phone").await;
    let code = pc.open_pairing(loopback(&pc)).unwrap();
    let joining = phone.join(&code).await.unwrap();
    let _pending = pc_ev.pairings.recv().await.unwrap();
    pc.shutdown().await;
    let ended = tokio::time::timeout(Duration::from_secs(5), joining.watch().ended()).await;
    let why = ended.expect("the phone hears it");
    assert!(!matches!(why, Error::Rejected), "{why}");
}

/// The phone said yes and stops waiting for the PC: neither side is left paired alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_that_stops_waiting_pairs_nobody() {
    let (pc, mut pc_ev, pc_store) = node(1, "PC").await;
    let (phone, _ph_ev, ph_store) = node(2, "Phone").await;
    let code = pc.open_pairing(loopback(&pc)).unwrap();
    let joining = phone.join(&code).await.unwrap();
    let pending = pc_ev.pairings.recv().await.unwrap();
    let watch = joining.watch();
    let waiting = tokio::spawn(joining.decide(true));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished(), "it waits for the PC");
    watch.cancel();
    assert!(waiting.await.unwrap().is_err());
    let gone = tokio::time::timeout(Duration::from_secs(5), pending.withdrawn()).await;
    assert!(gone.is_ok(), "the PC's question closes");
    assert!(pending.decide(true).await.is_err());
    assert!(lock(&pc_store).list().is_empty() && lock(&ph_store).list().is_empty());
}

async fn removal(ev: &mut NodeEvents, wait_ms: u64) -> Option<RemovedByPeer> {
    tokio::time::timeout(Duration::from_millis(wait_ms), ev.removals.recv())
        .await
        .ok()
        .flatten()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_removed_there_is_removed_here_too_when_asked() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, mut ph_ev, ph_store) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    phone.set_follow_removal(true);
    let _s = phone.connect(&pc.peer_id()).await.unwrap();
    assert!(pc.unpair(&phone.peer_id()));
    let told = removal(&mut ph_ev, 5000).await.expect("the phone hears it");
    assert_eq!((told.name.as_str(), told.removed), ("PC", true));
    assert!(lock(&ph_store).get(&pc.peer_id()).is_none());
    assert_eq!(removal(&mut pc_ev, 300).await, None, "no echo back");

    // Paired again within seconds: the old removal is over, on both sides.
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    assert!(phone.connect(&pc.peer_id()).await.is_ok());
    assert_eq!(removal(&mut ph_ev, 300).await, None);
}

/// The other device was off when it was removed: it hears it at its next contact.
#[tokio::test(flavor = "multi_thread")]
async fn a_removal_while_apart_is_told_at_the_next_contact() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, mut ph_ev, ph_store) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    assert!(pc.unpair(&phone.peer_id()));

    // Not asked to follow: reported once, however often it asks, and nothing is removed.
    assert!(phone.connect(&pc.peer_id()).await.is_err());
    assert!(!removal(&mut ph_ev, 5000).await.expect("told").removed);
    assert!(phone.connect(&pc.peer_id()).await.is_err());
    assert_eq!(removal(&mut ph_ev, 300).await, None);
    assert!(lock(&ph_store).get(&pc.peer_id()).is_some());

    phone.set_follow_removal(true);
    assert!(phone.connect(&pc.peer_id()).await.is_err());
    assert!(removal(&mut ph_ev, 5000).await.expect("told").removed);
    assert!(lock(&ph_store).get(&pc.peer_id()).is_none());
}

/// A PC that was reset, or lost its list, refuses the phone too; that is nobody's decision, so nothing is removed.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_only_forgot_us_removes_nothing_here() {
    let (pc, mut pc_ev, pc_store) = node(1, "PC").await;
    let (phone, mut ph_ev, ph_store) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    phone.set_follow_removal(true);
    assert!(lock(&pc_store).remove(&phone.peer_id()));
    assert!(phone.connect(&pc.peer_id()).await.is_err());
    assert_eq!(removal(&mut ph_ev, 500).await, None);
    assert!(lock(&ph_store).get(&pc.peer_id()).is_some());
}

/// A store whose saves fail while `fail` is set (a locked or full disk).
#[derive(Default)]
struct FlakyStore {
    mem: MemoryPeerStore,
    fail: Arc<std::sync::atomic::AtomicBool>,
}

impl FlakyStore {
    fn failing(&self) -> bool {
        self.fail.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl PeerStore for FlakyStore {
    fn get(&self, id: &PeerId) -> Option<PairedPeer> {
        self.mem.get(id)
    }
    fn pin(&mut self, peer: PairedPeer) {
        self.mem.pin(peer);
    }
    fn remove(&mut self, id: &PeerId) -> bool {
        self.try_remove(id).unwrap_or(false)
    }
    fn list(&self) -> Vec<PairedPeer> {
        self.mem.list()
    }
    fn try_pin(&mut self, peer: PairedPeer) -> std::io::Result<()> {
        if self.failing() {
            return Err(std::io::Error::other("disk full"));
        }
        self.mem.pin(peer);
        Ok(())
    }
    fn try_remove(&mut self, id: &PeerId) -> std::io::Result<bool> {
        if self.failing() {
            return Err(std::io::Error::other("disk full"));
        }
        Ok(self.mem.remove(id))
    }
}

async fn flaky_node(
    seed: u8,
    name: &str,
) -> (
    Node,
    NodeEvents,
    SharedStore,
    Arc<std::sync::atomic::AtomicBool>,
) {
    let flaky = FlakyStore::default();
    let fail = flaky.fail.clone();
    let store: SharedStore = Arc::new(Mutex::new(flaky));
    let (n, ev) = Node::bind(
        &Identity::from_seed([seed; 32]),
        store.clone(),
        NodeConfig {
            device_name: name.into(),
            port: None,
            discovery_port: None,
            tuning: Default::default(),
        },
    )
    .await
    .unwrap();
    (n, ev, store, fail)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unpair_that_cannot_be_saved_is_reported_and_changes_nothing() {
    let (pc, mut pc_ev, pc_store, fail) = flaky_node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let s = phone.connect(&pc.peer_id()).await.unwrap();
    let mut held = pc_ev.sessions.recv().await.unwrap();
    fail.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        matches!(pc.try_unpair(&phone.peer_id()), Err(Error::Storage(_))),
        "the user must hear that the removal failed"
    );
    assert!(!pc.unpair(&phone.peer_id()), "no success claimed");
    assert!(lock(&pc_store).get(&phone.peer_id()).is_some());
    // Still paired, so nothing it has open is cut either.
    s.send(ControlMsg::ClipboardText(ClipboardText {
        text: "still here".into(),
        sensitive: false,
    }))
    .await
    .unwrap();
    assert!(matches!(
        held.recv().await,
        Ok(Some(ControlMsg::ClipboardText(_)))
    ));
    // Once saving works again the removal goes through.
    fail.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(pc.try_unpair(&phone.peer_id()).unwrap());
    assert!(lock(&pc_store).get(&phone.peer_id()).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pairing_the_host_cannot_save_is_reported_on_both_sides() {
    let (pc, mut pc_ev, pc_store, fail) = flaky_node(1, "PC").await;
    let (phone, _pev, phone_store) = node(2, "Phone").await;
    fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(matches!(h, Err(Error::Storage(_))), "{h:?}");
    assert!(j.is_err(), "the phone must not claim a pairing: {j:?}");
    assert!(lock(&pc_store).list().is_empty());
    assert!(lock(&phone_store).list().is_empty(), "no half pairing");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pairing_the_joiner_cannot_save_is_reported_on_both_sides() {
    let (pc, mut pc_ev, pc_store) = node(1, "PC").await;
    let (phone, _pev, phone_store, fail) = flaky_node(2, "Phone").await;
    fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(matches!(j, Err(Error::Storage(_))), "{j:?}");
    assert!(h.is_err(), "the PC must not claim a pairing: {h:?}");
    assert!(lock(&phone_store).list().is_empty());
    assert!(lock(&pc_store).list().is_empty(), "no half pairing");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_mismatch_is_reported_as_one_not_as_a_refused_pairing() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    // The phone runs a newer build that no longer talks to this PC's version.
    let conn = phone
        .dial(pc.peer_id(), &loopback(&pc), SESSION_ALPN)
        .await
        .unwrap();
    let (mut send, recv) = conn.open_bi().await.unwrap();
    let mut hello = Hello::new("Phone", vec![]);
    hello.protocol_version += 2;
    hello.min_compatible = hello.protocol_version;
    write_frame(&mut send, &Control::from(ControlMsg::Hello(hello)))
        .await
        .unwrap();
    let mut recv = FrameReader::new(recv);
    let got = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match recv.next::<Control>().await {
                Ok(Some(_)) => continue,
                Ok(None) => break Error::Closed,
                Err(e) => break closed_by_peer(&conn, e),
            }
        }
    })
    .await
    .unwrap();
    // The PC is too old: it closes saying so, and the phone reads "the other device".
    assert!(
        matches!(got, Error::VersionMismatch(UpdateSide::OtherDevice)),
        "{got:?}"
    );
    assert!(got.to_string().contains("update Relay there"), "{got}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_peer_that_still_accepts_this_version_gets_a_session() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let conn = phone
        .dial(pc.peer_id(), &loopback(&pc), SESSION_ALPN)
        .await
        .unwrap();
    let (mut send, _recv) = conn.open_bi().await.unwrap();
    let mut hello = Hello::new("Phone", vec![]);
    hello.protocol_version += 1; // newer, but its minimum is still this build's version
    write_frame(&mut send, &Control::from(ControlMsg::Hello(hello)))
        .await
        .unwrap();
    let s = tokio::time::timeout(Duration::from_secs(5), pc_ev.sessions.recv())
        .await
        .expect("the PC accepts the newer peer")
        .unwrap();
    assert_eq!(s.remote_hello.protocol_version, 1);
}

#[test]
fn version_texts_name_the_device_to_update() {
    assert!(Error::VersionMismatch(UpdateSide::ThisDevice)
        .to_string()
        .contains("update Relay here"));
    assert!(Error::VersionMismatch(UpdateSide::OtherDevice)
        .to_string()
        .contains("update Relay there"));
    assert!(Error::VersionMismatch(UpdateSide::Both)
        .to_string()
        .contains("update both"));
}

#[tokio::test(flavor = "multi_thread")]
async fn declining_on_the_phone_returns_at_once_while_the_pc_still_decides() {
    let (pc, mut pc_ev, pc_store) = node(1, "PC").await;
    let (phone, _pev, phone_store) = node(2, "Phone").await;
    let code = pc.open_pairing(loopback(&pc)).unwrap();
    let joining = phone.join(&code).await.unwrap();
    let pending = pc_ev.pairings.recv().await.unwrap();
    let declined = tokio::time::timeout(Duration::from_secs(3), joining.decide(false)).await;
    assert!(
        matches!(declined, Ok(Err(Error::Rejected))),
        "the phone must not wait for the PC's user: {declined:?}"
    );
    // The PC can close its prompt: the joiner left.
    tokio::time::timeout(Duration::from_secs(3), pending.withdrawn())
        .await
        .expect("the PC learns the phone left");
    // The PC's user answers later: nothing is pinned anywhere.
    let h = tokio::time::timeout(Duration::from_secs(5), pending.decide(true))
        .await
        .unwrap();
    assert!(h.is_err(), "{h:?}");
    assert!(lock(&pc_store).list().is_empty());
    assert!(lock(&phone_store).list().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn idle_pairing_connections_cannot_lock_out_paired_devices() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    // A LAN host opens many pairing connections while a code is shown and
    // sends nothing on them.
    let _code = pc.open_pairing(loopback(&pc)).unwrap();
    let mut idle = Vec::new();
    for seed in 0..(MAX_INCOMING as u8 + 4) {
        let (n, _ev, _) = node(100 + seed, "noise").await;
        if let Ok(c) = n.dial(pc.peer_id(), &loopback(&pc), PAIR_ALPN).await {
            idle.push((n, c));
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let s = tokio::time::timeout(Duration::from_secs(10), phone.connect(&pc.peer_id())).await;
    assert!(
        matches!(s, Ok(Ok(_))),
        "a paired device must still get in: {:?}",
        s.map(|r| r.map(|_| ()))
    );
}

/// One address with silent pairing connections must not fill every pairing slot and keep the owner's phone out.
#[tokio::test(flavor = "multi_thread")]
async fn one_address_runs_one_pairing_attempt_at_a_time() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (noise, _nev, _) = node(100, "noise").await;
    // A second identity: the limit is per address. It also has learnt no other address of the PC, so it surely
    // arrives from loopback (the first node's next dial may come over the LAN address).
    let (noise2, _n2ev, _) = node(101, "noise 2").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    pc.open_pairing(loopback(&pc)).unwrap();
    let addrs = loopback(&pc);
    let first = noise.dial(pc.peer_id(), &addrs, PAIR_ALPN).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let second = noise2.dial(pc.peer_id(), &addrs, PAIR_ALPN).await.unwrap();
    let why = tokio::time::timeout(Duration::from_secs(3), second.closed())
        .await
        .expect("a second attempt from one address is turned away");
    assert!(
        matches!(&why, ConnectionError::ApplicationClosed(c) if c.reason.as_ref() == b"busy"
            // 429 reads as "busy" on the other side; 400 read as "pairing refused".
            && c.error_code == crate::CLOSE_BUSY.into()),
        "{why:?}"
    );
    assert!(first.close_reason().is_none(), "the first keeps running");
    // The address is free again once its attempt ends (every test node is on this one).
    first.close(0u32.into(), b"gone");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_peer_times_out_even_when_recv_is_raced_in_a_select_loop() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let out = phone.connect(&pc.peer_id()).await.unwrap();
    let mut held = pc_ev.sessions.recv().await.unwrap();
    // The phone goes silent (no heartbeats) but its connection stays up.
    out.heartbeat.abort();
    // Like the screen loop: a control tick wins every 100 ms.
    let started = Instant::now();
    let end = loop {
        tokio::select! {
            r = held.recv() => break r,
            () = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
        assert!(
            started.elapsed() < Duration::from_secs(25),
            "never timed out"
        );
    };
    assert!(matches!(end, Err(Error::Timeout)), "{end:?}");
    assert!(started.elapsed() < HEARTBEAT * 4, "{:?}", started.elapsed());
    drop(out);
}

#[tokio::test(flavor = "multi_thread")]
async fn names_a_peer_sends_at_pairing_are_cleaned_and_capped() {
    let evil = format!("Phone\n{}\tx\u{202e}{}", "a".repeat(64), "b".repeat(200));
    let (pc, mut pc_ev, pc_store) = node(1, "PC\tbox").await;
    let (phone, _pev, phone_store) = node(2, &evil).await;
    let code = pc.open_pairing(loopback(&pc)).unwrap();
    let joining = phone.join(&code).await.unwrap();
    assert_eq!(joining.peer_name, "PC box");
    let pending = pc_ev.pairings.recv().await.unwrap();
    assert_eq!(pending.peer_name, pb_identity::clean_peer_name(&evil));
    let (h, j) = tokio::join!(pending.decide(true), joining.decide(true));
    let (h, j) = (h.unwrap(), j.unwrap());
    assert_eq!(h.name.chars().count(), pb_identity::MAX_PEER_NAME);
    assert!(!h.name.contains(['\n', '\t', '\u{202e}']));
    assert_eq!(lock(&pc_store).get(&phone.peer_id()).unwrap().name, h.name);
    assert_eq!(
        lock(&phone_store).get(&pc.peer_id()).unwrap().name,
        "PC box"
    );
    assert_eq!(j.name, "PC box");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_is_shown_by_what_it_calls_itself_now() {
    let (pc, mut pc_ev, pc_store) = node(1, "Desk-Computer-G16").await;
    let (phone, _pev, phone_store) = node(2, "My phone").await;
    let (h, j, ..) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    h.unwrap();
    j.unwrap();
    let saved_as = |store: &SharedStore, id: PeerId, name: &str| {
        let mut p = lock(store).get(&id).unwrap();
        p.name = name.into();
        lock(store).pin(p);
    };
    saved_as(&phone_store, pc.peer_id(), "DESK-COMPUTER-G");
    saved_as(&pc_store, phone.peer_id(), "RMX3561");
    let out = phone.connect(&pc.peer_id()).await.unwrap();
    let inc = pc_ev.sessions.recv().await.unwrap();
    assert_eq!(out.peer_name, "Desk-Computer-G16");
    assert_eq!(inc.peer_name, "My phone");
    let name = |store: &SharedStore, id: PeerId| lock(store).get(&id).unwrap().name;
    assert_eq!(name(&phone_store, pc.peer_id()), "Desk-Computer-G16");
    assert_eq!(name(&pc_store, phone.peer_id()), "My phone");
}

/// The prompts for the screen and the camera name the device that asks: one paired device must not turn into another.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_cannot_take_the_name_of_another_paired_one_or_have_none() {
    for claimed in ["work pc", " \u{202e}\n "] {
        let (pc, mut pc_ev, _) = node(1, claimed).await;
        let (phone, _pev, phone_store) = node(2, "Phone").await;
        let (h, j, ..) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        h.unwrap();
        let mut known = j.unwrap();
        known.name = "Friend's laptop".into();
        lock(&phone_store).pin(known);
        lock(&phone_store).pin(PairedPeer {
            id: Identity::from_seed([9; 32]).peer_id(),
            name: "Work PC".into(),
            addrs: Vec::new(),
        });
        let s = phone.connect(&pc.peer_id()).await.unwrap();
        assert_eq!(s.peer_name, "Friend's laptop", "claimed {claimed:?}");
        assert_eq!(
            lock(&phone_store).get(&pc.peer_id()).unwrap().name,
            "Friend's laptop"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rotating_codes_invalidate_the_previous_one_and_closing_kills_the_current() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let old = pc
        .open_pairing_for(loopback(&pc), Duration::from_secs(35))
        .unwrap();
    let new = pc
        .open_pairing_for(loopback(&pc), Duration::from_secs(35))
        .unwrap();
    assert_ne!(old.token, new.token);
    assert!(
        phone.join(&old).await.is_err(),
        "rotated-out code must be dead"
    );
    pc.close_pairing();
    assert!(
        phone.join(&new).await.is_err(),
        "closing the window must kill the code"
    );
    let fresh = pc
        .open_pairing_for(loopback(&pc), Duration::from_secs(35))
        .unwrap();
    let joining = phone.join(&fresh).await.unwrap();
    let pending = pc_ev.pairings.recv().await.unwrap();
    let (h, j) = tokio::join!(pending.decide(true), joining.decide(true));
    assert!(h.is_ok() && j.is_ok());
}

mod transfers {
    use std::path::{Path, PathBuf};

    use pb_protocol::control::{
        Batch, ControlMsg, FileHeader, Offer, OfferKind, OfferReply, TransferDone,
    };

    use super::*;
    use crate::files::{receive_offer, wait_for_close, Received, DEFAULT_MAX_FILE};

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pb-xfer-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn pattern(n: usize) -> Vec<u8> {
        let mut x = 0x9e37_79b9u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    async fn paired() -> (Node, NodeEvents, Node, NodeEvents) {
        paired_as(1).await
    }

    /// Keys of its own for a test that makes several offers: the outgoing offer slots are counted per device.
    async fn paired_as(seed: u8) -> (Node, NodeEvents, Node, NodeEvents) {
        let (pc, mut pc_ev, _) = node(seed, "PC").await;
        let (phone, phone_ev, _) = node(seed + 1, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        (pc, pc_ev, phone, phone_ev)
    }

    /// Part 12, T1: a file waiting for its offer slot holds no session open on the receiver (it waited up to a
    /// minute inside one, with nothing said on it). Seeds of its own: the slots are counted per receiving device.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_send_waiting_for_an_offer_slot_opens_no_session() {
        let (pc, mut pc_ev, _) = node(241, "PC").await;
        let (phone, _phone_ev, _) = node(242, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let pcid = pc.peer_id();
        crate::quota::fill_outgoing(pcid);
        let cancel = crate::files::Cancel::new();
        let send = phone.send_file_with(
            &pcid,
            "waiting.bin",
            3,
            "",
            std::io::Cursor::new(vec![1u8, 2, 3]),
            TransferOpts::new(None, Some(cancel.clone())),
        );
        let watch = async {
            let session =
                tokio::time::timeout(Duration::from_millis(700), pc_ev.sessions.recv()).await;
            cancel.cancel();
            session.is_ok()
        };
        let (sent, opened) = tokio::join!(send, watch);
        assert!(
            !opened,
            "a session was opened before there was a slot to offer in"
        );
        assert!(matches!(sent, Err(Error::Cancelled)), "{sent:?}");
    }

    /// The phone's address changed and it reached the PC from the new one: the PC dials that one next.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_the_peer_opened_teaches_its_address() {
        let (pc, mut pc_ev, pc_store) = node(245, "PC").await;
        let (phone, _phone_ev, _) = node(246, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let mut stale = pc_store.lock().unwrap().get(&phone.peer_id()).unwrap();
        stale.addrs = vec!["192.0.2.7:47200".into()];
        pc_store.lock().unwrap().try_pin(stale).unwrap();
        let _s = phone.connect(&pc.peer_id()).await.unwrap();
        let _in = pc_ev.sessions.recv().await.unwrap();
        let saved = pc_store.lock().unwrap().get(&phone.peer_id()).unwrap();
        assert!(
            saved.addrs[0].ends_with(&format!(":{}", phone.port())),
            "{:?}",
            saved.addrs
        );
    }

    /// Part 12, T2: a dial that fails at once (nothing to dial, no network) means the device was not reached, like
    /// one that times out; it came back as a transport error, so a queued file failed instead of waiting.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dial_that_fails_at_once_reads_unreachable() {
        let (pc, _pc_ev, store) = node(243, "PC").await;
        let phone = pb_identity::Identity::from_seed([244; 32]).peer_id();
        store.lock().unwrap().pin(pb_identity::PairedPeer {
            id: phone,
            name: "Phone".into(),
            addrs: Vec::new(),
        });
        let got = pc.connect(&phone).await.map(|_| ());
        assert!(matches!(got, Err(Error::Unreachable)), "{got:?}");
    }

    fn in_batch(folder: &str, modified: i64) -> TransferOpts {
        TransferOpts {
            batch: Some(Batch {
                id: 77,
                index: 0,
                count: 1,
                total: 10,
                folder: folder.into(),
            }),
            modified,
            ..Default::default()
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_cannot_leave_the_save_folder() {
        let (pc, mut pc_ev, phone, _pev) = paired_as(151).await;
        let pcid = pc.peer_id();
        let dir = tmp("folders").join("save");
        std::fs::create_dir_all(&dir).unwrap();
        let data = pattern(10);
        let (a, b) = tokio::join!(
            phone.send_file_with(
                &pcid,
                "a.bin",
                10,
                "",
                &data[..],
                in_batch(r"..\..//./Holiday/C:/Day 1", 1_600_000_000),
            ),
            receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE)
        );
        a.unwrap();
        let Received::File { path, .. } = b.unwrap() else {
            panic!("not a file")
        };
        assert_eq!(
            path,
            dir.join("Holiday").join("C_").join("Day 1").join("a.bin")
        );
        let changed = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(
            changed,
            std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000),
            "the date is kept"
        );
        assert_eq!(
            std::fs::read_dir(dir.parent().unwrap()).unwrap().count(),
            1,
            "nothing beside the save folder"
        );
    }

    #[test]
    fn a_batch_path_is_at_most_eight_names() {
        use crate::files::batch_path;
        assert_eq!(batch_path(""), PathBuf::new());
        assert_eq!(batch_path("/.././.."), PathBuf::new());
        assert_eq!(batch_path(&"a/".repeat(20)).components().count(), 8);
    }

    /// Windows shows `name.{CLSID}` as a system folder and hides what is in it.
    #[test]
    fn a_folder_cannot_pose_as_a_system_folder() {
        use crate::files::batch_path;
        assert_eq!(
            batch_path("Photos.{20D04FE0-3AEA-1069-A2D8-08002B30309D}/a{b"),
            PathBuf::from("Photos._20D04FE0-3AEA-1069-A2D8-08002B30309D_").join("a_b")
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_link_in_the_way_is_not_followed() {
        let root = tmp("junction");
        let (save, outside) = (root.join("save"), root.join("outside"));
        std::fs::create_dir_all(&save).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(save.join("Holiday"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        // Also a plain file where a folder should be.
        std::fs::write(save.join("Trip"), b"x").unwrap();
        let a = crate::files::make_folder(&save, "Holiday/x").unwrap();
        assert_eq!(a, save.join("Holiday (2)").join("x"));
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        let b = crate::files::make_folder(&save, "Trip").unwrap();
        assert_eq!(b, save.join("Trip (2)"));
        assert_eq!(crate::files::make_folder(&save, "Trip").unwrap(), b);
        std::fs::remove_dir(save.join("Holiday")).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_saved_file_is_not_taken_again_under_the_same_yes() {
        use crate::quota::{Ask, Verdict};
        let (pc, mut pc_ev, phone, _pev) = paired_as(155).await;
        let pcid = pc.peer_id();
        let dir = tmp("batch-again");
        let data = pattern(10);
        let mut verdicts = Vec::new();
        for _ in 0..2 {
            let send = phone.send_file_with(&pcid, "a.bin", 10, "", &data[..], in_batch("", 0));
            let receive = async {
                let mut s = pc_ev.sessions.recv().await.unwrap();
                loop {
                    if let Some(ControlMsg::Offer(o)) = s.recv().await.unwrap() {
                        let permit = s.admit(&o, 1 << 40).unwrap();
                        verdicts.push(permit.verdict(&o.name));
                        s.answer_batch(77, true);
                        return receive_offer(&mut s, o, true, &dir, DEFAULT_MAX_FILE, None).await;
                    }
                }
            };
            let (a, b) = tokio::join!(send, receive);
            a.unwrap();
            b.unwrap();
        }
        assert_eq!(
            verdicts,
            [Verdict::Ask(Ask::Batch), Verdict::Ask(Ask::File)]
        );
    }

    /// C5: a full disk ends the send for good, and an older sender hears what it did before.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_full_disk_is_said_as_no_space() {
        let (pc, mut pc_ev, phone, _pev) = paired_as(157).await;
        let pcid = pc.peer_id();
        let data = pattern(100);
        for older in [false, true] {
            let send = phone.send_file(&pcid, "a.bin", 100, "", &data[..], None);
            let full = async {
                let mut inc = pc_ev.sessions.recv().await.unwrap();
                if older {
                    inc.remote_hello.capabilities.retain(|c| c != "batch");
                }
                loop {
                    if let Some(ControlMsg::Offer(o)) = inc.recv().await.unwrap() {
                        inc.send(ControlMsg::OfferReply(OfferReply {
                            id: o.id,
                            accept: true,
                            ..Default::default()
                        }))
                        .await
                        .unwrap();
                        let e = std::io::Error::from(std::io::ErrorKind::StorageFull);
                        let e = crate::files::fail_receive(&inc, crate::files::disk(e)).await;
                        assert!(matches!(e, Error::NoSpace), "{e:?}");
                        wait_for_close(&inc).await;
                        break;
                    }
                }
            };
            let (sent, ()) = tokio::join!(send, full);
            match sent {
                Err(Error::NoSpace) if !older => {}
                Err(Error::Io(_) | Error::Transport(_) | Error::Closed) if older => {}
                other => panic!("older: {older}: {other:?}"),
            }
        }
    }

    /// C6: a file waits out a Wi-Fi gap as long as the link itself does.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_survives_more_than_30_s_of_silence() {
        let (pc, mut pc_ev, phone, _pev) = paired_as(159).await;
        let dir = tmp("gap");
        let data = pattern(1000);
        let mut s = phone.connect(&pc.peer_id()).await.unwrap();
        let send = async {
            s.send(ControlMsg::Offer(Offer {
                id: 3,
                name: "a.bin".into(),
                size: 1000,
                ..Default::default()
            }))
            .await
            .unwrap();
            while !matches!(s.recv().await.unwrap(), Some(ControlMsg::OfferReply(_))) {}
            let mut out = s.conn.open_uni().await.unwrap();
            crate::write_frame(&mut out, &FileHeader { id: 3, offset: 0 })
                .await
                .unwrap();
            out.write_all(&data[..400]).await.unwrap();
            tokio::time::sleep(Duration::from_secs(33)).await;
            let _ = out.write_all(&data[400..]).await;
            let _ = out.finish();
            let _ = s
                .send(ControlMsg::TransferDone(TransferDone {
                    id: 3,
                    sha256: Sha256::digest(&data).to_vec(),
                }))
                .await;
            while let Ok(Some(_)) = s.recv().await {}
        };
        let (got, ()) = tokio::join!(receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE), send);
        assert!(matches!(got, Ok(Received::File { .. })), "{got:?}");
    }

    /// A whole batch that does not fit is refused at its first file, which alone would fit: the sender must not
    /// read that as the person saying no.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusal_for_space_reaches_the_sender_as_too_large() {
        let (pc, mut pc_ev, phone, _pev) = paired_as(167).await;
        let pcid = pc.peer_id();
        let dir = tmp("batch-full");
        let data = pattern(10);
        let receive = async {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            loop {
                if let Some(ControlMsg::Offer(o)) = s.recv().await.unwrap() {
                    let opts = TransferOpts {
                        no_space: true,
                        ..Default::default()
                    };
                    return crate::files::receive_offer_with(
                        &mut s,
                        o,
                        false,
                        &dir,
                        DEFAULT_MAX_FILE,
                        opts,
                    )
                    .await;
                }
            }
        };
        let (a, b) = tokio::join!(
            phone.send_file(&pcid, "a.bin", 10, "", &data[..], None),
            receive
        );
        assert!(matches!(a, Err(Error::TooLarge)), "{a:?}");
        assert!(matches!(b, Err(Error::Declined)), "{b:?}");
    }

    /// The last bytes are out and the link goes quiet for longer than the session watchdog: the sender still waits
    /// for "saved".
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sender_waits_out_a_gap_for_saved() {
        let (pc, mut pc_ev, phone, _pev) = paired_as(169).await;
        let pcid = pc.peer_id();
        let data = pattern(10);
        let receive = async {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            let offer = loop {
                if let Some(ControlMsg::Offer(o)) = s.recv().await.unwrap() {
                    break o;
                }
            };
            s.heartbeat.abort();
            s.send(ControlMsg::OfferReply(OfferReply {
                id: offer.id,
                accept: true,
                ..Default::default()
            }))
            .await
            .unwrap();
            let _stream = s.conn.accept_uni().await.unwrap();
            tokio::time::sleep(Duration::from_secs(20)).await;
            s.conn.close(200u32.into(), b"saved");
        };
        let (a, ()) = tokio::join!(
            phone.send_file(&pcid, "a.bin", 10, "", &data[..], None),
            receive
        );
        assert!(a.is_ok(), "{a:?}");
    }

    /// C6 for a file that cannot resume: a gap before its first byte, or between its last byte and the hash, is
    /// waited out too.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_without_resume_survives_gaps_around_its_bytes() {
        let (pc, mut pc_ev, phone, _pev) = paired_as(171).await;
        let dir = tmp("gaps");
        let data = pattern(1000);
        let mut s = phone.connect(&pc.peer_id()).await.unwrap();
        let send = async {
            s.send(ControlMsg::Offer(Offer {
                id: 4,
                name: "a.bin".into(),
                size: 1000,
                ..Default::default()
            }))
            .await
            .unwrap();
            while !matches!(s.recv().await.unwrap(), Some(ControlMsg::OfferReply(_))) {}
            s.heartbeat.abort();
            tokio::time::sleep(Duration::from_secs(33)).await;
            let mut out = s.conn.open_uni().await.unwrap();
            let _ = crate::write_frame(&mut out, &FileHeader { id: 4, offset: 0 }).await;
            let _ = out.write_all(&data).await;
            let _ = out.finish();
            tokio::time::sleep(Duration::from_secs(20)).await;
            let _ = s
                .send(ControlMsg::TransferDone(TransferDone {
                    id: 4,
                    sha256: Sha256::digest(&data).to_vec(),
                }))
                .await;
            while let Ok(Some(_)) = s.recv().await {}
        };
        let (got, ()) = tokio::join!(receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE), send);
        assert!(matches!(got, Ok(Received::File { .. })), "{got:?}");
    }

    /// Relay 0.2.0 says "transfer failed" for a disk error too: from a receiver without `batch` that stays final, or
    /// the whole file would be sent three more times.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_older_receivers_failure_is_not_sent_again() {
        let (pc, mut pc_ev, phone, _pev) = paired_as(175).await;
        let pcid = pc.peer_id();
        let data = pattern(100);
        for older in [true, false] {
            let mut s = phone.connect(&pcid).await.unwrap();
            if older {
                s.remote_hello.capabilities.retain(|c| c != "batch");
            }
            let opts = TransferOpts::default();
            let send = crate::files::send_on(
                &mut s,
                OfferKind::File,
                "a.bin",
                100,
                "",
                &data[..],
                &opts,
                None,
            );
            let fail = async {
                let mut inc = pc_ev.sessions.recv().await.unwrap();
                loop {
                    if let Some(ControlMsg::Offer(o)) = inc.recv().await.unwrap() {
                        inc.send(ControlMsg::OfferReply(OfferReply {
                            id: o.id,
                            accept: true,
                            ..Default::default()
                        }))
                        .await
                        .unwrap();
                        break;
                    }
                }
                while !matches!(inc.recv().await.unwrap(), Some(ControlMsg::TransferDone(_))) {}
                inc.conn.close(400u32.into(), b"transfer failed");
            };
            let (sent, ()) = tokio::join!(send, fail);
            match sent {
                Err(Error::Io(m)) if older => assert!(m.contains("could not save"), "{m}"),
                Err(Error::Closed) if !older => {}
                other => panic!("older: {older}: {other:?}"),
            }
        }
    }

    /// The one rule both places use: a 400 while the bytes still go out (a full disk on 0.2.0) and one after them.
    #[test]
    fn which_failures_are_final() {
        let new = pb_protocol::Hello::new("PC", pb_protocol::local_capabilities());
        let mut old = new.clone();
        old.capabilities.retain(|c| c != "batch");
        let close = |code: u32, reason: &'static str| iroh::endpoint::ApplicationClose {
            error_code: code.into(),
            reason: reason.as_bytes().into(),
        };
        let last = |c, h: &pb_protocol::Hello| crate::files::failed_for_good(&c, h);
        assert!(last(close(400, "not saved"), &new));
        assert!(last(close(400, "not saved"), &old));
        assert!(!last(close(400, "transfer failed"), &new));
        assert!(last(close(400, "transfer failed"), &old));
        assert!(!last(close(507, "no space"), &old));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_older_peer_gets_plain_offers() {
        let (pc, mut pc_ev, phone, _pev) = paired_as(153).await;
        for older in [true, false] {
            let mut s = phone.connect(&pc.peer_id()).await.unwrap();
            if older {
                s.remote_hello.capabilities.retain(|c| c != "batch");
            }
            let opts = in_batch("Holiday", 5);
            let data = pattern(3);
            let send = crate::files::send_on(
                &mut s,
                OfferKind::File,
                "a.bin",
                3,
                "",
                &data[..],
                &opts,
                None,
            );
            let read = async {
                let mut inc = pc_ev.sessions.recv().await.unwrap();
                loop {
                    if let Some(ControlMsg::Offer(o)) = inc.recv().await.unwrap() {
                        inc.send(ControlMsg::OfferReply(OfferReply {
                            id: o.id,
                            ..Default::default()
                        }))
                        .await
                        .unwrap();
                        wait_for_close(&inc).await;
                        return o;
                    }
                }
            };
            let (sent, offer) = tokio::join!(send, read);
            assert!(matches!(sent, Err(Error::Declined)), "{sent:?}");
            assert_eq!(offer.batch.is_none(), older, "older: {older}");
            assert_eq!(offer.modified, if older { 0 } else { 5 });
        }
    }

    /// Receiver side: take the next session, wait for its offer, handle it.
    async fn receive_one(
        ev: &mut NodeEvents,
        accept: bool,
        dir: &Path,
        max: u64,
    ) -> Result<Received, Error> {
        let mut s = ev.sessions.recv().await.unwrap();
        loop {
            match s.recv().await? {
                Some(ControlMsg::Offer(o)) => {
                    return receive_offer(&mut s, o, accept, dir, max, None).await
                }
                Some(_) => continue,
                None => return Err(Error::Closed),
            }
        }
    }

    fn no_partials(dir: &Path) -> bool {
        std::fs::read_dir(dir).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".partial-")
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn files_of_various_sizes_arrive_intact() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("sizes");
        for (name, size) in [
            ("empty.bin", 0usize),
            ("small.txt", 1024),
            ("big.bin", 64 << 20),
        ] {
            let data = pattern(size);
            let send = phone.send_file(
                &pcid,
                name,
                size as u64,
                "application/octet-stream",
                &data[..],
                None,
            );
            let (sent, got) =
                tokio::join!(send, receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE));
            sent.unwrap();
            match got.unwrap() {
                Received::File { path, size: n } => {
                    assert_eq!(n, size as u64);
                    assert_eq!(path, dir.join(name));
                    assert_eq!(std::fs::read(&path).unwrap(), data, "{name}");
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(no_partials(&dir));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_folder_that_cannot_be_made_is_told_to_the_sender() {
        // Seeds of its own: offer slots are counted per receiving device, for the whole test run.
        let (pc, mut pc_ev, _) = node(247, "PC").await;
        let (phone, _phone_ev, _) = node(248, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let pcid = pc.peer_id();
        let taken = tmp("nofolder").join("taken");
        std::fs::write(&taken, b"a file, where a folder would go").unwrap();
        let save = taken.join("save");
        let data = pattern(1024);
        let send = phone.send_file(&pcid, "a.bin", 1024, "", &data[..], None);
        let (sent, got) =
            tokio::join!(send, receive_one(&mut pc_ev, true, &save, DEFAULT_MAX_FILE));
        assert!(matches!(got, Err(Error::Io(_))), "{got:?}");
        assert!(
            matches!(&sent, Err(Error::Io(m)) if m == "the other device could not save the file"),
            "{sent:?}"
        );
    }

    /// A receiver that gives up mid-stream for another reason (a stall) is a lost link to the sender, which may try
    /// again, and not a file it could not save.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failure_that_is_not_the_disk_still_reads_as_a_lost_link() {
        let (pc, mut pc_ev, _) = node(249, "PC").await;
        let (phone, _phone_ev, _) = node(250, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let pcid = pc.peer_id();
        let data = pattern(32 << 20);
        let send = phone.send_file(&pcid, "a.bin", data.len() as u64, "", &data[..], None);
        let receive = async {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            let Some(ControlMsg::Offer(offer)) = s.recv().await.unwrap() else {
                panic!("no offer")
            };
            s.send(ControlMsg::OfferReply(OfferReply {
                id: offer.id,
                accept: true,
                ..Default::default()
            }))
            .await
            .unwrap();
            let _stream = s.conn.accept_uni().await.unwrap();
            s.conn.close(400u32.into(), b"transfer failed");
        };
        let (sent, ()) = tokio::join!(send, receive);
        assert!(matches!(sent, Err(Error::Transport(_))), "{sent:?}");
    }

    async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(20), f)
            .await
            .unwrap_or_else(|_| panic!("{what} hung"))
    }

    fn cancel_after(bytes: u64, c: &crate::files::Cancel) -> crate::files::Progress {
        let c = c.clone();
        Arc::new(move |done, _| {
            if done >= bytes {
                c.cancel();
            }
        })
    }

    fn dir_is_empty(dir: &Path) -> bool {
        std::fs::read_dir(dir).unwrap().next().is_none()
    }

    // ---- resumable transfers (M9.1) ----

    use crate::files::{receive_offer_with, unix_now, Resume, TransferOpts};
    use crate::partials::PartialStore;
    use sha2::{Digest, Sha256};

    const TOKEN: [u8; 16] = [9; 16];

    /// A source that reads `left` bytes of `data` and then fails, like a link that dropped.
    struct FailAfter {
        data: std::io::Cursor<Vec<u8>>,
        left: usize,
    }

    impl tokio::io::AsyncRead for FailAfter {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            if self.left == 0 {
                return std::task::Poll::Ready(Err(std::io::Error::other("link lost")));
            }
            let n = buf.remaining().min(self.left).min(64 * 1024);
            let pos = self.data.position() as usize;
            let chunk = self.data.get_ref()[pos..pos + n].to_vec();
            buf.put_slice(&chunk);
            self.data.set_position((pos + n) as u64);
            self.left -= n;
            std::task::Poll::Ready(Ok(()))
        }
    }

    fn resume_in(dir: &Path) -> Resume {
        Resume {
            store: Arc::new(std::sync::Mutex::new(
                PartialStore::open(dir, unix_now()).unwrap(),
            )),
            now: unix_now,
        }
    }

    async fn receive_with(
        pc_ev: &mut NodeEvents,
        dir: &Path,
        resume: Option<Resume>,
        progress: Option<crate::files::Progress>,
        cancel: Option<crate::files::Cancel>,
    ) -> Result<Received, Error> {
        let mut s = pc_ev.sessions.recv().await.unwrap();
        loop {
            match s.recv().await? {
                Some(ControlMsg::Offer(o)) => {
                    let mut opts = TransferOpts::new(progress, cancel);
                    if let Some(r) = resume {
                        opts = opts.with_resume(r);
                    }
                    return receive_offer_with(&mut s, o, true, dir, DEFAULT_MAX_FILE, opts).await;
                }
                Some(_) => continue,
                None => return Err(Error::Closed),
            }
        }
    }

    fn sha(data: &[u8]) -> [u8; 32] {
        Sha256::digest(data).into()
    }

    /// Sends `data` once with a link that drops after `cut` bytes; returns what the receiver kept.
    async fn first_attempt(
        phone: &Node,
        pcid: &PeerId,
        pc_ev: &mut NodeEvents,
        dir: &Path,
        resume: &Resume,
        data: &[u8],
        cut: usize,
    ) -> u64 {
        let owned = data.to_vec();
        let send = phone.send_file_resumable(
            pcid,
            "r.bin",
            data.len() as u64,
            "",
            move || {
                Ok(FailAfter {
                    data: std::io::Cursor::new(owned.clone()),
                    left: cut,
                })
            },
            TOKEN,
            TransferOpts::default(),
        );
        let recv = receive_with(pc_ev, dir, Some(resume.clone()), None, None);
        let (sent, got) = within("first attempt", async { tokio::join!(send, recv) }).await;
        assert!(sent.is_err(), "the link dropped: {sent:?}");
        assert!(
            matches!(
                got,
                Err(Error::Transport(_) | Error::Closed | Error::Timeout)
            ),
            "{got:?}"
        );
        let kept = resume
            .store
            .lock()
            .unwrap()
            .claim(phone.peer_id(), TOKEN, "r.bin", data.len() as u64)
            .map(|c| c.len)
            .expect("the partial is kept after a broken link");
        assert!(kept > 0 && kept < data.len() as u64, "kept {kept}");
        kept
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resume_with_matching_prefix_continues() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-ok");
        let parts = tmp("resume-ok-parts");
        let resume = resume_in(&parts);
        let data = pattern(4 << 20);
        let kept = first_attempt(&phone, &pcid, &mut pc_ev, &dir, &resume, &data, 2_500_000).await;

        let first_progress = Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
        let fp = first_progress.clone();
        let progress: crate::files::Progress =
            Arc::new(move |done, _| fp.lock().unwrap().push(done));
        let again = data.clone();
        let send = phone.send_file_resumable(
            &pcid,
            "r.bin",
            data.len() as u64,
            "",
            move || Ok(std::io::Cursor::new(again.clone())),
            TOKEN,
            TransferOpts::default(),
        );
        let recv = receive_with(&mut pc_ev, &dir, Some(resume.clone()), Some(progress), None);
        let (sent, got) = within("second attempt", async { tokio::join!(send, recv) }).await;
        assert_eq!(sent.unwrap(), sha(&data), "the hash covers the whole file");
        let Received::File { path, size } = got.unwrap() else {
            panic!("not a file")
        };
        assert_eq!(size, data.len() as u64);
        assert_eq!(std::fs::read(path).unwrap(), data);
        assert!(
            first_progress.lock().unwrap().iter().all(|d| *d > kept),
            "only the missing bytes were sent: kept {kept}, progress {:?}",
            first_progress.lock().unwrap()
        );
        assert!(
            resume
                .store
                .lock()
                .unwrap()
                .claim(phone.peer_id(), TOKEN, "r.bin", data.len() as u64)
                .is_none(),
            "a finished file leaves no partial"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resume_with_wrong_prefix_restarts_at_zero() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-bad");
        let parts = tmp("resume-bad-parts");
        let resume = resume_in(&parts);
        let a = pattern(4 << 20);
        first_attempt(&phone, &pcid, &mut pc_ev, &dir, &resume, &a, 2_500_000).await;

        // The file changed on the sender between the attempts (same name and size, other content).
        let b: Vec<u8> = a.iter().map(|x| x ^ 0xff).collect();
        let again = b.clone();
        let send = phone.send_file_resumable(
            &pcid,
            "r.bin",
            b.len() as u64,
            "",
            move || Ok(std::io::Cursor::new(again.clone())),
            TOKEN,
            TransferOpts::default(),
        );
        let recv = receive_with(&mut pc_ev, &dir, Some(resume), None, None);
        let (sent, got) = within("second attempt", async { tokio::join!(send, recv) }).await;
        assert_eq!(sent.unwrap(), sha(&b));
        let Received::File { path, .. } = got.unwrap() else {
            panic!("not a file")
        };
        assert_eq!(
            std::fs::read(path).unwrap(),
            b,
            "never a splice of old and new"
        );
    }

    /// One resumable send of `data` under TOKEN: what the sender and the receiver end with.
    async fn send_once(
        phone: &Node,
        pcid: &PeerId,
        pc_ev: &mut NodeEvents,
        dir: &Path,
        resume: &Resume,
        data: &[u8],
    ) -> Received {
        let owned = data.to_vec();
        let send = phone.send_file_resumable(
            pcid,
            "r.bin",
            data.len() as u64,
            "",
            move || Ok(std::io::Cursor::new(owned.clone())),
            TOKEN,
            TransferOpts::default(),
        );
        let recv = receive_with(pc_ev, dir, Some(resume.clone()), None, None);
        let (sent, got) = within("one send", async { tokio::join!(send, recv) }).await;
        assert_eq!(sent.unwrap(), sha(data), "the sender ends as sent");
        got.unwrap()
    }

    fn visible_files(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|f| !f.file_name().to_string_lossy().starts_with('.'))
            .count()
    }

    // A second send under the same token is what a sender does when "saved" never reached it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_retry_after_a_lost_done_answer_is_not_saved_twice() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-twice");
        let resume = resume_in(&tmp("resume-twice-parts"));
        let data = pattern(2 << 20);
        let Received::File { path, .. } =
            send_once(&phone, &pcid, &mut pc_ev, &dir, &resume, &data).await
        else {
            panic!("not a file")
        };
        let got = send_once(&phone, &pcid, &mut pc_ev, &dir, &resume, &data).await;
        assert!(matches!(got, Received::Again), "{got:?}");
        assert_eq!(visible_files(&dir), 1, "one file, not a copy");
        // The phone's app moves a received file away: the record, not the file, answers the retry.
        std::fs::remove_file(path).unwrap();
        let got = send_once(&phone, &pcid, &mut pc_ev, &dir, &resume, &data).await;
        assert!(matches!(got, Received::Again), "{got:?}");
        assert_eq!(visible_files(&dir), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_retry_with_other_content_is_saved_as_a_new_file() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-changed");
        let resume = resume_in(&tmp("resume-changed-parts"));
        let a = pattern(1 << 20);
        let b: Vec<u8> = a.iter().map(|x| x ^ 0xff).collect();
        send_once(&phone, &pcid, &mut pc_ev, &dir, &resume, &a).await;
        let Received::File { path, .. } =
            send_once(&phone, &pcid, &mut pc_ev, &dir, &resume, &b).await
        else {
            panic!("not a file")
        };
        assert_eq!(std::fs::read(path).unwrap(), b);
        assert_eq!(visible_files(&dir), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_retry_is_recognised_for_empty_files_and_files_too_big_to_keep() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-edges");
        let caps = crate::partials::Caps {
            per_peer: 1024,
            ..Default::default()
        };
        let resume = Resume {
            store: Arc::new(std::sync::Mutex::new(
                PartialStore::open_with(&tmp("resume-edges-parts"), unix_now(), caps).unwrap(),
            )),
            now: unix_now,
        };
        for data in [Vec::new(), pattern(64 * 1024)] {
            send_once(&phone, &pcid, &mut pc_ev, &dir, &resume, &data).await;
            let got = send_once(&phone, &pcid, &mut pc_ev, &dir, &resume, &data).await;
            assert!(
                matches!(got, Received::Again),
                "{} bytes: {got:?}",
                data.len()
            );
        }
        assert_eq!(visible_files(&dir), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_receiver_without_a_store_receives_the_whole_file() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-none");
        let data = pattern(2 << 20);
        let again = data.clone();
        let send = phone.send_file_resumable(
            &pcid,
            "r.bin",
            data.len() as u64,
            "",
            move || Ok(std::io::Cursor::new(again.clone())),
            TOKEN,
            TransferOpts::default(),
        );
        let recv = receive_with(&mut pc_ev, &dir, None, None, None);
        let (sent, got) = within("plain receive", async { tokio::join!(send, recv) }).await;
        assert_eq!(sent.unwrap(), sha(&data));
        let Received::File { path, .. } = got.unwrap() else {
            panic!("not a file")
        };
        assert_eq!(std::fs::read(path).unwrap(), data);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancelled_resumable_receive_deletes_its_partial() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-cancel");
        let parts = tmp("resume-cancel-parts");
        let resume = resume_in(&parts);
        let data = pattern(32 << 20);
        let cancel = crate::files::Cancel::new();
        let again = data.clone();
        let send = phone.send_file_resumable(
            &pcid,
            "r.bin",
            data.len() as u64,
            "",
            move || Ok(std::io::Cursor::new(again.clone())),
            TOKEN,
            TransferOpts::default(),
        );
        let recv = receive_with(
            &mut pc_ev,
            &dir,
            Some(resume.clone()),
            Some(cancel_after(1 << 20, &cancel)),
            Some(cancel.clone()),
        );
        let (sent, got) = within("cancelled receive", async { tokio::join!(send, recv) }).await;
        assert!(matches!(got, Err(Error::Cancelled)), "{got:?}");
        assert!(matches!(sent, Err(Error::PeerCancelled)), "{sent:?}");
        assert!(
            resume
                .store
                .lock()
                .unwrap()
                .claim(phone.peer_id(), TOKEN, "r.bin", data.len() as u64)
                .is_none(),
            "a cancel is final: nothing is kept"
        );
        assert!(
            std::fs::read_dir(&parts)
                .unwrap()
                .flatten()
                .all(|f| !f.file_name().to_string_lossy().ends_with(".part")),
            "no partial file is left"
        );
    }

    /// Part 10: Pause on the sender is not a cancel. The receiver keeps what it got, so Resume sends only the rest
    /// (before, a pause was a final cancel: the partial was deleted and the file restarted from byte 0).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_resumable_send_keeps_the_partial_and_resumes_from_it() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-pause");
        let parts = tmp("resume-pause-parts");
        let resume = resume_in(&parts);
        let data = pattern(32 << 20);
        let cancel = crate::files::Cancel::new();
        let pausing = cancel.clone();
        let pause_after: crate::files::Progress = Arc::new(move |done, _| {
            if done >= 1 << 20 {
                pausing.pause();
            }
        });
        let again = data.clone();
        let send = phone.send_file_resumable(
            &pcid,
            "p.bin",
            data.len() as u64,
            "",
            move || Ok(std::io::Cursor::new(again.clone())),
            TOKEN,
            TransferOpts::new(Some(pause_after), Some(cancel.clone())),
        );
        let recv = receive_with(&mut pc_ev, &dir, Some(resume.clone()), None, None);
        let (sent, got) = within("paused send", async { tokio::join!(send, recv) }).await;
        assert!(matches!(sent, Err(Error::Cancelled)), "{sent:?}");
        assert!(
            !matches!(got, Err(Error::PeerCancelled)),
            "a pause is not a cancel for the receiver: {got:?}"
        );
        let kept = resume
            .store
            .lock()
            .unwrap()
            .claim(phone.peer_id(), TOKEN, "p.bin", data.len() as u64)
            .map(|c| c.len)
            .expect("the partial is kept after a pause");
        assert!(kept > 0, "some of the file is kept");

        // Resume: only what is missing is sent, and the file arrives whole.
        let seen = Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
        let sp = seen.clone();
        let progress: crate::files::Progress =
            Arc::new(move |done, _| sp.lock().unwrap().push(done));
        let again = data.clone();
        let send = phone.send_file_resumable(
            &pcid,
            "p.bin",
            data.len() as u64,
            "",
            move || Ok(std::io::Cursor::new(again.clone())),
            TOKEN,
            TransferOpts::new(Some(progress), None),
        );
        let recv = receive_with(&mut pc_ev, &dir, Some(resume.clone()), None, None);
        let (sent, got) = within("resumed send", async { tokio::join!(send, recv) }).await;
        assert_eq!(sent.unwrap(), sha(&data));
        let Received::File { path, .. } = got.unwrap() else {
            panic!("not a file")
        };
        assert_eq!(std::fs::read(path).unwrap(), data);
        assert!(
            seen.lock().unwrap().iter().all(|d| *d > kept),
            "only the missing bytes were sent: kept {kept}, progress {:?}",
            seen.lock().unwrap().first()
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_resumable_send_cancelled_by_the_sender_leaves_no_partial_on_the_receiver() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("resume-scancel");
        let parts = tmp("resume-scancel-parts");
        let resume = resume_in(&parts);
        let data = pattern(32 << 20);
        let cancel = crate::files::Cancel::new();
        let again = data.clone();
        let send = phone.send_file_resumable(
            &pcid,
            "s.bin",
            data.len() as u64,
            "",
            move || Ok(std::io::Cursor::new(again.clone())),
            TOKEN,
            TransferOpts::new(Some(cancel_after(1 << 20, &cancel)), Some(cancel.clone())),
        );
        let recv = receive_with(&mut pc_ev, &dir, Some(resume.clone()), None, None);
        let (sent, got) = within("sender cancels", async { tokio::join!(send, recv) }).await;
        assert!(matches!(sent, Err(Error::Cancelled)), "{sent:?}");
        assert!(matches!(got, Err(Error::PeerCancelled)), "{got:?}");
        assert!(
            resume
                .store
                .lock()
                .unwrap()
                .claim(phone.peer_id(), TOKEN, "s.bin", data.len() as u64)
                .is_none(),
            "the sender cancelled for good: nothing is kept for a resume that will never come"
        );
        assert!(
            std::fs::read_dir(&parts)
                .unwrap()
                .flatten()
                .all(|f| !f.file_name().to_string_lossy().ends_with(".part")),
            "no partial file is left"
        );
    }

    #[tokio::test]
    async fn a_cancel_handle_wakes_waiters_and_is_sticky() {
        let c = crate::files::Cancel::new();
        assert!(!c.is_cancelled());
        let c2 = c.clone();
        let waiter = tokio::spawn(async move { c2.cancelled().await });
        tokio::task::yield_now().await;
        c.cancel();
        c.cancel();
        within("waiter", waiter).await.unwrap();
        // Already cancelled: resolves at once.
        within("again", c.cancelled()).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_sender_can_cancel_mid_send_and_nothing_is_left_behind() {
        use crate::files::TransferOpts;
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("cancel-send");
        let data = pattern(64 << 20);
        let cancel = crate::files::Cancel::new();
        let opts = TransferOpts::new(Some(cancel_after(1 << 20, &cancel)), Some(cancel.clone()));
        let send = phone.send_file_with(&pcid, "big.bin", data.len() as u64, "", &data[..], opts);
        let (sent, got) = within("cancelled send", async {
            tokio::join!(send, receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE))
        })
        .await;
        assert!(matches!(sent, Err(Error::Cancelled)), "{sent:?}");
        assert!(matches!(got, Err(Error::PeerCancelled)), "{got:?}");
        assert!(
            dir_is_empty(&dir),
            "{:?}",
            std::fs::read_dir(&dir).unwrap().count()
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_receiver_can_cancel_mid_receive_and_nothing_is_left_behind() {
        use crate::files::{receive_offer_with, TransferOpts};
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("cancel-recv");
        let data = pattern(64 << 20);
        let cancel = crate::files::Cancel::new();
        let send = phone.send_file(&pcid, "big.bin", data.len() as u64, "", &data[..], None);
        let recv = async {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            loop {
                match s.recv().await? {
                    Some(ControlMsg::Offer(o)) => {
                        let opts = TransferOpts::new(
                            Some(cancel_after(1 << 20, &cancel)),
                            Some(cancel.clone()),
                        );
                        return receive_offer_with(&mut s, o, true, &dir, DEFAULT_MAX_FILE, opts)
                            .await;
                    }
                    Some(_) => continue,
                    None => return Err(Error::Closed),
                }
            }
        };
        let (sent, got) = within("cancelled receive", async { tokio::join!(send, recv) }).await;
        assert!(matches!(got, Err(Error::Cancelled)), "{got:?}");
        assert!(matches!(sent, Err(Error::PeerCancelled)), "{sent:?}");
        assert!(dir_is_empty(&dir));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_sender_can_cancel_while_waiting_for_the_accept() {
        use crate::files::TransferOpts;
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("cancel-wait");
        let data = pattern(1 << 20);
        let cancel = crate::files::Cancel::new();
        let opts = TransferOpts::new(None, Some(cancel.clone()));
        let send = phone.send_file_with(&pcid, "w.bin", data.len() as u64, "", &data[..], opts);
        let recv = async {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            let offer = loop {
                match s.recv().await? {
                    Some(ControlMsg::Offer(o)) => break o,
                    Some(_) => continue,
                    None => return Err(Error::Closed),
                }
            };
            // The user has not answered yet; the sender gives up.
            cancel.cancel();
            // A late "Save" on a dead offer ends cleanly, never hangs.
            tokio::time::sleep(Duration::from_millis(300)).await;
            receive_offer(&mut s, offer, true, &dir, DEFAULT_MAX_FILE, None).await
        };
        let (sent, got) = within("cancel while waiting", async { tokio::join!(send, recv) }).await;
        assert!(matches!(sent, Err(Error::Cancelled)), "{sent:?}");
        assert!(got.is_err(), "{got:?}");
        assert!(dir_is_empty(&dir));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancel_before_the_send_starts_returns_at_once() {
        use crate::files::TransferOpts;
        let (pc, _pc_ev, phone, _pev) = paired().await;
        let cancel = crate::files::Cancel::new();
        cancel.cancel();
        let opts = TransferOpts::new(None, Some(cancel));
        let r = within(
            "pre-cancelled send",
            phone.send_file_with(&pc.peer_id(), "x.bin", 3, "", &b"abc"[..], opts),
        )
        .await;
        assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    }

    #[test]
    fn refusal_names_the_reason() {
        use crate::files::{refusal, Refusal};
        let d = std::env::temp_dir();
        assert_eq!(refusal(&d, 10, 5), Some(Refusal::OverCap));
        assert_eq!(refusal(&d, 10, 100), None);
        assert_eq!(refusal(&d, u64::MAX / 4, u64::MAX), Some(Refusal::NoSpace));
    }

    /// Throughput of the whole file path (read, hash, QUIC, hash, disk) on
    /// loopback. Run by hand: `cargo test -p pb-transport --release
    /// file_throughput -- --ignored --nocapture`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore]
    async fn file_throughput() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("throughput");
        let size = 512usize << 20;
        let data = pattern(size);
        for run in 0..3 {
            let t0 = std::time::Instant::now();
            let send = phone.send_file(&pcid, "t.bin", size as u64, "", &data[..], None);
            let (sent, got) =
                tokio::join!(send, receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE));
            sent.unwrap();
            let secs = t0.elapsed().as_secs_f64();
            if let Received::File { path, .. } = got.unwrap() {
                let _ = std::fs::remove_file(path);
            }
            println!("run {run}: {:.0} MB/s", size as f64 / 1048576.0 / secs);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn text_and_links_are_delivered_inline() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("text");
        let (a, b) = tokio::join!(
            phone.send_text(&pcid, "hello", false),
            receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE)
        );
        a.unwrap();
        assert_eq!(b.unwrap(), Received::Text("hello".into()));
        let (a, b) = tokio::join!(
            phone.send_text(&pcid, "https://example.com", true),
            receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE)
        );
        a.unwrap();
        assert_eq!(b.unwrap(), Received::Link("https://example.com".into()));
        // Finished transfers leave no connection open on either side.
        for _ in 0..50 {
            if pc.live_count() == 0 && phone.live_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!((pc.live_count(), phone.live_count()), (0, 0));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_clipboard_image_arrives_in_memory_and_leaves_no_file() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("clipimg");
        let png = pattern(300_000);
        let (a, b) = tokio::join!(
            phone.send_clipboard_image(&pcid, std::sync::Arc::<[u8]>::from(png.clone())),
            receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE)
        );
        a.unwrap();
        assert_eq!(b.unwrap(), Received::Image(png));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_clipboard_image_never_touches_the_save_folder() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        // A save folder that cannot be created or written at all.
        let blocker = tmp("clipimg-nofolder").join("not-a-folder");
        std::fs::write(&blocker, b"x").unwrap();
        let dir = blocker.join("Downloads");
        let png = pattern(300_000);
        let (a, b) = tokio::join!(
            phone.send_clipboard_image(&pcid, png.clone()),
            receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE)
        );
        a.unwrap();
        assert_eq!(b.unwrap(), Received::Image(png));
        assert_eq!(std::fs::read(&blocker).unwrap(), b"x");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_oversized_clipboard_image_is_refused_on_both_ends() {
        use pb_protocol::control::MAX_CLIPBOARD_IMAGE;
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("clipimg-big");
        // The sender will not even offer it.
        let big = vec![0u8; MAX_CLIPBOARD_IMAGE + 1];
        let a = phone.send_clipboard_image(&pcid, big).await;
        assert!(matches!(a, Err(Error::TooLarge)), "{a:?}");
        // A sender that offers it anyway is told "too large".
        let s = phone.connect(&pcid).await.unwrap();
        s.send(ControlMsg::Offer(Offer {
            id: 5,
            kind: OfferKind::ClipboardImage as i32,
            name: "clipboard.png".into(),
            size: MAX_CLIPBOARD_IMAGE as u64 + 1,
            mime: "image/png".into(),
            text: String::new(),
            ..Default::default()
        }))
        .await
        .unwrap();
        let got = receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE).await;
        assert!(matches!(got, Err(Error::TooLarge)), "{got:?}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    /// An offer whose kind this build does not know is refused, even when the person said yes beforehand (automatic
    /// accept): treating it as a plain file skipped the risky-type check and the quota on the PC (Part 12, S1).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_offer_of_an_unknown_kind_is_refused_and_nothing_is_saved() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("unknown-kind");
        let s = phone.connect(&pcid).await.unwrap();
        s.send(ControlMsg::Offer(Offer {
            id: 7,
            kind: 99,
            name: "setup.exe".into(),
            size: 10,
            mime: String::new(),
            text: String::new(),
            ..Default::default()
        }))
        .await
        .unwrap();
        let got = receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE).await;
        assert!(matches!(got, Err(Error::Protocol(_))), "{got:?}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn declined_and_oversized_offers_save_nothing() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("decline");
        let data = pattern(4096);
        let (a, b) = tokio::join!(
            phone.send_file(&pcid, "x.bin", 4096, "", &data[..], None),
            receive_one(&mut pc_ev, false, &dir, DEFAULT_MAX_FILE)
        );
        assert!(matches!(a, Err(Error::Declined)), "{a:?}");
        assert!(matches!(b, Err(Error::Declined)));
        let (a, b) = tokio::join!(
            phone.send_file(&pcid, "x.bin", 4096, "", &data[..], None),
            receive_one(&mut pc_ev, true, &dir, 1000)
        );
        // The sender learns why: too large, not a plain no.
        assert!(matches!(a, Err(Error::TooLarge)), "{a:?}");
        assert!(matches!(b, Err(Error::TooLarge)));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn hostile_names_stay_inside_the_folder() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("names");
        let data = pattern(10);
        let (a, b) = tokio::join!(
            phone.send_file(&pcid, r"..\..\..\Windows\evil.dll", 10, "", &data[..], None),
            receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE)
        );
        a.unwrap();
        match b.unwrap() {
            Received::File { path, .. } => assert_eq!(path, dir.join("evil.dll")),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_receiver_that_vanishes_before_saving_is_not_success() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let data = pattern(256 * 1024);
        // Receiver: accept, read every byte and TransferDone, then drop the
        // session without saving (as when the app is switched off).
        let rx = tokio::spawn(async move {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            let Ok(Some(ControlMsg::Offer(o))) = s.recv().await else {
                panic!("offer expected")
            };
            s.send(ControlMsg::OfferReply(OfferReply {
                id: o.id,
                accept: true,
                too_large: false,
                ..Default::default()
            }))
            .await
            .unwrap();
            let mut r = s.conn.accept_uni().await.unwrap();
            let mut sink = vec![0u8; 64 * 1024];
            while let Ok(Some(_)) = r.read(&mut sink).await {}
            while let Ok(Some(m)) = s.recv().await {
                if matches!(m, ControlMsg::TransferDone(_)) {
                    break;
                }
            }
            drop(s);
            drop(pc_ev);
            pc.shutdown().await;
        });
        let sent = phone
            .send_file(&pcid, "lost.bin", data.len() as u64, "", &data[..], None)
            .await;
        rx.await.unwrap();
        assert!(sent.is_err(), "nothing was saved, so no success: {sent:?}");
    }

    /// Hand-rolled sender that lies about the hash, or stops half way.
    async fn rogue_send(phone: &Node, pc: &PeerId, data: &[u8], wrong_hash: bool, stop_half: bool) {
        let mut s = phone.connect(pc).await.unwrap();
        s.send(ControlMsg::Offer(Offer {
            id: 7,
            kind: OfferKind::File as i32,
            name: "rogue.bin".into(),
            size: data.len() as u64,
            mime: String::new(),
            text: String::new(),
            ..Default::default()
        }))
        .await
        .unwrap();
        loop {
            if let Some(ControlMsg::OfferReply(_)) = s.recv().await.unwrap() {
                break;
            }
        }
        let mut out = s.conn.open_uni().await.unwrap();
        write_frame(
            &mut out,
            &FileHeader {
                id: 7,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let n = if stop_half {
            data.len() / 2
        } else {
            data.len()
        };
        out.write_all(&data[..n]).await.unwrap();
        if stop_half {
            s.conn.close(0u32.into(), b"gone");
            return;
        }
        out.finish().unwrap();
        let hash = if wrong_hash {
            vec![0u8; 32]
        } else {
            vec![1u8; 32]
        };
        s.send(ControlMsg::TransferDone(TransferDone {
            id: 7,
            sha256: hash,
        }))
        .await
        .unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(5), s.recv()).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn corrupted_or_interrupted_transfers_leave_no_file() {
        let (pc, mut pc_ev, phone, _pev) = paired().await;
        let pcid = pc.peer_id();
        let dir = tmp("rogue");
        let data = pattern(1 << 20);
        let (_, b) = tokio::join!(
            rogue_send(&phone, &pcid, &data, true, false),
            receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE)
        );
        assert!(matches!(b, Err(Error::HashMismatch)), "{b:?}");
        let (_, b) = tokio::join!(
            rogue_send(&phone, &pcid, &data, false, true),
            receive_one(&mut pc_ev, true, &dir, DEFAULT_MAX_FILE)
        );
        assert!(b.is_err(), "interrupted transfer must fail");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "no file and no partial left"
        );
    }
}

mod input {
    use pb_protocol::InputEvent;

    use super::*;
    use crate::input::receive_input;

    async fn paired() -> (Node, NodeEvents, Node, NodeEvents) {
        let (pc, mut pc_ev, _) = node(11, "PC").await;
        let (phone, phone_ev, _) = node(12, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        (pc, pc_ev, phone, phone_ev)
    }

    /// Receiver: take the next session, expect InputStart, collect events.
    async fn receive(ev: &mut NodeEvents, accept: bool) -> (Result<(), Error>, Vec<InputEvent>) {
        let mut s = ev.sessions.recv().await.unwrap();
        loop {
            match s.recv().await {
                Ok(Some(ControlMsg::InputStart(start))) => {
                    let mut got = Vec::new();
                    let r = receive_input(&mut s, start, accept, |e| got.push(e)).await;
                    return (r, got);
                }
                Ok(Some(_)) => continue,
                _ => return (Err(Error::Closed), Vec::new()),
            }
        }
    }

    /// A controller that vanished (asleep, out of range) left its held button down for up to a minute: only the
    /// input stream was read, and a silent one looks like an idle one.
    #[tokio::test(flavor = "multi_thread")]
    async fn input_ends_when_the_controller_goes_silent_and_not_while_it_is_only_idle() {
        use pb_protocol::{control::InputStart, InputDatagram};
        use std::time::Duration;
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            let Ok(Some(ControlMsg::InputStart(start))) = s.recv().await else {
                panic!("expected InputStart");
            };
            // Longer than one heartbeat, so an idle controller is not a silent one.
            s.set_watchdog(Duration::from_secs(7));
            receive_input(&mut s, start, true, |_| {}).await
        });
        let mut s = phone.connect(&pc.peer_id()).await.unwrap();
        s.send(ControlMsg::InputStart(InputStart { id: 3 }))
            .await
            .unwrap();
        assert!(crate::files::await_reply(&mut s, 3).await.unwrap());
        let mut out = s.conn.open_uni().await.unwrap();
        let down = InputEvent::MouseButton {
            button: 0,
            pressed: true,
        };
        out.write_all(
            &InputDatagram {
                seq: 1,
                event: down,
            }
            .encode(),
        )
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert!(!rx.is_finished(), "idle with heartbeats: still on");
        s.heartbeat.abort();
        let r = tokio::time::timeout(Duration::from_secs(12), rx)
            .await
            .expect("ends at the watchdog, not at QUIC's idle timeout")
            .unwrap();
        assert!(matches!(r, Err(Error::Timeout)), "{r:?}");
    }

    /// The other way round: the controlled device vanishes and this one kept saying it was controlling it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sender_closes_when_the_controlled_device_goes_silent() {
        use pb_protocol::control::OfferReply;
        use std::time::Duration;
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            let Ok(Some(ControlMsg::InputStart(start))) = s.recv().await else {
                panic!("expected InputStart");
            };
            s.send(ControlMsg::OfferReply(OfferReply {
                id: start.id,
                accept: true,
                ..Default::default()
            }))
            .await
            .unwrap();
            s.heartbeat.abort();
            // Held open, saying nothing.
            let _stream = s.conn.accept_uni().await;
            std::future::pending::<()>().await;
        });
        let sender = phone.open_input(&pc.peer_id()).await.unwrap();
        tokio::time::timeout(Duration::from_secs(22), async {
            while sender.is_open() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("the sender closes at the watchdog");
        rx.abort();
    }

    /// The touchpad screen keeps its sender until the app frees it: a stopped
    /// node must still let go of its port, or the next start fails.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_touchpad_sender_still_held_does_not_hold_the_port_for_the_next_start() {
        let (pc, mut pc_ev, phone, phone_ev) = paired().await;
        let port = phone.port();
        let pc_task = tokio::spawn(async move { receive(&mut pc_ev, true).await });
        let sender = phone.open_input(&pc.peer_id()).await.unwrap();
        phone.shutdown().await;
        drop((phone, phone_ev));
        assert!(
            port_comes_free(port).await,
            "the touchpad session still holds the port"
        );
        drop(sender);
        let _ = pc_task.await;
    }

    #[tokio::test]
    async fn events_arrive_in_order_and_moves_merge() {
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move { receive(&mut pc_ev, true).await });
        let input = phone.open_input(&pc.peer_id()).await.unwrap();
        for _ in 0..100 {
            input.send(InputEvent::MouseMove { dx: 1, dy: -2 });
        }
        input.send(InputEvent::MouseButton {
            button: 0,
            pressed: true,
        });
        input.send(InputEvent::MouseButton {
            button: 0,
            pressed: false,
        });
        for u in "hé😀".encode_utf16() {
            input.send(InputEvent::Char { unit: u });
        }
        input.stop();
        let (r, got) = rx.await.unwrap();
        r.unwrap();
        let (mut x, mut y) = (0i32, 0i32);
        let mut rest = Vec::new();
        for e in got {
            match e {
                InputEvent::MouseMove { dx, dy } => {
                    assert!(rest.is_empty(), "moves come before the click");
                    x += i32::from(dx);
                    y += i32::from(dy);
                }
                other => rest.push(other),
            }
        }
        assert_eq!((x, y), (100, -200), "no motion lost by merging");
        let typed: Vec<u16> = rest
            .iter()
            .filter_map(|e| match e {
                InputEvent::Char { unit } => Some(*unit),
                _ => None,
            })
            .collect();
        assert_eq!(String::from_utf16(&typed).unwrap(), "hé😀");
        assert_eq!(
            &rest[..2],
            &[
                InputEvent::MouseButton {
                    button: 0,
                    pressed: true
                },
                InputEvent::MouseButton {
                    button: 0,
                    pressed: false
                }
            ]
        );
    }

    #[tokio::test]
    async fn the_receiver_can_end_a_running_control_session() {
        let (pc, mut pc_ev, phone, _) = paired().await;
        let (closer_tx, closer_rx) = tokio::sync::oneshot::channel();
        let rx = tokio::spawn(async move {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            loop {
                if let Ok(Some(ControlMsg::InputStart(start))) = s.recv().await {
                    let _ = closer_tx.send(s.closer());
                    let mut got = 0usize;
                    let r = receive_input(&mut s, start, true, |_| got += 1).await;
                    return (r, got);
                }
            }
        });
        let input = phone.open_input(&pc.peer_id()).await.unwrap();
        input.send(InputEvent::MouseMove { dx: 3, dy: 4 });
        tokio::time::sleep(Duration::from_millis(300)).await;
        // The user turns control off on the receiving device.
        closer_rx.await.unwrap().close(b"stopped");
        let (r, got) = tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .expect("receiver loop ends")
            .unwrap();
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(got, 1);
        // The controller notices within a moment.
        let mut closed = false;
        for _ in 0..50 {
            if !input.is_open() {
                closed = true;
                break;
            }
            input.send(InputEvent::MouseMove { dx: 1, dy: 0 });
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(closed, "the controller sees the session end");
    }

    #[tokio::test]
    async fn on_asked_runs_once_the_request_reached_the_peer() {
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move { receive(&mut pc_ev, false).await });
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let a = asked.clone();
        let r = phone
            .open_input_with(&pc.peer_id(), move || {
                a.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
            .await;
        assert!(matches!(r, Err(Error::Declined)));
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        let _ = rx.await;
    }

    #[tokio::test]
    async fn declined_input_reports_declined() {
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move { receive(&mut pc_ev, false).await });
        let r = phone.open_input(&pc.peer_id()).await;
        assert!(matches!(r, Err(Error::Declined)));
        assert!(matches!(rx.await.unwrap().0, Err(Error::Declined)));
    }

    #[tokio::test]
    async fn stop_drops_a_queued_paste() {
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move { receive(&mut pc_ev, true).await });
        let input = phone.open_input(&pc.peer_id()).await.unwrap();
        for u in "x".repeat(4096).encode_utf16() {
            input.send(InputEvent::Char { unit: u });
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        input.cancel();
        let (_, got) = tokio::time::timeout(Duration::from_secs(10), rx)
            .await
            .expect("the session ends soon after stop")
            .unwrap();
        assert!(
            got.len() < 300,
            "queued keys must not keep typing after stop: {}",
            got.len()
        );
    }

    #[tokio::test]
    async fn a_long_paste_is_paced_and_arrives_whole() {
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move { receive(&mut pc_ev, true).await });
        let input = phone.open_input(&pc.peer_id()).await.unwrap();
        // Over the receiver's 400 events/s budget if sent at once.
        let text = "paste ".repeat(100);
        for u in text.encode_utf16() {
            input.send(InputEvent::Char { unit: u });
        }
        input.stop();
        let (r, got) = rx.await.unwrap();
        r.unwrap();
        let typed: Vec<u16> = got
            .iter()
            .filter_map(|e| match e {
                InputEvent::Char { unit } => Some(*unit),
                _ => None,
            })
            .collect();
        assert_eq!(String::from_utf16(&typed).unwrap(), text);
    }

    #[tokio::test]
    async fn touch_moves_merge_but_down_and_up_keep_order() {
        use pb_protocol::TouchPhase::*;
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move { receive(&mut pc_ev, true).await });
        let input = phone.open_input(&pc.peer_id()).await.unwrap();
        input.send(InputEvent::Touch {
            phase: Down,
            x: 10,
            y: 10,
        });
        for i in 0..50u16 {
            input.send(InputEvent::Touch {
                phase: Move,
                x: 100 + i,
                y: 200,
            });
        }
        input.send(InputEvent::Touch {
            phase: Up,
            x: 149,
            y: 200,
        });
        input.stop();
        let (r, got) = rx.await.unwrap();
        assert!(r.is_ok());
        assert_eq!(
            got.first(),
            Some(&InputEvent::Touch {
                phase: Down,
                x: 10,
                y: 10
            })
        );
        assert_eq!(
            got.last(),
            Some(&InputEvent::Touch {
                phase: Up,
                x: 149,
                y: 200
            })
        );
        let moves: Vec<_> = got
            .iter()
            .filter(|e| matches!(e, InputEvent::Touch { phase: Move, .. }))
            .collect();
        assert!(
            !moves.is_empty() && moves.len() <= 10,
            "{} moves",
            moves.len()
        );
        assert_eq!(
            moves.last(),
            Some(&&InputEvent::Touch {
                phase: Move,
                x: 149,
                y: 200
            })
        );
    }

    #[tokio::test]
    async fn touch_flood_is_limited_like_mouse_moves() {
        use pb_protocol::{control::InputStart, InputDatagram, TouchPhase::Move};
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move { receive(&mut pc_ev, true).await });
        let mut s = phone.connect(&pc.peer_id()).await.unwrap();
        s.send(ControlMsg::InputStart(InputStart { id: 8 }))
            .await
            .unwrap();
        assert!(crate::files::await_reply(&mut s, 8).await.unwrap());
        let mut out = s.conn.open_uni().await.unwrap();
        let mut buf = Vec::new();
        for i in 0..3000u16 {
            let event = InputEvent::Touch {
                phase: Move,
                x: i,
                y: i,
            };
            buf.extend_from_slice(&InputDatagram { seq: i, event }.encode());
        }
        let _ = out.write_all(&buf).await;
        let _ = out.finish();
        let (r, got) = rx.await.unwrap();
        assert!(r.is_ok(), "moves over the budget are dropped, not fatal");
        assert!(got.len() <= 2000, "got {}", got.len());
    }

    #[tokio::test]
    async fn click_floods_end_the_session_and_excess_moves_are_dropped() {
        use pb_protocol::{control::InputStart, InputDatagram};
        let (pc, mut pc_ev, phone, _) = paired().await;
        let rx = tokio::spawn(async move { receive(&mut pc_ev, true).await });
        // A rogue controller that ignores pacing: raw records, all at once.
        let mut s = phone.connect(&pc.peer_id()).await.unwrap();
        s.send(ControlMsg::InputStart(InputStart { id: 7 }))
            .await
            .unwrap();
        assert!(crate::files::await_reply(&mut s, 7).await.unwrap());
        let mut out = s.conn.open_uni().await.unwrap();
        let mut buf = Vec::new();
        for i in 0..2000u16 {
            let event = InputEvent::MouseButton {
                button: 0,
                pressed: i % 2 == 0,
            };
            buf.extend_from_slice(&InputDatagram { seq: i, event }.encode());
        }
        let _ = out.write_all(&buf).await;
        let (r, got) = rx.await.unwrap();
        assert!(r.is_err(), "flood must end the session");
        assert!(
            got.len() <= 1000,
            "at most the budget is injected, got {}",
            got.len()
        );
    }
}

mod rediscovery {
    use std::net::SocketAddr;

    use super::*;

    #[tokio::test]
    async fn a_probe_from_a_paired_peer_updates_its_address_and_gets_an_answer() {
        // Node A answers probes on a free port; B is paired with A.
        let probe_port = {
            let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            s.local_addr().unwrap().port()
        };
        let id_a = Identity::from_seed([31; 32]);
        let store_a: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        let (a, mut a_ev) = Node::bind(
            &id_a,
            store_a.clone(),
            NodeConfig {
                device_name: "PC".into(),
                port: None,
                discovery_port: Some(probe_port),
                tuning: Default::default(),
            },
        )
        .await
        .unwrap();
        let (b, _b_ev, _) = node(32, "Phone").await;
        let (h, j, _, _) = pair(&a, &mut a_ev, &b, true, true).await;
        assert!(h.is_ok() && j.is_ok());

        // B "moved": pretend it now lives at 127.0.0.1:<moved_port>.
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let moved_port: u16 = 40555;
        let mut probe = Vec::from(*b"PBD1");
        probe.push(1);
        probe.extend_from_slice(&moved_port.to_le_bytes());
        probe.extend_from_slice(&crate::discovery::test_tag(&b.peer_id()));
        sock.send_to(&probe, ("127.0.0.1", probe_port))
            .await
            .unwrap();

        let mut buf = [0u8; 64];
        let (n, _) = tokio::time::timeout(Duration::from_secs(3), sock.recv_from(&mut buf))
            .await
            .expect("answer")
            .unwrap();
        assert_eq!(n, 23);
        assert_eq!(&buf[..5], b"PBD1");
        // Learned as an unverified candidate; the saved addresses are untouched.
        assert_eq!(
            a.candidates(&b.peer_id()).first().copied(),
            Some(SocketAddr::from(([127, 0, 0, 1], moved_port)))
        );
        let saved = store_a.lock().unwrap().get(&b.peer_id()).unwrap().addrs;
        assert!(!saved.contains(&format!("127.0.0.1:{moved_port}")));

        // A probe tagged with an unpaired id is ignored (no answer).
        let mut stranger = probe.clone();
        stranger[7..].copy_from_slice(&[0xAB; 16]);
        sock.send_to(&stranger, ("127.0.0.1", probe_port))
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(500), sock.recv_from(&mut buf))
                .await
                .is_err()
        );

        // B's saved address is stale; two candidates are known, one real and
        // one forged. Connecting saves only the one the connection uses.
        let mut peer_b = store_a.lock().unwrap().get(&b.peer_id()).unwrap();
        peer_b.addrs = vec!["127.0.0.1:1".into()];
        store_a.lock().unwrap().pin(peer_b);
        let real = SocketAddr::from(([127, 0, 0, 1], b.port()));
        let forged = SocketAddr::from(([127, 0, 0, 1], 40556));
        for port in [real.port(), forged.port()] {
            let mut p = probe.clone();
            p[5..7].copy_from_slice(&port.to_le_bytes());
            sock.send_to(&p, ("127.0.0.1", probe_port)).await.unwrap();
            let _ = tokio::time::timeout(Duration::from_secs(3), sock.recv_from(&mut buf)).await;
        }
        assert!(a.candidates(&b.peer_id()).contains(&forged));
        let s = a
            .connect(&b.peer_id())
            .await
            .expect("connects via the candidate");
        let used = crate::used_addr(&s.conn).expect("a direct path");
        drop(s);
        let saved = store_a.lock().unwrap().get(&b.peer_id()).unwrap().addrs;
        assert_eq!(saved.first(), Some(&used.to_string()), "{saved:?}");
        assert!(!saved.contains(&forged.to_string()), "{saved:?}");
        assert!(
            a.candidates(&b.peer_id()).is_empty(),
            "candidates are spent"
        );
    }
}

mod discovery2_wire {
    use std::time::Duration;

    use super::*;
    use crate::discovery2::{self as d2, ANSWER2};

    /// Node A answers probes on a free port; B is paired with A, both marked as speaking PBD2, and a raw socket
    /// plays B with the pair's key.
    struct Rig {
        a: Node,
        _a_ev: NodeEvents,
        b: Node,
        probe_port: u16,
        key: pb_identity::DiscoveryKey,
        sock: tokio::net::UdpSocket,
    }

    async fn rig(seed_a: u8, seed_b: u8) -> Rig {
        let probe_port = {
            let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            s.local_addr().unwrap().port()
        };
        let id_a = Identity::from_seed([seed_a; 32]);
        let id_b = Identity::from_seed([seed_b; 32]);
        let store_a: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        let (a, mut a_ev) = Node::bind(
            &id_a,
            store_a,
            NodeConfig {
                device_name: "PC".into(),
                port: None,
                discovery_port: Some(probe_port),
                tuning: Default::default(),
            },
        )
        .await
        .unwrap();
        let (b, _b_ev, _) = node(seed_b, "Phone").await;
        let (h, j, _, _) = pair(&a, &mut a_ev, &b, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        a.test_mark_discovery2(b.peer_id());
        let key = id_b.discovery_key(&id_a.peer_id()).unwrap();
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        Rig {
            a,
            _a_ev: a_ev,
            b,
            probe_port,
            key,
            sock,
        }
    }

    impl Rig {
        async fn send(&self, pkt: &[u8]) {
            self.sock
                .send_to(pkt, ("127.0.0.1", self.probe_port))
                .await
                .unwrap();
        }

        async fn answer(&self, wait: Duration) -> Option<Vec<u8>> {
            let mut buf = [0u8; 256];
            let (n, _) = tokio::time::timeout(wait, self.sock.recv_from(&mut buf))
                .await
                .ok()?
                .ok()?;
            Some(buf[..n].to_vec())
        }
    }

    fn windows() -> [u64; 3] {
        let w = crate::discovery::test_window();
        [w - 1, w, w + 1]
    }

    /// A dialler that looks for its peers, paired with `n` of them and started again, so iroh knows none of their
    /// addresses; every saved address is one where nothing answers.
    async fn moved(seed: u8, n: u8) -> (Node, Vec<Node>, std::net::UdpSocket) {
        let free = || {
            std::net::UdpSocket::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port()
        };
        let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        let config = |port| NodeConfig {
            device_name: "Phone".into(),
            port: None,
            discovery_port: Some(port),
            tuning: Default::default(),
        };
        let identity = Identity::from_seed([seed; 32]);
        let (first, mut first_ev) = Node::bind(&identity, store.clone(), config(free()))
            .await
            .unwrap();
        let mut pcs = Vec::new();
        for i in 1..=n {
            let (pc, mut pc_ev, _) = node(seed + i, "PC").await;
            let (h, j, _, _) = pair(&first, &mut first_ev, &pc, true, true).await;
            assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
            tokio::spawn(async move {
                while let Some(mut s) = pc_ev.sessions.recv().await {
                    tokio::spawn(async move { while let Ok(Some(_)) = s.recv().await {} });
                }
            });
            pcs.push(pc);
        }
        first.shutdown().await;
        drop((first, first_ev));
        let nowhere = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        for pc in &pcs {
            let mut p = lock(&store).get(&pc.peer_id()).unwrap();
            p.addrs = vec![nowhere.local_addr().unwrap().to_string()];
            lock(&store).pin(p);
        }
        let (again, _) = Node::bind(&identity, store, config(free())).await.unwrap();
        (again, pcs, nowhere)
    }

    /// The PC got a new address (a new lease, another access point): half a second into dialling the old one it is
    /// looked for too, and the new one is dialled long before the old one is given up on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_moved_peer_is_dialled_while_the_old_address_is_still_being_tried() {
        let (phone, pcs, _nowhere) = moved(120, 1).await;
        let id = pcs[0].peer_id();
        let dialler = phone.clone();
        let dial = tokio::spawn(async move { dialler.connect(&id).await.map(|_| ()) });
        tokio::time::sleep(Duration::from_millis(900)).await;
        // What the probe's answer would teach.
        phone.test_add_candidate(id, SocketAddr::from(([127, 0, 0, 1], pcs[0].port())));
        let got = tokio::time::timeout(Duration::from_secs(8), dial).await;
        assert!(matches!(got, Ok(Ok(Ok(())))), "{got:?}");
    }

    /// Looking for one PC must not stop another from being looked for.
    #[tokio::test(flavor = "multi_thread")]
    async fn looking_for_one_peer_does_not_stop_looking_for_another() {
        let (phone, pcs, _nowhere) = moved(130, 2).await;
        let (first, second) = (pcs[0].peer_id(), pcs[1].peer_id());
        let dialler = phone.clone();
        let _first = tokio::spawn(async move { dialler.connect(&first).await.map(|_| ()) });
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let dialler = phone.clone();
        let dial = tokio::spawn(async move { dialler.connect(&second).await.map(|_| ()) });
        tokio::time::sleep(Duration::from_millis(900)).await;
        phone.test_add_candidate(second, SocketAddr::from(([127, 0, 0, 1], pcs[1].port())));
        let got = tokio::time::timeout(Duration::from_secs(8), dial).await;
        assert!(matches!(got, Ok(Ok(Ok(())))), "{got:?}");
    }

    #[tokio::test]
    async fn a_pbd2_probe_gets_a_maced_answer_and_teaches_nothing() {
        let r = rig(41, 42).await;
        let nonce = [3u8; 16];
        let probe = d2::build_probe(&r.key, 40555, nonce, crate::discovery::test_window());
        r.send(&probe).await;
        let got = r.answer(Duration::from_secs(3)).await.expect("an answer");
        let p = d2::parse2(&got).expect("a PBD2 answer");
        assert_eq!(p.kind, ANSWER2);
        assert_eq!(p.probe_nonce, Some(nonce), "it answers this probe");
        let ring = vec![(r.b.peer_id(), &r.key)];
        assert_eq!(
            d2::authenticate(&ring, &windows(), &p),
            Some(r.b.peer_id()),
            "the answer carries the pair's mac"
        );
        // The probe's source address is not authenticated, so it is not learned.
        assert!(r.a.candidates(&r.b.peer_id()).is_empty());
    }

    /// Review a1: a packet carrying one of this node's own nonces is its own packet come back (a reflector, a
    /// looped-back interface): the pair's mac verifies, but it says nothing about the peer.
    #[tokio::test]
    async fn a_probe_carrying_one_of_this_nodes_own_nonces_is_ignored() {
        let r = rig(47, 48).await;
        let nonce = [5u8; 16];
        r.a.test_note_sent_nonce(nonce);
        let mut contact = r.a.subscribe_contact();
        let probe = d2::build_probe(&r.key, 40555, nonce, crate::discovery::test_window());
        r.send(&probe).await;
        assert!(
            r.answer(Duration::from_millis(800)).await.is_none(),
            "its own probe was answered"
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(100), contact.recv())
                .await
                .is_err(),
            "its own probe was heard as the peer"
        );
    }

    #[tokio::test]
    async fn a_replayed_pbd2_probe_gets_no_second_answer() {
        let r = rig(43, 44).await;
        let probe = d2::build_probe(&r.key, 40555, [4u8; 16], crate::discovery::test_window());
        r.send(&probe).await;
        assert!(
            r.answer(Duration::from_secs(3)).await.is_some(),
            "the first is answered"
        );
        // Past the one-answer-a-second limit, so only the replay check can refuse it.
        tokio::time::sleep(Duration::from_millis(1200)).await;
        r.send(&probe).await;
        assert!(
            r.answer(Duration::from_millis(800)).await.is_none(),
            "a replayed probe is ignored"
        );
    }

    #[tokio::test]
    async fn a_pbd2_probe_with_the_wrong_key_gets_no_answer() {
        let r = rig(45, 46).await;
        let stranger = Identity::from_seed([99; 32]);
        let id_a = Identity::from_seed([45; 32]);
        let wrong = stranger.discovery_key(&id_a.peer_id()).unwrap();
        r.send(&d2::build_probe(
            &wrong,
            40555,
            [5u8; 16],
            crate::discovery::test_window(),
        ))
        .await;
        assert!(r.answer(Duration::from_millis(800)).await.is_none());
        // A dummy probe (random mac) is ignored too.
        r.send(&d2::build_dummy_probe(40555, [6u8; 16], [7u8; 16]))
            .await;
        assert!(r.answer(Duration::from_millis(800)).await.is_none());
    }

    #[tokio::test]
    async fn an_authentic_answer_adds_only_its_maced_addresses_as_candidates() {
        let r = rig(47, 48).await;
        let good: SocketAddr = "127.0.0.1:40777".parse().unwrap();
        let w = crate::discovery::test_window();
        // An attacker rewrites an address in a real answer; the mac no longer fits.
        let mut tampered = d2::build_answer(&r.key, 47100, [1u8; 16], [2u8; 16], &[good], w);
        let at = tampered.len() - 16 - 1;
        tampered[at] ^= 0x01;
        r.send(&tampered).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            r.a.candidates(&r.b.peer_id()).is_empty(),
            "a tampered address is never a candidate"
        );
        // The real one is.
        r.send(&d2::build_answer(
            &r.key,
            47100,
            [1u8; 16],
            [3u8; 16],
            &[good],
            w,
        ))
        .await;
        for _ in 0..30 {
            if r.a.candidates(&r.b.peer_id()).contains(&good) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(r.a.candidates(&r.b.peer_id()).contains(&good));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_marks_a_pbd2_peer_and_a_0_2_0_peer_stays_unmarked() {
        // Two current builds: each sees discovery2 in the other's Hello and marks it.
        let (pc, mut pc_ev, _) = node(61, "PC").await;
        let (phone, _pev, _) = node(62, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        assert!(
            !pc.test_is_marked(&phone.peer_id()),
            "pairing alone marks nothing"
        );
        let s = phone.connect(&pc.peer_id()).await.unwrap();
        let _inc = pc_ev.sessions.recv().await.unwrap();
        assert!(
            pc.test_is_marked(&phone.peer_id()),
            "the PC saw discovery2 in the phone's Hello"
        );
        assert!(
            phone.test_is_marked(&pc.peer_id()),
            "and the phone in the PC's"
        );
        drop(s);

        // A 0.2.0 phone's Hello does not list it: it stays unmarked, so PBD1 still finds it.
        let (pc2, mut pc2_ev, _) = node(63, "PC").await;
        let (old, _oev, _) = node(64, "Old").await;
        let (h, j, _, _) = pair(&pc2, &mut pc2_ev, &old, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let conn = old
            .dial(pc2.peer_id(), &loopback(&pc2), SESSION_ALPN)
            .await
            .unwrap();
        let (mut send, _recv) = conn.open_bi().await.unwrap();
        let old_hello = Hello {
            protocol_version: 0,
            device_name: "Old".into(),
            capabilities: vec!["clipboard".into(), pb_protocol::CAP_AUDIO.into()],
            min_compatible: 0,
            app_version: String::new(),
            unix_time: 0,
        };
        write_frame(&mut send, &Control::from(ControlMsg::Hello(old_hello)))
            .await
            .unwrap();
        let _inc = tokio::time::timeout(Duration::from_secs(5), pc2_ev.sessions.recv())
            .await
            .expect("the PC accepts the 0.2.0 phone")
            .unwrap();
        assert!(
            !pc2.test_is_marked(&old.peer_id()),
            "a 0.2.0 Hello does not list discovery2"
        );
    }

    #[tokio::test]
    async fn after_discovery2_a_pbd1_probe_from_that_peer_is_ignored() {
        let r = rig(49, 50).await;
        let mut pbd1 = Vec::from(*b"PBD1");
        pbd1.push(1);
        pbd1.extend_from_slice(&40555u16.to_le_bytes());
        pbd1.extend_from_slice(&crate::discovery::test_tag(&r.b.peer_id()));
        r.send(&pbd1).await;
        assert!(
            r.answer(Duration::from_millis(800)).await.is_none(),
            "PBD1 is not answered"
        );
        assert!(
            r.a.candidates(&r.b.peer_id()).is_empty(),
            "and teaches nothing"
        );
    }
}

mod notify {
    use std::time::Duration;

    use pb_protocol::control::{
        Notification, NotifyAction, NotifyActionKind, NotifyActionResult, MAX_NOTIFY_LINES,
        MAX_NOTIFY_TEXT,
    };

    use super::*;
    use crate::notify::NotifyOutbox;

    const LINGER: Duration = Duration::from_millis(300);

    async fn paired() -> (Node, NodeEvents, SharedStore, Node, NodeEvents, SharedStore) {
        let (pc, mut pc_ev, pc_store) = node(21, "PC").await;
        let (phone, phone_ev, phone_store) = node(22, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        // The PC dials the phone on loopback (LAN addresses may be firewalled).
        let mut p = lock(&pc_store).get(&phone.peer_id()).unwrap();
        p.addrs = loopback(&phone);
        lock(&pc_store).pin(p);
        (pc, pc_ev, pc_store, phone, phone_ev, phone_store)
    }

    fn note(key: &str, text: &str) -> Notification {
        Notification {
            key: key.into(),
            package: "com.example.chat".into(),
            app_name: "Chat".into(),
            title: "Mom".into(),
            text: text.into(),
            when_ms: 1_000,
            ..Default::default()
        }
    }

    /// PC side: everything the next incoming session carries.
    async fn collect(ev: &mut NodeEvents) -> Vec<ControlMsg> {
        let mut s = ev.sessions.recv().await.unwrap();
        let mut got = Vec::new();
        loop {
            match s.recv().await {
                Ok(Some(m)) => got.push(m),
                Ok(None) => {
                    s.close_taken();
                    return got;
                }
                Err(_) => return got,
            }
        }
    }

    fn posted(msgs: &[ControlMsg]) -> Vec<&Notification> {
        msgs.iter()
            .filter_map(|m| match m {
                ControlMsg::Notification(n) => Some(n),
                _ => None,
            })
            .collect()
    }

    const PNG: [u8; 4] = [0x89, 0x50, 0x4E, 0x47];

    #[tokio::test(flavor = "multi_thread")]
    async fn notify_session_starts_with_sync_then_posts() {
        let (_pc, mut pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        out.seed(vec![note("a", "old")]);
        out.post(note("b", "new"), Some(PNG.to_vec()));
        let got = collect(&mut pc_ev).await;
        match &got[0] {
            ControlMsg::NotifySync(s) => {
                let mut keys = s.keys.clone();
                keys.sort();
                assert_eq!(keys, ["a", "b"]);
            }
            other => panic!("expected NotifySync first, got {other:?}"),
        }
        assert!(matches!(&got[1], ControlMsg::NotifyIcon(i) if i.png == PNG));
        match &got[2] {
            ControlMsg::Notification(n) => {
                assert_eq!(n.key, "b");
                assert_eq!(n.icon_hash.len(), 32);
            }
            other => panic!("expected the notification, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reaching_the_pc_is_reported_so_the_app_can_show_last_seen() {
        let (pc, mut pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let s2 = seen.clone();
        out.on_reached(move |id| s2.lock().unwrap().push(id));
        out.post(note("r", "hello"), None);
        let _ = collect(&mut pc_ev).await;
        assert_eq!(*seen.lock().unwrap(), vec![pc.peer_id()]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_notification_session_ends_as_taken() {
        let (pc, mut pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        out.post(note("a", "x"), None);
        let got = collect(&mut pc_ev).await;
        assert_eq!(posted(&got).len(), 1);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!out.behind(pc.peer_id()), "a read post is taken for lost");
    }

    /// The next session that carries a notification, read to its end and closed as taken.
    async fn took_one(ev: &mut NodeEvents) {
        let got = collect(ev).await;
        assert_eq!(posted(&got).len(), 1, "{got:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn with_the_screen_off_a_notification_session_ends_at_once() {
        use crate::presence::Link;
        let (pc, mut pc_ev, _, phone, _, _) = paired().await;
        // The app's own linger, 15 s.
        let out = NotifyOutbox::new(phone.clone());
        out.post(note("a", "x"), None);
        tokio::time::timeout(Duration::from_secs(2), took_one(&mut pc_ev))
            .await
            .expect("the session ends at once");
        assert!(!out.busy());
        wait_link(&pc, &phone.peer_id(), Link::Ready).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_screen_going_off_ends_a_lingering_notification_session() {
        let (_pc, mut pc_ev, _, phone, _, _) = paired().await;
        phone.set_link_wanted(true);
        let mut link = pc_ev.sessions.recv().await.unwrap();
        let held = tokio::spawn(async move { while let Ok(Some(_)) = link.recv().await {} });
        let out = NotifyOutbox::new(phone.clone());
        out.post(note("a", "x"), None);
        let ending = took_one(&mut pc_ev);
        tokio::pin!(ending);
        assert!(
            tokio::time::timeout(Duration::from_secs(2), &mut ending)
                .await
                .is_err(),
            "with the screen on the session stays for what comes next"
        );
        phone.set_link_wanted(false);
        tokio::time::timeout(Duration::from_secs(3), ending)
            .await
            .expect("the session ends when the screen goes off");
        held.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn outbox_coalesces_updates_to_one_key() {
        let (_pc, mut pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        for i in 0..30 {
            out.post(note("k", &format!("m{i}")), None);
        }
        let got = collect(&mut pc_ev).await;
        let ks: Vec<_> = posted(&got).into_iter().filter(|n| n.key == "k").collect();
        assert!(!ks.is_empty() && ks.len() <= 3, "got {} posts", ks.len());
        assert_eq!(ks.last().unwrap().text, "m29");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remove_before_send_cancels_the_post() {
        let (_pc, mut pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        out.post(note("x", "gone soon"), None);
        out.remove("x");
        out.post(note("y", "stays"), None);
        let got = collect(&mut pc_ev).await;
        assert!(posted(&got).iter().all(|n| n.key != "x"));
        assert!(got
            .iter()
            .all(|m| !matches!(m, ControlMsg::NotifySync(s) if s.keys.iter().any(|k| k == "x"))));
    }

    /// A notify session lingers for seconds after its last post; stopping in that
    /// time must not hold the port for the next start.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_lingering_notify_session_does_not_hold_the_port_for_the_next_start() {
        let (_pc, mut pc_ev, _, phone, phone_ev, _) = paired().await;
        let port = phone.port();
        let out = NotifyOutbox::new(phone.clone());
        out.post(note("a", "x"), None);
        let mut s = pc_ev.sessions.recv().await.unwrap();
        while !matches!(
            s.recv().await,
            Ok(Some(ControlMsg::Notification(_))) | Err(_) | Ok(None)
        ) {}
        phone.shutdown().await;
        drop((phone, phone_ev, out));
        assert!(
            port_comes_free(port).await,
            "the lingering session still holds the port"
        );
    }

    /// Stopping while a post is still dialling a PC that is away.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dial_to_an_absent_pc_does_not_hold_the_port_for_the_next_start() {
        let (pc, pc_ev, _, phone, phone_ev, _) = paired().await;
        let port = phone.port();
        pc.shutdown().await;
        drop((pc, pc_ev));
        let out = NotifyOutbox::new(phone.clone());
        out.post(note("a", "x"), None);
        tokio::time::sleep(Duration::from_millis(200)).await;
        phone.shutdown().await;
        drop((phone, phone_ev, out));
        assert!(port_comes_free(port).await, "the dial still holds the port");
    }

    /// Written to a PC that had just stopped answering: kept, and sent again, quietly, when the PC is back.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_post_written_into_a_dead_link_is_sent_again() {
        let (code_tx, code_rx) = tokio::sync::oneshot::channel();
        let (up_tx, up_rx) = tokio::sync::oneshot::channel();
        let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel::<Notification>();
        let (freeze_tx, mut freeze) =
            tokio::sync::mpsc::unbounded_channel::<std::sync::mpsc::Receiver<()>>();
        let (frozen_tx, mut frozen) = tokio::sync::mpsc::unbounded_channel();
        let (phone, _phone_ev, _) = node(22, "Phone").await;
        // The PC has a thread and runtime of its own, so that it can be stopped cold.
        let pc_thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let (pc, mut ev, _) = node(21, "PC").await;
                up_tx.send(pc.peer_id()).unwrap();
                let code = pc.open_pairing(loopback(&pc)).unwrap();
                assert!(code_tx.send(code).is_ok());
                ev.pairings
                    .recv()
                    .await
                    .unwrap()
                    .decide(true)
                    .await
                    .unwrap();
                loop {
                    tokio::select! {
                        Some(mut s) = ev.sessions.recv() => {
                            let seen = seen_tx.clone();
                            tokio::spawn(async move {
                                loop {
                                    match s.recv().await {
                                        Ok(Some(ControlMsg::Notification(n))) => {
                                            let _ = seen.send(n);
                                        }
                                        Ok(Some(_)) => {}
                                        Ok(None) => return s.close_taken(),
                                        Err(_) => return,
                                    }
                                }
                            });
                        }
                        thaw = freeze.recv() => match thaw {
                            Some(thaw) => {
                                let _ = frozen_tx.send(());
                                let _ = thaw.recv();
                            }
                            None => break,
                        },
                    }
                }
                pc.shutdown().await;
            });
        });
        let pc = up_rx.await.unwrap();
        let joining = phone.join(&code_rx.await.unwrap()).await.unwrap();
        joining.decide(true).await.unwrap();
        let out = NotifyOutbox::new(phone.clone()).with_linger(Duration::from_secs(1));
        out.post(note("first", "here"), None);
        assert_eq!(seen.recv().await.unwrap().key, "first");
        let (thaw_tx, thaw_rx) = std::sync::mpsc::channel();
        assert!(freeze_tx.send(thaw_rx).is_ok());
        frozen.recv().await.unwrap();
        out.post(note("lost", "into the void"), None);
        // The PC stays stopped until the outbox has given up on the session.
        tokio::time::timeout(Duration::from_secs(20), async {
            while !out.behind(pc) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("a notification written into a dead link is never noticed");
        thaw_tx.send(()).unwrap();
        out.catch_up(pc);
        // The thawed PC may still read the first copy from its buffer; the one that counts is sent again, quietly.
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let n = seen.recv().await.unwrap();
                if n.key == "lost" && n.quiet {
                    break;
                }
            }
        })
        .await
        .expect("a notification written into a dead link is never sent again");
        drop(freeze_tx);
        pc_thread.join().unwrap();
        phone.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missed_posts_are_resent_quietly() {
        let (pc, pc_ev, pc_store, phone, _, _) = paired().await;
        // The PC is down at first.
        let port = pc.port();
        pc.shutdown().await;
        drop((pc, pc_ev));
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        out.post(note("m", "while away"), None);
        tokio::time::timeout(Duration::from_secs(60), async {
            while out.busy() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("the failed delivery should end");
        // Back on the same port with the same identity and pairings (the
        // old socket may take a moment to be released).
        let mut again = None;
        for _ in 0..50 {
            let bound = Node::bind(
                &Identity::from_seed([21; 32]),
                pc_store.clone(),
                NodeConfig {
                    device_name: "PC".into(),
                    port: Some(port),
                    discovery_port: None,
                    tuning: Default::default(),
                },
            )
            .await;
            if let Ok(b) = bound {
                again = Some(b);
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let (_pc, mut pc_ev) = again.expect("the PC port should be free again");
        out.post(note("n", "back"), None);
        let got = collect(&mut pc_ev).await;
        let p = posted(&got);
        assert_eq!(p.len(), 2, "{got:?}");
        assert!(p[0].key == "m" && p[0].quiet);
        assert!(p[1].key == "n" && !p[1].quiet);
    }

    /// The PC slept: what it missed, a removal too, reaches it when the link is back and not at the next notification.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pc_that_is_back_catches_up_without_a_new_notification() {
        let (pc, mut pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        out.catch_up(pc.peer_id());
        assert!(!out.busy(), "nothing missed: no session");
        out.seed(vec![note("old", "x")]);
        pc.set_away(Some(b"asleep"));
        out.remove("old");
        out.post(note("m", "while away"), None);
        tokio::time::timeout(Duration::from_secs(60), async {
            while out.busy() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the failed delivery should end");
        pc.set_away(None);
        out.catch_up(pc.peer_id());
        let got = collect(&mut pc_ev).await;
        assert!(
            matches!(&got[0], ControlMsg::NotifySync(s) if s.keys == ["m"]),
            "{got:?}"
        );
        let p = posted(&got);
        assert!(p.len() == 1 && p[0].key == "m" && p[0].quiet, "{got:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn oversized_notification_is_trimmed_to_fit_a_frame() {
        let (_pc, mut pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        let mut n = note("big", &"😀".repeat(10_000));
        n.picture = vec![7; 200 * 1024];
        n.lines = (0..9).map(|i| format!("line {i}")).collect();
        out.post(n, None);
        let got = collect(&mut pc_ev).await;
        let n = posted(&got)[0];
        assert!(n.text.len() <= MAX_NOTIFY_TEXT);
        assert!(n.picture.is_empty());
        assert_eq!(n.lines.len(), MAX_NOTIFY_LINES);
        assert_eq!(n.lines.last().unwrap(), "line 8");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sync_request_answers_with_quiet_snapshot() {
        let (pc, _pc_ev, _, phone, mut phone_ev, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone()).with_linger(LINGER);
        out.seed(
            (0..60)
                .map(|i| Notification {
                    when_ms: i,
                    ..note(&format!("k{i}"), "x")
                })
                .collect(),
        );
        let answer = tokio::spawn(async move {
            let mut s = phone_ev.sessions.recv().await.unwrap();
            while let Ok(Some(m)) = s.recv().await {
                if matches!(m, ControlMsg::NotifySyncRequest(_)) {
                    out.answer_sync_request(&s).await.unwrap();
                    let _ = s.finish().await;
                    return;
                }
            }
        });
        let mut s = pc.notify_sync_request(&phone.peer_id()).await.unwrap();
        let mut got = Vec::new();
        while let Ok(Some(m)) = s.recv().await {
            got.push(m);
        }
        answer.await.unwrap();
        let p = posted(&got);
        assert_eq!(p.len(), 50);
        assert!(p.iter().all(|n| n.quiet));
        assert!(p.iter().any(|n| n.key == "k59"), "newest first");
        assert!(matches!(got.last(), Some(ControlMsg::NotifySync(s)) if s.keys.len() == 60));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn seed_replaces_the_active_set() {
        let (_pc, _pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone());
        out.seed(vec![note("a", "x")]);
        out.seed(vec![note("b", "x")]);
        assert_eq!(out.active_keys(), ["b"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn note_and_forget_track_without_sending() {
        let (_pc, _pc_ev, _, phone, _, _) = paired().await;
        let out = NotifyOutbox::new(phone.clone());
        out.note(note("a", "x"));
        out.note(note("b", "x"));
        out.forget("a");
        assert_eq!(out.active_keys(), ["b"]);
        assert!(!out.busy(), "nothing is sent while sharing is off");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn action_round_trip() {
        let (pc, _pc_ev, _, phone, mut phone_ev, _) = paired().await;
        let answer = tokio::spawn(async move {
            let mut s = phone_ev.sessions.recv().await.unwrap();
            while let Ok(Some(m)) = s.recv().await {
                if let ControlMsg::NotifyAction(a) = m {
                    assert_eq!(a.text, "ok");
                    s.send(ControlMsg::NotifyActionResult(NotifyActionResult {
                        id: a.id,
                        ok: true,
                        reason: String::new(),
                    }))
                    .await
                    .unwrap();
                }
            }
        });
        let r = pc
            .notify_action(
                &phone.peer_id(),
                NotifyAction {
                    id: 0,
                    key: "k".into(),
                    kind: NotifyActionKind::Reply as i32,
                    index: 0,
                    text: "ok".into(),
                },
            )
            .await
            .unwrap();
        assert!(r.ok);
        answer.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn action_to_unreachable_peer_reports_failure() {
        let (pc, _pc_ev, _, phone, _phone_ev, _) = paired().await;
        let id = phone.peer_id();
        phone.shutdown().await;
        let r = tokio::time::timeout(
            Duration::from_secs(40),
            pc.notify_action(
                &id,
                NotifyAction {
                    id: 0,
                    key: "k".into(),
                    kind: NotifyActionKind::Dismiss as i32,
                    index: 0,
                    text: String::new(),
                },
            ),
        )
        .await
        .expect("must not hang");
        assert!(r.is_err());
    }
}

mod screen {
    use std::time::Duration;

    use pb_protocol::{
        control::{ScreenAccept, ScreenStart},
        InputEvent, TouchPhase,
    };
    use pb_video::record::{Config, Record, FLAG_CONFIG, FLAG_KEY};

    use super::*;
    use crate::screen::{serve_screen, ScreenEvent, SendOutcome};

    pub(super) async fn paired() -> (Node, NodeEvents, Node, NodeEvents) {
        let (pc, mut pc_ev, pc_store) = node(31, "PC").await;
        let (phone, phone_ev, _) = node(32, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let mut p = lock(&pc_store).get(&phone.peer_id()).unwrap();
        p.addrs = loopback(&phone);
        lock(&pc_store).pin(p);
        (pc, pc_ev, phone, phone_ev)
    }

    fn start() -> ScreenStart {
        ScreenStart {
            id: 1,
            max_long_side: 1920,
            fps: 30,
            codecs: vec![1, 2, 3],
            dim: false,
            sharp: false,
        }
    }

    fn accept() -> ScreenAccept {
        ScreenAccept {
            id: 1,
            codec: 2,
            width: 864,
            height: 1920,
            rotation: 0,
        }
    }

    /// The app keeps its sender until the garbage collector frees it; a stopped
    /// node must still let go of its port, or the next start fails.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_ended_screen_session_does_not_hold_the_port_for_the_next_start() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let port = phone.port();
        let phone_task = tokio::spawn(async move {
            let server = phone_side(&mut phone_ev, Some(accept())).await.unwrap();
            (server, phone_ev)
        });
        let view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let (server, phone_ev) = phone_task.await.unwrap();
        let (sink, mut events) = server.into_parts();
        view.close();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while let Some(e) = events.recv().await {
                if matches!(e, ScreenEvent::Closed { .. }) {
                    break;
                }
            }
        })
        .await
        .expect("the session should end");
        phone.shutdown().await;
        drop((phone, phone_ev, events));
        assert!(
            port_comes_free(port).await,
            "the ended session still holds the port"
        );
        drop(sink);
    }

    /// Phone side: take the next session and serve (or decline) its ScreenStart.
    async fn phone_side(
        ev: &mut NodeEvents,
        answer: Option<ScreenAccept>,
    ) -> Result<crate::screen::ScreenServer, Error> {
        let mut s = ev.sessions.recv().await.unwrap();
        loop {
            match s.recv().await? {
                Some(ControlMsg::ScreenStart(st)) => return serve_screen(s, st, answer).await,
                Some(_) => continue,
                None => return Err(Error::Closed),
            }
        }
    }

    pub(super) fn rec(pts: i64, flags: u8, payload: Vec<u8>) -> Record {
        Record {
            pts_us: pts,
            flags,
            payload,
        }
    }

    async fn next_event(server: &mut crate::screen::ScreenServer) -> ScreenEvent {
        tokio::time::timeout(Duration::from_secs(10), server.events.recv())
            .await
            .expect("an event")
            .expect("events open")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn screen_records_arrive_in_order_after_accept() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        // The phone sends once the PC reads (its channel holds 16 records and
        // drops older non-key frames when the reader falls behind).
        let (go, ready) = tokio::sync::oneshot::channel::<()>();
        let phone_task = tokio::spawn(async move {
            let server = phone_side(&mut phone_ev, Some(accept())).await.unwrap();
            let _ = ready.await;
            let cfg = Config {
                rotation: 0,
                width: 864,
                height: 1920,
                headers: vec![0, 0, 0, 1],
            };
            assert!(matches!(
                server.send(rec(0, FLAG_CONFIG, cfg.encode())),
                SendOutcome::Queued(_)
            ));
            server.send(rec(0, FLAG_KEY, vec![1; 5000]));
            for i in 1..=20 {
                server.send(rec(i * 33_333, 0, vec![i as u8; 100]));
            }
            server
        });
        let mut view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        assert_eq!(view.accept.width, 864);
        let _ = go.send(());
        let mut got = Vec::new();
        while got.len() < 22 {
            let r = tokio::time::timeout(Duration::from_secs(10), view.records.recv())
                .await
                .unwrap()
                .unwrap();
            got.push(r);
        }
        assert_eq!(got[0].flags, FLAG_CONFIG);
        assert_eq!(got[1].flags, FLAG_KEY);
        assert!(got.windows(2).skip(1).all(|w| w[0].pts_us < w[1].pts_us));
        let _server = phone_task.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn declined_screen_reports_declined() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task = tokio::spawn(async move { phone_side(&mut phone_ev, None).await });
        let r = pc.open_screen(&phone.peer_id(), start(), || {}).await;
        assert!(matches!(r, Err(Error::Declined)), "{:?}", r.err());
        assert!(matches!(phone_task.await.unwrap(), Err(Error::Declined)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn either_side_can_stop() {
        // The PC closes: the phone hears a deliberate close (no resume grace).
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let mut server = phone_task.await.unwrap().unwrap();
        view.close();
        loop {
            if let ScreenEvent::Closed { by_peer } = next_event(&mut server).await {
                assert!(by_peer, "the PC closed on purpose");
                break;
            }
        }
        // The phone closes: the PC's records end.
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let mut view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let mut server = phone_task.await.unwrap().unwrap();
        server.close();
        let end = tokio::time::timeout(Duration::from_secs(10), view.records.recv())
            .await
            .unwrap();
        assert!(end.is_none());
        loop {
            if let ScreenEvent::Closed { by_peer } = next_event(&mut server).await {
                assert!(!by_peer, "closed here, not by the PC");
                break;
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn feedback_and_state_reach_the_phone() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let mut server = phone_task.await.unwrap().unwrap();
        view.feedback(33_000);
        view.set_state(false, true);
        let mut feedback = None;
        let mut state = None;
        while feedback.is_none() || state.is_none() {
            match next_event(&mut server).await {
                ScreenEvent::Feedback(p) => feedback = Some(p),
                ScreenEvent::State(s) => state = Some(s),
                _ => {}
            }
        }
        assert_eq!(feedback, Some(33_000));
        let s = state.unwrap();
        assert!(!s.active && s.dim);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn touches_reach_the_phone_through_the_session() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let mut server = phone_task.await.unwrap().unwrap();
        let down = InputEvent::Touch {
            phase: TouchPhase::Down,
            x: 100,
            y: 200,
        };
        view.input.send(down);
        loop {
            if let ScreenEvent::Input(e) = next_event(&mut server).await {
                assert_eq!(e, down);
                break;
            }
        }
    }

    /// The phone's report on touch reaches a PC that knows the field.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_phones_control_report_reaches_the_pc() {
        use pb_protocol::control::SCREEN_CONTROL_SERVICE_OFF;
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let mut view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let server = phone_task.await.unwrap().unwrap();
        server.control_state(SCREEN_CONTROL_SERVICE_OFF);
        let s = tokio::time::timeout(Duration::from_secs(10), view.state.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(s.control, SCREEN_CONTROL_SERVICE_OFF);
    }

    /// An older PC reads every `ScreenState` from the phone as a notice, so a control report would wipe its
    /// status line. It is never sent one: the notice sent after the report is the first state that PC reads.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_older_pc_never_gets_a_control_report() {
        use pb_protocol::control::SCREEN_CONTROL_SERVICE_OFF;
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        // The PC by hand, with a Hello that does not list `screen-control`.
        let conn = pc
            .dial(phone.peer_id(), &loopback(&phone), SESSION_ALPN)
            .await
            .unwrap();
        let (mut send, recv) = conn.open_bi().await.unwrap();
        let old = Hello::new(
            "PC",
            vec!["clipboard".into(), pb_protocol::CAP_AUDIO.into()],
        );
        write_frame(&mut send, &Control::from(ControlMsg::Hello(old)))
            .await
            .unwrap();
        write_frame(&mut send, &Control::from(ControlMsg::ScreenStart(start())))
            .await
            .unwrap();
        // The input stream the phone waits for (empty).
        let mut input = conn.open_uni().await.unwrap();
        input.finish().unwrap();
        let server = phone_task.await.unwrap().unwrap();
        server.control_state(SCREEN_CONTROL_SERVICE_OFF);
        server.notice("after the report");
        let mut recv = FrameReader::new(recv);
        let first = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(Control {
                    msg: Some(ControlMsg::ScreenState(st)),
                }) = recv.next::<Control>().await.unwrap()
                {
                    break st;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(first.control, 0, "an older PC was sent a control report");
        assert_eq!(first.notice, "after the report");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_phone_notice_reaches_the_pc() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let mut view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let server = phone_task.await.unwrap().unwrap();
        server.notice("Lower quality to save memory");
        let s = tokio::time::timeout(Duration::from_secs(10), view.state.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(s.notice, "Lower quality to save memory");
    }

    /// Nothing reads the states for a while: the newest still arrives, with the control report the notices came after.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_reader_still_gets_the_newest_screen_state() {
        use pb_protocol::control::SCREEN_CONTROL_SERVICE_OFF;
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let mut view = pc
            .open_screen(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let server = phone_task.await.unwrap().unwrap();
        for i in 0..20 {
            server.notice(&format!("notice {i}"));
        }
        server.control_state(SCREEN_CONTROL_SERVICE_OFF);
        server.notice("last");
        tokio::time::sleep(Duration::from_secs(1)).await;
        let (mut control, mut notice) = (0, String::new());
        let mut cleared = false;
        while notice != "last" || control != SCREEN_CONTROL_SERVICE_OFF {
            let s = tokio::time::timeout(Duration::from_secs(5), view.state.recv())
                .await
                .unwrap_or_else(|_| panic!("stopped at {notice:?}, control {control}"))
                .unwrap();
            // The PC reads a message with a control value as that report only, so the two never travel as one.
            assert!(s.control == 0 || s.notice.is_empty(), "{s:?}");
            if s.control != 0 {
                control = s.control;
            }
            if !s.notice.is_empty() {
                notice = s.notice;
            }
        }
        // An empty notice clears the line, so it must arrive as one.
        server.notice("");
        while !cleared {
            let s = tokio::time::timeout(Duration::from_secs(5), view.state.recv())
                .await
                .unwrap()
                .unwrap();
            cleared = s.control == 0 && s.notice.is_empty();
        }
    }

    /// The link dies one way: the PC's watchdog fires first and its close still arrives. The phone must read that as a
    /// lost link (it keeps its grace and resumes without asking again), not as the PC closing the window.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_view_closed_by_its_watchdog_is_not_read_as_closed_by_the_pc_screen() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let id = phone.peer_id();
        let silent_phone = async {
            let mut s = phone_ev.sessions.recv().await.unwrap();
            let st = loop {
                if let Some(ControlMsg::ScreenStart(st)) = s.recv().await.unwrap() {
                    break st;
                }
            };
            // The phone's messages stop arriving; the connection itself stays up.
            s.heartbeat.abort();
            serve_screen(s, st, Some(accept())).await.unwrap()
        };
        let (view, mut server) = tokio::join!(pc.open_screen(&id, start(), || {}), silent_phone);
        let _view = view.unwrap();
        let by_peer = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                match server.events.recv().await {
                    Some(ScreenEvent::Closed { by_peer }) => break by_peer,
                    Some(_) => {}
                    None => panic!("the session ended without saying why"),
                }
            }
        })
        .await
        .expect("the PC's watchdog ends the session");
        assert!(!by_peer);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn screen_session_resumes_within_grace() {
        // A dropped session can be followed at once by a new one from the
        // same PC (the phone's grace bookkeeping is in pb-ffi).
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let id = phone.peer_id();
        for _ in 0..2 {
            let ev = &mut phone_ev;
            let (view, server) = tokio::join!(
                pc.open_screen(&id, start(), || {}),
                phone_side(ev, Some(accept()))
            );
            let (view, server) = (view.unwrap(), server.unwrap());
            assert_eq!(view.accept.codec, 2);
            view.close();
            drop(server);
        }
    }
}

mod camera {
    use std::time::Duration;

    use pb_protocol::control::{CameraAccept, CameraStart};
    use pb_video::record::{FLAG_CONFIG, FLAG_KEY};

    use super::screen::{paired, rec};
    use super::*;
    use crate::camera::{serve_camera, CameraEvent, CameraServer};
    use crate::screen::SendOutcome;

    fn start() -> CameraStart {
        CameraStart {
            id: 1,
            codecs: vec![2, 3],
            lens: 0,
            width: 1920,
            height: 1080,
            fps: 30,
        }
    }

    fn accept() -> CameraAccept {
        CameraAccept {
            id: 1,
            codec: 2,
            width: 1920,
            height: 1080,
            rotation: 90,
            lens: 0,
        }
    }

    async fn phone_side(
        ev: &mut NodeEvents,
        answer: Option<CameraAccept>,
    ) -> Result<CameraServer, Error> {
        let mut s = ev.sessions.recv().await.unwrap();
        loop {
            match s.recv().await? {
                Some(ControlMsg::CameraStart(st)) => return serve_camera(s, st, answer).await,
                Some(_) => continue,
                None => return Err(Error::Closed),
            }
        }
    }

    async fn next_event(server: &mut CameraServer) -> CameraEvent {
        tokio::time::timeout(Duration::from_secs(10), server.events.recv())
            .await
            .expect("an event")
            .expect("events open")
    }

    /// The app keeps its sender until the garbage collector frees it; a stopped
    /// node must still let go of its port, or the next start fails (seen on a real phone).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_ended_camera_session_does_not_hold_the_port_for_the_next_start() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let port = phone.port();
        let phone_task = tokio::spawn(async move {
            let server = phone_side(&mut phone_ev, Some(accept())).await.unwrap();
            (server, phone_ev)
        });
        let view = pc
            .open_camera(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let (server, phone_ev) = phone_task.await.unwrap();
        let (sink, mut events) = server.into_parts();
        view.close();
        tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(e) = events.recv().await {
                if matches!(e, CameraEvent::Closed { .. }) {
                    break;
                }
            }
        })
        .await
        .expect("the session should end");
        phone.shutdown().await;
        drop((phone, phone_ev, events));
        assert!(
            port_comes_free(port).await,
            "the ended session still holds the port"
        );
        drop(sink);
    }

    /// The link dies one way: the PC's watchdog fires first and its close still arrives. The phone must read that as a
    /// lost link (it keeps its grace and resumes without asking again), not as the PC closing the window.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_view_closed_by_its_watchdog_is_not_read_as_closed_by_the_pc_camera() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let id = phone.peer_id();
        let silent_phone = async {
            let mut s = phone_ev.sessions.recv().await.unwrap();
            let st = loop {
                if let Some(ControlMsg::CameraStart(st)) = s.recv().await.unwrap() {
                    break st;
                }
            };
            // The phone's messages stop arriving; the connection itself stays up.
            s.heartbeat.abort();
            serve_camera(s, st, Some(accept())).await.unwrap()
        };
        let (view, mut server) = tokio::join!(pc.open_camera(&id, start(), || {}), silent_phone);
        let _view = view.unwrap();
        let by_peer = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                match server.events.recv().await {
                    Some(CameraEvent::Closed { by_peer }) => break by_peer,
                    Some(_) => {}
                    None => panic!("the session ended without saying why"),
                }
            }
        })
        .await
        .expect("the PC's watchdog ends the session");
        assert!(!by_peer);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn camera_records_arrive_in_order() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let (go, ready) = tokio::sync::oneshot::channel::<()>();
        let phone_task = tokio::spawn(async move {
            let server = phone_side(&mut phone_ev, Some(accept())).await.unwrap();
            let _ = ready.await;
            assert!(matches!(
                server.send(rec(0, FLAG_CONFIG, vec![0, 0, 0, 1])),
                SendOutcome::Queued(_)
            ));
            server.send(rec(0, FLAG_KEY, vec![1; 5000]));
            for i in 1..=20 {
                server.send(rec(i * 33_333, 0, vec![i as u8; 100]));
            }
            server
        });
        let mut view = pc
            .open_camera(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        assert_eq!(view.accept.rotation, 90);
        let _ = go.send(());
        let mut got = Vec::new();
        while got.len() < 22 {
            let r = tokio::time::timeout(Duration::from_secs(10), view.records.recv())
                .await
                .unwrap()
                .unwrap();
            got.push(r);
        }
        assert_eq!(got[0].flags, FLAG_CONFIG);
        assert_eq!(got[1].flags, FLAG_KEY);
        assert!(got.windows(2).skip(1).all(|w| w[0].pts_us < w[1].pts_us));
        let _server = phone_task.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn declined_camera_reports_declined() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task = tokio::spawn(async move { phone_side(&mut phone_ev, None).await });
        let r = pc.open_camera(&phone.peer_id(), start(), || {}).await;
        assert!(matches!(r, Err(Error::Declined)), "{:?}", r.err());
        assert!(matches!(phone_task.await.unwrap(), Err(Error::Declined)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lens_switch_and_feedback_reach_the_phone() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let view = pc
            .open_camera(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let mut server = phone_task.await.unwrap().unwrap();
        view.switch_lens(1);
        view.feedback(33_000);
        let (mut lens, mut fb) = (None, None);
        while lens.is_none() || fb.is_none() {
            match next_event(&mut server).await {
                CameraEvent::Lens(l) => lens = Some(l),
                CameraEvent::Feedback(p) => fb = Some(p),
                _ => {}
            }
        }
        assert_eq!((lens, fb), (Some(1), Some(33_000)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_pc_learns_the_lens_the_phone_switched_to() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let view = pc
            .open_camera(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let server = phone_task.await.unwrap().unwrap();
        assert_eq!(view.lens(), None, "nothing reported yet");
        let mut updates = view.lens_updates();
        server.send_lens(1);
        tokio::time::timeout(Duration::from_secs(10), updates.wait_for(|l| *l == Some(1)))
            .await
            .expect("the front lens is reported")
            .unwrap();
        assert_eq!(view.lens(), Some(1));
        // The remote half sees it too, and the sink (what the FFI holds) sends.
        let (remote, _records) = view.into_parts();
        let (sink, _events) = server.into_parts();
        sink.send_lens(0);
        tokio::time::timeout(Duration::from_secs(10), updates.wait_for(|l| *l == Some(0)))
            .await
            .expect("the back lens is reported")
            .unwrap();
        assert_eq!(remote.lens(), Some(0));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pc_close_is_by_peer_and_phone_close_is_not() {
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let view = pc
            .open_camera(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let mut server = phone_task.await.unwrap().unwrap();
        view.close();
        loop {
            if let CameraEvent::Closed { by_peer } = next_event(&mut server).await {
                assert!(by_peer, "the PC closed on purpose");
                break;
            }
        }
        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
        let phone_task =
            tokio::spawn(async move { phone_side(&mut phone_ev, Some(accept())).await });
        let mut view = pc
            .open_camera(&phone.peer_id(), start(), || {})
            .await
            .unwrap();
        let mut server = phone_task.await.unwrap().unwrap();
        server.close();
        let end = tokio::time::timeout(Duration::from_secs(10), view.records.recv())
            .await
            .unwrap();
        assert!(end.is_none());
        loop {
            if let CameraEvent::Closed { by_peer } = next_event(&mut server).await {
                assert!(!by_peer, "closed here, not by the PC");
                break;
            }
        }
    }
}

mod identity_changed {
    use super::*;

    #[test]
    fn the_handshake_failure_for_a_new_identity_is_recognised() {
        let seen = Error::Transport(
            "the cryptographic handshake failed: error 48: invalid peer certificate: UnknownIssuer"
                .into(),
        );
        assert!(is_identity_mismatch(&seen));
        assert!(!is_identity_mismatch(&Error::Timeout));
        assert!(!is_identity_mismatch(&Error::Transport(
            "connection reset".into()
        )));
    }

    #[tokio::test]
    async fn a_reinstalled_phone_is_reported_and_clears_when_the_right_device_answers() {
        let (pc, mut pc_ev, pc_store) = node(41, "PC").await;
        let (phone, _phone_ev, _) = node(42, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let id = phone.peer_id();
        assert!(!pc.peer_changed(&id));

        // The phone is uninstalled (it no longer answers) and reinstalled:
        // a node with a new identity answers at the saved address.
        phone.shutdown().await;
        let (impostor, _iev, _) = node(43, "Phone").await;
        let mut p = lock(&pc_store).get(&id).unwrap();
        p.addrs = loopback(&impostor);
        lock(&pc_store).pin(p);
        let r = pc.connect(&id).await;
        assert!(
            matches!(r, Err(Error::PeerChanged)),
            "got {:?}",
            r.err().map(|e| e.to_string())
        );
        assert!(pc.peer_changed(&id));

        // The other device has left the old address, and the paired phone
        // answers again (a restart on a new port): cleared. The impostor
        // must be gone first: iroh keeps the address the failed dial used
        // as a path for the phone's id and tries it on the next connect,
        // and an impostor still answering there can win the handshake race
        // (`PeerChanged` again). See the note in `Node::connect`.
        impostor.shutdown().await;
        let (again, _aev, again_store) = node(42, "Phone").await;
        // The restarted phone still knows the PC, so the session opens.
        lock(&again_store).pin(PairedPeer {
            id: pc.peer_id(),
            name: "PC".into(),
            addrs: loopback(&pc),
        });
        let mut p = lock(&pc_store).get(&id).unwrap();
        p.addrs = loopback(&again);
        lock(&pc_store).pin(p);
        let r = pc.connect(&id).await;
        assert!(r.is_ok(), "got {:?}", r.err().map(|e| e.to_string()));
        assert!(!pc.peer_changed(&id));
    }

    /// Leave the flag a failed dial to a new identity would leave (that
    /// path is the test above; iroh remembers a live peer's real address,
    /// so an impostor cannot be put in front of it here).
    fn mark_changed(from: &Node, peer: PeerId) {
        lock(&from.inner.changed).peers.push(peer);
        assert!(from.peer_changed(&peer));
    }

    #[tokio::test]
    async fn pairing_again_with_the_same_device_clears_the_flag_on_both_sides() {
        let (pc, mut pc_ev, pc_store) = node(44, "PC").await;
        let (phone, _phone_ev, phone_store) = node(45, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        mark_changed(&phone, pc.peer_id());
        mark_changed(&pc, phone.peer_id());

        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        // Joiner (pinned in `Joining::decide`) and host (in `host_pairing`).
        assert!(!phone.peer_changed(&pc.peer_id()));
        assert!(!pc.peer_changed(&phone.peer_id()));
        assert!(lock(&phone_store).get(&pc.peer_id()).is_some());
        assert!(lock(&pc_store).get(&phone.peer_id()).is_some());
    }

    #[tokio::test]
    async fn an_authenticated_incoming_session_clears_a_stale_flag() {
        let (pc, mut pc_ev, _) = node(48, "PC").await;
        let (phone, _phone_ev, _) = node(49, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        mark_changed(&pc, phone.peer_id());

        // The phone dials the PC: its TLS identity is the paired one.
        let _s = phone.connect(&pc.peer_id()).await.unwrap();
        let _incoming = pc_ev.sessions.recv().await.unwrap();
        assert!(!pc.peer_changed(&phone.peer_id()));
    }

    #[tokio::test]
    async fn a_forged_candidate_does_not_make_an_away_peer_look_reset() {
        let (pc, mut pc_ev, pc_store) = node(61, "PC").await;
        let (phone, _phone_ev, _) = node(62, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let id = phone.peer_id();

        // The phone is away: nothing answers at its saved address.
        phone.shutdown().await;
        let mut p = lock(&pc_store).get(&id).unwrap();
        p.addrs = vec!["127.0.0.1:1".into()];
        lock(&pc_store).pin(p);
        // An unpaired LAN host replays the phone's discovery tag from its own
        // address, where a device with another identity answers.
        let (impostor, _iev, _) = node(63, "Impostor").await;
        pc.test_add_candidate(id, SocketAddr::from(([127, 0, 0, 1], impostor.port())));

        let r = pc.connect(&id).await;
        assert!(r.is_err());
        assert!(
            !matches!(r, Err(Error::PeerChanged)),
            "a forged candidate must not read as a reset"
        );
        assert!(!pc.peer_changed(&id));
        // Asked again (iroh now remembers the forged address as a path):
        // still not a reset.
        let r = pc.connect(&id).await;
        assert!(!matches!(r, Err(Error::PeerChanged)));
        assert!(!pc.peer_changed(&id));
    }

    #[tokio::test]
    async fn a_mismatch_that_lands_after_unpair_or_a_new_pairing_is_dropped() {
        let (pc, mut pc_ev, _) = node(64, "PC").await;
        let (phone, _phone_ev, _) = node(65, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let id = phone.peer_id();

        // A dial in flight when the peer pairs again (or connects to us):
        // its late mismatch is about the device from before.
        let epoch = pc.changed_epoch(&id);
        pc.forget_changed(&id);
        assert!(!pc.note_mismatch(&id, epoch));
        assert!(!pc.peer_changed(&id));

        // A dial in flight when the user unpairs: nothing is left behind.
        let epoch = pc.changed_epoch(&id);
        assert!(pc.unpair(&id));
        assert!(!pc.note_mismatch(&id, epoch));
        assert!(lock(&pc.inner.changed).peers.is_empty());

        // Not paired at all: never flagged.
        assert!(!pc.note_mismatch(&id, pc.changed_epoch(&id)));
        assert!(lock(&pc.inner.changed).peers.is_empty());
    }

    #[tokio::test]
    async fn a_current_mismatch_for_a_paired_peer_is_flagged() {
        let (pc, mut pc_ev, _) = node(66, "PC").await;
        let (phone, _phone_ev, _) = node(67, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let id = phone.peer_id();
        assert!(pc.note_mismatch(&id, pc.changed_epoch(&id)));
        assert!(pc.peer_changed(&id));
    }

    /// Racy by nature (iroh sends the first packets to every path at once):
    /// without the retry in `dial_known` this failed 5 of 30 runs; with it,
    /// 150 of 150 passed on Windows. On Linux the planted device wins every
    /// time, even over three connects (2 of 2 CI runs): iroh remembers the
    /// planted path and has no way to drop it (see the known limit in
    /// `Node::connect`). So reaching the real peer is only asserted on Windows;
    /// everywhere, the wrong device gets no session and no false reset shows.
    #[tokio::test]
    async fn a_forged_candidate_does_not_hide_the_real_peer_at_its_saved_address() {
        let (pc, mut pc_ev, pc_store) = node(68, "PC").await;
        let (phone, _phone_ev, _) = node(69, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let id = phone.peer_id();
        // The phone answers at its saved address; a LAN host plants a
        // candidate where a device with another identity answers.
        let mut p = lock(&pc_store).get(&id).unwrap();
        p.addrs = loopback(&phone);
        lock(&pc_store).pin(p);
        let (impostor, _iev, _) = node(70, "Impostor").await;
        pc.test_add_candidate(id, SocketAddr::from(([127, 0, 0, 1], impostor.port())));
        let mut r = pc.connect(&id).await;
        for _ in 0..2 {
            if r.is_ok() {
                break;
            }
            r = pc.connect(&id).await;
        }
        #[cfg(windows)]
        assert!(
            r.is_ok(),
            "got {:?}",
            r.as_ref().err().map(|e| e.to_string())
        );
        assert!(
            !matches!(r, Err(Error::PeerChanged)),
            "a planted address must not read as a reset"
        );
        assert!(!pc.peer_changed(&id));
    }

    #[tokio::test]
    async fn another_peer_proving_itself_does_not_hide_a_reset() {
        let (pc, mut pc_ev, _) = node(71, "PC").await;
        let (a, _aev, _) = node(72, "Phone A").await;
        let (b, _bev, _) = node(73, "Phone B").await;
        for p in [&a, &b] {
            let (h, j, _, _) = pair(&pc, &mut pc_ev, p, true, true).await;
            assert!(h.is_ok() && j.is_ok());
        }
        let (ida, idb) = (a.peer_id(), b.peer_id());
        // A's dial is in flight when B connects (or pairs again).
        let epoch = pc.changed_epoch(&ida);
        pc.forget_changed(&idb);
        assert!(
            pc.note_mismatch(&ida, epoch),
            "B's session says nothing about A"
        );
        assert!(pc.peer_changed(&ida));
    }

    #[tokio::test]
    async fn a_planted_path_stays_distrusted_after_remove_and_pair_again() {
        let (pc, mut pc_ev, _) = node(74, "PC").await;
        let (phone, _phone_ev, _) = node(75, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let id = phone.peer_id();
        // A planted candidate met a different identity earlier in this run.
        pc.distrust_mismatches(&id);
        pc.test_add_candidate(id, SocketAddr::from(([127, 0, 0, 1], 40557)));
        // The user removes the phone and pairs it again: iroh still has the
        // planted path (the endpoint lives on), so its answers prove nothing.
        assert!(pc.unpair(&id));
        assert!(pc.candidates(&id).is_empty(), "unpair drops its candidates");
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        assert!(!pc.note_mismatch(&id, pc.changed_epoch(&id)));
        assert!(!pc.peer_changed(&id));
    }

    #[test]
    fn only_a_learned_address_that_is_not_saved_makes_a_mismatch_doubtful() {
        let a: SocketAddr = "192.168.1.5:4000".parse().unwrap();
        let b: SocketAddr = "192.168.1.9:4000".parse().unwrap();
        let saved = vec!["192.168.1.5:4000".to_string()];
        assert!(!has_unsaved_candidate(&[], &saved));
        assert!(!has_unsaved_candidate(&[a], &saved), "already saved");
        assert!(has_unsaved_candidate(&[b], &saved));
        assert!(has_unsaved_candidate(&[a, b], &saved));
        assert!(has_unsaved_candidate(&[a], &[]));
    }

    #[test]
    fn the_changed_error_does_not_claim_a_reset() {
        let m = Error::PeerChanged.to_string();
        assert!(m.starts_with("another device answers for this peer"), "{m}");
        assert!(m.contains("if it was reinstalled or reset"), "{m}");
    }

    #[tokio::test]
    async fn an_unknown_incoming_device_leaves_the_flag_alone() {
        let (pc, mut pc_ev, _) = node(51, "PC").await;
        let (phone, _phone_ev, _) = node(52, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        mark_changed(&pc, phone.peer_id());

        // A stranger that thinks it is paired with the PC is refused.
        let (stranger, _sev, stranger_store) = node(54, "Stranger").await;
        lock(&stranger_store).pin(PairedPeer {
            id: pc.peer_id(),
            name: "PC".into(),
            addrs: loopback(&pc),
        });
        assert!(stranger.connect(&pc.peer_id()).await.is_err());
        assert!(pc.peer_changed(&phone.peer_id()));
    }

    mod audio {
        use std::time::{Duration, Instant};

        use pb_protocol::control::{
            AudioAccept, AudioReason, AudioStart, AudioStop, AUDIO_PC_TO_PHONE, AUDIO_PHONE_TO_PC,
            AUDIO_SOURCE_MIC,
        };

        use super::screen::paired;
        use super::*;
        use crate::audio::{
            encode_packet, request_audio, serve_audio, AudioEvent, AudioFrame, AudioSession,
        };

        // One frame fits one datagram, so frames arrive as they were sent.
        const FRAME: usize = 960;

        fn req(direction: u32) -> AudioStart {
            AudioStart {
                id: 0,
                sample_rate: 48000,
                channels: 2,
                direction,
                source: 0,
                resume: false,
            }
        }

        fn ok_accept() -> AudioAccept {
            AudioAccept {
                id: 0,
                sample_rate: 48000,
                channels: 2,
                accepted: true,
                reason: 0,
                codec: 0,
            }
        }

        /// A frame whose first four bytes carry `i`.
        fn frame(i: u32) -> Vec<u8> {
            let mut f = vec![0u8; FRAME];
            f[..4].copy_from_slice(&i.to_le_bytes());
            f
        }

        fn index(f: &AudioFrame) -> u32 {
            u32::from_le_bytes(f.samples[..4].try_into().unwrap())
        }

        /// The responder: the node that received the `AudioStart`.
        async fn responder(
            node: &Node,
            ev: &mut NodeEvents,
            answer: Result<AudioAccept, AudioReason>,
        ) -> Result<AudioSession, Error> {
            let mut s = ev.sessions.recv().await.unwrap();
            loop {
                match s.recv().await? {
                    Some(ControlMsg::AudioStart(st)) => {
                        return serve_audio(s, st, answer, node.audio_slots()).await
                    }
                    Some(_) => continue,
                    None => return Err(Error::Closed),
                }
            }
        }

        /// Run the exchange: (requester session, responder session).
        async fn establish(
            pc: &Node,
            phone: &Node,
            phone_ev: &mut NodeEvents,
            direction: u32,
        ) -> (AudioSession, AudioSession) {
            let phone_id = phone.peer_id();
            let (a, b) = tokio::join!(
                pc.open_audio(&phone_id, req(direction), || {}),
                responder(phone, phone_ev, Ok(ok_accept())),
            );
            (a.expect("requester"), b.expect("responder"))
        }

        /// The side that reads `AudioStop` closes as taken, so the side that stopped knows it arrived.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_stop_that_was_read_is_confirmed_to_the_side_that_stopped() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let asking = async {
                let mut s = pc.connect(&phone.peer_id()).await.unwrap();
                s.send(ControlMsg::AudioStart(req(AUDIO_PHONE_TO_PC)))
                    .await
                    .unwrap();
                loop {
                    if let Some(ControlMsg::AudioAccept(a)) = s.recv().await.unwrap() {
                        break (s, a.id);
                    }
                }
            };
            let ((s, id), _share) =
                tokio::join!(asking, responder(&phone, &mut phone_ev, Ok(ok_accept())));
            s.send(ControlMsg::AudioStop(AudioStop { id }))
                .await
                .unwrap();
            s.finish().await.expect("the stop was read");
        }

        /// (sender, receiver) of an established pair.
        fn by_role(a: AudioSession, b: AudioSession) -> (AudioSession, AudioSession) {
            if a.is_sender() {
                (a, b)
            } else {
                (b, a)
            }
        }

        async fn next_event(s: &mut AudioSession) -> AudioEvent {
            tokio::time::timeout(Duration::from_secs(10), s.events.recv())
                .await
                .expect("an event")
                .expect("events open")
        }

        async fn next_frame(s: &mut AudioSession) -> AudioFrame {
            tokio::time::timeout(Duration::from_secs(10), s.recv_frame())
                .await
                .expect("a frame")
                .expect("stream open")
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn frames_arrive_in_order_both_directions() {
            for dir in [AUDIO_PHONE_TO_PC, AUDIO_PC_TO_PHONE] {
                let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                let (a, b) = establish(&pc, &phone, &mut phone_ev, dir).await;
                assert_eq!(a.accept.sample_rate, 48000);
                let (tx, mut rx) = by_role(a, b);
                assert!(tx.is_sender());
                assert!(!rx.is_sender());
                assert_eq!(tx.start.direction, dir);
                for i in 0..10 {
                    tx.send_frame(frame(i)).unwrap();
                }
                for i in 0..10 {
                    assert_eq!(index(&next_frame(&mut rx).await), i, "direction {dir}");
                }
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn the_receiving_end_cannot_send_and_the_sending_end_cannot_receive() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let (a, b) = establish(&pc, &phone, &mut phone_ev, AUDIO_PHONE_TO_PC).await;
            let (mut tx, rx) = by_role(a, b);
            assert!(rx.send_frame(frame(0)).is_err());
            assert!(tx.recv_frame().await.is_none());
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_sent_frame_must_be_valid() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let (a, b) = establish(&pc, &phone, &mut phone_ev, AUDIO_PHONE_TO_PC).await;
            let (tx, _rx) = by_role(a, b);
            assert!(tx.send_frame(Vec::new()).is_err());
            assert!(
                tx.send_frame(vec![0; 6]).is_err(),
                "not a whole stereo sample"
            );
            assert!(tx.send_frame(vec![0; 65_536 + 4]).is_err());
            assert!(tx.send_frame(vec![0; 4]).is_ok());
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_declined_request_reports_declined_both_directions() {
            for dir in [AUDIO_PHONE_TO_PC, AUDIO_PC_TO_PHONE] {
                let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                let phone_id = phone.peer_id();
                let (a, b) = tokio::join!(
                    pc.open_audio(&phone_id, req(dir), || {}),
                    responder(&phone, &mut phone_ev, Err(AudioReason::Declined)),
                );
                assert!(matches!(a, Err(Error::Declined)));
                assert!(matches!(b, Err(Error::Declined)));
                assert!(!pc.audio_slots().is_busy(dir));
                assert!(!phone.audio_slots().is_busy(dir));
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn every_refusal_reason_reaches_the_requester() {
            for reason in [
                AudioReason::Unavailable,
                AudioReason::NoPermission,
                AudioReason::AppBlocksCapture,
            ] {
                let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                let phone_id = phone.peer_id();
                let (a, _b) = tokio::join!(
                    pc.open_audio(&phone_id, req(AUDIO_PHONE_TO_PC), || {}),
                    responder(&phone, &mut phone_ev, Err(reason)),
                );
                match a {
                    Err(Error::AudioRefused(r)) => assert_eq!(r, reason),
                    other => panic!("unexpected {:?}", other.map(|_| ())),
                }
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_second_session_in_the_same_direction_is_busy() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let (a, b) = establish(&pc, &phone, &mut phone_ev, AUDIO_PHONE_TO_PC).await;

            // Same direction: the requester refuses locally, before any traffic.
            let local = pc
                .open_audio(&phone.peer_id(), req(AUDIO_PHONE_TO_PC), || {})
                .await;
            assert!(matches!(local, Err(Error::AudioRefused(AudioReason::Busy))));

            // A peer that does not check still gets Busy from the responder.
            let mut raw = pc.connect(&phone.peer_id()).await.unwrap();
            let mut st = req(AUDIO_PHONE_TO_PC);
            st.id = 77;
            raw.send(ControlMsg::AudioStart(st)).await.unwrap();
            let served = responder(&phone, &mut phone_ev, Ok(ok_accept())).await;
            assert!(matches!(
                served,
                Err(Error::AudioRefused(AudioReason::Busy))
            ));
            let acc = loop {
                if let Some(ControlMsg::AudioAccept(acc)) = raw.recv().await.unwrap() {
                    break acc;
                }
            };
            assert!(!acc.accepted);
            assert_eq!(acc.reason, AudioReason::Busy.code());

            // The other direction is independent.
            let (c, d) = establish(&pc, &phone, &mut phone_ev, AUDIO_PC_TO_PHONE).await;
            drop((a, b, c, d));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn the_slot_is_free_again_after_the_session_ends() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let (a, b) = establish(&pc, &phone, &mut phone_ev, AUDIO_PHONE_TO_PC).await;
            assert!(pc.audio_slots().is_busy(AUDIO_PHONE_TO_PC));
            assert!(phone.audio_slots().is_busy(AUDIO_PHONE_TO_PC));
            drop((a, b));
            assert!(!pc.audio_slots().is_busy(AUDIO_PHONE_TO_PC));
            assert!(!phone.audio_slots().is_busy(AUDIO_PHONE_TO_PC));
            let (_a, _b) = establish(&pc, &phone, &mut phone_ev, AUDIO_PHONE_TO_PC).await;
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn bad_parameters_are_refused_before_anything_is_sent() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let phone_id = phone.peer_id();
            let mut bad = req(AUDIO_PHONE_TO_PC);
            bad.sample_rate = 96000;
            let res = pc.open_audio(&phone_id, bad, || {}).await;
            assert!(matches!(res, Err(Error::Protocol(_))));
            let mut mic = req(AUDIO_PC_TO_PHONE);
            mic.source = AUDIO_SOURCE_MIC;
            let res = pc.open_audio(&phone_id, mic, || {}).await;
            assert!(matches!(res, Err(Error::Protocol(_))));
            assert!(!pc.audio_slots().is_busy(AUDIO_PHONE_TO_PC));
            assert!(!pc.audio_slots().is_busy(AUDIO_PC_TO_PHONE));
            // No session was even dialled, so nothing reached the phone.
            let got =
                tokio::time::timeout(Duration::from_millis(500), phone_ev.sessions.recv()).await;
            assert!(got.is_err(), "no connection may have been made");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_hostile_start_is_refused_with_bad_params_by_the_responder() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            for (rate, ch, dir, src) in [
                (96000, 2, 0, 0),
                (48000, 3, 0, 0),
                (48000, 2, 5, 0),
                (48000, 2, 1, AUDIO_SOURCE_MIC),
            ] {
                let mut raw = pc.connect(&phone.peer_id()).await.unwrap();
                raw.send(ControlMsg::AudioStart(AudioStart {
                    id: 5,
                    sample_rate: rate,
                    channels: ch,
                    direction: dir,
                    source: src,
                    resume: false,
                }))
                .await
                .unwrap();
                let served = responder(&phone, &mut phone_ev, Ok(ok_accept())).await;
                assert!(
                    matches!(served, Err(Error::Protocol(_))),
                    "{rate} {ch} {dir} {src}"
                );
                let acc = loop {
                    match raw.recv().await {
                        Ok(Some(ControlMsg::AudioAccept(a))) => break a,
                        Ok(Some(_)) => continue,
                        other => panic!("no reply: {:?}", other.map(|_| ())),
                    }
                };
                assert!(!acc.accepted);
                assert_eq!(acc.reason, AudioReason::BadParams.code());
                assert!(!phone.audio_slots().is_busy(0) && !phone.audio_slots().is_busy(1));
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn stop_from_either_side_ends_both_both_directions() {
            for dir in [AUDIO_PHONE_TO_PC, AUDIO_PC_TO_PHONE] {
                for stopper_is_sender in [true, false] {
                    let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                    let (a, b) = establish(&pc, &phone, &mut phone_ev, dir).await;
                    let (mut tx, mut rx) = by_role(a, b);
                    if stopper_is_sender {
                        tx.stop();
                        assert!(matches!(
                            next_event(&mut tx).await,
                            AudioEvent::Stopped { by_peer: false }
                        ));
                        assert!(matches!(
                            next_event(&mut rx).await,
                            AudioEvent::Stopped { by_peer: true }
                        ));
                    } else {
                        rx.stop();
                        assert!(matches!(
                            next_event(&mut rx).await,
                            AudioEvent::Stopped { by_peer: false }
                        ));
                        assert!(matches!(
                            next_event(&mut tx).await,
                            AudioEvent::Stopped { by_peer: true }
                        ));
                    }
                    assert!(tx.send_frame(frame(1)).is_err(), "no frames after a stop");
                    assert!(rx.recv_frame().await.is_none());
                }
            }
        }

        /// The PC's pattern: press Stop, then let go of the session at once.
        /// The peer must hear "stopped by the peer", never a lost link.
        #[tokio::test(flavor = "multi_thread")]
        async fn stop_then_drop_at_once_still_reads_as_a_peer_stop() {
            for dir in [AUDIO_PHONE_TO_PC, AUDIO_PC_TO_PHONE] {
                for stopper_is_sender in [true, false] {
                    for _ in 0..5 {
                        let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                        let (a, b) = establish(&pc, &phone, &mut phone_ev, dir).await;
                        let (tx, rx) = by_role(a, b);
                        let (stopper, mut other) = if stopper_is_sender {
                            (tx, rx)
                        } else {
                            (rx, tx)
                        };
                        stopper.stop();
                        drop(stopper);
                        assert!(
                            matches!(
                                next_event(&mut other).await,
                                AudioEvent::Stopped { by_peer: true }
                            ),
                            "dir {dir} stopper_is_sender {stopper_is_sender}"
                        );
                    }
                }
            }
        }

        /// Fable review I1 / adversarial I5: the link is back before this side's watchdog fires, so it reads the peer's
        /// close, not silence. Whichever task notices first (control, packets, sending), the end must be a dead link.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_close_after_the_peers_watchdog_ends_the_other_side_as_link_down() {
            for dir in [AUDIO_PHONE_TO_PC, AUDIO_PC_TO_PHONE] {
                for closer_sends in [true, false] {
                    let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                    let (a, b) = establish(&pc, &phone, &mut phone_ev, dir).await;
                    let (tx, rx) = by_role(a, b);
                    let (closer, mut other) = if closer_sends { (tx, rx) } else { (rx, tx) };
                    if !closer_sends {
                        let _ = other.send_frame(frame(1));
                    }
                    closer.close_as_link_down();
                    let ev = next_event(&mut other).await;
                    assert!(
                        matches!(ev, AudioEvent::LinkDown),
                        "dir {dir}, closer sends {closer_sends}: {ev:?}"
                    );
                }
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn dropping_the_receiver_closes_the_session_for_the_sender() {
            for dir in [AUDIO_PHONE_TO_PC, AUDIO_PC_TO_PHONE] {
                let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                let (a, b) = establish(&pc, &phone, &mut phone_ev, dir).await;
                let (mut tx, rx) = by_role(a, b);
                drop(rx);
                assert!(matches!(
                    next_event(&mut tx).await,
                    AudioEvent::Stopped { by_peer: false }
                ));
                assert!(tx.send_frame(frame(1)).is_err());
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn dropping_the_sender_ends_the_stream_for_the_receiver() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let (a, b) = establish(&pc, &phone, &mut phone_ev, AUDIO_PC_TO_PHONE).await;
            let (tx, mut rx) = by_role(a, b);
            drop(tx);
            assert!(matches!(
                next_event(&mut rx).await,
                AudioEvent::Stopped { .. }
            ));
            assert!(rx.recv_frame().await.is_none());
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_slow_consumer_never_stalls_the_sender_and_gets_the_newest_audio() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let (a, b) = establish(&pc, &phone, &mut phone_ev, AUDIO_PHONE_TO_PC).await;
            let (tx, mut rx) = by_role(a, b);
            const N: u32 = 3000; // ~5.7 MB, far over ~300 ms of audio
            let t = Instant::now();
            for i in 0..N {
                tx.send_frame(frame(i)).unwrap();
                if i % 100 == 0 {
                    tokio::task::yield_now().await;
                }
            }
            assert!(
                t.elapsed() < Duration::from_secs(2),
                "send_frame must not block"
            );
            // The consumer only now starts reading: it must reach the last
            // frame, in order, having missed some of the older ones.
            let mut seen = 0u32;
            let mut last = 0;
            let mut prev = None;
            while last != N - 1 {
                let f = next_frame(&mut rx).await;
                if f.samples.iter().all(|&b| b == 0) {
                    continue; // silence for a lost packet (or frame 0)
                }
                last = index(&f);
                if let Some(p) = prev {
                    assert!(last > p, "frames never reorder");
                }
                prev = Some(last);
                seen += 1;
            }
            assert!(seen < N, "old frames were dropped ({seen} of {N})");
        }

        /// A UDP relay between two nodes that can black traffic out and cap
        /// its rate, standing in for a congested 2.4 GHz link.
        struct Impair {
            blackout: std::sync::atomic::AtomicBool,
            /// Bytes per second per direction.
            cap: u64,
            forwarded: std::sync::atomic::AtomicU64,
        }

        struct Bucket {
            tokens: f64,
            at: Instant,
        }

        impl Impair {
            /// Whether this packet survives. Over the cap it is lost, as on a
            /// full radio queue.
            fn pass(&self, bucket: &mut Bucket, len: usize) -> bool {
                use std::sync::atomic::Ordering::Relaxed;
                if self.blackout.load(Relaxed) {
                    return false;
                }
                let now = Instant::now();
                bucket.tokens = (bucket.tokens
                    + now.duration_since(bucket.at).as_secs_f64() * self.cap as f64)
                    .min(self.cap as f64 / 20.0);
                bucket.at = now;
                if bucket.tokens < len as f64 {
                    return false;
                }
                bucket.tokens -= len as f64;
                self.forwarded.fetch_add(len as u64, Relaxed);
                true
            }
        }

        async fn relay(target: u16, cap: u64) -> (u16, Arc<Impair>) {
            use tokio::net::UdpSocket;
            let front = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            let back = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            back.connect(("127.0.0.1", target)).await.unwrap();
            let port = front.local_addr().unwrap().port();
            let imp = Arc::new(Impair {
                blackout: false.into(),
                cap,
                forwarded: 0.into(),
            });
            let client = Arc::new(Mutex::new(None));
            let bucket = || Bucket {
                tokens: 0.0,
                at: Instant::now(),
            };
            {
                let (front, back, imp, client) =
                    (front.clone(), back.clone(), imp.clone(), client.clone());
                let mut b = bucket();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 65_536];
                    while let Ok((n, from)) = front.recv_from(&mut buf).await {
                        *lock(&client) = Some(from);
                        if imp.pass(&mut b, n) {
                            let _ = back.send(&buf[..n]).await;
                        }
                    }
                });
            }
            {
                let imp = imp.clone();
                let mut b = bucket();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 65_536];
                    while let Ok(n) = back.recv(&mut buf).await {
                        let to = *lock(&client);
                        if let (Some(to), true) = (to, imp.pass(&mut b, n)) {
                            let _ = front.send_to(&buf[..n], to).await;
                        }
                    }
                });
            }
            (port, imp)
        }

        /// The user's bug: after a Wi-Fi stall the PC kept playing old audio
        /// for many seconds. A 3 s blackout on a link only a little faster
        /// than the audio must not leave a backlog behind it.
        #[tokio::test(flavor = "multi_thread")]
        async fn audio_is_current_again_right_after_a_blackout() {
            // Under 200 KB relayed, the nodes found a direct path and the stream missed the impaired link: run it
            // again. That run's audio must live too.
            for _ in 0..5 {
                if audio_through_a_blackout().await > 200_000 {
                    return;
                }
            }
            panic!("the audio must really cross the relay");
        }

        /// One run; the bytes that crossed the impaired link.
        async fn audio_through_a_blackout() -> u64 {
            use std::sync::atomic::Ordering::Relaxed;
            const STEREO_5MS: usize = 960;
            let (pc, mut pc_ev, pc_store) = super::node(61, "PC").await;
            let (phone, mut phone_ev, _) = super::node(62, "Phone").await;
            let (h, j, _, _) = super::pair(&pc, &mut pc_ev, &phone, true, true).await;
            assert!(h.is_ok() && j.is_ok());
            // 192 KB/s of audio over a 280 KB/s link.
            let (port, imp) = relay(phone.port(), 280_000).await;
            let mut p = lock(&pc_store).get(&phone.peer_id()).unwrap();
            p.addrs = vec![format!("127.0.0.1:{port}")];
            lock(&pc_store).pin(p);
            // A fresh endpoint with the same identity: the old one remembers
            // the phone's real address from pairing and would dial around
            // the relay.
            drop(pc_ev);
            pc.shutdown().await;
            let (pc, _pc_ev) = Node::bind(
                &Identity::from_seed([61; 32]),
                pc_store.clone(),
                NodeConfig {
                    device_name: "PC".into(),
                    port: None,
                    discovery_port: None,
                    tuning: Default::default(),
                },
            )
            .await
            .unwrap();

            let (a, b) = establish(&pc, &phone, &mut phone_ev, AUDIO_PHONE_TO_PC).await;
            let (tx, mut rx) = by_role(a, b);
            let began = Instant::now();
            let sender = tokio::spawn(async move {
                let mut i = 0u32;
                let mut tick = tokio::time::interval(Duration::from_millis(5));
                while began.elapsed() < Duration::from_secs(13) {
                    tick.tick().await;
                    let mut f = vec![1u8; STEREO_5MS];
                    f[..4].copy_from_slice(&i.to_le_bytes());
                    f[4..8].copy_from_slice(&(began.elapsed().as_millis() as u32).to_le_bytes());
                    if tx.send_frame(f).is_err() {
                        break;
                    }
                    i += 1;
                }
                tx
            });
            let (mut worst_before, mut worst_after, mut after) = (0u32, 0u32, 0u32);
            tokio::time::sleep(Duration::from_secs(2)).await;
            imp.blackout.store(true, Relaxed);
            let lifted = tokio::spawn({
                let imp = imp.clone();
                async move {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    imp.blackout.store(false, Relaxed);
                }
            });
            // From 1 s after the blackout (t = 6 s), every frame must be recent.
            while began.elapsed() < Duration::from_secs(12) {
                let Ok(Some(f)) =
                    tokio::time::timeout(Duration::from_millis(500), rx.recv_frame()).await
                else {
                    continue;
                };
                if f.samples.iter().all(|&b| b == 0) {
                    continue; // silence for a lost packet
                }
                let sent = u32::from_le_bytes(f.samples[4..8].try_into().unwrap());
                let now = began.elapsed().as_millis() as u32;
                let age = now.saturating_sub(sent);
                if now < 2_000 {
                    worst_before = worst_before.max(age);
                } else if now >= 6_000 {
                    worst_after = worst_after.max(age);
                    after += 1;
                }
            }
            lifted.await.unwrap();
            let forwarded = imp.forwarded.load(Relaxed);
            drop(sender);
            eprintln!(
                "blackout: worst age before {worst_before} ms, after {worst_after} ms,                  {after} frames after, {forwarded} bytes relayed"
            );
            assert!(after > 50, "audio must flow again after the blackout");
            assert!(
                worst_after < 400,
                "audio was {worst_after} ms old a second after the blackout"
            );
            forwarded
        }

        /// Raw responder for hostile-peer tests: accepts with `accept` itself.
        async fn raw_responder(ev: &mut NodeEvents, accept: AudioAccept) -> Session {
            let mut s = ev.sessions.recv().await.unwrap();
            loop {
                if let Some(ControlMsg::AudioStart(st)) = s.recv().await.unwrap() {
                    let mut acc = accept;
                    acc.id = st.id;
                    s.send(ControlMsg::AudioAccept(acc)).await.unwrap();
                    return s;
                }
            }
        }

        fn opus_accept() -> AudioAccept {
            AudioAccept {
                codec: pb_protocol::control::AUDIO_CODEC_OPUS,
                ..ok_accept()
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn an_opus_session_keeps_packets_whole_and_marks_a_lost_one_empty() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let phone_id = phone.peer_id();
            let (a, b) = tokio::join!(
                pc.open_audio(&phone_id, req(AUDIO_PHONE_TO_PC), || {}),
                responder(&phone, &mut phone_ev, Ok(opus_accept())),
            );
            let (tx, mut rx) = by_role(a.unwrap(), b.unwrap());
            assert_eq!(rx.accept.codec, pb_protocol::control::AUDIO_CODEC_OPUS);
            // An odd size: PCM would refuse it.
            tx.send_frame(vec![5u8; 401]).unwrap();
            assert_eq!(next_frame(&mut rx).await.samples, vec![5u8; 401]);
            assert!(tx.send_frame(Vec::new()).is_err(), "empty is not a packet");
            assert!(tx.send_frame(vec![0; 1276]).is_err(), "over the Opus limit");
            drop(tx);

            // Sequence 0 was the packet above; 1 is lost, 2 arrives.
            let (pc2, _e, phone2, mut phone_ev2) = paired().await;
            let id2 = phone2.peer_id();
            let (view, raw) = tokio::join!(
                pc2.open_audio(&id2, req(AUDIO_PHONE_TO_PC), || {}),
                raw_responder(&mut phone_ev2, opus_accept()),
            );
            let mut view = view.unwrap();
            raw.conn
                .send_datagram(encode_packet(0, 0, &[1, 2, 3]).into())
                .unwrap();
            assert_eq!(next_frame(&mut view).await.samples, vec![1, 2, 3]);
            raw.conn
                .send_datagram(encode_packet(2, 0, &[7]).into())
                .unwrap();
            assert!(
                next_frame(&mut view).await.samples.is_empty(),
                "the lost packet, for the decoder to conceal"
            );
            assert_eq!(next_frame(&mut view).await.samples, vec![7]);
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn malformed_packets_are_violations() {
            let bad: [Vec<u8>; 3] = [vec![1u8; 3], vec![1u8; 8], vec![1u8; 8 + 6]];
            for packet in bad {
                let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                let phone_id = phone.peer_id();
                let (view, raw) = tokio::join!(
                    pc.open_audio(&phone_id, req(AUDIO_PHONE_TO_PC), || {}),
                    raw_responder(&mut phone_ev, ok_accept()),
                );
                let mut view = view.unwrap();
                raw.conn
                    .send_datagram(encode_packet(0, 0, &frame(4)).into())
                    .unwrap();
                assert_eq!(index(&next_frame(&mut view).await), 4);
                let len = packet.len();
                raw.conn.send_datagram(packet.into()).unwrap();
                assert!(
                    matches!(next_event(&mut view).await, AudioEvent::Violation(_)),
                    "packet of {len} bytes"
                );
                assert!(view.recv_frame().await.is_none());
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn the_peer_going_away_ends_the_sender_and_refuses_frames() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let phone_id = phone.peer_id();
            let (view, raw) = tokio::join!(
                pc.open_audio(&phone_id, req(AUDIO_PC_TO_PHONE), || {}),
                raw_responder(&mut phone_ev, ok_accept()),
            );
            let mut view = view.unwrap();
            raw.conn.close(0u32.into(), b"gone");
            let ev = next_event(&mut view).await;
            assert!(
                matches!(
                    ev,
                    AudioEvent::Stopped { by_peer: false } | AudioEvent::WriteFailed(_)
                ),
                "{ev:?}"
            );
            assert!(view.send_frame(frame(0)).is_err());
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_hostile_accept_is_rejected() {
            let bad_accepts = [
                AudioAccept {
                    sample_rate: 96000,
                    ..ok_accept()
                },
                AudioAccept {
                    channels: 6,
                    ..ok_accept()
                },
                AudioAccept {
                    sample_rate: 0,
                    channels: 0,
                    ..ok_accept()
                },
            ];
            for bad in bad_accepts {
                let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
                let phone_id = phone.peer_id();
                let (res, _raw) = tokio::join!(
                    pc.open_audio(&phone_id, req(AUDIO_PHONE_TO_PC), || {}),
                    raw_responder(&mut phone_ev, bad.clone()),
                );
                assert!(matches!(res, Err(Error::Protocol(_))), "{bad:?}");
                assert!(!pc.audio_slots().is_busy(AUDIO_PHONE_TO_PC));
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn an_unknown_reason_code_reads_as_declined() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let phone_id = phone.peer_id();
            let (res, _raw) = tokio::join!(
                pc.open_audio(&phone_id, req(AUDIO_PHONE_TO_PC), || {}),
                raw_responder(
                    &mut phone_ev,
                    AudioAccept {
                        accepted: false,
                        reason: 99,
                        ..ok_accept()
                    }
                ),
            );
            assert!(matches!(res, Err(Error::Declined)));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn an_old_peer_without_the_audio_capability_fails_fast() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let mut s = pc.connect(&phone.peer_id()).await.unwrap();
            let mut theirs = phone_ev.sessions.recv().await.unwrap();
            s.remote_hello.capabilities = vec!["clipboard".into()];
            let t = Instant::now();
            let res = request_audio(s, req(AUDIO_PHONE_TO_PC), pc.audio_slots(), || {}).await;
            assert!(matches!(res, Err(Error::Unsupported)));
            assert!(
                t.elapsed() < Duration::from_secs(2),
                "must not wait for a reply"
            );
            assert!(!pc.audio_slots().is_busy(AUDIO_PHONE_TO_PC));
            // Nothing was sent: the next thing the phone sees is the close.
            assert!(!matches!(
                theirs.recv().await,
                Ok(Some(ControlMsg::AudioStart(_)))
            ));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn this_build_announces_the_audio_capability() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            let s = pc.connect(&phone.peer_id()).await.unwrap();
            let theirs = phone_ev.sessions.recv().await.unwrap();
            assert!(theirs.remote_hello.supports(pb_protocol::CAP_AUDIO));
            assert!(s.remote_hello.supports(pb_protocol::CAP_AUDIO));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn an_unknown_control_tag_mid_session_does_not_end_the_audio_session() {
            let (pc, _pc_ev, phone, mut phone_ev) = paired().await;
            // The requester here is hand-driven, so we can inject raw frames.
            let mut raw_pc = pc.connect(&phone.peer_id()).await.unwrap();
            let mut st = req(AUDIO_PC_TO_PHONE);
            st.id = 9;
            raw_pc.send(ControlMsg::AudioStart(st)).await.unwrap();
            let served = tokio::spawn({
                let phone = phone.clone();
                async move {
                    let mut s = phone_ev.sessions.recv().await.unwrap();
                    let st = loop {
                        if let Some(ControlMsg::AudioStart(st)) = s.recv().await.unwrap() {
                            break st;
                        }
                    };
                    serve_audio(s, st, Ok(ok_accept()), phone.audio_slots()).await
                }
            });
            loop {
                if let Some(ControlMsg::AudioAccept(a)) = raw_pc.recv().await.unwrap() {
                    assert!(a.accepted);
                    break;
                }
            }
            let mut phone_side = served.await.unwrap().unwrap();

            // A tag only a newer peer knows, in a valid frame on the control stream.
            let mut body = Vec::new();
            prost::encoding::uint32::encode(99, &1, &mut body);
            let mut frame_bytes = (body.len() as u32).to_le_bytes().to_vec();
            frame_bytes.extend_from_slice(&body);
            raw_pc
                .send
                .lock()
                .await
                .write_all(&frame_bytes)
                .await
                .unwrap();

            // The session still carries audio, and an AudioStop still ends it.
            raw_pc
                .conn
                .send_datagram(encode_packet(0, 0, &[7u8; 8]).into())
                .unwrap();
            assert_eq!(next_frame(&mut phone_side).await.samples, vec![7u8; 8]);
            raw_pc
                .send(ControlMsg::AudioStop(AudioStop { id: 9 }))
                .await
                .unwrap();
            assert!(matches!(
                next_event(&mut phone_side).await,
                AudioEvent::Stopped { by_peer: true }
            ));
        }
    }
}

fn test_config(port: Option<u16>, discovery_port: Option<u16>) -> NodeConfig {
    NodeConfig {
        device_name: "PC".into(),
        port,
        discovery_port,
        tuning: Default::default(),
    }
}

#[test]
fn bind_attempts_fall_back_to_any_port() {
    assert_eq!(bind_attempts(Some(47200)), vec![Some(47200), None]);
    assert_eq!(bind_attempts(None), vec![None]);
}

/// Part 5 C3: a dial that never connected used to read as `Timeout`, which the PC words "didn't answer" (as if the
/// phone had been asked and stayed silent). It is its own error, so the message can say the phone was not reached.
#[tokio::test]
async fn a_dial_that_never_connects_is_unreachable_not_a_timeout() {
    let (pc, _pc_ev, _s1) = node(71, "pc").await;
    let (phone, _ph_ev, _s2) = node(72, "phone").await;
    // The phone's identity, but an address where nothing listens (a port that was free a moment ago).
    let dead = {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        s.local_addr().unwrap().port()
    };
    let err = pc
        .dial_for(
            phone.peer_id(),
            &[format!("127.0.0.1:{dead}")],
            SESSION_ALPN,
            std::time::Duration::from_millis(600),
        )
        .await
        .expect_err("nothing listens there");
    assert!(matches!(err, Error::Unreachable), "{err:?}");
}

/// A Windows excluded port range (Hyper-V, WSL) or another app may hold Relay's fixed port.
#[tokio::test]
async fn node_starts_when_its_port_is_taken() {
    let held = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
    let (n, _ev) = Node::bind_or_any(
        &Identity::from_seed([61; 32]),
        store,
        test_config(Some(port), None),
    )
    .await
    .expect("a taken port must not stop the node");
    assert_ne!(n.port(), port);
    assert_ne!(n.port(), 0);
}

#[tokio::test]
async fn discovery_reports_a_taken_port() {
    let held = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let taken = held.local_addr().unwrap().port();
    let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
    let (n, _ev) = Node::bind_or_any(
        &Identity::from_seed([62; 32]),
        store,
        test_config(None, Some(taken)),
    )
    .await
    .unwrap();
    assert!(
        !n.discovery_active(),
        "the discovery port is held by someone else"
    );
    drop(held);
    let free = std::net::UdpSocket::bind("0.0.0.0:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
    let (m, _ev) = Node::bind_or_any(
        &Identity::from_seed([63; 32]),
        store,
        test_config(None, Some(free)),
    )
    .await
    .unwrap();
    assert!(m.discovery_active());
}

// ---- Keeping the audio listenable through a Wi-Fi stall (measured 2026-11-05) ----

/// The phone sends Opus, about 408 bytes every 20 ms. A stall used to leave 20 KiB (a full second)
/// of it queued, and the sender's guard then kept the oldest audio and skipped the newest. With a
/// small buffer QUIC drops the oldest by itself, so what leaves after a stall is recent.
#[test]
fn the_phone_queues_a_short_stretch_of_opus_and_the_pc_keeps_room_for_pcm() {
    use crate::tuning::*;
    let packets = OPUS_DATAGRAM_BUFFER / OPUS_TYPICAL_PACKET;
    assert!((4..=8).contains(&packets), "{packets} packets of 20 ms");
    assert_eq!(datagram_send_buffer_for(true), OPUS_DATAGRAM_BUFFER);
    assert_eq!(datagram_send_buffer_for(false), DATAGRAM_SEND_BUFFER);
    assert_eq!(
        Tuning::default().datagram_send_buffer,
        datagram_send_buffer_for(cfg!(target_os = "android"))
    );
}

/// QUIC charges every queued datagram some memory of its own against the buffer (noq 1.4.0 on), so the packets it
/// really keeps are counted here. One thread and no await between the sends: nothing leaves while they queue.
#[tokio::test]
async fn the_phones_buffer_keeps_seven_opus_packets() {
    use crate::tuning::*;
    let (pc, mut pc_ev, _s1) = node(73, "pc").await;
    let mut config = test_config(None, None);
    config.tuning.datagram_send_buffer = OPUS_DATAGRAM_BUFFER;
    let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
    let (phone, _ph_ev) = Node::bind(&Identity::from_seed([74; 32]), store, config)
        .await
        .unwrap();
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok());
    let s = phone.connect(&pc.peer_id()).await.unwrap();
    // What an empty buffer reports is its size less one packet's charge.
    let empty = s.conn.datagram_send_buffer_space();
    for _ in 0..20 {
        s.conn
            .send_datagram(vec![0u8; OPUS_TYPICAL_PACKET].into())
            .unwrap();
    }
    let queued = empty - s.conn.datagram_send_buffer_space();
    assert_eq!(queued / OPUS_TYPICAL_PACKET, 7, "{queued} bytes queued");
}

#[test]
fn a_small_buffer_never_reaches_the_guard_that_skips_the_newest_frame() {
    const { assert!(crate::tuning::OPUS_DATAGRAM_BUFFER <= crate::audio::OPUS_SEND_BACKLOG) };
}

#[test]
fn the_backlog_is_measured_against_the_largest_free_space_seen() {
    let capacity = std::sync::atomic::AtomicUsize::new(0);
    assert_eq!(crate::audio::send_backlog(&capacity, 3072), 0);
    assert_eq!(crate::audio::send_backlog(&capacity, 1024), 2048);
    assert_eq!(crate::audio::send_backlog(&capacity, 3072), 0);
    assert_eq!(crate::audio::send_backlog(&capacity, 0), 3072);
}

#[test]
fn the_sender_reports_its_peak_backlog_and_what_it_skipped_since_the_last_read() {
    let c = crate::audio::TxCounters::default();
    c.note_backlog(100);
    c.note_backlog(900);
    c.note_backlog(300);
    c.note_skipped();
    c.note_skipped();
    assert_eq!(c.take_peak_backlog(), 900);
    assert_eq!(c.skipped(), 2);
    assert_eq!(c.take_peak_backlog(), 0, "each read starts over");
}

/// The share ended at 22:33:41 after a Wi-Fi outage of about 45 s: the control channel's 15 s
/// watchdog and QUIC's 30 s idle timeout both gave up before the link came back.
#[test]
fn audio_waits_out_a_wi_fi_stall_and_the_connection_outlasts_that() {
    assert_eq!(
        DEFAULT_WATCHDOG,
        HEARTBEAT * 3,
        "other sessions keep their limit"
    );
    assert!(
        AUDIO_WATCHDOG >= Duration::from_secs(40),
        "{AUDIO_WATCHDOG:?}"
    );
    assert!(
        crate::tuning::IDLE_TIMEOUT >= AUDIO_WATCHDOG + HEARTBEAT * 3,
        "the connection must still be there when the watchdog gives up"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_waits_for_a_silent_peer_as_long_as_it_is_told_to() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let s = phone.connect(&pc.peer_id()).await.unwrap();
    assert_eq!(
        s.remote_hello.capabilities,
        pb_protocol::local_capabilities()
    );
    let out = phone.connect(&pc.peer_id()).await.unwrap();
    let mut held = pc_ev.sessions.recv().await.unwrap();
    held.set_watchdog(Duration::from_secs(3));
    out.heartbeat.abort();
    let started = Instant::now();
    let end = held.recv().await;
    assert!(matches!(end, Err(Error::Timeout)), "{end:?}");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(2_500) && waited < Duration::from_secs(6),
        "{waited:?}"
    );
    drop(out);
}

#[tokio::test(flavor = "multi_thread")]
async fn telling_the_node_the_network_changed_leaves_it_working() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    phone.network_changed().await;
    let s = tokio::time::timeout(Duration::from_secs(10), phone.connect(&pc.peer_id())).await;
    assert!(matches!(s, Ok(Ok(_))), "{:?}", s.map(|r| r.map(|_| ())));
}

#[tokio::test(flavor = "multi_thread")]
async fn session_announces_the_local_capabilities() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let s = phone.connect(&pc.peer_id()).await.unwrap();
    assert_eq!(
        s.remote_hello.capabilities,
        pb_protocol::local_capabilities()
    );
}

/// M3.8: a phone still on Relay 0.2.0 sends a `Hello` with fields 1-3 only. With fields 4 and 5 at their
/// defaults this encodes to exactly those bytes (`this_hello_reads_as_0_2_0` in pb-protocol pins that).
#[tokio::test(flavor = "multi_thread")]
async fn a_0_2_0_peer_still_talks() {
    let (pc, mut pc_ev, _) = node(1, "PC").await;
    let (phone, _pev, _) = node(2, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let conn = phone
        .dial(pc.peer_id(), &loopback(&pc), SESSION_ALPN)
        .await
        .unwrap();
    let (mut send, recv) = conn.open_bi().await.unwrap();
    let old = Hello {
        protocol_version: 0,
        device_name: "Phone".into(),
        capabilities: vec!["clipboard".into(), pb_protocol::CAP_AUDIO.into()],
        min_compatible: 0,
        app_version: String::new(),
        unix_time: 0,
    };
    write_frame(&mut send, &Control::from(ControlMsg::Hello(old)))
        .await
        .unwrap();
    let mut inc = tokio::time::timeout(Duration::from_secs(5), pc_ev.sessions.recv())
        .await
        .expect("the PC accepts a 0.2.0 phone")
        .unwrap();
    assert_eq!(inc.remote_hello.app_version, "");
    // Phone to PC.
    write_frame(
        &mut send,
        &Control::from(ControlMsg::ClipboardText(ClipboardText {
            text: "from 0.2.0".into(),
            sensitive: false,
        })),
    )
    .await
    .unwrap();
    match inc.recv().await.unwrap() {
        Some(ControlMsg::ClipboardText(c)) => assert_eq!(c.text, "from 0.2.0"),
        other => panic!("unexpected {other:?}"),
    }
    // PC to phone: the old side skips the PC's Hello and heartbeats, then reads the text.
    inc.send(ControlMsg::ClipboardText(ClipboardText {
        text: "to 0.2.0".into(),
        sensitive: false,
    }))
    .await
    .unwrap();
    let mut recv = FrameReader::new(recv);
    let got = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(Control {
                msg: Some(ControlMsg::ClipboardText(c)),
            }) = recv.next::<Control>().await.unwrap()
            {
                break c.text;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(got, "to 0.2.0");
}

mod link {
    use pb_protocol::control::DeviceState;

    use super::*;
    use crate::presence::Link;

    /// Serves every session the PC receives like the tray does: reads it until it ends.
    fn serve(mut ev: NodeEvents) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(mut s) = ev.sessions.recv().await {
                tokio::spawn(async move { while let Ok(Some(_)) = s.recv().await {} });
            }
        })
    }

    async fn paired(a: u8, b: u8) -> (Node, Node, tokio::task::JoinHandle<()>) {
        let (pc, mut pc_ev, _) = node(a, "PC").await;
        let (phone, phone_ev, _) = node(b, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
        // Let the pairing connection finish before looking.
        tokio::time::sleep(Duration::from_millis(300)).await;
        // The phone takes its sessions too, as the app does: one nobody takes is closed at once.
        serve(phone_ev);
        let served = serve(pc_ev);
        (pc, phone, served)
    }

    async fn until(what: &str, f: impl Fn() -> bool) {
        let ok = tokio::time::timeout(Duration::from_secs(5), async {
            while !f() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .is_ok();
        assert!(ok, "timed out waiting for {what}");
    }

    fn battery(percent: u32) -> DeviceState {
        DeviceState {
            battery: Some(percent),
            notifications: Some(true),
            ..Default::default()
        }
    }

    fn network(name: &str) -> DeviceState {
        DeviceState {
            network: Some(name.into()),
            battery: Some(55),
            charging: true,
            notifications: None,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn device_state_goes_both_ways_on_the_link() {
        let (pc, phone, _served) = paired(61, 62).await;
        let (pc_id, phone_id) = (pc.peer_id(), phone.peer_id());
        phone.set_device_state(&pc_id, battery(80));
        pc.set_device_state(&phone_id, network("Campus WiFi"));
        phone.set_link_wanted(true);
        until("each has the other's", || {
            pc.device_state(&phone_id) == Some(battery(80))
                && phone.device_state(&pc_id) == Some(network("Campus WiFi"))
        })
        .await;
        phone.set_device_state(&pc_id, battery(79));
        until("the change", || {
            pc.device_state(&phone_id) == Some(battery(79))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_older_peer_is_never_sent_device_state() {
        let (pc, phone, _served) = paired(63, 64).await;
        phone.set_device_state(&pc.peer_id(), battery(80));
        let mut s = phone.connect(&pc.peer_id()).await.unwrap();
        s.remote_hello.capabilities.clear();
        s.share_state();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(pc.states_received(), 0);
        assert_eq!(pc.device_state(&phone.peer_id()), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hostile_network_name_is_cleaned() {
        let (pc, phone, _served) = paired(65, 66).await;
        let name = format!("Campus\u{202e}\nWiFi {}", "x".repeat(200));
        let mut said = network(&name);
        said.battery = Some(101);
        pc.set_device_state(&phone.peer_id(), said);
        phone.set_link_wanted(true);
        until("the PC's state", || {
            phone.device_state(&pc.peer_id()).is_some()
        })
        .await;
        let got = phone.device_state(&pc.peer_id()).unwrap();
        assert_eq!(
            got.network.as_deref(),
            Some(format!("Campus WiFi {}", "x".repeat(20)).as_str())
        );
        assert_eq!(got.battery, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn device_state_is_forgotten_when_the_link_ends() {
        let (pc, phone, _served) = paired(67, 68).await;
        let (pc_id, phone_id) = (pc.peer_id(), phone.peer_id());
        pc.set_device_state(&phone_id, network("Campus WiFi"));
        phone.set_link_wanted(true);
        until("each has the other's", || {
            pc.device_state(&phone_id).is_some() && phone.device_state(&pc_id).is_some()
        })
        .await;
        phone.set_link_wanted(false);
        until("both forgot", || {
            pc.device_state(&phone_id).is_none() && phone.device_state(&pc_id).is_none()
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_burst_of_changes_sends_the_newest_once() {
        let (pc, phone, _served) = paired(69, 70).await;
        let (pc_id, phone_id) = (pc.peer_id(), phone.peer_id());
        phone.set_device_state(&pc_id, battery(1));
        phone.set_link_wanted(true);
        until("the first", || {
            pc.device_state(&phone_id) == Some(battery(1))
        })
        .await;
        let before = pc.states_received();
        for percent in 10..=20 {
            phone.set_device_state(&pc_id, battery(percent));
        }
        until("the newest", || {
            pc.device_state(&phone_id) == Some(battery(20))
        })
        .await;
        tokio::time::sleep(crate::link::STATE_EVERY * 2).await;
        assert_eq!(pc.states_received(), before + 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_link_opens_while_wanted_and_closes_idle() {
        let (pc, phone, _served) = paired(51, 52).await;
        phone.set_link_wanted(true);
        until("Connected on both", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
                && link_of(&pc, &phone.peer_id()) == Link::Connected
        })
        .await;
        phone.set_link_wanted(false);
        until("Ready on both after an idle close", || {
            link_of(&phone, &pc.peer_id()) == Link::Ready
                && link_of(&pc, &phone.peer_id()) == Link::Ready
        })
        .await;
        until("no task left", || phone.link_tasks() == 0).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_link_and_no_task_while_unwanted() {
        let (pc, phone, _served) = paired(53, 54).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(phone.link_tasks(), 0);
        assert_eq!(phone.link_dials(), 0);
        assert_ne!(link_of(&pc, &phone.peer_id()), Link::Connected);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn going_away_reads_away_and_is_not_retried() {
        let (pc, phone, _served) = paired(55, 56).await;
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
        })
        .await;
        pc.set_away(Some(b"paused"));
        until("Away", || link_of(&phone, &pc.peer_id()) == Link::Away).await;
        let dials = phone.link_dials();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            phone.link_dials(),
            dials,
            "a peer that is away is not asked again by itself"
        );
        assert_eq!(link_of(&phone, &pc.peer_id()), Link::Away);
    }

    /// Back from a pause the PC makes contact (here a session to the phone; in the app a discovery probe): the
    /// waiting link dials at once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_contact_from_the_pc_brings_a_waiting_link_back() {
        let (pc, phone, _served) = paired(57, 58).await;
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
        })
        .await;
        pc.set_away(Some(b"paused"));
        until("Away", || link_of(&phone, &pc.peer_id()) == Link::Away).await;
        pc.set_away(None);
        let s = pc.connect(&phone.peer_id()).await.unwrap();
        let _ = s.finish().await;
        until("Connected again", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_lost_link_retries_twice_then_waits_for_a_kick() {
        let (pc, phone, _served) = paired(59, 60).await;
        // The PC is gone without a word (its endpoint closed, so nothing answers).
        pc.inner.endpoint.close().await;
        phone.set_link_wanted(true);
        until("three dials", || phone.link_dials() >= 3).await;
        // The third dial ends (it may take its whole cap), then nothing more happens by itself.
        tokio::time::sleep(crate::link::LINK_DIAL + Duration::from_millis(400)).await;
        assert_eq!(
            phone.link_dials(),
            3,
            "after the third failure it waits for an event"
        );
        assert_eq!(link_of(&phone, &pc.peer_id()), Link::CantReach);
        phone.kick_links();
        until("a fourth dial after the kick", || phone.link_dials() >= 4).await;
    }

    /// Audit a4: contacts that arrived while the link was up must not count as new events afterwards.
    #[tokio::test(flavor = "multi_thread")]
    async fn contacts_from_before_do_not_wake_a_waiting_link() {
        let (pc, phone, _served) = paired(70, 71).await;
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
        })
        .await;
        // Three sessions from the PC while the link is up: three contacts queue on the phone.
        for _ in 0..3 {
            let s = pc.connect(&phone.peer_id()).await.unwrap();
            let _ = s.finish().await;
        }
        let dials = phone.link_dials();
        pc.set_away(Some(b"paused"));
        until("Away", || link_of(&phone, &pc.peer_id()) == Link::Away).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(phone.link_dials(), dials, "old contacts woke the link");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unpair_ends_the_link() {
        let (pc, phone, _served) = paired(61, 62).await;
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
        })
        .await;
        assert!(phone.unpair(&pc.peer_id()));
        until("no task left", || phone.link_tasks() == 0).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_quick_off_on_leaves_one_link() {
        let (pc, phone, _served) = paired(63, 64).await;
        phone.set_link_wanted(true);
        phone.set_link_wanted(false);
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&pc, &phone.peer_id()) == Link::Connected
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(phone.link_tasks(), 1);
        assert_eq!(phone.connected_peers(), vec![pc.peer_id()]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_frees_the_port_with_a_link_wanted() {
        let (pc, phone, _served) = paired(65, 66).await;
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
        })
        .await;
        let port = phone.port();
        phone.shutdown().await;
        drop(phone);
        assert!(
            port_comes_free(port).await,
            "a link task still holds the port"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_unreachable_pc_does_not_delay_the_other() {
        let (pc_a, mut a_ev, _) = node(67, "PC A").await;
        let (pc_b, mut b_ev, _) = node(68, "PC B").await;
        let (phone, _phone_ev, _) = node(69, "Phone").await;
        let (h, j, _, _) = pair(&pc_a, &mut a_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        let (h, j, _, _) = pair(&pc_b, &mut b_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _served = serve(a_ev);
        pc_b.inner.endpoint.close().await;
        phone.set_link_wanted(true);
        let t = std::time::Instant::now();
        until("PC A Connected", || {
            link_of(&phone, &pc_a.peer_id()) == Link::Connected
        })
        .await;
        assert!(t.elapsed() < crate::link::LINK_DIAL, "PC A waited for PC B");
    }

    /// Review M2: network changes while the link was up are old news once the PC says it is going away.
    #[tokio::test(flavor = "multi_thread")]
    async fn kicks_taken_while_linked_do_not_redial_a_pc_that_went_away() {
        let (pc, phone, _served) = paired(72, 73).await;
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
        })
        .await;
        for _ in 0..3 {
            phone.kick_links();
        }
        let dials = phone.link_dials();
        pc.set_away(Some(b"paused"));
        until("Away", || link_of(&phone, &pc.peer_id()) == Link::Away).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            phone.link_dials(),
            dials,
            "old kicks redialed a PC that is away"
        );
    }

    /// Review M3: the screen going off ends a link dial at once (no dial runs on with the screen off).
    #[tokio::test(flavor = "multi_thread")]
    async fn switching_the_link_off_ends_a_dial_in_flight() {
        let (pc, phone, _served) = paired(74, 75).await;
        pc.inner.endpoint.close().await;
        phone.set_link_wanted(true);
        until("a dial started", || phone.link_dials() >= 1).await;
        phone.set_link_wanted(false);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(
            phone.link_tasks(),
            0,
            "the dial ran on after the link was switched off"
        );
    }

    /// Review M4: however fast the screen flickers, a wanted link always has its task.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_flicker_never_leaves_a_wanted_link_without_a_task() {
        let (pc, phone, _served) = paired(76, 77).await;
        for _ in 0..300 {
            phone.set_link_wanted(true);
            phone.set_link_wanted(false);
            tokio::task::yield_now().await;
        }
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&pc, &phone.peer_id()) == Link::Connected
        })
        .await;
        assert_eq!(phone.link_tasks(), 1);
    }

    /// Review M5/a5: switching Relay off with a link held tells the PC it is going away (not an ordinary close).
    #[tokio::test(flavor = "multi_thread")]
    async fn switching_relay_off_reads_away_with_a_link_held() {
        let (pc, phone, _served) = paired(78, 79).await;
        phone.set_link_wanted(true);
        until("Connected", || {
            link_of(&pc, &phone.peer_id()) == Link::Connected
        })
        .await;
        phone.shutdown().await;
        until("Away on the PC", || {
            link_of(&pc, &phone.peer_id()) == Link::Away
        })
        .await;
    }

    /// Ruling P4 (measurement, not a check): two nodes on loopback, the phone's link held for `PB_LINK_COST_SECS`
    /// (default 120) seconds. Run alone and compare the process CPU time with `link_cost_none`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn link_cost_held() {
        link_cost(true).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn link_cost_none() {
        link_cost(false).await;
    }

    async fn link_cost(held: bool) {
        let (pc, phone, _served) = paired(84, 85).await;
        if held {
            phone.set_link_wanted(true);
            until("Connected", || {
                link_of(&pc, &phone.peer_id()) == Link::Connected
            })
            .await;
        }
        let secs = std::env::var("PB_LINK_COST_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(120);
        tokio::time::sleep(Duration::from_secs(secs)).await;
        if held {
            assert_eq!(link_of(&pc, &phone.peer_id()), Link::Connected);
        }
    }

    /// Review b8: a quick check of a peer that is off reads Can't reach (not the Ready from before).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_quick_check_of_a_peer_that_is_off_reads_cant_reach() {
        let (pc, phone, _served) = paired(82, 83).await;
        phone.inner.endpoint.close().await;
        assert!(pc
            .check_peer(&phone.peer_id(), Duration::from_millis(600))
            .await
            .is_err());
        assert_eq!(link_of(&pc, &phone.peer_id()), Link::CantReach);
    }

    /// Review a8: a session the peer ended on purpose says how (the PC's log read "connection lost" for an idle link).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_knows_how_the_peer_ended_it() {
        let (pc, mut pc_ev, _) = node(86, "PC").await;
        let (phone, _phone_ev, _) = node(87, "Phone").await;
        let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
        assert!(h.is_ok() && j.is_ok());
        tokio::time::sleep(Duration::from_millis(300)).await;
        phone.set_link_wanted(true);
        let mut s = tokio::time::timeout(Duration::from_secs(5), pc_ev.sessions.recv())
            .await
            .unwrap()
            .unwrap();
        // Held on the phone's side too (not a dial still finishing, which switching off would simply drop).
        until("Connected on the phone", || {
            link_of(&phone, &pc.peer_id()) == Link::Connected
        })
        .await;
        phone.set_link_wanted(false);
        while let Ok(Some(_)) = s.recv().await {}
        s.closed().await;
        assert_eq!(
            s.end_word(),
            Some("went idle"),
            "{:?}",
            s.conn.close_reason()
        );
    }

    /// Seen on the device 2026-12-01: the phone came back to Wi-Fi and the link stayed down for two hours. A wanted
    /// link that is down keeps trying on a slow timer, whatever events were missed (ruling P13).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_wanted_link_that_is_down_keeps_trying_without_any_event() {
        let (pc, phone, _served) = paired(88, 89).await;
        pc.inner.endpoint.close().await;
        phone.set_link_wanted(true);
        until("three dials", || phone.link_dials() >= 3).await;
        let three = phone.link_dials();
        tokio::time::sleep(
            crate::link::LINK_DIAL + crate::link::STEADY + Duration::from_millis(500),
        )
        .await;
        assert!(
            phone.link_dials() > three,
            "the link waited for an event that never came"
        );
    }

    /// A network change starts the retry schedule over (ruling P14): a dial that fails just after it is tried again
    /// soon, not left to the slow timer.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_kick_after_three_failures_retries_on_the_full_schedule() {
        let (pc, phone, _served) = paired(90, 91).await;
        pc.inner.endpoint.close().await;
        phone.set_link_wanted(true);
        until("three dials", || phone.link_dials() >= 3).await;
        tokio::time::sleep(crate::link::LINK_DIAL + Duration::from_millis(200)).await;
        let before = phone.link_dials();
        phone.kick_links();
        until("the kicked dial", || phone.link_dials() > before).await;
        // The kicked dial fails after its cap; the next one follows after the first short wait.
        tokio::time::sleep(crate::link::LINK_DIAL + Duration::from_millis(400)).await;
        assert!(
            phone.link_dials() >= before + 2,
            "after a network change the schedule did not start over"
        );
    }

    /// Audit (Part 8): the PC's address changed and the link redialled the old one for ever. A failed link dial
    /// looks for the peer again (the probe is rate-limited inside `rediscover`).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_link_dial_looks_for_the_peer_again() {
        let (pc, phone, _served) = paired(92, 93).await;
        pc.inner.endpoint.close().await;
        phone.set_link_wanted(true);
        until("a failed dial", || phone.link_dials() >= 2).await;
        assert!(
            phone.link_rediscovers() >= 1,
            "a failed link dial never looked for the PC again"
        );
    }

    /// The screen comes on after a try that just failed: the dial waits only what is left of that moment, and the PC
    /// is looked for at once, so a PC that is back answers long before.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_screen_on_after_a_failed_try_waits_only_what_is_left_and_looks_for_the_pc() {
        let (pc, phone, _served) = paired(98, 99).await;
        pc.inner.endpoint.close().await;
        phone.set_link_wanted(true);
        until("a failed dial", || phone.link_rediscovers() >= 1).await;
        phone.set_link_wanted(false);
        until("no task left", || phone.link_tasks() == 0).await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let dials = phone.link_dials();
        phone.set_link_wanted(true);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(phone.link_rediscovers() >= 2, "the PC was not looked for");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            phone.link_dials() > dials,
            "a whole new wait, not what was left"
        );
    }

    /// Review I1 (Part 8): the PC's answer to a probe woke the failed link at once, so a link that cannot connect
    /// dialled every second or two. The probe after a failed dial is sent at most once per `LINK_PROBE_EVERY`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failing_link_probes_at_most_once_per_period() {
        let (pc, phone, _served) = paired(96, 97).await;
        pc.inner.endpoint.close().await;
        phone.set_link_wanted(true);
        until("four failed dials", || phone.link_dials() >= 4).await;
        assert!(
            phone.link_rediscovers() <= 1,
            "probed {} times in one period",
            phone.link_rediscovers()
        );
    }

    /// Audit (Part 8): the PC showed "Last seen 2 h ago" for a phone heard a minute ago, because a newer last contact
    /// that leaves the state as it is told nobody.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_newer_last_contact_alone_reaches_the_link_watchers() {
        let (pc, phone, _served) = paired(94, 95).await;
        let id = phone.peer_id();
        pc.note_presence(|p, now| p.heard(id, now));
        let mut w = pc.subscribe_links();
        w.borrow_and_update();
        tokio::time::sleep(Duration::from_millis(5)).await;
        pc.note_presence(|p, now| p.heard(id, now));
        assert!(
            w.has_changed().unwrap_or(false),
            "a newer last contact was not announced"
        );
    }

    /// Review a7: a node that was shut down starts no link task.
    #[tokio::test(flavor = "multi_thread")]
    async fn no_link_task_after_shutdown() {
        let (_pc, phone, _served) = paired(80, 81).await;
        phone.shutdown().await;
        phone.set_link_wanted(true);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(phone.link_tasks(), 0);
    }
}

/// S3: the peer's clock is three windows behind. What it said in its last `Hello` keeps its probes recognised,
/// also after a restart.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_with_a_clock_three_windows_off_is_still_found() {
    use crate::discovery2 as d2;
    let (pc, mut pc_ev, _) = node(161, "PC").await;
    let (phone, _pev, _) = node(162, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let (pcid, id) = (pc.peer_id(), phone.peer_id());
    let file = std::env::temp_dir().join(format!("pb-skew-{}.txt", std::process::id()));
    pc.set_discovery2_path(file.clone());
    pc.test_mark_discovery2(id);
    let theirs = crate::discovery::test_window() - 3;
    let key = pb_identity::Identity::from_seed([162; 32])
        .discovery_key(&pcid)
        .unwrap();
    let probe = d2::build_probe(&key, 40555, [8; 16], theirs);
    let p = d2::parse2(&probe).unwrap();
    let tag = crate::discovery::test_tag_at(&id, theirs);
    assert_eq!(
        pc.sender_of(&p),
        None,
        "nothing is known about its clock yet"
    );
    assert_eq!(pc.peer_for_tag(&tag), None);

    let mut hello = pb_protocol::Hello::new("Phone", pb_protocol::local_capabilities());
    hello.unix_time = theirs * 1800 + 900;
    pc.note_peer_capabilities(id, &hello);
    for restarted in [false, true] {
        if restarted {
            pc.set_discovery2_path(file.clone());
        }
        assert_eq!(pc.sender_of(&p), Some(id), "restarted: {restarted}");
        assert_eq!(pc.peer_for_tag(&tag), Some(id), "restarted: {restarted}");
    }
    let clocks = file.with_extension("clocks");
    assert!(std::fs::read_to_string(&clocks)
        .unwrap()
        .contains(&id.to_string()));
    pc.unpair(&id);
    assert_eq!(std::fs::read_to_string(&clocks).unwrap(), "", "forgotten");
    let _ = std::fs::remove_file(clocks);
    let _ = std::fs::remove_file(file);
}

/// One window apart counts too: the peer's own neighbours then reach two windows from this clock.
#[tokio::test(flavor = "multi_thread")]
async fn a_clock_one_window_off_is_remembered() {
    let (pc, mut pc_ev, _) = node(173, "PC").await;
    let (phone, _pev, _) = node(174, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let id = phone.peer_id();
    let now = crate::discovery::test_window();
    let mut hello = pb_protocol::Hello::new("Phone", pb_protocol::local_capabilities());
    hello.unix_time = (now - 1) * 1800 + 900;
    pc.note_peer_capabilities(id, &hello);
    let tag = crate::discovery::test_tag_at(&id, now - 2);
    assert_eq!(pc.peer_for_tag(&tag), Some(id));
}

/// A session tells each end the other's clock.
#[tokio::test(flavor = "multi_thread")]
async fn a_hello_carries_the_time() {
    let (pc, mut pc_ev, _) = node(163, "PC").await;
    let (phone, _pev, _) = node(164, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let s = phone.connect(&pc.peer_id()).await.unwrap();
    assert!(s.remote_hello.unix_time.abs_diff(crate::files::unix_now()) < 60);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ring_and_a_lock_are_answered_yes_or_no() {
    use pb_protocol::control::{ControlMsg, Ring};
    let (pc, mut pc_ev, _) = node(165, "PC").await;
    let (phone, mut phone_ev, _) = node(166, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let (pcid, id) = (pc.peer_id(), phone.peer_id());
    let phone_side = async {
        let mut s = phone_ev.sessions.recv().await.unwrap();
        let got = s.recv().await.unwrap();
        s.close_taken();
        got
    };
    let (rang, got) = tokio::join!(pc.ring(&id, true), phone_side);
    rang.unwrap();
    assert_eq!(got, Some(ControlMsg::Ring(Ring { on: true })));
    let pc_side = async {
        let mut s = pc_ev.sessions.recv().await.unwrap();
        let got = s.recv().await.unwrap();
        s.close_declined();
        got
    };
    let (locked, got) = tokio::join!(phone.lock_pc(&pcid), pc_side);
    assert!(matches!(locked, Err(Error::Declined)), "{locked:?}");
    assert!(matches!(got, Some(ControlMsg::LockPc(_))), "{got:?}");
}

/// Task 6.5: a phone's start reaches the PC as one message, answered yes or no; an older PC lists no capability.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_from_the_phone_is_answered_and_an_older_pc_is_not_asked() {
    use pb_protocol::control::{ControlMsg, StartHere, StartKind};
    let (pc, mut pc_ev, _) = node(175, "PC").await;
    let (phone, _pev, _) = node(176, "Phone").await;
    let (h, j, _, _) = pair(&pc, &mut pc_ev, &phone, true, true).await;
    assert!(h.is_ok() && j.is_ok(), "{h:?} {j:?}");
    let pcid = pc.peer_id();
    for yes in [true, false] {
        let pc_side = async {
            let mut s = pc_ev.sessions.recv().await.unwrap();
            let got = s.recv().await.unwrap();
            if yes {
                s.close_taken();
            } else {
                s.close_declined();
            }
            got
        };
        let (answer, got) = tokio::join!(phone.start_here(&pcid, StartKind::Camera), pc_side);
        assert_eq!(answer.is_ok(), yes, "{answer:?}");
        let kind = StartKind::Camera as i32;
        assert_eq!(got, Some(ControlMsg::StartHere(StartHere { kind })));
    }
    assert!(phone.peer_supports(&pcid, pb_protocol::CAP_START_HERE));
    let old = pb_protocol::Hello::new("PC", vec!["clipboard".into()]);
    phone.note_peer_capabilities(pcid, &old);
    assert!(!phone.peer_supports(&pcid, pb_protocol::CAP_START_HERE));
}
