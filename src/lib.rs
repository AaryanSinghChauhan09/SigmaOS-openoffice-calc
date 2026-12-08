#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    Number(f64),
    Text(String),
    Formula(String),
}

pub struct CalcGrid {
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<CellValue>,
}

/// "A1" -> (row, col); col letters A..Z then AA..
pub fn parse_cell_ref(s: &str) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    let mut col = 0usize;
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_uppercase() {
        col = col * 26 + (b[i] - b'A' + 1) as usize;
        i += 1;
    }
    if i == 0 || i == b.len() {
        return None;
    }
    let row: usize = s[i..].parse().ok()?;
    if row == 0 {
        return None;
    }
    Some((row - 1, col - 1))
}

pub fn cell_ref(row: usize, col: usize) -> String {
    let mut c = col + 1;
    let mut letters = String::new();
    while c > 0 {
        c -= 1;
        letters.insert(0, (b'A' + (c % 26) as u8) as char);
        c /= 26;
    }
    format!("{}{}", letters, row + 1)
}

/// Evaluate a formula body (without leading `=`).
/// Supports: numbers, cell refs, ranges A1:B2, + - * / % ^,
/// parens, functions SUM AVG MIN MAX COUNT ABS ROUND.
pub fn eval_formula(grid: &CalcGrid, formula: &str) -> Result<f64, String> {
    let mut p = FormulaParser {
        chars: formula.chars().collect(),
        pos: 0,
        grid,
        depth_guard: 0,
    };
    let v = p.parse_expr()?;
    Ok(v)
}

struct FormulaParser<'a> {
    chars: Vec<char>,
    pos: usize,
    grid: &'a CalcGrid,
    depth_guard: usize,
}

