//! macOS Touch ID / Owner Authentication (`LocalAuthentication`) and Login Keychain
//! storage for the Vault's KDF-derived `pass_key` (never the raw passphrase or VKEK).

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

pub const KEYCHAIN_SERVICE: &str = "dev.mynote.desktop.vault-biometric";

const RECORD_VERSION: u8 = 1;
const RECORD_LEN: usize = 1 + 16 + 32;

/// KDF-derived 32-byte `pass_key` bound to its 16-byte `kdf_salt`.
///
/// Never stores raw passphrase plaintext or VKEK; automatically invalidated if `VaultHeaderV1.kdf.salt`
/// changes (e.g., when the Vault passphrase is changed on another device).
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct BiometricPassKeyRecord {
    pub kdf_salt: [u8; 16],
    pub pass_key: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for BiometricPassKeyRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BiometricPassKeyRecord")
            .field("kdf_salt", &self.kdf_salt)
            .field("pass_key", &"<redacted>")
            .finish()
    }
}

impl BiometricPassKeyRecord {
    pub fn new(kdf_salt: [u8; 16], pass_key: Zeroizing<[u8; 32]>) -> Self {
        Self { kdf_salt, pass_key }
    }

    pub fn encode(&self) -> Zeroizing<[u8; RECORD_LEN]> {
        let mut out = Zeroizing::new([0u8; RECORD_LEN]);
        out[0] = RECORD_VERSION;
        out[1..17].copy_from_slice(&self.kdf_salt);
        out[17..RECORD_LEN].copy_from_slice(&*self.pass_key);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, BiometricAuthError> {
        if bytes.len() != RECORD_LEN || bytes[0] != RECORD_VERSION {
            return Err(BiometricAuthError::CorruptRecord);
        }
        let mut kdf_salt = [0u8; 16];
        kdf_salt.copy_from_slice(&bytes[1..17]);
        let mut pass_key = Zeroizing::new([0u8; 32]);
        pass_key.copy_from_slice(&bytes[17..RECORD_LEN]);
        Ok(Self { kdf_salt, pass_key })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BiometryKind {
    None,
    TouchId,
    FaceId,
    OpticId,
    OwnerAuthFallback,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BiometricAvailability {
    pub available: bool,
    pub biometry: BiometryKind,
    pub unlock_label: &'static str,
    pub unavailable_reason: Option<String>,
}

impl Default for BiometricAvailability {
    fn default() -> Self {
        Self {
            available: false,
            biometry: BiometryKind::None,
            unlock_label: "Touch ID Unavailable",
            unavailable_reason: None,
        }
    }
}

impl BiometricAvailability {
    pub fn unlock_label_for(&self, locale: crate::prefs::Locale) -> &'static str {
        match (locale, self.available, self.biometry) {
            (crate::prefs::Locale::ZhCn, false, _) => "触控 ID 不可用",
            (crate::prefs::Locale::En, false, _) => "Touch ID Unavailable",
            (crate::prefs::Locale::ZhCn, true, BiometryKind::TouchId) => "触控 ID 解锁",
            (crate::prefs::Locale::En, true, BiometryKind::TouchId) => "Touch ID",
            (
                crate::prefs::Locale::ZhCn,
                true,
                BiometryKind::FaceId | BiometryKind::OpticId,
            ) => "生物识别解锁",
            (crate::prefs::Locale::En, true, BiometryKind::FaceId | BiometryKind::OpticId) => {
                "Biometrics"
            }
            (crate::prefs::Locale::ZhCn, true, _) => "系统认证解锁",
            (crate::prefs::Locale::En, true, _) => "System Auth",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BiometricAuthError {
    Unavailable(String),
    NotEnrolled,
    Cancelled,
    AuthFailed(String),
    KeychainAccessDenied(String),
    CorruptRecord,
}

impl BiometricAuthError {
    pub fn localized_message(&self, locale: crate::prefs::Locale) -> String {
        match locale {
            crate::prefs::Locale::ZhCn => match self {
                Self::Unavailable(msg) => format!("系统生物识别/认证不可用：{msg}"),
                Self::NotEnrolled => "当前数据目录尚未启用触控 ID 解锁".to_string(),
                Self::Cancelled => "已取消系统认证".to_string(),
                Self::AuthFailed(msg) => format!("系统认证失败：{msg}"),
                Self::KeychainAccessDenied(msg) => format!("钥匙串读取被拒绝：{msg}"),
                Self::CorruptRecord => "钥匙串中的指纹解锁凭据已损坏".to_string(),
            },
            crate::prefs::Locale::En => self.to_string(),
        }
    }
}

impl fmt::Display for BiometricAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "System biometrics/authentication unavailable: {msg}"),
            Self::NotEnrolled => {
                write!(f, "Touch ID unlock is not enabled for this data directory")
            }
            Self::Cancelled => write!(f, "System authentication cancelled"),
            Self::AuthFailed(msg) => write!(f, "System authentication failed: {msg}"),
            Self::KeychainAccessDenied(msg) => write!(f, "Keychain access denied: {msg}"),
            Self::CorruptRecord => write!(f, "Stored biometric passkey record in Keychain is corrupt"),
        }
    }
}

impl std::error::Error for BiometricAuthError {}

/// Platform abstraction for biometric / owner authentication and OS keychain pass_key storage.
pub trait BiometricBackend: Send + Sync {
    fn availability(&self) -> BiometricAvailability;
    fn is_enrolled(&self, data_dir: &Path) -> bool;
    fn enroll(
        &self,
        data_dir: &Path,
        record: &BiometricPassKeyRecord,
    ) -> Result<(), BiometricAuthError>;
    fn unenroll(&self, data_dir: &Path) -> Result<(), BiometricAuthError>;
    fn authenticate_and_load(
        &self,
        data_dir: &Path,
        reason: &str,
    ) -> Result<BiometricPassKeyRecord, BiometricAuthError>;
}

pub fn default_biometric_backend() -> Arc<dyn BiometricBackend> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::MacOsBiometricBackend::new())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(UnsupportedBiometricBackend)
    }
}

