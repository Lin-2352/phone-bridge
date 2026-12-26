//! Per-peer quotas (M7.8): a paired but misbehaving device cannot exhaust the node by opening sessions in a loop
//! or offering many large files at once, and other devices are unaffected. Pure and shared (`Arc`), so the
//! rules are tested without a network. Permits release what they hold when dropped.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use pb_identity::PeerId;
use pb_protocol::control::{Offer, OfferKind, MAX_BATCH_FILES};

/// Sessions one paired peer may have open at once. Relay itself can hold close to ten for one phone at the extreme
/// (the main session, screen, camera, audio each way, control, concurrent file batches and clipboard sends), so the
/// limit leaves room above that and still bounds a misbehaving peer.
pub const MAX_SESSIONS_PER_PEER: usize = 16;
/// File offers one peer may make in a minute.
pub const MAX_OFFERS_PER_PEER_PER_MIN: usize = 30;
/// How long an offer counts against the per-minute limit.
pub const OFFER_WINDOW: Duration = Duration::from_secs(60);
/// Free space always left on the disk (the same margin as an incoming file's own check).
pub const KEEP_FREE_BYTES: u64 = 256 * 1024 * 1024;

/// File offers this device makes to one peer in a minute: a little under what the peer accepts
/// ([`MAX_OFFERS_PER_PEER_PER_MIN`], counted when they arrive), so a large batch waits instead of being refused.
pub const MAX_OUTGOING_OFFERS_PER_MIN: usize = 28;

/// How long to wait before the next file offer to a peer, given when the recent ones went (`sent`, oldest first).
/// Zero means it may go now, and its time is recorded; otherwise nothing is recorded.
pub fn slot_wait(sent: &mut VecDeque<Instant>, now: Instant) -> Duration {
    while sent
        .front()
        .is_some_and(|t| now.saturating_duration_since(*t) >= OFFER_WINDOW)
    {
        sent.pop_front();
    }
    if sent.len() < MAX_OUTGOING_OFFERS_PER_MIN {
        sent.push_back(now);
        return Duration::ZERO;
    }
    sent.front().map_or(Duration::ZERO, |t| {
        (*t + OFFER_WINDOW).saturating_duration_since(now)
    })
}

/// The recent file offers this process made, per peer.
static OUTGOING: Mutex<Option<HashMap<PeerId, VecDeque<Instant>>>> = Mutex::new(None);

/// Waits until a file offer to `peer` stays under its per-minute limit, then takes the slot.
pub async fn outgoing_offer_slot(peer: PeerId) {
    loop {
        let wait = {
            let mut g = OUTGOING.lock().unwrap_or_else(|p| p.into_inner());
            let map = g.get_or_insert_with(HashMap::new);
            slot_wait(map.entry(peer).or_default(), Instant::now())
        };
        if wait.is_zero() {
            return;
        }
        tokio::time::sleep(wait).await;
    }
}

/// The batches that already took their slot.
static SLOTTED: Mutex<Vec<(PeerId, u64)>> = Mutex::new(Vec::new());

/// Like [`outgoing_offer_slot`], once for all the files of batch `id`.
pub async fn outgoing_batch_slot(peer: PeerId, id: u64) {
    let has = SLOTTED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(&(peer, id));
    if !has {
        outgoing_offer_slot(peer).await;
        let mut s = SLOTTED.lock().unwrap_or_else(|p| p.into_inner());
        if s.len() >= 64 {
            s.remove(0);
        }
        s.push((peer, id));
    }
}

/// As if this process had just made all its offers to `peer`.
#[cfg(test)]
pub(crate) fn fill_outgoing(peer: PeerId) {
    let mut g = OUTGOING.lock().unwrap_or_else(|p| p.into_inner());
    g.get_or_insert_with(HashMap::new).insert(
        peer,
        std::iter::repeat_n(Instant::now(), MAX_OUTGOING_OFFERS_PER_MIN).collect(),
    );
}

/// A batch nothing was offered of for this long is forgotten.
const BATCH_IDLE: Duration = Duration::from_secs(24 * 60 * 60);
/// Times one file of a batch may be offered under its one answer (a sender tries three times a round).
const FREE_TRIES: u8 = 8;
/// Batches remembered per peer.
const MAX_BATCHES_PER_PEER: usize = 16;

