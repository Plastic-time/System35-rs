use super::{Cursor, Error, ErrorKind, Opcode};

/// An operand layout observed in the original System 3.5 dispatcher.
#[derive(Debug, Clone, Copy)]
pub struct OpcodeSpec {
    pub name: &'static str,
    pub bytes: &'static [u8],
    pub signature: &'static str,
    pub native_address: u32,
}

const fn spec(
    name: &'static str,
    bytes: &'static [u8],
    signature: &'static str,
    native_address: u32,
) -> OpcodeSpec {
    OpcodeSpec {
        name,
        bytes,
        signature,
        native_address,
    }
}

pub const OPCODE_SPECS: &[OpcodeSpec] = &[
    spec("!", &[0x21], "V E", 0x0041AF94),
    spec("#", &[0x23], "u32 E", 0x00420400),
    spec("$ open", &[0x24], "u32", 0x00421F52),
    spec("$ close", &[0x24], "", 0x00421FA4),
    spec("%", &[0x25], "E", 0x004200E7),
    spec("&", &[0x26], "E", 0x0041B0EF),
    spec("@", &[0x40], "u32", 0x0041B06A),
    spec("\\", &[0x5c], "u32", 0x0041FFEA),
    spec("]", &[0x5d], "", 0x00422006),
    spec("{", &[0x7b], "E u32", 0x0041AFCC),
    spec("}", &[0x7d], "E u8", 0x0041B010),
    spec("A", &[0x41], "", 0x0041B12F),
    spec("B1", &[0x42, 0x01], "E E E E E E", 0x0041B8C0),
    spec("B2", &[0x42, 0x02], "E E E E E E", 0x0041B8C0),
    spec("B3", &[0x42, 0x03], "E E E E E E", 0x0041B8C0),
    spec("B4", &[0x42, 0x04], "E E E E E E", 0x0041B8C0),
    spec("CB", &[0x43, 0x42], "E E E E E", 0x0041C13B),
    spec("CC", &[0x43, 0x43], "E E E E E E", 0x0041BE30),
    spec("CD", &[0x43, 0x44], "E E E E E E E E E E", 0x0041C032),
    spec("CE", &[0x43, 0x45], "E E E E E E E E E", 0x0041BF88),
    spec("CF", &[0x43, 0x46], "E E E E E", 0x0041C193),
    spec("CL", &[0x43, 0x4c], "E E E E E", 0x0041C0EF),
    spec("CM", &[0x43, 0x4d], "E E E E E E E E E", 0x0041BEF5),
    spec("CP", &[0x43, 0x50], "E E E", 0x0041C1E8),
    spec("CS", &[0x43, 0x53], "E E E E E E E", 0x0041BE89),
    spec("DC", &[0x44, 0x43], "E E E", 0x00423A53),
    spec("DF", &[0x44, 0x46], "R E E", 0x00423A53),
    spec("DR", &[0x44, 0x52], "R", 0x00423A53),
    spec("DS", &[0x44, 0x53], "R R E E", 0x00423A53),
    spec("EC", &[0x45, 0x43], "E", 0x0041C260),
    spec("EE", &[0x45, 0x45], "E [E E E E]", 0x0041C260),
    spec("EG", &[0x45, 0x47], "E [E E E E]", 0x0041C260),
    spec("ES", &[0x45, 0x53], "E E E E E E", 0x0041C260),
    spec("F1", &[0x46, 0x01], "E E", 0x00420462),
    spec("F2", &[0x46, 0x02], "R E", 0x0042051D),
    spec("F3", &[0x46, 0x03], "R E", 0x004205AB),
    spec("F4", &[0x46, 0x04], "R E", 0x00420605),
    spec("F5", &[0x46, 0x05], "R E", 0x00420679),
    spec("G0", &[0x47, 0x00], "E", 0x0041B192),
    spec("G1", &[0x47, 0x01], "E E", 0x0041B192),
    spec("GS", &[0x47, 0x53], "E R", 0x00423899),
    spec("H", &[0x48], "u8 E", 0x0041C441),
    spec("IA", &[0x49, 0x41], "E", 0x0041C615),
    spec("IC", &[0x49, 0x43], "E R", 0x0041C615),
    spec("IK", &[0x49, 0x4b], "u8", 0x0041C615),
    spec("IM", &[0x49, 0x4d], "R R", 0x0041C615),
    spec("IZ", &[0x49, 0x5a], "E E", 0x0041C615),
    spec("J0", &[0x4a, 0x00], "E E", 0x0041CDB5),
    spec("J1", &[0x4a, 0x01], "E E", 0x0041CDB5),
    spec("J2", &[0x4a, 0x02], "E E", 0x0041CDB5),
    spec("J3", &[0x4a, 0x03], "E E", 0x0041CDB5),
    spec("J4", &[0x4a, 0x04], "", 0x0041CDB5),
    spec("K", &[0x4b], "", 0x0041B27B),
    spec("LD", &[0x4c, 0x44], "E", 0x00422DC6),
    spec("LP", &[0x4c, 0x50], "E R E", 0x00422ECF),
    spec("LT", &[0x4c, 0x54], "E R", 0x00422F6D),
    spec("MA", &[0x4d, 0x41], "E E", 0x0041D7D8),
    spec("MC", &[0x4d, 0x43], "E E", 0x0041D844),
    spec("MH", &[0x4d, 0x48], "E E E", 0x0041D916),
    spec("MI", &[0x4d, 0x49], "E", 0x0041DDBD),
    spec("MM", &[0x4d, 0x4d], "E E", 0x0041D8D9),
    spec("MP", &[0x4d, 0x50], "E E", 0x0041DBA7),
    spec("MS", &[0x4d, 0x53], "E S:", 0x0041DB25),
    spec("MT", &[0x4d, 0x54], "S:", 0x0041DC41),
    spec("MV", &[0x4d, 0x56], "E", 0x0041DCF7),
    spec("N+", &[0x4e, 0x2b], "R E E", 0x0042075A),
    spec("NB", &[0x4e, 0x42], "R R E", 0x004207AC),
    spec("NC", &[0x4e, 0x43], "R E", 0x0042081F),
    spec("ND+", &[0x4e, 0x44, 0x2b], "E E E", 0x00420DCB),
    spec("ND-", &[0x4e, 0x44, 0x2d], "E E E", 0x00420E64),
    spec("ND*", &[0x4e, 0x44, 0x2a], "E E E", 0x00420EFD),
    spec("ND/", &[0x4e, 0x44, 0x2f], "E E E", 0x00420F96),
    spec("NDA", &[0x4e, 0x44, 0x41], "E E", 0x00420ABB),
    spec("NDC", &[0x4e, 0x44, 0x43], "E E", 0x0042088C),
    spec("NDD", &[0x4e, 0x44, 0x44], "R E", 0x004208EB),
    spec("NDH", &[0x4e, 0x44, 0x48], "E E", 0x00420C3D),
    spec("NDM", &[0x4e, 0x44, 0x4d], "E E", 0x00420956),
    spec("NH", &[0x4e, 0x48], "R R R E E", 0x0042119B),
    spec("NL", &[0x4e, 0x4c], "R R R E E", 0x00421254),
    spec("NR", &[0x4e, 0x52], "R E", 0x0042130D),
    spec("NS", &[0x4e, 0x53], "R E E", 0x00421149),
    spec("O", &[0x4f], "E (E|R)", 0x0041CE2A),
    spec("PC", &[0x50, 0x43], "E", 0x0041D3DF),
    spec("PG", &[0x50, 0x47], "R E E", 0x0041D330),
    spec("PP", &[0x50, 0x50], "R E E", 0x0041D389),
    spec("PS", &[0x50, 0x53], "E E E E", 0x0041D064),
    spec("PF0", &[0x50, 0x46, 0x00], "E", 0x0041D0C6),
    spec("PF1", &[0x50, 0x46, 0x01], "E", 0x0041D0C6),
    spec("PF2", &[0x50, 0x46, 0x02], "E E", 0x0041D0C6),
    spec("PF3", &[0x50, 0x46, 0x03], "E E", 0x0041D0C6),
    spec("PW0", &[0x50, 0x57, 0x00], "E", 0x0041D1FB),
    spec("PW1", &[0x50, 0x57, 0x01], "E", 0x0041D1FB),
    spec("PW2", &[0x50, 0x57, 0x02], "E E", 0x0041D1FB),
    spec("PW3", &[0x50, 0x57, 0x03], "E E", 0x0041D1FB),
    spec("QB", &[0x51, 0x42], "E E R E", 0x00423353),
    spec("QC", &[0x51, 0x43], "E E", 0x00423261),
    spec("QD", &[0x51, 0x44], "E", 0x00423080),
    spec("QP", &[0x51, 0x50], "E R E", 0x004231C3),
    spec("QT", &[0x51, 0x54], "E R", 0x00422F6D),
    spec("R", &[0x52], "", 0x0041B3E2),
    spec("SA", &[0x53, 0x41], "u8 E", 0x00414DF8),
    spec("SC", &[0x53, 0x43], "R", 0x00414BBA),
    spec("SF", &[0x53, 0x46], "u8", 0x00414AF4),
    spec("SI", &[0x53, 0x49], "u8", 0x00414B45),
    spec("SL", &[0x53, 0x4c], "E", 0x00414B92),
    spec("SM", &[0x53, 0x4d], "E", 0x00414DCB),
    spec("SO", &[0x53, 0x4f], "R", 0x00414E5F),
    spec("SP", &[0x53, 0x50], "E E", 0x00414C42),
    spec("SQ", &[0x53, 0x51], "E E E", 0x00414D0B),
    spec("SR", &[0x53, 0x52], "E R", 0x00414F09),
    spec("SS", &[0x53, 0x53], "E", 0x00414F4B),
    spec("ST", &[0x53, 0x54], "E", 0x00414C7D),
    spec("SU", &[0x53, 0x55], "R R", 0x00414CA8),
    spec("SV", &[0x53, 0x56], "E (E|R)", 0x00414D5A),
    spec("SW", &[0x53, 0x57], "R E E E", 0x00414E98),
    spec("T", &[0x54], "E E", 0x0041D410),
    spec("UC", &[0x55, 0x43], "u8 E", 0x0041F8D6),
    spec("UG", &[0x55, 0x47], "R E", 0x0041F8D6),
    spec("UR", &[0x55, 0x52], "R", 0x0041F8D6),
    spec("US", &[0x55, 0x53], "R E", 0x0041F8D6),
    spec("VC", &[0x56, 0x43], "E E E E E E E", 0x0041B48C),
    spec("VF", &[0x56, 0x46], "", 0x004155E1),
    spec("VG", &[0x56, 0x47], "E E E E", 0x0041B61D),
    spec("VH", &[0x56, 0x48], "E E E E E E", 0x0041B6F2),
    spec("VP", &[0x56, 0x50], "E E E E E E", 0x0041B51B),
    spec("VR", &[0x56, 0x52], "E E R", 0x0041B75F),
    spec("VS", &[0x56, 0x53], "E E E E E", 0x0041B582),
    spec("VV", &[0x56, 0x56], "E E", 0x0041B6C5),
    spec("VW", &[0x56, 0x57], "E E R", 0x0041B7B4),
    spec("WM", &[0x57, 0x4d], "E E", 0x004246B0),
    spec("WV", &[0x57, 0x56], "E E E E", 0x004246B0),
    spec("WW", &[0x57, 0x57], "E E E", 0x004246B0),
    spec("X", &[0x58], "E", 0x0041E04C),
    spec("Y", &[0x59], "E E", 0x0041E0CC),
    spec("ZB", &[0x5a, 0x42], "E", 0x0041E600),
    spec("ZC", &[0x5a, 0x43], "E E", 0x0041E618),
    spec("ZE", &[0x5a, 0x45], "E", 0x0041E788),
    spec("ZF", &[0x5a, 0x46], "E", 0x0041E7B3),
    spec("ZG", &[0x5a, 0x47], "R", 0x0041E7DE),
    spec("ZH", &[0x5a, 0x48], "E", 0x0041E806),
    spec("ZL", &[0x5a, 0x4c], "E", 0x0041E840),
    spec("ZM", &[0x5a, 0x4d], "E", 0x0041E86B),
    spec("ZS", &[0x5a, 0x53], "E", 0x0041E891),
    spec("ZW", &[0x5a, 0x57], "E", 0x0041EA89),
    spec("ZD0", &[0x5a, 0x44, 0x00], "E", 0x0041E6E4),
    spec("ZD1", &[0x5a, 0x44, 0x01], "E", 0x0041E6E4),
    spec("ZT0", &[0x5a, 0x54, 0x00], "R", 0x0041E8B7),
    spec("ZT1", &[0x5a, 0x54, 0x01], "E", 0x0041E8B7),
    spec("ZT2", &[0x5a, 0x54, 0x02], "R", 0x0041E8B7),
    spec("ZT3", &[0x5a, 0x54, 0x03], "R", 0x0041E8B7),
    spec("ZT4", &[0x5a, 0x54, 0x04], "R", 0x0041E8B7),
    spec("ZT5", &[0x5a, 0x54, 0x05], "R", 0x0041E8B7),
    spec("ZZ0", &[0x5a, 0x5a, 0x00], "", 0x0041EAB1),
    spec("ZZ1", &[0x5a, 0x5a, 0x01], "R", 0x0041EAB1),
    spec("ZZ2", &[0x5a, 0x5a, 0x02], "E", 0x0041EAB1),
    spec("ZZ3", &[0x5a, 0x5a, 0x03], "R", 0x0041EAB1),
    spec("ZZ4", &[0x5a, 0x5a, 0x04], "R", 0x0041EAB1),
    spec("ZZ5", &[0x5a, 0x5a, 0x05], "R", 0x0041EAB1),
    spec("ZZ6", &[0x5a, 0x5a, 0x06], "R", 0x0041EAB1),
    spec("ZZ7", &[0x5a, 0x5a, 0x07], "R", 0x0041EAB1),
    spec("ZZ8", &[0x5a, 0x5a, 0x08], "R", 0x0041EAB1),
];

