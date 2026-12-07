use system35_core::sco::{
    BinaryOp, ExecutablePage, Expression, IntegerEncoding, Opcode, Page, Token, VariableEncoding,
};
use system35_core::vm::{
    ChoiceOption, ErrorKind, Event, GraphicResult, Host, PointerSample, TextDraw, Vm,
};

#[derive(Default)]
struct Clock(u32);
impl Host for Clock {
    fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
    fn ticks(&self) -> u32 {
        self.0
    }
    fn advance(&mut self, milliseconds: u32) {
        self.0 = self.0.wrapping_add(milliseconds);
    }
    fn random(&mut self, _: u16) -> u16 {
        1
    }
}

#[test]
fn cancelled_zz0_continues_after_the_command_and_a_confirmed_quit_halts() {
    struct Questions {
        clock: Clock,
        count: usize,
    }
    impl Host for Questions {
        fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
        fn ticks(&self) -> u32 {
            self.clock.ticks()
        }
        fn advance(&mut self, n: u32) {
            self.clock.advance(n);
        }
        fn random(&mut self, _: u16) -> u16 {
            1
        }
        fn request_quit(&mut self) -> Result<bool, ErrorKind> {
            self.count += 1;
            Ok(self.count == 2)
        }
    }
    let bytes = page(0, b"ZZ\0!\x8a\x47\x7fZZ\0!\x8a\x49\x7f");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(20).unwrap();
    let mut host = Questions {
        clock: Clock::default(),
        count: 0,
    };
    while vm.step(&page, &mut host).unwrap() != Event::Halt {}
    assert_eq!(host.count, 2);
    assert_eq!(vm.variable(10).unwrap(), 7);
}

#[test]
fn y3_uses_the_hosts_wait_result_and_mode_changes_preserve_v0() {
    struct Wait {
        clock: Clock,
        calls: Vec<u16>,
    }
    impl Host for Wait {
        fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
        fn ticks(&self) -> u32 {
            self.clock.ticks()
        }
        fn advance(&mut self, ms: u32) {
            self.clock.advance(ms);
        }
        fn random(&mut self, _: u16) -> u16 {
            1
        }
        fn wait(&mut self, value: u16) -> Result<u16, ErrorKind> {
            self.calls.push(value);
            Ok(32)
        }
    }
    let bytes = page(
        0,
        b"!\x80\x49\x7fY\x43\x7f\x27\x10\x7f!\x81\x80\x7fY\x43\x7f\x41\x7fZZ\0",
    );
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(50).unwrap();
    let mut host = Wait {
        clock: Clock::default(),
        calls: Vec::new(),
    };
    while vm.step(&page, &mut host).unwrap() != Event::Halt {}
    assert_eq!(host.calls, [10000, 1]);
    assert_eq!(vm.variable(1).unwrap(), 9);
    assert_eq!(vm.variable(0).unwrap(), 32);
}

#[test]
fn zg_counts_successful_image_loads_without_changing_v0() {
    struct Images;
    impl Host for Images {
        fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
        fn ticks(&self) -> u32 {
            0
        }
        fn advance(&mut self, _: u32) {}
        fn random(&mut self, _: u16) -> u16 {
            1
        }
        fn graphics(
            &mut self,
            op: Opcode,
            values: &[u16],
            _: Option<&[u8]>,
        ) -> Result<GraphicResult, ErrorKind> {
            Ok(if op.bytes() == b"G\0" && values == [3] {
                GraphicResult::ImageLoaded(3)
            } else {
                GraphicResult::Done
            })
        }
    }
    // Base v10: only successful image 3 increments v13; image 4 is missing.
    let bytes = page(
        0,
        b"!\x80\x47\x7fZG\x8a\x7fG\0\x43\x7fG\0\x43\x7fG\0\x44\x7fZZ\0",
    );
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(50).unwrap();
    while vm.step(&page, &mut Images).unwrap() != Event::Halt {}
    assert_eq!(vm.variable(0).unwrap(), 7);
    assert_eq!(vm.variable(13).unwrap(), 2);
    assert_eq!(vm.variable(14).unwrap(), 0);
}

#[test]
fn im_distinguishes_outside_inactive_and_inside_samples() {
    struct Pointer(PointerSample);
    impl Host for Pointer {
        fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
        fn ticks(&self) -> u32 {
            0
        }
        fn advance(&mut self, _: u32) {}
        fn random(&mut self, _: u16) -> u16 {
            1
        }
        fn pointer_sample(
            &mut self,
            _: system35_core::vm::Location,
        ) -> Result<PointerSample, ErrorKind> {
            Ok(self.0)
        }
    }
    for (sample, expected) in [
        (PointerSample::Unchanged, [7, 8, 9]),
        (PointerSample::Inactive, [0, 8, 9]),
        (PointerSample::Position([30, 40, 48]), [48, 30, 40]),
    ] {
        let bytes = page(
            0,
            b"!\x80\x47\x7f!\x81\x48\x7f!\x82\x49\x7fIM\x81\x7f\x82\x7fZZ\0",
        );
        let page = ExecutablePage::decode(&bytes).unwrap();
        let mut vm = Vm::new(20).unwrap();
        while vm.step(&page, &mut Pointer(sample)).unwrap() != Event::Halt {}
        assert_eq!(
            [
                vm.variable(0).unwrap(),
                vm.variable(1).unwrap(),
                vm.variable(2).unwrap()
            ],
            expected
        );
    }
}

