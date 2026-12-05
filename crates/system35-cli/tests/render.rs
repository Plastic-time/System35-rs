use std::path::Path;
use std::process::{Command, Output};
#[cfg(windows)]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(windows)]
use std::{fs, path::PathBuf};

#[cfg(windows)]
use sha2::{Digest, Sha256};

#[path = "../../system35-core/tests/support/mod.rs"]
#[cfg(windows)]
mod support;

#[cfg(windows)]
struct Fixture(PathBuf);
#[cfg(windows)]
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "system35-render-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn scenario(&self, body: &[u8]) {
        let mut bytes = b"S350".to_vec();
        bytes.extend(32u32.to_le_bytes());
        bytes.extend((32 + body.len() as u32).to_le_bytes());
        bytes.resize(32, 0);
        bytes.extend(body);
        fs::write(
            self.0.join("testSA.ALD"),
            support::fixture(1, &[(b"synthetic.SCO", &bytes)], &[(1, 1)], true),
        )
        .unwrap();
    }
    fn graphics(&self) {
        let mut bytes = vec![0; 48];
        bytes[..2].copy_from_slice(b"PM");
        bytes[2..4].copy_from_slice(&1u16.to_le_bytes());
        bytes[4..6].copy_from_slice(&48u16.to_le_bytes());
        bytes[6] = 8;
        bytes[10..12].copy_from_slice(&0xffffu16.to_le_bytes());
        for (at, value) in [(16, 2u32), (20, 1), (24, 1), (28, 1), (32, 48), (36, 49)] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes.push(18);
        bytes.resize(49 + 768, 0);
        bytes[49 + 54..49 + 57].copy_from_slice(&[12, 34, 56]);
        fs::write(
            self.0.join("testGA.ALD"),
            support::fixture(1, &[(b"synthetic.PMS", &bytes)], &[(1, 1)], true),
        )
        .unwrap();
    }
}
#[cfg(windows)]
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn render(path: &Path, args: &[&str]) -> Output {
    Command::new(
        std::env::var_os("SYSTEM35_RENDER_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("render")
    .arg(path)
    .args(args)
    .output()
    .unwrap()
}

#[cfg(windows)]
fn font_available() -> bool {
    match system35_host::font::Font::new() {
        Ok(_) => true,
        Err(system35_host::font::Error::FontUnavailable(face)) => {
            eprintln!("SKIP indexed rendering: font {face} is not installed");
            false
        }
        Err(error) => panic!("cannot initialize indexed text: {error}"),
    }
}

#[test]
fn render_rejects_bad_and_repeated_options_before_opening_game_files() {
    for args in [
        vec!["--at", "message:0", "--out", "frame.png"],
        vec!["--at", "pc:1:32", "--out", "frame.png"],
        vec!["--at", "title", "--at", "title", "--out", "frame.png"],
        vec!["--at", "title"],
        vec!["--at", "title", "--out", "frame.ald"],
        vec![
            "--at",
            "message:1",
            "--highlight",
            "1",
            "--out",
            "frame.png",
        ],
    ] {
        let output = render(Path::new("absent-render-data"), &args);
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("os error"), "{stderr}");
    }
}

#[cfg(windows)]
#[test]
fn headless_render_executes_the_vm_and_preserves_an_existing_output() {
    if !font_available() {
        return;
    }
    let fixture = Fixture::new();
    fixture.graphics();
    let mut body=b"WW\x48\x7f\x44\x7f\x48\x7fWV\x40\x7f\x40\x7f\x48\x7f\x44\x7fCF\x40\x7f\x40\x7f\x48\x7f\x44\x7f\x4f\x7fG\0\x41\x7f".to_vec();
    let at = format!("pc:0:0x{:x}", 32 + body.len());
    body.extend(b"ZZ\0");
    fixture.scenario(&body);
    let out = fixture.0.join("frame.png");
    let output = render(&fixture.0, &["--at", &at, "--out", out.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut decoder = png::Decoder::new(std::io::Cursor::new(fs::read(&out).unwrap()))
        .read_info()
        .unwrap();
    assert_eq!((decoder.info().width, decoder.info().height), (8, 4));
    assert_eq!(
        &decoder.info().palette.as_deref().unwrap()[54..57],
        &[12, 34, 56]
    );
    let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.next_frame(&mut pixels).unwrap();
    assert_eq!(pixels[10], 18);
    assert_eq!(pixels.iter().filter(|&&n| n == 15).count(), 31);
    let before = fs::read(&out).unwrap();
    let output = render(&fixture.0, &["--at", &at, "--out", out.to_str().unwrap()]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("already exists"));
    assert_eq!(fs::read(out).unwrap(), before);
}

#[cfg(windows)]
#[test]
fn the_highlight_applies_only_to_the_target_menu() {
    if !font_available() {
        return;
    }
    let fixture = Fixture::new();
    fixture.graphics();
    let first = 32 + 9u32;
    let mut body = b"$".to_vec();
    body.extend(first.to_le_bytes());
    body.extend(b"\x82\xa0$]");
    let second = first + 25;
    for _ in 0..3 {
        body.push(b'$');
        body.extend(second.to_le_bytes());
        body.extend(b"\x82\xa0$");
    }
    body.extend(b"]ZZ\0");
    fixture.scenario(&body);
    let out = fixture.0.join("FRAME.PNG");
    let output = render(
        &fixture.0,
        &[
            "--at",
            "choice:2",
            "--highlight",
            "3",
            "--choices",
            "1",
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(out.exists());
}

#[cfg(windows)]
#[test]
fn an_unusable_output_path_is_named_before_the_vm_runs() {
    let fixture = Fixture::new();
    fixture.graphics();
    fixture.scenario(b"G\0\x41\x7fZZ\0");
    let out = fixture.0.join("absent").join("frame.png");
    let output = render(
        &fixture.0,
        &["--at", "title", "--out", out.to_str().unwrap()],
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cannot create render output"), "{stderr}");
    assert!(stderr.contains("absent"), "{stderr}");
    assert!(!stderr.contains("rendered:"), "{stderr}");
}

#[cfg(windows)]
#[test]
fn pc_visits_count_instructions_instead_of_the_extra_message_flush_event() {
    if !font_available() {
        return;
    }
    let fixture = Fixture::new();
    fixture.graphics();
    fixture.scenario(b"\x82\xa0R@\x20\0\0\0");
    let out = fixture.0.join("frame.png");
    let output = render(
        &fixture.0,
        &["--at", "pc:0:0x22:2", "--out", out.to_str().unwrap()],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("instructions=4 messages=1"));
}

#[cfg(windows)]
#[test]
fn a_missing_font_names_the_requested_face_and_creates_no_output() {
    let fixture = Fixture::new();
    fixture.graphics();
    fixture.scenario(b"ZZ\0");
    let out = fixture.0.join("frame.png");
    let output = render(
        &fixture.0,
        &[
            "--at",
            "title",
            "--out",
            out.to_str().unwrap(),
            "--font",
            "System35 absent test font",
        ],
    );
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Japanese GDI font is not installed: System35 absent test font")
    );
    assert!(!out.exists());
}

#[cfg(windows)]
#[test]
fn malformed_reached_images_stop_with_context_before_creating_the_png() {
    if !font_available() {
        return;
    }
    let fixture = Fixture::new();
    fixture.scenario(b"G\0\x41\x7fZZ\0");
    fs::write(
        fixture.0.join("testGA.ALD"),
        support::fixture(1, &[(b"bad.PMS", b"PM")], &[(1, 1)], true),
    )
    .unwrap();
    let out = fixture.0.join("frame.png");
    let output = render(
        &fixture.0,
        &["--at", "title", "--out", out.to_str().unwrap()],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("VM page 0 at 0x00000020"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("truncated PMS"));
    assert!(!out.exists());
}

#[cfg(windows)]
#[test]
fn both_japanese_sets_pin_twelve_indexed_and_rgba_frames() {
    let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
        eprintln!("SKIP real render regression: SYSTEM35_SAMPLES is unset");
        return;
    };
    if !font_available() {
        return;
    }
    let expected = [
        "5ae182d7a79be5818d0df3cecf269e68a1d951fdc1c195c8f8240aa2f394eeb7",
        "5e829bee326c679995108db8fe1be5d517062e47a93b30d02772fc28bd4d3adb",
        "2fda9060fa41095086025009357c0df0c47674a5af8557acdc5ccfc88a059328",
        "6803ff7b17b1a06850f33f8ee5eff7b3b6f774fcd18293b6f3308addc4a668b7",
    ];
    let mut found = [None, None, None, None];
    let mut directories = vec![PathBuf::from(root)];
    while let Some(dir) = directories.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                directories.push(entry.path());
                continue;
            }
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("ald"))
            {
                continue;
            }
            if ![29_054_224, 19_082_256, 3_274_000].contains(&entry.metadata().unwrap().len()) {
                continue;
            }
            let hash = format!("{:x}", Sha256::digest(fs::read(&path).unwrap()));
            if let Some(i) = expected.iter().position(|v| *v == hash) {
                found[i] = Some(path)
            }
        }
    }
    assert!(
        found.iter().all(Option::is_some),
        "missing registered graphics or scenario archive"
    );
    for (set, seed, clock, timer) in [(0, 42869281u32, 42869265u32, 6), (1, 43121843, 43121828, 1)]
    {
        let fixture = Fixture::new();
        for (index, name) in [
            (0, "testGA.ALD"),
            (1, "testGB.ALD"),
            (2 + set, "testSA.ALD"),
        ] {
            fs::copy(found[index].as_ref().unwrap(), fixture.0.join(name)).unwrap();
        }
        let input = fixture.0.join("input.txt");
        let answers = include_str!("data/kichikuou-input.txt");
        assert_eq!(answers.matches("timer=1").count(), 2, "timer answers");
        fs::write(
            &input,
            answers.replace("timer=1", &format!("timer={timer}")),
        )
        .unwrap();
        let rows: Vec<Vec<_>> = include_str!("data/render-hashes.txt")
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .map(|line| line.split_whitespace().collect())
            .filter(|row: &Vec<_>| row[0].parse::<usize>().unwrap() == set)
            .collect();
        let checkpoints: Vec<_> = rows.iter().map(|row| (row[1], row[2], row.len())).collect();
        assert_eq!(
            checkpoints,
            [
                ("0", "title", 5),
                ("1", "message:1", 5),
                ("2", "message:2", 5),
                ("3", "message:3", 5),
                ("4", "choice:1", 5),
                ("5", "pc:13:0x145:2", 5),
            ],
            "set{set} checkpoints"
        );
        for row in rows {
            let out = fixture.0.join(format!("frame-{}.png", row[1]));
            let mut args = vec![
                "--input".to_owned(),
                input.to_str().unwrap().to_owned(),
                "--seed".into(),
                seed.to_string(),
                "--clock-baseline".into(),
                clock.to_string(),
                "--at".into(),
                row[2].into(),
                "--out".into(),
                out.to_str().unwrap().into(),
            ];
            if row[1] == "4" {
                args.extend(["--highlight".into(), "5".into()]);
            }
            if row[1] == "5" {
                args.extend(["--choices".into(), "5".into()]);
            }
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            let output = render(&fixture.0, &args);
            assert!(
                output.status.success(),
                "set{set}/{}: {}",
                row[1],
                String::from_utf8_lossy(&output.stderr)
            );
            let mut reader = png::Decoder::new(std::io::Cursor::new(fs::read(&out).unwrap()))
                .read_info()
                .unwrap();
            assert_eq!((reader.info().width, reader.info().height), (640, 400));
            assert_eq!(reader.info().color_type, png::ColorType::Indexed);
            let palette = reader.info().palette.clone().unwrap();
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut pixels).unwrap();
            pixels.truncate(info.buffer_size());
            assert_eq!(
                format!("{:x}", Sha256::digest(&pixels)),
                row[3],
                "set{set}/{} index hash",
                row[1]
            );
            let mut rgba = Sha256::new();
            for index in pixels {
                let at = usize::from(index) * 3;
                rgba.update(&palette[at..at + 3]);
                rgba.update([255]);
            }
            assert_eq!(
                format!("{:x}", rgba.finalize()),
                row[4],
                "set{set}/{} RGBA hash",
                row[1]
            );
        }
        eprintln!("render regression set{set}: 6 indexed/RGBA frame hashes");
    }
}

#[cfg(not(windows))]
#[test]
fn real_render_regression_requires_the_native_rasterizer() {
    eprintln!("SKIP real render regression: Windows GDI is unavailable");
}
