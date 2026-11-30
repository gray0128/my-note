use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Global machine-readable error code registry (`docs/interface-contracts.md` §1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidArgument,
    EmptyStdinRefused,
    InteractionRequired,
    UiConfirmationRequired,
    NotFound,
    InTrash,
    HeadMismatch,
    ConflictPresent,
    CasMismatch,
    BlockLocked,
    KeyShredded,
    KeyUnknown,
    KeyPendingShred,
    ShredStale,
    GraceTooShort,
    AuthRequired,
    DeviceRevoked,
    TokenScopeForbidden,
    SyncOffline,
    NoOnlineDesktop,
    RateLimited,
    ClipQuotaExceeded,
    #[cfg(feature = "space")]
    SpaceAlreadyInitialized,
    #[cfg(feature = "space")]
    LastAdminDeviceRefused,
    #[cfg(feature = "space")]
    SpaceQuotaExceeded,
    #[cfg(feature = "space")]
    ClientUpgradeRequired,
    FormatSyntaxError,
    #[cfg(feature = "plugin")]
    PluginInvalidManifest,
    #[cfg(feature = "plugin")]
    PluginResourceExceeded,
    #[cfg(feature = "plugin")]
    PluginExecutionFailed,
    KeyMissing,
    IntegrityError,
}

impl ErrorCode {
    /// Stable CLI exit code (`docs/interface-contracts.md` §1).
    pub const fn exit_code(self) -> i32 {
        match self {
            Self::InvalidArgument
            | Self::EmptyStdinRefused
            | Self::InteractionRequired
            | Self::UiConfirmationRequired => 2,
            #[cfg(feature = "space")]
            Self::SpaceAlreadyInitialized => 2,
            #[cfg(feature = "plugin")]
            Self::PluginInvalidManifest => 2,
            Self::NotFound | Self::InTrash => 3,
            Self::HeadMismatch
            | Self::ConflictPresent
            | Self::CasMismatch
            | Self::KeyPendingShred
            | Self::ShredStale => 4,
            #[cfg(feature = "space")]
            Self::LastAdminDeviceRefused => 4,
            Self::BlockLocked
            | Self::KeyShredded
            | Self::KeyUnknown
            | Self::GraceTooShort
            | Self::AuthRequired
            | Self::DeviceRevoked
            | Self::TokenScopeForbidden => 5,
            Self::SyncOffline | Self::NoOnlineDesktop | Self::RateLimited | Self::ClipQuotaExceeded => 6,
            #[cfg(feature = "space")]
            Self::SpaceQuotaExceeded | Self::ClientUpgradeRequired => 6,
            Self::FormatSyntaxError => 7,
            #[cfg(feature = "plugin")]
            Self::PluginResourceExceeded | Self::PluginExecutionFailed => 7,
            Self::KeyMissing | Self::IntegrityError => 8,
        }
    }

    /// Canonical HTTP status code (`docs/interface-contracts.md` §1).
    pub const fn http_status(self) -> u16 {
        match self {
            Self::InvalidArgument | Self::EmptyStdinRefused | Self::InteractionRequired => 400,
            #[cfg(feature = "plugin")]
            Self::PluginInvalidManifest => 400,
            Self::UiConfirmationRequired => 428,
            Self::NotFound | Self::InTrash => 404,
            Self::HeadMismatch
            | Self::ConflictPresent
            | Self::CasMismatch
            | Self::KeyUnknown
            | Self::KeyPendingShred
            | Self::ShredStale
            | Self::NoOnlineDesktop => 409,
            #[cfg(feature = "space")]
            Self::SpaceAlreadyInitialized | Self::LastAdminDeviceRefused => 409,
            Self::BlockLocked => 423,
            Self::KeyShredded => 410,
            Self::GraceTooShort | Self::FormatSyntaxError => 422,
            #[cfg(feature = "plugin")]
            Self::PluginResourceExceeded | Self::PluginExecutionFailed => 422,
            Self::AuthRequired | Self::DeviceRevoked => 401,
            Self::TokenScopeForbidden => 403,
            Self::SyncOffline => 503,
            Self::RateLimited => 429,
            Self::ClipQuotaExceeded => 507,
            #[cfg(feature = "space")]
            Self::SpaceQuotaExceeded => 507,
            #[cfg(feature = "space")]
            Self::ClientUpgradeRequired => 426,
            Self::KeyMissing | Self::IntegrityError => 500,
        }
    }

