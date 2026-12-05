use system35_core::sco::{
    ErrorKind, ExecutablePage, Expression, InstructionKind, IntegerEncoding, MAX_EXPRESSION_DEPTH,
    Operand, Page, Token, expand_message,
};

#[test]
fn static_and_runtime_message_scans_keep_the_same_boundaries_and_errors() {
    for body in [
        b" \xa6\x82\xa0R".as_slice(),
        b"\x82:R",
        b"\x82",
        b"\xa6",
        b" ",
    ] {
        let bytes = fixture(body);
        let dynamic = ExecutablePage::decode(&bytes)
            .unwrap()
            .instruction(32, false, |_| None);
        match Page::decode(&bytes) {
            Ok(page) => {
                let static_model = page.instructions.get(0).unwrap().unwrap();
                assert_eq!(dynamic.unwrap(), static_model);
            }
            Err(error) => assert_eq!(dynamic.unwrap_err(), error),
        }
    }
}

#[test]
fn a_cloned_page_keeps_its_edits_independently_of_the_original() {
    let bytes = fixture(b"X\x41\x7fA");
    let page = Page::decode(&bytes).unwrap();
    let mut copy = page.clone();
    edit_command(&mut copy, 0, |operands| {
        let Operand::Expression(expr) = &mut operands[0] else {
            panic!()
        };
        expr.tokens[0] = Token::Integer {
            value: 2,
            encoding: IntegerEncoding::Byte,
        };
    });
    assert_eq!(page.encode().unwrap(), bytes);
    assert_eq!(&copy.encode().unwrap()[32..], b"X\x42\x7fA");
}

fn fixture(body: &[u8]) -> Vec<u8> {
    let mut page = b"S350".to_vec();
    page.extend_from_slice(&32u32.to_le_bytes());
    page.extend_from_slice(&(32u32 + body.len() as u32).to_le_bytes());
    page.extend_from_slice(&7u32.to_le_bytes());
    page.extend_from_slice(&9u16.to_le_bytes());
    page.extend_from_slice(b"SYNTH.ADV");
    page.resize(32, 0);
    page.extend_from_slice(body);
    page
}

fn roundtrip(body: &[u8]) -> Page<'static> {
    // Tests deliberately keep their small synthetic buffers for field inspection.
    let bytes = Box::leak(fixture(body).into_boxed_slice());
    let page = Page::decode(bytes).unwrap();
    assert_eq!(page.encode().unwrap(), bytes);
    page
}

fn instruction<'a>(page: &Page<'a>, index: usize) -> system35_core::sco::InstructionModel<'a> {
    page.instructions.get(index).unwrap().unwrap()
}

fn command<'a>(page: &Page<'a>, index: usize) -> (Vec<u8>, Vec<Operand<'a>>) {
    let InstructionKind::Command { opcode, operands } = instruction(page, index).kind else {
        panic!("expected command");
    };
    (opcode.bytes().to_vec(), operands)
}

fn edit_command<'a>(page: &mut Page<'a>, index: usize, edit: impl FnOnce(&mut Vec<Operand<'a>>)) {
    page.instructions
        .edit(index, |instruction| {
            let InstructionKind::Command { operands, .. } = &mut instruction.kind else {
                panic!("expected command");
            };
            edit(operands);
        })
        .unwrap();
}

#[test]
fn conflicting_target_errors_identify_the_record_that_provided_the_reference() {
    let mut body = vec![b'@'];
    body.extend_from_slice(&47u32.to_le_bytes());
    body.push(b'#');
    body.extend_from_slice(&47u32.to_le_bytes());
    body.extend_from_slice(b"\x41\x7fRRRR");
    let error = Page::decode(&fixture(&body)).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ConflictingTarget(47));
    assert_eq!(error.offset, 37);
    let mut body = vec![b'@'];
    body.extend_from_slice(&33u32.to_le_bytes());
    let error = Page::decode(&fixture(&body)).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ConflictingTarget(33));
    assert_eq!(error.offset, 32);
}

#[test]
fn dangling_message_pairs_report_the_start_of_the_message_run() {
    for (body, offset) in [(b"\x82".as_slice(), 32), (b"A\x82", 33)] {
        let error = Page::decode(&fixture(body)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnterminatedMessage);
        assert_eq!(error.offset, offset);
    }
}

#[test]
fn message_runs_stop_at_an_explicit_data_table_even_when_its_bytes_look_like_text() {
    let mut body = vec![b'#'];
    body.extend_from_slice(&128u32.to_le_bytes());
    body.extend_from_slice(b"\x41\x7f");
    body.resize(95, b'R');
    body.push(0xa1);
    body.extend_from_slice(&132u32.to_le_bytes());
    body.extend_from_slice(b"\x01\0");
    let page = roundtrip(&body);
    let message = page
        .instructions
        .iter()
        .map(Result::unwrap)
        .find(|i| i.offset == 127)
        .unwrap();
    assert!(matches!(
        message.kind,
        InstructionKind::Message { bytes: b"\xa1", .. }
    ));
    assert!(
        page.instructions
            .iter()
            .map(Result::unwrap)
            .any(|i| i.offset == 128 && matches!(i.kind, InstructionKind::DataTable { .. }))
    );
}

