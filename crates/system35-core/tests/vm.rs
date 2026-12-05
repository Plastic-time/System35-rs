use system35_core::sco::{
    BinaryOp, Expression, IntegerEncoding, Opcode, Page, Token, VariableEncoding,
};
use system35_core::vm::{ErrorKind, Event, Host, Vm};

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
        .map(|bytes| Page::decode(bytes).unwrap())
        .collect();
    let mut messages = Vec::new();
    loop {
        match vm.step(&decoded[vm.page() as usize], host)? {
            Event::Continue => {}
            Event::Message { bytes, .. } => messages.push(bytes),
            Event::Halt => return Ok(messages),
        }
    }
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
    let mut body = b"}\x01\0\x7f\x04!\x80\x41\x7f{\x01\0\x7f".to_vec();
    body.extend(53u32.to_le_bytes());
    body.extend(b"!\x80\x42\x7fZZ\0\x40\x7f");
    let mut vm = Vm::new(20).unwrap();
    execute(&mut vm, &[page(0, &body)], &mut Clock::default()).unwrap();
    assert_eq!(vm.variable(0).unwrap(), 2);
}

#[test]
fn arrays_keep_scalar_base_indices_and_the_native_end_boundary() {
    let body = b"DC\x41\x7f\x42\x7f\x41\x7f\
        DS\x81\x7f\x82\x7f\x41\x7f\x41\x7f\
        DF\x82\x7f\x42\x7f\x49\x7f\
        !\x81\x41\x7f!\x82\x47\x7f!\x83\x82\x7f\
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
    let decoded = Page::decode(&bytes).unwrap();
    assert!(decoded.instructions.at_offset(33).unwrap().is_none());
    let mut vm = Vm::new(20).unwrap();
    let messages = execute(&mut vm, &[bytes], &mut Clock::default()).unwrap();
    assert_eq!(messages, [b"\x82\xa0\x82\xa2"]);
}

#[test]
fn hang_guard_resets_on_each_message_and_blocks_a_silent_loop() {
    let bytes = page(0, b"\x82\xa0@\x20\0\0\0");
    let decoded = Page::decode(&bytes).unwrap();
    let mut vm = Vm::new(2).unwrap();
    for _ in 0..20 {
        vm.step(&decoded, &mut Clock::default()).unwrap();
    }
    let bytes = page(0, b"@\x20\0\0\0");
    let decoded = Page::decode(&bytes).unwrap();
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
        vm.step(&Page::decode(&bytes).unwrap(), &mut Clock::default())
            .unwrap_err()
            .kind,
        ErrorKind::WrongPage(1)
    );
    let bytes = page(0, b"X\x41\x7fR");
    let error = vm
        .step(&Page::decode(&bytes).unwrap(), &mut Clock::default())
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("VM page 0 at 0x00000020: unimplemented command X")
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