/// Deterministic Login Keychain account identifier scoped to a specific `MYNOTE_DATA_DIR`.
pub fn keychain_account_for(data_dir: &Path) -> String {
    let resolved = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let hash = blake3::hash(resolved.to_string_lossy().as_bytes());
    format!("vault-passkey-{}", &hash.to_hex()[..16])
}

/// Guard against touching the user's real Login Keychain from temporary/CI test directories.
pub fn should_use_macos_keychain(data_dir: &Path) -> bool {
    if std::env::var("MYNOTE_DISABLE_BIOMETRIC").is_ok_and(|v| v == "1") {
        return false;
    }
    if std::env::var("MYNOTE_BIOMETRIC_ALLOW_TMP").is_ok_and(|v| v == "1") {
        return true;
    }
    let s = data_dir.to_string_lossy();
    let lower = s.to_ascii_lowercase();
    let is_ephemeral = s.starts_with("/tmp/")
        || s.contains("/.tmp")
        || lower.contains("/private/var/folders/")
        || data_dir.starts_with(std::env::temp_dir())
        || std::env::var("CI").is_ok();
    !is_ephemeral
}

#[cfg(not(target_os = "macos"))]
struct UnsupportedBiometricBackend;

#[cfg(not(target_os = "macos"))]
impl BiometricBackend for UnsupportedBiometricBackend {
    fn availability(&self) -> BiometricAvailability {
        BiometricAvailability {
            available: false,
            biometry: BiometryKind::None,
            unlock_label: "Touch ID Unavailable",
            unavailable_reason: Some(
                "Touch ID / system authentication unlock is only supported on macOS".to_string(),
            ),
        }
    }

    fn is_enrolled(&self, _data_dir: &Path) -> bool {
        false
    }

    fn enroll(
        &self,
        _data_dir: &Path,
        _record: &BiometricPassKeyRecord,
    ) -> Result<(), BiometricAuthError> {
        Err(BiometricAuthError::Unavailable(
            "Touch ID unlock is only supported on macOS".to_string(),
        ))
    }

    fn unenroll(&self, _data_dir: &Path) -> Result<(), BiometricAuthError> {
        Ok(())
    }

