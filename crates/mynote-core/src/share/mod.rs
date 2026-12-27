//! Sans-I/O block sharing domain contract, hybrid zero-knowledge envelope compiler,
//! and 64-token Editorial Paper showcase page generator (`mynote-share:v1`).

pub mod config_sync;
pub mod crypto;
pub mod markdown_html;
pub mod showcase;

pub use config_sync::{
    aad_mnsc, decode_share_config_material, decode_share_setup_code, encode_share_config_material,
    encode_share_setup_code, merge_share_config_plaintexts, merge_share_state_plaintexts,
    seal_share_config_material, seal_share_state_material, unseal_share_config_material,
    unseal_share_config_material_with_keyring, unseal_share_state_material,
    unseal_share_state_material_with_keyring, ShareConfigMaterialV1, ShareConfigPlaintextV1,
    ShareSetupCodeV1, ShareStatePlaintextV1, SyncedBlockShareV1, SyncedShareTargetV1, MAGIC_MNSC,
    SHARE_SETUP_CODE_PREFIX,
};

use crate::error::{CoreError, ErrorCode};
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64U};
use base64::Engine;
use crypto::{
    aes256_gcm_encrypt, derive_share_keys, hex_encode_lower, sha256_bytes, DEFAULT_PBKDF2_ITERATIONS,
    SHARE_AAD_TAG,
};
use serde::{Deserialize, Serialize};
use showcase::{build_encrypted_capsule_shell_html, build_inner_showcase_html, build_public_showcase_html};
use zeroize::Zeroizing;

pub const SHARE_ENVELOPE_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareProtectionMode {
    #[default]
    SecretLink,
    Password,
    Public,
}

impl ShareProtectionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SecretLink => "secret_link",
            Self::Password => "password",
            Self::Public => "public",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "secret_link" | "secret-link" | "link" => Ok(Self::SecretLink),
            "password" | "pwd" => Ok(Self::Password),
            "public" => Ok(Self::Public),
            other => Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("unsupported share protection mode '{other}'"),
                "Use one of: secret-link, password, public",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareTtlPreset {
    OneHour,
    OneDay,
    #[default]
    SevenDays,
    ThirtyDays,
    Never,
}

impl ShareTtlPreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OneHour => "1h",
            Self::OneDay => "24h",
            Self::SevenDays => "7d",
            Self::ThirtyDays => "30d",
            Self::Never => "never",
        }
    }

    pub const fn bucket_prefix(self) -> &'static str {
        match self {
            Self::OneHour => "ttl-1h",
            Self::OneDay => "ttl-24h",
            Self::SevenDays => "ttl-7d",
            Self::ThirtyDays => "ttl-30d",
            Self::Never => "ttl-never",
        }
    }

    pub const fn duration_ms(self) -> Option<i64> {
        match self {
            Self::OneHour => Some(3_600_000),
            Self::OneDay => Some(86_400_000),
            Self::SevenDays => Some(7 * 86_400_000),
            Self::ThirtyDays => Some(30 * 86_400_000),
            Self::Never => None,
        }
    }

    pub fn expires_at_ms(self, now_ms: i64) -> Option<i64> {
        self.duration_ms().map(|d| now_ms.saturating_add(d))
    }

    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1h" | "one_hour" => Ok(Self::OneHour),
            "24h" | "1d" | "one_day" => Ok(Self::OneDay),
            "7d" | "seven_days" => Ok(Self::SevenDays),
            "30d" | "thirty_days" => Ok(Self::ThirtyDays),
            "never" | "none" | "0" => Ok(Self::Never),
            other => Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("unsupported share ttl '{other}'"),
                "Use one of: 1h, 24h, 7d, 30d, never",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareThemePreset {
    #[default]
    Auto,
    WarmLight,
    WarmDark,
    QuartzLight,
    QuartzDark,
}

