//! Parse data only. Never interpret macros, external resources or markup.
use super::symbols::{alphabet, symbol};

pub(super) type Expr = Vec<Part>;

pub(super) enum Part {
    Text(String),
    Literal(String),
    Function(String),
    Fraction(Expr, Expr),
    Binomial(Expr, Expr),
    Root(Expr, Expr),
    Scripts {
        base: Box<Part>,
        lower: Expr,
        upper: Expr,
        limits: bool,
    },
    Accent(&'static str, Expr),
    Style(&'static str, Expr),
    Fence(String, Expr, String),
    Table(String, Vec<Vec<Expr>>),
}

pub(super) enum Error {
    Empty,
    Syntax,
    Unsupported(String),
    Limit,
}

type Parsed<T> = Result<T, Error>;

// Charge for the structure the UI will actually lay out. A long run of
// ordinary letters produces one text element, not thousands of elements.
struct Parser<'a> {
    rest: &'a str,
    budget: usize,
    cells: usize,
}

pub(super) fn parse(source: &str) -> Parsed<Expr> {
    if source.is_empty() {
        return Err(Error::Empty);
    }
    if source.encode_utf16().take(4001).count() > 4000 || source.matches('\\').count() > 180 {
        return Err(Error::Limit);
    }
    let mut parser = Parser {
        rest: source,
        budget: 360,
        cells: 128,
    };
    let body = parser.sequence(0, &[])?;
    if !visible(&body) {
        return Err(Error::Syntax);
    }
    Ok(body)
}

// Spacing commands and empty text are legal between terms, but on their
// own would leave the preview and linear copy deceptively blank.
fn visible(parts: &[Part]) -> bool {
    parts.iter().any(|part| match part {
        Part::Text(text) | Part::Literal(text) => !text.trim().is_empty(),
        Part::Style(_, body) => visible(body),
        Part::Fence(l, body, r) => !l.is_empty() || !r.is_empty() || visible(body),
        _ => true,
    })
}

impl<'a> Parser<'a> {
    fn charge(&mut self) -> Parsed<()> {
        self.budget = self.budget.checked_sub(1).ok_or(Error::Limit)?;
        Ok(())
    }

    // A command is one token. Unbraced arguments each consume one token,
    // so \frac12 and \int_0^1 do not absorb adjacent digits or scripts.
    fn peek(&self) -> &'a str {
        let mut chars = self.rest.chars();
        if chars.next() == Some('\\')
            && let Some(c) = chars.next()
            && c.is_ascii_alphabetic()
        {
            while chars
                .as_str()
                .starts_with(|c: char| c.is_ascii_alphabetic())
            {
                chars.next();
            }
        }
        &self.rest[..self.rest.len() - chars.as_str().len()]
    }