/// What the app does with an offer it was admitted for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The batch was accepted and this file is not a program or shortcut.
    Accept,
    /// The batch was declined.
    Decline,
    Ask(Ask),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// About this file only, by the rules of a single file. The answer is not recorded for any batch.
    File,
    /// About the whole batch (`Offer.batch` has the count and total); record the answer with `answer_batch`.
    Batch,
}

struct Taken {
    size: u64,
    tries: u8,
    /// A permit for it is out: the same index is not covered a second time meanwhile.
    receiving: bool,
    /// The file is saved: its index is not covered again.
    saved: bool,
}

struct BatchState {
    id: u64,
    count: u32,
    total: u64,
    answer: Option<bool>,
    files: HashMap<u32, Taken>,
    /// Permits out: it is never forgotten while a file of it is being received.
    held: usize,
    seen: Instant,
}

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaRefusal {
    TooManySessions,
    TooManyOffers,
    NotEnoughSpace,
}

#[derive(Default)]
struct PeerState {
    sessions: usize,
    offers: VecDeque<Instant>,
    /// Bytes promised to offers that are still being received.
    reserved: u64,
    batches: Vec<BatchState>,
}

impl PeerState {
    /// Counts one request against the minute's limit and checks that `need` bytes fit beside what is promised.
    fn request(&mut self, need: u64, free: u64, now: Instant) -> Result<(), QuotaRefusal> {
        while self
            .offers
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= OFFER_WINDOW)
        {
            self.offers.pop_front();
        }
        if self.offers.len() >= MAX_OFFERS_PER_PEER_PER_MIN {
            return Err(QuotaRefusal::TooManyOffers);
        }
        self.fits(need, free)?;
        self.offers.push_back(now);
        Ok(())
    }

    fn fits(&self, need: u64, free: u64) -> Result<(), QuotaRefusal> {
        let needed = self
            .reserved
            .saturating_add(need)
            .saturating_add(KEEP_FREE_BYTES);
        if needed > free {
            return Err(QuotaRefusal::NotEnoughSpace);
        }
        Ok(())
    }
}

#[derive(Default)]
struct Inner {
    peers: HashMap<PeerId, PeerState>,
}

/// The quotas of every paired peer, cloneable (a shared handle).
#[derive(Clone, Default)]
pub struct PeerQuotas {
    inner: Arc<Mutex<Inner>>,
}

/// One open session; dropping it frees the slot.
pub struct SessionPermit {
    quotas: PeerQuotas,
    peer: PeerId,
}

/// One accepted offer's reserved bytes; dropping it releases the reservation.
pub struct OfferPermit {
    quotas: PeerQuotas,
    peer: PeerId,
    size: u64,
    /// The batch and index it was admitted under.
    batch: Option<(u64, u32)>,
}

impl OfferPermit {
    /// What to do with the offered file `name`.
    pub fn verdict(&self, name: &str) -> Verdict {
        let Some((id, _)) = self.batch else {
            return Verdict::Ask(Ask::File);
        };
        let answer = self
            .quotas
            .lock()
            .peers
            .get(&self.peer)
            .and_then(|s| s.batches.iter().find(|b| b.id == id))
            .and_then(|b| b.answer);
        let alone = crate::files::asked_alone(name);
        match answer {
            Some(false) => Verdict::Decline,
            _ if alone => Verdict::Ask(Ask::File),
            Some(true) => Verdict::Accept,
            None => Verdict::Ask(Ask::Batch),
        }
    }
}

impl PeerQuotas {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A slot for a new session from `peer`, or `None` when it already has [`MAX_SESSIONS_PER_PEER`].
    pub fn open_session(&self, peer: PeerId) -> Option<SessionPermit> {
        let mut g = self.lock();
        let st = g.peers.entry(peer).or_default();
        if st.sessions >= MAX_SESSIONS_PER_PEER {
            return None;
        }
        st.sessions += 1;
        Some(SessionPermit {
            quotas: self.clone(),
            peer,
        })
    }

    /// Admits a file offer of `size` bytes from `peer` when `free` bytes are free on the disk. At most
    /// [`MAX_OFFERS_PER_PEER_PER_MIN`] offers a minute, and this peer's reservations plus `size` plus
    /// [`KEEP_FREE_BYTES`] must fit in `free`.
    pub fn offer(
        &self,
        peer: PeerId,
        size: u64,
        free: u64,
        now: Instant,
    ) -> Result<OfferPermit, QuotaRefusal> {
        let mut g = self.lock();
        let st = g.peers.entry(peer).or_default();
        st.request(size, free, now)?;
        st.reserved = st.reserved.saturating_add(size);
        Ok(OfferPermit {
            quotas: self.clone(),
            peer,
            size,
            batch: None,
        })
    }

