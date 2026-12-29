//! Privacy Wallet core library.
//!
//! Provides:
//! - BIP-39 create / recover and BIP-84 native SegWit derivation (`bc1q…`)
//! - Password-encrypted wallet files (Argon2id + ChaCha20-Poly1305)
//! - Mixdepth-labeled balance views with hygiene enforcement
//! - Tor / Neutrino / JoinMarket NG `jmwalletd` process management
//! - Neutrino sync (watch addresses → UTXO balances) and JM API client
//! - Mix (CoinJoin) taker prep, direct Send broadcast, fee disclosure, opt-in Maker offer helpers, and GUI session commands
//!
//! Private keys never leave the local machine. Application network traffic is
//! Tor-by-default and on-demand only (see [`tor`] and [`sync`]).

// `deny` (not `forbid`) so the two Windows Job Object FFI helpers in
// `process.rs` can opt out with a tightly scoped `#[allow(unsafe_code)]`.
// Every other `unsafe` in this crate remains a compile error.
#![deny(unsafe_code)]

pub mod activity;
pub mod activity_time;
pub mod address_type;
pub mod addresses;
pub mod coin_labels;
pub mod commitment_history;
pub mod derivation;
pub mod diagnostics;
pub mod error;
pub mod fidelity_bond;
pub mod gui_api;
pub mod gui_session;
pub mod hygiene;
pub mod jm_client;
pub mod jm_process;
pub mod jm_wallet_setup;
pub mod logutil;
pub mod maker;
pub mod mempool_conflict;
pub mod mix;
pub mod mixdepth;
pub mod neutrino;
pub mod neutrino_client;
pub mod notifications;
pub mod ob_process;
pub mod orderbook;
pub mod podle;
pub mod process;
pub mod runtime_paths;
pub mod scan_window;
pub mod send;
pub mod seed;
pub mod supervisor;
pub mod sync;
pub mod sync_progress;
pub mod tor;
pub mod tumbler;
pub mod wallet_file;
pub mod wallet_names;

