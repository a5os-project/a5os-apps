//! Validate without building a value tree. Formatting only changes whitespace
//! outside strings, so even repeated keys and arbitrary exponents round-trip.
use serde_json::value::RawValue;

const LIMIT: usize = 32 * 1024 * 1024;
const TOO_LARGE: &str = "The formatted document would exceed 32 MiB.";

pub fn format(input: &str) -> Result<String, String> {
    let source: &RawValue = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let mut output = String::with_capacity(source.get().len().min(LIMIT));
    let mut depth = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut previous = None;

    for ch in source.get().chars() {
        if output.len() >= LIMIT {
            return Err(TOO_LARGE.into());
        }
        if quoted {
            output.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
            continue;
        }
        if matches!(ch, ' ' | '\t' | '\r' | '\n') {
            continue;
        }
        let closing = matches!(ch, '}' | ']');
        if closing {
            depth -= 1;
        }
        // Defer opening a line until we know the container isn't empty.
        let after_open = matches!(previous, Some('{' | '['));
        if (closing != after_open) || previous == Some(',') {
            let spaces = depth * 2;
            if output.len() + spaces + 2 > LIMIT {
                return Err(TOO_LARGE.into());
            }
            output.push('\n');
            output.extend(std::iter::repeat_n(' ', spaces));
        } else if previous == Some(':') {
            output.push(' ');
        }
        output.push(ch);
        previous = Some(ch);
        quoted = ch == '"';
        if matches!(ch, '{' | '[') {
            depth += 1;
        }
    }
    if input.trim_end_matches([' ', '\t']).ends_with(['\r', '\n']) {
        output.push('\n');
    }
    if output.len() > LIMIT {
        return Err(TOO_LARGE.into());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_duplicate_keys_numeric_lexemes_and_string_escapes() {
        let compact = r#"{"id":123456789012345678901234567890,"id":-0.123400E+9999,"k":"a \"b\\\",{}[] : \u00a0 🦀","empty":[{},[]]}"#;
        let expected = r#"{
  "id": 123456789012345678901234567890,
  "id": -0.123400E+9999,
  "k": "a \"b\\\",{}[] : \u00a0 🦀",
  "empty": [
    {},
    []
  ]
}"#;
        assert_eq!(format(compact).unwrap(), expected);
        assert_eq!(format(expected).unwrap(), expected);
    }

    #[test]
    fn handles_top_level_values_and_trailing_newlines() {
        for (input, expected) in [
            (
                " [ true, false ,null ] \n",
                "[\n  true,\n  false,\n  null\n]\n",
            ),
            ("\t{  }\n", "{}\n"),
            ("-0", "-0"),
            (r#" "a\\" "#, r#""a\\""#),
        ] {
            assert_eq!(format(input).unwrap(), expected);
        }
    }

    #[test]
    fn invalid_input_and_excessive_expansion_are_errors() {
        for input in [
            "",
            "{} []",
            "[1,]",
            "01",
            "1e+",
            "{1:2}",
            r#""\x""#,
            r#"{"a":1"#,
        ] {
            assert!(format(input).is_err(), "{input}");
        }
        let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
        assert_eq!(format(&deep).unwrap_err(), TOO_LARGE);
    }
}
