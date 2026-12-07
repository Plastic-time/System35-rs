//! A long compressed track must decode in linear time. This binary counts the
//! bytes a reallocation may copy, so the check does not depend on timing.
// A counting global allocator is the only way to observe reallocation here.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use system35_host::music::MusicLibrary;

#[path = "fixtures/music.rs"]
#[allow(dead_code)]
mod fixtures;

struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static MOVED: AtomicU64 = AtomicU64::new(0);

// SAFETY: every method forwards to the system allocator with the same
// arguments; counting does not touch the allocation.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged to the system allocator.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: forwarded unchanged to the system allocator.
        unsafe { System.dealloc(pointer, layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            MOVED.fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        // SAFETY: forwarded unchanged to the system allocator.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn a_long_compressed_track_grows_its_pcm_buffer_geometrically() {
    let directory = std::env::temp_dir().join(format!("system35-growth-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir(&directory).unwrap();
    // Thousands of packets stand in for a several-minute track.
    fs::write(
        directory.join("Track02.mp3"),
        fixtures::MP3_LOW_FRAME.repeat(3000),
    )
    .unwrap();
    let library = MusicLibrary::discover(&directory, Some(&directory))
        .unwrap()
        .library
        .unwrap();
    COUNTING.store(true, Ordering::Relaxed);
    let pcm = library.decode_track(2).unwrap();
    COUNTING.store(false, Ordering::Relaxed);
    fs::remove_dir_all(&directory).unwrap();
    let moved = MOVED.load(Ordering::Relaxed);
    let size = pcm.data.len() as u64;
    assert_eq!(pcm.frame_count(), 3000 * 576);
    // Doubling growth moves at most about the final size; exact-size growth
    // per packet moves the whole buffer once per packet.
    assert!(moved <= 4 * size, "moved {moved} bytes for {size} bytes");
}
