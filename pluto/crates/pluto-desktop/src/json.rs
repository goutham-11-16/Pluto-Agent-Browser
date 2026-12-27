//! Minimal, strict JSON value extractor for Pluto's loopback control API.
//! Keeps binary footprint microscopic (zero serde/serde_json dependency overhead).

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum JsonVal {
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
}

impl JsonVal {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        self.as_f64().and_then(|n| if n >= 0.0 { Some(n as u64) } else { None })
    }
}

/// Parse a flat JSON object (`{"k":"v","n":123,"b":true}`).
pub fn parse_object(input: &str) -> BTreeMap<String, JsonVal> {
    let mut map = BTreeMap::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    skip_ws(bytes, &mut i);
    if i >= bytes.len() || bytes[i] != b'{' {
        return map;
    }
    i += 1;
    loop {
        skip_ws(bytes, &mut i);
        if i >= bytes.len() || bytes[i] == b'}' {
            break;
        }
        let Some(key) = read_string(bytes, &mut i) else { break };
        skip_ws(bytes, &mut i);
        if i >= bytes.len() || bytes[i] != b':' {
            break;
        }
        i += 1;
        skip_ws(bytes, &mut i);
        let val = if i >= bytes.len() {
            break;
        } else if bytes[i] == b'"' {
            JsonVal::Str(read_string(bytes, &mut i).unwrap_or_default())
        } else if bytes[i..].starts_with(b"true") {
            i += 4;
            JsonVal::Bool(true)
        } else if bytes[i..].starts_with(b"false") {
            i += 5;
            JsonVal::Bool(false)
        } else if bytes[i..].starts_with(b"null") {
            i += 4;
            JsonVal::Null
        } else {
            let start = i;
            while i < bytes.len() && !matches!(bytes[i], b',' | b'}' | b' ' | b'\n' | b'\r' | b'\t') {
                i += 1;
            }
            let raw = std::str::from_utf8(&bytes[start..i]).unwrap_or("0");
            JsonVal::Num(raw.parse::<f64>().unwrap_or(0.0))
        };
        map.insert(key, val);
        skip_ws(bytes, &mut i);
        if i < bytes.len() && bytes[i] == b',' {
            i += 1;
        }
    }
    map
}

fn skip_ws(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && matches!(bytes[*i], b' ' | b'\n' | b'\r' | b'\t') {
        *i += 1;
    }
}

fn read_string(bytes: &[u8], i: &mut usize) -> Option<String> {
    if *i >= bytes.len() || bytes[*i] != b'"' {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    while *i < bytes.len() {
        let b = bytes[*i];
        *i += 1;
        if b == b'"' {
            return Some(out);
        }
        if b == b'\\' && *i < bytes.len() {
            let esc = bytes[*i];
            *i += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' if *i + 4 <= bytes.len() => {
                    if let Ok(hex) = std::str::from_utf8(&bytes[*i..*i + 4])
                        && let Ok(cp) = u32::from_str_radix(hex, 16)
                        && let Some(ch) = char::from_u32(cp)
                    {
                        out.push(ch);
                    }
                    *i += 4;
                }
                other => out.push(other as char),
            }
        } else {
            let start = *i - 1;
            if b < 0x80 {
                out.push(b as char);
            } else {
                // Decode multi-byte UTF-8 sequence cleanly.
                let width = if b & 0xE0 == 0xC0 {
                    2
                } else if b & 0xF0 == 0xE0 {
                    3
                } else {
                    4
                };
                let end = (start + width).min(bytes.len());
                if let Ok(s) = std::str::from_utf8(&bytes[start..end]) {
                    out.push_str(s);
                }
                *i = end;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flat_json_objects_with_escapes() {
        let m = parse_object(r#"{"title":"Pluto","rule":"||ads.com^\n","httpsOnly":true,"id":7}"#);
        assert_eq!(m.get("title").and_then(JsonVal::as_str), Some("Pluto"));
        assert_eq!(m.get("rule").and_then(JsonVal::as_str), Some("||ads.com^\n"));
        assert_eq!(m.get("httpsOnly").and_then(JsonVal::as_bool), Some(true));
        assert_eq!(m.get("id").and_then(JsonVal::as_u64), Some(7));
    }
}
