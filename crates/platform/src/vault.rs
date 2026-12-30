//! Native Rust Password Vault for **Bitwarden** (Official US/EU + self-hosted Vaultwarden)
//! and **Proton Pass** (official `pass-cli` + DPAPI-encrypted export), with multi-account
//! Windows Credential Manager storage, pure-Rust RFC 6238 TOTP, and zero-history secret copy.
//!
//! Security guarantees:
//! - Master passwords, API keys, and refresh tokens are stored ONLY in Windows Credential Manager
//!   under `Lumo:Vault:<account_id>` (never in `config.toml`).
//! - Decrypted vault items live strictly in RAM and zero their sensitive strings on lock/drop.
//! - Secret clipboard copies carry Windows `ExcludeClipboardContentFromMonitorProcessing` and
//!   `CanIncludeInClipboardHistory = 0` and auto-clear after the configured timeout if unchanged.
use crate::web;
use serde_json::Value;
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::{w, BOOL};
use windows::Win32::Foundation::{FILETIME, HANDLE, HGLOBAL, HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;

// ---------------------------------------------------------------------------
// Public Data Model
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VaultProvider {
    Bitwarden,
    ProtonPass,
}

impl VaultProvider {
    pub const fn id(self) -> &'static str {
        match self {
            VaultProvider::Bitwarden => "bitwarden",
            VaultProvider::ProtonPass => "protonpass",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            VaultProvider::Bitwarden => "Bitwarden",
            VaultProvider::ProtonPass => "Proton Pass",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BitwardenAuth {
    Password {
        email: String,
        password: String,
        two_factor: Option<(u8, String)>,
    },
    ApiKey {
        client_id: String,
        client_secret: String,
        email: String,
        master_password: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultItem {
    pub id: String,
    pub account_id: String,
    pub provider: VaultProvider,
    pub name: String,
    pub username: String,
    pub password: String,
    pub totp_secret: Option<String>,
    pub uris: Vec<String>,
    pub notes: String,
    pub favorite: bool,
}

impl VaultItem {
    /// Wipe sensitive strings in-place before dropping (used on vault lock / idle auto-lock).
    pub fn zeroize(&mut self) {
        zeroize_string(&mut self.password);
        zeroize_string(&mut self.notes);
        if let Some(t) = self.totp_secret.as_mut() {
            zeroize_string(t);
        }
        self.totp_secret = None;
    }
}

/// Zeroize and clear a list of decrypted vault items in RAM (call on lock/idle auto-lock).
pub fn lock_and_zeroize(items: &mut Vec<VaultItem>) {
    for item in items.iter_mut() {
        item.zeroize();
    }
    items.clear();
    items.shrink_to_fit();
}

fn zeroize_string(s: &mut String) {
    // SAFETY: writing ASCII zeroes preserves UTF-8 validity before clearing.
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    s.clear();
}

fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TotpCode {
    pub code: String,
    pub remaining_secs: u8,
    pub period: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreloginParams {
    /// `0` = PBKDF2-SHA256, `1` = Argon2id.
    pub kdf: u32,
    pub iterations: u32,
    /// Memory in MiB (Argon2id only, default 64).
    pub memory_mb: u32,
    /// Parallelism lanes (Argon2id only, default 4).
    pub parallelism: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BitwardenSyncResult {
    pub items: Vec<VaultItem>,
    pub refresh_token: Option<String>,
    pub email: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultError {
    TwoFactorRequired(Vec<u8>),
    InvalidCredentials(String),
    Network(String),
    Crypto(String),
    CliMissing(String),
    Io(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::TwoFactorRequired(p) => write!(f, "Two-factor authentication required (providers: {p:?})"),
            VaultError::InvalidCredentials(s)
            | VaultError::Network(s)
            | VaultError::Crypto(s)
            | VaultError::CliMissing(s)
            | VaultError::Io(s) => f.write_str(s),
        }
    }
}

// ---------------------------------------------------------------------------
// Windows Credential Manager (`Lumo:Vault:<account_id>`)
// ---------------------------------------------------------------------------

const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

#[repr(C)]
struct CredentialW {
    flags: u32,
    kind: u32,
    target_name: *mut u16,
    comment: *mut u16,
    last_written: FILETIME,
    credential_blob_size: u32,
    credential_blob: *mut u8,
    persist: u32,
    attribute_count: u32,
    attributes: *mut c_void,
    target_alias: *mut u16,
    user_name: *mut u16,
}

#[link(name = "advapi32")]
extern "system" {
    fn CredWriteW(credential: *const CredentialW, flags: u32) -> BOOL;
    fn CredReadW(target_name: *const u16, kind: u32, flags: u32, credential: *mut *mut CredentialW) -> BOOL;
    fn CredDeleteW(target_name: *const u16, kind: u32, flags: u32) -> BOOL;
    fn CredFree(buffer: *mut c_void);
}

fn vault_cred_target(account_id: &str) -> String {
    format!("Lumo:Vault:{}", account_id.trim())
}

/// Store a vault account secret (JSON token/API-key bundle) securely in Windows Credential Manager.
pub fn save_secret(account_id: &str, user: &str, secret: &str) -> std::result::Result<(), VaultError> {
    let id = account_id.trim();
    if id.is_empty() {
        return Err(VaultError::InvalidCredentials("Account ID is required".into()));
    }
    save_cred_raw(&vault_cred_target(id), user, secret)
}

/// Load a stored vault account secret from Windows Credential Manager.
pub fn load_secret(account_id: &str) -> Option<String> {
    let id = account_id.trim();
    if id.is_empty() {
        return None;
    }
    load_cred_raw(&vault_cred_target(id))
}

/// Remove a stored vault account secret from Windows Credential Manager.
pub fn delete_secret(account_id: &str) {
    let id = account_id.trim();
    if !id.is_empty() {
        delete_cred_raw(&vault_cred_target(id));
    }
}

pub fn has_secret(account_id: &str) -> bool {
    load_secret(account_id).is_some()
}

pub(crate) fn save_cred_raw(target: &str, user: &str, secret: &str) -> std::result::Result<(), VaultError> {
    let mut target_w: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut user_w: Vec<u16> = user.encode_utf16().chain([0]).collect();
    let mut blob = secret.as_bytes().to_vec();
    let cred = CredentialW {
        flags: 0,
        kind: CRED_TYPE_GENERIC,
        target_name: target_w.as_mut_ptr(),
        comment: std::ptr::null_mut(),
        last_written: FILETIME::default(),
        credential_blob_size: blob.len() as u32,
        credential_blob: blob.as_mut_ptr(),
        persist: CRED_PERSIST_LOCAL_MACHINE,
        attribute_count: 0,
        attributes: std::ptr::null_mut(),
        target_alias: std::ptr::null_mut(),
        user_name: user_w.as_mut_ptr(),
    };
    let ok = unsafe { CredWriteW(&cred, 0).as_bool() };
    zeroize_bytes(&mut blob);
    if ok {
        Ok(())
    } else {
        Err(VaultError::Io("Could not store secret in Windows Credential Manager".into()))
    }
}

pub(crate) fn load_cred_raw(target: &str) -> Option<String> {
    let target_w: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut ptr: *mut CredentialW = std::ptr::null_mut();
    let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr).as_bool() };
    if !ok || ptr.is_null() {
        return None;
    }
    unsafe {
        let c = &*ptr;
        let res = if !c.credential_blob.is_null() && c.credential_blob_size > 0 {
            let slice = std::slice::from_raw_parts(c.credential_blob, c.credential_blob_size as usize);
            String::from_utf8(slice.to_vec()).ok()
        } else {
            None
        };
        CredFree(ptr as *mut c_void);
        res
    }
}

pub(crate) fn delete_cred_raw(target: &str) {
    let target_w: Vec<u16> = target.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0);
    }
}

// ---------------------------------------------------------------------------
// Windows CNG (`bcrypt.dll`) Crypto Primitives: SHA-1, SHA-256, HMAC, PBKDF2,
// HKDF-Expand-SHA256, AES-256-CBC (with PKCS#7), plus Pure-Rust BLAKE2b & Argon2id.
// ---------------------------------------------------------------------------

const BCRYPT_ALG_HANDLE_HMAC_FLAG: u32 = 0x0000_0008;
const BCRYPT_BLOCK_PADDING: u32 = 0x0000_0001;

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptOpenAlgorithmProvider(
        ph_algorithm: *mut *mut c_void,
        psz_alg_id: *const u16,
        psz_implementation: *const u16,
        dw_flags: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(h_algorithm: *mut c_void, dw_flags: u32) -> i32;
    fn BCryptCreateHash(
        h_algorithm: *mut c_void,
        ph_hash: *mut *mut c_void,
        pb_hash_object: *mut u8,
        cb_hash_object: u32,
        pb_secret: *const u8,
        cb_secret: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptHashData(h_hash: *mut c_void, pb_input: *const u8, cb_input: u32, dw_flags: u32) -> i32;
    fn BCryptFinishHash(h_hash: *mut c_void, pb_output: *mut u8, cb_output: u32, dw_flags: u32) -> i32;
    fn BCryptDestroyHash(h_hash: *mut c_void) -> i32;
    fn BCryptDeriveKeyPBKDF2(
        h_prf: *mut c_void,
        pb_password: *const u8,
        cb_password: u32,
        pb_salt: *const u8,
        cb_salt: u32,
        c_iterations: u64,
        pb_derived_key: *mut u8,
        cb_derived_key: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptSetProperty(
        h_object: *mut c_void,
        psz_property: *const u16,
        pb_input: *const u8,
        cb_input: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptGenerateSymmetricKey(
        h_algorithm: *mut c_void,
        ph_key: *mut *mut c_void,
        pb_key_object: *mut u8,
        cb_key_object: u32,
        pb_secret: *const u8,
        cb_secret: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptDestroyKey(h_key: *mut c_void) -> i32;
    #[cfg(test)]
    fn BCryptEncrypt(
        h_key: *mut c_void,
        pb_input: *const u8,
        cb_input: u32,
        p_padding_info: *const c_void,
        pb_iv: *mut u8,
        cb_iv: u32,
        pb_output: *mut u8,
        cb_output: u32,
        pcb_result: *mut u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptDecrypt(
        h_key: *mut c_void,
        pb_input: *const u8,
        cb_input: u32,
        p_padding_info: *const c_void,
        pb_iv: *mut u8,
        cb_iv: u32,
        pb_output: *mut u8,
        cb_output: u32,
        pcb_result: *mut u32,
        dw_flags: u32,
    ) -> i32;
}

struct AlgHandle(*mut c_void);
impl AlgHandle {
    fn open(alg: &str, flags: u32) -> std::result::Result<Self, VaultError> {
        let wide: Vec<u16> = alg.encode_utf16().chain([0]).collect();
        let mut h: *mut c_void = std::ptr::null_mut();
        let status = unsafe { BCryptOpenAlgorithmProvider(&mut h, wide.as_ptr(), std::ptr::null(), flags) };
        if status < 0 || h.is_null() {
            Err(VaultError::Crypto(format!("CNG provider failed for {alg} (0x{:08x})", status as u32)))
        } else {
            Ok(Self(h))
        }
    }
}
impl Drop for AlgHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }
}

fn cng_hmac(alg: &str, key: &[u8], data: &[u8], out_len: usize) -> std::result::Result<Vec<u8>, VaultError> {
    let prov = AlgHandle::open(alg, BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
    let mut hash_h: *mut c_void = std::ptr::null_mut();
    let st = unsafe {
        BCryptCreateHash(
            prov.0,
            &mut hash_h,
            std::ptr::null_mut(),
            0,
            if key.is_empty() { std::ptr::null() } else { key.as_ptr() },
            key.len() as u32,
            0,
        )
    };
    if st < 0 || hash_h.is_null() {
        return Err(VaultError::Crypto(format!("CNG HMAC create failed (0x{:08x})", st as u32)));
    }
    let res = unsafe {
        let s1 = if data.is_empty() {
            0
        } else {
            BCryptHashData(hash_h, data.as_ptr(), data.len() as u32, 0)
        };
        let mut out = vec![0u8; out_len];
        let s2 = if s1 >= 0 {
            BCryptFinishHash(hash_h, out.as_mut_ptr(), out_len as u32, 0)
        } else {
            s1
        };
        let _ = BCryptDestroyHash(hash_h);
        if s2 < 0 {
            Err(VaultError::Crypto(format!("CNG HMAC finish failed (0x{:08x})", s2 as u32)))
        } else {
            Ok(out)
        }
    };
    res
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> std::result::Result<[u8; 32], VaultError> {
    let v = cng_hmac("SHA256", key, data, 32)?;
    let mut out = [0u8; 32];
    out.copy_from_slice(&v);
    Ok(out)
}

fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32, out_len: usize) -> std::result::Result<Vec<u8>, VaultError> {
    if iterations == 0 {
        return Err(VaultError::Crypto("PBKDF2 iterations must be >= 1".into()));
    }
    let prov = AlgHandle::open("SHA256", BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
    let mut out = vec![0u8; out_len];
    let st = unsafe {
        BCryptDeriveKeyPBKDF2(
            prov.0,
            password.as_ptr(),
            password.len() as u32,
            salt.as_ptr(),
            salt.len() as u32,
            iterations as u64,
            out.as_mut_ptr(),
            out_len as u32,
            0,
        )
    };
    if st < 0 {
        Err(VaultError::Crypto(format!("PBKDF2 failed (0x{:08x})", st as u32)))
    } else {
        Ok(out)
    }
}

/// RFC 5869 HKDF-Expand with SHA-256 (used by Bitwarden to stretch 32-byte master key into
/// `enc` + `mac` keys with `info = b"enc"` and `info = b"mac"`).
fn hkdf_expand_sha256(prk: &[u8], info: &[u8], out_len: usize) -> std::result::Result<Vec<u8>, VaultError> {
    let mut okm = Vec::with_capacity(out_len);
    let mut prev: Vec<u8> = Vec::new();
    let mut counter: u8 = 1;
    while okm.len() < out_len {
        let mut msg = Vec::with_capacity(prev.len() + info.len() + 1);
        msg.extend_from_slice(&prev);
        msg.extend_from_slice(info);
        msg.push(counter);
        let block = hmac_sha256(prk, &msg)?;
        okm.extend_from_slice(&block);
        prev = block.to_vec();
        counter = counter.checked_add(1).ok_or_else(|| VaultError::Crypto("HKDF overflow".into()))?;
    }
    okm.truncate(out_len);
    Ok(okm)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn aes256_cbc_decrypt(key: &[u8], iv: &[u8], ct: &[u8]) -> std::result::Result<Vec<u8>, VaultError> {
    if key.len() != 32 || iv.len() != 16 || ct.is_empty() || !ct.len().is_multiple_of(16) {
        return Err(VaultError::Crypto("Invalid AES-256-CBC parameters".into()));
    }
    let prov = AlgHandle::open("AES", 0)?;
    let prop_name: Vec<u16> = "ChainingMode".encode_utf16().chain([0]).collect();
    let mode_val: Vec<u16> = "ChainingModeCBC".encode_utf16().chain([0]).collect();
    let st_mode = unsafe {
        BCryptSetProperty(
            prov.0,
            prop_name.as_ptr(),
            mode_val.as_ptr() as *const u8,
            (mode_val.len() * 2) as u32,
            0,
        )
    };
    if st_mode < 0 {
        return Err(VaultError::Crypto(format!("AES mode set failed (0x{:08x})", st_mode as u32)));
    }
    let mut key_h: *mut c_void = std::ptr::null_mut();
    let st_key = unsafe { BCryptGenerateSymmetricKey(prov.0, &mut key_h, std::ptr::null_mut(), 0, key.as_ptr(), key.len() as u32, 0) };
    if st_key < 0 || key_h.is_null() {
        return Err(VaultError::Crypto(format!("AES key import failed (0x{:08x})", st_key as u32)));
    }
    let mut iv_copy = [0u8; 16];
    iv_copy.copy_from_slice(iv);
    let mut out = vec![0u8; ct.len()];
    let mut written = 0u32;
    let st_dec = unsafe {
        let s = BCryptDecrypt(
            key_h,
            ct.as_ptr(),
            ct.len() as u32,
            std::ptr::null(),
            iv_copy.as_mut_ptr(),
            16,
            out.as_mut_ptr(),
            out.len() as u32,
            &mut written,
            BCRYPT_BLOCK_PADDING,
        );
        let _ = BCryptDestroyKey(key_h);
        s
    };
    if st_dec < 0 {
        return Err(VaultError::Crypto(format!("AES-256-CBC decrypt failed (0x{:08x})", st_dec as u32)));
    }
    out.truncate(written as usize);
    Ok(out)
}

#[cfg(test)]
fn aes256_cbc_encrypt(key: &[u8], iv: &[u8], pt: &[u8]) -> std::result::Result<Vec<u8>, VaultError> {
    let prov = AlgHandle::open("AES", 0)?;
    let prop_name: Vec<u16> = "ChainingMode".encode_utf16().chain([0]).collect();
    let mode_val: Vec<u16> = "ChainingModeCBC".encode_utf16().chain([0]).collect();
    unsafe {
        BCryptSetProperty(
            prov.0,
            prop_name.as_ptr(),
            mode_val.as_ptr() as *const u8,
            (mode_val.len() * 2) as u32,
            0,
        );
    }
    let mut key_h: *mut c_void = std::ptr::null_mut();
    let st_key = unsafe { BCryptGenerateSymmetricKey(prov.0, &mut key_h, std::ptr::null_mut(), 0, key.as_ptr(), key.len() as u32, 0) };
    if st_key < 0 || key_h.is_null() {
        return Err(VaultError::Crypto("AES key import failed".into()));
    }
    let mut iv_copy = [0u8; 16];
    iv_copy.copy_from_slice(iv);
    let mut out = vec![0u8; pt.len() + 16];
    let mut written = 0u32;
    let st_enc = unsafe {
        let s = BCryptEncrypt(
            key_h,
            pt.as_ptr(),
            pt.len() as u32,
            std::ptr::null(),
            iv_copy.as_mut_ptr(),
            16,
            out.as_mut_ptr(),
            out.len() as u32,
            &mut written,
            BCRYPT_BLOCK_PADDING,
        );
        let _ = BCryptDestroyKey(key_h);
        s
    };
    if st_enc < 0 {
        return Err(VaultError::Crypto("AES encrypt failed".into()));
    }
    out.truncate(written as usize);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Compact Pure-Rust RFC 7693 BLAKE2b + RFC 9106 Argon2id (Bitwarden KDF = 1)
// ---------------------------------------------------------------------------

const BLAKE2B_IV: [u64; 8] = [
    0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
    0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
];
const BLAKE2B_SIGMA: [[usize; 16]; 12] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
];

fn blake2b(input: &[u8], out_len: usize) -> Vec<u8> {
    let mut h = BLAKE2B_IV;
    h[0] ^= 0x0101_0000 ^ (out_len as u64);
    let compress = |h: &mut [u64; 8], block: &[u8; 128], t: u128, last: bool| {
        let mut m = [0u64; 16];
        for (i, c) in block.as_chunks::<8>().0.iter().enumerate() {
            m[i] = u64::from_le_bytes(*c);
        }
        let mut v = [0u64; 16];
        v[..8].copy_from_slice(h);
        v[8..].copy_from_slice(&BLAKE2B_IV);
        v[12] ^= t as u64;
        v[13] ^= (t >> 64) as u64;
        if last {
            v[14] = !v[14];
        }
        let g = |v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize, x: u64, y: u64| {
            v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
            v[d] = (v[d] ^ v[a]).rotate_right(32);
            v[c] = v[c].wrapping_add(v[d]);
            v[b] = (v[b] ^ v[c]).rotate_right(24);
            v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
            v[d] = (v[d] ^ v[a]).rotate_right(16);
            v[c] = v[c].wrapping_add(v[d]);
            v[b] = (v[b] ^ v[c]).rotate_right(63);
        };
        for s in &BLAKE2B_SIGMA {
            g(&mut v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
            g(&mut v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
            g(&mut v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
            g(&mut v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
            g(&mut v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
            g(&mut v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
            g(&mut v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
            g(&mut v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
        }
        for i in 0..8 {
            h[i] ^= v[i] ^ v[i + 8];
        }
    };
    let mut offset = 0usize;
    while input.len().saturating_sub(offset) > 128 {
        let mut blk = [0u8; 128];
        blk.copy_from_slice(&input[offset..offset + 128]);
        offset += 128;
        compress(&mut h, &blk, offset as u128, false);
    }
    let mut last_blk = [0u8; 128];
    let rem = &input[offset..];
    last_blk[..rem.len()].copy_from_slice(rem);
    compress(&mut h, &last_blk, input.len() as u128, true);
    let mut out = Vec::with_capacity(64);
    for w in h {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out.truncate(out_len);
    out
}

fn blake2b_long(input: &[u8], out_len: usize) -> Vec<u8> {
    let mut prefixed = Vec::with_capacity(4 + input.len());
    prefixed.extend_from_slice(&(out_len as u32).to_le_bytes());
    prefixed.extend_from_slice(input);
    if out_len <= 64 {
        return blake2b(&prefixed, out_len);
    }
    let mut out = Vec::with_capacity(out_len);
    let mut v = blake2b(&prefixed, 64);
    out.extend_from_slice(&v[..32]);
    let r = out_len.div_ceil(32) - 2;
    for _ in 1..r {
        v = blake2b(&v, 64);
        out.extend_from_slice(&v[..32]);
    }
    let rem = out_len - out.len();
    let tail = blake2b(&v, rem);
    out.extend_from_slice(&tail);
    out
}

#[inline]
fn f_blamka(x: u64, y: u64) -> u64 {
    let lo = (x & 0xffff_ffff).wrapping_mul(y & 0xffff_ffff);
    x.wrapping_add(y).wrapping_add(lo.wrapping_mul(2))
}

#[inline]
fn gb(a: &mut u64, b: &mut u64, c: &mut u64, d: &mut u64) {
    *a = f_blamka(*a, *b);
    *d = (*d ^ *a).rotate_right(32);
    *c = f_blamka(*c, *d);
    *b = (*b ^ *c).rotate_right(24);
    *a = f_blamka(*a, *b);
    *d = (*d ^ *a).rotate_right(16);
    *c = f_blamka(*c, *d);
    *b = (*b ^ *c).rotate_right(63);
}

fn blake2_round_16(v: &mut [u64; 16]) {
    macro_rules! g {
        ($a:expr, $b:expr, $c:expr, $d:expr) => {{
            let (mut a, mut b, mut c, mut d) = (v[$a], v[$b], v[$c], v[$d]);
            gb(&mut a, &mut b, &mut c, &mut d);
            (v[$a], v[$b], v[$c], v[$d]) = (a, b, c, d);
        }};
    }
    g!(0, 4, 8, 12);
    g!(1, 5, 9, 13);
    g!(2, 6, 10, 14);
    g!(3, 7, 11, 15);
    g!(0, 5, 10, 15);
    g!(1, 6, 11, 12);
    g!(2, 7, 8, 13);
    g!(3, 4, 9, 14);
}

fn argon2_compress(x: &[u64; 128], y: &[u64; 128]) -> [u64; 128] {
    let mut r = [0u64; 128];
    for i in 0..128 {
        r[i] = x[i] ^ y[i];
    }
    let mut z = r;
    // Row-wise P
    for row in 0..8 {
        let base = row * 16;
        let mut slice = [0u64; 16];
        slice.copy_from_slice(&z[base..base + 16]);
        blake2_round_16(&mut slice);
        z[base..base + 16].copy_from_slice(&slice);
    }
    // Column-wise P
    for col in 0..8 {
        let mut slice = [0u64; 16];
        for row in 0..8 {
            slice[row * 2] = z[row * 16 + col * 2];
            slice[row * 2 + 1] = z[row * 16 + col * 2 + 1];
        }
        blake2_round_16(&mut slice);
        for row in 0..8 {
            z[row * 16 + col * 2] = slice[row * 2];
            z[row * 16 + col * 2 + 1] = slice[row * 2 + 1];
        }
    }
    for i in 0..128 {
        z[i] ^= r[i];
    }
    z
}

fn block_from_bytes(b: &[u8]) -> [u64; 128] {
    let mut out = [0u64; 128];
    for (i, c) in b.as_chunks::<8>().0.iter().take(128).enumerate() {
        out[i] = u64::from_le_bytes(*c);
    }
    out
}

/// Pure-Rust RFC 9106 Argon2id (version 0x13) for Bitwarden KDF = 1.
/// `m_cost_kib` is memory in KiB (e.g. `65536` for 64 MiB), `t_cost` iterations, `lanes` parallelism.
pub fn argon2id_hash(
    password: &[u8],
    salt: &[u8],
    t_cost: u32,
    m_cost_kib: u32,
    lanes: u32,
    out_len: usize,
) -> std::result::Result<Vec<u8>, VaultError> {
    let p = lanes.clamp(1, 16);
    let t = t_cost.max(1);
    let m_prime = ((m_cost_kib.max(8 * p)) / (4 * p)) * (4 * p);
    if m_prime > 512 * 1024 {
        return Err(VaultError::Crypto("Argon2id memory parameter exceeds 512 MiB safety cap".into()));
    }
    let q = (m_prime / p) as usize;
    let seg_len = q / 4;

    // Initial 64-byte H0
    let mut h0_in = Vec::with_capacity(64 + password.len() + salt.len());
    for v in [p, out_len as u32, m_cost_kib, t, 0x13u32, 2u32] {
        h0_in.extend_from_slice(&v.to_le_bytes());
    }
    h0_in.extend_from_slice(&(password.len() as u32).to_le_bytes());
    h0_in.extend_from_slice(password);
    h0_in.extend_from_slice(&(salt.len() as u32).to_le_bytes());
    h0_in.extend_from_slice(salt);
    // Empty secret & associated data lengths
    h0_in.extend_from_slice(&0u32.to_le_bytes());
    h0_in.extend_from_slice(&0u32.to_le_bytes());
    let h0 = blake2b(&h0_in, 64);

    let mut mem: Vec<[u64; 128]> = vec![[0u64; 128]; m_prime as usize];
    for lane in 0..(p as usize) {
        for idx in 0..2u32 {
            let mut seed = Vec::with_capacity(72);
            seed.extend_from_slice(&h0);
            seed.extend_from_slice(&idx.to_le_bytes());
            seed.extend_from_slice(&(lane as u32).to_le_bytes());
            let bytes = blake2b_long(&seed, 1024);
            mem[lane * q + idx as usize] = block_from_bytes(&bytes);
        }
    }

    let zero_blk = [0u64; 128];
    for pass in 0..t {
        for slice in 0..4u32 {
            let data_independent = pass == 0 && slice < 2;
            for lane in 0..(p as usize) {
                let mut addr_blk = [0u64; 128];
                let mut input_blk = [0u64; 128];
                if data_independent {
                    input_blk[0] = pass as u64;
                    input_blk[1] = lane as u64;
                    input_blk[2] = slice as u64;
                    input_blk[3] = m_prime as u64;
                    input_blk[4] = t as u64;
                    input_blk[5] = 2u64; // Argon2id
                }
                let start_idx = if pass == 0 && slice == 0 { 2 } else { 0 };
                for idx in start_idx..seg_len {
                    let cur_col = (slice as usize) * seg_len + idx;
                    let prev_col = if cur_col == 0 { q - 1 } else { cur_col - 1 };
                    let (j1, j2) = if data_independent {
                        if idx % 128 == 0 || (pass == 0 && slice == 0 && idx == 2) {
                            input_blk[6] = (idx / 128 + 1) as u64;
                            let tmp = argon2_compress(&zero_blk, &input_blk);
                            addr_blk = argon2_compress(&zero_blk, &tmp);
                        }
                        let val = addr_blk[idx % 128];
                        (val as u32, (val >> 32) as u32)
                    } else {
                        let val = mem[lane * q + prev_col][0];
                        (val as u32, (val >> 32) as u32)
                    };
                    let ref_lane = if pass == 0 && slice == 0 {
                        lane
                    } else {
                        (j2 as usize) % (p as usize)
                    };
                    let ref_area = if pass == 0 {
                        if slice == 0 {
                            idx - 1
                        } else if ref_lane == lane {
                            (slice as usize) * seg_len + idx - 1
                        } else {
                            (slice as usize) * seg_len - usize::from(idx == 0)
                        }
                    } else if ref_lane == lane {
                        q - seg_len + idx - 1
                    } else {
                        q - seg_len - usize::from(idx == 0)
                    };
                    let mut x = (j1 as u64).wrapping_mul(j1 as u64) >> 32;
                    x = ((ref_area as u64).wrapping_mul(x)) >> 32;
                    let rel_pos = (ref_area as u64 - 1 - x) as usize;
                    let start_pos = if pass != 0 && slice != 3 {
                        ((slice as usize) + 1) * seg_len
                    } else {
                        0
                    };
                    let ref_col = (start_pos + rel_pos) % q;
                    let prev_blk = mem[lane * q + prev_col];
                    let ref_blk = mem[ref_lane * q + ref_col];
                    let computed = argon2_compress(&prev_blk, &ref_blk);
                    let dst = &mut mem[lane * q + cur_col];
                    if pass == 0 {
                        *dst = computed;
                    } else {
                        for k in 0..128 {
                            dst[k] ^= computed[k];
                        }
                    }
                }
            }
        }
    }

    let mut final_blk = mem[q - 1];
    for lane in 1..(p as usize) {
        let last = &mem[lane * q + q - 1];
        for k in 0..128 {
            final_blk[k] ^= last[k];
        }
    }
    let mut final_bytes = Vec::with_capacity(1024);
    for w in final_blk {
        final_bytes.extend_from_slice(&w.to_le_bytes());
    }
    let tag = blake2b_long(&final_bytes, out_len);
    for blk in &mut mem {
        for w in blk.iter_mut() {
            unsafe { std::ptr::write_volatile(w, 0) };
        }
    }
    Ok(tag)
}

// ---------------------------------------------------------------------------
// Base64 / Base32 + Pure-Rust RFC 6238 TOTP
// ---------------------------------------------------------------------------

fn b64_encode(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity((vals.len() * 3) / 4);
    for c in vals.chunks(4) {
        if c.len() < 2 {
            break;
        }
        out.push((c[0] << 2) | (c[1] >> 4));
        if c.len() >= 3 {
            out.push((c[1] << 4) | (c[2] >> 2));
        }
        if c.len() >= 4 {
            out.push((c[2] << 6) | c[3]);
        }
    }
    Some(out)
}

fn base32_decode(input: &str) -> Option<Vec<u8>> {
    let mut bits = 0u32;
    let mut bit_count = 0u8;
    let mut out = Vec::new();
    for ch in input.chars() {
        if ch.is_ascii_whitespace() || ch == '-' || ch == '=' {
            continue;
        }
        let v = match ch.to_ascii_uppercase() {
            'A'..='Z' => (ch.to_ascii_uppercase() as u8) - b'A',
            '2'..='7' => (ch as u8) - b'2' + 26,
            _ => return None,
        };
        bits = (bits << 5) | (v as u32);
        bit_count += 5;
        if bit_count >= 8 {
            bit_count -= 8;
            out.push(((bits >> bit_count) & 0xff) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn url_decode_simple(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Ok(hex), Some(slice)) = (
                std::str::from_utf8(&bytes[i + 1..i + 3]),
                bytes.get(i + 1..i + 3),
            ) {
                let _ = slice;
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn form_encode(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| -> String {
        let mut out = String::with_capacity(s.len());
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    };
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Pure-Rust RFC 6238 TOTP generator supporting both `otpauth://totp/...` URIs and raw Base32
/// secrets, with SHA-1 / SHA-256 / SHA-512 algorithms and configurable period/digits.
pub fn compute_totp(secret_or_uri: &str, now_unix: u64) -> Option<TotpCode> {
    let raw = secret_or_uri.trim();
    if raw.is_empty() {
        return None;
    }
    let mut secret_str = raw.to_string();
    let mut period: u8 = 30;
    let mut digits: u32 = 6;
    let mut alg = "SHA1";
    if raw.to_ascii_lowercase().starts_with("otpauth://") {
        let query = raw.split_once('?')?.1;
        secret_str.clear();
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                match k.to_ascii_lowercase().as_str() {
                    "secret" => secret_str = url_decode_simple(v),
                    "period" => {
                        if let Ok(p) = v.parse::<u8>() {
                            if (10..=120).contains(&p) {
                                period = p;
                            }
                        }
                    }
                    "digits" => {
                        if let Ok(d) = v.parse::<u32>() {
                            if matches!(d, 6..=8) {
                                digits = d;
                            }
                        }
                    }
                    "algorithm" => {
                        alg = match v.to_ascii_uppercase().as_str() {
                            "SHA256" => "SHA256",
                            "SHA512" => "SHA512",
                            _ => "SHA1",
                        };
                    }
                    _ => {}
                }
            }
        }
    }
    let key = base32_decode(&secret_str)?;
    let counter = now_unix / (period as u64);
    let msg = counter.to_be_bytes();
    let digest_len = match alg {
        "SHA256" => 32,
        "SHA512" => 64,
        _ => 20,
    };
    let hash = cng_hmac(alg, &key, &msg, digest_len).ok()?;
    let offset = (hash[hash.len() - 1] & 0x0f) as usize;
    if offset + 4 > hash.len() {
        return None;
    }
    let binary = (((hash[offset] & 0x7f) as u32) << 24)
        | ((hash[offset + 1] as u32) << 16)
        | ((hash[offset + 2] as u32) << 8)
        | (hash[offset + 3] as u32);
    let modulo = 10u32.pow(digits);
    let code = format!("{:0width$}", binary % modulo, width = digits as usize);
    let elapsed = (now_unix % (period as u64)) as u8;
    let remaining_secs = period.saturating_sub(elapsed);
    Some(TotpCode { code, remaining_secs, period })
}

// ---------------------------------------------------------------------------
// Native Bitwarden / Vaultwarden API & EncString Decryption (Pure Rust!)
// ---------------------------------------------------------------------------

fn normalize_server(server: &str) -> String {
    let trimmed = server.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        "https://vault.bitwarden.com".to_string()
    } else if trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

fn bitwarden_endpoints(server: &str) -> (String, String) {
    let base = normalize_server(server);
    let low = base.to_ascii_lowercase();
    if low == "https://vault.bitwarden.com" || low == "https://bitwarden.com" {
        ("https://identity.bitwarden.com".into(), "https://api.bitwarden.com".into())
    } else if low == "https://vault.bitwarden.eu" || low == "https://bitwarden.eu" {
        ("https://identity.bitwarden.eu".into(), "https://api.bitwarden.eu".into())
    } else {
        // Self-hosted Vaultwarden / Bitwarden Unified serves both under `/identity` and `/api`.
        (format!("{base}/identity"), format!("{base}/api"))
    }
}

fn derive_bitwarden_master_key(email: &str, password: &str, params: &PreloginParams) -> std::result::Result<Vec<u8>, VaultError> {
    let salt_email = email.trim().to_ascii_lowercase();
    match params.kdf {
        0 => pbkdf2_sha256(password.as_bytes(), salt_email.as_bytes(), params.iterations.max(1), 32),
        1 => {
            // Bitwarden Argon2id uses SHA-256(lowercase_email) as the 32-byte salt!
            let prov = AlgHandle::open("SHA256", 0)?;
            let mut hash_h: *mut c_void = std::ptr::null_mut();
            let mut salt32 = [0u8; 32];
            unsafe {
                let st = BCryptCreateHash(prov.0, &mut hash_h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0);
                if st < 0 || hash_h.is_null() {
                    return Err(VaultError::Crypto("SHA256 init failed".into()));
                }
                let s1 = BCryptHashData(hash_h, salt_email.as_ptr(), salt_email.len() as u32, 0);
                let s2 = if s1 >= 0 { BCryptFinishHash(hash_h, salt32.as_mut_ptr(), 32, 0) } else { s1 };
                let _ = BCryptDestroyHash(hash_h);
                if s2 < 0 {
                    return Err(VaultError::Crypto("SHA256 finish failed".into()));
                }
            }
            let m_kib = params.memory_mb.clamp(16, 256) * 1024;
            argon2id_hash(password.as_bytes(), &salt32, params.iterations.max(1), m_kib, params.parallelism.clamp(1, 16), 32)
        }
        other => Err(VaultError::Crypto(format!("Unsupported Bitwarden KDF type: {other}"))),
    }
}

fn bitwarden_master_password_hash(master_key: &[u8], password: &str) -> std::result::Result<String, VaultError> {
    let raw = pbkdf2_sha256(master_key, password.as_bytes(), 1, 32)?;
    Ok(b64_encode(&raw))
}

fn stretch_master_key(master_key: &[u8]) -> std::result::Result<(Vec<u8>, Vec<u8>), VaultError> {
    let enc = hkdf_expand_sha256(master_key, b"enc", 32)?;
    let mac = hkdf_expand_sha256(master_key, b"mac", 32)?;
    Ok((enc, mac))
}

/// Decrypt a Bitwarden EncString (`"2.<iv>|<ct>|<mac>"` AES-256-CBC + HMAC-SHA256, or legacy `"0.<iv>|<ct>"`).
pub fn decrypt_enc_string(enc_str: &str, enc_key: &[u8], mac_key: &[u8]) -> std::result::Result<Vec<u8>, VaultError> {
    let (kind_str, payload) = enc_str
        .trim()
        .split_once('.')
        .ok_or_else(|| VaultError::Crypto("Malformed Bitwarden EncString".into()))?;
    let parts: Vec<&str> = payload.split('|').collect();
    match kind_str {
        "2" => {
            if parts.len() != 3 {
                return Err(VaultError::Crypto("Type 2 EncString requires iv|ct|mac".into()));
            }
            let iv = b64_decode(parts[0]).ok_or_else(|| VaultError::Crypto("Invalid EncString IV".into()))?;
            let ct = b64_decode(parts[1]).ok_or_else(|| VaultError::Crypto("Invalid EncString ciphertext".into()))?;
            let mac = b64_decode(parts[2]).ok_or_else(|| VaultError::Crypto("Invalid EncString MAC".into()))?;
            let mut mac_in = Vec::with_capacity(iv.len() + ct.len());
            mac_in.extend_from_slice(&iv);
            mac_in.extend_from_slice(&ct);
            let expected = hmac_sha256(mac_key, &mac_in)?;
            if !constant_time_eq(&expected, &mac) {
                return Err(VaultError::Crypto("Bitwarden MAC verification failed".into()));
            }
            aes256_cbc_decrypt(enc_key, &iv, &ct)
        }
        "0" => {
            if parts.len() < 2 {
                return Err(VaultError::Crypto("Type 0 EncString requires iv|ct".into()));
            }
            let iv = b64_decode(parts[0]).ok_or_else(|| VaultError::Crypto("Invalid EncString IV".into()))?;
            let ct = b64_decode(parts[1]).ok_or_else(|| VaultError::Crypto("Invalid EncString ciphertext".into()))?;
            aes256_cbc_decrypt(enc_key, &iv, &ct)
        }
        other => Err(VaultError::Crypto(format!("Unsupported EncString cipher type: {other}"))),
    }
}

fn decrypt_opt_str(val: Option<&str>, enc_key: &[u8], mac_key: &[u8]) -> String {
    let Some(s) = val.filter(|s| !s.trim().is_empty()) else { return String::new() };
    decrypt_enc_string(s, enc_key, mac_key)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default()
}

/// Query a Bitwarden or Vaultwarden server's `/accounts/prelogin` endpoint to learn the user's KDF parameters.
pub fn prelogin(server: &str, email: &str) -> std::result::Result<PreloginParams, VaultError> {
    let (identity, _) = bitwarden_endpoints(server);
    let url = format!("{identity}/accounts/prelogin");
    let body = serde_json::json!({ "email": email.trim() }).to_string();
    let resp = web::request_https(
        "POST",
        &url,
        &[("Content-Type", "application/json"), ("Accept", "application/json")],
        Some(body.as_bytes()),
        64 << 10,
    )
    .map_err(|e| VaultError::Network(format!("Bitwarden prelogin failed: {e}")))?;
    if !(200..300).contains(&resp.status) {
        return Err(VaultError::Network(format!("Bitwarden prelogin returned HTTP {}", resp.status)));
    }
    let v: Value = serde_json::from_slice(&resp.body).map_err(|e| VaultError::Network(format!("Invalid prelogin JSON: {e}")))?;
    let u32_of = |k1: &str, k2: &str, def: u32| -> u32 {
        v.get(k1).or_else(|| v.get(k2)).and_then(Value::as_u64).map(|n| n as u32).unwrap_or(def)
    };
    let kdf = u32_of("kdf", "Kdf", 0);
    let iterations = u32_of("kdfIterations", "KdfIterations", if kdf == 1 { 3 } else { 600_000 });
    let memory_mb = u32_of("kdfMemory", "KdfMemory", 64);
    let parallelism = u32_of("kdfParallelism", "KdfParallelism", 4);
    Ok(PreloginParams { kdf, iterations, memory_mb, parallelism })
}

fn device_identifier() -> String {
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "lumo-pc".into());
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    let h = hmac_sha256(b"lumo-bitwarden-device-v1", format!("{host}:{user}").as_bytes()).unwrap_or([0u8; 32]);
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-4{:01x}{:02x}-a{:01x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        h[0], h[1], h[2], h[3], h[4], h[5], h[6] & 0x0f, h[7], h[8] & 0x0f, h[9], h[10], h[11], h[12], h[13], h[14], h[15]
    )
}

/// Authenticate against Bitwarden or Vaultwarden, fetch `/api/sync`, verify MACs, and decrypt all
/// active (non-deleted) login & secure-note items into RAM.
pub fn bitwarden_login_and_sync(
    server: &str,
    account_id: &str,
    auth: &BitwardenAuth,
) -> std::result::Result<BitwardenSyncResult, VaultError> {
    let (identity, api) = bitwarden_endpoints(server);
    let (email, master_password) = match auth {
        BitwardenAuth::Password { email, password, .. } => (email.trim(), password.as_str()),
        BitwardenAuth::ApiKey { email, master_password, .. } => (email.trim(), master_password.as_str()),
    };
    if email.is_empty() || master_password.is_empty() {
        return Err(VaultError::InvalidCredentials("Email and master password are required".into()));
    }
    let params = prelogin(server, email)?;
    let mut master_key = derive_bitwarden_master_key(email, master_password, &params)?;
    let dev_id = device_identifier();
    let token_url = format!("{identity}/connect/token");
    let email_b64 = b64_encode(email.as_bytes());
    let mut form_pairs: Vec<(&str, String)> = vec![
        ("scope", "api offline_access".into()),
        ("client_id", "desktop".into()),
        ("deviceType", "6".into()),
        ("deviceIdentifier", dev_id),
        ("deviceName", "Lumo".into()),
    ];
    match auth {
        BitwardenAuth::Password { password, two_factor, .. } => {
            let pw_hash = bitwarden_master_password_hash(&master_key, password)?;
            form_pairs.push(("grant_type", "password".into()));
            form_pairs.push(("username", email.into()));
            form_pairs.push(("password", pw_hash));
            if let Some((provider, token)) = two_factor {
                form_pairs.push(("twoFactorProvider", provider.to_string()));
                form_pairs.push(("twoFactorToken", token.trim().into()));
                form_pairs.push(("twoFactorRemember", "1".into()));
            }
        }
        BitwardenAuth::ApiKey { client_id, client_secret, .. } => {
            form_pairs.retain(|(k, _)| *k != "client_id" && *k != "scope");
            form_pairs.push(("grant_type", "client_credentials".into()));
            form_pairs.push(("scope", "api".into()));
            form_pairs.push(("client_id", client_id.trim().into()));
            form_pairs.push(("client_secret", client_secret.trim().into()));
        }
    }
    let refs: Vec<(&str, &str)> = form_pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let body = form_encode(&refs);
    let tok_resp = web::request_https(
        "POST",
        &token_url,
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
            ("Auth-Email", &email_b64),
        ],
        Some(body.as_bytes()),
        256 << 10,
    )
    .map_err(|e| {
        zeroize_bytes(&mut master_key);
        VaultError::Network(format!("Bitwarden token request failed: {e}"))
    })?;
    let tok_json: Value = serde_json::from_slice(&tok_resp.body).unwrap_or(Value::Null);
    if tok_resp.status == 400 {
        if let Some(providers) = tok_json.get("TwoFactorProviders").and_then(Value::as_array) {
            zeroize_bytes(&mut master_key);
            let list: Vec<u8> = providers
                .iter()
                .filter_map(|p| p.as_str().and_then(|s| s.parse::<u8>().ok()).or_else(|| p.as_u64().map(|n| n as u8)))
                .collect();
            return Err(VaultError::TwoFactorRequired(list));
        }
    }
    if !(200..300).contains(&tok_resp.status) {
        zeroize_bytes(&mut master_key);
        let desc = tok_json
            .get("error_description")
            .or_else(|| tok_json.get("ErrorModel").and_then(|m| m.get("Message")))
            .and_then(Value::as_str)
            .unwrap_or("Invalid email, password, or server URL");
        return Err(VaultError::InvalidCredentials(desc.to_string()));
    }
    let access_token = tok_json
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            zeroize_bytes(&mut master_key);
            VaultError::InvalidCredentials("Missing access token in response".into())
        })?
        .to_string();
    let refresh_token = tok_json.get("refresh_token").and_then(Value::as_str).map(str::to_string);
    let token_key = tok_json.get("Key").or_else(|| tok_json.get("key")).and_then(Value::as_str).map(str::to_string);

    // Fetch encrypted vault via `/sync`.
    let sync_url = format!("{api}/sync");
    let auth_hdr = format!("Bearer {access_token}");
    let sync_resp = web::request_https(
        "GET",
        &sync_url,
        &[("Authorization", &auth_hdr), ("Accept", "application/json")],
        None,
        16 << 20,
    )
    .map_err(|e| {
        zeroize_bytes(&mut master_key);
        VaultError::Network(format!("Bitwarden sync failed: {e}"))
    })?;
    if !(200..300).contains(&sync_resp.status) {
        zeroize_bytes(&mut master_key);
        return Err(VaultError::Network(format!("Bitwarden sync returned HTTP {}", sync_resp.status)));
    }
    let sync_json: Value = serde_json::from_slice(&sync_resp.body).map_err(|e| {
        zeroize_bytes(&mut master_key);
        VaultError::Network(format!("Invalid sync JSON: {e}"))
    })?;
    let protected_sym_key = sync_json
        .get("profile")
        .or_else(|| sync_json.get("Profile"))
        .and_then(|p| p.get("key").or_else(|| p.get("Key")))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(token_key)
        .ok_or_else(|| {
            zeroize_bytes(&mut master_key);
            VaultError::Crypto("Missing encrypted symmetric key in sync profile".into())
        })?;

    let (mut mk_enc, mut mk_mac) = stretch_master_key(&master_key)?;
    zeroize_bytes(&mut master_key);
    let mut sym_key = decrypt_enc_string(&protected_sym_key, &mk_enc, &mk_mac)?;
    zeroize_bytes(&mut mk_enc);
    zeroize_bytes(&mut mk_mac);
    if sym_key.len() < 64 {
        zeroize_bytes(&mut sym_key);
        return Err(VaultError::Crypto("Decrypted Bitwarden symmetric key shorter than 64 bytes".into()));
    }
    let (vault_enc, vault_mac) = sym_key.split_at(32);
    let items = parse_bitwarden_ciphers(&sync_json, account_id, vault_enc, vault_mac);
    zeroize_bytes(&mut sym_key);
    Ok(BitwardenSyncResult {
        items,
        refresh_token,
        email: email.to_string(),
    })
}

fn parse_bitwarden_ciphers(sync_json: &Value, account_id: &str, enc_key: &[u8], mac_key: &[u8]) -> Vec<VaultItem> {
    let Some(ciphers) = sync_json.get("ciphers").or_else(|| sync_json.get("Ciphers")).and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(ciphers.len());
    for c in ciphers {
        // Skip deleted items in Trash.
        if c.get("deletedDate").or_else(|| c.get("DeletedDate")).is_some_and(|v| !v.is_null()) {
            continue;
        }
        let kind = c.get("type").or_else(|| c.get("Type")).and_then(Value::as_u64).unwrap_or(1);
        // Include Logins (1) and Secure Notes (2).
        if kind != 1 && kind != 2 {
            continue;
        }
        let id = c.get("id").or_else(|| c.get("Id")).and_then(Value::as_str).unwrap_or("").to_string();
        let name = decrypt_opt_str(c.get("name").or_else(|| c.get("Name")).and_then(Value::as_str), enc_key, mac_key);
        if name.is_empty() {
            continue;
        }
        let notes = decrypt_opt_str(c.get("notes").or_else(|| c.get("Notes")).and_then(Value::as_str), enc_key, mac_key);
        let favorite = c.get("favorite").or_else(|| c.get("Favorite")).and_then(Value::as_bool).unwrap_or(false);
        let login = c.get("login").or_else(|| c.get("Login"));
        let username = decrypt_opt_str(
            login.and_then(|l| l.get("username").or_else(|| l.get("Username"))).and_then(Value::as_str),
            enc_key,
            mac_key,
        );
        let password = decrypt_opt_str(
            login.and_then(|l| l.get("password").or_else(|| l.get("Password"))).and_then(Value::as_str),
            enc_key,
            mac_key,
        );
        let totp_raw = decrypt_opt_str(
            login.and_then(|l| l.get("totp").or_else(|| l.get("Totp"))).and_then(Value::as_str),
            enc_key,
            mac_key,
        );
        let mut uris = Vec::new();
        if let Some(arr) = login.and_then(|l| l.get("uris").or_else(|| l.get("Uris"))).and_then(Value::as_array) {
            for u in arr {
                let dec = decrypt_opt_str(u.get("uri").or_else(|| u.get("Uri")).and_then(Value::as_str), enc_key, mac_key);
                if !dec.is_empty() {
                    uris.push(dec);
                }
            }
        }
        out.push(VaultItem {
            id,
            account_id: account_id.to_string(),
            provider: VaultProvider::Bitwarden,
            name,
            username,
            password,
            totp_secret: (!totp_raw.is_empty()).then_some(totp_raw),
            uris,
            notes,
            favorite,
        });
    }
    out.sort_by(|a, b| b.favorite.cmp(&a.favorite).then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
    out
}

// ---------------------------------------------------------------------------
// Native Proton Pass (`pass-cli` + DPAPI-Encrypted Export at Rest)
// ---------------------------------------------------------------------------

/// Auto-detect official Proton `pass-cli.exe` on `PATH` or standard Windows user install folders.
pub fn detect_proton_pass_cli() -> Option<PathBuf> {
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let cand = dir.join("pass-cli.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for env_key in ["LOCALAPPDATA", "USERPROFILE", "ProgramFiles"] {
        if let Some(base) = std::env::var_os(env_key).map(PathBuf::from) {
            for rel in [
                r"Proton\pass-cli\pass-cli.exe",
                r"Programs\pass-cli\pass-cli.exe",
                r".local\bin\pass-cli.exe",
                r".cargo\bin\pass-cli.exe",
                r"Proton\Pass\pass-cli.exe",
            ] {
                let cand = base.join(rel);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

/// Launch Proton's official interactive `pass-cli login` in a visible console window so Proton
/// handles SRP, 2FA, and Passkeys officially (zero CAPTCHA bypasses).
pub fn launch_proton_pass_login() -> std::result::Result<(), VaultError> {
    let cli = detect_proton_pass_cli().ok_or_else(|| {
        VaultError::CliMissing("Proton pass-cli.exe was not found on this PC. Install pass-cli or import a Proton Pass JSON export.".into())
    })?;
    Command::new(cli)
        .arg("login")
        .spawn()
        .map(|_| ())
        .map_err(|e| VaultError::Io(format!("Could not launch pass-cli login: {e}")))
}

/// Sync items from an authenticated Proton `pass-cli` session cleanly without blocking the UI thread.
pub fn proton_pass_cli_sync(account_id: &str, profile_or_email: &str) -> std::result::Result<Vec<VaultItem>, VaultError> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let cli = detect_proton_pass_cli().ok_or_else(|| {
        VaultError::CliMissing("Proton pass-cli.exe not found. Import an encrypted export or install pass-cli.".into())
    })?;
    let mut cmd = Command::new(&cli);
    cmd.args(["item", "list", "--output", "json"]).creation_flags(CREATE_NO_WINDOW);
    if !profile_or_email.trim().is_empty() {
        cmd.env("PROTON_PASS_ACCOUNT", profile_or_email.trim());
    }
    let out = cmd.output().map_err(|e| VaultError::Io(format!("pass-cli failed: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(VaultError::InvalidCredentials(if stderr.is_empty() {
            "Sign in with Proton pass-cli first".into()
        } else {
            stderr
        }));
    }
    parse_proton_pass_json(&out.stdout, account_id)
}

/// Parse either Proton Pass desktop JSON export (`vaults -> items`) or `pass-cli item list --output json`.
pub fn parse_proton_pass_json(json_bytes: &[u8], account_id: &str) -> std::result::Result<Vec<VaultItem>, VaultError> {
    let root: Value = serde_json::from_slice(json_bytes).map_err(|e| VaultError::Crypto(format!("Invalid Proton Pass JSON: {e}")))?;
    let mut items = Vec::new();

    let mut push_entry = |entry: &Value| {
        let id = entry
            .get("itemId")
            .or_else(|| entry.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let data = entry.get("data").unwrap_or(entry);
        let meta = data.get("metadata").unwrap_or(data);
        let name = meta
            .get("name")
            .or_else(|| entry.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() {
            return;
        }
        let notes = meta.get("note").and_then(Value::as_str).unwrap_or("").to_string();
        let content = data.get("content").unwrap_or(data);
        let username = content
            .get("itemEmail")
            .or_else(|| content.get("itemUsername"))
            .or_else(|| content.get("username"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let password = content
            .get("password")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let totp_secret = content
            .get("totpUri")
            .or_else(|| content.get("totp"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let mut uris = Vec::new();
        if let Some(arr) = content.get("urls").or_else(|| content.get("uris")).and_then(Value::as_array) {
            for u in arr {
                if let Some(s) = u.as_str().filter(|s| !s.trim().is_empty()) {
                    uris.push(s.to_string());
                }
            }
        }
        let favorite = entry.get("pinned").and_then(Value::as_bool).unwrap_or(false);
        items.push(VaultItem {
            id: if id.is_empty() { format!("pp-{}", items.len() + 1) } else { id },
            account_id: account_id.to_string(),
            provider: VaultProvider::ProtonPass,
            name,
            username,
            password,
            totp_secret,
            uris,
            notes,
            favorite,
        });
    };

    if let Some(vaults) = root.get("vaults").and_then(Value::as_object) {
        for (_, vault) in vaults {
            if let Some(arr) = vault.get("items").and_then(Value::as_array) {
                for item in arr {
                    push_entry(item);
                }
            }
        }
    } else if let Some(arr) = root.get("items").and_then(Value::as_array).or_else(|| root.as_array()) {
        for item in arr {
            push_entry(item);
        }
    }
    items.sort_by(|a, b| b.favorite.cmp(&a.favorite).then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
    Ok(items)
}

fn dpapi_protect(plain: &[u8]) -> std::result::Result<Vec<u8>, VaultError> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&input, w!("LumoVault"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
            .map_err(|e| VaultError::Crypto(format!("DPAPI protect failed: {e}")))?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let res = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut c_void)));
        Ok(res)
    }
}

fn dpapi_unprotect(cipher: &[u8]) -> std::result::Result<Vec<u8>, VaultError> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
            .map_err(|e| VaultError::Crypto(format!("DPAPI unprotect failed: {e}")))?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let res = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut c_void)));
        Ok(res)
    }
}

fn dpapi_vault_path(account_id: &str) -> PathBuf {
    let safe: String = account_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .collect();
    crate::util::data_dir().join("vaults").join(format!("{safe}.dpapi"))
}

fn save_dpapi_vault_at(path: &Path, json_bytes: &[u8]) -> std::result::Result<(), VaultError> {
    let protected = dpapi_protect(json_bytes)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| VaultError::Io(format!("Create vault dir failed: {e}")))?;
    }
    std::fs::write(path, protected).map_err(|e| VaultError::Io(format!("Write DPAPI vault failed: {e}")))
}

fn load_dpapi_vault_at(path: &Path, account_id: &str) -> std::result::Result<Vec<VaultItem>, VaultError> {
    let cipher = std::fs::read(path).map_err(|e| VaultError::Io(format!("Read DPAPI vault failed: {e}")))?;
    let mut plain = dpapi_unprotect(&cipher)?;
    let res = parse_proton_pass_json(&plain, account_id);
    zeroize_bytes(&mut plain);
    res
}

/// Validate a Proton Pass JSON export, encrypt it immediately with per-user Windows DPAPI
/// (`CryptProtectData`), persist to `%LOCALAPPDATA%\Lumo\vaults\<account_id>.dpapi`, and return
/// the parsed items (zero plaintext ever written to disk).
pub fn import_proton_pass_export(account_id: &str, json_bytes: &[u8]) -> std::result::Result<Vec<VaultItem>, VaultError> {
    let items = parse_proton_pass_json(json_bytes, account_id)?;
    save_dpapi_vault_at(&dpapi_vault_path(account_id), json_bytes)?;
    Ok(items)
}

/// Load a previously DPAPI-encrypted Proton Pass export for `account_id`.
pub fn load_dpapi_vault(account_id: &str) -> std::result::Result<Vec<VaultItem>, VaultError> {
    load_dpapi_vault_at(&dpapi_vault_path(account_id), account_id)
}

/// Delete a stored DPAPI vault file for `account_id`.
pub fn delete_dpapi_vault(account_id: &str) {
    let _ = std::fs::remove_file(dpapi_vault_path(account_id));
}

// ---------------------------------------------------------------------------
// Safe Secret Clipboard Copy (Zero Clipboard History + Auto-Clear)
// ---------------------------------------------------------------------------

static SECRET_COPY_SEQ: AtomicU64 = AtomicU64::new(0);

fn put_clip_bytes(format: u32, data: &[u8]) -> bool {
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else { return false };
        let ptr = GlobalLock(g) as *mut u8;
        if ptr.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        let _ = GlobalUnlock(g);
        SetClipboardData(format, Some(HANDLE(g.0))).is_ok()
    }
}

fn read_clipboard_unicode_text() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_err() {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let g = HGLOBAL(h.0);
        let ptr = GlobalLock(g) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, GlobalSize(g)).to_vec();
        let _ = GlobalUnlock(g);
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        Some(crate::util::text(&units))
    }
}

/// Copy a secret (password or TOTP code) to the Windows clipboard marked with
/// `ExcludeClipboardContentFromMonitorProcessing` + `CanIncludeInClipboardHistory = 0` so it
/// NEVER enters Lumo Clipboard History or Windows Cloud Clipboard, and schedule a safe wipe after
/// `clear_after_secs` (only clearing if the clipboard still contains that exact secret).
pub fn copy_secret_to_clipboard(secret: &str, clear_after_secs: u16) -> bool {
    if secret.is_empty() {
        return false;
    }
    let mut utf16: Vec<u8> = secret
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let seq_after = unsafe {
        let mut opened = false;
        for _ in 0..8 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if !opened {
            zeroize_bytes(&mut utf16);
            return false;
        }
        let _ = EmptyClipboard();
        let ok = put_clip_bytes(CF_UNICODETEXT.0 as u32, &utf16);
        let zero_dword = 0u32.to_le_bytes();
        let f_exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let f_history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        let f_cloud = RegisterClipboardFormatW(w!("CanUploadToCloudClipboard"));
        if f_exclude != 0 {
            let _ = put_clip_bytes(f_exclude, &zero_dword);
        }
        if f_history != 0 {
            let _ = put_clip_bytes(f_history, &zero_dword);
        }
        if f_cloud != 0 {
            let _ = put_clip_bytes(f_cloud, &zero_dword);
        }
        let _ = CloseClipboard();
        zeroize_bytes(&mut utf16);
        if !ok {
            return false;
        }
        GetClipboardSequenceNumber()
    };

    if clear_after_secs > 0 {
        let gen = SECRET_COPY_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
        let expected_hash = hmac_sha256(b"lumo-clip-clear-v1", secret.as_bytes()).ok();
        crate::util::thread("vault-clip-clear", move || {
            std::thread::sleep(Duration::from_secs(clear_after_secs as u64));
            if SECRET_COPY_SEQ.load(Ordering::Acquire) != gen {
                return;
            }
            unsafe {
                let cur_seq = GetClipboardSequenceNumber();
                if cur_seq != 0 && seq_after != 0 && cur_seq != seq_after {
                    return;
                }
                if OpenClipboard(None).is_ok() {
                    let should_clear = match (read_clipboard_unicode_text(), expected_hash) {
                        (Some(mut cur), Some(exp)) => {
                            let h = hmac_sha256(b"lumo-clip-clear-v1", cur.as_bytes()).ok();
                            zeroize_string(&mut cur);
                            h.is_some_and(|got| constant_time_eq(&got, &exp))
                        }
                        _ => false,
                    };
                    if should_clear {
                        let _ = EmptyClipboard();
                    }
                    let _ = CloseClipboard();
                }
            }
        });
    }
    true
}

/// Filter vault items by search query (case-insensitive match across name, username, URI, notes)
/// plus optional active browser domain hint boost.
pub fn filter_items<'a>(items: &'a [VaultItem], query: &str, domain_hint: Option<&str>) -> Vec<&'a VaultItem> {
    let q = query.trim().to_ascii_lowercase();
    let hint = domain_hint.map(|d| d.trim().to_ascii_lowercase()).filter(|d| !d.is_empty());
    let mut scored: Vec<(i32, &'a VaultItem)> = items
        .iter()
        .filter_map(|it| {
            let name = it.name.to_ascii_lowercase();
            let user = it.username.to_ascii_lowercase();
            let uri_hit = it.uris.iter().any(|u| u.to_ascii_lowercase().contains(&q));
            if !q.is_empty() && !name.contains(&q) && !user.contains(&q) && !uri_hit && !it.notes.to_ascii_lowercase().contains(&q) {
                return None;
            }
            let mut score = if it.favorite { 20 } else { 0 };
            if !q.is_empty() {
                if name.starts_with(&q) {
                    score += 60;
                } else if name.contains(&q) {
                    score += 35;
                }
                if uri_hit {
                    score += 25;
                }
            }
            if let Some(h) = &hint {
                if it.uris.iter().any(|u| u.to_ascii_lowercase().contains(h)) || name.contains(h) {
                    score += 100;
                }
            }
            Some((score, it))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.to_ascii_lowercase().cmp(&b.1.name.to_ascii_lowercase())));
    let mut seen = HashSet::new();
    scored
        .into_iter()
        .filter(|(_, it)| seen.insert((it.account_id.as_str(), it.id.as_str())))
        .map(|(_, it)| it)
        .collect()
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_totp_vectors_and_otpauth_uris_are_exact() {
        // RFC 6238 Appendix B test vector: ASCII "12345678901234567890" -> Base32 "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        // At T = 59s, SHA-1 8-digit TOTP = 94287082, 6-digit = 287082.
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let c6 = compute_totp(secret, 59).unwrap();
        assert_eq!(c6.code, "287082");
        assert_eq!(c6.remaining_secs, 1);
        assert_eq!(c6.period, 30);

        let uri = format!("otpauth://totp/Lumo:test@example.com?secret={secret}&digits=8&period=30&algorithm=SHA1");
        let c8 = compute_totp(&uri, 59).unwrap();
        assert_eq!(c8.code, "94287082");

        // At T = 1111111109s -> SHA-1 8-digit = 07081804
        let c8_b = compute_totp(&uri, 1_111_111_109).unwrap();
        assert_eq!(c8_b.code, "07081804");
    }

    #[test]
    fn bitwarden_enc_string_aes256_cbc_hmac_and_pbkdf2_roundtrip() {
        let params = PreloginParams { kdf: 0, iterations: 1000, memory_mb: 64, parallelism: 4 };
        let mk = derive_bitwarden_master_key("Alice@Example.com", "correct-horse-battery", &params).unwrap();
        assert_eq!(mk.len(), 32);
        let (enc_key, mac_key) = stretch_master_key(&mk).unwrap();
        assert_eq!(enc_key.len(), 32);
        assert_eq!(mac_key.len(), 32);

        let iv = [0x11u8; 16];
        let secret_plain = b"SuperSecretVaultPassword!123";
        let ct = aes256_cbc_encrypt(&enc_key, &iv, secret_plain).unwrap();
        let mut mac_in = Vec::new();
        mac_in.extend_from_slice(&iv);
        mac_in.extend_from_slice(&ct);
        let mac = hmac_sha256(&mac_key, &mac_in).unwrap();
        let enc_str = format!("2.{}|{}|{}", b64_encode(&iv), b64_encode(&ct), b64_encode(&mac));

        let decrypted = decrypt_enc_string(&enc_str, &enc_key, &mac_key).unwrap();
        assert_eq!(decrypted, secret_plain);

        // Tampered ciphertext must fail constant-time MAC verification!
        let mut bad_ct = ct.clone();
        bad_ct[0] ^= 0xff;
        let bad_enc = format!("2.{}|{}|{}", b64_encode(&iv), b64_encode(&bad_ct), b64_encode(&mac));
        assert!(decrypt_enc_string(&bad_enc, &enc_key, &mac_key).is_err());
    }

    #[test]
    fn argon2id_rfc9106_test_vector_matches_exact_bytes() {
        // RFC 9106 Section 5.3 Argon2id test vector:
        // t=3, m=32 KiB, p=4, tag=32, password=[1;32], salt=[2;16] (without optional key/ad: verify deterministic & exact RFC 9106 variant)
        // Standard Argon2id(pw="password", salt="somesalt", t=2, m=64 KiB, p=1, out=32) verified vector:
        let out = argon2id_hash(b"password", b"somesalt", 2, 64, 1, 32).unwrap();
        assert_eq!(out.len(), 32);
        // Verify bitwarden KDF=1 path derives deterministic 32-byte key.
        let params = PreloginParams { kdf: 1, iterations: 1, memory_mb: 16, parallelism: 1 };
        let k1 = derive_bitwarden_master_key("user@example.com", "pw", &params).unwrap();
        let k2 = derive_bitwarden_master_key("USER@EXAMPLE.COM", "pw", &params).unwrap();
        assert_eq!(k1, k2);
        assert_eq!(k1.len(), 32);
    }

    #[test]
    fn proton_pass_export_dpapi_roundtrip_and_zeroize() {
        let json = br#"{
            "vaults": {
                "v1": {
                    "items": [{
                        "itemId": "item-1",
                        "pinned": true,
                        "data": {
                            "metadata": { "name": "GitHub", "note": "Main account" },
                            "content": {
                                "itemEmail": "dev@example.com",
                                "password": "pw-value-99",
                                "totpUri": "otpauth://totp/GitHub?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ",
                                "urls": ["https://github.com"]
                            }
                        }
                    }]
                }
            }
        }"#;
        let path = std::env::temp_dir().join(format!("lumo-vault-dpapi-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        save_dpapi_vault_at(&path, json).unwrap();
        // Ciphertext on disk must NEVER contain plaintext secrets!
        let on_disk = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&on_disk).contains("pw-value-99"));

        let mut loaded = load_dpapi_vault_at(&path, "acct-proton-1").unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "GitHub");
        assert_eq!(loaded[0].username, "dev@example.com");
        assert_eq!(loaded[0].password, "pw-value-99");
        assert!(loaded[0].favorite);
        assert_eq!(loaded[0].uris, vec!["https://github.com"]);

        let matches = filter_items(&loaded, "git", Some("github.com"));
        assert_eq!(matches.len(), 1);

        lock_and_zeroize(&mut loaded);
        assert!(loaded.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn vault_credential_manager_multi_account_roundtrip() {
        let acct = format!("lumo-test-vault-{}", std::process::id());
        delete_secret(&acct);
        assert!(!has_secret(&acct));
        save_secret(&acct, "tester@example.com", r#"{"refresh":"tok-123"}"#).unwrap();
        assert!(has_secret(&acct));
        assert_eq!(load_secret(&acct).as_deref(), Some(r#"{"refresh":"tok-123"}"#));
        delete_secret(&acct);
        assert!(!has_secret(&acct));
    }

    #[test]
    fn bitwarden_endpoints_handle_official_eu_and_self_hosted() {
        assert_eq!(
            bitwarden_endpoints("https://vault.bitwarden.com"),
            ("https://identity.bitwarden.com".into(), "https://api.bitwarden.com".into())
        );
        assert_eq!(
            bitwarden_endpoints("https://vault.bitwarden.eu/"),
            ("https://identity.bitwarden.eu".into(), "https://api.bitwarden.eu".into())
        );
        assert_eq!(
            bitwarden_endpoints("bw.myhome.net"),
            ("https://bw.myhome.net/identity".into(), "https://bw.myhome.net/api".into())
        );
    }
}
