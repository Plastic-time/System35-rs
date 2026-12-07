//! Buffered PCM output. Mixing and volume stay in the host's software mixer.

use std::io;
use system35_host::audio_runtime::OutputSink;

#[cfg(windows)]
pub use windows::WaveOut;

#[cfg(not(windows))]
pub struct WaveOut;

#[cfg(not(windows))]
impl WaveOut {
    pub fn open() -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "waveOut playback requires Windows",
        ))
    }
}

#[cfg(not(windows))]
impl OutputSink for WaveOut {
    fn write(&mut self, _: &[[i16; 2]]) -> io::Result<()> {
        Self::open().map(|_| ())
    }

    fn queued_frames(&mut self) -> io::Result<u64> {
        Self::open().map(|_| 0)
    }

    fn reset(&mut self) -> io::Result<()> {
        Self::open().map(|_| ())
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
#[deny(clippy::undocumented_unsafe_blocks)]
mod windows {
    use super::{OutputSink, io};
    use std::cell::UnsafeCell;
    use std::mem::{align_of, offset_of, size_of};
    use std::ptr::{addr_of, null_mut};
    use std::sync::atomic::{Ordering, fence};
    use system35_host::audio_runtime::OUTPUT_RATE;
    use windows_sys::Win32::Media::Audio::{
        CALLBACK_NULL, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WHDR_DONE,
        waveOutClose, waveOutGetPosition, waveOutOpen, waveOutPrepareHeader, waveOutReset,
        waveOutUnprepareHeader, waveOutWrite,
    };
    use windows_sys::Win32::Media::{MMTIME, TIME_BYTES, TIME_MS, TIME_SAMPLES};

    const FRAME_BYTES: usize = size_of::<[i16; 2]>();
    const HEADER_BYTES: u32 = size_of::<WAVEHDR>() as u32;
    const MAX_PACKETS: usize = 64;
    const MAX_QUEUED_FRAMES: usize = OUTPUT_RATE as usize / 2;

    // The binding is packed, but the driver's DWORD flag stays aligned inside
    // this allocation on both 32-bit and 64-bit Windows.
    #[repr(align(8))]
    struct Header(UnsafeCell<WAVEHDR>);
    const _: () = assert!(offset_of!(WAVEHDR, dwFlags).is_multiple_of(align_of::<u32>()));

    struct Packet {
        header: Box<Header>,
        frames: Box<[[i16; 2]]>,
        in_flight: bool,
    }

    // SAFETY: Only the owning queue accesses a packet from application code,
    // through &mut self. Moving it preserves both boxed allocation addresses.
    // The driver only reads PCM and updates its UnsafeCell header; no callback
    // borrows thread-local application state.
    unsafe impl Send for Packet {}

    impl Packet {
        fn new(frames: &[[i16; 2]]) -> io::Result<Self> {
            let mut copied = Vec::new();
            copied.try_reserve_exact(frames.len()).map_err(|_| {
                io::Error::new(io::ErrorKind::OutOfMemory, "cannot allocate PCM buffer")
            })?;
            copied.extend_from_slice(frames);
            let mut frames = copied.into_boxed_slice();
            let header = WAVEHDR {
                lpData: frames.as_mut_ptr().cast(),
                dwBufferLength: (frames.len() * FRAME_BYTES) as u32,
                ..WAVEHDR::default()
            };
            Ok(Self {
                header: Box::new(Header(UnsafeCell::new(header))),
                frames,
                in_flight: false,
            })
        }

        fn pointer(&self) -> *mut WAVEHDR {
            self.header.0.get()
        }

        fn done(&self) -> bool {
            // SAFETY: The boxed header remains alive and prepared while the
            // driver may update it. Header's alignment and the assertion above
            // make this DWORD address aligned despite the packed binding.
            let flags = unsafe { std::ptr::read_volatile(addr_of!((*self.pointer()).dwFlags)) };
            fence(Ordering::Acquire);
            flags & WHDR_DONE != 0
        }
    }

    #[cfg(test)]
    impl Drop for Packet {
        fn drop(&mut self) {
            tests::DROPPED.with(|count| count.set(count.get() + 1));
        }
    }

    /// Implementations retain no application pointers after successful
    /// unprepare. Successful reset returns all submitted blocks before return.
    trait Api: Send {
        fn open(&mut self, format: &WAVEFORMATEX) -> io::Result<usize>;
        fn prepare(&mut self, handle: usize, packet: &Packet) -> io::Result<()>;
        fn write(&mut self, handle: usize, packet: &Packet) -> io::Result<()>;
        fn unprepare(&mut self, handle: usize, packet: &Packet) -> io::Result<()>;
        fn reset(&mut self, handle: usize) -> io::Result<()>;
        fn close(&mut self, handle: usize) -> io::Result<()>;
        fn position(&mut self, handle: usize) -> io::Result<(u32, u32)>;
    }

    struct SystemApi;

    fn checked(code: u32, operation: &str) -> io::Result<()> {
        if code == 0 {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "{operation}: waveOut error {code}"
            )))
        }
    }

    impl Api for SystemApi {
        fn open(&mut self, format: &WAVEFORMATEX) -> io::Result<usize> {
            let mut handle = null_mut();
            // SAFETY: `format` and the output handle outlive the synchronous
            // call. CALLBACK_NULL installs no application callback or window.
            let result =
                unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, format, 0, 0, CALLBACK_NULL) };
            checked(result, "waveOutOpen")?;
            if handle.is_null() {
                return Err(io::Error::other("waveOutOpen returned a null handle"));
            }
            Ok(handle as usize)
        }

        fn prepare(&mut self, handle: usize, packet: &Packet) -> io::Result<()> {
            // SAFETY: The queue owns the open handle and both stable boxed
            // allocations. It retains them until unprepare succeeds.
            checked(
                unsafe { waveOutPrepareHeader(handle as HWAVEOUT, packet.pointer(), HEADER_BYTES) },
                "waveOutPrepareHeader",
            )
        }

        fn write(&mut self, handle: usize, packet: &Packet) -> io::Result<()> {
            // SAFETY: This header was successfully prepared for this handle.
            // The queue preserves its PCM and header until the driver releases it.
            checked(
                unsafe { waveOutWrite(handle as HWAVEOUT, packet.pointer(), HEADER_BYTES) },
                "waveOutWrite",
            )
        }

        fn unprepare(&mut self, handle: usize, packet: &Packet) -> io::Result<()> {
            // SAFETY: The header was prepared on this live handle. Storage is
            // retained on every error, including WAVERR_STILLPLAYING.
            checked(
                unsafe {
                    waveOutUnprepareHeader(handle as HWAVEOUT, packet.pointer(), HEADER_BYTES)
                },
                "waveOutUnprepareHeader",
            )
        }

        fn reset(&mut self, handle: usize) -> io::Result<()> {
            // SAFETY: The queue uniquely owns this open device handle. All
            // submitted header and PCM allocations remain alive during reset.
            checked(unsafe { waveOutReset(handle as HWAVEOUT) }, "waveOutReset")
        }

        fn close(&mut self, handle: usize) -> io::Result<()> {
            // SAFETY: The queue calls close only after all headers have been
            // unprepared. No callbacks exist, and this handle has one owner.
            checked(unsafe { waveOutClose(handle as HWAVEOUT) }, "waveOutClose")
        }

        fn position(&mut self, handle: usize) -> io::Result<(u32, u32)> {
            let mut position = MMTIME {
                wType: TIME_SAMPLES,
                ..MMTIME::default()
            };
            // SAFETY: `position` is initialized writable storage of the exact
            // requested size, and the queue owns the live handle.
            let result = unsafe {
                waveOutGetPosition(
                    handle as HWAVEOUT,
                    &mut position,
                    size_of::<MMTIME>() as u32,
                )
            };
            checked(result, "waveOutGetPosition")?;
            let units = match position.wType {
                // SAFETY: The successful API call reports which union member
                // it filled. Only its matching integer representation is read.
                TIME_SAMPLES => unsafe { position.u.sample },
                // SAFETY: TIME_BYTES identifies the initialized byte counter.
                TIME_BYTES => unsafe { position.u.cb },
                // SAFETY: TIME_MS identifies the initialized millisecond counter.
                TIME_MS => unsafe { position.u.ms },
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "waveOutGetPosition returned an unsupported time unit",
                    ));
                }
            };
            Ok((position.wType, units))
        }
    }

    #[derive(Default)]
    struct Position {
        kind: Option<u32>,
        last: u32,
        units: u64,
        frames: u64,
    }

    impl Position {
        fn update(&mut self, kind: u32, raw: u32, submitted: u64) -> io::Result<u64> {
            if !matches!(kind, TIME_SAMPLES | TIME_BYTES | TIME_MS) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid PCM position unit",
                ));
            }
            if self.kind != Some(kind) {
                self.kind = Some(kind);
                self.last = raw;
                self.units = u64::from(raw);
            } else {
                let delta = raw.wrapping_sub(self.last);
                // Ignore a backwards sample rather than treating a small
                // driver timing jitter as a complete 32-bit counter wrap.
                if delta <= u32::MAX / 2 {
                    self.units = self.units.saturating_add(u64::from(delta));
                    self.last = raw;
                }
            }
            let frames = match kind {
                TIME_BYTES => self.units / FRAME_BYTES as u64,
                TIME_MS => self.units.saturating_mul(u64::from(OUTPUT_RATE)) / 1000,
                _ => self.units,
            };
            self.frames = self.frames.max(frames.min(submitted));
            Ok(self.frames)
        }
    }

    struct Queue<A: Api> {
        api: A,
        handle: Option<usize>,
        packets: Vec<Packet>,
        submitted: u64,
        position: Position,
    }

    impl<A: Api> Queue<A> {
        fn open(mut api: A) -> io::Result<Self> {
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: OUTPUT_RATE,
                nAvgBytesPerSec: OUTPUT_RATE * FRAME_BYTES as u32,
                nBlockAlign: FRAME_BYTES as u16,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let handle = api.open(&format)?;
            let mut queue = Self {
                api,
                handle: Some(handle),
                packets: Vec::new(),
                submitted: 0,
                position: Position::default(),
            };
            queue.packets.try_reserve_exact(MAX_PACKETS).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::OutOfMemory,
                    "cannot allocate PCM header queue",
                )
            })?;
            Ok(queue)
        }

        fn reap(&mut self) -> io::Result<()> {
            let handle = self.handle.expect("open queue owns its handle");
            let mut index = 0;
            while index < self.packets.len() {
                let packet = &self.packets[index];
                if !packet.in_flight || packet.done() {
                    self.api.unprepare(handle, packet)?;
                    self.packets.remove(index);
                } else {
                    index += 1;
                }
            }
            Ok(())
        }

        fn write_frames(&mut self, frames: &[[i16; 2]]) -> io::Result<()> {
            if frames.len() > MAX_QUEUED_FRAMES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "PCM write exceeds 500 ms",
                ));
            }
            self.reap()?;
            if frames.is_empty() {
                return Ok(());
            }
            let retained: usize = self.packets.iter().map(|packet| packet.frames.len()).sum();
            if self.packets.len() == MAX_PACKETS || retained + frames.len() > MAX_QUEUED_FRAMES {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "PCM output queue is full",
                ));
            }
            let handle = self.handle.expect("open queue owns its handle");
            let packet = Packet::new(frames)?;
            self.api.prepare(handle, &packet)?;
            self.packets.push(packet);
            let index = self.packets.len() - 1;
            if let Err(error) = self.api.write(handle, &self.packets[index]) {
                if self.api.unprepare(handle, &self.packets[index]).is_ok() {
                    self.packets.pop();
                }
                return Err(error);
            }
            self.packets[index].in_flight = true;
            self.submitted = self.submitted.saturating_add(frames.len() as u64);
            Ok(())
        }

        fn queued(&mut self) -> io::Result<u64> {
            self.reap()?;
            let retained: u64 = self
                .packets
                .iter()
                .map(|packet| packet.frames.len() as u64)
                .sum();
            if retained == 0 {
                return Ok(0);
            }
            let handle = self.handle.expect("open queue owns its handle");
            let (kind, raw) = self.api.position(handle)?;
            let played = self.position.update(kind, raw, self.submitted)?;
            Ok(self.submitted.saturating_sub(played).min(retained))
        }

        fn reset_stream(&mut self) -> io::Result<()> {
            let handle = self.handle.expect("open queue owns its handle");
            self.api.reset(handle)?;
            self.submitted = 0;
            self.position = Position::default();
            while let Some(packet) = self.packets.last() {
                self.api.unprepare(handle, packet)?;
                self.packets.pop();
            }
            Ok(())
        }
    }

    impl<A: Api> Drop for Queue<A> {
        fn drop(&mut self) {
            let Some(handle) = self.handle else { return };
            let _ = self.api.reset(handle);
            self.packets
                .retain(|packet| self.api.unprepare(handle, packet).is_err());
            if self.packets.is_empty() && self.api.close(handle).is_ok() {
                self.handle = None;
            }
            // A driver that refuses unprepare may still own these addresses.
            // Leaking the bounded queue is safer than freeing live driver data.
            for packet in self.packets.drain(..) {
                std::mem::forget(packet);
            }
        }
    }

    /// One callback-free 44.1 kHz stereo signed-16 stream. `write` copies PCM;
    /// it returns WouldBlock when the bounded device queue needs time to drain.
    pub struct WaveOut(Queue<SystemApi>);

    impl WaveOut {
        /// Opens the default device. Tests use FakeApi and never call this.
        pub fn open() -> io::Result<Self> {
            if cfg!(any(test, feature = "testing")) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "test builds require an injected audio sink",
                ));
            }
            Queue::open(SystemApi).map(Self)
        }
    }

    impl OutputSink for WaveOut {
        fn write(&mut self, frames: &[[i16; 2]]) -> io::Result<()> {
            self.0.write_frames(frames)
        }

        fn queued_frames(&mut self) -> io::Result<u64> {
            self.0.queued()
        }

        fn reset(&mut self) -> io::Result<()> {
            self.0.reset_stream()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::Cell;
        use std::collections::BTreeSet;
        use std::sync::{Arc, Mutex};

        thread_local! { pub(super) static DROPPED: Cell<usize> = const { Cell::new(0) }; }

        #[derive(Default)]
        struct State {
            calls: Vec<&'static str>,
            headers: BTreeSet<usize>,
            writes: Vec<Vec<[i16; 2]>>,
            format: Option<[u32; 7]>,
            position: (u32, u32),
            fail: BTreeSet<&'static str>,
        }

        #[derive(Clone, Default)]
        struct FakeApi(Arc<Mutex<State>>);

        impl FakeApi {
            fn call(&self, name: &'static str) -> io::Result<()> {
                let mut state = self.0.lock().unwrap();
                state.calls.push(name);
                if state.fail.contains(name) {
                    Err(io::Error::other(name))
                } else {
                    Ok(())
                }
            }

            fn complete(&self) {
                for &pointer in &self.0.lock().unwrap().headers {
                    // SAFETY: FakeApi registers only still-prepared headers.
                    // These single-threaded tests retain or intentionally leak
                    // every such box until successful unprepare removes it.
                    unsafe { (*(pointer as *mut WAVEHDR)).dwFlags = WHDR_DONE };
                }
            }
        }

        impl Api for FakeApi {
            fn open(&mut self, format: &WAVEFORMATEX) -> io::Result<usize> {
                self.call("open")?;
                self.0.lock().unwrap().format = Some([
                    u32::from(format.wFormatTag),
                    u32::from(format.nChannels),
                    format.nSamplesPerSec,
                    format.nAvgBytesPerSec,
                    u32::from(format.nBlockAlign),
                    u32::from(format.wBitsPerSample),
                    u32::from(format.cbSize),
                ]);
                Ok(1)
            }

            fn prepare(&mut self, _: usize, packet: &Packet) -> io::Result<()> {
                self.call("prepare")?;
                self.0
                    .lock()
                    .unwrap()
                    .headers
                    .insert(packet.pointer() as usize);
                Ok(())
            }

            fn write(&mut self, _: usize, packet: &Packet) -> io::Result<()> {
                self.call("write")?;
                self.0.lock().unwrap().writes.push(packet.frames.to_vec());
                Ok(())
            }

            fn unprepare(&mut self, _: usize, packet: &Packet) -> io::Result<()> {
                self.call("unprepare")?;
                assert!(
                    self.0
                        .lock()
                        .unwrap()
                        .headers
                        .remove(&(packet.pointer() as usize))
                );
                Ok(())
            }

            fn reset(&mut self, _: usize) -> io::Result<()> {
                self.call("reset")?;
                self.complete();
                self.0.lock().unwrap().position = (TIME_SAMPLES, 0);
                Ok(())
            }

            fn close(&mut self, _: usize) -> io::Result<()> {
                self.call("close")?;
                assert!(self.0.lock().unwrap().headers.is_empty());
                Ok(())
            }

            fn position(&mut self, _: usize) -> io::Result<(u32, u32)> {
                self.call("position")?;
                Ok(self.0.lock().unwrap().position)
            }
        }

        fn opened() -> (Queue<FakeApi>, FakeApi) {
            DROPPED.with(|count| count.set(0));
            let api = FakeApi::default();
            api.0.lock().unwrap().position = (TIME_SAMPLES, 0);
            (Queue::open(api.clone()).unwrap(), api)
        }

        #[test]
        fn audio_open_uses_fixed_pcm_without_device_calls() {
            fn requires_send<T: Send>() {}
            requires_send::<WaveOut>();
            assert_eq!(
                WaveOut::open().err().unwrap().kind(),
                io::ErrorKind::Unsupported
            );
            let (queue, api) = opened();
            assert_eq!(
                api.0.lock().unwrap().format,
                Some([1, 2, 44100, 176400, 4, 16, 0])
            );
            drop(queue);
            assert_eq!(api.0.lock().unwrap().calls, ["open", "reset", "close"]);
            let api = FakeApi::default();
            api.0.lock().unwrap().fail.insert("open");
            assert!(Queue::open(api.clone()).is_err());
            assert_eq!(api.0.lock().unwrap().calls, ["open"]);
        }

        #[test]
        fn audio_copies_pcm_and_frees_only_after_done_and_unprepare() {
            let (mut queue, api) = opened();
            let mut frames = [[123, -456]; 441];
            queue.write_frames(&frames).unwrap();
            frames.fill([0, 0]);
            assert_eq!(api.0.lock().unwrap().writes[0], vec![[123, -456]; 441]);
            assert_eq!(queue.queued().unwrap(), 441);
            DROPPED.with(|count| assert_eq!(count.get(), 0));
            api.complete();
            assert_eq!(queue.queued().unwrap(), 0);
            DROPPED.with(|count| assert_eq!(count.get(), 1));
            drop(queue);
            assert_eq!(api.0.lock().unwrap().calls.last(), Some(&"close"));
        }

        #[test]
        fn audio_position_accepts_units_wrap_and_ignores_backwards_jitter() {
            let (mut queue, api) = opened();
            queue.write_frames(&vec![[0, 0]; 4410]).unwrap();
            api.0.lock().unwrap().fail.insert("position");
            assert!(queue.queued().is_err());
            assert_eq!(queue.packets.len(), 1);
            DROPPED.with(|count| assert_eq!(count.get(), 0));
            api.0.lock().unwrap().fail.clear();
            for (kind, value, expected) in [
                (TIME_SAMPLES, 441, 3969),
                (TIME_BYTES, 1764, 3969),
                (TIME_MS, 20, 3528),
                (TIME_MS, 19, 3528),
            ] {
                api.0.lock().unwrap().position = (kind, value);
                assert_eq!(queue.queued().unwrap(), expected);
            }
            let mut position = Position::default();
            assert_eq!(
                position
                    .update(TIME_SAMPLES, u32::MAX - 100, u64::MAX)
                    .unwrap(),
                u64::from(u32::MAX - 100)
            );
            assert_eq!(
                position.update(TIME_SAMPLES, 100, u64::MAX).unwrap(),
                u64::from(u32::MAX) + 101
            );
            assert!(position.update(99, 0, 0).is_err());
        }

        #[test]
        fn audio_queue_bounds_frames_and_header_count() {
            let (mut queue, api) = opened();
            assert_eq!(
                queue
                    .write_frames(&vec![[0, 0]; MAX_QUEUED_FRAMES + 1])
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput
            );
            queue
                .write_frames(&vec![[0, 0]; MAX_QUEUED_FRAMES])
                .unwrap();
            assert_eq!(
                queue.write_frames(&[[0, 0]]).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            api.complete();
            assert_eq!(queue.queued().unwrap(), 0);
            for _ in 0..MAX_PACKETS {
                queue.write_frames(&[[0, 0]]).unwrap();
            }
            assert_eq!(
                queue.write_frames(&[[0, 0]]).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            queue.reset_stream().unwrap();
            queue.write_frames(&[[1, 2]]).unwrap();
        }

        #[test]
        fn audio_prepare_and_write_errors_release_only_returned_storage() {
            for operation in ["prepare", "write"] {
                let (mut queue, api) = opened();
                api.0.lock().unwrap().fail.insert(operation);
                assert!(queue.write_frames(&[[1, 2]]).is_err());
                assert!(queue.packets.is_empty());
                assert_eq!(queue.submitted, 0);
                DROPPED.with(|count| assert_eq!(count.get(), 1));
                api.0.lock().unwrap().fail.clear();
                queue.write_frames(&[[3, 4]]).unwrap();
            }
        }

        #[test]
        fn audio_unprepare_errors_preserve_buffers_for_retry() {
            let (mut queue, api) = opened();
            queue.write_frames(&[[1, 2]]).unwrap();
            api.complete();
            api.0.lock().unwrap().fail.insert("unprepare");
            assert!(queue.queued().is_err());
            DROPPED.with(|count| assert_eq!(count.get(), 0));
            api.0.lock().unwrap().fail.clear();
            assert_eq!(queue.queued().unwrap(), 0);
            DROPPED.with(|count| assert_eq!(count.get(), 1));
            queue.write_frames(&[[3, 4]]).unwrap();
            queue.reset_stream().unwrap();
            assert_eq!(queue.submitted, 0);
            assert_eq!(queue.queued().unwrap(), 0);
        }

        #[test]
        fn audio_failed_write_retains_a_header_when_unprepare_fails() {
            let (mut queue, api) = opened();
            api.0.lock().unwrap().fail.extend(["write", "unprepare"]);
            assert!(queue.write_frames(&[[1, 2]]).is_err());
            assert_eq!(queue.packets.len(), 1);
            DROPPED.with(|count| assert_eq!(count.get(), 0));
            api.0.lock().unwrap().fail.clear();
            queue.reset_stream().unwrap();
            DROPPED.with(|count| assert_eq!(count.get(), 1));
        }

        #[test]
        fn audio_drop_leaks_driver_owned_data_on_cleanup_failure() {
            let (mut queue, api) = opened();
            queue.write_frames(&[[1, 2]]).unwrap();
            api.0.lock().unwrap().fail.extend(["reset", "unprepare"]);
            assert!(queue.reset_stream().is_err());
            drop(queue);
            DROPPED.with(|count| assert_eq!(count.get(), 0));
            assert_eq!(api.0.lock().unwrap().headers.len(), 1);
            assert!(!api.0.lock().unwrap().calls.contains(&"close"));
        }

        #[test]
        fn audio_close_failure_follows_successful_unprepare() {
            let (mut queue, api) = opened();
            queue.write_frames(&[[1, 2]]).unwrap();
            api.0.lock().unwrap().fail.insert("close");
            drop(queue);
            let state = api.0.lock().unwrap();
            assert!(state.headers.is_empty());
            assert!(state.calls.ends_with(&["reset", "unprepare", "close"]));
            DROPPED.with(|count| assert_eq!(count.get(), 1));
        }
    }
}