    fn authenticate_and_load(
        &self,
        _data_dir: &Path,
        _reason: &str,
    ) -> Result<BiometricPassKeyRecord, BiometricAuthError> {
        Err(BiometricAuthError::Unavailable(
            "Touch ID unlock is only supported on macOS".to_string(),
        ))
    }
}

#[cfg(target_os = "macos")]
pub mod macos {
    use super::*;

    use std::sync::Mutex;
    use std::sync::mpsc;

    use block2::RcBlock;
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use objc2::msg_send;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::{NSError, NSString};
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    use security_framework_sys::base::{errSecAuthFailed, errSecItemNotFound, errSecSuccess};
    use security_framework_sys::item::{
        kSecAttrAccount, kSecAttrService, kSecClass, kSecClassGenericPassword, kSecReturnAttributes,
    };
    use security_framework_sys::keychain_item::SecItemCopyMatching;

    #[link(name = "LocalAuthentication", kind = "framework")]
    unsafe extern "C" {}

    const LA_POLICY_BIOMETRICS: isize = 1;
    const LA_POLICY_DEVICE_OWNER_AUTH: isize = 2;

    const LA_BIOMETRY_TOUCH_ID: isize = 1;
    const LA_BIOMETRY_FACE_ID: isize = 2;
    const LA_BIOMETRY_OPTIC_ID: isize = 4;

    const LA_ERROR_AUTH_FAILED: isize = -1;
    const LA_ERROR_USER_CANCEL: isize = -2;
    const LA_ERROR_USER_FALLBACK: isize = -3;
    const LA_ERROR_SYSTEM_CANCEL: isize = -4;
    const LA_ERROR_PASSCODE_NOT_SET: isize = -5;
    const LA_ERROR_BIOMETRY_NOT_AVAILABLE: isize = -6;
    const LA_ERROR_BIOMETRY_NOT_ENROLLED: isize = -7;
    const LA_ERROR_APP_CANCEL: isize = -9;

    const ERR_SEC_USER_CANCELED: i32 = -128;
    const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;

    #[derive(Default)]
    pub struct MacOsBiometricBackend;

    impl MacOsBiometricBackend {
        pub fn new() -> Self {
            Self
        }

        fn create_la_context() -> Option<Retained<AnyObject>> {
            let cls = AnyClass::get(c"LAContext")?;
            unsafe { msg_send![cls, new] }
        }

        fn map_la_error(code: isize, desc: String) -> BiometricAuthError {
            match code {
                LA_ERROR_USER_CANCEL
                | LA_ERROR_USER_FALLBACK
                | LA_ERROR_SYSTEM_CANCEL
                | LA_ERROR_APP_CANCEL => BiometricAuthError::Cancelled,
                LA_ERROR_PASSCODE_NOT_SET
                | LA_ERROR_BIOMETRY_NOT_AVAILABLE
                | LA_ERROR_BIOMETRY_NOT_ENROLLED => BiometricAuthError::Unavailable(desc),
                LA_ERROR_AUTH_FAILED => BiometricAuthError::AuthFailed(desc),
                _ => BiometricAuthError::AuthFailed(desc),
            }
        }
    }

