use num_bigint::{BigInt, BigUint, Sign};
use num_rational::BigRational as Number;
use std::sync::LazyLock;

pub const MAX_INPUT: usize = 256;
const MAX_DEPTH: u8 = 24;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub value: String,
    pub rounded: bool,
}

pub fn evaluate(input: &str) -> Result<Answer> {
    if input.chars().take(MAX_INPUT + 1).count() > MAX_INPUT {
        return Err("Expression too long");
    }
    let mut parser = Parser(input);
    let value = parser.sum(0)?;
    match parser.peek() {
        None => decimal(value),
        Some(')') => Err("Unexpected closing parenthesis"),
        Some('(' | '0'..='9') => Err("Missing operator"),
        _ => Err("Unexpected character"),
    }
}

// One forward pass. Only parentheses recurse. There are no powers or
// references, so even the exact numerator and denominator grow with input.
struct Parser<'a>(&'a str);

impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        self.0 = self.0.trim_start();
        self.0.chars().next()
    }

    fn take(&mut self, choices: &str) -> Option<char> {
        let c = self.peek().filter(|&c| choices.contains(c))?;
        self.0 = &self.0[c.len_utf8()..];
        Some(c)
    }

    fn sum(&mut self, depth: u8) -> Result<Number> {
        let (mut value, _) = self.product(depth)?;
        while let Some(op) = self.take("+-−") {
            let (mut term, percent) = self.product(depth)?;
            if op != '+' {
                term = -term;
            }
            // A standalone percentage after + or − refers to the subtotal.
            if percent {
                // Combine a/b × (1 + c/d) before reducing the fraction.
                let (a, b) = value.into_raw();
                let (c, d) = term.into_raw();
                value = Number::new(a * (c + &d), b * d);
            } else {
                value += term;
            }
        }
        Ok(value)
    }

    fn product(&mut self, depth: u8) -> Result<(Number, bool)> {
        let (mut value, mut percent) = self.factor(depth)?;
        while let Some(op) = self.take("*/×÷") {
            let (factor, _) = self.factor(depth)?;
            if matches!(op, '/' | '÷') {
                if factor.numer().sign() == Sign::NoSign {
                    return Err("Cannot divide by zero");
                }
                value /= factor;
            } else {
                value *= factor;
            }
            percent = false;
        }
        Ok((value, percent))
    }

    fn factor(&mut self, depth: u8) -> Result<(Number, bool)> {
        let sign = self.take("+-−");
        let mut value = if self.take("(").is_some() {
            if depth >= MAX_DEPTH {
                return Err("Too many parentheses");
            }
            let group = self.sum(depth + 1)?;
            self.take(")").ok_or("Missing closing parenthesis")?;
            group
        } else {
            self.number()?
        };
        if matches!(sign, Some('-' | '−')) {
            value = -value;
        }
        let percent = self.take("%").is_some();
        if percent {
            value /= BigInt::from(100);
        }
        Ok((value, percent))
    }

    fn number(&mut self) -> Result<Number> {
        let end = self
            .0
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(self.0.len());
        let (literal, rest) = self.0.split_at(end);
        self.0 = rest;
        let (whole, fraction) = literal.split_once('.').unwrap_or((literal, ""));
        if fraction.contains('.') {
            return Err("Extra decimal point");
        }
        if fraction.is_empty() {
            return whole
                .parse()
                .map(Number::from_integer)
                .map_err(|_| "Enter a number");
        }
        let digits = format!("{whole}{fraction}")
            .parse()
            .map_err(|_| "Enter a number")?;
        Ok(Number::new(
            digits,
            BigInt::from(10).pow(fraction.len() as u32),
        ))
    }
}

