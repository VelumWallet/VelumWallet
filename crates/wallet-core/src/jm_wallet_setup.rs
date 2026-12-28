//! Create a local wallet from a JoinMarket `POST /wallet/create` response.
//!
//! A GUI "Create" must use the daemon create endpoint so JoinMarket can
//! auto-initialize commitment history for a freshly generated mnemonic.
//! Do not generate a local seed and later `POST /wallet/recover` it — recovery
//! never auto-inits history.

use std::path::Path;

use bitcoin::Network;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::jm_client::{JmAuthTokens, JmClient};
use crate::wallet_file::UnlockedWallet;
use crate::DEFAULT_MIXDEPTH_COUNT;

/// BIP-39 phrase returned by JoinMarket create, plus the auth session.
/// The phrase is held in zeroizing memory and cleared from `auth` as soon
/// as it is taken, so only one copy exists and it is wiped on drop.
pub struct CreatedViaJoinMarket {
    pub mnemonic: Zeroizing<String>,
    pub auth: JmAuthTokens,
    pub wallet: UnlockedWallet,
}

impl std::fmt::Debug for CreatedViaJoinMarket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedViaJoinMarket")
            .field("mnemonic", &"<redacted>")
            .field("auth", &self.auth)
            .field("wallet", &"<wallet>")
            .finish()
    }
}

/// Call `POST /api/v1/wallet/create`, then encrypt the returned seed into the
/// local wallet file. Never posts `/wallet/recover`.
pub async fn create_local_wallet_via_jm_create(
    client: &JmClient,
    local_wallet_path: &Path,
    password: &str,
    network: Network,
    walletname: &str,
    bip39_passphrase: &str,
) -> Result<CreatedViaJoinMarket> {
    if local_wallet_path.exists() {
        return Err(Error::Config(
            "a wallet file already exists — recover/unlock instead".into(),
        ));
    }
    let mut auth = client
        .wallet_create(walletname, password, bip39_passphrase)
        .await?;
    // Take (not clone) the phrase out of the auth struct so no second plain
    // copy is retained for the struct's lifetime.
    let mnemonic = Zeroizing::new(auth.seedphrase.take().ok_or_else(|| {
        Error::JmApi("JoinMarket create did not return a seed phrase".into())
    })?);
    // A daemon-supplied phrase for a passphrase wallet would derive a
    // different local wallet than the daemon's; recover with the same
    // passphrase so local and daemon wallets match.
    let wallet = UnlockedWallet::recover_with_passphrase(
        local_wallet_path,
        password,
        &mnemonic,
        bip39_passphrase,
        network,
        DEFAULT_MIXDEPTH_COUNT,
    )?;
    Ok(CreatedViaJoinMarket {
        mnemonic,
        auth,
        wallet,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jm_client::JmClientConfig;
    use crate::seed::WalletMnemonic;
    use serde_json::json;
    use std::time::Duration;
    use tempfile::TempDir;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const PW: &str = "password-ok-long";
    const PHRASE: &str =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    fn client(server: &MockServer) -> JmClient {
        JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap()
    }

    fn create_body() -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "walletname": "privacy-wallet",
            "token": "access-token",
            "refresh_token": "refresh-token",
            "expires_in": 1800,
            "seedphrase": PHRASE,
        }))
    }

    #[tokio::test]
    async fn create_posts_wallet_create_not_recover() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/create"))
            .respond_with(create_body())
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/recover"))
            .respond_with(ResponseTemplate::new(500).set_body_string("recover must not be called"))
            .expect(0)
            .mount(&server)
            .await;

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("default.wallet");
        let created = create_local_wallet_via_jm_create(
            &client(&server),
            &path,
            PW,
            Network::Signet,
            "privacy-wallet",
            "",
        )
        .await
        .unwrap();
        assert!(path.is_file());
        assert_eq!(&*created.mnemonic, PHRASE);
        assert!(created.auth.seedphrase.is_none());
        assert_eq!(created.auth.walletname, "privacy-wallet");
        let unlocked = UnlockedWallet::unlock(&path, PW).unwrap();
        assert_eq!(unlocked.mnemonic.phrase(), PHRASE);
        assert_eq!(unlocked.network, Network::Signet);
    }

    #[tokio::test]
    async fn create_refuses_to_overwrite_an_existing_local_file() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/create"))
            .respond_with(create_body())
            .expect(0)
            .mount(&server)
            .await;

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("default.wallet");
        // Existing local wallet (any bytes are enough to block create).
        std::fs::write(&path, b"existing").unwrap();
        let err = create_local_wallet_via_jm_create(
            &client(&server),
            &path,
            PW,
            Network::Signet,
            "privacy-wallet",
            "",
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("already exists"), "{err}");
    }

    #[tokio::test]
    async fn create_fails_if_daemon_omits_the_seed() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/create"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "walletname": "privacy-wallet",
                "token": "access-token",
                "refresh_token": "refresh-token",
                "expires_in": 1800
            })))
            .mount(&server)
            .await;

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("default.wallet");
        let err = create_local_wallet_via_jm_create(
            &client(&server),
            &path,
            PW,
            Network::Signet,
            "privacy-wallet",
            "",
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("seed phrase"), "{err}");
        assert!(!path.exists());
    }

    #[test]
    fn recover_from_phrase_does_not_write_commitment_history() {
        // GUI Recover writes only the local wallet file. It must not invent
        // commitments.json, and it does not call JoinMarket create.
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("default.wallet");
        let data_dir = tmp.path().join("jm");
        std::fs::create_dir_all(&data_dir).unwrap();
        UnlockedWallet::recover(&path, PW, PHRASE, Network::Signet, 5).unwrap();
        assert!(path.is_file());
        assert!(!data_dir.join("cmtdata").join("commitments.json").exists());
        let _ = WalletMnemonic::from_phrase(PHRASE).unwrap();
    }
}