    impl BiometricBackend for MacOsBiometricBackend {
        fn availability(&self) -> BiometricAvailability {
            if std::env::var("MYNOTE_DISABLE_BIOMETRIC").is_ok_and(|v| v == "1") {
                return BiometricAvailability {
                    available: false,
                    biometry: BiometryKind::None,
                    unlock_label: "Touch ID Unavailable",
                    unavailable_reason: Some("Disabled via MYNOTE_DISABLE_BIOMETRIC".to_string()),
                };
            }

            autoreleasepool(|_| {
                let Some(ctx) = Self::create_la_context() else {
                    return BiometricAvailability {
                        available: false,
                        biometry: BiometryKind::None,
                        unlock_label: "Touch ID Unavailable",
                        unavailable_reason: Some(
                            "LocalAuthentication framework not loaded".to_string(),
                        ),
                    };
                };

                // Query biometrics policy first so `biometryType` is populated per Apple docs.
                let mut bio_err: *mut NSError = std::ptr::null_mut();
                let bio_ok: Bool = unsafe {
                    msg_send![&*ctx, canEvaluatePolicy: LA_POLICY_BIOMETRICS, error: &mut bio_err]
                };
                let biometry_raw: isize = unsafe { msg_send![&*ctx, biometryType] };
                let detected_biometry = match biometry_raw {
                    LA_BIOMETRY_TOUCH_ID => BiometryKind::TouchId,
                    LA_BIOMETRY_FACE_ID => BiometryKind::FaceId,
                    LA_BIOMETRY_OPTIC_ID => BiometryKind::OpticId,
                    _ => BiometryKind::None,
                };

                let mut owner_err: *mut NSError = std::ptr::null_mut();
                let owner_ok: Bool = unsafe {
                    msg_send![
                        &*ctx,
                        canEvaluatePolicy: LA_POLICY_DEVICE_OWNER_AUTH,
                        error: &mut owner_err
                    ]
                };
                let owner_err_desc = unsafe { owner_err.as_ref() }
                    .map(|e| e.localizedDescription().to_string());
                let _: () = unsafe { msg_send![&*ctx, invalidate] };

                if owner_ok.as_bool() {
                    if bio_ok.as_bool() {
                        match detected_biometry {
                            BiometryKind::TouchId => BiometricAvailability {
                                available: true,
                                biometry: BiometryKind::TouchId,
                                unlock_label: "Touch ID",
                                unavailable_reason: None,
                            },
                            BiometryKind::FaceId | BiometryKind::OpticId => BiometricAvailability {
                                available: true,
                                biometry: detected_biometry,
                                unlock_label: "Biometrics",
                                unavailable_reason: None,
                            },
                            _ => BiometricAvailability {
                                available: true,
                                biometry: BiometryKind::OwnerAuthFallback,
                                unlock_label: "System Auth",
                                unavailable_reason: None,
                            },
                        }
                    } else {
                        BiometricAvailability {
                            available: true,
                            biometry: BiometryKind::OwnerAuthFallback,
                            unlock_label: "System Auth",
                            unavailable_reason: None,
                        }
                    }
                } else {
                    BiometricAvailability {
                        available: false,
                        biometry: BiometryKind::None,
                        unlock_label: "Touch ID Unavailable",
                        unavailable_reason: Some(
                            owner_err_desc
                                .unwrap_or_else(|| "System authentication not configured".to_string()),
                        ),
                    }
                }
            })
        }

        fn is_enrolled(&self, data_dir: &Path) -> bool {
            if !should_use_macos_keychain(data_dir) {
                return false;
            }
            let account = keychain_account_for(data_dir);
            let pairs = unsafe {
                [
                    (
                        CFString::wrap_under_get_rule(kSecClass),
                        CFString::wrap_under_get_rule(kSecClassGenericPassword).into_CFType(),
                    ),
                    (
                        CFString::wrap_under_get_rule(kSecAttrService),
                        CFString::from(KEYCHAIN_SERVICE).into_CFType(),
                    ),
                    (
                        CFString::wrap_under_get_rule(kSecAttrAccount),
                        CFString::from(account.as_str()).into_CFType(),
                    ),
                    // Query attributes only so startup probe never triggers a Keychain secret prompt.
                    (
                        CFString::wrap_under_get_rule(kSecReturnAttributes),
                        CFBoolean::true_value().into_CFType(),
                    ),
                ]
            };
            let query = CFDictionary::from_CFType_pairs(&pairs);
            let mut result: CFTypeRef = std::ptr::null();
            let status = unsafe { SecItemCopyMatching(query.as_concrete_TypeRef(), &mut result) };
            if !result.is_null() {
                let _released = unsafe { CFType::wrap_under_create_rule(result) };
            }
            status == errSecSuccess
        }

