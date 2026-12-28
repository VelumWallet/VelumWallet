use super::*;
use crate::activity::{confirmation_count, ActivityItem};
use crate::neutrino_client::NeutrinoClientConfig;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NOW: u64 = 1_800_000_000;
const OLD: u64 = 1_700_000_000;

fn item(n: u64, height: u64, tip: u64) -> ActivityItem {
    let confirmed = height > 0;
    ActivityItem {
        txid: format!("{n:064x}"),
        direction: "receive".into(),
        amount_sats: 10_000,
        confirmed,
        height,
        confirmations: confirmation_count(confirmed, height, tip),
        status: if confirmed {
            "Confirmed"
        } else {
            "Unconfirmed"
        }
        .into(),
        addresses: vec![],
        mixdepths: vec![],
        fee_sats: None,
        timestamp: None,
        label: None,
    }
}

fn view(items: Vec<ActivityItem>) -> ActivityView {
    ActivityView {
        items,
        notes: vec![],
    }
}

fn client(server: &MockServer) -> NeutrinoClient {
    NeutrinoClient::new(NeutrinoClientConfig {
        base_url: server.uri(),
        auth_token: Some("test-token".into()),
        ..Default::default()
    })
    .unwrap()
}

fn scope(dir: &tempfile::TempDir, name: &str) -> TimestampScope {
    TimestampScope::new(dir.path().join(format!("{name}.wallet")), "signet", name)
}

async fn mount_header(server: &MockServer, height: u64, time: i64) {
    Mock::given(method("GET"))
        .and(path(format!("/v1/block/{height}/header")))
        .and(header("authorization", "Bearer test-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "height": height, "timestamp": time, "hash": "00"
        })))
        .mount(server)
        .await;
}

async fn enrich(c: &NeutrinoClient, s: &TimestampScope, v: &mut ActivityView, tip: u64, now: u64) {
    fetch_block_times(c, s, v, tip).await;
    apply_timestamps(s, v, tip, true, now);
}

#[tokio::test]
async fn confirmed_rows_use_and_cache_local_block_headers() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let s = scope(&dir, "one");
    let c = client(&server);
    mount_header(&server, 100, OLD as i64).await;

    let mut local = item(3, 100, 1000);
    local.timestamp = Some(OLD - 10);
    let mut v = view(vec![item(1, 100, 1000), item(2, 100, 1000), local]);
    enrich(&c, &s, &mut v, 1000, NOW).await;
    assert_eq!(v.items[0].timestamp, Some(OLD));
    assert_eq!(v.items[1].timestamp, Some(OLD));
    assert_eq!(v.items[2].timestamp, Some(OLD - 10));

    let mut again = view(vec![item(1, 100, 1000)]);
    enrich(&c, &s, &mut again, 1000, NOW + 5).await;
    assert_eq!(again.items[0].timestamp, Some(OLD));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(!timestamps_path(&s.wallet_path).exists());
}

#[tokio::test]
async fn first_seen_is_persisted_and_later_replaced_by_block_time() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let s = scope(&dir, "one");
    let c = client(&server);
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let mut v = view(vec![
        item(1, 0, 1000),
        item(2, 994, 1000),
        item(3, 993, 1000),
    ]);
    enrich(&c, &s, &mut v, 1000, NOW).await;
    assert_eq!(v.items[0].timestamp, Some(NOW));
    assert_eq!(v.items[1].timestamp, Some(NOW));
    assert_eq!(v.items[2].timestamp, None);

    let file = timestamps_path(&s.wallet_path);
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        saved["transactions"][format!("{:064x}", 1)]["first_seen"],
        NOW
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    // Simulate an application restart: only the wallet's file remains.
    cache().remove(&s);
    let mut reloaded = view(vec![item(1, 1001, 2000), item(2, 994, 2000)]);
    enrich(&c, &s, &mut reloaded, 2000, NOW + 100_000).await;
    assert_eq!(reloaded.items[0].timestamp, Some(NOW));
    assert_eq!(reloaded.items[1].timestamp, Some(NOW));

    cache().remove(&s);
    server.reset().await;
    mount_header(&server, 1001, (NOW + 600) as i64).await;
    let mut confirmed = view(vec![item(1, 1001, 2000)]);
    enrich(&c, &s, &mut confirmed, 2000, NOW + 100_001).await;
    assert_eq!(confirmed.items[0].timestamp, Some(NOW + 600));
}

#[tokio::test]
async fn old_recovered_transactions_never_get_current_time() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let s = scope(&dir, "recovered");
    let c = client(&server);
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let mut v = view((1..=30).map(|n| item(n, 100 + n, 100_000)).collect());
    enrich(&c, &s, &mut v, 100_000, NOW).await;
    assert!(v.items.iter().all(|i| i.timestamp.is_none()));

    // Unknown tip: confirmed rows have zero confirmations but are not mempool rows.
    let mut unknown = view(vec![item(40, 100, 0)]);
    enrich(&c, &s, &mut unknown, 0, NOW).await;
    assert_eq!(unknown.items[0].timestamp, None);

    // While syncing, the daemon's tip itself may be years old.
    let mut syncing = view(vec![item(41, 100, 100), item(42, 2000, 100)]);
    apply_timestamps(&s, &mut syncing, 100, false, NOW);
    assert!(syncing.items.iter().all(|i| i.timestamp.is_none()));
    apply_timestamps(&s, &mut syncing, 100, true, NOW);
    assert_eq!(syncing.items[1].timestamp, None);
    let mut still_syncing = view(vec![item(43, 100, 100)]);
    apply_timestamps(&s, &mut still_syncing, 100, false, NOW);
    assert_eq!(still_syncing.items[0].timestamp, None);

    // Back off instead of repeating failed lookups on every refresh.
    let requests = server.received_requests().await.unwrap();
    assert!(requests.len() <= BATCH);
    let saved = load(&s).unwrap();
    assert_eq!(saved.len(), 1);
    assert!(saved.contains_key(&format!("{:064x}", 41)));
}

