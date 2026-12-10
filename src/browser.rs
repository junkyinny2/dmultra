//! Browser integration (IDM-style link interception).
//!
//! A small Chromium extension (Chrome/Edge, MV3) watches link clicks and
//! forwards matching URLs through the browser's **native messaging**
//! facility to this executable running as `dmultra nm`. The host drops
//! the URL into a local pending queue; a running GUI picks it up within
//! ~0.4 s and opens the Add-URL dialog (if the GUI is not running, the
//! host launches it). Everything is local: no network listener.

use anyhow::{Context, Result};
use serde_json::json;
use std::io::{Read, Write};
use std::path::PathBuf;

/// Native messaging host name (registered in the browser).
pub const NM_NAME: &str = "com.dmultra.nm";
/// Fixed extension id (derived from EXT_KEY, so it never changes).
pub const EXT_ID: &str = "pcnmkbbloiajlkefepnadpjkambhejjk";
/// Extension/manifest version. Always the package version, so an installed
/// extension can never report a version that differs from the app that wrote
/// its manifest (DECISIONS.md D-014; `browser::tests` asserts this).
const EXT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Public key pinning the extension id (manifest "key").
pub const EXT_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAr1BeFI9PhsGMTpTft1kMyZjNzrKYPNATen+DoR7rb3UGJ8HTjGg89w7hzVdWcWXyOaYlmh1xe7cZ7em7X8Uj+rEZoHHt50ElB/hy05r6D8qt40MGdrkWIL800eVkh8d93UeXKFyDqH2D+i7cYDZGItiCz8g7g0dXo04hcly1QW8TocPeF0LiRSkVKYsXmqs0F81+T+TmYyds0Cnn8EJVN9LLb3kjpMaklhd4N9tV9Q79j956/c+ZhxviXwfa6pxTWrB2Yce13OHwhnbREhMoXOXF32246asMMlv/SF42H8wpZ3bd6T6n4C02iulpucpvx4usoLX67f93gWcRRNEwVQIDAQAB";

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn extension_dir() -> PathBuf {
    exe_dir().join("browser-extension")
}

fn pending_dir() -> PathBuf {
    crate::state::state_dir().join("pending")
}

// ---------------------------------------------------------------------------
// Registry plumbing (HKCU; no admin rights needed)
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod reg {
    pub const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const KEY_SET_VALUE: u32 = 0x0002;
    const KEY_CREATE_SUB_KEY: u32 = 0x0004;
    const REG_SZ: u32 = 1;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(
            hkey: isize,
            subkey: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            access: u32,
            security: *const core::ffi::c_void,
            result: *mut isize,
            disposition: *mut u32,
        ) -> i32;
        fn RegSetValueW(
            hkey: isize,
            name: *const u16,
            typ: u32,
            data: *const u8,
            size: u32,
        ) -> i32;
        fn RegDeleteKeyW(hkey: isize, subkey: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Set an HKCU registry key's default value to a string.
    pub fn set(hive_path: &str, value: &str) -> anyhow::Result<()> {
        unsafe {
            let mut hkey = 0isize;
            let rc = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(hive_path).as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE | KEY_CREATE_SUB_KEY,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            );
            if rc != 0 {
                anyhow::bail!("RegCreateKeyExW({hive_path}) failed: {rc}");
            }
            let mut data = wide(value);
            data.pop(); // REG_SZ uses a single NUL
            let mut bytes = Vec::with_capacity(data.len() * 2 + 2);
            for u in data {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            bytes.extend_from_slice(&0u16.to_le_bytes());
            let rc = RegSetValueW(
                hkey,
                std::ptr::null(),
                REG_SZ,
                bytes.as_ptr(),
                bytes.len() as u32,
            );
            RegCloseKey(hkey);
            if rc != 0 {
                anyhow::bail!("RegSetValueW({hive_path}) failed: {rc}");
            }
        }
        Ok(())
    }

    /// Delete an HKCU registry key.
    pub fn delete(hive_path: &str) -> anyhow::Result<()> {
        unsafe {
            let rc = RegDeleteKeyW(HKEY_CURRENT_USER, wide(hive_path).as_ptr());
            if rc != 0 && rc != 2 {
                // 2 = does not exist: fine.
                anyhow::bail!("RegDeleteKeyW({hive_path}) failed: {rc}");
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod reg {
    pub fn set(_hive_path: &str, _value: &str) -> Result<()> {
        Ok(())
    }
    pub fn delete(_hive_path: &str) -> Result<()> {
        Ok(())
    }
}

const CHROMIUM_NM_REGISTRY_PATHS: [&str; 3] = [
    r"Software\Google\Chrome\NativeMessagingHosts",
    r"Software\Chromium\NativeMessagingHosts",
    r"Software\Microsoft\Edge\NativeMessagingHosts",
];

const GECKO_NM_REGISTRY_PATHS: [&str; 2] = [
    // Waterfox/Firefox on Windows read (see NativeManifests.sys.mjs in
    // omni.ja): HKCU then HKLM at "Software\Mozilla\NativeMessagingHosts\<name>"
    // with the default value = full path to the native-host manifest JSON.
    r"Software\Mozilla\NativeMessagingHosts",
    // Vendor-specific key kept for older forks; current Waterfox (Windows)
    // does not read it, but it is harmless.
    r"Software\Waterfox\NativeMessagingHosts",
];

// ---------------------------------------------------------------------------
// Extension files (Chromium MV3)
// ---------------------------------------------------------------------------

fn manifest_json() -> String {
    format!(
        r#"{{
  "manifest_version": 3,
  "key": "{EXT_KEY}",
  "name": "DM Ultra Integration",
  "version": "{}",
  "description": "Opens download links in DM Ultra",
  "permissions": ["nativeMessaging", "contextMenus", "tabs", "webRequest"],
  "host_permissions": ["<all_urls>"],
  "background": {{"service_worker": "background.js"}},
  "content_scripts": [
    {{"matches": ["<all_urls>"], "js": ["content.js"], "run_at": "document_start", "all_frames": true}}
  ],
  "browser_specific_settings": {{
    "gecko": {{"id": "{GECKO_EXT_ID}", "strict_min_version": "115.0"}}
  }}
}}
"#,
        EXT_VERSION
    )
}

const CONTENT_JS: &str = include_str!("../browser-extension/content.js");

const BACKGROUND_JS: &str = include_str!("../browser-extension/background.js");

// ---------------------------------------------------------------------------
// Packaging: .xpi (Firefox) and .crx (Chrome) ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â minimal ZIP + CRX3 writers
// ---------------------------------------------------------------------------

/// Precomputed CRX3 header (public key + RSA signature over SignedData),
/// created with the project's dev signing key.
const CRX3_HEADER: &[u8] = &[0x12, 0xac, 0x04, 0x0a, 0xa6, 0x02, 0x30, 0x82, 0x01, 0x22, 0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00, 0x03, 0x82, 0x01, 0x0f, 0x00, 0x30, 0x82, 0x01, 0x0a, 0x02, 0x82, 0x01, 0x01, 0x00, 0xaf, 0x50, 0x5e, 0x14, 0x8f, 0x4f, 0x86, 0xc1, 0x8c, 0x4e, 0x94, 0xdf, 0xb7, 0x59, 0x0c, 0xc9, 0x98, 0xcd, 0xce, 0xb2, 0x98, 0x3c, 0xd0, 0x13, 0x7a, 0x7f, 0x83, 0xa1, 0x1e, 0xeb, 0x6f, 0x75, 0x06, 0x27, 0xc1, 0xd3, 0x8c, 0x68, 0x3c, 0xf7, 0x0e, 0xe1, 0xcd, 0x57, 0x56, 0x71, 0x65, 0xf2, 0x39, 0xa6, 0x25, 0x9a, 0x1d, 0x71, 0x7b, 0xb7, 0x19, 0xed, 0xe9, 0xbb, 0x5f, 0xc5, 0x23, 0xfa, 0xb1, 0x19, 0xa0, 0x71, 0xed, 0xe7, 0x41, 0x25, 0x07, 0xf8, 0x72, 0xd3, 0x9a, 0xfa, 0x0f, 0xca, 0xad, 0xe3, 0x43, 0x06, 0x76, 0xb9, 0x16, 0x20, 0xbf, 0x34, 0xd1, 0xe5, 0x64, 0x87, 0xc7, 0x7d, 0xdd, 0x47, 0x97, 0x28, 0x5c, 0x83, 0xa8, 0x7d, 0x83, 0xfa, 0x2e, 0xdc, 0x60, 0x36, 0x46, 0x22, 0xd8, 0x82, 0xcf, 0xc8, 0x3b, 0x83, 0x47, 0x57, 0xa3, 0x4e, 0x21, 0x72, 0x5c, 0xb5, 0x41, 0x6f, 0x13, 0xa1, 0xc3, 0xde, 0x17, 0x42, 0xe2, 0x45, 0x29, 0x15, 0x29, 0x8b, 0x17, 0x9a, 0xab, 0x34, 0x17, 0xcd, 0x7e, 0x4f, 0xe4, 0xe6, 0x63, 0x27, 0x6c, 0xd0, 0x29, 0xe7, 0xf0, 0x42, 0x55, 0x37, 0xd2, 0xcb, 0x6f, 0x79, 0x23, 0xa4, 0xc6, 0xa4, 0x96, 0x17, 0x78, 0x37, 0xdb, 0x55, 0xf5, 0x0e, 0xfd, 0x8f, 0xde, 0x7a, 0xfd, 0xcf, 0x99, 0x87, 0x1b, 0xe2, 0x5f, 0x07, 0xda, 0xea, 0x9c, 0x53, 0x5a, 0xb0, 0x76, 0x61, 0xc7, 0xb5, 0xdc, 0xe1, 0xf0, 0x86, 0x76, 0xd1, 0x12, 0x13, 0x28, 0x5c, 0xe5, 0xc5, 0xdf, 0x6d, 0xb8, 0xe9, 0xab, 0x0c, 0x32, 0x5b, 0xff, 0x48, 0x5e, 0x36, 0x1f, 0xcc, 0x29, 0x67, 0x76, 0xdd, 0xe9, 0x3e, 0xa7, 0xe0, 0x2d, 0x36, 0x8a, 0xe9, 0x69, 0xb9, 0xca, 0x6f, 0xc7, 0x8b, 0xac, 0xa0, 0xb5, 0xfa, 0xed, 0xff, 0x77, 0x81, 0x67, 0x11, 0x44, 0xd1, 0x30, 0x55, 0x02, 0x03, 0x01, 0x00, 0x01, 0x12, 0x80, 0x02, 0x03, 0x6e, 0xee, 0x1b, 0x34, 0xcc, 0xd6, 0x80, 0x45, 0xfe, 0xe2, 0x55, 0x3b, 0x26, 0xb2, 0xa3, 0x59, 0xf3, 0xe5, 0xf9, 0xa9, 0x72, 0xf1, 0x7d, 0xaa, 0xe6, 0xc0, 0xea, 0xed, 0xe8, 0x2f, 0x05, 0x52, 0xfa, 0x46, 0x32, 0xc2, 0xe4, 0x3c, 0xcf, 0xb4, 0x2a, 0xf6, 0xca, 0x7c, 0xd3, 0x59, 0x2b, 0x85, 0x69, 0xaa, 0x4b, 0x42, 0xcf, 0x5a, 0xc9, 0x1a, 0x55, 0xbc, 0x1b, 0x58, 0xf1, 0x34, 0x63, 0x4e, 0x58, 0x24, 0xac, 0x05, 0xcc, 0xcd, 0x8b, 0xd0, 0xbd, 0xe4, 0x9c, 0x2c, 0xdf, 0x8f, 0xbc, 0x74, 0xcc, 0x51, 0x32, 0x96, 0x8e, 0x8b, 0x62, 0xcd, 0xe4, 0x2e, 0x26, 0xff, 0x13, 0xf3, 0xb6, 0x45, 0x1c, 0x84, 0x82, 0x3c, 0xac, 0x79, 0xf6, 0xd8, 0x0c, 0x16, 0x7a, 0xa9, 0xa7, 0xe8, 0x98, 0x2f, 0x45, 0xbe, 0xb0, 0x29, 0x3d, 0x02, 0xda, 0xe3, 0x36, 0xe4, 0xc9, 0x70, 0x2d, 0x31, 0x1c, 0x3b, 0x16, 0x83, 0x95, 0x46, 0xe6, 0x4d, 0x36, 0xa8, 0x8a, 0xf9, 0xb1, 0x15, 0xd6, 0xc7, 0xe7, 0x88, 0x26, 0x31, 0xe1, 0xf5, 0xc4, 0x52, 0x2f, 0xe9, 0xec, 0x91, 0x7c, 0x48, 0xc2, 0x71, 0x95, 0x51, 0x21, 0x21, 0x03, 0x69, 0xcc, 0xdf, 0x9f, 0xfe, 0xe7, 0x7f, 0xf1, 0xe5, 0x82, 0x0b, 0xa8, 0xce, 0x0e, 0x8b, 0x20, 0xf9, 0xef, 0xd4, 0x2f, 0x69, 0x3d, 0x7f, 0xc3, 0x29, 0x4a, 0x3f, 0x2c, 0xb1, 0x2a, 0x86, 0xfb, 0x05, 0x91, 0xc6, 0xfd, 0x5a, 0x24, 0x82, 0x7d, 0x54, 0x19, 0x9a, 0xf8, 0x9d, 0xcc, 0xb9, 0x32, 0x41, 0x49, 0x3f, 0x18, 0x49, 0xb4, 0x98, 0xaa, 0xc5, 0xb5, 0x93, 0xea, 0x2d, 0x28, 0xfa, 0xab, 0xdf, 0xe4, 0x62, 0x6e, 0x22, 0x6c, 0xb1, 0xae, 0x31, 0xbf, 0x84, 0x44, 0xa0, 0xd5, 0x3a, 0x2b, 0x24, 0xdf, 0xda, 0xff, 0x3a, 0x32, 0xf2, 0x22, 0xac, 0x71, 0x4a, 0x29, 0x82, 0xf1, 0x04, 0x14, 0x10, 0x00, 0x00, 0x00, 0xf2, 0xdc, 0xa1, 0x1b, 0xe8, 0x09, 0xba, 0x45, 0x4f, 0xd0, 0x3f, 0x9a, 0x0c, 0x17, 0x49, 0x9a];

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Minimal ZIP writer (stored entries) ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â enough for .xpi/.crx payloads.
struct ZipBuilder {
    out: Vec<u8>,
    dir: Vec<u8>,
    count: u16,
}

impl ZipBuilder {
    fn new() -> Self {
        Self { out: Vec::new(), dir: Vec::new(), count: 0 }
    }
    fn add(&mut self, name: &str, data: &[u8]) {
        let crc = crc32(data);
        let offset = self.out.len() as u32;
        let name_b = name.as_bytes();
        // local file header
        self.out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        self.out.extend_from_slice(&[20, 0, 0, 0, 0, 0]); // version, flags, method=stored
        self.out.extend_from_slice(&[0, 0, 0, 0]); // time, date
        self.out.extend_from_slice(&crc.to_le_bytes());
        self.out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out.extend_from_slice(name_b);
        self.out.extend_from_slice(data);
        // central directory entry
        self.dir.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        self.dir.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0]); // made-by, needed, flags, method=stored
        self.dir.extend_from_slice(&[0, 0, 0, 0]);
        self.dir.extend_from_slice(&crc.to_le_bytes());
        self.dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.dir.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        self.dir.extend_from_slice(&[0u8; 12]); // extra/comment/disk/attrs
        self.dir.extend_from_slice(&offset.to_le_bytes());
        self.dir.extend_from_slice(name_b);
        self.count += 1;
    }
    fn finish(mut self) -> Vec<u8> {
        let dir_offset = self.out.len() as u32;
        let dir_size = self.dir.len() as u32;
        self.out.extend_from_slice(&self.dir);
        // end of central directory
        self.out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        self.out.extend_from_slice(&[0u8; 4]); // disk numbers
        self.out.extend_from_slice(&self.count.to_le_bytes());
        self.out.extend_from_slice(&self.count.to_le_bytes());
        self.out.extend_from_slice(&dir_size.to_le_bytes());
        self.out.extend_from_slice(&dir_offset.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out
    }
}

/// Firefox MV2 variant of the manifest (background scripts instead of a
/// service worker; `browser_specific_settings` carries the add-on id).
fn manifest_firefox_json() -> String {
    format!(
        r#"{{
  "manifest_version": 2,
  "name": "DM Ultra Integration",
  "version": "{}",
  "description": "Opens download links in DM Ultra",
  "permissions": ["nativeMessaging", "contextMenus", "tabs", "webRequest", "<all_urls>"],
  "background": {{"scripts": ["background.js"]}},
  "content_scripts": [
    {{"matches": ["<all_urls>"], "js": ["content.js"], "run_at": "document_start", "all_frames": true}}
  ],
  "browser_specific_settings": {{
    "gecko": {{"id": "{GECKO_EXT_ID}", "strict_min_version": "115.0"}}
  }}
}}
"#,
        EXT_VERSION
    )
}