#[test]
fn relative_targets_are_validated_against_operand_boundaries() {
    let error = Page::decode(&fixture(b"}\x40\x7f\x01X\x41\x7f")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ConflictingTarget(37));
    assert_eq!(error.offset, 32);
    roundtrip(b"}\x40\x7f\x01RX\x41\x7f");
}

#[test]
fn data_targets_inside_a_command_operand_are_not_accepted_as_data_records() {
    for (target, valid) in [(145u32, false), (147, true)] {
        let mut body = vec![b'#'];
        body.extend_from_slice(&128u32.to_le_bytes());
        body.extend_from_slice(b"\x41\x7f@");
        body.extend_from_slice(&144u32.to_le_bytes());
        body.resize(96, b'R');
        body.extend_from_slice(&136u32.to_le_bytes());
        body.extend_from_slice(&target.to_le_bytes());
        body.extend_from_slice(&[0; 8]);
        body.extend_from_slice(b"X\x40\x7fR");
        if valid {
            roundtrip(&body);
        } else {
            let error = Page::decode(&fixture(&body)).unwrap_err();
            assert_eq!(error.kind, ErrorKind::ConflictingTarget(145));
            assert_eq!(error.offset, 128);
        }
    }
}

#[test]
fn cali_underflow_is_rejected_even_if_a_later_value_refills_the_stack() {
    let error = Page::decode(&fixture(b"X\x40\x79\x40\x7f")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ExpressionStack);
    assert_eq!(error.offset, 34);
    roundtrip(b"X\x40\x41\x79\x7f");
}

#[test]
fn native_lead_byte_edges_keep_the_second_byte_in_messages_and_strings() {
    for lead in [0x80, 0xfd, 0xfe, 0xff] {
        let page = roundtrip(&[lead, b'A', b'R']);
        assert_eq!(page.instructions.len(), 2);
        assert!(
            matches!(&instruction(&page, 0).kind, InstructionKind::Message { bytes, .. } if *bytes == [lead, b'A'])
        );
        let page = roundtrip(&[b'M', b'T', lead, b':', b':', b'R']);
        assert_eq!(command(&page, 0).1, &[Operand::String(&[lead, b':'])]);
    }
}

#[test]
fn o_selects_a_native_reference_for_constants_greater_than_one() {
    let page = roundtrip(b"O\x42\x7f\x01\x7fA");
    let (_, operands) = command(&page, 0);
    let Operand::Variable(var) = operands[1] else {
        panic!()
    };
    assert_eq!(
        (var.index, var.high_bit, var.suffix),
        (1, false, Some(0x7f))
    );
    assert_eq!(command(&page, 1).0, b"A");
}

#[test]
fn encoder_rejects_length_changes_and_models_that_decode_differently() {
    let bytes = fixture(b"A");
    let mut page = Page::decode(&bytes).unwrap();
    page.header.file_size += 1;
    assert_eq!(
        page.encode().unwrap_err().kind,
        ErrorKind::EncodedSizeMismatch {
            expected: 34,
            actual: 33
        }
    );

    let bytes = fixture(b"\x82\xa0AR");
    let mut page = Page::decode(&bytes).unwrap();
    page.instructions
        .edit(0, |instruction| {
            instruction.kind = InstructionKind::Message {
                bytes: b"RA",
                choice: false,
            };
        })
        .unwrap();
    assert!(page.encode().is_err(), "command bytes cannot be a message");

    let bytes = fixture(b"MS\x41\x7fAB:AR");
    let mut page = Page::decode(&bytes).unwrap();
    edit_command(&mut page, 0, |operands| {
        operands[1] = Operand::String(b":B");
    });
    assert!(
        page.encode().is_err(),
        "a command string cannot contain its delimiter"
    );

    let bytes = fixture(b"X\x40\x7fA");
    let mut page = Page::decode(&bytes).unwrap();
    edit_command(&mut page, 0, |operands| {
        let Operand::Expression(expr) = &mut operands[0] else {
            panic!()
        };
        expr.tokens[1] = Token::Integer {
            value: 0,
            encoding: IntegerEncoding::Byte,
        };
    });
    assert!(
        page.encode().is_err(),
        "an expression requires its End token"
    );

    let bytes = fixture(b"A");
    let mut page = Page::decode(&bytes).unwrap();
    page.instructions
        .edit(0, |instruction| instruction.unread = b"R")
        .unwrap();
    page.header.file_size += 1;
    assert!(
        page.encode().is_err(),
        "unread bytes belong only to the observed ZZ0 shape"
    );
}

