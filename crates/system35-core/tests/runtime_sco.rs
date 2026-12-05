use system35_core::sco::{ErrorKind, ExecutablePage, InstructionKind, Operand, Page};

fn fixture(body: &[u8]) -> Vec<u8> {
    let mut bytes = b"S350".to_vec();
    bytes.extend(32u32.to_le_bytes());
    bytes.extend((32 + body.len() as u32).to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.resize(32, 0);
    bytes.extend(body);
    bytes
}

#[test]
fn runtime_g_layout_reads_a_second_operand_only_for_zero() {
    let bytes = fixture(b"G\x02\x80\x7f\x41\x7fR");
    assert!(Page::decode(&bytes).is_err());
    let page = ExecutablePage::decode(&bytes).unwrap();
    for (value, expected) in [(0, 6), (1, 4), (65535, 4)] {
        let instruction = page.instruction(32, false, |_| Some(value)).unwrap();
        assert_eq!(instruction.raw.len(), expected);
    }
}

#[test]
fn runtime_effect_indices_control_the_native_operand_count() {
    for opcode in [b"EE", b"EG"] {
        let mut body = opcode.to_vec();
        body.extend(b"\x80\x7f\x40\x7f\x41\x7f\x42\x7f\x43\x7fR");
        let bytes = fixture(&body);
        let page = ExecutablePage::decode(&bytes).unwrap();
        for (value, expected) in [(0, 12), (20, 12), (21, 4)] {
            assert_eq!(
                page.instruction(32, false, |_| Some(value))
                    .unwrap()
                    .raw
                    .len(),
                expected
            );
        }
    }
}

#[test]
fn o_and_sv_select_expression_or_reference_from_runtime_values() {
    for (opcode, reference_value) in [(b"O".as_slice(), 1), (b"SV", 4)] {
        let mut body = opcode.to_vec();
        body.extend(b"\x80\x7f\x81\x7fR");
        let bytes = fixture(&body);
        let page = ExecutablePage::decode(&bytes).unwrap();
        for (value, is_reference) in [(0, false), (reference_value, true)] {
            let instruction = page.instruction(32, false, |_| Some(value)).unwrap();
            let InstructionKind::Command { operands, .. } = instruction.kind else {
                panic!()
            };
            assert_eq!(matches!(operands[1], Operand::Variable(_)), is_reference);
        }
        assert!(matches!(
            page.instruction(32, false, |_| None).unwrap_err().kind,
            ErrorKind::InvalidOperand("unavailable runtime variable")
        ));
    }
}

#[test]
fn choice_state_is_supplied_across_pages_instead_of_reconstructed_per_page() {
    let bytes = fixture(b"$R");
    let page = ExecutablePage::decode(&bytes).unwrap();
    assert!(page.instruction(32, false, |_| None).is_err());
    assert_eq!(page.instruction(32, true, |_| None).unwrap().raw, b"$");
    assert_eq!(page.instruction(33, false, |_| None).unwrap().raw, b"R");
}

#[test]
fn native_exit_does_not_read_or_evaluate_the_encoded_unread_suffix() {
    let bytes = fixture(b"ZZ\0");
    assert!(Page::decode(&bytes).is_err());
    let page = ExecutablePage::decode(&bytes).unwrap();
    let instruction = page
        .instruction(32, false, |_| panic!("ZZ0 has no expression"))
        .unwrap();
    assert_eq!(instruction.raw, b"ZZ\0");
    assert!(instruction.unread.is_empty());
}

#[test]
fn unreachable_bytes_are_not_parsed_but_runtime_reads_are_bounded() {
    let bytes = fixture(b"R\0");
    assert!(Page::decode(&bytes).is_err());
    let page = ExecutablePage::decode(&bytes).unwrap();
    assert_eq!(page.instruction(32, false, |_| None).unwrap().raw, b"R");
    assert!(page.instruction(33, false, |_| None).is_err());
    for offset in [0, 31, 34, u32::MAX] {
        assert!(page.instruction(offset, false, |_| None).is_err());
    }
    assert!(page.data(32, usize::MAX).is_err());
}