/// The Firefox package (.xpi) payload: the MV2 manifest plus both scripts.
fn firefox_xpi_bytes() -> Vec<u8> {
    let mut zip = ZipBuilder::new();
    zip.add("manifest.json", manifest_firefox_json().as_bytes());
    zip.add("content.js", CONTENT_JS.as_bytes());
    zip.add("background.js", BACKGROUND_JS.as_bytes());
    zip.finish()
}

/// Build the Firefox package (.xpi) next to the extension folder.
fn build_xpi(dir: &std::path::Path) -> Result<std::path::PathBuf> {
    let path = dir.parent().unwrap_or(dir).join("dmultra-firefox.xpi");
    std::fs::write(&path, firefox_xpi_bytes()).context("write .xpi")?;
    Ok(path)
}

/// Profile directories declared in a Firefox-family `profiles.ini`.
///
/// Only `[Profile*]` sections are considered; `Path=` is relative to the
/// profiles.ini directory unless `IsRelative=0`. The parse is deliberately
/// tolerant: unknown sections and keys are skipped.
fn gecko_profile_paths(root: &std::path::Path, ini: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut in_profile = false;
    let mut relative = true;
    let mut path: Option<String> = None;
    let mut flush = |in_profile: bool,
                     relative: bool,
                     path: &mut Option<String>,
                     paths: &mut Vec<PathBuf>| {
        if !in_profile {
            return;
        }
        if let Some(p) = path.take() {
            let joined = if relative {
                root.join(&p)
            } else {
                PathBuf::from(p)
            };
            if joined.is_dir() {
                paths.push(joined);
            }
        }
    };
    for line in ini.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            flush(in_profile, relative, &mut path, &mut paths);
            in_profile = name.starts_with("Profile");
            relative = true;
            continue;
        }
        if !in_profile {
            continue;
        }
        if let Some(v) = line.strip_prefix("Path=") {
            let v = v.trim();
            // An empty `Path=` resolves to the root itself; skip it.
            if !v.is_empty() {
                path = Some(v.to_string());
            }
        } else if let Some(v) = line.strip_prefix("IsRelative=") {
            relative = v.trim() == "1";
        }
    }
    flush(in_profile, relative, &mut path, &mut paths);
    paths
}

/// Refresh one installed Firefox/Waterfox `.xpi` copy when it differs from the
/// package this binary embeds. Returns whether anything changed. The browser
/// picks the new copy up at its next start.
fn refresh_gecko_extension_copy(target: &std::path::Path, body: &[u8]) -> bool {
    if !target.exists() {
        return false;
    }
    let same = std::fs::read(target)
        .map(|current| current == body)
        .unwrap_or(false);
    if same {
        return false;
    }
    match std::fs::write(target, body) {
        Ok(()) => {
            crate::logfile::log(
                "EXT",
                &format!(
                    "refreshed stale installed Firefox extension copy at {} (restart the browser to run it)",
                    target.display()
                ),
            );
            true
        }
        Err(error) => {
            crate::logfile::log(
                "EXT",
                &format!("could not update {} : {error}", target.display()),
            );
            false
        }
    }
}

/// Build the Chrome package (.crx, CRX3) next to the extension folder.
fn build_crx(dir: &std::path::Path) -> Result<std::path::PathBuf> {
    let mut zip = ZipBuilder::new();
    zip.add("manifest.json", manifest_json().as_bytes());
    zip.add("content.js", CONTENT_JS.as_bytes());
    zip.add("background.js", BACKGROUND_JS.as_bytes());
    let archive = zip.finish();
    let mut crx = Vec::with_capacity(12 + CRX3_HEADER.len() + archive.len());
    crx.extend_from_slice(b"Cr24");
    crx.extend_from_slice(&3u32.to_le_bytes());
    crx.extend_from_slice(&(CRX3_HEADER.len() as u32).to_le_bytes());
    crx.extend_from_slice(CRX3_HEADER);
    crx.extend_from_slice(&archive);
    let path = dir.parent().unwrap_or(dir).join("dmultra-chrome.crx");
    std::fs::write(&path, crx).context("write .crx")?;
    Ok(path)
}

/// Build the Chrome unpacked-install package (.zip) next to the extension folder.
fn build_zip(dir: &std::path::Path) -> Result<std::path::PathBuf> {
    let mut zip = ZipBuilder::new();
    zip.add("manifest.json", manifest_json().as_bytes());
    zip.add("content.js", CONTENT_JS.as_bytes());
    zip.add("background.js", BACKGROUND_JS.as_bytes());
    let path = dir.parent().unwrap_or(dir).join("dmultra-chrome.zip");
    std::fs::write(&path, zip.finish()).context("write .zip")?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// Install / uninstall
// ---------------------------------------------------------------------------

fn resolve_host_binary() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("resolve current exe")?;
    // Prefer the dedicated native messaging host binary when it is
    // deployed next to the main exe (console subsystem -> the browser
    // launches it directly, no cmd.exe wrapper).
    let nmh = exe_dir().join("dmultra-nmh.exe");
    Ok(if nmh.exists() { nmh } else { exe })
}

fn chromium_native_manifest_json(host_binary: &std::path::Path) -> String {
    format!(
        r#"{{
  "name": "{NM_NAME}",
  "description": "DM Ultra browser integration",
  "path": {json_path},
  "type": "stdio",
  "allowed_origins": ["chrome-extension://{EXT_ID}/"]
}}
"#,
        json_path = serde_json::to_string(&host_binary.display().to_string()).unwrap_or_default(),
    )
}