#[test]
fn encoder_rejects_models_whose_bytes_match_but_whose_kind_differs() {
    let bytes = fixture(b"\x82\xa0R");
    let mut page = Page::decode(&bytes).unwrap();
    page.instructions
        .edit(0, |instruction| {
            let InstructionKind::Message { choice, .. } = &mut instruction.kind else {
                panic!("expected message");
            };
            *choice = true;
        })
        .unwrap();
    assert!(
        page.encode().is_err(),
        "a plain message cannot be re-encoded as a choice"
    );

    let bytes = fixture(b"ZZ\0\x40\x7fR");
    let mut page = Page::decode(&bytes).unwrap();
    page.instructions
        .edit(0, |instruction| {
            instruction.unread = b"";
            let InstructionKind::Command { operands, .. } = &mut instruction.kind else {
                panic!("expected command");
            };
            operands.push(Operand::Expression(Expression {
                tokens: vec![
                    Token::Integer {
                        value: 0,
                        encoding: IntegerEncoding::Byte,
                    },
                    Token::End,
                ],
            }));
        })
        .unwrap();
    assert!(
        page.encode().is_err(),
        "ZZ0 reads no native operand, so its trailing bytes cannot become one"
    );
}

#[test]
fn a_second_edit_of_the_same_instruction_builds_on_the_first() {
    let bytes = fixture(b"X\x41\x7fA");
    let mut page = Page::decode(&bytes).unwrap();
    for _ in 0..2 {
        edit_command(&mut page, 0, |operands| {
            let Operand::Expression(expr) = &mut operands[0] else {
                panic!()
            };
            let Token::Integer { value, .. } = &mut expr.tokens[0] else {
                panic!()
            };
            *value += 1;
        });
    }
    let encoded = page.encode().unwrap();
    assert_eq!(&encoded[32..], b"X\x43\x7fA");
}

#[test]
fn encoder_errors_name_the_instruction_and_the_field_that_cannot_be_written() {
    let bytes = fixture(b"RRRRX\x41\x7fA");
    let mut page = Page::decode(&bytes).unwrap();
    edit_command(&mut page, 4, |operands| {
        let Operand::Expression(expr) = &mut operands[0] else {
            panic!()
        };
        expr.tokens[0] = Token::Integer {
            value: 0x40,
            encoding: IntegerEncoding::Byte,
        };
    });
    let error = page.encode().unwrap_err();
    assert_eq!(error.offset, 0x24, "{error}");
    assert_eq!(
        error.kind,
        ErrorKind::InvalidModel("short CALI integer"),
        "{error}"
    );
}

#[test]
fn header_retains_observed_fields_name_and_padding() {
    let mut bytes = fixture(b"AR");
    bytes[31] = 0xa5;
    let page = Page::decode(&bytes).unwrap();
    assert_eq!(page.header.magic, *b"S350");
    assert_eq!(
        (
            page.header.header_size,
            page.header.file_size,
            page.header.page_id
        ),
        (32, 34, 7)
    );
    assert_eq!(page.header.name, b"SYNTH.ADV");
    assert_eq!(page.header.padding, b"\0\0\0\0\xa5");
    assert_eq!(page.encode().unwrap(), bytes);
    let mut longest = fixture(b"A");
    longest[16..18].copy_from_slice(&14u16.to_le_bytes());
    longest[18..32].copy_from_slice(b"SYNTHETIC1.ADV");
    assert_eq!(Page::decode(&longest).unwrap().encode().unwrap(), longest);
    longest[16..18].copy_from_slice(&15u16.to_le_bytes());
    assert!(matches!(
        Page::decode(&longest).unwrap_err().kind,
        ErrorKind::InvalidHeader(_)
    ));
}

#[test]
fn expressions_decode_all_native_operators_and_preserve_widths() {
    for byte in 0x74..=0x7e {
        let page = roundtrip(&[b'!', 0xc0, 0x01, 0x40, 0x00, 0x01, byte, 0x7f]);
        let (_, args) = command(&page, 0);
        let Operand::Variable(var) = args[0] else {
            panic!()
        };
        assert_eq!(var.index, 1);
        assert!(var.wide);
        let Operand::Expression(expr) = &args[1] else {
            panic!()
        };
        assert_eq!(
            expr.tokens[0],
            Token::Integer {
                value: 0,
                encoding: IntegerEncoding::Byte
            }
        );
        assert_eq!(
            expr.tokens[1],
            Token::Integer {
                value: 1,
                encoding: IntegerEncoding::Word
            }
        );
        assert!(matches!(expr.tokens[2], Token::Operator(_)));
    }
    roundtrip(b"!\x80\x80\xc0\x40\x79\x7f");
    roundtrip(b"!\x80\x3f\xff\x7f");
}

