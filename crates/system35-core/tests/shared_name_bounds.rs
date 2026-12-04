use std::io::Cursor;
use system35_core::ald::{Archive, Error};

mod support;
use support::set_pointer;

#[test]
fn shared_name_suffixes_enforce_empty_and_termination_boundaries() {
    let first_header = 512;
    let second_header = 768;
    // Nonzero metadata lets the first name span the second header.
    let first_size = 0x0202_0202;
    let second_size = 0x0101_0101;
    let second_name = second_header + 16;
    let second_end = second_header + second_size;
    for (terminator, valid) in [
        (second_name, false),
        (second_name + 1, true),
        (second_end - 1, true),
        (second_end, false),
        (second_end + 1, false),
    ] {
        let mut bytes = vec![0; first_header + first_size + second_size];
        bytes[first_header + 16..terminator].fill(b'n');
        set_pointer(&mut bytes, 0, 256);
        set_pointer(&mut bytes, 1, first_header);
        set_pointer(&mut bytes, 2, second_header);
        bytes[256..262].copy_from_slice(&[1, 1, 0, 1, 2, 0]);
        for (at, size) in [(first_header, first_size), (second_header, second_size)] {
            bytes[at..at + 4].copy_from_slice(&(size as u32).to_le_bytes());
            bytes[at + 4..at + 8].copy_from_slice(&(second_size as u32).to_le_bytes());
            bytes[at + 8..at + 16].fill(1);
        }
        let result = Archive::open(Cursor::new(bytes), 1);
        if valid {
            let archive = result.unwrap();
            let entries: Vec<_> = archive.entries().collect();
            assert_eq!(entries[1].raw_name().len(), terminator - second_name);
            assert!(std::ptr::eq(
                entries[1].raw_name().as_ptr(),
                entries[0].raw_name().as_ptr().wrapping_add(256)
            ));
        } else {
            assert!(matches!(
                result,
                Err(Error::Entry {
                    link: 1,
                    reason: "empty or unterminated name"
                })
            ));
        }
    }
}
