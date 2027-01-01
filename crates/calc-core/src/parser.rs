use crate::error::CalcError;
use crate::expr::{BinOp, Constant, Expr, UserFunction};
use crate::number::Rational;

fn parse_error(pos: usize, message: impl Into<String>) -> CalcError {
    CalcError::Parse {
        pos,
        message: message.into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Number(String),
    Ident(String),
    Text(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Eq,
}

fn tokenize(input: &str) -> Result<Vec<(Token, usize)>, CalcError> {
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let (pos, c) = chars[i];
        match c {
            _ if c.is_whitespace() => {
                i += 1;
            }
            '+' => {
                tokens.push((Token::Plus, pos));
                i += 1;
            }
            '-' => {
                tokens.push((Token::Minus, pos));
                i += 1;
            }
            '*' => {
                tokens.push((Token::Star, pos));
                i += 1;
            }
            '/' => {
                tokens.push((Token::Slash, pos));
                i += 1;
            }
            '^' => {
                tokens.push((Token::Caret, pos));
                i += 1;
            }
            '(' => {
                tokens.push((Token::LParen, pos));
                i += 1;
            }
            ')' => {
                tokens.push((Token::RParen, pos));
                i += 1;
            }
            ',' => {
                tokens.push((Token::Comma, pos));
                i += 1;
            }
            '=' => {
                tokens.push((Token::Eq, pos));
                i += 1;
            }
            '[' => {
                tokens.push((Token::LBracket, pos));
                i += 1;
            }
            ']' => {
                tokens.push((Token::RBracket, pos));
                i += 1;
            }
            '{' => {
                tokens.push((Token::LBrace, pos));
                i += 1;
            }
            '}' => {
                tokens.push((Token::RBrace, pos));
                i += 1;
            }
            '"' => {
                let start = pos;
                let mut text = String::new();
                i += 1;
                let mut closed = false;
                while i < chars.len() {
                    if chars[i].1 == '"' {
                        closed = true;
                        i += 1;
                        break;
                    }
                    text.push(chars[i].1);
                    i += 1;
                }
                if !closed {
                    return Err(parse_error(start, "unterminated string literal"));
                }
                tokens.push((Token::Text(text), start));
            }
            _ if c.is_ascii_digit()
                || (c == '.' && i + 1 < chars.len() && chars[i + 1].1.is_ascii_digit()) =>
            {
                let start = pos;
                let mut text = String::new();
                while i < chars.len() && chars[i].1.is_ascii_digit() {
                    text.push(chars[i].1);
                    i += 1;
                }
                if i < chars.len() && chars[i].1 == '.' {
                    text.push('.');
                    i += 1;
                    while i < chars.len() && chars[i].1.is_ascii_digit() {
                        text.push(chars[i].1);
                        i += 1;
                    }
                }
                // Exponent: `e`/`E`, optional sign, then at least one digit.
                // Consuming it here (rather than leaving `e` as an
                // identifier) keeps `1e` an error instead of `1` followed
                // by the constant `e`.
                if i < chars.len() && (chars[i].1 == 'e' || chars[i].1 == 'E') {
                    let exp_pos = chars[i].0;
                    let mut j = i + 1;
                    if j < chars.len() && (chars[j].1 == '+' || chars[j].1 == '-') {
                        j += 1;
                    }
                    if j >= chars.len() || !chars[j].1.is_ascii_digit() {
                        return Err(parse_error(
                            exp_pos,
                            "exponent must have at least one digit",
                        ));
                    }
                    while i < j {
                        text.push(chars[i].1);
                        i += 1;
                    }
                    while i < chars.len() && chars[i].1.is_ascii_digit() {
                        text.push(chars[i].1);
                        i += 1;
                    }
                }
                tokens.push((Token::Number(text), start));
            }
            _ if c.is_ascii_alphabetic() || c == '_' => {
                let start = pos;
                let mut name = String::new();
                while i < chars.len() && (chars[i].1.is_ascii_alphanumeric() || chars[i].1 == '_') {
                    name.push(chars[i].1);
                    i += 1;
                }
                tokens.push((Token::Ident(name), start));
            }
            _ => {
                return Err(parse_error(pos, format!("unexpected character {c:?}")));
            }
        }
    }
    Ok(tokens)
}

/// Bound on recursive descent depth (one increment per `parse_unary`
/// entry). Every recursion cycle -- parentheses, call arguments, unary
/// chains, and power exponents -- passes through `parse_unary`, so this
/// caps all of them. Past the cap, parsing fails with a `Parse` error
/// instead of overflowing the stack.
// 64 (not 256): each nesting level uses five frames
// (expr/term/unary/power/primary), and in a debug build that still
// overflows the 1 MB main-thread stack at 256.
const MAX_PARSE_DEPTH: usize = 64;

struct Parser {
    tokens: Vec<(Token, usize)>,
    index: usize,
    end_pos: usize,
    depth: usize,
    /// Inside a matrix row, juxtaposition separates elements instead
    /// of meaning implicit multiplication, so commas are optional.
    no_implicit_mul: bool,
}

impl Parser {
    fn new(tokens: Vec<(Token, usize)>, end_pos: usize) -> Self {
        Parser {
            tokens,
            index: 0,
            end_pos,
            depth: 0,
            no_implicit_mul: false,
        }
    }

    fn peek(&self) -> Option<&(Token, usize)> {
        self.tokens.get(self.index)
    }

    fn peek_token(&self) -> Option<&Token> {
        self.tokens.get(self.index).map(|(token, _)| token)
    }

    fn peek_pos(&self) -> usize {
        self.peek().map(|(_, pos)| *pos).unwrap_or(self.end_pos)
    }

    fn next(&mut self) -> Option<(Token, usize)> {
        let token = self.tokens.get(self.index).cloned();
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    fn expect(&mut self, wanted: &Token, what: &str) -> Result<(), CalcError> {
        match self.peek() {
            Some((token, _)) if token == wanted => {
                self.next();
                Ok(())
            }
            _ => Err(parse_error(self.peek_pos(), format!("expected {what}"))),
        }
    }

    fn expect_eof(&self) -> Result<(), CalcError> {
        match self.peek() {
            Some((_, pos)) => Err(parse_error(*pos, "unexpected trailing token")),
            None => Ok(()),
        }
    }

    // expr := term (('+' | '-') term)*
    fn parse_expr(&mut self) -> Result<Expr, CalcError> {
        let mut lhs = self.parse_term()?;
        while matches!(self.peek_token(), Some(Token::Plus) | Some(Token::Minus)) {
            let op = if self.next().map(|(token, _)| token) == Some(Token::Plus) {
                BinOp::Add
            } else {
                BinOp::Sub
            };
            let rhs = self.parse_term()?;
            lhs = Expr::BinOp {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    // term := unary (('*' | '/') unary | unary)*
    // Juxtaposition is implicit multiplication: `2x`, `2(x+1)`,
    // `x y` all mean a product, as on the HP-48.
    fn parse_term(&mut self) -> Result<Expr, CalcError> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek_token() {
                Some(Token::Star) => {
                    self.next();
                    BinOp::Mul
                }
                Some(Token::Slash) => {
                    self.next();
                    BinOp::Div
                }
                Some(Token::Number(_))
                | Some(Token::Ident(_))
                | Some(Token::LParen)
                | Some(Token::LBracket)
                | Some(Token::LBrace)
                    if !self.no_implicit_mul =>
                {
                    BinOp::Mul
                }
                _ => break,
            };
            let rhs = self.parse_unary()?;
            lhs = Expr::BinOp {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    // unary := '-' unary | power
    fn parse_unary(&mut self) -> Result<Expr, CalcError> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(parse_error(self.peek_pos(), "expression too deeply nested"));
        }
        self.depth += 1;
        let result = if matches!(self.peek_token(), Some(Token::Minus)) {
            self.next();
            self.parse_unary()
                .map(|operand| Expr::Neg(Box::new(operand)))
        } else {
            self.parse_power()
        };
        self.depth -= 1;
        result
    }

    // power := postfix ('^' unary)?   (right-associative; exponent may
    // be unary, so `2 ^ -3` parses)
    fn parse_power(&mut self) -> Result<Expr, CalcError> {
        let base = self.parse_primary()?;
        if matches!(self.peek_token(), Some(Token::Caret)) {
            self.next();
            let exponent = self.parse_unary()?;
            Ok(Expr::BinOp {
                op: BinOp::Pow,
                lhs: Box::new(base),
                rhs: Box::new(exponent),
            })
        } else {
            Ok(base)
        }
    }

    // postfix := primary (juxtaposition is handled in parse_term)
    /// Matrix literal with rows delimited by `open`/`close`:
    /// `[[expr, ...], [expr, ...]]` or `{{expr, ...}, {expr, ...}}`.
    /// Commas between elements and rows are optional: juxtaposition
    /// separates elements (implicit multiplication is disabled while
    /// parsing a row), and a row opening separates rows.
    fn parse_matrix(&mut self, open: Token, close: Token) -> Result<Expr, CalcError> {
        let (open_label, close_label) = match open {
            Token::LBracket => ("'[', ", "']'"),
            _ => ("'{', ", "'}'"),
        };
        let mut rows: Vec<Vec<Expr>> = Vec::new();
        loop {
            self.expect(&open, &format!("{open_label}starting matrix row"))?;
            let saved = self.no_implicit_mul;
            self.no_implicit_mul = true;
            let row_result = self.parse_matrix_row(close.clone(), close_label);
            self.no_implicit_mul = saved;
            rows.push(row_result?);
            match self.peek_token() {
                Some(Token::Comma) => {
                    self.next();
                }
                Some(t) if *t == close => {
                    self.next();
                    break;
                }
                Some(Token::LBracket) | Some(Token::LBrace) => {}
                _ => {
                    return Err(parse_error(
                        self.peek_pos(),
                        format!("expected ',' or {close_label} after matrix row"),
                    ));
                }
            }
        }
        Ok(Expr::Matrix(rows))
    }

    /// One matrix row: comma-separated or juxtaposed elements up to
    /// `close`. Caller has set `no_implicit_mul`.
    fn parse_matrix_row(
        &mut self,
        close: Token,
        close_label: &str,
    ) -> Result<Vec<Expr>, CalcError> {
        let mut row = Vec::new();
        loop {
            row.push(self.parse_expr()?);
            match self.peek_token() {
                Some(Token::Comma) => {
                    self.next();
                }
                Some(t) if *t == close => {
                    self.next();
                    break;
                }
                Some(Token::Number(_))
                | Some(Token::Ident(_))
                | Some(Token::LParen)
                | Some(Token::LBracket)
                | Some(Token::LBrace)
                | Some(Token::Minus) => {}
                _ => {
                    return Err(parse_error(
                        self.peek_pos(),
                        format!("expected ',' or {close_label} in matrix row"),
                    ));
                }
            }
        }
        Ok(row)
    }

    fn parse_primary(&mut self) -> Result<Expr, CalcError> {
        let result = match self.next() {
            Some((Token::Number(text), pos)) => Rational::from_decimal_str(&text)
                .map(Expr::Number)
                .map_err(|_| parse_error(pos, format!("invalid number {text:?}"))),
            Some((Token::Ident(name), _)) => {
                if matches!(self.peek_token(), Some(Token::LParen)) {
                    self.next(); // '('
                    let mut args = Vec::new();
                    if matches!(self.peek_token(), Some(Token::RParen)) {
                        self.next();
                    } else {
                        loop {
                            args.push(self.parse_expr()?);
                            match self.next() {
                                Some((Token::Comma, _)) => {}
                                Some((Token::RParen, _)) => break,
                                _ => {
                                    return Err(parse_error(
                                        self.peek_pos(),
                                        "expected ',' or ')' in argument list",
                                    ));
                                }
                            }
                        }
                    }
                    // `log` follows the math/programming convention:
                    // natural log, optionally to a given base. Rewrite
                    // to `ln` here so eval and the CAS see one form.
                    if name == "log" {
                        match args.len() {
                            1 => {
                                return Ok(Expr::Call {
                                    name: "ln".to_string(),
                                    args,
                                });
                            }
                            2 => {
                                let mut args = args.into_iter();
                                let x = args.next().unwrap();
                                let base = args.next().unwrap();
                                return Ok(Expr::BinOp {
                                    op: BinOp::Div,
                                    lhs: Box::new(Expr::Call {
                                        name: "ln".to_string(),
                                        args: vec![x],
                                    }),
                                    rhs: Box::new(Expr::Call {
                                        name: "ln".to_string(),
                                        args: vec![base],
                                    }),
                                });
                            }
                            _ => {}
                        }
                    }
                    Ok(Expr::Call { name, args })
                } else {
                    match name.as_str() {
                        "pi" => Ok(Expr::Constant(Constant::Pi)),
                        "e" => Ok(Expr::Constant(Constant::E)),
                        "c" => Ok(Expr::Constant(Constant::SpeedOfLight)),
                        "h" => Ok(Expr::Constant(Constant::Planck)),
                        "hbar" => Ok(Expr::Constant(Constant::ReducedPlanck)),
                        "G" => Ok(Expr::Constant(Constant::Gravitational)),
                        "kB" => Ok(Expr::Constant(Constant::Boltzmann)),
                        "qe" => Ok(Expr::Constant(Constant::ElementaryCharge)),
                        "NA" => Ok(Expr::Constant(Constant::Avogadro)),
                        "eps0" => Ok(Expr::Constant(Constant::VacuumPermittivity)),
                        "mu0" => Ok(Expr::Constant(Constant::VacuumPermeability)),
                        "me" => Ok(Expr::Constant(Constant::ElectronMass)),
                        _ => Ok(Expr::Variable(name)),
                    }
                }
            }
            Some((Token::Text(text), _)) => Ok(Expr::Text(text)),
            Some((Token::LBracket, _)) => self.parse_matrix(Token::LBracket, Token::RBracket),
            Some((Token::LBrace, _)) => {
                // Brace matrix literal: {{expr, ...}, {expr, ...}} or a
                // single row {expr, ...}.
                if matches!(
                    self.peek_token(),
                    Some(Token::LBrace) | Some(Token::LBracket)
                ) {
                    self.parse_matrix(Token::LBrace, Token::RBrace)
                } else {
                    let saved = self.no_implicit_mul;
                    self.no_implicit_mul = true;
                    let result = self.parse_matrix_row(Token::RBrace, "'}'");
                    self.no_implicit_mul = saved;
                    Ok(Expr::Matrix(vec![result?]))
                }
            }
            Some((Token::LParen, _)) => {
                let inner = self.parse_expr()?;
                self.expect(&Token::RParen, "')'")?;
                Ok(inner)
            }
            Some((_, pos)) => Err(parse_error(pos, "expected expression")),
            None => Err(parse_error(self.end_pos, "expected expression")),
        }?;
        // Unit suffix: `5_m`, `(2 + 3)_cm` — an identifier starting
        // with `_` immediately after a primary expression.
        if let Some(Token::Ident(name)) = self.peek_token().cloned() {
            if let Some(unit) = name.strip_prefix('_') {
                if !unit.is_empty() {
                    self.next();
                    let mut unit = unit.to_string();
                    // Compound units: `2_m/s` parses as one unit.
                    while matches!(self.peek_token(), Some(Token::Slash)) {
                        let after = self.tokens.get(self.index + 1);
                        match after {
                            Some((Token::Ident(next), _)) if crate::units::is_known_unit(next) => {
                                let next = next.clone();
                                self.next(); // '/'
                                self.next(); // unit name
                                unit.push('/');
                                unit.push_str(&next);
                            }
                            _ => break,
                        }
                    }
                    return Ok(Expr::Unit(Box::new(result), unit));
                }
            }
        }
        Ok(result)
    }
}

/// Cap on total AST depth. The `MAX_PARSE_DEPTH` guard only limits
/// nesting through `parse_unary`; a flat chain `1 + 1 + ...` builds a
/// left-deep tree whose depth grows with the number of terms, so a
/// post-parse iterative depth check is needed to stop evaluation /
/// CAS traversals overflowing the stack on such trees.
const MAX_AST_DEPTH: usize = 64;

fn check_ast_depth(expr: &Expr) -> Result<(), CalcError> {
    let mut stack: Vec<(&Expr, usize)> = vec![(expr, 0)];
    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_AST_DEPTH {
            return Err(parse_error(0, "expression too deep"));
        }
        match node {
            Expr::Neg(inner) => stack.push((inner, depth + 1)),
            Expr::BinOp { lhs, rhs, .. } => {
                stack.push((lhs, depth + 1));
                stack.push((rhs, depth + 1));
            }
            Expr::Call { args, .. } => {
                for arg in args {
                    stack.push((arg, depth + 1));
                }
            }
            Expr::Matrix(rows) => {
                for row in rows {
                    for cell in row {
                        stack.push((cell, depth + 1));
                    }
                }
            }
            Expr::Unit(amount, _) => stack.push((amount, depth + 1)),
            _ => {}
        }
    }
    Ok(())
}

/// Parse an algebraic expression into an `Expr`.
pub fn parse(input: &str) -> Result<Expr, CalcError> {
    let mut parser = Parser::new(tokenize(input)?, input.len());
    let expr = parser.parse_expr()?;
    parser.expect_eof()?;
    check_ast_depth(&expr)?;
    Ok(expr)
}

/// Parse `name(param, ...) = expr` into a `UserFunction` (1+ params).
pub fn parse_function_definition(input: &str) -> Result<UserFunction, CalcError> {
    let mut parser = Parser::new(tokenize(input)?, input.len());
    let name = match parser.next() {
        Some((Token::Ident(name), _)) => name,
        _ => return Err(parse_error(parser.peek_pos(), "expected function name")),
    };
    parser.expect(&Token::LParen, "'(' after function name")?;
    let mut params = Vec::new();
    loop {
        match parser.next() {
            Some((Token::Ident(param), _)) => {
                if params.contains(&param) {
                    return Err(parse_error(
                        parser.peek_pos(),
                        format!("duplicate parameter {param}"),
                    ));
                }
                params.push(param);
            }
            _ => return Err(parse_error(parser.peek_pos(), "expected parameter name")),
        }
        match parser.next() {
            Some((Token::Comma, _)) => {}
            Some((Token::RParen, _)) => break,
            _ => {
                return Err(parse_error(
                    parser.peek_pos(),
                    "expected ',' or ')' in parameter list",
                ));
            }
        }
    }
    parser.expect(&Token::Eq, "'='")?;
    let body = parser.parse_expr()?;
    parser.expect_eof()?;
    check_ast_depth(&body)?;
    Ok(UserFunction { name, params, body })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CalcError;

    #[test]
    fn multiplication_binds_tighter() {
        assert_eq!(parse("2 + 3 * 4").unwrap().to_string(), "2 + 3 * 4");
    }

    #[test]
    fn physical_constants_parse() {
        assert_eq!(parse("c").unwrap(), Expr::Constant(Constant::SpeedOfLight));
        assert_eq!(parse("h").unwrap(), Expr::Constant(Constant::Planck));
        assert_eq!(
            parse("hbar").unwrap(),
            Expr::Constant(Constant::ReducedPlanck)
        );
        assert_eq!(parse("G").unwrap(), Expr::Constant(Constant::Gravitational));
        assert_eq!(parse("kB").unwrap(), Expr::Constant(Constant::Boltzmann));
        assert_eq!(
            parse("qe").unwrap(),
            Expr::Constant(Constant::ElementaryCharge)
        );
        assert_eq!(parse("NA").unwrap(), Expr::Constant(Constant::Avogadro));
        assert_eq!(
            parse("eps0").unwrap(),
            Expr::Constant(Constant::VacuumPermittivity)
        );
        assert_eq!(
            parse("mu0").unwrap(),
            Expr::Constant(Constant::VacuumPermeability)
        );
        assert_eq!(parse("me").unwrap(), Expr::Constant(Constant::ElectronMass));
    }

    #[test]
    fn matrix_commas_optional() {
        assert_eq!(
            parse("[[1 2][3 4]]").unwrap().to_string(),
            "[[1, 2], [3, 4]]"
        );
        assert_eq!(
            parse("[[1, 2] [3, 4]]").unwrap().to_string(),
            "[[1, 2], [3, 4]]"
        );
        assert_eq!(parse("{1 2}").unwrap().to_string(), "[[1, 2]]");
        assert_eq!(
            parse("{{1 2} {3 4}}").unwrap().to_string(),
            "[[1, 2], [3, 4]]"
        );
        // Expressions inside rows still work; juxtaposition separates
        // elements instead of multiplying.
        assert_eq!(
            parse("[[1 + 2 3 * 4][-x 5]]").unwrap().to_string(),
            "[[1 + 2, 3 * 4], [-x, 5]]"
        );
        // Implicit multiplication outside matrices is unchanged.
        assert_eq!(parse("2x").unwrap().to_string(), "2 * x");
        assert_eq!(parse("1 2").unwrap().to_string(), "1 * 2");
    }

    #[test]
    fn brace_matrix_literals() {
        // {{...}, {...}} and single-row { ... } are matrix aliases.
        assert_eq!(
            parse("{{1, 2}, {3, 4}}").unwrap().to_string(),
            "[[1, 2], [3, 4]]"
        );
        assert_eq!(parse("{1, 2}").unwrap().to_string(), "[[1, 2]]");
        assert!(parse("{1, 2").is_err());
        assert!(parse("{{1, 2}, {3, 4}").is_err());
    }

    #[test]
    fn pow_is_right_associative() {
        assert_eq!(parse("2 ^ 3 ^ 2").unwrap().to_string(), "2 ^ 3 ^ 2");
    }

    #[test]
    fn unary_minus() {
        assert_eq!(parse("-x + 1").unwrap().to_string(), "-x + 1");
    }

    #[test]
    fn function_call() {
        assert_eq!(parse("sin(x + 1)").unwrap().to_string(), "sin(x + 1)");
    }

    #[test]
    fn number_with_exponent() {
        let expr = parse("1.5e3").unwrap();
        assert!(matches!(expr, Expr::Number(_)));
        assert_eq!(expr.to_string(), "1500");
    }

    #[test]
    fn parse_function_definition_ok() {
        let func = parse_function_definition("f(x, y) = x ^ 2 + y").unwrap();
        assert_eq!(func.name, "f");
        assert_eq!(func.params, vec!["x".to_string(), "y".to_string()]);
        assert_eq!(func.body.to_string(), "x ^ 2 + y");
    }

    #[test]
    fn implicit_multiplication() {
        assert_eq!(parse("2x").unwrap().to_string(), "2 * x");
        assert_eq!(parse("2(x + 1)").unwrap().to_string(), "2 * (x + 1)");
        assert_eq!(parse("sin(2x + 3)").unwrap().to_string(), "sin(2 * x + 3)");
        // `xy` is a single identifier, not a product.
        assert_eq!(parse("xy").unwrap().to_string(), "xy");
    }

    #[test]
    fn errors_have_positions() {
        for input in ["", "2 +", "(1"] {
            let err = parse(input).unwrap_err();
            assert!(
                matches!(err, CalcError::Parse { .. }),
                "expected Parse error for {input:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn constants_are_case_sensitive() {
        assert_eq!(parse("pi").unwrap(), Expr::Constant(Constant::Pi));
        assert_eq!(parse("e").unwrap(), Expr::Constant(Constant::E));
        assert_eq!(parse("Pi").unwrap(), Expr::Variable("Pi".to_string()));
        assert_eq!(parse("PI").unwrap(), Expr::Variable("PI".to_string()));
        assert_eq!(parse("E").unwrap(), Expr::Variable("E".to_string()));
        // Identifiers merely starting with a constant name are variables.
        assert_eq!(parse("e3").unwrap(), Expr::Variable("e3".to_string()));
        assert_eq!(parse("pie").unwrap(), Expr::Variable("pie".to_string()));
    }

    #[test]
    fn unary_exponent_parses() {
        assert_eq!(parse("2 ^ -3").unwrap().to_string(), "2 ^ -3");
        assert_eq!(parse("x ^ -1").unwrap().to_string(), "x ^ -1");
        // The exponent is a full `unary`, so `-3 ^ 2` is `-(3 ^ 2)`.
        assert_eq!(parse("2 ^ -3 ^ 2").unwrap().to_string(), "2 ^ -(3 ^ 2)");
    }

    #[test]
    fn display_output_round_trips() {
        for input in ["pi", "e", "2 ^ -3", "x ^ -1", "sin(x + 1)"] {
            let expr = parse(input).unwrap();
            let reparsed = parse(&expr.to_string()).unwrap();
            assert_eq!(reparsed, expr, "round trip failed for {input:?}");
        }
    }

    #[test]
    fn unary_minus_binds_looser_than_pow() {
        assert_eq!(parse("-x ^ 2").unwrap().to_string(), "-(x ^ 2)");
    }

    #[test]
    fn subtraction_and_division_are_left_associative() {
        assert_eq!(parse("1 - 2 - 3").unwrap().to_string(), "1 - 2 - 3");
        assert_eq!(parse("8 / 4 / 2").unwrap().to_string(), "8 / 4 / 2");
    }

    #[test]
    fn parentheses_override_precedence() {
        assert_eq!(parse("(2 + 3) * 4").unwrap().to_string(), "(2 + 3) * 4");
    }

    #[test]
    fn number_forms() {
        assert_eq!(parse(".5").unwrap().to_string(), "1/2");
        assert_eq!(parse("5.").unwrap().to_string(), "5");
        assert_eq!(parse("1.5e-2").unwrap().to_string(), "3/200");
        assert_eq!(parse("2E2").unwrap().to_string(), "200");
        assert_eq!(parse("1.5e+3").unwrap().to_string(), "1500");
    }

    #[test]
    fn function_call_with_no_args_and_whitespace_before_paren() {
        assert_eq!(parse("f()").unwrap().to_string(), "f()");
        assert_eq!(parse("sin (x)").unwrap().to_string(), "sin(x)");
        assert_eq!(parse("max(1, 2, 3)").unwrap().to_string(), "max(1, 2, 3)");
    }

    #[test]
    fn log_normalizes_to_ln() {
        // log(x) is the natural log; log(x, base) is ln(x)/ln(base).
        assert_eq!(parse("log(100)").unwrap().to_string(), "ln(100)");
        assert_eq!(parse("log(x)").unwrap().to_string(), "ln(x)");
        assert_eq!(
            parse("log(100, 10)").unwrap().to_string(),
            "ln(100) / ln(10)"
        );
        assert_eq!(parse("log(x, 2)").unwrap().to_string(), "ln(x) / ln(2)");
        // Other arities stay as `log` so eval reports an arity error.
        assert_eq!(parse("log()").unwrap().to_string(), "log()");
        assert_eq!(parse("log(1, 2, 3)").unwrap().to_string(), "log(1, 2, 3)");
    }

    #[test]
    fn malformed_inputs_are_parse_errors() {
        for input in [
            "(1 + 2", "1 + 2)", "()", "+1", "sin(x,)", "sin(,x)", "sin(x", "1e", "1e+", "2 $ 3",
            "f(x) = ", ".",
        ] {
            let err = parse(input).unwrap_err();
            assert!(
                matches!(err, CalcError::Parse { .. }),
                "expected Parse error for {input:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn deeply_nested_input_is_parse_error_not_stack_overflow() {
        let nested_parens = format!("{}1{}", "(".repeat(1000), ")".repeat(1000));
        assert!(
            matches!(parse(&nested_parens), Err(CalcError::Parse { .. })),
            "1000 nested parentheses must be a Parse error"
        );
        let minus_chain = format!("{}1", "-".repeat(1000));
        assert!(
            matches!(parse(&minus_chain), Err(CalcError::Parse { .. })),
            "1000 unary minuses must be a Parse error"
        );
        let nested_calls = format!("{}1{}", "sin(".repeat(1000), ")".repeat(1000));
        assert!(
            matches!(parse(&nested_calls), Err(CalcError::Parse { .. })),
            "1000 nested calls must be a Parse error"
        );
        // Moderately nested input still parses.
        let shallow = format!("{}1{}", "(".repeat(20), ")".repeat(20));
        assert!(parse(&shallow).is_ok());
    }

    #[test]
    fn display_round_trips_equal_precedence_right_children() {
        for input in ["1 + (2 - 3)", "1 * (2 / 3)", "1 + (2 + 3)"] {
            let expr = parse(input).unwrap();
            assert_eq!(expr.to_string(), input, "display changed {input:?}");
            let reparsed = parse(&expr.to_string()).unwrap();
            assert_eq!(reparsed, expr, "round trip changed AST for {input:?}");
            assert_eq!(
                reparsed.to_string(),
                expr.to_string(),
                "round trip changed display for {input:?}"
            );
        }
    }

    #[test]
    fn function_definition_rejects_bad_shapes() {
        for input in [
            "f() = x",
            "f(x) x",
            "f x = 1",
            "f(x) = ",
            "f(,x) = x",
            "f(x,) = x",
            "f(x) = x +",
            "= x",
            "f(x) == x",
            "42(x) = x",
        ] {
            let err = parse_function_definition(input).unwrap_err();
            assert!(
                matches!(err, CalcError::Parse { .. }),
                "expected Parse error for {input:?}, got {err:?}"
            );
        }
    }
}
