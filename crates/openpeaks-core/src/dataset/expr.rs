//! Parser and evaluator for `Step::Derive` expressions.
//!
//! Grammar (precedence low to high): `||`, `&&`, comparisons, `+ -`, `* / %`,
//! unary `- + !`, primary (literal, column, call, parenthesized expression).
//! Evaluation is total: invalid operands and division by zero produce `Null`.

use super::{Cell, Column, config_error};
use crate::error::CoreError;

const MAX_EXPRESSION_LENGTH: usize = 512;
const MAX_NESTING_DEPTH: usize = 32;

#[derive(Debug, Clone)]
enum Node {
    Literal(Cell),
    Column(usize),
    Unary(UnaryOp, Box<Node>),
    Binary(BinaryOp, Box<Node>, Box<Node>),
    Call(String, Vec<Node>),
}

#[derive(Debug, Clone, Copy)]
enum UnaryOp {
    Neg,
    Pos,
    Not,
}

#[derive(Debug, Clone, Copy)]
enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

/// A parsed expression over a table's columns.
#[derive(Debug, Clone)]
pub(crate) struct Expr {
    root: Node,
}

impl Expr {
    pub(crate) fn parse(input: &str, columns: &[Column]) -> Result<Self, CoreError> {
        if input.trim().is_empty() {
            return Err(config_error("expression is empty"));
        }
        if input.chars().count() > MAX_EXPRESSION_LENGTH {
            return Err(config_error(format!(
                "expression is longer than {MAX_EXPRESSION_LENGTH} characters"
            )));
        }
        let mut parser = Parser {
            chars: input.chars().collect(),
            pos: 0,
            columns,
            depth: 0,
        };
        let root = parser.parse_or()?;
        parser.skip_ws();
        if parser.pos < parser.chars.len() {
            return Err(config_error(format!(
                "unexpected character `{}` in expression at position {}",
                parser.chars[parser.pos], parser.pos
            )));
        }
        Ok(Self { root })
    }

