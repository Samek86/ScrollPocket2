pub mod device;
pub mod image;
pub mod island;
pub mod shoulder;

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

use crate::config::Rgba;

/// Tint opacity for glass when Windows draws no blur behind it.
const GLASS_NO_BLUR_ALPHA: u8 = 0xAC;

/// Windows' "Transparency effects" switch (Settings > Personalisation >
/// Colours). When it is off, Windows draws every blur as a flat colour.
pub fn transparency_enabled() -> bool {
    let mut v = 1u32;
    let mut len = size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut v as *mut u32).cast()),
            Some(&mut len),
        )
    };
    r.is_err() || v != 0
}

/// The glass tint to use. With Windows' transparency effects off there is no
/// blur behind it, so the tint gets denser to keep text readable.
pub fn glass_tint(tint: Rgba, blur: bool) -> Rgba {
    if blur { tint } else { Rgba(tint.0, tint.1, tint.2, tint.3.max(GLASS_NO_BLUR_ALPHA)) }
}


#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn tint_gets_denser_without_blur() {
        let t = Rgba(0x1C, 0x1C, 0x1E, 0x99);
        assert_eq!(glass_tint(t, true), t);
        assert_eq!(glass_tint(t, false), Rgba(0x1C, 0x1C, 0x1E, GLASS_NO_BLUR_ALPHA));
        assert_eq!(glass_tint(Rgba(1, 2, 3, 0xFF), false).3, 0xFF);
    }
}
pub mod picture;
