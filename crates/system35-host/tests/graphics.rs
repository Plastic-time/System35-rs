use system35_core::image::{Header, IndexedImage, Rgb};
use system35_core::sco::Opcode;
use system35_core::vm::GraphicResult;
use system35_host::{Error, Frame, MAX_PIXELS, MAX_SIDE, Rect, Scene, Surface, fade_step};

fn op(opcode: &[u8]) -> Opcode {
    let mut body = opcode.to_vec();
    for _ in 0..16 {
        body.extend([0x40, 0x7f]);
    }
    let mut bytes = b"S350".to_vec();
    bytes.extend(32u32.to_le_bytes());
    bytes.extend((32 + body.len() as u32).to_le_bytes());
    bytes.resize(32, 0);
    bytes.extend(body);
    let page = system35_core::sco::ExecutablePage::decode(&bytes).unwrap();
    let instruction = page.instruction(32, false, |_| Some(0)).unwrap();
    let system35_core::sco::InstructionKind::Command { opcode, .. } = instruction.kind else {
        panic!("expected command");
    };
    opcode
}
fn command(scene: &mut Scene, bytes: &[u8], values: &[u16]) -> GraphicResult {
    scene
        .command(op(bytes), values, |_| panic!("unexpected image load"))
        .unwrap()
}
fn image() -> IndexedImage {
    let mut palette = [Rgb::default(); 256];
    palette[18] = Rgb {
        red: 12,
        green: 34,
        blue: 56,
    };
    palette[35] = Rgb {
        red: 87,
        green: 65,
        blue: 43,
    };
    IndexedImage {
        header: Header {
            x: 2,
            y: 1,
            width: 2,
            height: 2,
            palette_mask: 2,
        },
        pixels: vec![18, 35, 35, 18],
        palette,
    }
}

#[test]
fn successful_g_reports_its_image_id_but_zero_and_missing_links_do_not() {
    let mut scene = Scene::with_palette([[0; 3]; 256]).unwrap();
    assert_eq!(
        scene
            .command(op(b"G\0"), &[7], |_| Ok(Some(image())))
            .unwrap(),
        GraphicResult::ImageLoaded(7)
    );
    assert_eq!(
        scene
            .command(op(b"G\x01"), &[8, 18], |_| Ok(Some(image())))
            .unwrap(),
        GraphicResult::ImageLoaded(8)
    );
    assert_eq!(
        scene.command(op(b"G\0"), &[9], |_| Ok(None)).unwrap(),
        GraphicResult::Done
    );
    assert_eq!(
        scene
            .command(op(b"G\0"), &[0], |_| panic!("zero must not load"))
            .unwrap(),
        GraphicResult::Done
    );
}

fn palette() -> [[u8; 3]; 256] {
    std::array::from_fn(|index| {
        [
            index as u8,
            (index as u8).wrapping_mul(37),
            (index as u8).wrapping_mul(73),
        ]
    })
}

#[test]
fn gdi_primitive_colours_follow_the_active_colour_table_and_duplicate_rgb_entries() {
    let mut colors = palette();
    for index in [15, 246, 255] {
        colors[index] = [255; 3];
    }
    let mut scene = Scene::with_palette(colors).unwrap();
    command(&mut scene, b"CF", &[0, 0, 1, 1, 255]);
    assert_eq!(scene.surface().pixels()[0], 15);
    command(&mut scene, b"PF\x01", &[1]);
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(image())))
        .unwrap();
    command(&mut scene, b"CF", &[0, 0, 1, 1, 255]);
    assert_eq!(scene.surface().pixels()[0], 0);
    command(&mut scene, b"PF\0", &[1]);
    command(&mut scene, b"CF", &[0, 0, 1, 1, 255]);
    assert_eq!(scene.surface().pixels()[0], 15);
}

#[test]
fn loading_an_image_palette_updates_the_dib_colour_table_used_by_primitives() {
    let mut scene = Scene::with_palette(palette()).unwrap();
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(image())))
        .unwrap();
    assert_eq!(scene.palette()[18], [12, 34, 56]);
    command(&mut scene, b"CF", &[0, 0, 1, 1, 18]);
    assert_eq!(scene.surface().pixels()[0], 18);
}