#[test]
fn native_references_preserve_mask_encoding_and_unchecked_suffix() {
    let page = roundtrip(b"DR\x01\x55DR\x40\x02\x00!\x03\x41\x7f");
    let (_, args) = command(&page, 0);
    let Operand::Variable(var) = args[0] else {
        panic!()
    };
    assert_eq!(
        (var.index, var.wide, var.high_bit, var.suffix),
        (1, false, false, Some(0x55))
    );
    let (_, args) = command(&page, 1);
    let Operand::Variable(var) = args[0] else {
        panic!()
    };
    assert_eq!(
        (var.index, var.wide, var.high_bit, var.suffix),
        (2, true, false, Some(0))
    );
    let (_, args) = command(&page, 2);
    let Operand::Variable(var) = args[0] else {
        panic!()
    };
    assert_eq!((var.index, var.suffix), (3, None));
}

#[test]
fn labels_page_calls_branches_and_short_skips_have_exact_boundaries() {
    let mut body = b"{\x40\x7f".to_vec();
    body.extend_from_slice(&39u32.to_le_bytes());
    body.extend_from_slice(b"}\x40\x7f\x01R%\x40\x7f&\x41\x7f");
    body.push(b'@');
    body.extend_from_slice(&39u32.to_le_bytes());
    body.push(b'\\');
    body.extend_from_slice(&0u32.to_le_bytes());
    let page = roundtrip(&body);
    assert_eq!(page.instructions.len(), 7);
    assert_eq!(command(&page, 1).0, b"}");
    assert_eq!(command(&page, 3).0, b"%");
    assert_eq!(command(&page, 4).0, b"&");
}

#[test]
fn choice_state_keeps_commands_inside_choice_labels() {
    let mut body = vec![b'$'];
    body.extend_from_slice(&46u32.to_le_bytes());
    body.extend_from_slice(b"\x82\xa0H\x02\x41\x7f\xa1$]\\\0\0\0\0");
    let page = roundtrip(&body);
    assert!(matches!(
        instruction(&page, 1).kind,
        InstructionKind::Message {
            choice: true,
            bytes: b"\x82\xa0"
        }
    ));
    assert_eq!(command(&page, 2).0, b"H");
    assert!(matches!(
        instruction(&page, 3).kind,
        InstructionKind::Message { choice: true, .. }
    ));
    assert_eq!(command(&page, 4).0, b"$");
    assert_eq!(command(&page, 5).0, b"]");
}

#[test]
fn choice_messages_split_by_a_label_keep_the_choice_flag_on_both_fragments() {
    let mut body = vec![b'$'];
    body.extend_from_slice(&48u32.to_le_bytes());
    body.extend_from_slice(b"\x82\xa0\x82\xa2$]@");
    body.extend_from_slice(&39u32.to_le_bytes());
    body.extend_from_slice(b"\\\0\0\0\0");
    let page = roundtrip(&body);
    for (index, bytes) in [(1, b"\x82\xa0"), (2, b"\x82\xa2")] {
        let kind = instruction(&page, index).kind;
        assert!(
            matches!(kind, InstructionKind::Message { choice: true, bytes: b } if b == bytes),
            "{kind:?}"
        );
    }
}

#[test]
fn colon_strings_respect_native_double_byte_width() {
    let page = roundtrip(b"MS\x41\x7f\x81\x3a:MTASCII:MI\x41\x7f");
    let (_, args) = command(&page, 0);
    assert_eq!(args[1], Operand::String(b"\x81\x3a"));
    let (_, args) = command(&page, 1);
    assert_eq!(args, &[Operand::String(b"ASCII")]);
    assert_eq!(command(&page, 2).0, b"MI");
}

#[test]
fn runtime_dependent_operands_have_a_common_unambiguous_shape() {
    roundtrip(b"O\x40\x7f\x41\x42\x79\x7f");
    roundtrip(b"O\x41\x7f\xc0\x42\x7f");
    roundtrip(b"O\x80\x7f\xc0\x42\x7fSV\x80\x7f\x81\x7f");
    for mode in 0x40..=0x43 {
        roundtrip(&[b'S', b'V', mode, 0x7f, 0x41, 0x42, 0x79, 0x7f]);
    }
    roundtrip(b"SV\x44\x7f\xc0\x42\x7f");
    roundtrip(b"O\x41\x41\x7a\x7f\x41\x42\x79\x7f");
    roundtrip(b"SV\x41\x41\x79\x7f\x41\x42\x79\x7f");
    let bytes = fixture(b"O\x80\x7f\x41\x7fA");
    let error = Page::decode(&bytes).unwrap_err();
    assert_eq!(
        error.kind,
        ErrorKind::InvalidOperand("runtime-dependent operand layout")
    );
    for opcode in [b"O".as_slice(), b"SV"] {
        for second in [b"\x01\x7fA".as_slice(), b"\x80\x41A"] {
            let mut body = opcode.to_vec();
            body.extend_from_slice(b"\x80\x7f");
            body.extend_from_slice(second);
            assert_eq!(
                Page::decode(&fixture(&body)).unwrap_err().kind,
                ErrorKind::InvalidOperand("runtime-dependent operand layout")
            );
        }
    }
}

