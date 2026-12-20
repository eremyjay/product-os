//! Recursive descent parser for the expression language.
//!
//! Parses expression strings into an [`Expr`] AST. Operator precedence
//! (lowest to highest):
//!
//! 1. `+`, `-` (additive)
//! 2. `*`, `/`, `%` (multiplicative)
//! 3. `**` (exponentiation, right-associative)
//! 4. Unary `-`
//! 5. Function calls, parentheses, atoms

use crate::core::types::ModelError;

/// Parsed expression AST node.
/// Represents numbers, variables, binary/unary operations, and function calls.
#[derive(Debug, Clone)]
pub enum Expr {
    /// Numeric literal.
    Number(f64),
    /// Variable reference (e.g., `x`, `y_hat`, `param`).
    Variable(String),
    /// Binary operation.
    BinaryOp {
        /// Operator.
        op: BinOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
    },
    /// Unary operation.
    UnaryOp {
        /// Operator.
        op: UnaryOp,
        /// Operand.
        operand: Box<Expr>,
    },
    /// Function call with arguments.
    FunctionCall {
        /// Function name (e.g., `"exp"`, `"sigmoid"`).
        name: String,
        /// Arguments.
        args: Vec<Expr>,
    },
}

/// Binary operators for the expression language.
/// Add, Sub, Mul, Div, Pow, Mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// Addition.
    Add,
    /// Subtraction.
    Sub,
    /// Multiplication.
    Mul,
    /// Division.
    Div,
    /// Exponentiation.
    Pow,
    /// Modulo.
    Mod,
}

/// Unary operators for the expression language.
/// Currently supports negation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    /// Negation.
    Neg,
}

/// Parse an expression string into an AST.
///
/// # Errors
///
/// Returns [`ModelError::InvalidInput`] if the expression is syntactically
/// invalid or contains unrecognised tokens.
///
/// # Examples
///
/// ```rust,ignore
/// use product_os_models::custom::expression::parser::parse_expression;
///
/// let expr = parse_expression("x + 2 * y").unwrap();
/// let expr = parse_expression("exp(-x)").unwrap();
/// let expr = parse_expression("pow(x, 2)").unwrap();
/// ```
pub fn parse_expression(input: &str) -> Result<Expr, ModelError> {
    let tokens = tokenize(input)?;
    let mut parser = Parser::new(&tokens);
    let expr = parser.parse_expr()?;
    if parser.pos < parser.tokens.len() {
        return Err(ModelError::InvalidInput(format!(
            "Unexpected token at position {}: {:?}",
            parser.pos, parser.tokens[parser.pos]
        )));
    }
    Ok(expr)
}

// ---------------------------------------------------------------------------
// Tokenizer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    DoubleStar,
    LParen,
    RParen,
    Comma,
}

