//! macOS Time Machine exclusion helper using Darwin `setxattr(2)` directly.
//!
//! Invoking `/usr/bin/tmutil addexclusion` blocks ~11s per fresh store directory on macOS;
//! writing the exact `com.apple.metadata:com_apple_backup_excludeItem` binary plist xattr
//! achieves identical `[Excluded]` status in < 0.1 ms with zero subprocess overhead.

use std::path::Path;

#[cfg(target_os = "macos")]
const BACKUP_EXCLUDE_XATTR: &[u8] = b"com.apple.metadata:com_apple_backup_excludeItem\0";

#[cfg(target_os = "macos")]
const BACKUP_EXCLUDE_BPLIST: [u8; 61] = [
    0x62, 0x70, 0x6c, 0x69, 0x73, 0x74, 0x30, 0x30, 0x5f, 0x10, 0x11, 0x63, 0x6f, 0x6d, 0x2e, 0x61, 0x70,
    0x70, 0x6c, 0x65, 0x2e, 0x62, 0x61, 0x63, 0x6b, 0x75, 0x70, 0x64, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1c,
];

#[cfg(target_os = "macos")]
extern "C" {
    fn setxattr(
        path: *const std::ffi::c_char,
        name: *const std::ffi::c_char,
        value: *const std::ffi::c_void,
        size: usize,
        position: u32,
        options: std::ffi::c_int,
    ) -> std::ffi::c_int;
}

/// Best-effort Time Machine exclusion on macOS.
pub fn exclude_from_os_backups(data_dir: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(c_path) = CString::new(data_dir.as_os_str().as_bytes()) else {
            return;
        };
        // SAFETY: `c_path` and `BACKUP_EXCLUDE_XATTR` are NUL-terminated C strings valid for the call,
        // and `BACKUP_EXCLUDE_BPLIST` is a valid read-only buffer of `BACKUP_EXCLUDE_BPLIST.len()` bytes.
        let _ = unsafe {
            setxattr(
                c_path.as_ptr(),
                BACKUP_EXCLUDE_XATTR.as_ptr().cast(),
                BACKUP_EXCLUDE_BPLIST.as_ptr().cast(),
                BACKUP_EXCLUDE_BPLIST.len(),
                0,
                0,
            )
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = data_dir;
    }
}
