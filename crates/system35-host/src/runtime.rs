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