#[test]
fn live_input_polls_allow_waiting_but_headless_polls_keep_the_silent_loop_limit() {
    struct Pointer {
        live: bool,
        polls: usize,
    }
    impl Host for Pointer {
        fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
        fn ticks(&self) -> u32 {
            0
        }
        fn advance(&mut self, _: u32) {}
        fn random(&mut self, _: u16) -> u16 {
            1
        }
        fn pointer_sample(
            &mut self,
            _: system35_core::vm::Location,
        ) -> Result<PointerSample, ErrorKind> {
            self.polls += 1;
            if self.polls == 10 {
                Err(ErrorKind::HostUnavailable("input ended"))
            } else {
                Ok(PointerSample::Unchanged)
            }
        }
        fn live_input(&self) -> bool {
            self.live
        }
    }
    let bytes = page(0, b"IM\x81\x7f\x82\x7f@\x20\0\0\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    for live in [false, true] {
        let mut vm = Vm::new(3).unwrap();
        let mut host = Pointer { live, polls: 0 };
        let error = loop {
            if let Err(error) = vm.step(&page, &mut host) {
                break error;
            }
        };
        assert_eq!(
            error.kind,
            if live {
                ErrorKind::HostUnavailable("input ended")
            } else {
                ErrorKind::StepLimit(3)
            }
        );
        assert_eq!(host.polls, if live { 10 } else { 2 });
    }
}

fn page(id: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = b"S350".to_vec();
    bytes.extend(32u32.to_le_bytes());
    bytes.extend((32 + body.len() as u32).to_le_bytes());
    bytes.extend(id.to_le_bytes());
    bytes.resize(32, 0);
    bytes.extend(body);
    bytes
}

fn execute(
    vm: &mut Vm,
    pages: &[Vec<u8>],
    host: &mut Clock,
) -> Result<Vec<Vec<u8>>, system35_core::vm::Error> {
    let decoded: Vec<_> = pages
        .iter()
        .map(|bytes| ExecutablePage::decode(bytes).unwrap())
        .collect();
    let mut messages = Vec::new();
    loop {
        match vm.step(&decoded[vm.page() as usize], host)? {
            Event::Continue => {}
            Event::Message { bytes, .. } => messages.push(bytes),
            Event::Draw(_) => {}
            Event::Choice { .. } => panic!("unanswered choice in fixture"),
            Event::Halt => return Ok(messages),
        }
    }
}

#[derive(Default)]
struct GraphicsHost {
    text: Vec<(u16, u16, Vec<u8>)>,
    menus: usize,
    closed: usize,
    clears: usize,
    fail: bool,
}
impl Host for GraphicsHost {
    fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
    fn ticks(&self) -> u32 {
        0
    }
    fn advance(&mut self, _: u32) {}
    fn random(&mut self, _: u16) -> u16 {
        1
    }
    fn graphics(
        &mut self,
        opcode: Opcode,
        _: &[u16],
        _: Option<&[u8]>,
    ) -> Result<GraphicResult, ErrorKind> {
        if self.fail {
            return Err(ErrorKind::HostUnavailable("synthetic graphics"));
        }
        Ok(if opcode.bytes() == b"PF\0" {
            GraphicResult::Value(37)
        } else {
            GraphicResult::Done
        })
    }
    fn text(&mut self, draw: &TextDraw) -> Result<(), ErrorKind> {
        self.text.push((draw.x, draw.y, draw.bytes.clone()));
        Ok(())
    }
    fn menu(&mut self, options: &[ChoiceOption]) -> Result<(), ErrorKind> {
        assert_eq!(options.len(), 1);
        self.menus += 1;
        Ok(())
    }
    fn menu_closed(&mut self) -> Result<(), ErrorKind> {
        self.closed += 1;
        Ok(())
    }
    fn text_cleared(&mut self) -> Result<(), ErrorKind> {
        self.clears += 1;
        Ok(())
    }
}

