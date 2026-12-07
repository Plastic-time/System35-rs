//! The player executable: the same commands as `system35`, built for the
//! Windows GUI subsystem so that double-clicking it opens no console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

include!("app.rs");