    /// [`PeerQuotas::offer`] for a whole [`Offer`]. After a yes ([`PeerQuotas::answer_batch`], which "accept
    /// without asking" must record too) the files of one batch count as one request: at most
    /// [`MAX_BATCH_FILES`] of them, adding up to at most the announced total, which must fit on the disk when the
    /// batch opens at its first file. A batch that does not hold to that, or a file of it already saved, is admitted
    /// as a plain offer.
    pub fn offer_file(
        &self,
        peer: PeerId,
        offer: &Offer,
        free: u64,
        now: Instant,
    ) -> Result<OfferPermit, QuotaRefusal> {
        let size = offer.size;
        let Some(b) = offer.batch.as_ref().filter(|b| {
            offer.kind == OfferKind::File as i32
                && b.count <= MAX_BATCH_FILES
                && b.index < b.count
                && size <= b.total
        }) else {
            return self.offer(peer, size, free, now);
        };
        let mut g = self.lock();
        let st = g.peers.entry(peer).or_default();
        st.batches
            .retain(|x| x.held > 0 || now.saturating_duration_since(x.seen) < BATCH_IDLE);
        let at = match st.batches.iter().position(|x| x.id == b.id) {
            Some(at) => {
                let known = &st.batches[at];
                let old = known.files.get(&b.index);
                // One copy per index under one yes: nothing for one that is being received or is already saved.
                let again =
                    old.is_some_and(|t| t.saved || t.receiving || t.tries >= FREE_TRIES);
                let others: u64 = known
                    .files
                    .iter()
                    .filter(|(i, _)| **i != b.index)
                    .map(|(_, t)| t.size)
                    .sum();
                if (known.count, known.total) != (b.count, b.total)
                    || again
                    || others.saturating_add(size) > known.total
                {
                    drop(g);
                    return self.offer(peer, size, free, now);
                }
                // Until there is a yes, each file can raise a question, so each is a request. A program or shortcut
                // is asked about by itself after the yes too.
                if known.answer != Some(true) || crate::files::asked_alone(&offer.name) {
                    st.request(size, free, now)?;
                } else {
                    st.fits(size, free)?;
                }
                at
            }
            None => {
                if st.batches.len() >= MAX_BATCHES_PER_PEER {
                    let oldest = st
                        .batches
                        .iter()
                        .enumerate()
                        .filter(|(_, x)| x.held == 0)
                        .min_by_key(|(_, x)| x.seen)
                        .map(|(i, _)| i);
                    let Some(oldest) = oldest else {
                        drop(g);
                        return self.offer(peer, size, free, now);
                    };
                    st.batches.remove(oldest);
                }
                // A later file first (this device restarted): what was saved already is not asked for again.
                let need = if b.index == 0 { b.total } else { size };
                st.request(need, free, now)?;
                st.batches.push(BatchState {
                    id: b.id,
                    count: b.count,
                    total: b.total,
                    answer: None,
                    files: HashMap::new(),
                    held: 0,
                    seen: now,
                });
                st.batches.len() - 1
            }
        };
        let batch = &mut st.batches[at];
        batch.held += 1;
        batch.seen = now;
        let tries = batch
            .files
            .get(&b.index)
            .map_or(1, |t| t.tries.saturating_add(1));
        let taken = Taken {
            size,
            tries,
            receiving: true,
            saved: false,
        };
        batch.files.insert(b.index, taken);
        st.reserved = st.reserved.saturating_add(size);
        Ok(OfferPermit {
            quotas: self.clone(),
            peer,
            size,
            batch: Some((b.id, b.index)),
        })
    }

    /// The person's answer about batch `id`.
    pub fn answer_batch(&self, peer: PeerId, id: u64, accept: bool) {
        if let Some(b) = self
            .lock()
            .peers
            .get_mut(&peer)
            .and_then(|s| s.batches.iter_mut().find(|b| b.id == id))
        {
            b.answer = Some(accept);
        }
    }

    /// The file is saved: its index is not covered again.
    pub(crate) fn batch_saved(&self, peer: PeerId, id: u64, index: u32) {
        if let Some(t) = self
            .lock()
            .peers
            .get_mut(&peer)
            .and_then(|s| s.batches.iter_mut().find(|b| b.id == id))
            .and_then(|b| b.files.get_mut(&index))
        {
            t.saved = true;
        }
    }