#[test]
fn surface_dimensions_and_real_storage_are_bounded_before_allocation() {
    for (w, h) in [
        (0, 1),
        (1, 0),
        (MAX_SIDE + 1, 1),
        (1, MAX_SIDE + 1),
        (MAX_SIDE, MAX_SIDE),
    ] {
        assert!(Surface::new(w, h).is_err(), "{w}x{h}");
    }
    let height = MAX_PIXELS as u32 / MAX_SIDE - 16;
    assert!(Surface::new(MAX_SIDE, height).is_ok());
    assert!(Surface::new(MAX_SIDE, height + 1).is_err());
    assert_eq!(Surface::new(9, 1).unwrap().width(), 16);
}

#[test]
fn fills_clip_negative_and_oversized_rectangles_without_wrapping() {
    let mut surface = Surface::new(8, 3).unwrap();
    surface.fill(Rect::new(-2, -1, 5, 3), 7);
    assert_eq!(
        surface.pixels(),
        &[
            7, 7, 7, 0, 0, 0, 0, 0, 7, 7, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ]
    );
    surface.fill(Rect::new(i32::MAX, i32::MAX, u32::MAX, u32::MAX), 9);
    assert_eq!(surface.pixels().iter().filter(|&&n| n == 7).count(), 6);
}

#[test]
fn gdi_primitives_and_viewports_reach_the_sixteen_scratch_rows() {
    let mut surface = Surface::new(8, 2).unwrap();
    assert_eq!(surface.allocated_height(), 18);
    surface.fill(Rect::new(0, 1, 8, 20), 7);
    assert_eq!(surface.region(Rect::new(0, 17, 8, 1)).unwrap(), vec![7; 8]);
    assert!(surface.region(Rect::new(0, 17, 8, 2)).is_err());
    surface.fill(Rect::new(0, 0, 8, 1), 1);
    surface.copy(Rect::new(0, 17, 8, 1), 0, 0, None).unwrap();
    assert_eq!(&surface.pixels()[..8], &[7; 8]);
    let mut scene = Scene::with_palette(palette()).unwrap();
    command(&mut scene, b"WV", &[0, 400, 640, 16]);
    assert!(
        scene
            .command(op(b"WV"), &[0, 401, 640, 16], |_| Ok(None))
            .is_err()
    );
}

#[test]
fn image_blits_wrap_rows_like_the_native_decoder_and_retain_transparent_indices() {
    let mut surface = Surface::new(8, 2).unwrap();
    surface.fill(Rect::new(0, 0, 8, 2), 9);
    assert!(surface.image(&image(), -1, -1, Some(18)).is_err());
    assert!(surface.image(&image(), 0, 17, Some(18)).is_err());
    assert!(surface.pixels().iter().all(|&n| n == 9));
    surface.image(&image(), 7, 0, Some(18)).unwrap();
    assert_eq!(surface.pixels()[7], 9);
    assert_eq!(surface.pixels()[8], 35);
    assert_eq!(surface.pixels()[15], 35);
    let mut malformed = image();
    malformed.pixels.pop();
    assert!(surface.image(&malformed, 0, 0, None).is_err());
}

#[test]
fn masked_copies_wrap_rows_in_forward_order_inside_the_allocation() {
    let mut surface = Surface::new(8, 2).unwrap();
    for x in 0..8 {
        surface.fill(Rect::new(x, 0, 1, 1), x as u8 + 1);
    }
    surface.fill(Rect::new(0, 1, 8, 1), 9);
    surface.copy(Rect::new(6, 0, 4, 1), 0, 1, Some(0)).unwrap();
    assert_eq!(&surface.pixels()[8..], &[7, 8, 7, 8, 9, 9, 9, 9]);
    assert!(surface.copy(Rect::new(0, 17, 8, 2), 0, 0, Some(0)).is_err());
}

#[test]
fn opaque_copies_use_memmove_while_masked_copies_preserve_native_forward_order() {
    let mut surface = Surface::new(8, 2).unwrap();
    for x in 0..8 {
        surface.fill(Rect::new(x, 0, 1, 1), x as u8 + 1);
    }
    surface.copy(Rect::new(0, 0, 6, 1), 2, 0, None).unwrap();
    assert_eq!(&surface.pixels()[..8], &[1, 2, 1, 2, 3, 4, 5, 6]);
    surface.copy(Rect::new(2, 0, 6, 1), 0, 0, None).unwrap();
    assert_eq!(&surface.pixels()[..8], &[1, 2, 3, 4, 5, 6, 5, 6]);
    surface.copy(Rect::new(0, 0, 8, 1), 0, 1, None).unwrap();
    assert_eq!(&surface.pixels()[..8], &surface.pixels()[8..]);
    surface.copy(Rect::new(0, 0, 7, 1), 1, 0, Some(99)).unwrap();
    assert_eq!(&surface.pixels()[..8], &[1; 8]);
    surface.copy(Rect::new(-2, 1, 5, 1), 4, 0, None).unwrap();
    assert_eq!(&surface.pixels()[6..8], &[1, 2]);
}

