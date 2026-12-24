#![windows_subsystem = "windows"]
// Modules are wired up task by task; remove this allow in Task 17.
#![allow(dead_code)]

mod app;
mod autostart;
mod bridge;
mod calendar;
mod capture;
mod clipboard;
mod clock;
mod controls;
mod notes;
mod config;
mod events;
mod favorites;
mod kept;
mod layout;
mod i18n;
mod import;
mod html;
mod log;
mod monitors;
mod net;
mod panels;
mod settings;
mod shelf;
mod sticky;
mod storage;
mod support;
mod popups;
mod presence;
mod preview;
mod render;
mod taskmgr;
mod team;
mod team_sync;
mod texttemplate;
mod timer;
mod todo;
mod tools;
mod train;
mod ui;
mod update;
mod weather;
mod window;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowW, GetMessageW, IDNO, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION,
    MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_RESULT, MessageBoxW, MSG, PostMessageW, TranslateMessage,
};
use windows::System::DispatcherQueueController;
use windows::core::{HSTRING, PCWSTR, Result, w};

fn main() {
    if let Err(e) = run() {
        log::debug(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}

/// What windows with glass need on their thread. Keep it while they are there.
pub fn ui_thread() -> Result<DispatcherQueueController> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        // Drag-out of clipboard items needs OLE on the UI thread.
        windows::Win32::System::Ole::OleInitialize(None)?;
        // The compositor needs a DispatcherQueue on this (UI) thread.
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
    }
}

fn run() -> Result<()> {
    // `ScrollPocket2.exe --settings` opens the Settings window.
    let args: Vec<String> = std::env::args().collect();
    let settings = args.iter().any(|a| a == "--settings");
    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\ScrollPocket2.Personal.SingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(window::overlay::CLASS_NAME, None) {
                let _ = PostMessageW(Some(existing), events::WM_APP_SHOW, WPARAM(settings as usize), LPARAM(0));
            }
            return Ok(());
        }

        storage::migrate_legacy_data();
        let _queue = ui_thread()?;

        let hwnd = window::overlay::create()?;
        let (tx, rx) = events::EventSender::new(hwnd);
        let (cfg, cfg_err) = app::load_startup_config();
        if let Some(e) = cfg_err {
            log::debug(&e.to_string());
        }
        let language = cfg.language;
        let first_gen_declined = cfg.first_gen_import_declined;
        let app = app::App::new(cfg, tx, rx, mutex)?;
        window::overlay::attach(hwnd, Box::new(app));
        if settings {
            let _ = PostMessageW(Some(hwnd), events::WM_APP_SHOW, WPARAM(1), LPARAM(0));
        }

        // フォルダーの走査と確認は UI スレッドを止めない。
        net::spawn("first-gen-detect", move || {
            let data_root = config::data_dir();
            let Some(source) = import::detect_first_gen_import(&data_root, first_gen_declined) else {
                return;
            };
            let answer = ask_first_gen_import(language);
            if answer == IDYES {
                match import::import_backup(&source, &data_root) {
                    Ok(report) => log::debug(&format!(
                        "first-gen import finished: {} files, backup {}",
                        report.total_files,
                        report.backup_dir.display()
                    )),
                    Err(e) => log::debug(&format!("first-gen import failed: {e}")),
                }
            } else if answer == IDNO {
                if let Err(e) = settings::edit::save_key("", import::FIRST_GEN_DECLINED_KEY, "true") {
                    log::debug(&format!("first-gen import choice was not saved: {e}"));
                }
            } else {
                log::debug("first-gen import question could not be shown");
            }
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

/// 初代データの取り込みを確認する。既定の言語は日本語。
fn ask_first_gen_import(language: i18n::Language) -> MESSAGEBOX_RESULT {
    let title = HSTRING::from(i18n::text_in(language, i18n::key::FIRST_GEN_IMPORT_TITLE));
    let message = HSTRING::from(i18n::text_in(language, i18n::key::FIRST_GEN_IMPORT_MESSAGE));
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        )
    }
}
