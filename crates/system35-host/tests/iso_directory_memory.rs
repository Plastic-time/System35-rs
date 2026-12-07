//! Parsing a disc directory tree must stay within a small multiple of the
//! image, however deep the tree and however long its names. This binary
//! counts live heap bytes, so the check does not depend on timing.
// A counting global allocator is the only way to observe peak heap here.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use system35_core::iso9660::Image;

#[path = "../../system35-core/tests/support/iso.rs"]
mod fixture;

struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(bytes: usize) {
    if COUNTING.load(Ordering::Relaxed) {
        let live = LIVE.fetch_add(bytes, Ordering::Relaxed) + bytes;
        PEAK.fetch_max(live, Ordering::Relaxed);
    }
}
fn shrink(bytes: usize) {
    if COUNTING.load(Ordering::Relaxed) {
        LIVE.fetch_sub(bytes.min(LIVE.load(Ordering::Relaxed)), Ordering::Relaxed);
    }
}

// SAFETY: every method forwards to the system allocator with the same
// arguments; counting does not touch the allocation.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grow(layout.size());
        // SAFETY: forwarded unchanged to the system allocator.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        shrink(layout.size());
        // SAFETY: forwarded unchanged to the system allocator.
        unsafe { System.dealloc(pointer, layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        grow(size);
        shrink(layout.size());
        // SAFETY: forwarded unchanged to the system allocator.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn a_deep_tree_of_long_names_parses_within_a_small_multiple_of_the_image() {
    // Thirty nested directories with the longest primary names, then a large
    // leaf directory of files with the same names. Copying the full path into
    // every entry would cost about thirty times the leaf directory.
    const NESTED: usize = 30;
    const LEAF_BLOCKS: usize = 2048;
    let long = vec![b'A'; 221];
    let first = 19;
    let leaf = first + NESTED;
    let blocks = leaf + LEAF_BLOCKS;
    let mut image = vec![0; blocks * 2048];
    fixture::descriptor(&mut image[16 * 2048..17 * 2048], 1, blocks as u32, 18);
    image[17 * 2048] = 255;
    image[17 * 2048 + 1..17 * 2048 + 7].copy_from_slice(b"CD001\x01");
    let mut parent = 18;
    for level in 0..=NESTED {
        let block = if level == 0 { 18 } else { first + level - 1 };
        let child = first + level;
        let mut records = vec![
            fixture::record(&[0], block as u32, 2048, true),
            fixture::record(&[1], parent as u32, 2048, true),
        ];
        let size = if child == leaf {
            LEAF_BLOCKS * 2048
        } else {
            2048
        };
        records.push(fixture::record(&long, child as u32, size as u32, true));
        fixture::directory(&mut image, block, &records);
        parent = block;
    }
    let mut records = vec![
        fixture::record(&[0], leaf as u32, (LEAF_BLOCKS * 2048) as u32, true),
        fixture::record(&[1], (leaf - 1) as u32, 2048, true),
    ];
    // Eight 254-byte records fill each 2048-byte block.
    records.extend((0..LEAF_BLOCKS * 8 - 2).map(|_| fixture::record(&long, 0, 0, false)));
    fixture::directory(&mut image, leaf, &records);

    let size = image.len();
    let mut reader = Cursor::new(image);
    COUNTING.store(true, Ordering::Relaxed);
    let parsed = Image::read(&mut reader).unwrap();
    COUNTING.store(false, Ordering::Relaxed);
    let peak = PEAK.load(Ordering::Relaxed);
    assert_eq!(parsed.entries.len(), NESTED + 1 + LEAF_BLOCKS * 8 - 2);
    let last = parsed.entries.len() - 1;
    assert_eq!(parsed.path(last).len(), NESTED + 2);
    assert!(
        peak <= 4 * size,
        "peak heap {peak} bytes for a {size}-byte image"
    );
}