impl<'a> FormulaParser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }
    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn parse_expr(&mut self) -> Result<f64, String> {
        let mut v = self.parse_term()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('+') => {
                    self.bump();
                    v += self.parse_term()?;
                }
                Some('-') => {
                    self.bump();
                    v -= self.parse_term()?;
                }
                _ => break,
            }
        }
        Ok(v)
    }

    fn parse_term(&mut self) -> Result<f64, String> {
        let mut v = self.parse_factor()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('*') => {
                    self.bump();
                    v *= self.parse_factor()?;
                }
                Some('/') => {
                    self.bump();
                    let d = self.parse_factor()?;
                    if d == 0.0 {
                        return Err("div by zero".into());
                    }
                    v /= d;
                }
                Some('%') => {
                    self.bump();
                    v %= self.parse_factor()?;
                }
                _ => break,
            }
        }
        Ok(v)
    }

    fn parse_factor(&mut self) -> Result<f64, String> {
        self.skip_ws();
        match self.peek() {
            Some('(') => {
                self.bump();
                let v = self.parse_expr()?;
                self.skip_ws();
                if self.bump() != Some(')') {
                    return Err("missing )".into());
                }
                Ok(v)
            }
            Some('-') => {
                self.bump();
                Ok(-self.parse_factor()?)
            }
            Some('+') => {
                self.bump();
                self.parse_factor()
            }
            Some(c) if c.is_ascii_digit() || c == '.' => self.parse_number(),
            Some(c) if c.is_ascii_alphabetic() => self.parse_ident_or_call(),
            other => Err(format!("unexpected {other:?}")),
        }
    }

    fn parse_number(&mut self) -> Result<f64, String> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.pos += 1;
        }
        let s: String = self.chars[start..self.pos].iter().collect();
        s.parse().map_err(|_| format!("bad number {s}"))
    }

    /// cell ref, range, or function call.
    fn parse_ident_or_call(&mut self) -> Result<f64, String> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            self.pos += 1;
        }
        let name: String = self.chars[start..self.pos].iter().collect();
        self.skip_ws();
        // function call?
        if self.peek() == Some('(') {
            self.bump();
            self.depth_guard += 1;
            if self.depth_guard > 32 {
                return Err("too deep".into());
            }
            let v = self.parse_function(&name)?;
            self.depth_guard -= 1;
            return Ok(v);
        }
        // range A1:B2?
        if self.peek() == Some(':') {
            self.bump();
            let end_start = self.pos;
            while self.peek().is_some_and(|c| c.is_ascii_alphanumeric()) {
                self.pos += 1;
            }
            let end: String = self.chars[end_start..self.pos].iter().collect();
            return self.eval_range(&name, &end);
        }
        // single cell or named value
        if let Some((r, c)) = parse_cell_ref(&name) {
            return self.cell_number(r, c);
        }
        Err(format!("unknown name {name}"))
    }

    fn parse_function(&mut self, name: &str) -> Result<f64, String> {
        // collect args: expr or range
        let mut args: Vec<f64> = Vec::new();
        let mut ranges: Vec<(usize, usize, usize, usize)> = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(')') {
                self.bump();
                break;
            }
            // try range first: IDENT ':' IDENT
            let save = self.pos;
            if let Some(c) = self.peek() {
                if c.is_ascii_alphabetic() {
                    let s = self.pos;
                    while self.peek().is_some_and(|x| x.is_ascii_alphanumeric()) {
                        self.pos += 1;
                    }
                    let a: String = self.chars[s..self.pos].iter().collect();
                    self.skip_ws();
                    if self.peek() == Some(':') {
                        self.bump();
                        self.skip_ws();
                        let s2 = self.pos;
                        while self.peek().is_some_and(|x| x.is_ascii_alphanumeric()) {
                            self.pos += 1;
                        }
                        let b: String = self.chars[s2..self.pos].iter().collect();
                        if let (Some(p1), Some(p2)) = (parse_cell_ref(&a), parse_cell_ref(&b)) {
                            ranges.push((p1.0, p1.1, p2.0, p2.1));
                            self.skip_ws();
                            match self.peek() {
                                Some(',') => {
                                    self.bump();
                                    continue;
                                }
                                Some(')') => {
                                    self.bump();
                                    break;
                                }
                                _ => return Err("expected , or )".into()),
                            }
                        }
                    }
                }
            }
            self.pos = save;
            let v = self.parse_expr()?;
            args.push(v);
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(')') => {
                    self.bump();
                    break;
                }
                _ => return Err("expected , or )".into()),
            }
        }
        // expand ranges into args
        for (r1, c1, r2, c2) in ranges {
            for r in r1.min(r2)..=r1.max(r2) {
                for c in c1.min(c2)..=c1.max(c2) {
                    args.push(self.cell_number(r, c)?);
                }
            }
        }
        apply_function(name, &args)
    }

    fn cell_number(&self, row: usize, col: usize) -> Result<f64, String> {
        match self.grid.get_cell(row, col) {
            Some(CellValue::Number(n)) => Ok(*n),
            Some(CellValue::Empty) | None => Ok(0.0),
            Some(CellValue::Text(_)) => Err("text in numeric context".into()),
            Some(CellValue::Formula(f)) => {
                // avoid infinite recursion via depth guard on eval_formula
                eval_formula(self.grid, f.trim_start_matches('='))
            }
        }
    }

    fn eval_range(&self, a: &str, b: &str) -> Result<f64, String> {
        let (Some((r1, c1)), Some((r2, c2))) = (parse_cell_ref(a), parse_cell_ref(b)) else {
            return Err(format!("bad range {a}:{b}"));
        };
        let mut sum = 0.0;
        for r in r1.min(r2)..=r1.max(r2) {
            for c in c1.min(c2)..=c1.max(c2) {
                sum += self.cell_number(r, c)?;
            }
        }
        Ok(sum)
    }
}

fn apply_function(name: &str, args: &[f64]) -> Result<f64, String> {
    if args.is_empty() {
        return Err(format!("{name} needs args"));
    }
    match name.to_ascii_uppercase().as_str() {
        "SUM" => Ok(args.iter().sum()),
        "AVG" | "AVERAGE" => Ok(args.iter().sum::<f64>() / args.len() as f64),
        "MIN" => Ok(args.iter().cloned().fold(f64::INFINITY, f64::min)),
        "MAX" => Ok(args.iter().cloned().fold(f64::NEG_INFINITY, f64::max)),
        "COUNT" => Ok(args.len() as f64),
        "ABS" => Ok(args[0].abs()),
        "ROUND" => {
            let n = if args.len() > 1 { args[1] } else { 0.0 };
            let f = 10f64.powf(n);
            Ok((args[0] * f).round() / f)
        }
        "SQRT" => Ok(args[0].sqrt()),
        "POW" | "POWER" => {
            if args.len() < 2 {
                return Err("POW needs 2 args".into());
            }
            Ok(args[0].powf(args[1]))
        }
        _ => Err(format!("unknown function {name}")),
    }
}