impl ShareThemePreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::WarmLight => "warm_light",
            Self::WarmDark => "warm_dark",
            Self::QuartzLight => "quartz_light",
            Self::QuartzDark => "quartz_dark",
        }
    }

    pub const fn html_attrs(self) -> (&'static str, &'static str) {
        match self {
            Self::Auto | Self::WarmLight => ("warm", "light"),
            Self::WarmDark => ("warm", "dark"),
            Self::QuartzLight => ("quartz", "light"),
            Self::QuartzDark => ("quartz", "dark"),
        }
    }

    pub fn html_attrs_auto(self) -> (&'static str, &'static str) {
        match self {
            Self::Auto => ("warm", "auto"),
            other => other.html_attrs(),
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "warm-light" | "warm_light" => Ok(Self::WarmLight),
            "warm-dark" | "warm_dark" => Ok(Self::WarmDark),
            "quartz-light" | "quartz_light" => Ok(Self::QuartzLight),
            "quartz-dark" | "quartz_dark" => Ok(Self::QuartzDark),
            other => Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("unsupported share theme '{other}'"),
                "Use one of: auto, warm-light, warm-dark, quartz-light, quartz-dark",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareLifecycleStatus {
    Active,
    Revoking,
    Revoked,
    Expired,
}

impl ShareLifecycleStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Revoking => "revoking",
            Self::Revoked => "revoked",
            Self::Expired => "expired",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        match raw {
            "active" => Ok(Self::Active),
            "revoking" => Ok(Self::Revoking),
            "revoked" => Ok(Self::Revoked),
            "expired" => Ok(Self::Expired),
            other => Err(CoreError::new(
                ErrorCode::IntegrityError,
                format!("unknown share lifecycle status '{other}'"),
                "Inspect block_shares table",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareDriverKind {
    #[default]
    CloudflareShare,
}

impl ShareDriverKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CloudflareShare => "cloudflare_share",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cloudflare" | "cf" | "cloudflare_share" | "cloudflare-share" => Ok(Self::CloudflareShare),
            other => Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("unsupported share target kind '{other}'"),
                "Use 'cloudflare_share'",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareStorageBackend {
    #[default]
    Auto,
    CfR2,
    S3,
}

impl ShareStorageBackend {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::CfR2 => "cf_r2",
            Self::S3 => "s3",
        }
    }

    pub const fn api_value(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::CfR2 => Some("cf_r2"),
            Self::S3 => Some("s3"),
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" | "default" => Ok(Self::Auto),
            "r2" | "cf_r2" | "cf-r2" => Ok(Self::CfR2),
            "s3" | "s3_sigv4" | "external_s3" => Ok(Self::S3),
            other => Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("unsupported share storage backend '{other}'"),
                "Use one of: auto, cf_r2, s3",
            )),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShareEnvelopeV1 {
    pub v: u32,
    pub mode: ShareProtectionMode,
    pub has_password: bool,
    pub kdf_iterations: u32,
    pub salt_b64: String,
    pub iv_b64: String,
    pub aad_json: String,
    pub ct_b64: String,
    pub expires_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShareGatewayUploadBundle {
    pub share_id: String,
    pub mode: ShareProtectionMode,
    pub has_password: bool,
    pub kdf_salt_b64: Option<String>,
    pub kdf_iterations: u32,
    pub iv_b64: Option<String>,
    pub aad_json: Option<String>,
    pub ct_b64: Option<String>,
    pub fetch_auth_sha256_hex: Option<String>,
    pub public_html: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_backend: Option<String>,
    #[serde(default)]
    pub content_sha256: String,
    #[serde(default = "default_revision")]
    pub revision: u32,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub max_views: Option<u32>,
}

const fn default_revision() -> u32 {
    1
}

pub struct CompileShareInput<'a> {
    pub share_id: &'a str,
    pub content: &'a str,
    pub lang: &'a str,
    pub mode: ShareProtectionMode,
    pub password: Option<&'a str>,
    pub theme: ShareThemePreset,
    pub revision: u32,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub max_views: Option<u32>,
    pub master_key: [u8; 32],
    pub kdf_salt: [u8; 16],
    pub iv: [u8; 12],
}

pub struct CompiledShareBundle {
    pub share_id: String,
    pub standalone_html: String,
    pub gateway_bundle: ShareGatewayUploadBundle,
    /// Secret URL fragment value WITHOUT leading `#k=` (caller formats `#k=<val>` in memory only).
    pub url_fragment_key_b64u: Option<Zeroizing<String>>,
    pub content_sha256_hex: String,
    pub title_preview: String,
}

#[derive(Serialize)]
struct ShareInnerPayload<'a> {
    v: u32,
    title: &'a str,
    lang: &'a str,
    raw_md: &'a str,
    inner_html: &'a str,
}

/// Canonical AAD JSON binding share version, revision, protection mode, language, and timestamps.
pub fn build_share_aad_json(
    mode: ShareProtectionMode,
    lang: &str,
    revision: u32,
    created_at_ms: i64,
    expires_at_ms: Option<i64>,
) -> String {
    serde_json::json!({
        "aad": SHARE_AAD_TAG,
        "created_at_ms": created_at_ms,
        "expires_at_ms": expires_at_ms,
        "lang": lang.trim().to_ascii_lowercase(),
        "mode": mode.as_str(),
        "revision": revision.max(1),
        "v": SHARE_ENVELOPE_VERSION,
    })
    .to_string()
}

/// Decode a base64url `#k=` fragment key into a zeroized 32-byte master key for same-URL re-sync.
pub fn decode_fragment_key_b64u(b64u: &str) -> Result<Zeroizing<[u8; 32]>, CoreError> {
    let raw = Zeroizing::new(B64U.decode(b64u.trim().as_bytes()).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid share fragment key encoding: {e}"),
            "Expected base64url-encoded 32-byte master key",
        )
    })?);
    if raw.len() != 32 {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("share master key must be 32 bytes, got {}", raw.len()),
            "Regenerate the share link if its keyring entry is corrupted",
        ));
    }
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&raw);
    Ok(out)
}

/// Strip any `#fragment` from a URL before storing in SQLite or sending to Daemon/remote APIs.
pub fn strip_url_fragment(raw_url: &str) -> &str {
    raw_url.split('#').next().unwrap_or(raw_url)
}