#[tokio::test]
async fn slow_daemon_times_out_and_keeps_activity() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let s = scope(&dir, "one");
    let c = client(&server);
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(5))
                .set_body_json(json!({"height": 10, "timestamp": OLD})),
        )
        .mount(&server)
        .await;
    let mut v = view(vec![item(1, 10, 1000), item(2, 0, 1000)]);
    let start = Instant::now();
    enrich(&c, &s, &mut v, 1000, NOW).await;
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(v.items.len(), 2);
    assert_eq!(v.items[0].timestamp, None);
    assert_eq!(v.items[1].timestamp, Some(NOW));

    let start = Instant::now();
    let mut again = view(vec![item(1, 10, 1000)]);
    enrich(&c, &s, &mut again, 1000, NOW + 1).await;
    assert!(start.elapsed() < Duration::from_millis(500));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn invalid_headers_and_redirects_are_ignored() {
    let server = MockServer::start().await;
    let other = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server);

    mount_header(&server, 10, 0).await;
    Mock::given(method("GET"))
        .and(path("/v1/block/11/header"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"height": 99, "timestamp": OLD})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/block/12/header"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/block/13/header"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", other.uri().as_str()))
        .mount(&server)
        .await;

    let s = scope(&dir, "one");
    let mut v = view(vec![
        item(1, 10, 1000),
        item(2, 11, 1000),
        item(3, 12, 1000),
        item(4, 13, 1000),
    ]);
    enrich(&c, &s, &mut v, 1000, NOW).await;
    assert!(v.items.iter().all(|i| i.timestamp.is_none()));
    assert!(other.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn timestamp_storage_is_separate_per_wallet_and_network() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server);
    let a = scope(&dir, "one");
    let b = scope(&dir, "two");
    let mut v = view(vec![item(1, 0, 1000)]);
    enrich(&c, &a, &mut v, 1000, NOW).await;
    assert_ne!(
        timestamps_path(&a.wallet_path),
        timestamps_path(&b.wallet_path)
    );

    let mut old = view(vec![item(1, 10, 1000)]);
    apply_timestamps(&b, &mut old, 1000, true, NOW + 10);
    assert_eq!(old.items[0].timestamp, None);

    let mut other_network = a.clone();
    other_network.network = "bitcoin".into();
    apply_timestamps(&other_network, &mut old, 1000, true, NOW + 10);
    assert_eq!(old.items[0].timestamp, None);

    let replaced = TimestampScope::new(a.wallet_path.clone(), "signet", "different-wallet");
    apply_timestamps(&replaced, &mut old, 1000, true, NOW + 10);
    assert_eq!(old.items[0].timestamp, None);
}

#[test]
fn corrupt_or_unwritable_storage_does_not_break_activity() {
    let dir = tempfile::tempdir().unwrap();
    let s = scope(&dir, "one");
    let file = timestamps_path(&s.wallet_path);
    std::fs::write(&file, b"broken").unwrap();

    let mut v = view(vec![item(1, 0, 1000), item(2, 10, 1000)]);
    apply_timestamps(&s, &mut v, 1000, true, NOW);
    assert_eq!(v.items[0].timestamp, Some(NOW));
    assert_eq!(v.items[1].timestamp, None);
    assert_eq!(std::fs::read(&file).unwrap(), b"broken");

    let mut again = view(vec![item(1, 0, 1000)]);
    apply_timestamps(&s, &mut again, 1000, true, NOW + 20);
    assert_eq!(again.items[0].timestamp, Some(NOW));

    let missing = TimestampScope::new(dir.path().join("absent").join("w.wallet"), "signet", "w");
    let mut v = view(vec![item(3, 0, 1000)]);
    apply_timestamps(&missing, &mut v, 1000, true, NOW);
    assert_eq!(v.items[0].timestamp, Some(NOW));
    assert!(!dir.path().join("absent").exists());
}

#[tokio::test]
async fn changed_tip_refreshes_recent_block_after_reorg() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let s = scope(&dir, "one");
    let c = client(&server);
    mount_header(&server, 100, OLD as i64).await;
    let mut v = view(vec![item(1, 100, 100)]);
    enrich(&c, &s, &mut v, 100, NOW).await;
    assert_eq!(v.items[0].timestamp, Some(OLD));

    server.reset().await;
    mount_header(&server, 100, (OLD + 30) as i64).await;
    let mut v = view(vec![item(1, 100, 101)]);
    enrich(&c, &s, &mut v, 101, NOW).await;
    assert_eq!(v.items[0].timestamp, Some(OLD + 30));
}

#[test]
fn stored_first_seen_entries_are_bounded() {
    let mut map: BTreeMap<String, u64> = (1..=(MAX_FIRST_SEEN as u64 + 5))
        .map(|n| (format!("{n:064x}"), NOW + n))
        .collect();
    trim(&mut map);
    assert_eq!(map.len(), MAX_FIRST_SEEN);
    assert!(!map.contains_key(&format!("{:064x}", 1)));
}
