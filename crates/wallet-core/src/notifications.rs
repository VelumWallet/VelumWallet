//! Desktop notification events: text building plus the de-duplication
//! and baseline logic that decides when an event is genuinely new.
//!
//! Privacy rule: notification text never contains addresses, TXIDs,
//! wallet names, pocket numbers, or file paths. Amounts are allowed
//! (local screen only) and are omitted when amounts are hidden.
//! Delivery (the Windows tray balloon) lives in the GUI crate; this
//! module is platform-free and unit tested.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::activity::ActivityItem;

/// One notification ready for the OS tray balloon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletNotification {
    /// Stable event kind: `incoming_received`, `incoming_confirmed`,
    /// `transaction_sent`, `mix_started`, `mix_finished`.
    pub kind: String,
    pub title: String,
    pub body: String,
}

/// Format sats as a trimmed BTC amount, e.g. `0.005 BTC`.
pub fn format_btc(sats: u64) -> String {
    let whole = sats / 100_000_000;
    let frac = sats % 100_000_000;
    if frac == 0 {
        return format!("{whole} BTC");
    }
    let frac_text = format!("{frac:08}");
    format!("{whole}.{} BTC", frac_text.trim_end_matches('0'))
}

fn amount_prefix(sats: Option<u64>, hide_amounts: bool) -> String {
    match sats {
        Some(sats) if !hide_amounts && sats > 0 => format!("{} ", format_btc(sats)),
        _ => String::new(),
    }
}

/// Incoming payment first seen (0-conf) or first confirmed.
pub fn incoming_notification(
    confirmed: bool,
    amount_sats: Option<u64>,
    count: usize,
    hide_amounts: bool,
) -> WalletNotification {
    if count > 1 {
        return WalletNotification {
            kind: if confirmed {
                "incoming_confirmed".into()
            } else {
                "incoming_received".into()
            },
            title: if confirmed {
                "Incoming transactions confirmed".into()
            } else {
                "Incoming transactions received".into()
            },
            body: if confirmed {
                format!("{count} incoming transactions confirmed")
            } else {
                format!("{count} incoming transactions received · waiting for confirmation")
            },
        };
    }
    let amount = amount_prefix(amount_sats, hide_amounts);
    if confirmed {
        WalletNotification {
            kind: "incoming_confirmed".into(),
            title: "Incoming transaction confirmed".into(),
            body: format!("{amount}confirmed").trim_start().to_string(),
        }
    } else {
        WalletNotification {
            kind: "incoming_received".into(),
            title: "Incoming transaction received".into(),
            body: format!("{amount}received · waiting for confirmation")
                .trim_start()
                .to_string(),
        }
    }
}

/// Outgoing payment broadcast.
pub fn sent_notification(amount_sats: Option<u64>, hide_amounts: bool) -> WalletNotification {
    let amount = amount_prefix(amount_sats, hide_amounts);
    WalletNotification {
        kind: "transaction_sent".into(),
        title: "Transaction sent".into(),
        body: format!("{amount}sent").trim_start().to_string(),
    }
}

/// Mix lifecycle. `auto` distinguishes Auto-Mix rounds/plans from a
/// single Mix. Only started/finished are notified; failed/cancelled
/// stay silent (the in-app status already says so).
pub fn mix_notification(auto: bool, finished: bool) -> WalletNotification {
    let what = if auto { "Auto-Mix" } else { "Single Mix" };
    WalletNotification {
        kind: if finished { "mix_finished".into() } else { "mix_started".into() },
        title: if finished { "Mix finished".into() } else { "Mix started".into() },
        body: if finished {
            format!("{what} finished")
        } else if auto {
            "Auto-Mix round started".into()
        } else {
            format!("{what} started")
        },
    }
}

/// Tracks which incoming transactions have already been announced, so
/// each is notified once when first seen unconfirmed and once when it
/// first confirms. The first snapshot after unlock only seeds the
/// baseline — opening the wallet never replays old history. Mix rows
/// (internal CoinJoin results) and outgoing rows never notify here.
#[derive(Debug, Default)]
pub struct IncomingTracker {
    baseline_seeded: bool,
    /// txid -> announced-confirmed already.
    seen: HashMap<String, bool>,
}

