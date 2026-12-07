//! Read the built-in wait marker from the player's matching runtime.
//! No executable code is loaded or run.

use sha2::{Digest, Sha256};

use crate::Error;

/// The supported Japanese runtime keeps EC9D at DATA RVA 0x3125C.
/// Its full build identity is checked before reading the fixed file offset.
pub fn wait_marker(executable: &[u8]) -> Result<[u8; 32], Error> {
    const IDENTITY: [u8; 32] = [
        0xac, 0x99, 0xfb, 0xcd, 0x47, 0xae, 0x1a, 0xd1, 0xf8, 0xa6, 0xd1, 0x6f, 0x55, 0xe7, 0x6d,
        0x8c, 0xa9, 0x03, 0xec, 0xc2, 0x0f, 0x61, 0x72, 0xdd, 0xb7, 0x05, 0x8b, 0x38, 0x22, 0xb0,
        0x18, 0x11,
    ];
    if executable.len() != 274432 || Sha256::digest(executable)[..] != IDENTITY {
        return Err(Error::Unsupported("wait marker runtime build"));
    }
    let mut marker = [0; 32];
    marker.copy_from_slice(&executable[0x1dc5c..0x1dc7c]);
    Ok(marker)
}

/// Resource templates and ANSI strings are read from the same pinned runtime
/// as the marker. This retains the player's original menus and dialog data
/// without copying those resources into the engine distribution.
#[derive(Debug)]
pub struct Ui {
    menu: Vec<u16>,
    fullscreen_menu: Vec<u16>,
    fixed_menu: Vec<u16>,
    staff_dialog: Vec<u32>,
    icon: Vec<u8>,
    about: Vec<u8>,
    quit: Vec<u8>,
    staff_label: Vec<u8>,
    staff_pages: Vec<Vec<u8>>,
    capture_success: Vec<u8>,
    capture_error: Vec<u8>,
}
impl Ui {
    pub fn menu_template(&self, mode: u16) -> &[u16] {
        match mode {
            114 => &self.fullscreen_menu,
            115 => &self.fixed_menu,
            _ => &self.menu,
        }
    }
    pub fn staff_template(&self) -> &[u32] {
        &self.staff_dialog
    }
    pub fn icon(&self) -> &[u8] {
        &self.icon
    }
    pub fn about(&self) -> &[u8] {
        &self.about
    }
    pub fn quit(&self) -> &[u8] {
        &self.quit
    }
    pub fn staff_label(&self) -> &[u8] {
        &self.staff_label
    }
    pub fn staff_pages(&self) -> &[Vec<u8>] {
        &self.staff_pages
    }
    pub fn capture_text(&self, success: bool) -> &[u8] {
        if success {
            &self.capture_success
        } else {
            &self.capture_error
        }
    }
}
#[derive(Debug)]
pub struct Assets {
    pub marker: [u8; 32],
    pub ui: Ui,
}
pub fn assets(executable: &[u8]) -> Result<Assets, Error> {
    let marker = wait_marker(executable)?;
    let text = |at: usize| {
        let end = executable[at..].iter().position(|&b| b == 0).unwrap_or(0);
        executable[at..=at + end].to_vec()
    };
    let menu = |at| {
        executable[at..at + 644]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect()
    };
    let mut dialog = executable[0x41ea8..0x41f0e].to_vec();
    dialog.resize(104, 0);
    Ok(Assets {
        marker,
        ui: Ui {
            menu: menu(0x410a8),
            fullscreen_menu: menu(0x41650),
            fixed_menu: menu(0x418d4),
            staff_dialog: dialog
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
            icon: executable[0x3fc50..0x3ff38].to_vec(),
            about: text(0x1ccb0),
            quit: text(0x1d24d),
            staff_label: text(0x1d25c),
            staff_pages: [0x1cd21, 0x1cd68, 0x1cea9, 0x1d09a, 0x1d1d9]
                .into_iter()
                .map(text)
                .collect(),
            capture_success: text(0x1d23b),
            capture_error: text(0x1d244),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wait_marker_rejects_truncation_other_builds_and_matching_sizes_with_wrong_bytes() {
        for bytes in [vec![], vec![0; 274431], vec![0; 274432], vec![0; 274433]] {
            assert!(matches!(
                wait_marker(&bytes),
                Err(Error::Unsupported("wait marker runtime build"))
            ));
        }
    }
    #[test]
    fn supplied_runtime_pins_the_marker_identity() {
        let Some(path) = std::env::var_os("SYSTEM35_RUNTIME") else {
            eprintln!("SKIP wait marker identity: SYSTEM35_RUNTIME is not set");
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let marker = wait_marker(&bytes).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(marker)),
            "cc3f0ca6a6d251210351900f1c0df437dde86395ca476edb6f444cccd4dc8dbb"
        );
    }
}
