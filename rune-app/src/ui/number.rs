//! Numeric field descriptions, formatting, scrubbing, and arithmetic expression parsing (`"1920/2"`, `"50%"`).

/// Description of a numeric control: range, step, unit, and slider response curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Num {
    pub value: f32,
    pub min: f32,
    pub max: f32,
    /// One wheel step.
    pub step: f32,
    pub decimals: u8,
    pub unit: &'static str,
    /// Slider exponent (`1.0` = linear; `> 1.0` gives finer control near `min`).
    pub curve: f32,
    /// Signed values fill from zero and show a leading `+` when positive.
    pub signed: bool,
}

impl Num {
    pub const fn new(value: f32, min: f32, max: f32, unit: &'static str) -> Self {
        Self { value, min, max, step: 1.0, decimals: 0, unit, curve: 1.0, signed: min < 0.0 && max > 0.0 }
    }

    pub const fn percent(value: f32) -> Self {
        Self::new(value, 0.0, 100.0, "%")
    }

    pub const fn degrees(value: f32) -> Self {
        Self::new(value, -3600.0, 3600.0, "°").step(1.0, 1)
    }

    pub const fn step(mut self, step: f32, decimals: u8) -> Self {
        self.step = step;
        self.decimals = decimals;
        self
    }

    pub const fn curve(mut self, curve: f32) -> Self {
        self.curve = curve;
        self
    }

    /// Plain numeric text without unit, for editing.
    pub fn plain(&self) -> String {
        let s = format!("{:.*}", self.decimals as usize, self.value);
        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
        if s == "-0" { "0".into() } else { s }
    }

    pub fn label(&self) -> String {
        let plain = self.plain();
        let digits = plain.trim_start_matches('-');
        let sign = if plain.starts_with('-') {
            "−"
        } else if self.signed && digits != "0" {
            "+"
        } else {
            ""
        };
        let space = if self.unit.is_empty() || matches!(self.unit, "%" | "°") { "" } else { " " };
        format!("{sign}{digits}{space}{}", self.unit)
    }

    /// Rounds to `decimals` and clamps to `[min, max]`.
    pub fn clean(&self, v: f32) -> f32 {
        if !v.is_finite() {
            return self.value;
        }
        let k = 10f32.powi(self.decimals as i32);
        ((v * k).round() / k).clamp(self.min, self.max)
    }

    /// Normalized slider position in `0.0..=1.0`.
    pub fn position(&self) -> f32 {
        self.position_of(self.value)
    }

    pub fn position_of(&self, v: f32) -> f32 {
        if self.max <= self.min {
            return 0.0;
        }
        ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0).powf(1.0 / self.curve)
    }

    pub fn at(&self, position: f32) -> f32 {
        self.clean(self.min + (self.max - self.min) * position.clamp(0.0, 1.0).powf(self.curve))
    }

    pub fn nudged(&self, steps: f32) -> f32 {
        if self.curve != 1.0 {
            let v = self.at(self.position() + steps * 0.02);
            if v != self.value {
                return v;
            }
        }
        self.clean(self.value + steps * self.step)
    }

    /// Value after dragging `px` logical pixels horizontally in a scrubbable number field.
    pub fn scrubbed(&self, px: f32) -> f32 {
        if self.curve != 1.0 {
            self.at(self.position() + px / 300.0)
        } else {
            self.clean(self.value + (px * 0.5).round() * self.step)
        }
    }
}

/// Evaluates a numeric literal or arithmetic expression (`+ - * / ( )`), ignoring trailing units.
pub fn parse(text: &str) -> Option<f32> {
    let text: String = text.replace(',', ".").replace('−', "-").replace('×', "*").replace('÷', "/");
    let mut p = Parser { c: text.chars().collect(), i: 0, depth: 0 };
    let v = p.sum()?;
    p.space();
    (p.i == p.c.len() && v.is_finite()).then_some(v as f32)
}

struct Parser {
    c: Vec<char>,
    i: usize,
    depth: u8,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }

    fn eat(&mut self, want: char) -> bool {
        self.space();
        let hit = self.peek() == Some(want);
        self.i += hit as usize;
        hit
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat('+') {
                v += self.product()?;
            } else if self.eat('-') {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.value()?;
        loop {
            if self.eat('*') {
                v *= self.value()?;
            } else if self.eat('/') {
                v /= self.value()?;
            } else {
                return Some(v);
            }
        }
    }

    fn value(&mut self) -> Option<f64> {
        if self.depth > 32 {
            return None;
        }
        if self.eat('-') {
            self.depth += 1;
            let v = self.value().map(|v| -v);
            self.depth -= 1;
            return v;
        }
        if self.eat('+') {
            self.depth += 1;
            let v = self.value();
            self.depth -= 1;
            return v;
        }
        if self.eat('(') {
            self.depth += 1;
            let v = self.sum()?;
            self.depth -= 1;
            if !self.eat(')') {
                return None;
            }
            self.unit();
            return Some(v);
        }
        self.space();
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.i += 1;
        }
        let v: f64 = self.c[start..self.i].iter().collect::<String>().parse().ok()?;
        self.unit();
        Some(v)
    }

    fn unit(&mut self) {
        self.space();
        while self.peek().is_some_and(|c| c.is_alphabetic() || c == '%' || c == '°') {
            self.i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arithmetic_and_formats_labels() {
        assert_eq!(parse("1920/2"), Some(960.0));
        assert_eq!(parse("50%"), Some(50.0));
        assert_eq!(parse("-(2+3)*4"), Some(-20.0));
        assert_eq!(Num::percent(75.0).label(), "75%");
        assert_eq!(Num::new(-15.0, -100.0, 100.0, "").label(), "−15");
    }
}