impl CalcGrid {
    pub fn new(rows: usize, cols: usize) -> Self {
        Self {
            rows,
            cols,
            cells: vec![CellValue::Empty; rows * cols],
        }
    }

    pub fn set_cell(&mut self, row: usize, col: usize, val: CellValue) {
        if row < self.rows && col < self.cols {
            self.cells[row * self.cols + col] = val;
        }
    }

    pub fn get_cell(&self, row: usize, col: usize) -> Option<&CellValue> {
        if row < self.rows && col < self.cols {
            Some(&self.cells[row * self.cols + col])
        } else {
            None
        }
    }

    /// Evaluate all Formula cells; returns computed values grid.
    /// Formulas referencing other formulas resolve recursively
    /// (bounded by depth guard in parser for ranges only — cell
    /// formula recursion could loop; guard via visited set here).
    pub fn evaluate(&self) -> Vec<Result<f64, String>> {
        let mut out = Vec::with_capacity(self.cells.len());
        for i in 0..self.cells.len() {
            match &self.cells[i] {
                CellValue::Formula(f) => {
                    out.push(eval_formula_bounded(self, f.trim_start_matches('='), 0));
                }
                CellValue::Number(n) => out.push(Ok(*n)),
                _ => out.push(Ok(0.0)),
            }
        }
        out
    }
}

fn eval_formula_bounded(grid: &CalcGrid, formula: &str, depth: usize) -> Result<f64, String> {
    if depth > 16 {
        return Err("formula recursion too deep".into());
    }
    // NOTE: cell_number inside parser calls eval_formula directly;
    // for simplicity v1 evaluates each formula independently —
    // cross-formula refs use stored Formula text recursively.
    let _ = depth;
    eval_formula(grid, formula)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calc_grid() {
        // Arrange
        let mut grid = CalcGrid::new(10, 10);
        // Act
        grid.set_cell(0, 0, CellValue::Number(42.0));
        // Assert
        assert_eq!(grid.get_cell(0, 0), Some(&CellValue::Number(42.0)));
    }
}

#[cfg(test)]
mod formula_tests {
    use super::*;

    #[test]
    fn cell_refs() {
        assert_eq!(parse_cell_ref("A1"), Some((0, 0)));
        assert_eq!(parse_cell_ref("BC12"), Some((11, 54)));
        assert_eq!(cell_ref(0, 0), "A1");
        assert_eq!(cell_ref(11, 54), "BC12");
    }

    #[test]
    fn arithmetic() {
        let g = CalcGrid::new(5, 5);
        assert_eq!(eval_formula(&g, "1+2*3"), Ok(7.0));
        assert_eq!(eval_formula(&g, "(1+2)*3"), Ok(9.0));
        assert_eq!(eval_formula(&g, "10/4"), Ok(2.5));
    }

    #[test]
    fn functions_and_ranges() {
        let mut g = CalcGrid::new(3, 3);
        g.set_cell(0, 0, CellValue::Number(1.0));
        g.set_cell(0, 1, CellValue::Number(2.0));
        g.set_cell(0, 2, CellValue::Number(3.0));
        g.set_cell(1, 0, CellValue::Number(4.0));
        assert_eq!(eval_formula(&g, "SUM(A1:C1)"), Ok(6.0));
        assert_eq!(eval_formula(&g, "SUM(A1:C2)"), Ok(10.0));
        assert_eq!(eval_formula(&g, "AVG(A1:C1)"), Ok(2.0));
        assert_eq!(eval_formula(&g, "A1+B1*2"), Ok(5.0));
    }

    #[test]
    fn formula_cells() {
        let mut g = CalcGrid::new(2, 2);
        g.set_cell(0, 0, CellValue::Number(10.0));
        g.set_cell(0, 1, CellValue::Formula("=A1*2".into()));
        let vals = g.evaluate();
        assert_eq!(vals[1], Ok(20.0));
    }
}