    /// Drops a peer's state (it was unpaired).
    pub fn forget(&self, peer: &PeerId) {
        self.lock().peers.remove(peer);
    }
}

impl Drop for SessionPermit {
    fn drop(&mut self) {
        let mut g = self.quotas.lock();
        if let Some(st) = g.peers.get_mut(&self.peer) {
            st.sessions = st.sessions.saturating_sub(1);
        }
    }
}

impl Drop for OfferPermit {
    fn drop(&mut self) {
        let mut g = self.quotas.lock();
        if let Some(st) = g.peers.get_mut(&self.peer) {
            st.reserved = st.reserved.saturating_sub(self.size);
            if let Some((id, index)) = self.batch {
                if let Some(b) = st.batches.iter_mut().find(|b| b.id == id) {
                    b.held = b.held.saturating_sub(1);
                    if let Some(t) = b.files.get_mut(&index) {
                        t.receiving = false;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pb_identity::Identity;
    use pb_protocol::control::{Batch, Offer, MAX_BATCH_FILES};

    use super::*;

    /// A batch of 40 photos: the receiver refuses the 31st offer in a minute, and the sender used to show it as
    /// declined and drop it (Part 12, T1). The sender waits for a slot instead, a little under the limit.
    #[test]
    fn a_sender_waits_for_a_slot_instead_of_going_over_the_limit() {
        let t0 = Instant::now();
        let mut sent = VecDeque::new();
        for i in 0..MAX_OUTGOING_OFFERS_PER_MIN {
            assert_eq!(
                slot_wait(&mut sent, t0 + Duration::from_millis(i as u64)),
                Duration::ZERO
            );
        }
        const { assert!(MAX_OUTGOING_OFFERS_PER_MIN < MAX_OFFERS_PER_PEER_PER_MIN) };
        let now = t0 + Duration::from_secs(1);
        let wait = slot_wait(&mut sent, now);
        assert_eq!(wait, OFFER_WINDOW - Duration::from_secs(1));
        assert_eq!(
            sent.len(),
            MAX_OUTGOING_OFFERS_PER_MIN,
            "a refused slot is not taken"
        );
        // Once the oldest has left the window, the next one goes at once.
        assert_eq!(
            slot_wait(&mut sent, t0 + OFFER_WINDOW + Duration::from_millis(1)),
            Duration::ZERO
        );
    }

    fn peer(n: u8) -> PeerId {
        Identity::from_seed([n; 32]).peer_id()
    }

    const GB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn the_session_past_the_quota_is_refused() {
        let q = PeerQuotas::default();
        let held: Vec<_> = (0..MAX_SESSIONS_PER_PEER)
            .map(|_| q.open_session(peer(1)).expect("within quota"))
            .collect();
        assert!(
            q.open_session(peer(1)).is_none(),
            "one past the quota is refused"
        );
        drop(held);
    }

    #[test]
    fn a_closed_session_frees_its_slot() {
        let q = PeerQuotas::default();
        let held: Vec<_> = (0..MAX_SESSIONS_PER_PEER)
            .map(|_| q.open_session(peer(1)).unwrap())
            .collect();
        assert!(q.open_session(peer(1)).is_none());
        drop(held.into_iter().next());
        assert!(q.open_session(peer(1)).is_some(), "one closed, one opens");
    }

    #[test]
    fn the_thirty_first_offer_in_a_minute_is_refused() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        for _ in 0..MAX_OFFERS_PER_PEER_PER_MIN {
            drop(q.offer(peer(1), 1, 100 * GB, now).expect("within quota"));
        }
        assert_eq!(
            q.offer(peer(1), 1, 100 * GB, now).err(),
            Some(QuotaRefusal::TooManyOffers)
        );
        // A minute later the window has passed.
        assert!(q.offer(peer(1), 1, 100 * GB, now + OFFER_WINDOW).is_ok());
    }

    #[test]
    fn in_flight_offers_count_against_free_space() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let free = 10 * GB + KEEP_FREE_BYTES;
        let first = q.offer(peer(1), 6 * GB, free, now).expect("fits");
        // 6 GB is promised; another 6 GB would not fit in 10 GB.
        assert_eq!(
            q.offer(peer(1), 6 * GB, free, now).err(),
            Some(QuotaRefusal::NotEnoughSpace)
        );
        // Finishing the first releases its reservation.
        drop(first);
        assert!(q.offer(peer(1), 6 * GB, free, now).is_ok());
    }

    #[test]
    fn other_peers_are_not_affected() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let _held: Vec<_> = (0..MAX_SESSIONS_PER_PEER)
            .map(|_| q.open_session(peer(1)).unwrap())
            .collect();
        for _ in 0..MAX_OFFERS_PER_PEER_PER_MIN {
            drop(q.offer(peer(1), 1, 100 * GB, now).unwrap());
        }
        assert!(
            q.open_session(peer(2)).is_some(),
            "another peer still opens sessions"
        );
        assert!(
            q.offer(peer(2), 1, 100 * GB, now).is_ok(),
            "and still makes offers"
        );
    }

    fn part(id: u64, index: u32, count: u32, total: u64, size: u64) -> Offer {
        Offer {
            size,
            batch: Some(Batch {
                id,
                index,
                count,
                total,
                folder: String::new(),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn five_thousand_files_are_one_request() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        for i in 0..5000 {
            let p = q
                .offer_file(peer(1), &part(9, i, 5000, 5000, 1), 100 * GB, now)
                .unwrap_or_else(|e| panic!("file {i}: {e:?}"));
            drop(p);
            q.answer_batch(peer(1), 9, true);
        }
        for _ in 1..MAX_OFFERS_PER_PEER_PER_MIN {
            drop(q.offer(peer(1), 1, 100 * GB, now).expect("within quota"));
        }
        assert_eq!(
            q.offer(peer(1), 1, 100 * GB, now).err(),
            Some(QuotaRefusal::TooManyOffers)
        );
    }

    #[test]
    fn a_batch_holds_no_more_than_it_announced() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        // The whole total must fit when the batch opens.
        assert_eq!(
            q.offer_file(peer(1), &part(1, 0, 10, 2 * GB, 1), GB, now)
                .err(),
            Some(QuotaRefusal::NotEnoughSpace)
        );
        let first = q
            .offer_file(peer(1), &part(2, 0, 2, 10, 8), GB, now)
            .unwrap();
        q.answer_batch(peer(1), 2, true);
        assert_eq!(first.verdict("a.jpg"), Verdict::Accept);
        q.batch_saved(peer(1), 2, 0);
        drop(first);
        // Over the total, past the count, a saved file again, another count: each is a plain offer.
        for extra in [
            part(2, 1, 2, 10, 3),
            part(2, 2, 2, 10, 1),
            part(2, 0, 2, 10, 8),
            part(2, 1, 3, 10, 1),
        ] {
            let p = q.offer_file(peer(1), &extra, GB, now).unwrap();
            assert_eq!(p.verdict("a.jpg"), Verdict::Ask(Ask::File), "{extra:?}");
        }
        assert!(q
            .offer_file(peer(1), &part(3, 0, MAX_BATCH_FILES + 1, 1, 1), GB, now)
            .is_ok_and(|p| p.verdict("a.jpg") == Verdict::Ask(Ask::File)));
    }

    fn accepted(q: &PeerQuotas, now: Instant) -> Offer {
        let mut o = part(2, 0, 3, 100, 8);
        o.name = "a.jpg".into();
        o.resume_token = vec![4; 16];
        let p = q.offer_file(peer(1), &o, GB, now).unwrap();
        q.answer_batch(peer(1), 2, true);
        assert_eq!(p.verdict(&o.name), Verdict::Accept);
        o
    }

    /// Once saved, the yes is used up for that file, or the same offer sent from the start would save copy after copy.
    #[test]
    fn a_saved_file_has_no_cover_left() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let o = accepted(&q, now);
        q.batch_saved(peer(1), 2, 0);
        let p = q.offer_file(peer(1), &o, GB, now).unwrap();
        assert_eq!(p.verdict(&o.name), Verdict::Ask(Ask::File));
    }

    #[test]
    fn a_file_already_on_its_way_is_not_covered_again() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let mut o = accepted(&q, now);
        let first = q.offer_file(peer(1), &o, GB, now).unwrap();
        o.name = "b.jpg".into();
        let second = q.offer_file(peer(1), &o, GB, now).unwrap();
        assert_eq!(second.verdict(&o.name), Verdict::Ask(Ask::File));
        drop(second);
        assert_eq!(first.verdict("a.jpg"), Verdict::Accept);
        // The first one ended without saving: it may be tried again.
        drop(first);
        let again = q.offer_file(peer(1), &o, GB, now).unwrap();
        assert_eq!(again.verdict(&o.name), Verdict::Accept);
    }

    #[test]
    fn another_file_under_a_saved_index_is_not_covered() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let mut o = accepted(&q, now);
        q.batch_saved(peer(1), 2, 0);
        o.name = "b.jpg".into();
        let p = q.offer_file(peer(1), &o, GB, now).unwrap();
        assert_eq!(p.verdict(&o.name), Verdict::Ask(Ask::File));
    }

    #[test]
    fn repeats_of_one_index_run_out() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let o = accepted(&q, now);
        for i in 1..FREE_TRIES {
            let p = q.offer_file(peer(1), &o, GB, now).unwrap();
            assert_eq!(p.verdict(&o.name), Verdict::Accept, "try {i}");
        }
        let p = q.offer_file(peer(1), &o, GB, now).unwrap();
        assert_eq!(p.verdict(&o.name), Verdict::Ask(Ask::File));
    }