    pub const fn retryable(self) -> bool {
        matches!(
            self,
            Self::HeadMismatch
                | Self::CasMismatch
                | Self::KeyPendingShred
                | Self::ShredStale
                | Self::SyncOffline
                | Self::NoOnlineDesktop
                | Self::RateLimited
        )
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::EmptyStdinRefused => "EMPTY_STDIN_REFUSED",
            Self::InteractionRequired => "INTERACTION_REQUIRED",
            Self::UiConfirmationRequired => "UI_CONFIRMATION_REQUIRED",
            Self::NotFound => "NOT_FOUND",
            Self::InTrash => "IN_TRASH",
            Self::HeadMismatch => "HEAD_MISMATCH",
            Self::ConflictPresent => "CONFLICT_PRESENT",
            Self::CasMismatch => "CAS_MISMATCH",
            Self::BlockLocked => "BLOCK_LOCKED",
            Self::KeyShredded => "KEY_SHREDDED",
            Self::KeyUnknown => "KEY_UNKNOWN",
            Self::KeyPendingShred => "KEY_PENDING_SHRED",
            Self::ShredStale => "SHRED_STALE",
            Self::GraceTooShort => "GRACE_TOO_SHORT",
            Self::AuthRequired => "AUTH_REQUIRED",
            Self::DeviceRevoked => "DEVICE_REVOKED",
            Self::TokenScopeForbidden => "TOKEN_SCOPE_FORBIDDEN",
            Self::SyncOffline => "SYNC_OFFLINE",
            Self::NoOnlineDesktop => "NO_ONLINE_DESKTOP",
            Self::RateLimited => "RATE_LIMITED",
            Self::ClipQuotaExceeded => "CLIP_QUOTA_EXCEEDED",
            #[cfg(feature = "space")]
            Self::SpaceAlreadyInitialized => "SPACE_ALREADY_INITIALIZED",
            #[cfg(feature = "space")]
            Self::LastAdminDeviceRefused => "LAST_ADMIN_DEVICE_REFUSED",
            #[cfg(feature = "space")]
            Self::SpaceQuotaExceeded => "SPACE_QUOTA_EXCEEDED",
            #[cfg(feature = "space")]
            Self::ClientUpgradeRequired => "CLIENT_UPGRADE_REQUIRED",
            Self::FormatSyntaxError => "FORMAT_SYNTAX_ERROR",
            #[cfg(feature = "plugin")]
            Self::PluginInvalidManifest => "PLUGIN_INVALID_MANIFEST",
            #[cfg(feature = "plugin")]
            Self::PluginResourceExceeded => "PLUGIN_RESOURCE_EXCEEDED",
            #[cfg(feature = "plugin")]
            Self::PluginExecutionFailed => "PLUGIN_EXECUTION_FAILED",
            Self::KeyMissing => "KEY_MISSING",
            Self::IntegrityError => "INTEGRITY_ERROR",
        }
    }
}

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("{code:?}: {message}")]
    Coded {
        code: ErrorCode,
        message: String,
        hint: String,
        details: Option<serde_json::Value>,
    },
}