/// Firefox/Waterfox native messaging manifest.
///
/// Gecko validates `NativeManifest` strictly against `native_manifest.json`
/// (`Schemas.normalize`) and rejects `"allowed_origins"` as an unexpected
/// property, so Firefox/Waterfox must point to a manifest carrying only
/// `"allowed_extensions"`.
fn gecko_native_manifest_json(host_binary: &std::path::Path) -> String {
    format!(
        r#"{{
  "name": "{NM_NAME}",
  "description": "DM Ultra browser integration",
  "path": {json_path},
  "type": "stdio",
  "allowed_extensions": ["{GECKO_EXT_ID}"]
}}
"#,
        json_path = serde_json::to_string(&host_binary.display().to_string()).unwrap_or_default(),
    )
}

fn write_if_changed(path: &std::path::Path, content: &str) -> Result<bool> {
    let same = std::fs::read(path)
        .map(|current| current == content.as_bytes())
        .unwrap_or(false);
    if same {
        return Ok(false);
    }
    std::fs::write(path, content.as_bytes())
        .with_context(|| format!("write {}", path.display()))?;
    Ok(true)
}

fn sync_native_manifests(host_binary: &std::path::Path) -> Result<()> {
    let native = crate::state::state_dir().join("native");
    std::fs::create_dir_all(&native).context("create native dir")?;
    let chromium_path = native.join(format!("{NM_NAME}.json"));
    let gecko_path = native.join(format!("{NM_NAME}.firefox.json"));
    write_if_changed(&chromium_path, &chromium_native_manifest_json(host_binary))?;
    write_if_changed(&gecko_path, &gecko_native_manifest_json(host_binary))?;

    for base in CHROMIUM_NM_REGISTRY_PATHS {
        reg::set(&format!(r"{base}\{NM_NAME}"), &chromium_path.display().to_string())
            .with_context(|| format!("register {base}"))?;
    }
    for base in GECKO_NM_REGISTRY_PATHS {
        reg::set(&format!(r"{base}\{NM_NAME}"), &gecko_path.display().to_string())
            .with_context(|| format!("register {base}"))?;
    }
    Ok(())
}

/// Install the native messaging host + extension files. Returns the
/// extension directory (for the user to load in the browser).
pub fn install() -> Result<PathBuf> {
    let host_binary = resolve_host_binary()?;
    let dir = extension_dir();
    std::fs::create_dir_all(&dir).context("create extension dir")?;

    std::fs::write(dir.join("manifest.json"), manifest_json())
        .context("write extension manifest")?;
    std::fs::write(dir.join("content.js"), CONTENT_JS)
        .context("write content script")?;
    std::fs::write(dir.join("background.js"), BACKGROUND_JS)
        .context("write background script")?;

    // Separate native messaging host manifests for Chromium and Gecko.
    let native = crate::state::state_dir().join("native");
    sync_native_manifests(&host_binary)?;
    // The browser launches the host inside an AppContainer sandbox, so
    // the host can only write to locations granting ALL APPLICATION
    // PACKAGES access. Grant that on the pending queue (and the native
    // manifest folder so the trace log works).
    {
        use std::os::windows::process::CommandExt;
        let grant = |path: &str| {
            let _ = std::process::Command::new("icacls.exe")
                .arg(path)
                .args(["/grant", "*S-1-15-2-1:(OI)(CI)F"])
                .creation_flags(0x0800_0000)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        };
        let pending = crate::state::state_dir().join("pending");
        let _ = std::fs::create_dir_all(&pending);
        grant(&pending.display().to_string());
        grant(&native.display().to_string());
    }
    let _ = build_xpi(&dir)?;
    let _ = build_crx(&dir)?;
    let _ = build_zip(&dir)?;
    sync_installed_extension_copies();
    Ok(dir)
}

// ---------------------------------------------------------------------------
// Stale installed copies of the unpacked extension
// ---------------------------------------------------------------------------

/// Browser user-data folders that may hold a loaded copy of the extension.
///
/// Chrome derives an unpacked extension's id from the `key` in its manifest, not
/// from the folder, so a copy loaded once from (for example)
/// `Downloads\browser-extension` keeps the same id forever and stays accepted by
/// the native messaging host - while running whatever scripts it was loaded with.
/// That is how the browser integration silently stops intercepting clicks after a
/// DM Ultra update: the browser runs an older copy than the one this binary
/// embeds. `sync_installed_extension_copies` refreshes those copies.
const BROWSER_DATA_DIRS: [&str; 6] = [
    r"Google\Chrome\User Data",
    r"Google\Chrome Beta\User Data",
    r"Google\Chrome SxS\User Data",
    r"Microsoft\Edge\User Data",
    r"BraveSoftware\Brave-Browser\User Data",
    r"Chromium\User Data",
];

/// Firefox-family `%APPDATA%` folders. Each holds a `profiles.ini` that names
/// the profile directories, and each profile keeps the installed extension as a
/// single `extensions\<id>.xpi` copy - the Firefox equivalent of Chrome's loaded
/// unpacked folder, and equally stale after a DM Ultra update unless it is
/// refreshed too. Waterfox reads its own `Waterfox` tree, not Mozilla's.
const GECKO_DATA_DIRS: [&str; 2] = [
    r"Mozilla\Firefox",
    r"Waterfox",
];

/// The add-on id Firefox/Waterfox know the extension by (the gecko
/// `browser_specific_settings.id`).
const GECKO_EXT_ID: &str = "dmultra@dmultra.local";

/// Is this folder a copy of the DM Ultra unpacked extension?
fn is_browser_extension_dir(path: &std::path::Path) -> bool {
    path.file_name()
        .map(|name| name == std::ffi::OsStr::new("browser-extension"))
        .unwrap_or(false)
}

/// Installed extension folders recorded in one browser profile database.
///
/// Chrome and Edge keep extension settings in `Secure Preferences` (and older
/// versions in `Preferences`); both are plain JSON with
/// `extensions.settings.<id>.path`.
fn extension_paths_in(db: &std::path::Path) -> Vec<PathBuf> {
    let Ok(raw) = std::fs::read(db) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    let Some(settings) = value
        .get("extensions")
        .and_then(|extensions| extensions.get("settings"))
        .and_then(|settings| settings.as_object())
    else {
        return paths;
    };
    for entry in settings.values() {
        let Some(path) = entry.get("path").and_then(|path| path.as_str()) else {
            continue;
        };
        let path = PathBuf::from(path);
        if is_browser_extension_dir(&path) && path.is_dir() {
            paths.push(path);
        }
    }
    paths
}

/// Rewrite the three extension files in `dir` when they differ from the copies
/// embedded in this binary. Returns whether anything changed.
fn refresh_extension_copy(dir: &std::path::Path) -> bool {
    let files = [
        ("manifest.json", manifest_json()),
        ("content.js", CONTENT_JS.to_string()),
        ("background.js", BACKGROUND_JS.to_string()),
    ];
    let mut changed = false;
    for (name, body) in files {
        let target = dir.join(name);
        let same = std::fs::read(&target)
            .map(|current| current == body.as_bytes())
            .unwrap_or(false);
        if same {
            continue;
        }
        match std::fs::write(&target, body.as_bytes()) {
            Ok(()) => changed = true,
            Err(error) => crate::logfile::log(
                "EXT",
                &format!("could not update {name} at {}: {error}", dir.display()),
            ),
        }
    }
    changed
}

/// Refresh every loaded copy of the unpacked extension found in a browser
/// profile, so an update cannot leave the browser on an older script. Returns
/// how many copies were rewritten. Cheap no-op when the integration was never
/// installed (it is gated on the native messaging host manifest).
pub fn sync_installed_extension_copies() -> usize {
    let native_manifest = crate::state::state_dir()
        .join("native")
        .join(format!("{NM_NAME}.json"));
    if !native_manifest.exists() {
        return 0;
    }
    if let Ok(host_binary) = resolve_host_binary() {
        let _ = sync_native_manifests(&host_binary);
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return 0;
    };
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut updated = 0;
    for relative in BROWSER_DATA_DIRS {
        let root = PathBuf::from(&local).join(relative);
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let profile = entry.path();
            // `Default`, `Profile 1`, `Guest Profile`, ...
            if !profile.is_dir() {
                continue;
            }
            for db in ["Secure Preferences", "Preferences"] {
                for path in extension_paths_in(&profile.join(db)) {
                    if !seen.insert(path.clone()) {
                        continue;
                    }
                    if refresh_extension_copy(&path) {
                        updated += 1;
                        crate::logfile::log(
                            "EXT",
                            &format!(
                                "refreshed stale installed extension copy at {}",
                                path.display()
                            ),
                        );
                    }
                }
            }
        }
    }
    // Firefox-family browsers install the extension as one `.xpi` copy inside
    // the profile. Refresh those copies too, so Waterfox/Firefox never run
    // older scripts than the Chrome copies do (the same staleness the
    // Chromium scan above fixes, via `profiles.ini` + `extensions\*.xpi`).
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let xpi = firefox_xpi_bytes();
        for relative in GECKO_DATA_DIRS {
            let root = PathBuf::from(&appdata).join(relative);
            let Ok(ini) = std::fs::read_to_string(root.join("profiles.ini")) else {
                continue;
            };
            for profile in gecko_profile_paths(&root, &ini) {
                let target = profile
                    .join("extensions")
                    .join(format!("{GECKO_EXT_ID}.xpi"));
                if refresh_gecko_extension_copy(&target, &xpi) {
                    updated += 1;
                }
            }
        }
    }
    updated
}

/// Remove the native messaging registration and the extension files.
pub fn uninstall() -> Result<()> {
    for base in CHROMIUM_NM_REGISTRY_PATHS {
        let _ = reg::delete(&format!(r"{base}\{NM_NAME}"));
    }
    for base in GECKO_NM_REGISTRY_PATHS {
        let _ = reg::delete(&format!(r"{base}\{NM_NAME}"));
    }
    let _ = std::fs::remove_dir_all(extension_dir());
    let native = crate::state::state_dir().join("native");
    let _ = std::fs::remove_file(native.join(format!("{NM_NAME}.json")));
    let _ = std::fs::remove_file(native.join(format!("{NM_NAME}.firefox.json")));
    Ok(())
}

// ---------------------------------------------------------------------------
// Pending URL queue (host -> GUI)
// ---------------------------------------------------------------------------

/// Queue files are named `<unix_nanos>.json`. Other JSON files in the
/// pending directory (e.g. overlay control messages) are not downloads.
fn is_pending_queue_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit())
}

/// Write the video-overlay control message for the running GUI. Uses
/// write-then-rename so a poll can never observe a half-written payload.
fn write_overlay_file(msg: &serde_json::Value, action: &str) {
    let dir = pending_dir();
    let _ = std::fs::create_dir_all(&dir);
    let target = dir.join("overlay.json");
    let tmp = dir.join("overlay.tmp");
    let body = serde_json::to_string(msg).unwrap_or_default();
    let _ = std::fs::write(&tmp, body.as_bytes());
    if std::fs::rename(&tmp, &target).is_err() {
        // Fallback for filesystems that refuse the replace.
        let _ = std::fs::write(&target, body.as_bytes());
    }
    trace(&format!("host: overlay written ({action})"));
}

