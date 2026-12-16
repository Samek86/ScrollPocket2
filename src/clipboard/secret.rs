//! Private clipboard text is sealed with Windows DPAPI (per user account)
//! before it touches the disk; another account or PC can't read it.

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

const PREFIX: &str = "dpapi:";

fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
}

fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        v
    }
}

/// Encrypts `bytes` for the current Windows user (`on`), or decrypts them
/// again; `None` if Windows refuses.
pub fn protect(bytes: &[u8], on: bool) -> Option<Vec<u8>> {
    let input = blob(bytes);
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if on {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    }
    .ok()?;
    Some(take(out))
}

/// `bytes` (a private picture's PNG), encrypted for the current Windows
/// user; `None` if Windows refuses, in which case the caller must not
/// write the plain bytes anywhere.
pub fn seal_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    protect(bytes, true)
}

/// Decrypts what `seal_bytes` made; `None` for anything else or another
/// user's data.
pub fn unseal_bytes(sealed: &[u8]) -> Option<Vec<u8>> {
    protect(sealed, false)
}

/// `text`, encrypted for the current Windows user, as text again.
pub fn seal(text: &str) -> Option<String> {
    let bytes = protect(text.as_bytes(), true)?;
    Some(format!("{PREFIX}{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

/// Whether `text` has the shape `seal` produces. This does not prove the
/// current user can decrypt it.
pub fn is_sealed(text: &str) -> bool {
    text.strip_prefix(PREFIX).is_some_and(|hex| {
        !hex.is_empty()
            && hex.len() % 2 == 0
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Decrypts what `seal` made; `None` for anything else or another user's data.
pub fn unseal(sealed: &str) -> Option<String> {
    let hex = sealed.strip_prefix(PREFIX)?;
    if hex.len() % 2 != 0 {
        return None;
    }
    let bytes: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect::<Option<_>>()?;
    String::from_utf8(protect(&bytes, false)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_round_trips_and_hides_the_text() {
        let s = seal("hunter2").unwrap();
        assert!(s.starts_with(PREFIX));
        assert!(!s.contains("hunter2"));
        assert_eq!(unseal(&s).as_deref(), Some("hunter2"));
    }

    #[test]
    fn sealed_bytes_round_trip_and_hide_the_picture() {
        let png = b"\x89PNG\r\n\x1a\nsecret-picture-bytes";
        let sealed = seal_bytes(png).unwrap();
        assert!(!sealed.windows(6).any(|w| w == b"secret".as_slice()));
        assert!(!sealed.starts_with(b"\x89PNG"));
        assert_eq!(unseal_bytes(&sealed).as_deref(), Some(&png[..]));
        assert_eq!(unseal_bytes(png), None, "plain bytes are not a sealed picture");
    }

    #[test]
    fn unseal_rejects_tampered_or_plain_text() {
        assert_eq!(unseal("hunter2"), None);
        assert_eq!(unseal("dpapi:zz"), None);
        let mut s = seal("x").unwrap();
        // Always a different last byte (it can already be 00).
        let tail = if s.ends_with("00") { "ff" } else { "00" };
        s.replace_range(s.len() - 2.., tail);
        assert_eq!(unseal(&s), None);
    }
}