impl CoreError {
    pub fn new(code: ErrorCode, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self::Coded {
            code,
            message: message.into(),
            hint: hint.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, value: serde_json::Value) -> Self {
        match &mut self {
            Self::Coded { details, .. } => *details = Some(value),
        }
        self
    }

    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Coded { code, .. } => *code,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Coded { message, .. } => message,
        }
    }

    pub fn hint(&self) -> &str {
        match self {
            Self::Coded { hint, .. } => hint,
        }
    }

    pub fn details(&self) -> Option<&serde_json::Value> {
        match self {
            Self::Coded { details, .. } => details.as_ref(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_online_desktop_error_code_mapping() {
        let code = ErrorCode::NoOnlineDesktop;
        assert_eq!(code.exit_code(), 6);
        assert_eq!(code.http_status(), 409);
        assert!(code.retryable());
        assert_eq!(code.as_str(), "NO_ONLINE_DESKTOP");
        assert_eq!(serde_json::to_string(&code).unwrap(), "\"NO_ONLINE_DESKTOP\"");
        assert_eq!(
            serde_json::from_str::<ErrorCode>("\"NO_ONLINE_DESKTOP\"").unwrap(),
            ErrorCode::NoOnlineDesktop
        );
    }

    #[test]
    fn clip_quota_exceeded_error_code_mapping() {
        let code = ErrorCode::ClipQuotaExceeded;
        assert_eq!(code.exit_code(), 6);
        assert_eq!(code.http_status(), 507);
        assert!(!code.retryable());
        assert_eq!(code.as_str(), "CLIP_QUOTA_EXCEEDED");
        assert_eq!(serde_json::to_string(&code).unwrap(), "\"CLIP_QUOTA_EXCEEDED\"");
        assert_eq!(
            serde_json::from_str::<ErrorCode>("\"CLIP_QUOTA_EXCEEDED\"").unwrap(),
            ErrorCode::ClipQuotaExceeded
        );
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn plugin_error_code_mappings() {
        let cases = [
            (
                ErrorCode::PluginInvalidManifest,
                "PLUGIN_INVALID_MANIFEST",
                2,
                400,
                false,
            ),
            (
                ErrorCode::PluginResourceExceeded,
                "PLUGIN_RESOURCE_EXCEEDED",
                7,
                422,
                false,
            ),
            (
                ErrorCode::PluginExecutionFailed,
                "PLUGIN_EXECUTION_FAILED",
                7,
                422,
                false,
            ),
        ];
        for (code, wire, exit, http, retryable) in cases {
            assert_eq!(code.as_str(), wire);
            assert_eq!(code.exit_code(), exit);
            assert_eq!(code.http_status(), http);
            assert_eq!(code.retryable(), retryable);
            let json = serde_json::to_string(&code).unwrap();
            assert_eq!(json, format!("\"{wire}\""));
            assert_eq!(serde_json::from_str::<ErrorCode>(&json).unwrap(), code);
        }
    }

    #[cfg(feature = "space")]
    #[test]
    fn m6_space_and_device_error_code_mappings() {
        let cases = [
            (
                ErrorCode::SpaceAlreadyInitialized,
                "SPACE_ALREADY_INITIALIZED",
                2,
                409,
                false,
            ),
            (
                ErrorCode::LastAdminDeviceRefused,
                "LAST_ADMIN_DEVICE_REFUSED",
                4,
                409,
                false,
            ),
            (
                ErrorCode::SpaceQuotaExceeded,
                "SPACE_QUOTA_EXCEEDED",
                6,
                507,
                false,
            ),
            (
                ErrorCode::ClientUpgradeRequired,
                "CLIENT_UPGRADE_REQUIRED",
                6,
                426,
                false,
            ),
        ];
        for (code, wire, exit, http, retryable) in cases {
            assert_eq!(code.as_str(), wire);
            assert_eq!(code.exit_code(), exit);
            assert_eq!(code.http_status(), http);
            assert_eq!(code.retryable(), retryable);
            let json = serde_json::to_string(&code).unwrap();
            assert_eq!(json, format!("\"{wire}\""));
            assert_eq!(serde_json::from_str::<ErrorCode>(&json).unwrap(), code);
        }
    }
}