/// A queued browser request is only worth acting on while a GUI is around to
/// consume it. The GUI polls this queue every 250 ms, so anything older than
/// this was captured while DM Ultra was closed (or stalled) and must be
/// discarded instead of being downloaded en masse when the app starts.
const PENDING_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// A browser capture ready for the GUI: one or many URLs, the page that
/// referred them, and an optional file name suggested by the video overlay
/// panel (so a stream named `index.m3u8` is saved as `<title> (1080p).ts`).
pub struct BrowserCapture {
    pub urls: Vec<String>,
    pub referer: String,
    pub filename: Option<String>,
}

/// Parse one pending-queue JSON payload into a capture. Returns `None` for
/// control messages and payloads with no usable URL.
fn capture_from_payload(v: &serde_json::Value) -> Option<BrowserCapture> {
    let referer = v
        .get("referer")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let filename = v
        .get("filename")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    // Batch message: {"urls": [...]}
    if let Some(list) = v.get("urls").and_then(|x| x.as_array()) {
        let urls: Vec<String> = list
            .iter()
            .filter_map(|u| u.as_str())
            .filter(|u| !u.is_empty())
            .map(str::to_string)
            .collect();
        if !urls.is_empty() {
            return Some(BrowserCapture {
                urls,
                referer,
                filename,
            });
        }
    }
    let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("");
    if url.is_empty() {
        return None;
    }
    Some(BrowserCapture {
        urls: vec![url.to_string()],
        referer,
        filename,
    })
}

/// Pull the oldest pending browser message.
pub fn take_pending() -> Result<Option<BrowserCapture>> {
    let dir = pending_dir();
    if !dir.exists() {
        return Ok(None);
    }
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .with_context(|| format!("read browser pending directory {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("enumerate browser pending directory {}", dir.display()))?
        .into_iter()
        .filter(|e| is_pending_queue_name(&e.file_name().to_string_lossy()))
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        // Drop links captured while DM Ultra was not running. Without this
        // the whole backlog was downloaded in one burst on the next launch.
        let age = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok());
        if let Some(age) = age {
            if age > PENDING_MAX_AGE {
                let _ = std::fs::remove_file(&path);
                crate::logfile::log(
                    "BROWSER",
                    &format!(
                        "discarded stale browser request ({:.0}s old): {}",
                        age.as_secs_f32(),
                        path.display()
                    ),
                );
                continue;
            }
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("read browser request {}", path.display()))?;
        let v = match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(value) => value,
            Err(error) => {
                std::fs::remove_file(&path)
                    .with_context(|| format!("remove invalid browser request {}", path.display()))?;
                crate::logfile::log("BROWSER", &format!("discarded invalid request: {error}"));
                continue;
            }
        };
        // Control messages (e.g. video overlay) are handled separately and
        // must never enter the download queue.
        if v.get("action").is_some() {
            continue;
        }
        std::fs::remove_file(&path)
            .with_context(|| format!("consume browser request {}", path.display()))?;
        if let Some(capture) = capture_from_payload(&v) {
            return Ok(Some(capture));
        }
    }
    Ok(None)
}

#[cfg(windows)]
fn gui_running() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(callback: extern "system" fn(isize, isize) -> i32, context: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, text: *mut u16, max_count: i32) -> i32;
    }

    extern "system" fn find_main_window(hwnd: isize, context: isize) -> i32 {
        let mut title = [0u16; 256];
        let length = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
        if length > 0 {
            let title = String::from_utf16_lossy(&title[..length as usize]);
            if title == "DM Ultra" || title.starts_with("DM Ultra v") {
                unsafe {
                    *(context as *mut bool) = true;
                }
                return 0;
            }
        }
        1
    }

    let mut found = false;
    unsafe {
        EnumWindows(find_main_window, &mut found as *mut bool as isize);
    }
    found
}

#[cfg(not(windows))]
fn gui_running() -> bool {
    false
}

fn ensure_gui_running() {
    if gui_running() {
        return;
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("dmultra.exe"));
    #[cfg(windows)]
    let spawn = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(exe)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()
    };
    #[cfg(not(windows))]
    let spawn = std::process::Command::new(exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let _ = spawn;
}

// ---------------------------------------------------------------------------
// Native messaging host (`dmultra nm`)
// ---------------------------------------------------------------------------

/// Write a best-effort trace line (native messaging host debugging). The
/// host runs inside the browser's AppContainer sandbox, so it tries
/// several locations and gives up silently.
fn trace(msg: &str) {
    let line = format!("{msg}\r\n");
    for dir in [
        crate::state::state_dir().join("pending"),
        std::env::temp_dir(),
        exe_dir(),
    ] {
        if std::fs::write(dir.join("nm-trace.log"), &line).is_ok() {
            return;
        }
    }
}

/// Length-prefixed JSON over stdio, per the native messaging spec.
/// Runs until the browser closes the pipe.
pub fn host_loop() -> Result<()> {
    trace("host: started");
    let stdin = std::io::stdin();
    let mut stdin = stdin.lock();
    loop {
        let mut len_buf = [0u8; 4];
        if stdin.read_exact(&mut len_buf).is_err() {
            trace("host: stdin closed");
            break; // pipe closed -> exit quietly
        }
        let len = u32::from_le_bytes(len_buf) as usize;
        if len == 0 || len > 1_000_000 {
            trace("host: bad length");
            break;
        }
        let mut buf = vec![0u8; len];
        if stdin.read_exact(&mut buf).is_err() {
            break;
        }
        let msg: serde_json::Value = serde_json::from_slice(&buf).unwrap_or_default();
        // Video overlay messages: write to the dedicated overlay file that
        // the GUI watches. Never create the overlay window in the native
        // messaging host process - it is short-lived and sandboxed, and the
        // window would outlive its data (the "flashing button" bug).
        let action = msg.get("action").and_then(|v| v.as_str()).unwrap_or("");
        // Liveness probe: the extension asks whether the DM Ultra GUI is
        // running so it can decide whether to take a download over or leave the
        // click alone and let the browser download the file normally. Reply with
        // the GUI state and nothing else - no pending file, no auto-launch.
        if action == "probe" {
            let reply = format!("{{\"ok\":true,\"guiRunning\":{}}}", gui_running());
            let _ = std::io::stdout().write_all(&(reply.len() as u32).to_le_bytes());
            let _ = std::io::stdout().write_all(reply.as_bytes());
            let _ = std::io::stdout().flush();
            trace("host: probe reply sent");
            continue;
        }
        if action == "videoOverlay" || action == "videoOverlayHide" {
            write_overlay_file(&msg, action);
            let reply = br#"{"ok":true}"#;
            let _ = std::io::stdout().write_all(&(reply.len() as u32).to_le_bytes());
            let _ = std::io::stdout().write_all(reply);
            let _ = std::io::stdout().flush();
            trace("host: overlay reply sent");
            continue;
        }
        let urls: Vec<String> = if let Some(list) = msg.get("urls").and_then(|v| v.as_array()) {
            list.iter()
                .filter_map(|u| u.as_str())
                .filter(|u| !u.is_empty())
                .map(str::to_string)
                .collect()
        } else {
            let url = msg
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if url.is_empty() {
                Vec::new()
            } else {
                vec![url]
            }
        };
        let referer = msg
            .get("referer")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        trace(&format!("host: got {} url(s)", urls.len()));
        if !urls.is_empty() {
            let dir = pending_dir();
            if let Err(e) = std::fs::create_dir_all(&dir) {
                trace(&format!("host: create pending dir failed: {e}"));
            }
            let stamp = crate::state::unix_now() * 1_000_000_000
                + u64::try_from(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.subsec_nanos())
                        .unwrap_or(0),
                )
                .unwrap_or(0);
            let payload = if urls.len() == 1 {
                json!({"url": urls[0], "referer": referer}).to_string()
            } else {
                json!({"urls": urls, "referer": referer}).to_string()
            };
            match std::fs::write(dir.join(format!("{stamp}.json")), payload) {
                Ok(()) => trace("host: pending written"),
                Err(e) => trace(&format!("host: pending write failed: {e}")),
            }
            ensure_gui_running();
        }
        let reply = br#"{"ok":true}"#;
        let _ = std::io::stdout().write_all(&(reply.len() as u32).to_le_bytes());
        let _ = std::io::stdout().write_all(reply);
        let _ = std::io::stdout().flush();
        trace("host: replied");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Wake a minimized window when a browser file arrives
// ---------------------------------------------------------------------------

/// True when at least one queued download request is waiting.
fn has_pending_download() -> bool {
    let Ok(entries) = std::fs::read_dir(pending_dir()) else {
        return false;
    };
    entries.flatten().any(|entry| {
        is_pending_queue_name(&entry.file_name().to_string_lossy())
    })
}

/// eframe 0.27 deliberately skips scheduled repaints for a minimized window
/// (`run.rs`: `if is_minimized { false }`), so the pending queue was only
/// read after the user restored the main window. A browser click while
/// minimized therefore looked like it did nothing.
///
/// This watcher posts a synthetic `WM_SIZE` to the main window. winit turns
/// every `WM_SIZE` into `WindowEvent::Resized`, and eframe treats a resize as
/// an *immediate* repaint (`EventResult::RepaintNow`), which runs one frame
/// even while minimized. That frame reads the queue, starts the download and
/// opens its progress window; the main window stays minimized and is never
/// resized for real.
#[cfg(windows)]
pub fn spawn_pending_waker() {
    let _ = std::thread::Builder::new()
        .name("pending-waker".into())
        .spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if !has_pending_download() {
                continue;
            }
            let Some(hwnd) = wakeup::main_window() else {
                continue;
            };
            if wakeup::needs_wake(hwnd) {
                wakeup::post_resize(hwnd);
            }
        });
}

#[cfg(not(windows))]
pub fn spawn_pending_waker() {}

/// Keep the GUI able to paint while the main window is minimized or hidden.
///
/// Immediate viewports (the progress window, dialogs) are rendered as part
/// of the *parent* window's frame; eframe skips frame scheduling for
/// minimized windows, so a progress window opened from the tray would show
/// its first frame (0%) and then freeze even though the download keeps
/// running. While `busy` is set, post a synthetic `WM_SIZE` so winit keeps
/// producing frames. See [`wakeup::post_resize`].
///
/// The same thread also implements "minimize to tray only": Windows reports
/// a minimize as a zero-sized resize, and eframe drops those, so the app
/// never gets a frame to notice the iconified state. While `watch_minimize`
/// is set (tray-only mode with the window still shown) it wakes the app so
/// the frame can un-minimize and hide the window.
///
/// Finally, a hidden window is not minimized, but Windows still delivers no
/// paint there, so eframe's scheduled repaints never run. A slow pulse keeps
/// such a window alive for the scheduler, the clipboard monitor, a tray click
/// and a second-instance show request.
///
/// The waker is **self-clocking**: it posts the next synthetic wake only after
/// `frame_seq` has advanced (the GUI finished the frame the previous wake
/// asked for), with a 2-second fallback. Posting at a fixed 100 ms rate while
/// a frame costs ~200 ms grows the Win32 queue without bound; every queued
/// input message - mouse move/click and even `WM_CLOSE` - is then starved for
/// minutes and the progress popout looks frozen. Keeping at most one wake in
/// flight bounds the queue while still driving frames at the paint rate.
#[cfg(windows)]
pub fn spawn_busy_waker(
    busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    watch_minimize: std::sync::Arc<std::sync::atomic::AtomicBool>,
    frame_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
) {
    use std::sync::atomic::Ordering;
    let _ = std::thread::Builder::new()
        .name("busy-waker".into())
        .spawn(move || {
            let mut last_wake = std::time::Instant::now();
            // Sequence value observed when the in-flight wake was posted.
            let mut awaiting_seq: Option<u64> = None;

            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));

                let Some(hwnd) = wakeup::main_window() else {
                    continue;
                };
                let busy_now = busy.load(Ordering::Relaxed);
                let watch = watch_minimize.load(Ordering::Relaxed);
                let current_seq = frame_seq.load(Ordering::Relaxed);

                // Self-clocking: at most one synthetic wake is in flight. If
                // the previous frame has not finished yet we never post more
                // work, so the Win32 queue can never be flooded with resizes
                // that starve mouse input and `WM_CLOSE` (the "frozen popout"
                // bug). The 2 s fallback covers a window that genuinely does
                // not paint (eframe skips frames for iconic windows).
                if let Some(seq) = awaiting_seq {
                    if current_seq != seq || last_wake.elapsed() >= std::time::Duration::from_secs(2)
                    {
                        awaiting_seq = None;
                    }
                }

                // A visible, non-iconic main window schedules its own frames
                // (and paints the immediate child popouts). Poking it would
                // only add pointless work, so the waker stays silent.
                if !wakeup::needs_wake(hwnd) {
                    awaiting_seq = None;
                    continue;
                }

                let interval = if busy_now || watch {
                    std::time::Duration::from_millis(150)
                } else {
                    // Slow idle pulse so the tray click, clipboard monitor and
                    // a second-instance show request are still observed.
                    std::time::Duration::from_secs(1)
                };

                if awaiting_seq.is_none() && last_wake.elapsed() >= interval {
                    wakeup::post_resize(hwnd);
                    awaiting_seq = Some(current_seq);
                    last_wake = std::time::Instant::now();
                }
            }
        });
}