/// Assemble a user-facing share URL appending `#k=<b64u_key>` purely in caller RAM.
pub fn format_share_url(base_url: &str, fragment_key_b64u: Option<&str>) -> Zeroizing<String> {
    let base = strip_url_fragment(base_url);
    match fragment_key_b64u {
        Some(k) if !k.is_empty() => Zeroizing::new(format!("{base}#k={k}")),
        _ => Zeroizing::new(base.to_string()),
    }
}

/// Pure Sans-I/O compiler producing both self-contained HTML and Edge Gateway upload DTOs.
pub fn compile_share_bundle(input: &CompileShareInput<'_>) -> Result<CompiledShareBundle, CoreError> {
    if input.share_id.trim().is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "share_id cannot be empty",
            "Generate a unique ULID share_id",
        ));
    }
    let norm_lang = input.lang.trim().to_ascii_lowercase();
    let content_sha256_hex = hex_encode_lower(&sha256_bytes(input.content.as_bytes()));

    if input.mode == ShareProtectionMode::Public {
        let (public_html, title) = build_public_showcase_html(
            input.content,
            &norm_lang,
            input.theme,
            input.created_at_ms,
            input.expires_at_ms,
        );
        return Ok(CompiledShareBundle {
            share_id: input.share_id.to_string(),
            gateway_bundle: ShareGatewayUploadBundle {
                share_id: input.share_id.to_string(),
                mode: ShareProtectionMode::Public,
                has_password: false,
                kdf_salt_b64: None,
                kdf_iterations: 0,
                iv_b64: None,
                aad_json: None,
                ct_b64: None,
                fetch_auth_sha256_hex: None,
                public_html: Some(public_html.clone()),
                storage_backend: None,
                content_sha256: content_sha256_hex.clone(),
                revision: input.revision.max(1),
                created_at_ms: input.created_at_ms,
                expires_at_ms: input.expires_at_ms,
                max_views: input.max_views,
            },
            standalone_html: public_html,
            url_fragment_key_b64u: None,
            content_sha256_hex,
            title_preview: title,
        });
    }

    let has_password = input.mode == ShareProtectionMode::Password;
    let password = if has_password {
        Some(input.password.unwrap_or(""))
    } else {
        None
    };
    let derived = derive_share_keys(
        &input.master_key,
        password,
        &input.kdf_salt,
        DEFAULT_PBKDF2_ITERATIONS,
    )?;

    let (inner_html, title) = build_inner_showcase_html(
        input.content,
        &norm_lang,
        input.theme,
        input.mode,
        input.created_at_ms,
        input.expires_at_ms,
    );
    let inner_json = Zeroizing::new(
        serde_json::to_vec(&ShareInnerPayload {
            v: SHARE_ENVELOPE_VERSION,
            title: &title,
            lang: &norm_lang,
            raw_md: input.content,
            inner_html: &inner_html,
        })
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed serializing share inner payload: {e}"),
                "Retry share creation",
            )
        })?,
    );

    let revision = input.revision.max(1);
    let aad_json = build_share_aad_json(
        input.mode,
        &norm_lang,
        revision,
        input.created_at_ms,
        input.expires_at_ms,
    );
    let ct_and_tag = aes256_gcm_encrypt(&derived.dek, &input.iv, &inner_json, aad_json.as_bytes());
    let salt_b64 = B64.encode(input.kdf_salt);
    let iv_b64 = B64.encode(input.iv);
    let ct_b64 = B64.encode(&ct_and_tag);

    let envelope = ShareEnvelopeV1 {
        v: SHARE_ENVELOPE_VERSION,
        mode: input.mode,
        has_password,
        kdf_iterations: derived.kdf_iterations,
        salt_b64: salt_b64.clone(),
        iv_b64: iv_b64.clone(),
        aad_json: aad_json.clone(),
        ct_b64: ct_b64.clone(),
        expires_at_ms: input.expires_at_ms,
    };
    let envelope_json = serde_json::to_string(&envelope).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed serializing share envelope: {e}"),
            "Retry share creation",
        )
    })?;
    let standalone_html = build_encrypted_capsule_shell_html(&envelope_json, has_password, input.theme);
    let url_fragment_key_b64u = Some(Zeroizing::new(B64U.encode(input.master_key)));
    let title_preview = title;

    Ok(CompiledShareBundle {
        share_id: input.share_id.to_string(),
        standalone_html,
        gateway_bundle: ShareGatewayUploadBundle {
            share_id: input.share_id.to_string(),
            mode: input.mode,
            has_password,
            kdf_salt_b64: Some(salt_b64),
            kdf_iterations: derived.kdf_iterations,
            iv_b64: Some(iv_b64),
            aad_json: Some(aad_json),
            ct_b64: Some(ct_b64),
            fetch_auth_sha256_hex: Some(derived.fetch_auth_sha256_hex),
            public_html: None,
            storage_backend: None,
            content_sha256: content_sha256_hex.clone(),
            revision,
            created_at_ms: input.created_at_ms,
            expires_at_ms: input.expires_at_ms,
            max_views: input.max_views,
        },
        url_fragment_key_b64u,
        content_sha256_hex,
        title_preview,
    })
}