pub(super) fn read(c: &mut Cursor<'_>) -> Result<Opcode, Error> {
    let first = c.byte()?;
    let mut bytes = [first, 0, 0];
    let mut length = 1;
    if matches!(
        first,
        b'B' | b'C'
            | b'D'
            | b'E'
            | b'F'
            | b'G'
            | b'I'
            | b'J'
            | b'L'
            | b'M'
            | b'N'
            | b'P'
            | b'Q'
            | b'S'
            | b'U'
            | b'V'
            | b'W'
            | b'Z'
    ) {
        bytes[1] = c.byte()?;
        length = 2;
        if matches!(&bytes[..2], b"ND" | b"PF" | b"PW" | b"ZD" | b"ZT" | b"ZZ") {
            bytes[2] = c.byte()?;
            length = 3;
        }
    }
    Ok(Opcode { bytes, length })
}

pub(super) fn signature(opcode: Opcode, c: &Cursor<'_>) -> Result<&'static str, Error> {
    if let Some(spec) = OPCODE_SPECS
        .iter()
        .find(|spec| spec.bytes == opcode.bytes())
    {
        return Ok(spec.signature);
    }
    // Known families retain raw selectors and follow the native default path.
    let fallback = match opcode.bytes() {
        [b'B', _] => Some("E E E E E E"),
        [b'C' | b'J', _] => Some("E E"),
        [b'E', _] | [b'P', b'F' | b'W', _] | [b'Z', b'T', _] => Some("E"),
        [b'N', b'D', _] | [b'Z', b'D' | b'Z', _] => Some(""),
        [
            b'D' | b'F' | b'I' | b'L' | b'M' | b'N' | b'P' | b'Q' | b'S' | b'U' | b'V' | b'W'
            | b'Z',
            _,
        ] => Some(""),
        _ => None,
    };
    if let Some(signature) = fallback {
        return Ok(signature);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(usize::from(opcode.length))
        .map_err(|_| c.error(c.pos, ErrorKind::AllocationFailed("unknown opcode")))?;
    bytes.extend_from_slice(opcode.bytes());
    Err(c.error(
        c.pos - usize::from(opcode.length),
        ErrorKind::UnknownOpcode(bytes),
    ))
}