#[cfg(not(windows))]
pub fn spawn_busy_waker(
    _busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    _watch_minimize: std::sync::Arc<std::sync::atomic::AtomicBool>,
    _frame_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
) {
}

/// Handle of a running DM Ultra main window (in any process), if one
/// exists. Used to avoid starting a second GUI instance.
#[cfg(windows)]
pub fn gui_window_handle() -> Option<isize> {
    wakeup::gui_window()
}

#[cfg(not(windows))]
pub fn gui_window_handle() -> Option<isize> {
    None
}

/// Wake a hidden or minimized DM Ultra window so it runs a frame now.
///
/// Tray clicks and a second-instance show request only set flags that are
/// read inside a frame, and Windows delivers no paint to a hidden window;
/// posting `WM_SIZE` is what makes winit/eframe produce that frame.
#[cfg(windows)]
pub fn wake_window(hwnd: isize) {
    if wakeup::needs_wake(hwnd) {
        wakeup::post_resize(hwnd);
    }
}

#[cfg(not(windows))]
pub fn wake_window(_hwnd: isize) {}

/// Wake this process' main window (used by the tray listeners).
#[cfg(windows)]
pub fn wake_main_window() {
    if let Some(hwnd) = wakeup::main_window() {
        wake_window(hwnd);
    }
}

/// Wake this process' main window unconditionally (used when a child window
/// is being closed, so the root frame runs and destroys it without delay).
#[cfg(windows)]
pub fn wake_main_window_now() {
    if let Some(hwnd) = wakeup::main_window() {
        wakeup::post_resize(hwnd);
    }
}

#[cfg(not(windows))]
pub fn wake_main_window_now() {}

/// Park this process' main window off-screen (tray "hidden" state).
///
/// The window is moved to `(-32000, -32000)` but stays `WS_VISIBLE` and
/// **non-iconic**. That is essential: eframe paints immediate child viewports
/// from the root frame, and it refuses to schedule frames for a minimized
/// window (`run.rs`). A visible off-screen root keeps the normal frame loop
/// running, so the progress popouts stay clickable, draggable and closable
/// even though the user cannot see the main window.
///
/// This variant also adds `WS_EX_TOOLWINDOW` so the window leaves the
/// taskbar (used by "tray only" and browser-background launches).
#[cfg(windows)]
pub fn hide_main_window() {
    wakeup::park(true);
}

#[cfg(not(windows))]
pub fn hide_main_window() {}

/// Park the main window while keeping its taskbar button (minimize to
/// "taskbar and tray"). Clicking the taskbar button or the tray icon restores
/// it.
#[cfg(windows)]
pub fn park_main_window_keeping_taskbar() {
    wakeup::park(false);
}

#[cfg(not(windows))]
pub fn park_main_window_keeping_taskbar() {}

/// If the main window is genuinely iconic while a popout is open, restore it
/// and park it off-screen. eframe cannot paint (and therefore cannot service)
/// the popout for an iconic root.
#[cfg(windows)]
pub fn wake_main_for_popouts() {
    wakeup::wake_for_popouts();
}

#[cfg(not(windows))]
pub fn wake_main_for_popouts() {}

/// Restore the main window after [`hide_main_window`] / a parked minimize.
#[cfg(windows)]
pub fn show_main_window() {
    wakeup::unpark();
}

#[cfg(not(windows))]
pub fn show_main_window() {}

/// True when the main window is deliberately parked off-screen.
#[cfg(windows)]
pub fn main_window_parked() -> bool {
    wakeup::is_parked()
}

#[cfg(not(windows))]
pub fn main_window_parked() -> bool {
    false
}

/// True once the user has asked for a parked main window to be shown again -
/// a taskbar-button click, Alt+Tab or any activation. The hook has already
/// moved the window back on screen; the GUI must clear its own "hidden" state
/// in the same frame or its safety net parks the window again. Clears the
/// request when it reports it.
#[cfg(windows)]
pub fn main_window_restore_requested() -> bool {
    wakeup::take_restore_request()
}

#[cfg(not(windows))]
pub fn main_window_restore_requested() -> bool {
    false
}

/// Ignore activation-driven restores briefly while a minimize-mode change is
/// applied from Options. See D-026.
#[cfg(windows)]
pub fn suppress_restore_after_mode_change() {
    // Short because the GUI refreshes this every frame while the Options
    // window is open; it only has to cover one frame of activation churn.
    wakeup::suppress_restore_for(600);
}

#[cfg(not(windows))]
pub fn suppress_restore_after_mode_change() {}

/// Keep re-issuing `ITaskbarList::DeleteTab` for a short window. Closing the
/// last child window (Options) can make the shell recreate the grouped button
/// after the first delete; see D-025.
#[cfg(windows)]
pub fn reassert_taskbar_tab_hidden() {
    wakeup::reassert_taskbar_tab_for(2000);
}

#[cfg(not(windows))]
pub fn reassert_taskbar_tab_hidden() {}

/// True while the user is dragging or resizing one of our windows with the
/// mouse (the main window or any popout).
///
/// Windows performs that drag in a modal message loop that runs on **our GUI
/// thread**, and it dispatches `WM_PAINT` there, so every millisecond a frame
/// spends on `EnumWindows`, registry reads, state-lock spinning, file polling
/// or writing `state.json` is a millisecond the loop cannot spend following the
/// cursor. That is exactly what makes dragging feel choppy, so the GUI drops
/// all optional work while this reports true (see `DmApp::update`).
#[cfg(windows)]
pub fn main_window_dragging() -> bool {
    wakeup::is_dragging()
}

#[cfg(not(windows))]
pub fn main_window_dragging() -> bool {
    false
}

/// Install the Win32 hook on the main window (once). Detects the minimize
/// button so the root is parked instead of becoming iconic.
#[cfg(windows)]
pub fn install_main_hook() {
    wakeup::install_main_hook();
}

#[cfg(not(windows))]
pub fn install_main_hook() {}

/// Tell the hook what the configured minimize mode is:
/// `"taskbar"`, `"taskbar_tray"` or `"tray"`.
#[cfg(windows)]
pub fn set_main_window_mode(mode: &str) {
    wakeup::set_main_mode(mode);
}

#[cfg(not(windows))]
pub fn set_main_window_mode(_mode: &str) {}

/// Tell the hook whether a child (progress/dialog) window is currently open.
#[cfg(windows)]
pub fn set_popout_open(open: bool) {
    wakeup::set_popout_open(open);
}

#[cfg(not(windows))]
pub fn set_popout_open(_open: bool) {}

/// Hook every popout window that currently exists and make the download status
/// windows independent top-level windows with the normal caption buttons.
///
/// Matches download progress windows by their `Download status - ` title
/// prefix (the filename can change between frames) and the known dialogs by
/// exact title. Returns how many matching windows were found so the caller
/// can retry while one is still being created.
#[cfg(windows)]
pub fn refresh_popup_hooks() -> usize {
    wakeup::refresh_popup_hooks()
}

#[cfg(not(windows))]
pub fn refresh_popup_hooks() -> usize {
    0
}

#[cfg(windows)]
mod wakeup {
    use std::collections::HashMap;
    use std::ffi::c_int;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct WindowPlacement {
        length: u32,
        flags: u32,
        show_cmd: u32,
        pt_min: Point,
        pt_max: Point,
        rc_normal: Rect,
    }

    const WM_SIZE: u32 = 0x0005;
    const WM_ACTIVATE: u32 = 0x0006;
    const WM_SYSCOMMAND: u32 = 0x0112;
    const WM_CAPTURECHANGED: u32 = 0x0215;
    /// Sent when a user-initiated move/resize of the window starts and ends.
    /// The loop Windows runs between them is modal and runs **on the GUI
    /// thread**, so the GUI has to stay light while it is active - see
    /// `DRAGGING`.
    const WM_ENTERSIZEMOVE: u32 = 0x0231;
    const WM_EXITSIZEMOVE: u32 = 0x0232;
    const SIZE_RESTORED: usize = 0;
    const SIZE_MAXIMIZED: usize = 2;
    /// `WPF_RESTORETOMAXIMIZED`: the window was maximized before minimizing.
    const WPF_RESTORE_TO_MAXIMIZED: u32 = 0x0002;

    const SC_MINIMIZE: usize = 0xF020;
    const SC_RESTORE: usize = 0xF120;

    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const SW_SHOWMAXIMIZED: u32 = 3;

    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;