#[test]
fn forward_and_backward_labels_split_messages_at_character_boundaries() {
    for (message, target) in [(b"\xa1\xa2".as_slice(), 33u32), (b"\x82\xa0\x82\xa2", 34)] {
        let mut body = message.to_vec();
        body.push(b'@');
        body.extend_from_slice(&target.to_le_bytes());
        let page = roundtrip(&body);
        assert_eq!(page.instructions.len(), 3);
        assert_eq!(instruction(&page, 1).offset, target);
    }
    let mut body = vec![b'@'];
    body.extend_from_slice(&38u32.to_le_bytes());
    body.extend_from_slice(b"\xa1\xa2R");
    let page = roundtrip(&body);
    assert_eq!(instruction(&page, 2).offset, 38);
    let mut body = b"\x82\xa0\x82\xa2@".to_vec();
    body.extend_from_slice(&33u32.to_le_bytes());
    assert_eq!(
        Page::decode(&fixture(&body)).unwrap_err().kind,
        ErrorKind::ConflictingTarget(33)
    );
}

#[test]
fn layout_constant_folding_uses_native_u16_arithmetic() {
    for (expression, expected) in [
        (
            b"\x3f\xff\x3f\xff\x79\x3f\xff\x79\x3f\xff\x79\x73\x79\x7f".as_slice(),
            65535,
        ),
        (b"\x3f\xff\x3f\xff\x77\x7f", 65535),
        (b"\x41\x42\x7a\x7f", 0),
        (b"\x42\x40\x78\x7f", 0),
        (b"\x43\x42\x78\x7f", 1),
        (b"\x42\x43\x74\x7f", 2),
        (b"\x42\x43\x75\x7f", 3),
        (b"\x42\x43\x76\x7f", 1),
        (b"\x42\x43\x7b\x7f", 0),
        (b"\x42\x43\x7c\x7f", 1),
        (b"\x42\x43\x7d\x7f", 0),
        (b"\x42\x43\x7e\x7f", 1),
    ] {
        let mut body = vec![b'X'];
        body.extend_from_slice(expression);
        let page = roundtrip(&body);
        let (_, operands) = command(&page, 0);
        let Operand::Expression(expr) = &operands[0] else {
            panic!()
        };
        assert_eq!(expr.constant(), Some(expected));
    }
}

#[test]
fn raw_mode_fallbacks_follow_the_native_consumption_rules() {
    roundtrip(b"J\xff\x40\x7f\x41\x7fJ\x04PF\xff\x40\x7fPW\xff\x41\x7f");
    for body in [
        b"IK\xffA".as_slice(),
        b"SA\xff\x40\x7fA",
        b"SF\xffA",
        b"SI\xffA",
        b"UC\xff\x40\x7fA",
        b"Y\x00\xff\x7f\x40\x7fA",
        b"ZC\x00\xff\x7f\x40\x7fA",
    ] {
        assert_eq!(roundtrip(body).instructions.len(), 2);
    }
}

#[test]
fn opcodes_decoded_through_a_native_default_branch_are_marked() {
    let page = roundtrip(b"ZT\x06\x41\x7fRJ\xff\x40\x7f\x41\x7f");
    let marks: Vec<bool> = page
        .instructions
        .iter()
        .map(|instruction| match instruction.unwrap().kind {
            InstructionKind::Command { opcode, .. } => opcode.is_native_default(),
            _ => panic!("expected command"),
        })
        .collect();
    assert_eq!(marks, [true, false, true]);
}

#[test]
fn effect_diagnostic_indices_consume_only_the_native_operands() {
    for opcode in [b"EE", b"EG"] {
        let mut body = opcode.to_vec();
        body.extend_from_slice(b"\x55\x7fA");
        let page = roundtrip(&body);
        assert_eq!(command(&page, 0).1.len(), 1);
        assert_eq!(command(&page, 1).0, b"A");
        let mut body = opcode.to_vec();
        body.extend_from_slice(b"\x54\x7f\x40\x7f\x40\x7f\x40\x7f\x40\x7fA");
        let page = roundtrip(&body);
        assert_eq!(command(&page, 0).1.len(), 5);
        let mut body = opcode.to_vec();
        body.extend_from_slice(b"\x80\x7f");
        assert_eq!(
            Page::decode(&fixture(&body)).unwrap_err().kind,
            ErrorKind::InvalidOperand("runtime-dependent operand layout")
        );
    }
}