pub use activity::{
    activity_from_neutrino_history, activity_from_neutrino_history_for_wallet,
    activity_from_neutrino_history_for_wallet_with_tip, activity_from_neutrino_history_with_tip,
    apply_confirmations, confirmation_count, ActivityItem, ActivityView,
};
pub use address_type::AddressType;
pub use addresses::{
    address_window, classify_utxos, find_reuse, locate_address, reconcile_indices, watch_list,
    AddressLocation, Classification, ClassifiedCoin, IndexAdvance, ReconcileReport, ReuseFinding,
    WindowEntry, DEFAULT_GAP_LIMIT, MAX_GAP_LIMIT,
};
pub use derivation::{bip84_path_string, derive_address, derive_address_range, first_receive_address, master_fingerprint};
pub use error::{Error, Result};
pub use fidelity_bond::{
    bond_records_path, build_fidelity_bond_summary, format_utc_date, is_locktime_expired,
    load_bond_records, lockdate_from_unix, lockdate_to_unix, parse_jm_locktime,
    parse_yieldgen_report, save_bond_records, upsert_bond_record, validate_future_lockdate,
    validate_lockdate, CreateBondAddressResult, FidelityBondRecord, FidelityBondSummaryView,
    FidelityBondView, FundBondResult, SweepBondResult, YieldgenEntryView, YieldgenReportView,
    BIP113_SAFETY_MARGIN_SECS, MAX_BOND_YEAR, MIN_BOND_YEAR, SINGLE_DEPOSIT_WARNING,
};
pub use gui_api::{
    build_coin_list, check_spend_ids, hygiene_report, current_receive_address, input_limits,
    new_receive_address, validate_destination, validate_password_input, validate_utxo_ids,
    CoinListView, CoinRow, GuiError, GuiErrorKind, HygieneReport, MixdepthCoinList,
    ReceiveAddressInfo, new_change_address, explorer_tx_url, is_valid_txid,
    TumblerParameters, TumblerPhaseView, TumblerPlanView, TUMBLER_DESTINATION_MIXDEPTH,
};
pub use gui_session::{
    ChangePasswordResult, CreateResult, GuiSession, RecoveryPhraseReveal, MixRunPhase,
    RescanOlderResult,
    MixStartResult, MixStatusView, SessionStatus, WalletSummary, DEFAULT_AUTO_LOCK,
    RESTORE_COMPATIBILITY_NOTICE, SEED_DISPLAY_NOTICE,
};
pub use wallet_names::{ensure_no_case_collision, validate_wallet_name, wallet_file_name, jm_walletname_for, list_wallet_entries, DEFAULT_WALLET_NAME, WalletListEntry};
pub use maker::{
    default_maker_offer, offer_differs_from_defaults, offer_view, resolve_maker_offer,
    MakerOfferOverrides, MakerOfferView, MakerRunPhase, MakerStatusView, DEFAULT_CJFEE_A_SATS,
    DEFAULT_CJFEE_R, DEFAULT_MINSIZE_SATS, DEFAULT_ORDERTYPE, DEFAULT_TXFEE_CONTRIBUTION,
    MAKER_OPT_IN_EXPLAINER,
};
pub use hygiene::{
    allocate_fresh_change, allocate_fresh_receive, apply_spend_mode_policy, check_change_destination, check_destination,
    gap_limit_warnings_classified,
    check_selection_hygiene, check_spend, coin_needs_care, peek_receive_address, require_single_mixdepth,
    reuse_warnings, separated_balance_view, separated_balance_view_for_network, verify_coin_mixdepths, ChangeAddress, HygieneCode,
    HygieneWarning, Severity, SpendCheck, SpendUiMode, HYGIENE_POLICY_SUMMARY, hygiene_policy_summary, native_segwit_hint_prefix,
};
pub use commitment_history::{
    commitments_path, ensure_commitment_history_for_mix, ensure_commitment_history_if_unused,
    is_unused_jm_data_dir, jm_wallet_file, CommitmentHistoryInit, DEFAULT_JM_WALLETNAME,
};
pub use jm_client::{
    wait_for_jm_daemon, wait_for_jm_session, CoinJoinRequest, CoinJoinStarted, DirectSendRequest, DirectSendResult,
    JmAuthTokens, JmClient, JmClientConfig,
    JmGetInfo, JmSession, JmUtxo, StartMakerRequest, TakerStatus,
};
pub use jm_wallet_setup::{create_local_wallet_via_jm_create, CreatedViaJoinMarket};
pub use jm_process::{
    write_loopback_signet_config, write_managed_config, write_managed_config_with_scan, JmDaemon,
    JmDaemonConfig,
};
pub use mix::{
    coins_from_jm_utxos, mix_fee_disclosure, prepare_mix, preview_mix_selection, attach_orderbook_summary,
    select_coins_for_mixdepth, validate_counterparties, min_counterparties, MixCompletion, MixDestination,
    MixFeeDisclosure, MixFlow, MixPreview, MixSelection, PreparedMix, DEFAULT_COUNTERPARTIES,
    MIN_COUNTERPARTIES, MIN_COUNTERPARTIES_SIGNET_TEST, MAX_COUNTERPARTIES,
    ILLUSTRATIVE_REL_FEE_HIGH, ILLUSTRATIVE_REL_FEE_LOW,
};
pub use send::{
    broadcast_direct_send, parse_send_destination, preview_fee_choice, preview_send_selection,
    preview_send_selection_explicit_with_fee, resolve_send_fee, ResolvedSendFee,
    SendBroadcastResult, SendFeeChoice, SendPreview,
};
pub use mixdepth::{
    group_coins_by_mixdepth, CoinRef, Mixdepth, MixdepthBalance, WalletBalanceView,
    DEFAULT_MIXDEPTH_COUNT,
};
pub use neutrino::{NeutrinoBackend, NeutrinoConfig, NeutrinoHealth};
pub use ob_process::{OrderbookWatcherConfig, OrderbookWatcherDaemon, DEFAULT_OB_HTTP_HOST};
pub use orderbook::{
    estimate_sweep_match_amount, fetch_mix_orderbook_summary,
    fetch_mix_orderbook_summary_with_estimate, fetch_orderbook_browse, offer_usable_for_confirm,
    parse_orderbook_json, summarize_for_browse, summarize_for_mix, summarize_for_mix_with_estimate,
    MixOfferDetail, MixOrderbookSummary, OrderbookBrowseOffer, OrderbookBrowseView, OrderbookClient,
    OrderbookClientConfig, OrderbookOffer, OrderbookSnapshot, OrderbookSource,
    BONDLESS_REQUIRE_ZERO_FEE, DEFAULT_ORDERBOOK_WATCHER_PORT, FEATURE_NEUTRINO_COMPAT,
    MAX_BROWSE_OFFERS, MAX_OFFER_DETAILS, REQUIRE_NEUTRINO_COMPAT,
};
pub use mempool_conflict::{
    apply_jm_frozen_flags, filter_conflicted_mempool_coins, filter_conflicted_mempool_utxos,
    ConflictFilterReport,
};
pub use neutrino_client::{
    balance_view_from_coins, balance_view_from_utxos, NeutrinoClient, NeutrinoClientConfig,
    NeutrinoRescanStatus, NeutrinoStatus, NeutrinoTxRecord, NeutrinoUtxo,
};
pub use process::{force_kill_managed_children, managed_child_pids};
pub use runtime_paths::{verify_payload_manifest, PayloadCheck, dev_workspace_root, jm_data_dir, resolve_binary, resolve_wallet_dir, runtime_bin_dir, runtime_data_dir, runtime_root, RuntimeBinary, WINDOWS_DEV_JMWALLETD};
pub use seed::{MnemonicLength, WalletMnemonic};
pub use notifications::{
    format_btc, incoming_notification, mix_notification, sent_notification, IncomingTracker,
    MixPhaseTracker, TumblerTracker, WalletNotification,
};
pub use scan_window::{
    check_widen_only, clear_pending_scan, load_pending_scan, network_scan_floor,
    pending_scan_path, save_pending_scan, BirthdayChoice, PendingScan, PendingScanKind,
    BLOCKS_PER_DAY, SCAN_SAFETY_MARGIN_BLOCKS,
};
pub use sync_progress::{
    combine_sync_progress, parse_scan_progress_line, parse_scan_start_line, scan_state_from_log,
    scan_state_from_logs, LogScanState, ScanProgressLine, ScanStartLine, SyncProgress,
};
pub use sync::{
    backend_network_name, catch_up_wallet_tip, ensure_auto_sync_watched_disabled, jm_recover_and_display, local_address_list,
    rescan_start_height, wait_for_idle_rescan_slot, wait_for_neutrino_sync, SyncOrchestrator, SyncReport,
    NEUTRINOD_DISABLE_AUTO_SYNC_WATCHED, RESCAN_SAFETY_LOOKBACK_BLOCKS,
};
pub use supervisor::{
    BackendStatus, ComponentState, ComponentStatus, Failure, RestartPolicy, RestartTracker,
};
pub use tor::{ConnectMode, TorConfig, TorManager, TorPolicy};
pub use wallet_file::{validate_new_password, UnlockedWallet, WalletFileHeader, WalletPublicInfo, WALLET_FILE_VERSION};

