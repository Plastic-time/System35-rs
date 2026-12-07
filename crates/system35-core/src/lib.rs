//! Core of a Rust reimplementation of AliceSoft's System 3.5 engine.
//!
//! This crate reads the files a player already owns: ALD archives, SCO
//! scenario pages. It depends only on the
//! standard library and never touches windows, GPUs, audio devices or the
//! file system layout of a particular platform. Hosts supply those through
//! traits.
//!
//! Nothing here contains game data. Tests use synthetic fixtures.

#![forbid(unsafe_code)]

pub mod ald;
pub mod asd;
pub mod audio;
pub mod image;
pub mod iso9660;
pub mod sco;
pub mod vm;