fn table_fixture() -> Vec<u8> {
    let mut body = vec![b'#'];
    body.extend_from_slice(&44u32.to_le_bytes());
    body.extend_from_slice(b"\x41\x7f\\\0\0\0\0");
    body.extend_from_slice(&52u32.to_le_bytes());
    body.extend_from_slice(&55u32.to_le_bytes());
    body.extend_from_slice(b"\xff\x00\x42\x80\x01\0");
    body
}

#[test]
fn explicit_data_tables_keep_binary_bytes_out_of_messages() {
    let page = roundtrip(&table_fixture());
    assert_eq!(page.instructions.len(), 5);
    assert!(
        matches!(&instruction(&page, 2).kind, InstructionKind::DataTable { targets } if targets == &[52,55])
    );
    assert!(matches!(
        instruction(&page, 3).kind,
        InstructionKind::Data {
            bytes: b"\xff\x00\x42",
            ..
        }
    ));
    assert!(matches!(
        instruction(&page, 4).kind,
        InstructionKind::Data {
            bytes: b"\x80\x01\0",
            ..
        }
    ));
}

#[test]
fn zz0_keeps_only_the_observed_unread_bytes_without_an_expression_operand() {
    let page = roundtrip(b"ZZ\0\x40\x7fR");
    assert!(command(&page, 0).1.is_empty());
    assert_eq!(instruction(&page, 0).unread, b"\x40\x7f");
    assert_eq!(instruction(&page, 0).raw, b"ZZ\0\x40\x7f");
    for body in [b"ZZ\0\x41\x7f".as_slice(), b"ZZ\0\x40\x00"] {
        assert!(matches!(
            Page::decode(&fixture(body)).unwrap_err().kind,
            ErrorKind::InvalidOperand(_)
        ));
    }
}

#[test]
fn encoder_uses_decoded_fields_instead_of_the_retained_instruction_bytes() {
    let bytes = fixture(b"!\x80\x41\x7fH\x01\x40\x7f");
    let mut page = Page::decode(&bytes).unwrap();
    edit_command(&mut page, 0, |operands| {
        let Operand::Expression(expr) = &mut operands[1] else {
            panic!()
        };
        expr.tokens[0] = Token::Integer {
            value: 2,
            encoding: IntegerEncoding::Byte,
        };
    });
    edit_command(&mut page, 1, |operands| {
        operands[0] = Operand::Byte(3);
    });
    let mut expected = bytes.clone();
    expected[34] = 0x42;
    expected[37] = 3;
    assert_eq!(page.encode().unwrap(), expected);
    assert_eq!(instruction(&page, 0).raw, b"!\x80\x41\x7f");
}

#[test]
fn compact_text_uses_the_original_display_mapping() {
    assert_eq!(
        expand_message(b"\x82\xa0\xa0\xa1\xdd\xde\xdf "),
        b"\x82\xa0\x81\x40\x81\x42\x82\xf1\x81\x40\x81\x40\x81\x40"
    );
}

#[test]
fn malformed_headers_are_typed_and_never_trust_allocation_counts() {
    for magic in [b"S351", b"153S", b"S360", b"S380", b"nope"] {
        let mut bytes = fixture(b"A");
        bytes[..4].copy_from_slice(magic);
        let error = Page::decode(&bytes).unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnsupportedMagic(*magic));
        assert!(
            error
                .to_string()
                .contains(std::str::from_utf8(magic).unwrap())
        );
    }
    for (at, value) in [(4, u32::MAX), (8, u32::MAX)] {
        let mut bytes = fixture(b"A");
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(matches!(
            Page::decode(&bytes).unwrap_err().kind,
            ErrorKind::InvalidHeader(_)
        ));
    }
    let mut bytes = fixture(b"A");
    bytes[16..18].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(matches!(
        Page::decode(&bytes).unwrap_err().kind,
        ErrorKind::InvalidHeader(_)
    ));
    let bytes = fixture(b"A");
    for end in 0..bytes.len() {
        assert!(Page::decode(&bytes[..end]).is_err());
    }
}

#[test]
fn colon_strings_ending_in_half_a_pair_report_the_string_start() {
    for body in [b"MTab".as_slice(), b"MTab\x82"] {
        let error = Page::decode(&fixture(body)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnterminatedString, "{error}");
        assert_eq!(error.offset, 34, "{error}");
    }
}