/// Crate version string for diagnostics. Not a network or identity signal.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Build a local (non-daemon) balance view with fresh receive addresses.
pub fn local_receive_view(
    wallet: &UnlockedWallet,
    sync_status: impl Into<String>,
) -> Result<WalletBalanceView> {
    let seed = wallet.seed();
    let mut mixdepths = Vec::with_capacity(wallet.mixdepth_count as usize);
    for i in 0..wallet.mixdepth_count {
        let md = Mixdepth(i);
        let index = wallet
            .next_receive_index
            .get(i as usize)
            .copied()
            .unwrap_or(0);
        let address = derive_address(
            &seed,
            wallet.network,
            wallet.address_type,
            md,
            false,
            index,
        )?;
        mixdepths.push(MixdepthBalance::new(md, 0, 0, Some(address)));
    }
    Ok(WalletBalanceView {
        total_sats: 0,
        available_sats: 0,
        incoming_sats: 0,
        mixdepths,
        sync_status: sync_status.into(),
        hygiene_policy: hygiene_policy_summary(wallet.network),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitcoin::Network;
    use tempfile::TempDir;

    #[test]
    fn version_is_nonempty() {
        assert!(!version().is_empty());
    }

    #[test]
    fn local_view_labels_mixdepths_and_bc1q() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("w.wallet");
        let wallet = UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            5,
        )
        .unwrap();
        let view = local_receive_view(&wallet, "local (not yet synced)").unwrap();
        assert_eq!(view.mixdepths.len(), 5);
        assert_eq!(view.mixdepths[0].label, "Mixdepth 0");
        assert!(view.mixdepths[0].separated);
        assert!(view.hygiene_policy.contains("mixdepth"));
        assert!(view.hygiene_policy.contains("bc1q"));
        let addr = view.mixdepths[0].receive_address.as_deref().unwrap();
        assert!(addr.starts_with("bc1q"));
    }

    #[test]
    fn local_view_signet_hint_uses_tb1q() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("s.wallet");
        let wallet = UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Signet,
            5,
        )
        .unwrap();
        let view = local_receive_view(&wallet, "local").unwrap();
        assert!(view.hygiene_policy.contains("tb1q"));
        assert!(!view.hygiene_policy.contains("bc1q"));
        let addr = view.mixdepths[0].receive_address.as_deref().unwrap();
        assert!(addr.starts_with("tb1q"));
    }
}