    /// Where the window currently is, so "show" puts it back exactly there.
    static PARK_RECT: Mutex<Option<(i32, i32)>> = Mutex::new(None);
    /// The main window is currently parked off-screen.
    static PARKED: AtomicBool = AtomicBool::new(false);
    /// We added `WS_EX_TOOLWINDOW` ourselves and must remove it on restore.
    static PARK_TOOL_ADDED: AtomicBool = AtomicBool::new(false);
    /// The user asked for a parked window to come back (taskbar button,
    /// Alt+Tab, any activation). The GUI must clear its "hidden" state on the
    /// next frame, otherwise its own safety net parks the window again.
    static RESTORE_REQUESTED: AtomicBool = AtomicBool::new(false);
    /// Until this wall-clock millisecond, activations of the parked main
    /// window are side effects of applying a minimize-mode change in Options,
    /// not a request to bring the window back (D-026).
    static SUPPRESS_RESTORE_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
    /// `0` = taskbar, `1` = taskbar+tray, `2` = tray only.
    static MAIN_MODE: AtomicU8 = AtomicU8::new(1);
    /// A progress/dialog child window is open right now.
    static POPOUT_OPEN: AtomicBool = AtomicBool::new(false);
    /// Original window procedure of the main window (0 until installed).
    static MAIN_PREV: AtomicIsize = AtomicIsize::new(0);
    /// The user is dragging or resizing the main window right now (set by the
    /// window procedure between `WM_ENTERSIZEMOVE` and `WM_EXITSIZEMOVE`).
    static DRAGGING: AtomicBool = AtomicBool::new(false);

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(cb: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        pub(super) fn IsIconic(hwnd: isize) -> c_int;
        pub(super) fn IsWindowVisible(hwnd: isize) -> c_int;
        pub(super) fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> c_int;
        pub(super) fn SetWindowLongPtrW(hwnd: isize, index: i32, new_long: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        pub(super) fn CallWindowProcW(prev: isize, hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn GetWindowPlacement(hwnd: isize, placement: *mut WindowPlacement) -> c_int;
        fn SetWindowPlacement(hwnd: isize, placement: *const WindowPlacement) -> c_int;
        fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> c_int;
        fn IsWindow(hwnd: isize) -> c_int;
        fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> c_int;
        fn SetWindowPos(
            hwnd: isize,
            insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> c_int;
    }

    // -----------------------------------------------------------------------
    // ITaskbarList: the only reliable way to remove an existing taskbar button
    // -----------------------------------------------------------------------
    //
    // Changing WS_EX_TOOLWINDOW and cycling ShowWindow is not enough on this
    // machine - the shell keeps drawing the button it already created. An
    // explicit DeleteTab call removes it immediately; AddTab puts it back.
    // Verified with a live UIA taskbar-button probe (v0.079).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const CLSID_TASKBAR_LIST: Guid = Guid {
        data1: 0x56FD_F344,
        data2: 0xFD6D,
        data3: 0x11D0,
        data4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };
    const IID_TASK_BAR_LIST: Guid = Guid {
        data1: 0x56FD_F342,
        data2: 0xFD6D,
        data3: 0x11D0,
        data4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };
    const CLSCTX_ALL: u32 = 0x17;
    const COINIT_APARTMENTTHREADED: u32 = 0x02;
    const S_FALSE: i32 = 1;

    type HrFn = unsafe extern "system" fn(*mut core::ffi::c_void) -> i32;
    type TabFn = unsafe extern "system" fn(*mut core::ffi::c_void, isize) -> i32;

    #[repr(C)]
    struct TaskbarVtbl {
        query_interface: unsafe extern "system" fn(
            *mut core::ffi::c_void,
            *const Guid,
            *mut *mut core::ffi::c_void,
        ) -> i32,
        add_ref: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
        release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
        hr_init: HrFn,
        add_tab: TabFn,
        delete_tab: TabFn,
        activate_tab: TabFn,
        set_active_alt: TabFn,
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut core::ffi::c_void, co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            class: *const Guid,
            outer: *mut core::ffi::c_void,
            context: u32,
            interface: *const Guid,
            object: *mut *mut core::ffi::c_void,
        ) -> i32;
    }

    /// Our best knowledge of the shell's tab state for the main window. The
    /// window starts out with a button, so `true` is the safe initial value.
    static TAB_PRESENT: AtomicBool = AtomicBool::new(true);
    /// Last AddTab/DeleteTab call, used to throttle the re-assert window.
    static TAB_LAST_MS: AtomicU64 = AtomicU64::new(0);
    /// Until this wall-clock millisecond the shell may recreate the grouped
    /// taskbar button when a child window (typically Options) closes, so keep
    /// re-issuing DeleteTab every 200 ms instead of once per frame forever.
    static TAB_REASSERT_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

    /// Cover the window in which the shell can recreate a grouped taskbar
    /// button after the last child window closes (D-025).
    pub(super) fn reassert_taskbar_tab_for(millis: u64) {
        TAB_REASSERT_UNTIL_MS.store(now_ms().saturating_add(millis), Ordering::Relaxed);
    }

    /// Explicitly add or delete the shell taskbar button for the main window.
    /// Idempotent and throttled: `park(true)` runs on every hidden frame, and
    /// `hide_main_window()` is called by the GUI's safety net every frame, so
    /// an unguarded COM call here would also show up in the frame budget.
    fn set_taskbar_tab(hwnd: isize, add: bool) {
        let now = now_ms();
        let reasserting = now < TAB_REASSERT_UNTIL_MS.load(Ordering::Relaxed);
        let log_call;
        if add {
            if TAB_PRESENT.swap(true, Ordering::Relaxed) {
                return;
            }
            log_call = true;
        } else {
            let first_delete = TAB_PRESENT.swap(false, Ordering::Relaxed);
            if !first_delete
                && (!reasserting
                    || now.saturating_sub(TAB_LAST_MS.load(Ordering::Relaxed)) < 200)
            {
                return;
            }
            log_call = first_delete;
        }
        TAB_LAST_MS.store(now, Ordering::Relaxed);

        use core::ffi::c_void;
        unsafe {
            let init = CoInitializeEx(core::ptr::null_mut(), COINIT_APARTMENTTHREADED);
            // S_FALSE means COM was already initialised on this thread; this
            // call still took a reference and must be balanced.
            let owns_init = init == 0 || init == S_FALSE;
            let mut object: *mut c_void = core::ptr::null_mut();
            let hr = CoCreateInstance(
                &CLSID_TASKBAR_LIST,
                core::ptr::null_mut(),
                CLSCTX_ALL,
                &IID_TASK_BAR_LIST,
                &mut object,
            );
            if hr == 0 && !object.is_null() {
                let vtable = *(object as *const *const TaskbarVtbl);
                if ((*vtable).hr_init)(object) == 0 {
                    let call = if add {
                        (*vtable).add_tab
                    } else {
                        (*vtable).delete_tab
                    };
                    let rc = call(object, hwnd);
                    // Only the state transitions are logged. The re-assert
                    // calls are invisible and would otherwise flood the log.
                    if log_call {
                        debug_log(&format!(
                            "taskbar tab {} (hr={rc:#X})",
                            if add { "added" } else { "deleted" }
                        ));
                    }
                }
                ((*vtable).release)(object);
            } else {
                debug_log(&format!("ITaskbarList unavailable (hr={hr:#X})"));
            }
            if owns_init {
                CoUninitialize();
            }
        }
    }

    extern "system" fn find_main(hwnd: isize, found: isize) -> i32 {
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid != std::process::id() {
            return 1;
        }
        let mut buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title == "DM Ultra" || title.starts_with("DM Ultra v") {
                unsafe {
                    *(found as *mut isize) = hwnd;
                }
                return 0;
            }
        }
        1
    }

    /// HWND of this process' main window, if it exists.
    ///
    /// The handle is cached: the busy waker asks for it several times per
    /// second, and a full `EnumWindows` + `GetWindowTextW` sweep is both
    /// expensive and can block on foreign driver/IME windows. The cache is
    /// validated with `IsWindow` and the owning process id.
    pub(super) fn main_window() -> Option<isize> {
        static CACHED: AtomicIsize = AtomicIsize::new(0);
        let cached = CACHED.load(Ordering::Relaxed);
        if cached != 0 && is_our_window(cached) {
            return Some(cached);
        }
        let mut found: isize = 0;
        unsafe {
            EnumWindows(find_main, &mut found as *mut isize as isize);
        }
        if found != 0 {
            CACHED.store(found, Ordering::Relaxed);
            Some(found)
        } else {
            None
        }
    }

    /// True when `hwnd` still belongs to this process.
    fn is_our_window(hwnd: isize) -> bool {
        if unsafe { IsWindow(hwnd) } == 0 {
            return false;
        }
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        pid == std::process::id()
    }