#[test]
fn truncated_operands_messages_strings_and_unknown_opcodes_are_errors() {
    assert_eq!(
        Page::decode(&fixture(b"\x82\xa0")).unwrap_err().kind,
        ErrorKind::UnterminatedMessage
    );
    assert_eq!(
        Page::decode(&fixture(b"\xa1")).unwrap_err().kind,
        ErrorKind::UnterminatedMessage
    );
    for body in [
        b"!".as_slice(),
        b"!\xc0",
        b"!\x80\x00",
        b"DR\xc0",
        b"MS\x41\x7ftext",
        b"MT\x82",
    ] {
        let error = Page::decode(&fixture(body)).unwrap_err();
        assert_eq!(error.page, Some(7));
        assert!(matches!(
            error.kind,
            ErrorKind::Truncated(_) | ErrorKind::UnterminatedString
        ));
    }
    for body in [b"\0".as_slice(), b"/\x21", b"~", b"<"] {
        let error = Page::decode(&fixture(body)).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::UnknownOpcode(_)), "{error}");
        assert_eq!(error.offset, 32);
    }
}

#[test]
fn cali_stack_underflow_overflow_and_unfinished_expressions_are_rejected() {
    for body in [b"X\x7f".as_slice(), b"X\x40\x79\x7f", b"X\x40\x41\x7f"] {
        assert_eq!(
            Page::decode(&fixture(body)).unwrap_err().kind,
            ErrorKind::ExpressionStack
        );
    }
    let mut body = vec![b'X'];
    body.resize(MAX_EXPRESSION_DEPTH + 1, 0x40);
    body.extend(std::iter::repeat_n(0x79, MAX_EXPRESSION_DEPTH - 1));
    body.push(0x7f);
    roundtrip(&body);
    body.insert(1, 0x40);
    assert_eq!(
        Page::decode(&fixture(&body)).unwrap_err().kind,
        ErrorKind::ExpressionDepth
    );
}

#[test]
fn jump_and_data_targets_must_be_in_bounds_and_on_record_boundaries() {
    let mut truncated = table_fixture();
    truncated.truncate(15);
    assert_eq!(
        Page::decode(&fixture(&truncated)).unwrap_err().kind,
        ErrorKind::Truncated("data table")
    );
    for reverse in [false, true] {
        let mut jump = vec![b'@'];
        jump.extend_from_slice(&49u32.to_le_bytes());
        let mut data = vec![b'#'];
        data.extend_from_slice(&49u32.to_le_bytes());
        data.extend_from_slice(b"\x41\x7f");
        let mut body = if reverse { data.clone() } else { jump.clone() };
        body.extend_from_slice(if reverse { &jump } else { &data });
        body.extend_from_slice(b"\\\0\0\0\0");
        body.extend_from_slice(&53u32.to_le_bytes());
        body.extend_from_slice(b"\x01\0");
        assert_eq!(
            Page::decode(&fixture(&body)).unwrap_err().kind,
            ErrorKind::ConflictingTarget(49)
        );
    }
    for target in [0u32, 31, 37, 38, u32::MAX] {
        let mut body = vec![b'@'];
        body.extend_from_slice(&target.to_le_bytes());
        assert_eq!(
            Page::decode(&fixture(&body)).unwrap_err().kind,
            ErrorKind::InvalidTarget(target)
        );
    }
    let mut body = vec![b'@'];
    body.extend_from_slice(&33u32.to_le_bytes());
    let error = Page::decode(&fixture(&body)).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ConflictingTarget(33));
    for target in [43u32, 58, u32::MAX] {
        let mut body = table_fixture();
        body[12..16].copy_from_slice(&target.to_le_bytes());
        assert_eq!(
            Page::decode(&fixture(&body)).unwrap_err().kind,
            ErrorKind::InvalidTarget(target)
        );
    }
    let mut body = table_fixture();
    body[12..16].copy_from_slice(&53u32.to_le_bytes());
    assert!(Page::decode(&fixture(&body)).is_err());
    assert!(matches!(
        Page::decode(&fixture(b"}\x40\x7f\xff")).unwrap_err().kind,
        ErrorKind::InvalidTarget(_)
    ));
    assert_eq!(
        Page::decode(&fixture(b"}\x40\x7f\0")).unwrap_err().kind,
        ErrorKind::InvalidTarget(36)
    );
}