impl IncomingTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget everything; the next snapshot re-seeds the baseline.
    /// Called on lock and on wallet switch.
    pub fn reset(&mut self) {
        self.baseline_seeded = false;
        self.seen.clear();
    }

    pub fn baseline_seeded(&self) -> bool {
        self.baseline_seeded
    }

    /// Diff one activity snapshot. Returns at most two notifications
    /// (one combined "received", one combined "confirmed").
    pub fn observe(
        &mut self,
        items: &[ActivityItem],
        hide_amounts: bool,
    ) -> Vec<WalletNotification> {
        let incoming: Vec<&ActivityItem> = items
            .iter()
            .filter(|i| i.direction == "receive")
            .collect();
        if !self.baseline_seeded {
            for item in incoming {
                self.seen.insert(item.txid.clone(), item.confirmed);
            }
            self.baseline_seeded = true;
            return Vec::new();
        }
        let mut received: Vec<&ActivityItem> = Vec::new();
        let mut confirmed: Vec<&ActivityItem> = Vec::new();
        for item in incoming {
            match self.seen.get(&item.txid) {
                None => {
                    self.seen.insert(item.txid.clone(), item.confirmed);
                    if item.confirmed {
                        // First seen already confirmed (e.g. arrived
                        // while the app was closed): one confirmed
                        // notice, not a received+confirmed pair.
                        confirmed.push(item);
                    } else {
                        received.push(item);
                    }
                }
                Some(false) if item.confirmed => {
                    self.seen.insert(item.txid.clone(), true);
                    confirmed.push(item);
                }
                _ => {}
            }
        }
        // Bound memory: forget transactions that left the activity
        // window (they are long confirmed by then).
        if self.seen.len() > 512 {
            let current: HashSet<&str> = items.iter().map(|i| i.txid.as_str()).collect();
            self.seen.retain(|txid, _| current.contains(txid.as_str()));
        }
        let mut out = Vec::new();
        if !received.is_empty() {
            let total: u64 = received.iter().map(|i| i.amount_sats).sum();
            out.push(incoming_notification(
                false,
                Some(total),
                received.len(),
                hide_amounts,
            ));
        }
        if !confirmed.is_empty() {
            let total: u64 = confirmed.iter().map(|i| i.amount_sats).sum();
            out.push(incoming_notification(
                true,
                Some(total),
                confirmed.len(),
                hide_amounts,
            ));
        }
        out
    }
}

/// Edge detector for Mix / Auto-Mix lifecycle notifications: fires
/// once on entering an active phase and once on reaching completion.
/// Failed/cancelled/idle never notify. The first observation only
/// seeds the state, so unlocking mid-Mix does not replay "started".
#[derive(Debug, Default)]
pub struct MixPhaseTracker {
    seeded: bool,
    was_active: bool,
    announced_finish: bool,
}

impl MixPhaseTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `active` = starting/running; `completed` = finished cleanly.
    /// Returns `Some(true)` for a finished event, `Some(false)` for a
    /// started event, `None` for no notification.
    pub fn observe(&mut self, active: bool, completed: bool) -> Option<bool> {
        if !self.seeded {
            self.seeded = true;
            self.was_active = active;
            self.announced_finish = completed;
            return None;
        }
        if active && !self.was_active {
            self.was_active = true;
            self.announced_finish = false;
            return Some(false);
        }
        if completed && self.was_active && !self.announced_finish {
            self.was_active = false;
            self.announced_finish = true;
            return Some(true);
        }
        if !active && !completed {
            // Idle/failed/cancelled: re-arm for the next run.
            self.was_active = false;
            self.announced_finish = false;
        }
        None
    }
}

/// Auto-Mix round tracker: a new round is a new `current_phase`
/// becoming active while the plan runs; plan completion is separate.
#[derive(Debug, Default)]
pub struct TumblerTracker {
    seeded: bool,
    last_active_phase: Option<u32>,
    announced_finish: bool,
}