#[test]
fn graphics_hosts_receive_visible_and_offscreen_text_before_the_event() {
    let bytes = page(0, b"\x82\xa0T\x40\x7f\x40\x7f\x82\xa2ZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = GraphicsHost::default();
    loop {
        match vm.step(&page, &mut host).unwrap() {
            Event::Message { .. } => assert_eq!(host.text, vec![(16, 300, vec![0x82, 0xa0])]),
            Event::Draw(_) => assert_eq!(host.text[1], (0, 0, vec![0x82, 0xa2])),
            Event::Halt => break,
            _ => {}
        }
    }
    assert_eq!(host.text.len(), 2);
}

#[test]
fn completed_graphics_are_not_stubs_and_returned_words_reach_the_vm() {
    let bytes = page(0, b"PF\0\x41\x7fZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = GraphicsHost::default();
    vm.step(&page, &mut host).unwrap();
    assert_eq!(vm.variable(0).unwrap(), 37);
    assert_eq!(vm.coverage().commands[0].stubbed, 0);
    let mut vm = Vm::new(100).unwrap();
    vm.step(&page, &mut Clock::default()).unwrap();
    assert_eq!(vm.coverage().commands[0].stubbed, 1);
}

#[test]
fn fades_and_animated_copies_write_v0_even_without_a_graphics_host() {
    let commands: [&[u8]; 5] = [
        b"PF\0\x41\x7f",
        b"PF\x01\x41\x7f",
        b"PW\0\x41\x7f",
        b"PW\x01\x41\x7f",
        b"CE\x40\x7f\x40\x7f\x41\x7f\x41\x7f\x42\x7f\x42\x7f\x41\x7f\x40\x7f\x40\x7f",
    ];
    for command in commands {
        let mut body = b"!\x80\x45\x7f".to_vec();
        body.extend(command);
        body.extend(b"ZZ\0\x40\x7f");
        let mut vm = Vm::new(20).unwrap();
        execute(&mut vm, &[page(0, &body)], &mut Clock::default()).unwrap();
        assert_eq!(vm.variable(0).unwrap(), 0, "{command:?}");
    }
}

#[test]
fn graphics_errors_keep_the_instruction_location_and_do_not_continue() {
    let bytes = page(0, b"PF\0\x41\x7fZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = GraphicsHost {
        fail: true,
        ..GraphicsHost::default()
    };
    let error = vm.step(&page, &mut host).unwrap_err();
    assert_eq!(error.location.offset, 32);
    assert_eq!(error.kind, ErrorKind::HostUnavailable("synthetic graphics"));
}

#[test]
fn a_waiting_menu_is_drawn_once_and_choice_effects_settle_before_the_next_pc() {
    let bytes = page(0, b"$\x20\0\0\0\x82\xa0$]ZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = GraphicsHost::default();
    loop {
        if matches!(vm.step(&page, &mut host).unwrap(), Event::Choice { .. }) {
            break;
        }
    }
    for _ in 0..3 {
        assert!(matches!(
            vm.step(&page, &mut host).unwrap(),
            Event::Choice { .. }
        ));
    }
    assert_eq!(host.menus, 1);
    vm.choose(0).unwrap();
    assert_eq!(host.closed, 0);
    vm.settle(&mut host).unwrap();
    assert_eq!(host.closed, 1);
    vm.settle(&mut host).unwrap();
    assert!(matches!(vm.step(&page, &mut host).unwrap(), Event::Halt));
    assert_eq!(host.closed, 1);
}

#[test]
fn bottom_edge_newline_notifies_the_graphics_host_to_clear_the_window() {
    let bytes = page(0, b"T\x50\x7f\x01\x75\x7fRZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = GraphicsHost::default();
    loop {
        if matches!(vm.step(&page, &mut host).unwrap(), Event::Halt) {
            break;
        }
    }
    assert_eq!(host.clears, 1);
}

#[test]
fn runtime_cali_uses_unsigned_saturation_and_zero_division_for_all_operators() {
    let cases = [
        (BinaryOp::And, 6, 3, 2),
        (BinaryOp::Or, 6, 3, 7),
        (BinaryOp::Xor, 6, 3, 5),
        (BinaryOp::Multiply, 400, 200, 65535),
        (BinaryOp::Divide, 9, 0, 0),
        (BinaryOp::Divide, 9, 2, 4),
        (BinaryOp::Add, 60000, 60000, 65535),
        (BinaryOp::Subtract, 1, 2, 0),
        (BinaryOp::Equal, 3, 3, 1),
        (BinaryOp::Less, 65535, 1, 0),
        (BinaryOp::Greater, 65535, 1, 1),
        (BinaryOp::NotEqual, 4, 3, 1),
    ];
    for (operator, left, right, expected) in cases {
        let expression = Expression {
            tokens: vec![
                Token::Variable {
                    index: 0,
                    encoding: VariableEncoding::Byte,
                },
                Token::Variable {
                    index: 1,
                    encoding: VariableEncoding::Byte,
                },
                Token::Operator(operator),
                Token::End,
            ],
        };
        assert_eq!(
            expression.evaluate(|index| match index {
                0 => Some(left),
                1 => Some(right),
                _ => None,
            }),
            Some(expected),
            "{operator}"
        );
        assert_eq!(expression.constant(), None);
    }
    let invalid = Expression {
        tokens: vec![
            Token::Integer {
                value: 1,
                encoding: IntegerEncoding::Byte,
            },
            Token::Operator(BinaryOp::Add),
            Token::End,
        ],
    };
    assert_eq!(invalid.evaluate(|_| None), None);
}

#[test]
fn execution_follows_page_and_label_calls_instead_of_static_text_order() {
    let mut first = b"%\x41\x7f\x82\xa0&\x42\x7f".to_vec();
    first.extend(b"\x82\xa8R"); // Unreachable text still appears in static extraction.
    let second = b"\\\x2a\0\0\0\x82\xa2%\x40\x7f\x82\xa4\\\0\0\0\0";
    let third = b"\x82\xa6ZZ\0\x40\x7f";
    let pages = [page(0, &first), page(1, second), page(2, third)];
    let mut vm = Vm::new(100).unwrap();
    let messages = execute(&mut vm, &pages, &mut Clock::default()).unwrap();
    assert_eq!(
        messages,
        [b"\x82\xa4", b"\x82\xa2", b"\x82\xa0", b"\x82\xa6"]
    );
}

#[test]
fn both_conditionals_and_the_low_byte_quirk_choose_the_native_path() {
    // } sees AL=0 for 256 and skips v0=1. { sees AX=256 and does not jump.
    let mut body = b"}\x01\0\x7f\x04!\x80\x41\x7f!\x81\x80\x7f{\x01\0\x7f".to_vec();
    body.extend(57u32.to_le_bytes());
    body.extend(b"!\x80\x42\x7fZZ\0\x40\x7f");
    let mut vm = Vm::new(20).unwrap();
    execute(&mut vm, &[page(0, &body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(0).unwrap(), 2);
    assert_eq!(
        vm.variable(1).unwrap(),
        0,
        "the skipped assignment must not run"
    );
}

#[test]
fn arrays_keep_scalar_base_indices_and_the_native_end_boundary() {
    let body = b"DC\x41\x7f\x42\x7f\x41\x7f\
        DS\x81\x7f\x82\x7f\x41\x7f\x41\x7f\
        DF\x82\x7f\x42\x7f\x49\x7f\
        !\x81\x41\x7f!\x82\x47\x7f!\x80\x4b\x7f!\x83\x82\x7f\
        !\x81\x42\x7f!\x82\x46\x7f\
        DR\x82\x7f!\x82\x45\x7fZZ\0\x40\x7f";
    let mut vm = Vm::new(100).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(
        vm.variable(3).unwrap(),
        7,
        "array index N remains accessible"
    );
    assert_eq!(
        vm.variable(0).unwrap(),
        6,
        "index N+1 falls back to scalar zero"
    );
    assert_eq!(vm.variable(2).unwrap(), 5, "DR restores scalar storage");
    assert!(vm.variable(8192).is_err());
}

#[test]
fn data_table_and_f3_reads_do_not_move_the_code_cursor() {
    let mut body = b"#\x32\0\0\0\x41\x7fF\x03\x80\x7f\x41\x7fZZ\0\x40\x7f".to_vec();
    body.extend(54u32.to_le_bytes());
    body.extend(12u16.to_le_bytes());
    body.extend(345u16.to_le_bytes());
    let mut vm = Vm::new(20).unwrap();
    execute(&mut vm, &[page(0, &body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(0).unwrap(), 345);
}

#[test]
fn labels_split_messages_without_splitting_a_runtime_message() {
    // A label at the second character splits the static representation.
    let body = b"\x82\xa0\x82\xa2ZZ\0\x40\x7f@\x22\0\0\0";
    let bytes = page(0, body);
    assert!(
        Page::decode(&bytes)
            .unwrap()
            .instructions
            .iter()
            .all(|model| model.unwrap().offset != 33)
    );
    let mut vm = Vm::new(20).unwrap();
    let messages = execute(&mut vm, &[bytes], &mut Clock::default()).unwrap();
    assert_eq!(messages, [b"\x82\xa0\x82\xa2"]);
}

#[test]
fn hang_guard_resets_on_each_message_and_blocks_a_silent_loop() {
    let bytes = page(0, b"\x82\xa0@\x20\0\0\0");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(2).unwrap();
    for _ in 0..20 {
        vm.step(&decoded, &mut Clock::default()).unwrap();
    }
    let bytes = page(0, b"@\x20\0\0\0");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(2).unwrap();
    for _ in 0..2 {
        vm.step(&decoded, &mut Clock::default()).unwrap();
    }
    assert_eq!(
        vm.step(&decoded, &mut Clock::default()).unwrap_err().kind,
        ErrorKind::StepLimit(2)
    );
}

#[test]
fn timer_results_follow_the_host_clock_instead_of_a_fixed_zero() {
    let body = b"ZT\x01\x40\x7fY\x43\x7f\x00\x3c\x7fZT\x05\x80\x7fZZ\0\x40\x7f";
    let mut vm = Vm::new(20).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(0).unwrap(), 100);
}

#[test]
fn unsupported_commands_wrong_pages_and_return_markers_are_typed_errors() {
    let mut vm = Vm::new(20).unwrap();
    let bytes = page(1, b"R");
    assert_eq!(
        vm.step(
            &ExecutablePage::decode(&bytes).unwrap(),
            &mut Clock::default()
        )
        .unwrap_err()
        .kind,
        ErrorKind::WrongPage(1)
    );
    let bytes = page(0, b"U\xffR");
    let error = vm
        .step(
            &ExecutablePage::decode(&bytes).unwrap(),
            &mut Clock::default(),
        )
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("VM page 0 at 0x00000020: unimplemented command U\\xff")
    );
    let mut vm = Vm::new(20).unwrap();
    let error = execute(&mut vm, &[page(0, b"%\x40\x7f")], &mut Clock::default()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Stack("empty return"));
    let mut vm = Vm::new(20).unwrap();
    let error = execute(
        &mut vm,
        &[page(0, b"\\\x25\0\0\0%\x40\x7f")],
        &mut Clock::default(),
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Stack("return marker mismatch"));
}

#[test]
fn recursive_calls_are_bounded_by_native_stack_bytes() {
    let mut vm = Vm::new(2000).unwrap();
    let error = execute(&mut vm, &[page(0, b"\\\x20\0\0\0")], &mut Clock::default()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Stack("overflow"));
}

#[test]
fn literal_h_and_x_share_one_buffer_until_the_next_non_text_command() {
    let body = b"MS\x41\x7f\x82\xa2:\x82\xa0H\x02\x4c\x7fX\x41\x7fRZZ\0";
    let mut vm = Vm::new(30).unwrap();
    let messages = execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(messages, [b"\x82\xa0\x82\x50\x82\x51\x82\xa2"]);
    assert_eq!(vm.coverage().messages, 1);
    assert_eq!(vm.coverage().instructions, 6);
}

#[test]
fn numeric_text_pads_and_keeps_the_rightmost_digits_at_the_requested_width() {
    let mut vm = Vm::new(30).unwrap();
    let body = b"H\x03\x41\x7fRH\x01\x4c\x7fRH\0\x40\x7fZZ\0";
    let messages = execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(
        messages,
        [
            b"\x81\x40\x81\x40\x82\x50".as_slice(),
            b"\x82\x51",
            b"\x82\x4f"
        ]
    );
}

#[test]
fn offscreen_text_is_a_draw_event_and_does_not_reset_the_guard() {
    let bytes = page(0, b"T\x02\x80\x7f\x40\x7f\x82\xa0@\x28\0\0\0");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(5).unwrap();
    let mut host = Clock::default();
    let mut draws = 0;
    loop {
        match vm.step(&decoded, &mut host) {
            Ok(Event::Draw(draw)) => {
                draws += 1;
                assert_eq!(draw.x, 640);
                assert_eq!(draw.bytes, b"\x82\xa0");
            }
            Ok(Event::Continue) => {}
            Err(error) => {
                assert_eq!(error.kind, ErrorKind::StepLimit(5));
                break;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(draws > 0);
    assert_eq!(vm.coverage().messages, 0);
}

#[test]
fn choice_text_and_open_state_survive_page_changes() {
    let pages = [
        page(0, b"$\x21\0\0\0%\x41\x7f"),
        page(1, b"\x82\xa0$&\x42\x7f"),
        page(2, b"]\x82\xa2ZZ\0"),
    ];
    let decoded: Vec<_> = pages
        .iter()
        .map(|b| ExecutablePage::decode(b).unwrap())
        .collect();
    let mut vm = Vm::new(30).unwrap();
    let mut host = Clock::default();
    loop {
        if matches!(
            vm.step(&decoded[vm.page() as usize], &mut host).unwrap(),
            Event::Choice { .. }
        ) {
            break;
        }
    }
    assert_eq!(vm.options()[0].bytes, b"\x82\xa0");
    let count = vm.coverage().instructions;
    assert!(matches!(
        vm.step(&decoded[2], &mut host).unwrap(),
        Event::Choice { .. }
    ));
    assert_eq!(vm.coverage().instructions, count);
    assert!(matches!(
        vm.choose(2).unwrap_err().kind,
        ErrorKind::Choice(2)
    ));
    vm.choose(1).unwrap();
    let messages = execute(&mut vm, &pages, &mut host).unwrap();
    assert_eq!(messages, [b"\x82\xa2"]);
    assert_eq!(vm.coverage().choices, 1);
}

#[test]
fn an_empty_choice_label_is_valid_and_an_empty_menu_does_not_wait() {
    let bytes = page(0, b"]$\x28\0\0\0$]ZZ\0");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(20).unwrap();
    let mut host = Clock::default();
    assert_eq!(vm.step(&decoded, &mut host).unwrap(), Event::Continue);
    while !matches!(vm.step(&decoded, &mut host).unwrap(), Event::Choice { .. }) {}
    assert!(vm.options()[0].bytes.is_empty());
    assert_eq!(vm.coverage().messages, 0);
    vm.choose(1).unwrap();
    assert_eq!(vm.step(&decoded, &mut host).unwrap(), Event::Halt);
}

#[test]
fn cancelling_a_choice_falls_through_and_clears_the_targets() {
    let bytes = page(0, b"$\x2c\0\0\0$]\x82\xa0ZZ\0\x82\xa2ZZ\0");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(20).unwrap();
    let mut host = Clock::default();
    while !matches!(vm.step(&decoded, &mut host).unwrap(), Event::Choice { .. }) {}
    let after = vm.offset();
    vm.choose(0).unwrap();
    assert_eq!(vm.offset(), after);
    assert!(vm.options().is_empty());
    assert_eq!(
        execute(&mut vm, &[bytes], &mut host).unwrap(),
        [b"\x82\xa0"]
    );
}

#[test]
fn fresh_save_queries_leave_lp_destination_and_zero_lt_and_qt_spans() {
    let mut body = Vec::new();
    for index in 1..=16 {
        body.extend([b'!', 0x80 + index, 0x49, 0x7f]);
    }
    body.extend(b"LP\x41\x7f\x81\x7f\x44\x7fLT\x41\x7f\x82\x7fQT\x41\x7f\x88\x7fZZ\0");
    let mut vm = Vm::new(20).unwrap();
    execute(&mut vm, &[page(0, &body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(0).unwrap(), 255);
    assert_eq!(vm.variable(1).unwrap(), 9);
    for index in 2..14 {
        assert_eq!(vm.variable(index).unwrap(), 0);
    }
    assert_eq!(vm.variable(14).unwrap(), 9);
    assert_eq!(
        vm.coverage()
            .commands
            .iter()
            .filter(|c| c.stubbed == 1)
            .count(),
        0
    );
}

#[test]
fn resolving_a_page_entry_uses_its_header_without_executing_it() {
    let bytes = page(0, b"ZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    assert!(vm.save_bytes().is_err());
    vm.enter_page(&page).unwrap();
    assert_eq!(vm.offset(), Some(page.header.header_size));
    assert_eq!(vm.coverage().instructions, 0);
    assert_eq!(
        system35_core::asd::Save::read(&vm.save_bytes().unwrap())
            .unwrap()
            .pc,
        page.header.header_size
    );
    assert!(matches!(
        vm.step(&page, &mut Clock::default()).unwrap(),
        Event::Halt
    ));
}

#[test]
fn nb_uses_memmove_for_overlapping_contiguous_spans() {
    let body = b"!\x8a\x41\x7f!\x8b\x42\x7f!\x8c\x43\x7fNB\x8b\x7f\x8a\x7f\x43\x7fZZ\0";
    let mut vm = Vm::new(20).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(
        (10..14)
            .map(|i| vm.variable(i).unwrap())
            .collect::<Vec<_>>(),
        [1, 1, 2, 3]
    );
}

#[test]
fn saved_word_blocks_restore_in_parts_to_the_requested_destination() {
    let body = b"!\x8a\x41\x7f!\x8b\x42\x7f!\x8c\x43\x7fUS\x8a\x7f\x43\x7f\
        UG\x94\x7f\x42\x7fUG\x9e\x7f\x41\x7fZZ\0";
    let mut vm = Vm::new(30).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(20).unwrap(), 2);
    assert_eq!(vm.variable(21).unwrap(), 3);
    assert_eq!(vm.variable(30).unwrap(), 1);
    assert_eq!(
        vm.coverage()
            .commands
            .iter()
            .find(|c| c.opcode.bytes() == b"UG")
            .unwrap()
            .stubbed,
        0
    );
}

#[test]
fn saved_words_share_the_native_stack_limit_and_markers_with_calls() {
    let mut vm = Vm::new(20).unwrap();
    let error = execute(
        &mut vm,
        &[page(0, b"US\x80\x7f\x10\0\x7fZZ\0")],
        &mut Clock::default(),
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Stack("overflow"));
    let mut vm = Vm::new(20).unwrap();
    let error = execute(
        &mut vm,
        &[page(0, b"US\x80\x7f\x41\x7f%\x40\x7f")],
        &mut Clock::default(),
    )
    .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Stack(_)));
}

#[test]
fn oversized_text_returns_a_bounded_error() {
    let mut body = vec![0xa6; 256];
    body.extend(b"ZZ\0");
    let mut vm = Vm::new(20).unwrap();
    let error = execute(&mut vm, &[page(0, &body)], &mut Clock::default()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Bounds("native message buffer"));
}

#[test]
fn fast_text_retains_compact_conversion_after_zh() {
    let mut vm = Vm::new(20).unwrap();
    let bytes = page(0, b"ZH\x41\x7f\xa6ZZ\0");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut host = Clock::default();
    loop {
        match vm.step(&decoded, &mut host).unwrap() {
            Event::Message { compact, .. } => {
                assert!(compact);
                break;
            }
            Event::Continue => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn date_query_clears_contiguous_array_words_without_touching_scalar_neighbors() {
    let body = b"DC\x41\x7f\x4a\x7f\x41\x7fDS\x81\x7f\x82\x7f\x41\x7f\x41\x7f\
        DF\x82\x7f\x48\x7f\x49\x7f!\x84\x45\x7fLT\x41\x7f\x82\x7f\
        !\x83\x82\x7f!\x81\x46\x7fZZ\0";
    let mut vm = Vm::new(30).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(0).unwrap(), 255);
    assert_eq!(vm.variable(3).unwrap(), 0);
    assert_eq!(vm.variable(2).unwrap(), 9);
    assert_eq!(vm.variable(4).unwrap(), 5);
}

#[test]
fn zero_word_restore_preserves_a_nonempty_block_and_discards_an_empty_marker() {
    let body = b"US\x80\x7f\x40\x7fUG\x80\x7f\x40\x7f!\x8a\x41\x7f\
        US\x8a\x7f\x41\x7fUG\x94\x7f\x40\x7fUG\x94\x7f\x41\x7fZZ\0";
    let mut vm = Vm::new(30).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(20).unwrap(), 1);
}

#[test]
fn missing_host_capabilities_are_not_memory_bounds_errors() {
    for body in [b"ZZ\x03\x81\x7f".as_slice(), b"IM\x81\x7f\x82\x7f", b"IK\0"] {
        let mut vm = Vm::new(20).unwrap();
        let error = execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap_err();
        assert!(error.to_string().contains("host unavailable:"), "{error}");
        assert!(matches!(error.kind, ErrorKind::HostUnavailable(_)));
    }
}

#[test]
fn saves_remain_queryable_and_partial_writes_update_the_same_slot() {
    let body = b"!\x8a\x47\x7fQD\x41\x7f!\x8a\x49\x7f\
        LP\x41\x7f\x8a\x7f\x41\x7f!\x8b\x80\x7f!\x8c\x8a\x7f\
        !\x8a\x45\x7fQP\x41\x7f\x8a\x7f\x41\x7f!\x8d\x80\x7f\
        !\x8a\x40\x7fLP\x41\x7f\x8a\x7f\x41\x7f\
        LT\x41\x7f\x94\x7fQT\x41\x7f\x9a\x7fZZ\0";
    let mut vm = Vm::new(100).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(11).unwrap(), 0, "LP must find the QD slot");
    assert_eq!(vm.variable(12).unwrap(), 7, "QD retains the saved words");
    assert_eq!(vm.variable(13).unwrap(), 1, "QP reports success");
    assert_eq!(vm.variable(10).unwrap(), 5, "LP sees the later QP write");
    assert_eq!(vm.variable(0).unwrap(), 0, "QT finds the slot");
    let date: Vec<_> = (20..26).map(|i| vm.variable(i).unwrap()).collect();
    assert_eq!(date, [2000, 1, 1, 0, 0, 0]);
    assert_eq!(
        date,
        (26..32)
            .map(|i| vm.variable(i).unwrap())
            .collect::<Vec<_>>()
    );
    let mut fresh = Vm::new(100).unwrap();
    execute(
        &mut fresh,
        &[page(0, b"LP\x41\x7f\x8a\x7f\x41\x7fZZ\0")],
        &mut Clock::default(),
    )
    .unwrap();
    assert_eq!(
        fresh.variable(0).unwrap(),
        255,
        "slots are private to a VM run"
    );
}

#[test]
fn partial_save_writes_do_not_create_a_missing_slot() {
    let mut vm = Vm::new(100).unwrap();
    execute(
        &mut vm,
        &[page(0, b"QP\x42\x7f\x8a\x7f\x41\x7fZZ\0")],
        &mut Clock::default(),
    )
    .unwrap();
    assert_eq!(vm.variable(0).unwrap(), 255);
}

#[test]
fn partial_reads_after_a_zero_length_truncation_use_the_bytes_still_present() {
    // v10 = 7; QD 1; QP 1, v20, 0 truncates at v20's word; v10 = 9;
    // LP 1, v10, 1 still finds v10 before the truncation point.
    let body = b"!\x8a\x47\x7fQD\x41\x7fQP\x41\x7f\x94\x7f\x40\x7f!\x8b\x80\x7f\
        !\x8a\x49\x7fLP\x41\x7f\x8a\x7f\x41\x7f!\x8c\x80\x7f\
        QP\x41\x7f\x8a\x7f\x41\x7fZZ\0";
    let mut vm = Vm::new(100).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(11).unwrap(), 1, "the truncating QP succeeds");
    assert_eq!(vm.variable(12).unwrap(), 0, "LP reads a truncated slot");
    assert_eq!(vm.variable(10).unwrap(), 7, "LP restores the saved word");
    assert_eq!(vm.variable(0).unwrap(), 1, "QP writes a truncated slot");
}

#[test]
fn a_second_full_save_replaces_the_slot_contents() {
    let body = b"!\x8a\x47\x7fQD\x41\x7f!\x8a\x49\x7fQD\x41\x7f!\x8a\x43\x7f\
        LP\x41\x7f\x8a\x7f\x41\x7fZZ\0";
    let mut vm = Vm::new(100).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(0).unwrap(), 0);
    assert_eq!(vm.variable(10).unwrap(), 9, "LP reads the later QD");
}

#[test]
fn partial_writes_refresh_the_slot_time_reported_by_lt() {
    let bytes = page(
        0,
        b"QD\x41\x7fQP\x41\x7f\x8a\x7f\x41\x7fLT\x41\x7f\x94\x7fZZ\0",
    );
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut clock = Clock::default();
    assert!(matches!(
        vm.step(&decoded, &mut clock).unwrap(),
        Event::Continue
    ));
    clock.0 = 61_000;
    while !matches!(vm.step(&decoded, &mut clock).unwrap(), Event::Halt) {}
    let date: Vec<_> = (20..26).map(|i| vm.variable(i).unwrap()).collect();
    assert_eq!(date, [2000, 1, 1, 0, 1, 1]);
}

#[test]
fn a_saved_slot_restores_words_and_normalizes_zero_and_large_slot_numbers() {
    for (saved, queried) in [(0x40, 0x41), (0x5a, 0x5b)] {
        let mut body = b"!\x8a\x47\x7fQD".to_vec();
        body.extend([saved, 0x7f]);
        body.extend(b"!\x8a\x49\x7fLP");
        body.extend([queried, 0x7f]);
        body.extend(b"\x8a\x7f\x41\x7fZZ\0");
        let mut vm = Vm::new(100).unwrap();
        execute(&mut vm, &[page(0, &body)], &mut Clock::default()).unwrap();
        assert_eq!(vm.variable(10).unwrap(), 7);
        assert_eq!(vm.variable(0).unwrap(), 0);
    }
}

#[test]
fn native_choice_capacity_accepts_fifteen_and_rejects_the_sixteenth() {
    for count in [15, 16] {
        let mut body = Vec::new();
        for _ in 0..count {
            body.extend(b"$\x20\0\0\0$");
        }
        body.push(b']');
        let bytes = page(0, &body);
        let decoded = ExecutablePage::decode(&bytes).unwrap();
        let mut vm = Vm::new(100).unwrap();
        let result = loop {
            match vm.step(&decoded, &mut Clock::default()) {
                Ok(Event::Continue) => {}
                result => break result,
            }
        };
        if count == 15 {
            assert!(matches!(result.unwrap(), Event::Choice { .. }));
            assert_eq!(vm.options().len(), 15);
        } else {
            assert_eq!(
                result.unwrap_err().kind,
                ErrorKind::Bounds("native choice count")
            );
        }
    }
}

#[test]
fn strings_reserve_the_fiftieth_byte_for_nul_and_x_stops_at_embedded_nul() {
    for length in [49, 50] {
        let mut body = b"MS\x41\x7f".to_vec();
        body.extend(std::iter::repeat_n(b'A', length));
        body.extend(b":X\x41\x7fZZ\0");
        let mut vm = Vm::new(20).unwrap();
        let result = execute(&mut vm, &[page(0, &body)], &mut Clock::default());
        if length == 49 {
            assert_eq!(result.unwrap(), [vec![b'A'; 49]]);
        } else {
            assert_eq!(
                result.unwrap_err().kind,
                ErrorKind::Bounds("string exceeds its slot")
            );
        }
    }
    let mut vm = Vm::new(20).unwrap();
    assert_eq!(
        execute(
            &mut vm,
            &[page(0, b"MS\x41\x7fA\0B:X\x41\x7fZZ\0")],
            &mut Clock::default()
        )
        .unwrap(),
        [b"A"]
    );
}

#[test]
fn a_call_can_fill_the_last_seven_bytes_of_the_native_stack() {
    let body = b"US\x80\x7f\x0f\xfa\x7f\\\x2f\0\0\0ZZ\0\\\0\0\0\0";
    let mut vm = Vm::new(20).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
}

#[test]
fn df_uses_the_static_offset_even_when_the_base_variable_is_nonzero() {
    let body = b"DC\x41\x7f\x4a\x7f\x41\x7fDS\x81\x7f\x82\x7f\x41\x7f\x41\x7f\
        !\x81\x45\x7fDF\x82\x7f\x42\x7f\x49\x7f!\x84\x82\x7f\
        !\x81\x40\x7f!\x83\x82\x7fZZ\0";
    let mut vm = Vm::new(20).unwrap();
    execute(&mut vm, &[page(0, body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(3).unwrap(), 9);
    assert_eq!(vm.variable(4).unwrap(), 0);
}

#[test]
fn answering_a_choice_resets_the_limit_and_waiting_does_not_execute() {
    let bytes = page(0, b"$\x20\0\0\0$]");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(3).unwrap();
    let mut host = Clock::default();
    for visit in 1..=20 {
        while !matches!(vm.step(&decoded, &mut host).unwrap(), Event::Choice { .. }) {}
        for _ in 0..10 {
            assert!(matches!(
                vm.step(&decoded, &mut host).unwrap(),
                Event::Choice { .. }
            ));
        }
        assert_eq!(vm.coverage().instructions, visit * 3);
        vm.choose(1).unwrap();
    }
}