#[test]
fn edited_operands_that_no_longer_fit_their_encoding_return_an_error() {
    let bytes = fixture(b"!\x80\x41\x7fDR\xc0\x40\x7f");
    for (token, field) in [
        (
            Token::Integer {
                value: 52,
                encoding: IntegerEncoding::Byte,
            },
            "short CALI integer",
        ),
        (
            Token::Integer {
                value: 0x4000,
                encoding: IntegerEncoding::Word,
            },
            "CALI integer",
        ),
        (
            Token::Variable {
                index: 64,
                encoding: system35_core::sco::VariableEncoding::Byte,
            },
            "short CALI variable",
        ),
        (
            Token::Variable {
                index: 0x4000,
                encoding: system35_core::sco::VariableEncoding::Word,
            },
            "CALI variable",
        ),
    ] {
        let mut page = Page::decode(&bytes).unwrap();
        edit_command(&mut page, 0, |operands| {
            let Operand::Expression(expr) = &mut operands[1] else {
                panic!()
            };
            expr.tokens[0] = token;
        });
        let error = page.encode().unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidModel(field));
        assert_eq!(error.offset, 32);
    }
    for (wide, index) in [(false, 64), (true, 0x4000)] {
        let mut page = Page::decode(&bytes).unwrap();
        edit_command(&mut page, 1, |operands| {
            let Operand::Variable(var) = &mut operands[0] else {
                panic!()
            };
            var.wide = wide;
            var.index = index;
        });
        let error = page.encode().unwrap_err();
        assert_eq!(
            error.kind,
            ErrorKind::InvalidModel("variable encoding width")
        );
        assert_eq!(error.offset, 36);
    }
}

#[test]
fn bounded_mutation_and_arbitrary_input_do_not_panic() {
    let mut random = 0x3a5f_7d09u32;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        random
    };
    let baseline = fixture(&table_fixture());
    for _ in 0..12_000 {
        let mut bytes = baseline.clone();
        let at = next() as usize % bytes.len();
        bytes[at] ^= 1 << (next() % 8);
        let result = std::panic::catch_unwind(|| Page::decode(&bytes));
        assert!(result.is_ok());
        if let Ok(Ok(page)) = result {
            assert_eq!(page.encode().unwrap(), bytes);
        }
    }
    for length in 0..256 {
        let mut body = vec![0; length];
        for byte in &mut body {
            *byte = next() as u8;
        }
        let bytes = fixture(&body);
        assert!(std::panic::catch_unwind(|| Page::decode(&bytes)).is_ok());
    }
}

#[test]
fn b_fallback_modes_always_read_six_expressions() {
    for mode in [0, 5, 255] {
        let mut body = vec![b'B', mode];
        for _ in 0..6 {
            body.extend_from_slice(b"\x40\x7f");
        }
        body.push(b'A');
        assert_eq!(roundtrip(&body).instructions.len(), 2);
    }
}

#[test]
fn unknown_c_subcodes_keep_the_two_native_expressions() {
    assert_eq!(roundtrip(b"C?\x40\x7f\x41\x7fA").instructions.len(), 2);
}

#[test]
fn unknown_e_subcodes_keep_the_native_index_expression() {
    assert_eq!(roundtrip(b"E?\x40\x7fA").instructions.len(), 2);
}

#[test]
fn unknown_f_modes_have_no_following_script_operands() {
    for mode in [0, 6, 255] {
        assert_eq!(roundtrip(&[b'F', mode, b'A']).instructions.len(), 2);
    }
}

#[test]
fn statically_empty_native_subcode_fallbacks_preserve_the_raw_selector() {
    for first in b"DILMNPQSUVWZ" {
        assert_eq!(roundtrip(&[*first, b'?', b'A']).instructions.len(), 2);
    }
    assert_eq!(roundtrip(b"ND?A").instructions.len(), 2);
}

#[test]
fn zd_fallback_modes_have_no_following_script_operands() {
    for mode in [2, 255] {
        assert_eq!(roundtrip(&[b'Z', b'D', mode, b'A']).instructions.len(), 2);
    }
}

#[test]
fn zt_fallback_modes_read_an_expression_instead_of_a_reference() {
    for mode in [6, 255] {
        assert_eq!(
            roundtrip(&[b'Z', b'T', mode, 0x41, 0x42, 0x79, 0x7f, b'A'])
                .instructions
                .len(),
            2
        );
    }
}

#[test]
fn zz_fallback_modes_have_no_following_script_operands() {
    for mode in [9, 255] {
        assert_eq!(roundtrip(&[b'Z', b'Z', mode, b'A']).instructions.len(), 2);
    }
}

#[test]
fn g_fallback_layout_is_resolved_only_for_a_constant_first_expression() {
    assert_eq!(roundtrip(b"G\x02\x40\x7f\x41\x7fA").instructions.len(), 2);
    assert_eq!(roundtrip(b"G\xff\x42\x7fA").instructions.len(), 2);
    assert_eq!(
        roundtrip(b"G\x02\x41\x41\x7a\x7f\x41\x7fA")
            .instructions
            .len(),
        2
    );
    assert!(matches!(
        Page::decode(&fixture(b"G\x02\x80\x7fA")).unwrap_err().kind,
        ErrorKind::InvalidOperand("runtime-dependent operand layout")
    ));
}