impl TumblerTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Observe plan status. Returns `Some(false)` when a round starts,
    /// `Some(true)` when the whole plan completes.
    pub fn observe(
        &mut self,
        running: bool,
        completed: bool,
        current_phase: u32,
    ) -> Option<bool> {
        if !self.seeded {
            self.seeded = true;
            self.last_active_phase = running.then_some(current_phase);
            self.announced_finish = completed;
            return None;
        }
        if running {
            self.announced_finish = false;
            if self.last_active_phase != Some(current_phase) {
                self.last_active_phase = Some(current_phase);
                return Some(false);
            }
            return None;
        }
        self.last_active_phase = None;
        if completed && !self.announced_finish {
            self.announced_finish = true;
            return Some(true);
        }
        if !completed {
            self.announced_finish = false;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(txid: &str, direction: &str, sats: u64, confirmed: bool) -> ActivityItem {
        ActivityItem {
            txid: txid.into(),
            direction: direction.into(),
            amount_sats: sats,
            confirmed,
            height: if confirmed { 100 } else { 0 },
            confirmations: if confirmed { 1 } else { 0 },
            status: String::new(),
            addresses: vec!["tb1qexampleaddress".into()],
            mixdepths: vec![0],
            fee_sats: None,
            timestamp: None,
            label: None,
        }
    }

    #[test]
    fn text_never_contains_identifiers() {
        let all = [
            incoming_notification(false, Some(500_000), 1, false),
            incoming_notification(true, Some(500_000), 1, false),
            incoming_notification(false, Some(500_000), 3, false),
            sent_notification(Some(200_000), false),
            mix_notification(false, false),
            mix_notification(true, true),
        ];
        for n in &all {
            for forbidden in ["tb1q", "bc1q", "txid", "Pocket", "Mixdepth", "/", "\\"] {
                assert!(
                    !n.title.contains(forbidden) && !n.body.contains(forbidden),
                    "{n:?} contains {forbidden}"
                );
            }
        }
        assert_eq!(all[0].title, "Incoming transaction received");
        assert_eq!(all[0].body, "0.005 BTC received · waiting for confirmation");
        assert_eq!(all[1].body, "0.005 BTC confirmed");
        assert_eq!(all[2].body, "3 incoming transactions received · waiting for confirmation");
        assert_eq!(all[3].body, "0.002 BTC sent");
        assert_eq!(all[4].body, "Single Mix started");
        assert_eq!(all[5].body, "Auto-Mix finished");
    }

    #[test]
    fn hidden_amounts_omit_the_amount() {
        assert_eq!(
            incoming_notification(false, Some(500_000), 1, true).body,
            "received · waiting for confirmation"
        );
        assert_eq!(sent_notification(Some(200_000), true).body, "sent");
        assert_eq!(format_btc(100_000_000), "1 BTC");
        assert_eq!(format_btc(1), "0.00000001 BTC");
        assert_eq!(format_btc(123_456_789), "1.23456789 BTC");
    }

    #[test]
    fn baseline_seeds_without_notifying() {
        let mut tracker = IncomingTracker::new();
        let old = vec![item("aa", "receive", 100, true), item("bb", "receive", 200, false)];
        assert!(tracker.observe(&old, false).is_empty());
        // Same snapshot again: still nothing.
        assert!(tracker.observe(&old, false).is_empty());
        // The pending one confirms: exactly one confirmed notice.
        let next = vec![item("aa", "receive", 100, true), item("bb", "receive", 200, true)];
        let out = tracker.observe(&next, false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, "incoming_confirmed");
        // And never again.
        assert!(tracker.observe(&next, false).is_empty());
    }

    #[test]
    fn new_incoming_notifies_once_each_stage_and_combines() {
        let mut tracker = IncomingTracker::new();
        assert!(tracker.observe(&[], false).is_empty());
        let snap = vec![
            item("a", "receive", 100_000, false),
            item("b", "receive", 200_000, false),
            item("c", "mix", 300_000, false),
            item("d", "send", 400_000, false),
        ];
        let out = tracker.observe(&snap, false);
        assert_eq!(out.len(), 1, "mix/send rows never notify as incoming");
        assert_eq!(out[0].body, "2 incoming transactions received · waiting for confirmation");
        assert!(tracker.observe(&snap, false).is_empty(), "dedupe");
        let confirmed = vec![
            item("a", "receive", 100_000, true),
            item("b", "receive", 200_000, true),
        ];
        let out = tracker.observe(&confirmed, false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, "incoming_confirmed");
    }

    #[test]
    fn first_seen_confirmed_notifies_confirmed_only() {
        let mut tracker = IncomingTracker::new();
        tracker.observe(&[], false);
        let out = tracker.observe(&[item("a", "receive", 500_000, true)], false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, "incoming_confirmed");
        assert_eq!(out[0].body, "0.005 BTC confirmed");
    }

    #[test]
    fn reset_reseeds_baseline() {
        let mut tracker = IncomingTracker::new();
        tracker.observe(&[], false);
        tracker.reset();
        // After lock/unlock the same history is baseline again.
        assert!(tracker
            .observe(&[item("a", "receive", 100, false)], false)
            .is_empty());
    }

    #[test]
    fn mix_phase_edges_fire_once() {
        let mut t = MixPhaseTracker::new();
        assert_eq!(t.observe(false, false), None, "seed");
        assert_eq!(t.observe(true, false), Some(false), "started");
        assert_eq!(t.observe(true, false), None, "still running");
        assert_eq!(t.observe(false, true), Some(true), "finished");
        assert_eq!(t.observe(false, true), None, "no replay");
        // A failed run: started fires, finished does not.
        assert_eq!(t.observe(true, false), Some(false));
        assert_eq!(t.observe(false, false), None);
        assert_eq!(t.observe(true, false), Some(false), "re-armed after failure");
    }

    #[test]
    fn tumbler_rounds_and_completion() {
        let mut t = TumblerTracker::new();
        assert_eq!(t.observe(false, false, 0), None, "seed");
        assert_eq!(t.observe(true, false, 0), Some(false), "round 1");
        assert_eq!(t.observe(true, false, 0), None);
        assert_eq!(t.observe(true, false, 1), Some(false), "round 2");
        assert_eq!(t.observe(false, true, 2), Some(true), "plan complete");
        assert_eq!(t.observe(false, true, 2), None);
        // Cancelled plan: no finished notice.
        assert_eq!(t.observe(true, false, 0), Some(false));
        assert_eq!(t.observe(false, false, 0), None);
    }
}