    pub(crate) fn eval(&self, row: &[Cell]) -> Cell {
        eval_node(&self.root, row)
    }
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    columns: &'a [Column],
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn eat_char(&mut self, expected: char) -> bool {
        self.skip_ws();
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_str(&mut self, expected: &str) -> bool {
        self.skip_ws();
        let mut offset = 0;
        for ch in expected.chars() {
            if self.peek_at(offset) != Some(ch) {
                return false;
            }
            offset += 1;
        }
        self.pos += offset;
        true
    }

    fn enter_depth(&mut self) -> Result<(), CoreError> {
        self.depth += 1;
        if self.depth > MAX_NESTING_DEPTH {
            return Err(config_error(format!(
                "expression nesting exceeds depth {MAX_NESTING_DEPTH}"
            )));
        }
        Ok(())
    }

    fn exit_depth(&mut self) {
        self.depth -= 1;
    }

    fn parse_or(&mut self) -> Result<Node, CoreError> {
        let mut left = self.parse_and()?;
        while self.eat_str("||") {
            let right = self.parse_and()?;
            left = Node::Binary(BinaryOp::Or, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Node, CoreError> {
        let mut left = self.parse_comparison()?;
        while self.eat_str("&&") {
            let right = self.parse_comparison()?;
            left = Node::Binary(BinaryOp::And, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Node, CoreError> {
        let mut left = self.parse_additive()?;
        loop {
            let op = if self.eat_str("==") {
                Some(BinaryOp::Eq)
            } else if self.eat_str("!=") {
                Some(BinaryOp::Ne)
            } else if self.eat_str("<=") {
                Some(BinaryOp::Le)
            } else if self.eat_str(">=") {
                Some(BinaryOp::Ge)
            } else if self.eat_str("<") {
                Some(BinaryOp::Lt)
            } else if self.eat_str(">") {
                Some(BinaryOp::Gt)
            } else {
                None
            };
            let Some(op) = op else { break };
            let right = self.parse_additive()?;
            left = Node::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Node, CoreError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = if self.eat_char('+') {
                Some(BinaryOp::Add)
            } else if self.eat_char('-') {
                Some(BinaryOp::Sub)
            } else {
                None
            };
            let Some(op) = op else { break };
            let right = self.parse_multiplicative()?;
            left = Node::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Node, CoreError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = if self.eat_char('*') {
                Some(BinaryOp::Mul)
            } else if self.eat_char('/') {
                Some(BinaryOp::Div)
            } else if self.eat_char('%') {
                Some(BinaryOp::Mod)
            } else {
                None
            };
            let Some(op) = op else { break };
            let right = self.parse_unary()?;
            left = Node::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Node, CoreError> {
        self.skip_ws();
        let op = match self.peek() {
            Some('-') => Some(UnaryOp::Neg),
            Some('+') => Some(UnaryOp::Pos),
            Some('!') => {
                if self.peek_at(1) == Some('=') {
                    None
                } else {
                    Some(UnaryOp::Not)
                }
            }
            _ => None,
        };
        let Some(op) = op else {
            return self.parse_primary();
        };
        self.pos += 1;
        self.enter_depth()?;
        let operand = self.parse_unary();
        self.exit_depth();
        let operand = operand?;
        Ok(Node::Unary(op, Box::new(operand)))
    }

    fn parse_primary(&mut self) -> Result<Node, CoreError> {
        self.skip_ws();
        let Some(ch) = self.peek() else {
            return Err(config_error("expression ended unexpectedly"));
        };
        if ch == '(' {
            self.pos += 1;
            self.enter_depth()?;
            let inner = self.parse_or();
            self.exit_depth();
            let inner = inner?;
            if !self.eat_char(')') {
                return Err(config_error("missing closing `)` in expression"));
            }
            return Ok(inner);
        }
        if ch == '"' || ch == '\'' {
            return Ok(Node::Literal(Cell::Text(self.parse_string(ch)?)));
        }
        if ch.is_ascii_digit() || (ch == '.' && self.peek_at(1).is_some_and(|c| c.is_ascii_digit()))
        {
            return self.parse_number();
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            return self.parse_identifier();
        }
        Err(config_error(format!(
            "unexpected character `{ch}` in expression at position {}",
            self.pos
        )))
    }

    fn parse_string(&mut self, quote: char) -> Result<String, CoreError> {
        self.pos += 1;
        let mut value = String::new();
        while let Some(ch) = self.peek() {
            self.pos += 1;
            if ch == quote {
                return Ok(value);
            }
            if ch == '\\' {
                let Some(escaped) = self.peek() else {
                    return Err(config_error("unterminated string escape in expression"));
                };
                self.pos += 1;
                value.push(match escaped {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    other => other,
                });
            } else {
                value.push(ch);
            }
        }
        Err(config_error("unterminated string literal in expression"))
    }

    fn parse_number(&mut self) -> Result<Node, CoreError> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.peek() == Some('.') {
            self.pos += 1;
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if self.peek().is_some_and(|c| c == 'e' || c == 'E') {
            let saved = self.pos;
            self.pos += 1;
            if self.peek().is_some_and(|c| c == '+' || c == '-') {
                self.pos += 1;
            }
            if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.pos += 1;
                }
            } else {
                self.pos = saved;
            }
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        match text.parse::<f64>() {
            Ok(number) if number.is_finite() => Ok(Node::Literal(Cell::Number(number))),
            _ => Err(config_error(format!(
                "invalid number literal `{text}` in expression"
            ))),
        }
    }

    fn parse_identifier(&mut self) -> Result<Node, CoreError> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            self.pos += 1;
        }
        let name: String = self.chars[start..self.pos].iter().collect();
        self.skip_ws();
        if self.peek() == Some('(') {
            self.pos += 1;
            self.enter_depth()?;
            let args = self.parse_arguments();
            self.exit_depth();
            let args = args?;
            self.validate_call(&name, args.len())?;
            return Ok(Node::Call(name, args));
        }
        if let Some(index) = self.columns.iter().position(|column| column.name == name) {
            return Ok(Node::Column(index));
        }
        match name.as_str() {
            "true" => Ok(Node::Literal(Cell::Number(1.0))),
            "false" => Ok(Node::Literal(Cell::Number(0.0))),
            _ => Err(config_error(format!(
                "expression references unknown column `{name}`"
            ))),
        }
    }

    fn parse_arguments(&mut self) -> Result<Vec<Node>, CoreError> {
        let mut args = Vec::new();
        if self.eat_char(')') {
            return Ok(args);
        }
        loop {
            args.push(self.parse_or()?);
            if self.eat_char(',') {
                continue;
            }
            if self.eat_char(')') {
                return Ok(args);
            }
            return Err(config_error("missing `)` or `,` in function call"));
        }
    }

    fn validate_call(&self, name: &str, count: usize) -> Result<(), CoreError> {
        let check = |min: usize, max: usize| -> Result<(), CoreError> {
            if count < min || count > max {
                let expected = if min == max {
                    format!("{min}")
                } else if max == usize::MAX {
                    format!("at least {min}")
                } else {
                    format!("{min} to {max}")
                };
                Err(config_error(format!(
                    "function `{name}` expects {expected} argument(s), got {count}"
                )))
            } else {
                Ok(())
            }
        };
        match name {
            "abs" | "sqrt" | "ln" | "log10" | "exp" | "floor" | "ceil" | "isnull" => check(1, 1),
            "round" => check(1, 2),
            "min" | "max" | "coalesce" => check(1, usize::MAX),
            "clamp" | "if" => check(3, 3),
            _ => Err(config_error(format!(
                "unknown function `{name}` in expression"
            ))),
        }
    }
}

fn numeric(cell: &Cell) -> Option<f64> {
    match cell {
        Cell::Number(number) if number.is_finite() => Some(*number),
        _ => None,
    }
}

fn boolean(value: bool) -> Cell {
    Cell::Number(if value { 1.0 } else { 0.0 })
}

fn truthy(cell: &Cell) -> bool {
    match cell {
        Cell::Null => false,
        Cell::Number(number) => number.is_finite() && *number != 0.0,
        Cell::Text(text) => !text.is_empty(),
    }
}

fn eval_node(node: &Node, row: &[Cell]) -> Cell {
    match node {
        Node::Literal(cell) => cell.clone(),
        Node::Column(index) => row.get(*index).cloned().unwrap_or(Cell::Null),
        Node::Unary(op, operand) => {
            let value = eval_node(operand, row);
            match op {
                UnaryOp::Neg => Cell::number(numeric(&value).map(|n| -n)),
                UnaryOp::Pos => Cell::number(numeric(&value)),
                UnaryOp::Not => boolean(!truthy(&value)),
            }
        }
        Node::Binary(op, left, right) => eval_binary(*op, left, right, row),
        Node::Call(name, args) => eval_call(name, args, row),
    }
}

fn eval_binary(op: BinaryOp, left: &Node, right: &Node, row: &[Cell]) -> Cell {
    match op {
        BinaryOp::And => {
            if !truthy(&eval_node(left, row)) {
                return boolean(false);
            }
            boolean(truthy(&eval_node(right, row)))
        }
        BinaryOp::Or => {
            if truthy(&eval_node(left, row)) {
                return boolean(true);
            }
            boolean(truthy(&eval_node(right, row)))
        }
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
            let a = eval_node(left, row);
            let b = eval_node(right, row);
            let a_null = a.is_null();
            let b_null = b.is_null();
            let result = match op {
                BinaryOp::Eq => !a_null && !b_null && a.compare(&b).is_eq(),
                BinaryOp::Ne => a_null || b_null || !a.compare(&b).is_eq(),
                _ if a_null || b_null => false,
                BinaryOp::Lt => a.compare(&b).is_lt(),
                BinaryOp::Le => !a.compare(&b).is_gt(),
                BinaryOp::Gt => a.compare(&b).is_gt(),
                BinaryOp::Ge => !a.compare(&b).is_lt(),
                _ => unreachable!(),
            };
            boolean(result)
        }
        BinaryOp::Add => {
            let a = eval_node(left, row);
            let b = eval_node(right, row);
            if let (Cell::Text(a), Cell::Text(b)) = (&a, &b) {
                return Cell::Text(format!("{a}{b}"));
            }
            match (numeric(&a), numeric(&b)) {
                (Some(a), Some(b)) => Cell::number(Some(a + b)),
                _ => Cell::Null,
            }
        }
        BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
            let a = eval_node(left, row);
            let b = eval_node(right, row);
            let (Some(a), Some(b)) = (numeric(&a), numeric(&b)) else {
                return Cell::Null;
            };
            let value = match op {
                BinaryOp::Sub => a - b,
                BinaryOp::Mul => a * b,
                BinaryOp::Div => {
                    if b == 0.0 {
                        return Cell::Null;
                    }
                    a / b
                }
                BinaryOp::Mod => {
                    if b == 0.0 {
                        return Cell::Null;
                    }
                    a % b
                }
                _ => unreachable!(),
            };
            Cell::number(Some(value))
        }
    }
}

fn eval_call(name: &str, args: &[Node], row: &[Cell]) -> Cell {
    if name == "if" {
        return if truthy(&eval_node(&args[0], row)) {
            eval_node(&args[1], row)
        } else {
            eval_node(&args[2], row)
        };
    }
    if name == "coalesce" {
        for arg in args {
            let value = eval_node(arg, row);
            if !value.is_null() {
                return value;
            }
        }
        return Cell::Null;
    }
    let values: Vec<Cell> = args.iter().map(|arg| eval_node(arg, row)).collect();
    match name {
        "isnull" => boolean(values[0].is_null()),
        "abs" => Cell::number(numeric(&values[0]).map(f64::abs)),
        "sqrt" => {
            let Some(x) = numeric(&values[0]).filter(|x| *x >= 0.0) else {
                return Cell::Null;
            };
            Cell::number(Some(x.sqrt()))
        }
        "ln" => {
            let Some(x) = numeric(&values[0]).filter(|x| *x > 0.0) else {
                return Cell::Null;
            };
            Cell::number(Some(x.ln()))
        }
        "log10" => {
            let Some(x) = numeric(&values[0]).filter(|x| *x > 0.0) else {
                return Cell::Null;
            };
            Cell::number(Some(x.log10()))
        }
        "exp" => Cell::number(numeric(&values[0]).map(f64::exp)),
        "floor" => Cell::number(numeric(&values[0]).map(f64::floor)),
        "ceil" => Cell::number(numeric(&values[0]).map(f64::ceil)),
        "round" => {
            let Some(x) = numeric(&values[0]) else {
                return Cell::Null;
            };
            let digits = match values.get(1) {
                Some(cell) => match numeric(cell) {
                    Some(n) if n.is_finite() => n.round(),
                    _ => return Cell::Null,
                },
                None => 0.0,
            };
            if !(-15.0..=15.0).contains(&digits) {
                return Cell::Null;
            }
            let factor = 10f64.powi(digits as i32);
            Cell::number(Some((x * factor).round() / factor))
        }
        "min" | "max" => {
            let mut best: Option<f64> = None;
            for cell in &values {
                if cell.is_null() {
                    continue;
                }
                let Some(number) = numeric(cell) else {
                    return Cell::Null;
                };
                best = Some(match best {
                    None => number,
                    Some(current) => {
                        if name == "min" {
                            if number.total_cmp(&current).is_lt() {
                                number
                            } else {
                                current
                            }
                        } else if number.total_cmp(&current).is_gt() {
                            number
                        } else {
                            current
                        }
                    }
                });
            }
            Cell::number(best)
        }
        "clamp" => {
            let (Some(x), Some(lo), Some(hi)) = (
                numeric(&values[0]),
                numeric(&values[1]),
                numeric(&values[2]),
            ) else {
                return Cell::Null;
            };
            if lo > hi {
                return Cell::Null;
            }
            Cell::number(Some(x.clamp(lo, hi)))
        }
        _ => Cell::Null,
    }
}