#[test]
fn masked_copies_skip_source_pixels_equal_to_the_key() {
    let mut surface = Surface::new(8, 2).unwrap();
    for x in 0..8 {
        surface.fill(Rect::new(x, 0, 1, 1), x as u8 + 1);
    }
    surface.fill(Rect::new(0, 1, 8, 1), 9);
    surface.copy(Rect::new(0, 0, 4, 1), 0, 1, Some(2)).unwrap();
    assert_eq!(&surface.pixels()[8..], &[1, 9, 3, 4, 9, 9, 9, 9]);
}

#[test]
fn native_fades_have_eight_signed_integer_steps_and_reject_other_step_numbers() {
    let mut a = [[0; 3]; 256];
    let mut b = [[255; 3]; 256];
    a[1] = [255, 17, 8];
    b[1] = [0, 8, 17];
    assert_eq!(fade_step(&a, &b, 1).unwrap()[0], [32; 3]);
    assert_eq!(fade_step(&a, &b, 1).unwrap()[1], [223, 15, 10]);
    assert_eq!(fade_step(&a, &b, 8).unwrap(), b);
    assert!(fade_step(&a, &b, 0).is_err());
    assert!(fade_step(&a, &b, 9).is_err());
}

#[test]
fn palette_groups_transparent_indices_and_pc_bits_are_independent() {
    let mut scene = Scene::with_palette([[3; 3]; 256]).unwrap();
    scene
        .command(op(b"G\x01"), &[1, 18], |_| Ok(Some(image())))
        .unwrap();
    assert_eq!(scene.logical_palette()[18], [3; 3]);
    assert_eq!(scene.logical_palette()[35], [3; 3]);
    assert_eq!(scene.surface().pixels()[640 + 2], 0);
    assert_eq!(scene.surface().pixels()[640 + 3], 35);
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(image())))
        .unwrap();
    assert_eq!(scene.logical_palette()[18], [12, 34, 56]);
    assert_eq!(scene.logical_palette()[35], [3; 3]);
    assert_eq!(scene.logical_palette()[0], [3; 3]);
    assert_eq!(scene.logical_palette()[246], [3; 3]);
    command(&mut scene, b"PC", &[2]);
    let mut changed = image();
    changed.palette[18].red = 99;
    changed.pixels.fill(35);
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(changed.clone())))
        .unwrap();
    assert_eq!(scene.logical_palette()[18], [99, 34, 56]);
    assert_eq!(scene.surface().pixels()[640 + 2], 18);
}

#[test]
fn black_and_white_fades_keep_logical_colours_until_a_fade_in() {
    let mut scene = Scene::with_palette([[7; 3]; 256]).unwrap();
    assert_eq!(
        command(&mut scene, b"PF\x01", &[1]),
        GraphicResult::Value(0)
    );
    assert_eq!(scene.palette(), &[[0; 3]; 256]);
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(image())))
        .unwrap();
    assert_eq!(scene.palette()[18], [0; 3]);
    assert_eq!(scene.logical_palette()[18], [12, 34, 56]);
    command(&mut scene, b"PF\0", &[0]);
    assert_eq!(scene.palette()[18], [12, 34, 56]);
    assert_eq!(scene.palette()[255], [0; 3]);
    command(&mut scene, b"PW\x03", &[1, 0]);
    assert_eq!(scene.palette(), &[[255; 3]; 256]);
    command(&mut scene, b"PW\x02", &[1, 0]);
    assert_eq!(scene.palette(), scene.logical_palette());
}

