//! `LocalDaemonClient` methods targeting `/v1/local/shares*` (SEC-05 `http://localhost:<port>`).

use reqwest::Method;

use crate::protocol::{
    CreateShareClientRequest, DestroyAllSharesResponseDto, ShareCreateReceiptDto, ShareSweepResponseDto,
    ShareSyncContextDto, ShareTargetDto, SharesSnapshotDto, SyncShareClientRequest, UpsertShareTargetRequest,
};

use super::{LocalDaemonClient, TransportError};

impl LocalDaemonClient {
    pub async fn list_shares(&self) -> Result<(SharesSnapshotDto, bool), TransportError> {
        self.list_shares_with_sync(false).await
    }

    pub async fn list_shares_with_sync(
        &self,
        sync_remote: bool,
    ) -> Result<(SharesSnapshotDto, bool), TransportError> {
        #[derive(serde::Deserialize)]
        struct Wire {
            #[serde(flatten)]
            snapshot: SharesSnapshotDto,
            #[serde(default)]
            sync_enabled: bool,
        }
        let path = if sync_remote {
            "/v1/local/shares?sync=true"
        } else {
            "/v1/local/shares"
        };
        let wire: Wire = self.request_json_once(Method::GET, path, None::<&()>).await?;
        Ok((wire.snapshot, wire.sync_enabled))
    }

    pub async fn create_share_sealed(
        &self,
        req: &CreateShareClientRequest,
    ) -> Result<ShareCreateReceiptDto, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/shares", Some(req))
            .await
    }

    pub async fn get_share_sync_context(
        &self,
        share_id: &str,
    ) -> Result<ShareSyncContextDto, TransportError> {
        self.request_json_once(
            Method::GET,
            &format!("/v1/local/shares/{share_id}/sync-context"),
            None::<&()>,
        )
        .await
    }

    pub async fn sync_share_sealed(
        &self,
        share_id: &str,
        req: &SyncShareClientRequest,
    ) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(
            Method::PUT,
            &format!("/v1/local/shares/{share_id}/sync"),
            Some(req),
        )
        .await
    }

    pub async fn sync_share_daemon(
        &self,
        share_id: &str,
        password: Option<&str>,
    ) -> Result<serde_json::Value, TransportError> {
        let body = serde_json::json!({ "password": password });
        self.request_json_once(
            Method::PUT,
            &format!("/v1/local/shares/{share_id}/sync"),
            Some(&body),
        )
        .await
    }

    pub async fn revoke_share(&self, share_id: &str) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/shares/{share_id}/revoke"),
            Some(&serde_json::json!({})),
        )
        .await
    }

    pub async fn destroy_all_shares(&self) -> Result<DestroyAllSharesResponseDto, TransportError> {
        self.request_json_once(
            Method::POST,
            "/v1/local/shares/destroy-all",
            Some(&serde_json::json!({})),
        )
        .await
    }

    pub async fn delete_share_record(
        &self,
        share_id: &str,
        force_abandon: bool,
    ) -> Result<serde_json::Value, TransportError> {
        let path = if force_abandon {
            format!("/v1/local/shares/{share_id}?force_abandon=true")
        } else {
            format!("/v1/local/shares/{share_id}")
        };
        self.request_json_once(Method::DELETE, &path, None::<&()>).await
    }

    pub async fn sweep_shares(&self) -> Result<ShareSweepResponseDto, TransportError> {
        self.request_json_once(
            Method::POST,
            "/v1/local/shares/sweep",
            Some(&serde_json::json!({})),
        )
        .await
    }

    pub async fn upsert_share_target(
        &self,
        profile_id: &str,
        req: &UpsertShareTargetRequest,
    ) -> Result<ShareTargetDto, TransportError> {
        self.request_json_once(
            Method::PUT,
            &format!("/v1/local/shares/targets/{profile_id}"),
            Some(req),
        )
        .await
    }

    pub async fn delete_share_target(&self, profile_id: &str) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(
            Method::DELETE,
            &format!("/v1/local/shares/targets/{profile_id}"),
            None::<&()>,
        )
        .await
    }

    pub async fn test_share_target(&self, profile_id: &str) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/shares/targets/{profile_id}/test"),
            Some(&serde_json::json!({})),
        )
        .await
    }

    pub async fn export_share_target_code(
        &self,
        profile_id: &str,
    ) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(
            Method::GET,
            &format!("/v1/local/shares/targets/{profile_id}/export-code"),
            None::<&()>,
        )
        .await
    }

    pub async fn import_share_target_code(&self, setup_code: &str) -> Result<ShareTargetDto, TransportError> {
        let body = serde_json::json!({ "setup_code": setup_code });
        self.request_json_once(Method::POST, "/v1/local/shares/targets/import-code", Some(&body))
            .await
    }
}