    #[test]
    fn programs_in_a_batch_count_against_the_minute() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let mut refused = None;
        for i in 0..100 {
            let mut o = part(3, i, 100, 100, 1);
            o.name = format!("{i}.exe");
            if let Err(e) = q.offer_file(peer(1), &o, GB, now) {
                refused = Some((i, e));
                break;
            }
        }
        assert_eq!(
            refused,
            Some((
                MAX_OFFERS_PER_PEER_PER_MIN as u32,
                QuotaRefusal::TooManyOffers
            ))
        );
    }

    /// Without a yes nothing is free: offering, closing and offering the next file raises a question each time.
    #[test]
    fn files_of_an_unanswered_batch_count_against_the_minute() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let refused = (0..100).find(|i| {
            q.offer_file(peer(1), &part(9, *i, 100, 100, 1), GB, now)
                .is_err()
        });
        assert_eq!(refused, Some(MAX_OFFERS_PER_PEER_PER_MIN as u32));
    }

    /// "Accept without asking" is the yes, so the batch is one request.
    #[test]
    fn a_batch_taken_without_asking_is_one_request() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        for i in 0..100 {
            let p = q
                .offer_file(peer(1), &part(9, i, 100, 100, 1), GB, now)
                .unwrap_or_else(|e| panic!("file {i}: {e:?}"));
            if p.verdict("a.jpg") == Verdict::Ask(Ask::Batch) {
                q.answer_batch(peer(1), 9, true);
            }
        }
    }

    #[test]
    fn a_batch_never_waves_a_program_through() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let p = q
            .offer_file(peer(1), &part(1, 0, 4, 40, 10), GB, now)
            .unwrap();
        // A program first: asked by itself, and that answer is not the batch's.
        assert_eq!(p.verdict("setup.exe"), Verdict::Ask(Ask::File));
        assert_eq!(p.verdict("a.jpg"), Verdict::Ask(Ask::Batch));
        q.answer_batch(peer(1), 1, true);
        assert_eq!(p.verdict("a.jpg"), Verdict::Accept);
        for name in [
            "setup.exe",
            "link.lnk",
            "desktop.ini",
            "game.APK",
            "x.exe. ",
        ] {
            assert_eq!(p.verdict(name), Verdict::Ask(Ask::File), "{name}");
        }
        q.answer_batch(peer(1), 1, false);
        assert_eq!(p.verdict("a.jpg"), Verdict::Decline);
        assert_eq!(p.verdict("setup.exe"), Verdict::Decline);
    }

    /// The receiver restarted in the middle: the batch is asked about once more and goes on, though what is already
    /// saved no longer fits a second time.
    #[test]
    fn a_batch_goes_on_after_a_restart() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let free = KEEP_FREE_BYTES + GB;
        for i in 200..260 {
            let p = q
                .offer_file(peer(1), &part(5, i, 480, 4 * GB, 1), free, now)
                .unwrap_or_else(|e| panic!("file {i}: {e:?}"));
            if i == 200 {
                assert_eq!(p.verdict("a.jpg"), Verdict::Ask(Ask::Batch));
                q.answer_batch(peer(1), 5, true);
            }
            assert_eq!(p.verdict("a.jpg"), Verdict::Accept);
        }
    }

    #[test]
    fn an_unpaired_peer_is_forgotten() {
        let q = PeerQuotas::default();
        let _s = q.open_session(peer(1)).unwrap();
        q.forget(&peer(1));
        assert!(q.lock().peers.is_empty());
    }
}