    extern "system" fn find_gui(hwnd: isize, found: isize) -> i32 {
        let mut buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title == "DM Ultra" || title.starts_with("DM Ultra v") {
                unsafe {
                    *(found as *mut isize) = hwnd;
                }
                return 0;
            }
        }
        1
    }

    /// HWND of any running DM Ultra main window (any process).
    pub(super) fn gui_window() -> Option<isize> {
        let mut found: isize = 0;
        unsafe {
            EnumWindows(find_gui, &mut found as *mut isize as isize);
        }
        (found != 0).then_some(found)
    }

    /// True when the window is minimized or hidden (tray-only mode or a
    /// browser-launched background instance).
    pub(super) fn needs_wake(hwnd: isize) -> bool {
        unsafe { IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 }
    }

    /// Ask winit/eframe for one frame without changing the real window size.
    pub(super) fn post_resize(hwnd: isize) {
        let mut placement = WindowPlacement {
            length: std::mem::size_of::<WindowPlacement>() as u32,
            ..Default::default()
        };
        let known = unsafe { GetWindowPlacement(hwnd, &mut placement) } != 0;
        // The restored size, so the temporary surface resize is a no-op.
        let (width, height) = if known {
            (
                (placement.rc_normal.right - placement.rc_normal.left).max(320),
                (placement.rc_normal.bottom - placement.rc_normal.top).max(240),
            )
        } else {
            (900, 600)
        };
        // Keep a previously maximized window maximized.
        let wparam = if known && placement.flags & WPF_RESTORE_TO_MAXIMIZED != 0 {
            SIZE_MAXIMIZED
        } else {
            SIZE_RESTORED
        };
        let lparam = (((height as u32) & 0xFFFF) << 16 | ((width as u32) & 0xFFFF)) as isize;
        unsafe {
            PostMessageW(hwnd, WM_SIZE, wparam, lparam);
        }
    }

    /// Whether the shell must be told about a changed taskbar-button style.
    ///
    /// Windows only updates the taskbar when a window with a changed
    /// `WS_EX_TOOLWINDOW` bit goes through a hide/show cycle. The window may
    /// already be parked when the option changes, so "already parked" must
    /// never suppress this refresh.
    pub(super) fn needs_taskbar_refresh(no_taskbar: bool, has_tool: bool) -> bool {
        no_taskbar != has_tool
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    /// Ignore activation-driven restores for a short period after an Options
    /// change. The Options viewport is a separate OS window; pressing Apply or
    /// OK activates the parked main window, which D-023 quite reasonably treats
    /// as "show me". While the new mode is being applied, that activation is a
    /// side effect of the click and must not undo the hide.
    pub(super) fn suppress_restore_for(millis: u64) {
        SUPPRESS_RESTORE_UNTIL_MS.store(now_ms().saturating_add(millis), Ordering::Relaxed);
    }

    fn restore_suppressed() -> bool {
        let until = SUPPRESS_RESTORE_UNTIL_MS.load(Ordering::Relaxed);
        if until == 0 {
            return false;
        }
        if now_ms() >= until {
            SUPPRESS_RESTORE_UNTIL_MS.store(0, Ordering::Relaxed);
            return false;
        }
        true
    }

    /// Park the main window off-screen while keeping it `WS_VISIBLE` and
    /// non-iconic, so eframe keeps scheduling frames for the child popouts.
    ///
    /// `no_taskbar` adds `WS_EX_TOOLWINDOW` (tray-only / background launch).
    pub(super) fn park(no_taskbar: bool) {
        let Some(hwnd) = main_window() else {
            return;
        };
        // Keep our shell-tab state in step with the requested mode. Both calls
        // are idempotent and throttled inside `set_taskbar_tab`. Closing the
        // Options window can make Windows recreate the grouped button after an
        // earlier DeleteTab, so a short re-assert window is opened by the GUI
        // when that happens (D-025).
        set_taskbar_tab(hwnd, !no_taskbar);
        let already = PARKED.load(Ordering::Relaxed);
        let iconic = unsafe { IsIconic(hwnd) != 0 };
        let has_tool = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }
            & (WS_EX_TOOLWINDOW as isize)
            != 0;

        // Idempotent fast path: already parked exactly the way we want.
        if already
            && !iconic
            && has_tool == no_taskbar
            && unsafe { IsWindowVisible(hwnd) } != 0
            && PARK_RECT.lock().map(|slot| slot.is_some()).unwrap_or(false)
        {
            return;
        }

        // Restore first: an iconic window cannot be moved reliably.
        if iconic {
            unsafe {
                ShowWindow(hwnd, SW_RESTORE);
            }
        }

        if !already {
            let mut rect = Rect::default();
            if unsafe { GetWindowRect(hwnd, &mut rect) } != 0 && rect.left > -10_000 {
                if let Ok(mut slot) = PARK_RECT.lock() {
                    *slot = Some((rect.left, rect.top));
                }
            }
        }

        if no_taskbar && !has_tool {
            unsafe {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style(hwnd) | WS_EX_TOOLWINDOW as isize);
            }
            PARK_TOOL_ADDED.store(true, Ordering::Relaxed);
        } else if !no_taskbar && PARK_TOOL_ADDED.load(Ordering::Relaxed) {
            unsafe {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style(hwnd) & !(WS_EX_TOOLWINDOW as isize));
            }
            PARK_TOOL_ADDED.store(false, Ordering::Relaxed);
            set_taskbar_tab(hwnd, true);
        }

        // A style change only reaches the taskbar after a show/hide cycle.
        // Both happen at the parked position, so nothing is ever visible.
        // This must run even when the window was already parked: selecting
        // "Tray only" while the app is parked in "Taskbar and tray" mode is
        // exactly the case where WS_EX_TOOLWINDOW is added after the fact,
        // and without the cycle the shell keeps drawing a stale taskbar
        // button (the old `&& !already` guard caused that).
        if needs_taskbar_refresh(no_taskbar, has_tool) {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
                ShowWindow(hwnd, SW_SHOW);
            }
            debug_log("taskbar button state refreshed for the parked main window");
        }

        unsafe {
            SetWindowPos(hwnd, 0, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        PARKED.store(true, Ordering::Relaxed);
        if !already {
            debug_log(&format!("main window parked (toolwindow={no_taskbar})"));
        }
    }

    /// Bring a parked (or genuinely minimized) main window back on screen.
    pub(super) fn unpark() {
        let Some(hwnd) = main_window() else {
            return;
        };
        let was_parked = PARKED.swap(false, Ordering::Relaxed);

        if PARK_TOOL_ADDED.swap(false, Ordering::Relaxed) {
            unsafe {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style(hwnd) & !(WS_EX_TOOLWINDOW as isize));
                ShowWindow(hwnd, SW_HIDE);
                ShowWindow(hwnd, SW_SHOW);
            }
            set_taskbar_tab(hwnd, true);
        }
        if unsafe { IsIconic(hwnd) } != 0 {
            unsafe {
                ShowWindow(hwnd, SW_RESTORE);
            }
        }
        if was_parked {
            let saved = PARK_RECT.lock().ok().and_then(|slot| *slot);
            if let Some((x, y)) = saved {
                unsafe {
                    SetWindowPos(hwnd, 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
            if let Ok(mut slot) = PARK_RECT.lock() {
                *slot = None;
            }
        }
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
        if was_parked {
            debug_log("main window restored from the park position");
        }
    }

    pub(super) fn is_parked() -> bool {
        PARKED.load(Ordering::Relaxed)
    }

    pub(super) fn is_dragging() -> bool {
        DRAGGING.load(Ordering::Relaxed)
    }

    /// Consume a pending "the user wants the window back" request.
    pub(super) fn take_restore_request() -> bool {
        RESTORE_REQUESTED.swap(false, Ordering::Relaxed)
    }

    /// Bring a parked main window back on screen because the user asked for it,
    /// and remember that the GUI must stop hiding it.
    ///
    /// `post_resize` matters here: a parked window only receives the slow idle
    /// pulse from `spawn_busy_waker`, so without it the GUI would not notice the
    /// request for up to half a second and would park the window again.
    fn restore_from_park(hwnd: isize, why: &str) {
        debug_log(&format!("{why}; restoring the main window"));
        unpark();
        RESTORE_REQUESTED.store(true, Ordering::Relaxed);
        post_resize(hwnd);
    }

    /// Restore+park a genuinely iconic main window (a popout was opened
    /// while it was minimized to the taskbar).
    pub(super) fn wake_for_popouts() {
        let Some(hwnd) = main_window() else {
            return;
        };
        if unsafe { IsIconic(hwnd) } == 0 {
            return;
        }
        debug_log("popout opened while the main window was iconic; parking it");
        // Honour the selected minimize mode here too. This path is reached
        // when a download dialog opens while the main window is genuinely
        // iconic; parking with a hard-coded `false` used to leave a taskbar
        // button behind even in "Tray only" mode.
        park(MAIN_MODE.load(Ordering::Relaxed) == 2);
    }

    fn ex_style(hwnd: isize) -> isize {
        unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }
    }

    /// Install the main-window hook once, then report state to it.
    pub(super) fn install_main_hook() {
        if MAIN_PREV.load(Ordering::Relaxed) != 0 {
            return;
        }
        let Some(hwnd) = main_window() else {
            return;
        };
        let prev =
            unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, main_subclass_proc as *const () as isize) };
        if prev != 0 {
            MAIN_PREV.store(prev, Ordering::Relaxed);
            debug_log("main window subclass installed");
        }
    }

    pub(super) fn set_main_mode(mode: &str) {
        let value = match mode {
            "taskbar" => 0,
            "tray" => 2,
            _ => 1,
        };
        MAIN_MODE.store(value, Ordering::Relaxed);
    }

    pub(super) fn set_popout_open(open: bool) {
        POPOUT_OPEN.store(open, Ordering::Relaxed);
    }

    /// The minimize button is intercepted before winit/eframe can make the
    /// root iconic (eframe does not schedule repaints for iconic windows, and
    /// immediate popouts are painted by the root frame).
    extern "system" fn main_subclass_proc(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        let prev = MAIN_PREV.load(Ordering::Relaxed);
        if prev == 0 {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }

        if msg == WM_SYSCOMMAND {
            let cmd = wparam & 0xFFF0;
            let parked = PARKED.load(Ordering::Relaxed);
            debug_log(&format!("syscommand {cmd:#X} parked={parked}"));
            // A parked window is still `WS_VISIBLE` and non-iconic - that is
            // what keeps its taskbar button and keeps eframe painting the
            // popouts - so the shell believes it is open and its button click
            // arrives as SC_MINIMIZE, not SC_RESTORE. The user means the exact
            // opposite: bring the window back. Treat either command while
            // parked as that request; before this the click was swallowed and
            // the window stayed off-screen.
            if parked && (cmd == SC_MINIMIZE || cmd == SC_RESTORE) {
                if restore_suppressed() {
                    debug_log("syscommand ignored after minimize-mode change");
                    return 0;
                }
                restore_from_park(hwnd, "syscommand while parked");
                return 0;
            }
            if cmd == SC_MINIMIZE {
                let mode = MAIN_MODE.load(Ordering::Relaxed);
                let child = POPOUT_OPEN.load(Ordering::Relaxed);
                // Tray modes always park. Plain taskbar mode parks only while
                // a popout is open, because the popout needs the root frame.
                if mode != 0 || child {
                    debug_log("minimize intercepted; parking the main window");
                    park(mode == 2);
                    return 0;
                }
            }
        } else if msg == WM_ACTIVATE && (wparam & 0xFFFF) != 0 {
            // Taskbar button click, Alt+Tab, tray restore.
            if PARKED.load(Ordering::Relaxed) {
                if restore_suppressed() {
                    debug_log("activation ignored after minimize-mode change");
                    return 0;
                }
                restore_from_park(hwnd, "activated while parked");
                return 0;
            }
        } else if msg == WM_ENTERSIZEMOVE {
            DRAGGING.store(true, Ordering::Relaxed);
        } else if msg == WM_EXITSIZEMOVE || msg == WM_CAPTURECHANGED {
            // `WM_CAPTURECHANGED` also arrives whenever the move loop lets go
            // of the mouse (including an interrupted drag), so the flag can
            // never stay stuck and silence the GUI's polling forever.
            DRAGGING.store(false, Ordering::Relaxed);
        }

        unsafe { CallWindowProcW(prev, hwnd, msg, wparam, lparam) }
    }

    fn debug_log(msg: &str) {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        if *ENABLED.get_or_init(|| std::env::var_os("DMULTRA_DEBUG").is_some()) {
            crate::logfile::log("WIN", msg);
        }
    }

    /// Subclass every popout window that currently exists so its title-bar X
    /// (and Alt+F4) hides it immediately, without waiting for eframe's frame
    /// scheduling. Download status windows are also made independent normal
    /// windows (un-owned, with minimize / maximize / close in the caption) so
    /// they cannot be minimized together with the main window and offer the
    /// standard caption buttons.
    ///
    /// Download windows are matched by title *prefix* (`Download status - `),
    /// not by exact title: the filename in the title can change (e.g.
    /// `blob (1).bin`) and a recreated window must be hooked again. The known
    /// dialogs are matched by exact title.
    ///
    /// Returns how many matching windows were found, so the caller can retry
    /// while one is still being created. The caller throttles this to a few
    /// times per second - enumerating windows every frame is far too costly.
    pub(super) fn refresh_popup_hooks() -> usize {
        struct HookScan {
            found: usize,
        }

        extern "system" fn hook_scan(hwnd: isize, lparam: isize) -> i32 {
            let scan = unsafe { &mut *(lparam as *mut HookScan) };
            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
            }
            if pid != std::process::id() {
                return 1;
            }
            let mut buf = [0u16; 512];
            let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
            if len <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            let is_download = title.starts_with("Download status - ");
            let is_dialog = matches!(
                title.as_str(),
                "Options" | "Add new download..." | "Confirm Delete" | "Scheduler" | "Site Grabber"
            );
            if is_download {
                scan.found += 1;
                hook_window(hwnd);
                make_unowned(hwnd);
            } else if is_dialog {
                scan.found += 1;
                hook_window(hwnd);
            }
            1
        }

        let mut scan = HookScan { found: 0 };
        unsafe {
            EnumWindows(hook_scan, &mut scan as *mut HookScan as isize);
        }
        scan.found
    }

    /// Install the instant-close subclass on one window (once).
    ///
    /// A handle that was destroyed and re-created must be hooked again, so
    /// stale entries are pruned instead of trusted forever.
    fn hook_window(hwnd: isize) {
        if let Ok(mut map) = hooked().lock() {
            if let Some(previous) = map.get(&hwnd).copied() {
                if previous != 0 && unsafe { IsWindow(hwnd) } != 0 {
                    return;
                }
                map.remove(&hwnd);
            }
        } else {
            return;
        }
        let previous =
            unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass_proc as *const () as isize) };
        if previous != 0 {
            if let Ok(mut map) = hooked().lock() {
                map.insert(hwnd, previous);
            }
            debug_log("popout hook installed");
        }
    }

    /// `GWLP_WNDPROC`: index of the window-procedure pointer.
    const GWLP_WNDPROC: i32 = -4;
