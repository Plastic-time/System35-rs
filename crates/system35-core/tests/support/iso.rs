#![allow(dead_code)]

pub fn number32(out: &mut [u8], value: u32) {
    out[..4].copy_from_slice(&value.to_le_bytes());
    out[4..8].copy_from_slice(&value.to_be_bytes());
}
pub fn number16(out: &mut [u8], value: u16) {
    out[..2].copy_from_slice(&value.to_le_bytes());
    out[2..4].copy_from_slice(&value.to_be_bytes());
}
pub fn record(name: &[u8], block: u32, size: u32, directory: bool) -> Vec<u8> {
    let mut out = vec![0; 33 + name.len() + usize::from(name.len().is_multiple_of(2))];
    out[0] = out.len() as u8;
    number32(&mut out[2..10], block);
    number32(&mut out[10..18], size);
    out[25] = u8::from(directory) * 2;
    number16(&mut out[28..32], 1);
    out[32] = name.len() as u8;
    out[33..33 + name.len()].copy_from_slice(name);
    out
}
pub fn directory(image: &mut [u8], block: usize, records: &[Vec<u8>]) {
    let mut at = block * 2048;
    for record in records {
        if at % 2048 + record.len() > 2048 {
            at = (at / 2048 + 1) * 2048;
        }
        image[at..at + record.len()].copy_from_slice(record);
        at += record.len();
    }
}
pub fn name(text: &str, joliet: bool) -> Vec<u8> {
    if joliet {
        text.encode_utf16().flat_map(u16::to_be_bytes).collect()
    } else {
        text.as_bytes().to_vec()
    }
}
pub fn image(files: &[(&[u8], &[u8])], joliet: bool) -> Vec<u8> {
    let blocks = 24
        + files
            .iter()
            .map(|(_, data)| data.len().div_ceil(2048))
            .sum::<usize>();
    let mut image = vec![0; blocks * 2048];
    descriptor(&mut image[16 * 2048..17 * 2048], 1, blocks as u32, 20);
    let end = if joliet {
        descriptor(&mut image[17 * 2048..18 * 2048], 2, blocks as u32, 20);
        18
    } else {
        17
    };
    image[end * 2048] = 255;
    image[end * 2048 + 1..end * 2048 + 7].copy_from_slice(b"CD001\x01");
    directory(
        &mut image,
        20,
        &[
            record(&[0], 20, 2048, true),
            record(&[1], 20, 2048, true),
            record(&name("GAMEDATA", joliet), 21, 2048, true),
        ],
    );
    let mut records = vec![record(&[0], 21, 2048, true), record(&[1], 20, 2048, true)];
    let mut at = 24;
    for (name, data) in files {
        records.push(record(name, at as u32, data.len() as u32, false));
        image[at * 2048..at * 2048 + data.len()].copy_from_slice(data);
        at += data.len().div_ceil(2048);
    }
    directory(&mut image, 21, &records);
    image
}
pub fn descriptor(out: &mut [u8], kind: u8, blocks: u32, root: u32) {
    out[0] = kind;
    out[1..7].copy_from_slice(b"CD001\x01");
    number32(&mut out[80..88], blocks);
    number16(&mut out[120..124], 1);
    number16(&mut out[124..128], 1);
    number16(&mut out[128..132], 2048);
    if kind == 2 {
        out[88..91].copy_from_slice(b"%/@");
    }
    out[156..190].copy_from_slice(&record(&[0], root, 2048, true));
}
pub fn raw(cooked: &[u8], leading: usize, audio: usize) -> Vec<u8> {
    let mut out = vec![0x55; (leading + cooked.len() / 2048 + audio) * 2352];
    for (i, block) in cooked.as_chunks::<2048>().0.iter().enumerate() {
        let at = (leading + i) * 2352;
        out[at..at + 16].fill(0);
        out[at + 15] = 1;
        out[at + 16..at + 2064].copy_from_slice(block);
    }
    out
}
