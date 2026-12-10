//! Windows' settings pages, under their names and what people call them.

pub struct Page {
    pub name: &'static str,
    /// Other words for it, with commas between.
    pub also: &'static str,
    pub address: &'static str,
}

const fn page(name: &'static str, also: &'static str, address: &'static str) -> Page {
    Page { name, also, address }
}

pub const PAGES: &[Page] = &[
    page("Settings", "windows settings,control panel", "ms-settings:"),
    page("Display", "screen,resolution,scale,monitor", "ms-settings:display"),
    page("Night light", "blue light,warm", "ms-settings:nightlight"),
    page("Sound", "volume,speakers,audio,output", "ms-settings:sound"),
    page("Microphone", "mic,input,recording", crate::taskbar::tray::MIC_SETTINGS),
    page("Volume mixer", "app volume", "ms-settings:apps-volume"),
    page("Notifications", "do not disturb,focus", "ms-settings:notifications"),
    page("Power and battery", "sleep,energy saver,power mode", "ms-settings:powersleep"),
    page("Storage", "disk space,free up,clean", "ms-settings:storagesense"),
    page("Multitasking", "snap,desktops,alt tab", "ms-settings:multitasking"),
    page("Clipboard settings", "clipboard history", "ms-settings:clipboard"),
    page("Remote Desktop", "rdp", "ms-settings:remotedesktop"),
    page("About this PC", "pc name,version,ram,processor,specs", "ms-settings:about"),
    page("Bluetooth and devices", "bluetooth,headphones,pair", "ms-settings:bluetooth"),
    page("Printers and scanners", "print,scan", "ms-settings:printers"),
    page("Mouse", "pointer speed,scroll", "ms-settings:mousetouchpad"),
    page("Touchpad", "gestures,trackpad", "ms-settings:devices-touchpad"),
    page("Typing", "keyboard,autocorrect", "ms-settings:typing"),
    page("Camera", "webcam", "ms-settings:camera"),
    page("Network and internet", "internet,ethernet", "ms-settings:network-status"),
    page("Wi-Fi", "wifi,wireless", "ms-settings:network-wifi"),
    page("VPN", "", "ms-settings:network-vpn"),
    page("Mobile hotspot", "tethering,share internet", "ms-settings:network-mobilehotspot"),
    page("Airplane mode", "flight mode", "ms-settings:network-airplanemode"),
    page("Data usage", "", "ms-settings:datausage"),
    page("Background", "wallpaper,desktop picture", "ms-settings:personalization-background"),
    page("Colors", "dark mode,light mode,accent,transparency", "ms-settings:colors"),
    page("Themes", "desktop icons", "ms-settings:themes"),
    page("Lock screen", "screen saver", "ms-settings:lockscreen"),
    page("Start settings", "start menu", "ms-settings:personalization-start"),
    page("Taskbar settings", "taskbar", "ms-settings:taskbar"),
    page("Fonts", "typeface", "ms-settings:fonts"),
    page("Installed apps", "uninstall,remove app,programs", "ms-settings:appsfeatures"),
    page("Default apps", "default browser,open with", "ms-settings:defaultapps"),
    page("Startup apps", "autostart,open at sign in", "ms-settings:startupapps"),
    page("Your info", "account,profile picture", "ms-settings:yourinfo"),
    page("Sign-in options", "password,pin,fingerprint,face", "ms-settings:signinoptions"),
    page("Date and time", "clock,time zone", "ms-settings:dateandtime"),
    page("Language and region", "keyboard language", "ms-settings:regionlanguage"),
    page("Game Mode", "gaming", "ms-settings:gaming-gamemode"),
    page("Accessibility", "ease of access", "ms-settings:easeofaccess"),
    page("Text size", "bigger text", "ms-settings:easeofaccess-display"),
    page("Magnifier", "zoom", "ms-settings:easeofaccess-magnifier"),
    page("Privacy and security", "permissions", "ms-settings:privacy"),
    page("Windows Security", "virus,antivirus,defender,firewall", "windowsdefender:"),
    page("Location", "gps", "ms-settings:privacy-location"),
    page("Windows Update", "updates", "ms-settings:windowsupdate"),
    page("Recovery", "reset this pc", "ms-settings:recovery"),
    page("Troubleshoot", "fix problems", "ms-settings:troubleshoot"),
    page("Activation", "product key,license", "ms-settings:activation"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_a_name_and_an_address_of_its_own() {
        let mut seen = std::collections::HashSet::new();
        for p in PAGES {
            assert!(!p.name.is_empty() && p.address.contains(':'), "{}", p.name);
            assert!(seen.insert(p.address), "{} twice", p.address);
            assert!(p.also.is_empty() || p.also.split(',').all(|w| !w.trim().is_empty() && w.trim() == w), "{}", p.name);
        }
    }
}