        fn enroll(
            &self,
            data_dir: &Path,
            record: &BiometricPassKeyRecord,
        ) -> Result<(), BiometricAuthError> {
            if !should_use_macos_keychain(data_dir) {
                return Err(BiometricAuthError::Unavailable(
                    "System Keychain is disabled for ephemeral or CI data directories".to_string(),
                ));
            }
            let account = keychain_account_for(data_dir);
            let encoded = record.encode();
            match set_generic_password(KEYCHAIN_SERVICE, &account, &*encoded) {
                Ok(()) => Ok(()),
                Err(err)
                    if err.code() == errSecAuthFailed
                        || err.code() == ERR_SEC_INTERACTION_NOT_ALLOWED =>
                {
                    // Self-heal if an older ad-hoc binary signature owns the existing item.
                    let _ = delete_generic_password(KEYCHAIN_SERVICE, &account);
                    set_generic_password(KEYCHAIN_SERVICE, &account, &*encoded).map_err(|e| {
                        BiometricAuthError::KeychainAccessDenied(format!(
                            "Failed writing to login Keychain (OSStatus {})",
                            e.code()
                        ))
                    })
                }
                Err(err) => Err(BiometricAuthError::KeychainAccessDenied(format!(
                    "Failed writing to login Keychain (OSStatus {})",
                    err.code()
                ))),
            }
        }

        fn unenroll(&self, data_dir: &Path) -> Result<(), BiometricAuthError> {
            if !should_use_macos_keychain(data_dir) {
                return Ok(());
            }
            let account = keychain_account_for(data_dir);
            match delete_generic_password(KEYCHAIN_SERVICE, &account) {
                Ok(()) => Ok(()),
                Err(err) if err.code() == errSecItemNotFound => Ok(()),
                Err(err) => Err(BiometricAuthError::KeychainAccessDenied(format!(
                    "Failed deleting Keychain item (OSStatus {})",
                    err.code()
                ))),
            }
        }