const GWL_HWNDPARENT: i32 = -8;
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: i32 = 0x00000080;
const WS_MINIMIZEBOX: isize = 0x0002_0000;
const WS_MAXIMIZEBOX: isize = 0x0001_0000;
const WS_SYSMENU: isize = 0x0008_0000;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_FRAMECHANGED: u32 = 0x0020;

    /// Make a download status window a normal top-level window: un-owned (so
    /// minimizing the main window does not minimize it too) and decorated with
    /// the standard minimize / maximize / close buttons.
    ///
    /// It used to be given `WS_EX_TOOLWINDOW` to keep it out of the taskbar,
    /// but Windows draws a tool window with a small caption that only offers a
    /// close button - that is why the download status window had no minimize
    /// or maximize button. The taskbar button a normal window brings with it
    /// is also the standard way back after minimizing it.
    ///
    /// Idempotent: the periodic refresh calls this several times per second, so
    /// every style write is guarded and the frame refresh only runs when a
    /// style bit actually changed.
    pub(super) fn make_unowned(hwnd: isize) {
        unsafe {
            let owner = GetWindowLongPtrW(hwnd, GWL_HWNDPARENT);
            if owner != 0 {
                SetWindowLongPtrW(hwnd, GWL_HWNDPARENT, 0);
            }
            let exstyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let had_tool = exstyle & WS_EX_TOOLWINDOW as isize != 0;
            if had_tool {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, exstyle & !(WS_EX_TOOLWINDOW as isize));
            }
            // A caption only offers the buttons its window style allows; make
            // sure all three are offered even if the viewport was created
            // with a narrower set.
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let wanted = WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU;
            let mut frame_changed = had_tool;
            if style & wanted != wanted {
                SetWindowLongPtrW(hwnd, GWL_STYLE, style | wanted);
                frame_changed = true;
            }
            // Style changes only reach the non-client area (the caption and
            // its buttons) on the next frame calculation; ask for it once.
            if frame_changed {
                SetWindowPos(
                    hwnd,
                    0,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            // If the window is currently minimized, restore it
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
        }
    }

    /// Maximize a popout from the caption's maximize button or a title-bar
    /// double-click.
    ///
    /// `DefWindowProc` answers `SC_MAXIMIZE` with `ShowWindow(SW_MAXIMIZE)`,
    /// which on this shell does **not** expand a `WS_EX_TOPMOST` window - it
    /// only moves it to the maximized position and keeps its size. The
    /// popouts are topmost on purpose (they must stay above the main window),
    /// so the maximize is served with `SetWindowPlacement` instead, which
    /// works while the window stays topmost. Restoring (`SC_RESTORE`) is left
    /// to `DefWindowProc`, which handles it correctly.
    ///
    /// Measured on this machine: `ShowWindow(SW_MAXIMIZE)` -> zoomed=false,
    /// rect unchanged at (-8,-8); `SetWindowPlacement(SW_SHOWMAXIMIZED)` ->
    /// zoomed=true, rect = work area. See unused\probe-popout-caption.ps1.
    fn maximize_popout(hwnd: isize) {
        unsafe {
            let mut placement = WindowPlacement {
                length: std::mem::size_of::<WindowPlacement>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut placement) == 0 {
                return;
            }
            placement.show_cmd = SW_SHOWMAXIMIZED;
            SetWindowPlacement(hwnd, &placement);
        }
    }

    /// Original window procedures, keyed by window.
    fn hooked() -> &'static Mutex<HashMap<isize, isize>> {
        static HOOKED: OnceLock<Mutex<HashMap<isize, isize>>> = OnceLock::new();
        HOOKED.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// Debug: how many more messages to trace for a just-closed window.

    extern "system" fn subclass_proc(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize {
        const WM_CLOSE: u32 = 0x0010;
        const WM_NCDESTROY: u32 = 0x0082;
        const WM_SYSCOMMAND: u32 = 0x0112;
        const SC_MAXIMIZE: usize = 0xF030;
        const SW_HIDE: i32 = 0;

        let previous = hooked()
            .lock()
            .ok()
            .and_then(|map| map.get(&hwnd).copied());
        let Some(previous) = previous else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };

        if msg == WM_CLOSE {
            // Hide first: this is the whole point (instant close). The
            // message is still forwarded so the close is fully processed.
            debug_log("popout WM_CLOSE -> hidden");
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        } else if msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == SC_MAXIMIZE {
            // The popouts are topmost, and `ShowWindow(SW_MAXIMIZE)` (what
            // DefWindowProc does with SC_MAXIMIZE) cannot expand a topmost
            // window on this shell. Serve the caption button ourselves.
            debug_log("popout SC_MAXIMIZE -> SetWindowPlacement");
            maximize_popout(hwnd);
            return 0;
        } else if msg == WM_ENTERSIZEMOVE {
            // A popout is painted by the root frame, so dragging one puts the
            // same load on the GUI thread as dragging the main window.
            DRAGGING.store(true, Ordering::Relaxed);
        } else if msg == WM_EXITSIZEMOVE || msg == WM_CAPTURECHANGED {
            DRAGGING.store(false, Ordering::Relaxed);
        }

        let result = unsafe { CallWindowProcW(previous, hwnd, msg, wparam, lparam) };

        if msg == WM_NCDESTROY {
            if let Ok(mut map) = hooked().lock() {
                map.remove(&hwnd);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::wakeup::needs_taskbar_refresh;
    use super::{
        capture_from_payload, chromium_native_manifest_json, gecko_native_manifest_json,
        is_pending_queue_name, manifest_firefox_json, manifest_json, EXT_ID, GECKO_EXT_ID,
    };

    #[test]
    fn native_manifests_keep_chromium_and_gecko_fields_separate() {
        let host = std::path::Path::new(r"C:\dmultra\dmultra-nmh.exe");
        let chromium: serde_json::Value =
            serde_json::from_str(&chromium_native_manifest_json(host))
                .expect("valid Chromium native manifest");
        let gecko: serde_json::Value =
            serde_json::from_str(&gecko_native_manifest_json(host))
                .expect("valid Gecko native manifest");

        assert!(chromium.get("allowed_origins").is_some());
        assert!(chromium.get("allowed_extensions").is_none());
        assert_eq!(
            chromium["allowed_origins"][0],
            format!("chrome-extension://{EXT_ID}/")
        );

        // Firefox/Waterfox reject `allowed_origins` under NativeManifest schema.
        assert!(gecko.get("allowed_origins").is_none());
        assert_eq!(gecko["allowed_extensions"][0], GECKO_EXT_ID);
    }

    #[test]
    fn generated_extension_manifests_use_the_application_version() {
        let version = env!("CARGO_PKG_VERSION");
        let chromium: serde_json::Value =
            serde_json::from_str(&manifest_json()).expect("valid Chromium manifest");
        let firefox: serde_json::Value =
            serde_json::from_str(&manifest_firefox_json()).expect("valid Firefox manifest");

        assert_eq!(chromium["version"], version);
        assert_eq!(firefox["version"], version);
    }

    #[test]
    fn numeric_queue_names_are_accepted() {
        assert!(is_pending_queue_name("1760000000000000000.json"));
        assert!(is_pending_queue_name("1.json"));
    }

    #[test]
    fn control_files_are_not_downloads() {
        assert!(!is_pending_queue_name("overlay.json"));
        assert!(!is_pending_queue_name("nm-trace.log"));
        assert!(!is_pending_queue_name(".json"));
        assert!(!is_pending_queue_name("1760000000000000000-overlay.json"));
    }

    #[test]
    fn profiles_ini_yields_only_profile_sections() {
        use std::path::Path;
        let root = Path::new(r"C:\fake\Waterfox");
        let ini = "[Install6F940AC27A98DD61]\nDefault=Profiles/x.default-release\nLocked=1\n\n\
                   [Profile1]\nName=68-edition-default\nIsRelative=1\n\
                   Path=Profiles/hk3fwlk8.68-edition-default\nDefault=1\n\n\
                   [Profile0]\nName=default-release\n\
                   Path=Profiles/iwsxjiag.default-release\n\n\
                   [BackgroundTasksProfiles]\nAgent=4swyidn7.x\n";
        // No profile directories exist under the fake root, so nothing is
        // yielded; the parse itself must not panic or leak other sections.
        assert!(super::gecko_profile_paths(root, ini).is_empty());
    }

    #[test]
    fn profiles_ini_resolves_relative_and_absolute_paths() {
        use std::path::Path;
        // Use the package manifest dir as a stand-in root: `browser.rs`
        // lives in <root>/src, and `../browser-extension` exists there.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ini = "[General]\nStartWithLastProfile=1\n\n\
                   [Profile1]\nIsRelative=1\nPath=../browser-extension\n\n\
                   [Profile0]\nPath=";
        let paths = super::gecko_profile_paths(root, ini);
        assert_eq!(paths.len(), 1, "relative profile resolves, empty Path= is skipped");
        assert!(paths[0].ends_with(std::path::Path::new("browser-extension")));

        let abs = super::gecko_profile_paths(root, "[Profile0]\nIsRelative=0\nPath=Z:\\nowhere\\p\n");
        assert!(abs.is_empty(), "non-existent absolute profile is skipped");
    }

    #[test]
    fn only_folders_named_browser_extension_are_refreshed() {
        use std::path::Path;
        assert!(super::is_browser_extension_dir(Path::new(
            r"C:\Users\me\Downloads\browser-extension"
        )));
        assert!(!super::is_browser_extension_dir(Path::new(
            r"C:\Users\me\Downloads\browser-extension.bak-20261202"
        )));
        assert!(!super::is_browser_extension_dir(Path::new(r"C:\dmultra\extension")));
    }

    #[test]
    fn taskbar_style_changes_always_need_a_refresh() {
        // "Tray only" selected while already parked in "Taskbar and tray".
        assert!(needs_taskbar_refresh(true, false));
        // Switching back while parked must bring the taskbar button back.
        assert!(needs_taskbar_refresh(false, true));
        // Idempotent re-parking in the same mode needs no shell notification.
        assert!(!needs_taskbar_refresh(true, true));
        assert!(!needs_taskbar_refresh(false, false));
    }

    #[test]
    fn single_capture_keeps_referer_and_overlay_filename() {
        let payload = serde_json::json!({
            "url": "https://cdn.test/v1080/index.m3u8",
            "referer": "https://page.test/watch",
            "filename": "  My Video (1080p).ts  ",
        });
        let capture = capture_from_payload(&payload).expect("capture");
        assert_eq!(capture.urls, vec!["https://cdn.test/v1080/index.m3u8"]);
        assert_eq!(capture.referer, "https://page.test/watch");
        assert_eq!(capture.filename.as_deref(), Some("My Video (1080p).ts"));
    }

    #[test]
    fn batch_capture_lists_every_url() {
        let payload = serde_json::json!({
            "urls": ["https://a.test/1.mp4", "", "https://a.test/2.mp4"],
            "referer": "https://a.test/",
        });
        let capture = capture_from_payload(&payload).expect("capture");
        assert_eq!(capture.urls, vec!["https://a.test/1.mp4", "https://a.test/2.mp4"]);
        assert_eq!(capture.filename, None, "batch captures carry no file name");
    }

    #[test]
    fn blank_filename_and_missing_url_are_ignored() {
        let blank = serde_json::json!({"url": "https://a.test/x.mp4", "filename": "   "});
        assert_eq!(capture_from_payload(&blank).and_then(|c| c.filename), None);
        assert!(capture_from_payload(&serde_json::json!({"referer": "https://a.test/"})).is_none());
    }
}