#[test]
fn fade_durations_are_native_bytes_so_256_behaves_like_zero() {
    let mut colors = [[7; 3]; 256];
    colors[255] = [1, 2, 3];
    for opcode in [&b"PF\x01"[..], b"PW\x01"] {
        let mut scene = Scene::with_palette(colors).unwrap();
        command(&mut scene, opcode, &[256]);
        assert_eq!(scene.palette()[255], [1, 2, 3], "{opcode:?}");
        command(&mut scene, b"PF\x03", &[1, 256]);
        assert_eq!(scene.palette()[0], [0; 3]);
    }
}

#[test]
fn j_positions_have_one_shot_precedence_relative_offsets_and_explicit_reset() {
    let mut scene = Scene::with_palette([[0; 3]; 256]).unwrap();
    command(&mut scene, b"J\x02", &[10, 10]);
    command(&mut scene, b"J\x01", &[3, 4]);
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(image())))
        .unwrap();
    assert_eq!(scene.surface().pixels()[5 * 640 + 5], 18);
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(image())))
        .unwrap();
    assert_eq!(scene.surface().pixels()[10 * 640 + 10], 18);
    command(&mut scene, b"J\x04", &[]);
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(image())))
        .unwrap();
    assert_eq!(scene.surface().pixels()[640 + 2], 18);
    command(&mut scene, b"J\0", &[50, 50]);
    scene
        .command(op(b"G\0"), &[0], |_| panic!("zero is not loaded"))
        .unwrap();
    scene
        .command(op(b"G\0"), &[1], |_| Ok(Some(image())))
        .unwrap();
    assert_eq!(scene.surface().pixels()[50 * 640 + 50], 0);
}

#[test]
fn missing_links_are_a_reported_native_noop_but_decode_errors_propagate() {
    let mut scene = Scene::with_palette([[0; 3]; 256]).unwrap();
    for _ in 0..2 {
        scene.command(op(b"G\0"), &[340], |_| Ok(None)).unwrap();
    }
    assert_eq!(scene.missing_images(), &[340]);
    assert!(
        scene
            .command(op(b"G\0"), &[1], |_| Err(Error::Bounds("test")))
            .is_err()
    );
}

#[test]
fn nonoverlapping_animated_copy_endpoints_match_each_native_direction() {
    for effect in 1..=4 {
        let mut scene = Scene::with_palette(palette()).unwrap();
        command(&mut scene, b"CF", &[20, 10, 4, 3, 42]);
        assert_eq!(
            command(&mut scene, b"CE", &[20, 10, 4, 3, 30, 10, effect, 0, 0]),
            GraphicResult::Value(0)
        );
        assert_eq!(
            scene.surface().region(Rect::new(30, 10, 4, 3)).unwrap(),
            vec![42; 12]
        );
        assert!(
            scene
                .command(op(b"CE"), &[20, 10, 4, 3, 21, 10, effect, 0, 0], |_| Ok(
                    None
                ))
                .is_err()
        );
    }
}

#[test]
fn closing_a_menu_clears_the_message_window_until_ze_zero() {
    let mut scene = Scene::with_palette(palette()).unwrap();
    command(&mut scene, b"ZC", &[6, 18]);
    command(&mut scene, b"B\x03", &[1, 16, 16, 4, 3, 0]);
    command(&mut scene, b"B\x04", &[1, 0, 0, 0, 1, 0]);
    command(&mut scene, b"CF", &[16, 16, 4, 3, 7]);
    scene.menu_closed().unwrap();
    assert_eq!(scene.surface().pixels()[16 * 640 + 16], 18);
    command(&mut scene, b"CF", &[16, 16, 4, 3, 7]);
    command(&mut scene, b"ZE", &[0]);
    scene.menu_closed().unwrap();
    assert_eq!(scene.surface().pixels()[16 * 640 + 16], 7);
}

#[test]
fn message_windows_preserve_or_fill_the_interior_and_draw_seven_native_outlines() {
    let mut scene = Scene::with_palette(palette()).unwrap();
    command(&mut scene, b"CF", &[0, 0, 50, 50, 7]);
    command(&mut scene, b"ZC", &[5, 22]);
    command(&mut scene, b"ZC", &[6, 18]);
    command(&mut scene, b"B\x03", &[1, 16, 16, 4, 3, 1]);
    command(&mut scene, b"B\x04", &[1, 1, 0, 0, 1, 0]);
    assert_eq!(scene.surface().pixels()[16 * 640 + 16], 7);
    for (distance, expected) in [
        (7, 18),
        (6, 22),
        (5, 22),
        (4, 18),
        (3, 22),
        (2, 18),
        (1, 18),
    ] {
        assert_eq!(scene.surface().pixels()[16 * 640 + 16 - distance], expected);
    }
    command(&mut scene, b"Y", &[1, 0]);
    assert_eq!(scene.surface().pixels()[16 * 640 + 16], 18);
    command(&mut scene, b"B\x04", &[1, 0, 0, 0, 0, 1]);
    assert_eq!(scene.surface().pixels()[16 * 640 + 16], 7);
    assert_eq!(scene.surface().pixels()[16 * 640 + 9], 7);
    assert!(
        scene
            .command(op(b"B\x03"), &[0, 0, 0, 1, 1, 0], |_| Ok(None))
            .is_err()
    );
}