        fn authenticate_and_load(
            &self,
            data_dir: &Path,
            reason: &str,
        ) -> Result<BiometricPassKeyRecord, BiometricAuthError> {
            if !should_use_macos_keychain(data_dir) {
                return Err(BiometricAuthError::Unavailable(
                    "System Keychain is disabled for ephemeral or CI data directories".to_string(),
                ));
            }
            if !self.is_enrolled(data_dir) {
                return Err(BiometricAuthError::NotEnrolled);
            }

            let auth_res = autoreleasepool(|_| {
                let Some(ctx) = Self::create_la_context() else {
                    return Err(BiometricAuthError::Unavailable(
                        "LocalAuthentication framework not loaded".to_string(),
                    ));
                };

                let mut can_err: *mut NSError = std::ptr::null_mut();
                let can_eval: Bool = unsafe {
                    msg_send![
                        &*ctx,
                        canEvaluatePolicy: LA_POLICY_DEVICE_OWNER_AUTH,
                        error: &mut can_err
                    ]
                };
                if !can_eval.as_bool() {
                    let (code, desc) = unsafe { can_err.as_ref() }
                        .map(|e| (e.code(), e.localizedDescription().to_string()))
                        .unwrap_or((
                            LA_ERROR_BIOMETRY_NOT_AVAILABLE,
                            "System authentication unavailable".to_string(),
                        ));
                    let _: () = unsafe { msg_send![&*ctx, invalidate] };
                    return Err(Self::map_la_error(code, desc));
                }

                let (tx, rx) = mpsc::channel::<Result<(), BiometricAuthError>>();
                let tx_slot = Mutex::new(Some(tx));
                let reply = RcBlock::new(move |success: Bool, error: *mut NSError| {
                    let outcome = if success.as_bool() {
                        Ok(())
                    } else if let Some(err) = unsafe { error.as_ref() } {
                        Err(Self::map_la_error(
                            err.code(),
                            err.localizedDescription().to_string(),
                        ))
                    } else {
                        Err(BiometricAuthError::AuthFailed(
                            "System authentication rejected".to_string(),
                        ))
                    };
                    if let Ok(mut guard) = tx_slot.lock() {
                        if let Some(sender) = guard.take() {
                            let _ = sender.send(outcome);
                        }
                    }
                });

                let ns_reason = NSString::from_str(reason);
                let _: () = unsafe {
                    msg_send![
                        &*ctx,
                        evaluatePolicy: LA_POLICY_DEVICE_OWNER_AUTH,
                        localizedReason: &*ns_reason,
                        reply: &*reply
                    ]
                };

                let wait_res = rx.recv().unwrap_or_else(|_| {
                    Err(BiometricAuthError::AuthFailed(
                        "System authentication callback interrupted".to_string(),
                    ))
                });
                let _: () = unsafe { msg_send![&*ctx, invalidate] };
                wait_res
            });

            auth_res?;

            let account = keychain_account_for(data_dir);
            let raw = Zeroizing::new(
                get_generic_password(KEYCHAIN_SERVICE, &account).map_err(|err| {
                    if err.code() == errSecItemNotFound {
                        BiometricAuthError::NotEnrolled
                    } else if err.code() == ERR_SEC_USER_CANCELED {
                        BiometricAuthError::Cancelled
                    } else if err.code() == errSecAuthFailed
                        || err.code() == ERR_SEC_INTERACTION_NOT_ALLOWED
                    {
                        BiometricAuthError::KeychainAccessDenied(format!(
                            "Keychain access restricted (OSStatus {})",
                            err.code()
                        ))
                    } else {
                        BiometricAuthError::KeychainAccessDenied(format!(
                            "Failed reading login Keychain (OSStatus {})",
                            err.code()
                        ))
                    }
                })?,
            );
            BiometricPassKeyRecord::decode(&raw)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn biometric_pass_key_record_roundtrip_validation_and_redaction() {
        let salt = [0x12u8; 16];
        let key = Zeroizing::new([0xA5u8; 32]);
        let record = BiometricPassKeyRecord::new(salt, key.clone());

        let dbg = format!("{record:?}");
        assert!(dbg.contains("<redacted>"));
        assert!(!dbg.contains("165")); // 0xA5 must never appear in Debug output

        let encoded = record.encode();
        assert_eq!(encoded.len(), RECORD_LEN);
        assert_eq!(encoded[0], RECORD_VERSION);

        let decoded = BiometricPassKeyRecord::decode(&*encoded).unwrap();
        assert_eq!(decoded, record);

        // Wrong version / truncated / oversized buffers fail closed.
        let mut bad_ver = encoded.to_vec();
        bad_ver[0] = 2;
        assert_eq!(
            BiometricPassKeyRecord::decode(&bad_ver),
            Err(BiometricAuthError::CorruptRecord)
        );
        assert_eq!(
            BiometricPassKeyRecord::decode(&encoded[..RECORD_LEN - 1]),
            Err(BiometricAuthError::CorruptRecord)
        );
        let mut too_long = encoded.to_vec();
        too_long.push(0);
        assert_eq!(
            BiometricPassKeyRecord::decode(&too_long),
            Err(BiometricAuthError::CorruptRecord)
        );
    }

    #[test]
    fn keychain_account_and_ephemeral_guard_behave_deterministically() {
        let a1 = keychain_account_for(Path::new("/tmp/mynote-bio-a"));
        let a2 = keychain_account_for(Path::new("/tmp/mynote-bio-a"));
        let b = keychain_account_for(Path::new("/tmp/mynote-bio-b"));
        assert_eq!(a1, a2);
        assert_ne!(a1, b);
        assert!(a1.starts_with("vault-passkey-"));

        assert!(!should_use_macos_keychain(Path::new("/tmp/mynote-test")));
        assert!(!should_use_macos_keychain(&std::env::temp_dir().join("x")));
        assert!(!should_use_macos_keychain(Path::new(
            "/Users/someone/.tmp-dir/data"
        )));
        if std::env::var("CI").is_err() && std::env::var("MYNOTE_DISABLE_BIOMETRIC").is_err() {
            assert!(should_use_macos_keychain(&PathBuf::from(
                "/Users/example/.local/share/mynote"
            )));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_local_auth_availability_probe_never_prompts_or_panics() {
        let backend = macos::MacOsBiometricBackend::new();
        let avail = backend.availability();
        assert!(!avail.unlock_label.is_empty());
        assert!(!backend.is_enrolled(Path::new("/tmp/mynote-probe-never-enrolled")));
    }
}
