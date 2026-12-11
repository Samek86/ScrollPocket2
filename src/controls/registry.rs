//! Windows' own switches that are values in the user's registry.

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_BINARY, REG_DWORD, REG_VALUE_TYPE, RegSetKeyValueW};
use windows::core::PCWSTR;

pub fn write_number(key: PCWSTR, name: PCWSTR, v: u32) -> Result<(), String> {
    write(key, name, REG_DWORD, &v.to_le_bytes())
}

pub fn write_bytes(key: PCWSTR, name: PCWSTR, v: &[u8]) -> Result<(), String> {
    write(key, name, REG_BINARY, v)
}

fn write(key: PCWSTR, name: PCWSTR, kind: REG_VALUE_TYPE, v: &[u8]) -> Result<(), String> {
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, kind.0, Some(v.as_ptr().cast()), v.len() as u32) };
    r.ok().map_err(|e| e.message().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{RRF_RT_ANY, RegDeleteTreeW, RegGetValueW};
    use windows::core::w;

    #[test]
    fn writes_numbers_and_bytes() {
        let key = w!(r"Software\ScrollPocket2 test $a.b");
        let read = |name| {
            let (mut buf, mut len, mut kind) = ([0u8; 64], 64u32, REG_VALUE_TYPE(0));
            unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_ANY, Some(&mut kind), Some(buf.as_mut_ptr().cast()), Some(&mut len)) }.ok().unwrap();
            (kind, buf[..len as usize].to_vec())
        };
        for (kind, v) in [(REG_DWORD, vec![1, 0, 0, 0]), (REG_DWORD, vec![0, 0, 0, 0x80]), (REG_BINARY, vec![0x43, 0, 0xFF, 1]), (REG_BINARY, vec![7; 43])] {
            write(key, w!("value"), kind, &v).unwrap();
            assert_eq!(read(w!("value")), (kind, v));
        }
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key) }.ok().unwrap();
    }
}
