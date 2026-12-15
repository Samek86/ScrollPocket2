//! Memo tab. Notes are Markdown files in the first generation's MemoVault:
//! folders are groups (and can nest), deleted files and folders go to
//! `.trash`, and `Config\MemoSetting.yaml` keeps its settings.
//!
//! `vault` owns the files, `settings` the YAML, `markdown` the small preview
//! reader, and `panel` the tree/editor UI.

pub mod markdown;
pub mod mermaid;
pub mod migration;
pub mod panel;
pub mod settings;
pub mod share;
pub mod vault;
pub mod watch;
pub mod workfolder;

#[allow(unused_imports)]
pub use panel::{MemoPanel, NoteAction, NotesPanel};
#[allow(unused_imports)]
pub use settings::{MemoSetting, MemoSettings};
#[allow(unused_imports)]
pub use vault as memo_vault;
