use std::fmt;
use std::io::{self, Write};

use super::{Cursor, Error, ErrorKind, MAX_EXPRESSION_DEPTH, unencodable};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegerEncoding {
    Byte,
    Word,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableEncoding {
    Byte,
    Word,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    And,
    Or,
    Xor,
    Multiply,
    Divide,
    Add,
    Subtract,
    Equal,
    Less,
    Greater,
    NotEqual,
}

impl BinaryOp {
    fn byte(self) -> u8 {
        match self {
            Self::And => 0x74,
            Self::Or => 0x75,
            Self::Xor => 0x76,
            Self::Multiply => 0x77,
            Self::Divide => 0x78,
            Self::Add => 0x79,
            Self::Subtract => 0x7a,
            Self::Equal => 0x7b,
            Self::Less => 0x7c,
            Self::Greater => 0x7d,
            Self::NotEqual => 0x7e,
        }
    }
}

impl fmt::Display for BinaryOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::And => "&",
            Self::Or => "|",
            Self::Xor => "^",
            Self::Multiply => "*",
            Self::Divide => "/",
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Equal => "=",
            Self::Less => "<",
            Self::Greater => ">",
            Self::NotEqual => "!=",
        })
    }
}

/// Tokens preserve the original literal/variable width and postfix order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Integer {
        value: u16,
        encoding: IntegerEncoding,
    },
    Variable {
        index: u16,
        encoding: VariableEncoding,
    },
    Operator(BinaryOp),
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    pub tokens: Vec<Token>,
}

impl Expression {
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        for token in &self.tokens {
            match *token {
                Token::Integer {
                    value,
                    encoding: IntegerEncoding::Byte,
                } => {
                    let byte = u8::try_from(value)
                        .ok()
                        .filter(|&v| v <= 0x33)
                        .ok_or_else(|| unencodable("short CALI integer"))?;
                    out.write_all(&[byte + 0x40])?;
                }
                Token::Integer {
                    value,
                    encoding: IntegerEncoding::Word,
                } => {
                    if value > 0x3fff {
                        return Err(unencodable("CALI integer"));
                    }
                    out.write_all(&value.to_be_bytes())?;
                }
                Token::Variable {
                    index,
                    encoding: VariableEncoding::Byte,
                } => {
                    let byte = u8::try_from(index)
                        .ok()
                        .filter(|&v| v <= 0x3f)
                        .ok_or_else(|| unencodable("short CALI variable"))?;
                    out.write_all(&[byte + 0x80])?;
                }
                Token::Variable {
                    index,
                    encoding: VariableEncoding::Word,
                } => {
                    if index > 0x3fff {
                        return Err(unencodable("CALI variable"));
                    }
                    out.write_all(&(index | 0xc000).to_be_bytes())?;
                }
                Token::Operator(op) => out.write_all(&[op.byte()])?,
                Token::End => out.write_all(&[0x7f])?,
            }
        }
        Ok(())
    }

    pub fn constant(&self) -> Option<u16> {
        self.evaluate(|_| None)
    }

    /// Evaluate CALI with values supplied by the runtime's variable bank.
    /// Invalid token stacks or unavailable variables return `None`.
    pub fn evaluate(&self, mut variable: impl FnMut(u16) -> Option<u16>) -> Option<u16> {
        let mut values = [0u16; MAX_EXPRESSION_DEPTH];
        let mut depth = 0;
        for token in &self.tokens {
            match *token {
                Token::Integer { value, .. } => {
                    *values.get_mut(depth)? = value;
                    depth += 1;
                }
                Token::Variable { index, .. } => {
                    *values.get_mut(depth)? = variable(index)?;
                    depth += 1;
                }
                Token::Operator(op) => {
                    depth = depth.checked_sub(2)?;
                    let left = values[depth];
                    let right = values[depth + 1];
                    values[depth] = match op {
                        BinaryOp::And => left & right,
                        BinaryOp::Or => left | right,
                        BinaryOp::Xor => left ^ right,
                        BinaryOp::Multiply => left.saturating_mul(right),
                        BinaryOp::Divide => left.checked_div(right).unwrap_or(0),
                        BinaryOp::Add => left.saturating_add(right),
                        BinaryOp::Subtract => left.saturating_sub(right),
                        BinaryOp::Equal => u16::from(left == right),
                        BinaryOp::Less => u16::from(left < right),
                        BinaryOp::Greater => u16::from(left > right),
                        BinaryOp::NotEqual => u16::from(left != right),
                    };
                    depth += 1;
                }
                Token::End => {
                    return (depth == 1).then_some(values[0]);
                }
            }
        }
        None
    }
}

impl fmt::Display for Expression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("cali(")?;
        let mut separator = "";
        for token in &self.tokens {
            if matches!(token, Token::End) {
                continue;
            }
            f.write_str(separator)?;
            separator = " ";
            match token {
                Token::Integer { value, .. } => write!(f, "{value}")?,
                Token::Variable { index, .. } => write!(f, "v{index}")?,
                Token::Operator(op) => write!(f, "{op}")?,
                Token::End => {}
            }
        }
        f.write_str(")")
    }
}

pub(super) fn read(c: &mut Cursor<'_>) -> Result<Expression, Error> {
    let mut tokens = Vec::new();
    let mut values = 0usize;
    loop {
        let at = c.pos;
        let byte = c.byte()?;
        let token = match byte {
            0x7f => {
                if values != 1 {
                    return Err(c.error(at, ErrorKind::ExpressionStack));
                }
                super::reserve(&mut tokens, 1, c.bytes.len(), c, "expression tokens")?;
                tokens.push(Token::End);
                break;
            }
            0x74..=0x7e => {
                if values < 2 {
                    return Err(c.error(at, ErrorKind::ExpressionStack));
                }
                values -= 1;
                Token::Operator(match byte {
                    0x74 => BinaryOp::And,
                    0x75 => BinaryOp::Or,
                    0x76 => BinaryOp::Xor,
                    0x77 => BinaryOp::Multiply,
                    0x78 => BinaryOp::Divide,
                    0x79 => BinaryOp::Add,
                    0x7a => BinaryOp::Subtract,
                    0x7b => BinaryOp::Equal,
                    0x7c => BinaryOp::Less,
                    0x7d => BinaryOp::Greater,
                    _ => BinaryOp::NotEqual,
                })
            }
            0x80..=0xbf => {
                values += 1;
                Token::Variable {
                    index: u16::from(byte & 0x3f),
                    encoding: VariableEncoding::Byte,
                }
            }
            0xc0..=0xff => {
                values += 1;
                Token::Variable {
                    index: (u16::from(byte & 0x3f) << 8) | u16::from(c.byte()?),
                    encoding: VariableEncoding::Word,
                }
            }
            0x40..=0x73 => {
                values += 1;
                Token::Integer {
                    value: u16::from(byte & 0x3f),
                    encoding: IntegerEncoding::Byte,
                }
            }
            _ => {
                values += 1;
                Token::Integer {
                    value: (u16::from(byte) << 8) | u16::from(c.byte()?),
                    encoding: IntegerEncoding::Word,
                }
            }
        };
        if values > MAX_EXPRESSION_DEPTH {
            return Err(c.error(at, ErrorKind::ExpressionDepth));
        }
        super::reserve(&mut tokens, 1, c.bytes.len(), c, "expression tokens")?;
        tokens.push(token);
    }
    Ok(Expression { tokens })
}
