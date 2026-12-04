#![allow(dead_code)]

pub fn set_pointer(bytes: &mut [u8], index: usize, offset: usize) {
    assert_eq!(offset % 256, 0);
    let pointer = (offset as u32 / 256).to_le_bytes();
    bytes[index * 3..index * 3 + 3].copy_from_slice(&pointer[..3]);
}

pub fn fixture(
    volume: u8,
    records: &[(&[u8], &[u8])],
    links: &[(u8, u16)],
    footer: bool,
) -> Vec<u8> {
    let link_start = ((records.len() + 2) * 3).next_multiple_of(256);
    let data_start = link_start + (links.len() * 3).max(1).next_multiple_of(256);
    let mut bytes = vec![0; data_start];
    set_pointer(&mut bytes, 0, link_start);
    set_pointer(&mut bytes, 1, data_start);
    for (index, &(slot, entry)) in links.iter().enumerate() {
        let at = link_start + index * 3;
        bytes[at] = slot;
        bytes[at + 1..at + 3].copy_from_slice(&entry.to_le_bytes());
    }
    for (index, &(name, data)) in records.iter().enumerate() {
        let at = bytes.len();
        let header_size = (17 + name.len()).next_multiple_of(16);
        bytes.extend((header_size as u32).to_le_bytes());
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(123456789u64.to_le_bytes());
        bytes.extend(name);
        bytes.resize(at + header_size, 0);
        bytes.extend(data);
        bytes.resize(bytes.len().next_multiple_of(256), 0);
        let end = bytes.len();
        set_pointer(&mut bytes, index + 2, end);
    }
    if footer {
        bytes.extend(b"NL\x01\0");
        bytes.extend(16u32.to_le_bytes());
        bytes.push(volume);
        bytes.extend((records.len() as u16).to_le_bytes());
        bytes.extend([0; 5]);
    }
    bytes
}