    fn next(&mut self) -> Parsed<&'a str> {
        let token = self.peek();
        if token.is_empty() || token == "\\" {
            return Err(Error::Syntax);
        }
        self.rest = &self.rest[token.len()..];
        Ok(token)
    }

    fn skip(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn expect(&mut self, token: &str) -> Parsed<()> {
        self.skip();
        if self.next()? != token {
            return Err(Error::Syntax);
        }
        Ok(())
    }

    fn sequence(&mut self, depth: u8, stop: &[&str]) -> Parsed<Expr> {
        let mut parts = Vec::new();
        loop {
            self.skip();
            if self.rest.is_empty() || stop.contains(&self.peek()) {
                return Ok(parts);
            }
            if matches!(self.peek(), "\\displaystyle" | "\\textstyle") {
                self.next()?;
                continue;
            }
            let atom = self.atom(depth)?;
            let part = self.scripts(atom, depth)?;
            if let Part::Text(text) = &part {
                if text.is_empty() {
                    continue;
                }
                if let Some(Part::Text(previous)) = parts.last_mut() {
                    previous.push_str(text);
                    continue;
                }
            }
            self.charge()?;
            parts.push(part);
        }
    }

    fn scripts(&mut self, base: Part, depth: u8) -> Parsed<Part> {
        self.skip();
        let mut limits = matches!(&base, Part::Text(s) | Part::Function(s) if matches!(s.as_str(), "∑"|"∏"|"∐"|"⋂"|"⋃"|"lim"|"sup"|"inf"|"max"|"min"));
        if matches!(self.peek(), "\\limits" | "\\nolimits") {
            limits = self.next()? == "\\limits";
            self.skip();
        }
        if !matches!(self.peek(), "_" | "^") {
            return Ok(base);
        }
        if matches!(&base, Part::Text(s) if s.trim().is_empty()) {
            return Err(Error::Syntax);
        }
        let (mut lower, mut upper) = (Vec::new(), Vec::new());
        while matches!(self.peek(), "_" | "^") {
            let slot = if self.next()? == "_" {
                &mut lower
            } else {
                &mut upper
            };
            if !slot.is_empty() {
                return Err(Error::Syntax);
            }
            *slot = self.argument(depth)?;
            self.skip();
        }
        Ok(Part::Scripts {
            base: Box::new(base),
            lower,
            upper,
            limits,
        })
    }

    fn argument(&mut self, depth: u8) -> Parsed<Expr> {
        self.skip();
        if self.peek() == "{" {
            self.next()?;
            self.group(depth)
        } else {
            self.charge()?;
            Ok(vec![self.atom(depth + 1)?])
        }
    }

    fn group(&mut self, depth: u8) -> Parsed<Expr> {
        let body = self.sequence(depth + 1, &["}"])?;
        self.expect("}")?;
        if body.is_empty() {
            return Err(Error::Syntax);
        }
        Ok(body)
    }

    // Text-mode contents keep spaces and literal script markers. Only
    // escaped punctuation is decoded; nested commands are never executed.
    fn literal(&mut self) -> Parsed<String> {
        self.expect("{")?;
        let mut text = String::new();
        let mut nested = 0;
        loop {
            let token = self.next()?;
            match token {
                "}" if nested == 0 => return Ok(text),
                "}" => nested -= 1,
                "{" => nested += 1,
                "\\{" | "\\}" | "\\%" | "\\#" | "\\_" | "\\&" | "\\$" | "\\ " => {
                    text.push_str(&token[1..]);
                    continue;
                }
                _ if token.starts_with('\\') => return Err(Error::Unsupported(token.to_owned())),
                _ => {}
            }
            text.push_str(token);
        }
    }

    fn delimiter(&mut self) -> Parsed<String> {
        self.skip();
        let token = self.next()?;
        let value = match token {
            "." => "",
            "<" => "⟨",
            ">" => "⟩",
            "(" | ")" | "[" | "]" | "|" => token,
            _ => match token.strip_prefix('\\').and_then(symbol) {
                Some(s @ ("{" | "}" | "|" | "‖" | "⟨" | "⟩" | "⌊" | "⌋" | "⌈" | "⌉")) => {
                    s
                }
                _ => return Err(Error::Syntax),
            },
        };
        Ok(value.to_owned())
    }

    fn table(&mut self, depth: u8) -> Parsed<Part> {
        let name = self.literal()?.trim().to_owned();
        if !matches!(
            name.as_str(),
            "matrix"
                | "pmatrix"
                | "bmatrix"
                | "Bmatrix"
                | "vmatrix"
                | "Vmatrix"
                | "cases"
                | "aligned"
                | "align"
                | "align*"
                | "split"
                | "gather"
                | "gather*"
                | "gathered"
                | "smallmatrix"
        ) {
            return Err(Error::Unsupported(name));
        }
        let mut rows = Vec::new();
        let mut row = Vec::new();
        loop {
            let cell = self.sequence(depth + 1, &["&", "\\\\", "\\end"])?;
            let end = self.next()?;
            if end == "\\end" {
                if self.literal()?.trim() != name {
                    return Err(Error::Syntax);
                }
                if row.is_empty() && cell.is_empty() {
                    break;
                }
            }
            if row.len() >= 24 || rows.len() >= 32 {
                return Err(Error::Limit);
            }
            self.cells = self.cells.checked_sub(1).ok_or(Error::Limit)?;
            row.push(cell);
            if end != "&" {
                rows.push(std::mem::take(&mut row));
            }
            if end == "\\end" {
                break;
            }
        }
        let columns = rows.iter().map(Vec::len).max().ok_or(Error::Syntax)?;
        let name = match name.as_str() {
            "align" | "align*" | "split" => "aligned".to_owned(),
            "gather" | "gather*" | "gathered" if columns != 1 => return Err(Error::Syntax),
            _ => name,
        };
        // A ragged grid also lays out the missing cells in shorter rows.
        // All tables, including nested ones, share the same cell allowance.
        let padding = rows.iter().map(|row| columns - row.len()).sum();
        self.cells = self.cells.checked_sub(padding).ok_or(Error::Limit)?;
        if !rows.iter().flatten().any(|cell| visible(cell)) {
            return Err(Error::Syntax);
        }
        Ok(Part::Table(name, rows))
    }

    fn atom(&mut self, depth: u8) -> Parsed<Part> {
        if depth > 20 {
            return Err(Error::Limit);
        }
        let token = self.next()?;
        let Some(name) = token.strip_prefix('\\') else {
            return match token {
                "{" => Ok(Part::Style("", self.group(depth)?)),
                "}" | "^" | "_" | "&" | "#" | "%" | "$" => Err(Error::Syntax),
                _ => Ok(Part::Text(token.to_owned())),
            };
        };
        if let Some(text) = symbol(name) {
            return Ok(Part::Text(text.to_owned()));
        }
        Ok(match name {
            "frac" | "tfrac" | "dfrac" => {
                Part::Fraction(self.argument(depth)?, self.argument(depth)?)
            }
            "binom" | "dbinom" | "tbinom" => {
                Part::Binomial(self.argument(depth)?, self.argument(depth)?)
            }
            "sqrt" => {
                self.skip();
                let mut index = Vec::new();
                if self.peek() == "[" {
                    self.next()?;
                    index = self.sequence(depth + 1, &["]"])?;
                    self.expect("]")?;
                    if index.is_empty() {
                        return Err(Error::Syntax);
                    }
                }
                Part::Root(index, self.argument(depth)?)
            }
            "left" => {
                let open = self.delimiter()?;
                let body = self.sequence(depth + 1, &["\\right"])?;
                self.expect("\\right")?;
                Part::Fence(open, body, self.delimiter()?)
            }
            "begin" => self.table(depth)?,
            "end" | "right" | "limits" | "nolimits" | "\\" => return Err(Error::Syntax),
            "mathbb" | "mathcal" => {
                let arg = self.argument(depth)?;
                let [Part::Text(letters)] = arg.as_slice() else {
                    return Err(Error::Unsupported(token.to_owned()));
                };
                Part::Text(
                    letters
                        .chars()
                        .map(|c| alphabet(c, name == "mathcal"))
                        .collect::<Option<String>>()
                        .ok_or_else(|| Error::Unsupported(token.to_owned()))?,
                )
            }
            "hat" | "bar" | "vec" | "dot" | "ddot" | "tilde" | "overline" | "underline" => {
                let accent = match name {
                    "hat" => "ˆ",
                    "bar" => "¯",
                    "vec" => "→",
                    "dot" => "˙",
                    "ddot" => "¨",
                    "tilde" => "˜",
                    "overline" => "‾",
                    _ => "_",
                };
                Part::Accent(accent, self.argument(depth)?)
            }
            "text" | "textrm" | "textbf" | "textsf" | "texttt" | "mbox" | "mathrm" | "mathbf"
            | "mathit" | "mathsf" | "mathtt" | "operatorname" => {
                let style = match name {
                    "textbf" | "mathbf" => "bold",
                    "mathit" => "italic",
                    "textsf" | "mathsf" => "sans",
                    "texttt" | "mathtt" => "mono",
                    _ => "roman",
                };
                let content = if name.starts_with("text") || name == "mbox" {
                    vec![Part::Literal(self.literal()?)]
                } else {
                    self.argument(depth)?
                };
                Part::Style(style, content)
            }
            "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "arcsin" | "arccos" | "arctan"
            | "sinh" | "cosh" | "tanh" | "log" | "ln" | "lg" | "exp" | "lim" | "max" | "min"
            | "sup" | "inf" | "det" | "gcd" | "mod" | "bmod" => {
                Part::Function(if name == "bmod" { "mod" } else { name }.to_owned())
            }
            _ => return Err(Error::Unsupported(token.to_owned())),
        })
    }
}