// Use 16 fractional digits, extending the scale past leading zeros so
// a small nonzero fraction never silently becomes zero.
fn decimal(value: Number) -> Result<Answer> {
    if value.is_integer() {
        return checked_answer(value.numer().to_string(), false);
    }
    let mut places = 16
        + value
            .denom()
            .to_string()
            .len()
            .saturating_sub(value.numer().magnitude().to_string().len());
    // The fraction is reduced, so it terminates at a given scale exactly
    // when the denominator divides that scale. Avoid reducing another ratio.
    static FULL_SCALE: LazyLock<BigUint> =
        LazyLock::new(|| BigUint::from(10u8).pow(MAX_INPUT as u32));
    let denom = value.denom().magnitude();
    let scale = BigUint::from(10u8).pow(places as u32);
    let mut rounded = &scale % denom != BigUint::ZERO;
    let scale = if rounded && &*FULL_SCALE % denom == BigUint::ZERO {
        places = MAX_INPUT;
        rounded = false;
        &*FULL_SCALE
    } else {
        &scale
    };
    // Round the magnitude to nearest, breaking ties away from zero.
    let digits = (value.numer().magnitude() * scale + (denom >> 1usize)) / denom;
    let mut text = format!("{:0>width$}", digits.to_string(), width = places + 1);
    text.insert(text.len() - places, '.');
    text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
    if value.numer().sign() == Sign::Minus {
        text.insert(0, '-');
    }
    checked_answer(text, rounded)
}

fn checked_answer(text: String, rounded: bool) -> Result<Answer> {
    if text.len() > MAX_INPUT {
        return Err("Result too long");
    }
    Ok(Answer {
        value: text,
        rounded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(input: &str, expected: &str) {
        let answer = evaluate(input).unwrap();
        assert_eq!(answer.value, expected, "{input}");
        assert!(!answer.rounded);
    }

    #[test]
    fn decimal_arithmetic() {
        exact("0.1+0.2", "0.3");
        exact("19.99 × 3 + .03", "60");
        exact("1.00000000000000001", "1.00000000000000001");
        exact("0.300 ÷ 0.1", "3");
        exact("-.50 + 0.5", "0");
        exact("1/3 * 3", "1");
        exact("9007199254740993+2", "9007199254740995");
    }

    #[test]
    fn precedence_and_signs() {
        exact("-2+3*4", "10");
        exact("−(2+3) × -4", "20");
        exact(" 2 - -3 ", "5");
        exact("4 / 2 / 4", "0.5");
        exact("10 - 2 + 3", "11");
        exact("2. / (-.25)", "-8");
    }

    #[test]
    fn percentages() {
        exact("15%", "0.15");
        exact("250×12%", "30");
        exact("240−15%", "204");
        exact("200+10%+10%", "242");
        exact("200-100%+30%", "0");
        exact("240-12.5%+25%", "262.5");
        exact("10 / 25%", "40");
        exact("100+2*5%", "100.1");
        exact("80+(2+3)%", "84");
    }

    #[test]
    fn estimates_are_marked() {
        let answer = evaluate("-2/3").unwrap();
        assert!(answer.rounded);
        assert_eq!(answer.value, "-0.6666666666666667");
        let third = evaluate("1/3").unwrap();
        assert!(third.rounded);
        assert_eq!(third.value, "0.3333333333333333");
        exact("-1.00000000000000005", "-1.00000000000000005");
        let tiny = evaluate("1 / 300000000000000000000").unwrap();
        assert!(tiny.rounded);
        assert_ne!(tiny.value, "0");
    }

    #[test]
    fn rejects_invalid_and_unsupported_input() {
        for input in [
            "", " ", ".", "1.2.3", "1 2", "1+", "(()", "1+2)", "2(3)", "10%%", "1e9", "2^3", "🙂",
            "1/0", "1/(2-2)", "1/0%",
        ] {
            assert!(evaluate(input).is_err(), "{input}");
        }
    }

    #[test]
    fn size_and_depth_limits() {
        let nested = |n| format!("{}1{}", "(".repeat(n), ")".repeat(n));
        exact(&nested(MAX_DEPTH as usize), "1");
        assert_eq!(
            evaluate(&nested(MAX_DEPTH as usize + 1)),
            Err("Too many parentheses")
        );
        let full = "9".repeat(MAX_INPUT);
        exact(&full, &full);
        assert_eq!(evaluate(&format!("{full}0")), Err("Expression too long"));
        exact(&format!("{}1", "1+".repeat(127)), "128");
        assert_eq!(
            evaluate(&format!("0.{}1%", "0".repeat(252))),
            Err("Result too long")
        );
    }
}
