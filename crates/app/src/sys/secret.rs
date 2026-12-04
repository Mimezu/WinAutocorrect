//! Data at rest encrypted with Windows DPAPI for the current user (Mosaic's `sys/secret.rs`,
//! on bytes): only this Windows account on this machine can decrypt `learned.dat`.

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
}

unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if out.pbData.is_null() {
        return Vec::new();
    }
    // SAFETY: the blob of a succeeded CryptProtect/UnprotectData: cbData bytes at pbData,
    // LocalAlloc'd, copied before LocalFree.
    unsafe {
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        v
    }
}

pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(&blob(plain), windows::core::w!("WinAutocorrect"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        Some(take(out))
    }
}

pub fn unprotect(enc: &[u8]) -> Option<Vec<u8>> {
    if enc.is_empty() {
        return None;
    }
    unsafe {
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&blob(enc), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        Some(take(out))
    }
}

/// The cipher the store uses on Windows.
pub struct Dpapi;

impl crate::store::Cipher for Dpapi {
    fn protect(&self, plain: &[u8]) -> Option<Vec<u8>> {
        protect(plain)
    }
    fn unprotect(&self, enc: &[u8]) -> Option<Vec<u8>> {
        unprotect(enc)
    }
}

#[cfg(test)]
mod tests {
    /// DPAPI with UI_FORBIDDEN: no window, no prompt.
    #[test]
    fn roundtrip() {
        let e = super::protect(b"s3cret words").unwrap();
        assert!(!e.is_empty() && !e.windows(6).any(|w| w == b"s3cret"));
        assert_eq!(super::unprotect(&e).as_deref(), Some(&b"s3cret words"[..]));
        assert_eq!(super::unprotect(b"garbage"), None);
    }
}