fn tokenize(input: &str) -> Result<Vec<Token>, ModelError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                i += 1;
            }
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    tokens.push(Token::DoubleStar);
                    i += 2;
                } else {
                    tokens.push(Token::Star);
                    i += 1;
                }
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            '0'..='9' | '.' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                // Handle scientific notation
                if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                    i += 1;
                    if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                        i += 1;
                    }
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let num_str: String = chars[start..i].iter().collect();
                let num: f64 = num_str.parse().map_err(|_| {
                    ModelError::InvalidInput(format!("Invalid number: {}", num_str))
                })?;
                tokens.push(Token::Number(num));
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let ident: String = chars[start..i].iter().collect();
                tokens.push(Token::Ident(ident));
            }
            _ => {
                return Err(ModelError::InvalidInput(format!(
                    "Unexpected character in expression: '{}'",
                    c
                )));
            }
        }
    }

    Ok(tokens)
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn advance(&mut self) -> Option<&Token> {
        let tok = self.tokens.get(self.pos);
        self.pos += 1;
        tok
    }

    fn expect_token(&mut self, expected: &Token) -> Result<(), ModelError> {
        match self.advance() {
            Some(tok) if tok == expected => Ok(()),
            Some(tok) => Err(ModelError::InvalidInput(format!(
                "Expected {:?}, got {:?}",
                expected, tok
            ))),
            None => Err(ModelError::InvalidInput(format!(
                "Expected {:?}, got end of input",
                expected
            ))),
        }
    }

    /// Parse a full expression (entry point).
    fn parse_expr(&mut self) -> Result<Expr, ModelError> {
        self.parse_additive()
    }

    /// Additive: expr ('+' | '-') expr
    fn parse_additive(&mut self) -> Result<Expr, ModelError> {
        let mut left = self.parse_multiplicative()?;

        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Plus => BinOp::Add,
                Token::Minus => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_multiplicative()?;
            left = Expr::BinaryOp {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }

        Ok(left)
    }

    /// Multiplicative: expr ('*' | '/' | '%') expr
    fn parse_multiplicative(&mut self) -> Result<Expr, ModelError> {
        let mut left = self.parse_power()?;

        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Star => BinOp::Mul,
                Token::Slash => BinOp::Div,
                Token::Percent => BinOp::Mod,
                _ => break,
            };
            self.advance();
            let right = self.parse_power()?;
            left = Expr::BinaryOp {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }

        Ok(left)
    }

    /// Power: unary ('**' unary)* (right-associative)
    fn parse_power(&mut self) -> Result<Expr, ModelError> {
        let base = self.parse_unary()?;

        if let Some(Token::DoubleStar) = self.peek() {
            self.advance();
            let exp = self.parse_power()?; // right-associative
            Ok(Expr::BinaryOp {
                op: BinOp::Pow,
                left: Box::new(base),
                right: Box::new(exp),
            })
        } else {
            Ok(base)
        }
    }

    /// Unary: '-' unary | atom
    fn parse_unary(&mut self) -> Result<Expr, ModelError> {
        if let Some(Token::Minus) = self.peek() {
            self.advance();
            let operand = self.parse_unary()?;
            Ok(Expr::UnaryOp {
                op: UnaryOp::Neg,
                operand: Box::new(operand),
            })
        } else {
            self.parse_atom()
        }
    }

    /// Atom: number | ident | ident '(' args ')' | '(' expr ')'
    fn parse_atom(&mut self) -> Result<Expr, ModelError> {
        match self.peek() {
            Some(Token::Number(_)) => {
                if let Some(Token::Number(n)) = self.advance() {
                    Ok(Expr::Number(*n))
                } else {
                    unreachable!()
                }
            }
            Some(Token::Ident(_)) => {
                let name = if let Some(Token::Ident(s)) = self.advance() {
                    s.clone()
                } else {
                    unreachable!()
                };

                // Check for function call
                if let Some(Token::LParen) = self.peek() {
                    self.advance(); // consume '('
                    let mut args = Vec::new();

                    if self.peek() != Some(&Token::RParen) {
                        args.push(self.parse_expr()?);
                        while let Some(Token::Comma) = self.peek() {
                            self.advance();
                            args.push(self.parse_expr()?);
                        }
                    }

                    self.expect_token(&Token::RParen)?;
                    Ok(Expr::FunctionCall { name, args })
                } else {
                    Ok(Expr::Variable(name))
                }
            }
            Some(Token::LParen) => {
                self.advance();
                let expr = self.parse_expr()?;
                self.expect_token(&Token::RParen)?;
                Ok(expr)
            }
            Some(tok) => Err(ModelError::InvalidInput(format!(
                "Unexpected token: {:?}",
                tok
            ))),
            None => Err(ModelError::InvalidInput(
                "Unexpected end of expression".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_number() {
        let expr = parse_expression("42").unwrap();
        match expr {
            Expr::Number(n) => assert!((n - 42.0).abs() < 1e-9),
            _ => unreachable!("Expected Number"),
        }
    }

    #[test]
    fn test_parse_variable() {
        let expr = parse_expression("x").unwrap();
        match expr {
            Expr::Variable(name) => assert_eq!(name, "x"),
            _ => unreachable!("Expected Variable"),
        }
    }

    #[test]
    fn test_parse_addition() {
        let expr = parse_expression("x + 2").unwrap();
        match expr {
            Expr::BinaryOp { op, left, right } => {
                assert_eq!(op, BinOp::Add);
                assert!(matches!(*left, Expr::Variable(ref s) if s == "x"));
                assert!(matches!(*right, Expr::Number(n) if (n - 2.0).abs() < 1e-9));
            }
            _ => unreachable!("Expected BinaryOp"),
        }
    }

    #[test]
    fn test_parse_precedence() {
        // x + 2 * y should parse as x + (2 * y)
        let expr = parse_expression("x + 2 * y").unwrap();
        match expr {
            Expr::BinaryOp {
                op: BinOp::Add,
                right,
                ..
            } => {
                assert!(matches!(*right, Expr::BinaryOp { op: BinOp::Mul, .. }));
            }
            _ => unreachable!("Expected Add at top level"),
        }
    }

    #[test]
    fn test_parse_power() {
        let expr = parse_expression("x ** 2").unwrap();
        match expr {
            Expr::BinaryOp { op, .. } => assert_eq!(op, BinOp::Pow),
            _ => unreachable!("Expected Pow"),
        }
    }

    #[test]
    fn test_parse_negation() {
        let expr = parse_expression("-x").unwrap();
        match expr {
            Expr::UnaryOp { op, operand } => {
                assert_eq!(op, UnaryOp::Neg);
                assert!(matches!(*operand, Expr::Variable(ref s) if s == "x"));
            }
            _ => unreachable!("Expected UnaryOp"),
        }
    }

    #[test]
    fn test_parse_function_call() {
        let expr = parse_expression("exp(-x)").unwrap();
        match expr {
            Expr::FunctionCall { name, args } => {
                assert_eq!(name, "exp");
                assert_eq!(args.len(), 1);
            }
            _ => unreachable!("Expected FunctionCall"),
        }
    }

    #[test]
    fn test_parse_multi_arg_function() {
        let expr = parse_expression("pow(x, 2)").unwrap();
        match expr {
            Expr::FunctionCall { name, args } => {
                assert_eq!(name, "pow");
                assert_eq!(args.len(), 2);
            }
            _ => unreachable!("Expected FunctionCall"),
        }
    }

    #[test]
    fn test_parse_nested_expression() {
        let expr = parse_expression("(x + 1) * (y - 2)").unwrap();
        match expr {
            Expr::BinaryOp { op: BinOp::Mul, .. } => {}
            _ => unreachable!("Expected Mul at top level"),
        }
    }

    #[test]
    fn test_parse_complex_expression() {
        // MSE expression: mean((y - y_hat) ** 2)
        let expr = parse_expression("mean((y - y_hat) ** 2)").unwrap();
        match expr {
            Expr::FunctionCall { name, args } => {
                assert_eq!(name, "mean");
                assert_eq!(args.len(), 1);
            }
            _ => unreachable!("Expected FunctionCall"),
        }
    }

    #[test]
    fn test_parse_sigmoid_expression() {
        let expr = parse_expression("1 / (1 + exp(-x))").unwrap();
        // Should parse without error
        assert!(matches!(expr, Expr::BinaryOp { .. }));
    }

    #[test]
    fn test_parse_scientific_notation() {
        let expr = parse_expression("1e-8").unwrap();
        match expr {
            Expr::Number(n) => assert!((n - 1e-8).abs() < 1e-15),
            _ => unreachable!("Expected Number"),
        }
    }

    #[test]
    fn test_parse_error_unmatched_paren() {
        assert!(parse_expression("(x + 1").is_err());
    }

    #[test]
    fn test_parse_error_empty() {
        assert!(parse_expression("").is_err());
    }

    #[test]
    fn test_parse_error_invalid_char() {
        assert!(parse_expression("x & y").is_err());
    }
}