#[test]
fn indexed_png_roundtrips_the_palette_and_indices_without_rgb_conversion() {
    let mut palette = [[0; 3]; 256];
    palette[18] = [12, 34, 56];
    let frame = Frame {
        width: 2,
        height: 1,
        indices: vec![18, 0],
        palette,
    };
    let mut bytes = Vec::new();
    frame.write_png(&mut bytes).unwrap();
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    assert_eq!(
        decoder.info().palette.as_deref().unwrap()[54..57],
        [12, 34, 56]
    );
    let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
    let info = decoder.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Indexed);
    assert_eq!(&pixels[..2], &[18, 0]);
}

#[test]
fn the_wait_marker_is_transparent_msb_first_and_keeps_raw_index_255() {
    let mut scene = Scene::with_palette(palette()).unwrap();
    command(&mut scene, b"B\x03", &[1, 20, 30, 40, 50, 0]);
    command(&mut scene, b"B\x04", &[1, 0, 0, 0, 1, 0]);
    command(&mut scene, b"CF", &[0, 0, 100, 100, 7]);
    let mut bitmap = [0; 32];
    bitmap[0] = 0x81;
    bitmap[3] = 1;
    scene.wait_marker(&bitmap);
    // Native inclusive right/bottom minus sixteen gives (43,63).
    for (x, y, color) in [(43, 63, 255), (50, 63, 255), (44, 63, 7), (58, 64, 255)] {
        assert_eq!(scene.surface().pixels()[y * 640 + x], color);
    }
    command(&mut scene, b"ZC", &[1, 18]);
    scene.wait_marker(&bitmap);
    assert_eq!(scene.surface().pixels()[63 * 640 + 43], 255);
    command(&mut scene, b"ZC", &[7, 22]);
    scene.wait_marker(&bitmap);
    assert_eq!(scene.surface().pixels()[63 * 640 + 43], 22);
}

#[cfg(windows)]
#[test]
fn a_saved_font_that_is_not_installed_falls_back_to_the_default_face() {
    let mut scene = Scene::new().unwrap();
    match scene.select_saved_font("System35 Missing Face") {
        Ok(rejected) => {
            assert!(rejected.is_some(), "the missing face is reported");
            assert_eq!(scene.font_face(), system35_host::font::DEFAULT_FACE);
        }
        Err(error) => eprintln!("SKIP: the default Japanese font is unavailable: {error}"),
    }
    assert!(scene.set_font("System35 Missing Face").is_err());
}

#[test]
fn a_restored_save_with_a_size_zm_or_zs_would_refuse_changes_nothing() {
    let mut scene = Scene::with_palette([[0; 3]; 256]).unwrap();
    let mut bytes = [0u8; system35_core::asd::GRAPHICS_BYTES];
    bytes[0] = 20;
    bytes[2] = 24;
    scene.restore_save(&bytes).unwrap();
    for (at, size) in [(0, 0u16), (0, 256), (0, 65535), (2, 0), (2, 300)] {
        let mut bad = bytes;
        bad[at..at + 2].copy_from_slice(&size.to_le_bytes());
        bad[20] = 9;
        assert!(scene.restore_save(&bad).is_err(), "{at} {size}");
        assert_eq!(scene.menu_geometry().1, 24, "the choice size is kept");
    }
}

#[test]
fn window_one_starts_at_the_native_initial_rectangles() {
    let mut scene = Scene::with_palette([[0; 3]; 256]).unwrap();
    command(&mut scene, b"B\x02", &[1, 0, 0, 0, 0, 0]);
    assert_eq!(scene.menu_geometry().0, Rect::new(450, 100, 150, 100));
}
