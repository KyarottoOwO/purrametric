use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};

/// Above this, "1.250" can't be a thousand and something Hz, because nobody hears that.
const HIGHEST_FREQ: f64 = 24_000.0;

/// The text of a file in any encoding Windows' editors have ever saved.
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        return decode_bytes(rest);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        return decode_utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        return decode_utf16(rest, u16::from_be_bytes);
    }
    match bytes {
        [_, 0, _, 0, ..] => decode_utf16(bytes, u16::from_le_bytes),
        [0, _, 0, _, ..] => decode_utf16(bytes, u16::from_be_bytes),
        _ => decode_bytes(bytes),
    }
}

fn decode_utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units = bytes.as_chunks().0.iter().map(|pair| unit(*pair));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

fn decode_bytes(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => decode_ansi(bytes),
    }
}

fn decode_ansi(bytes: &[u8]) -> String {
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    let mut wide = vec![0u16; bytes.len()];
    // SAFETY: both slices are valid for the whole call. No code page makes more units than bytes.
    let written = unsafe { MultiByteToWideChar(CP_ACP, flags, bytes, Some(&mut wide)) };
    String::from_utf16_lossy(&wide[..usize::try_from(written).unwrap_or(0)])
}

/// The number `text` starts with, and what comes after it.
pub fn leading_number(text: &str) -> Option<(f64, &str)> {
    let (number, rest) = split_number(text)?;
    Some((parse_number(number)?, rest))
}

/// Like [`leading_number`], but takes "1.250" and "1,250" for 1250, because Room EQ Wizard and
/// Equalizer APO do.
pub fn leading_freq(text: &str) -> Option<(f64, &str)> {
    let (number, rest) = split_number(text)?;
    let freq = parse_number(number)?;
    let has_three_decimals = !number.contains(['e', 'E'])
        && number
            .rsplit_once(['.', ','])
            .is_some_and(|(whole, part)| !whole.is_empty() && part.len() == 3)
        && number.matches(['.', ',']).count() == 1;
    let thousands = freq * 1000.0;
    let freq = if has_three_decimals && thousands <= HIGHEST_FREQ {
        thousands
    } else {
        freq
    };
    Some((freq, rest))
}

fn split_number(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    let mut end = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let belongs = match c {
            '0'..='9' | '.' | ',' => true,
            '-' | '+' | '\u{2212}' => at == 0 || text[..at].ends_with(['e', 'E']),
            'e' | 'E' => {
                at > 0 && (chars.peek()).is_some_and(|(_, next)| "0123456789+-".contains(*next))
            }
            _ => is_thin_space(c),
        };
        if !belongs {
            break;
        }
        end = at + c.len_utf8();
    }
    (end > 0).then(|| text.split_at(end))
}

/// The spaces some languages put between thousands.
fn is_thin_space(c: char) -> bool {
    matches!(c, '\u{A0}' | '\u{2009}' | '\u{202F}')
}

/// Reads a number written with a decimal point or a decimal comma.
fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim_end_matches(['.', ',']);
    let decimal = match (text.rfind('.'), text.rfind(',')) {
        (Some(point), Some(comma)) if comma > point => ',',
        (None, Some(_)) => ',',
        _ => '.',
    };
    let is_grouping = text.matches(decimal).count() > 1;
    let plain: String = text
        .chars()
        .filter_map(|c| match c {
            '\u{2212}' => Some('-'),
            '.' | ',' if c != decimal || is_grouping => None,
            '.' | ',' => Some('.'),
            _ => (!is_thin_space(c)).then_some(c),
        })
        .collect();
    plain.parse::<f64>().ok().filter(|value| value.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_the_way_people_write_them() {
        let number = |text| leading_number(text).map(|(value, _)| value);
        assert_eq!(number(" -6,5 dB"), Some(-6.5));
        assert_eq!(number("1e3"), Some(1000.0));
        assert_eq!(number("\u{2212}3.5"), Some(-3.5));
        assert_eq!(number("1.41, more"), Some(1.41));
        assert_eq!(number("- 3"), None);
        assert_eq!(number("dB"), None);
        assert_eq!(number("1e999"), None);
        assert_eq!(leading_number("5dB Fc"), Some((5.0, "dB Fc")));
        assert_eq!(leading_number("5 e"), Some((5.0, " e")));

        let freq = |text| leading_freq(text).map(|(value, _)| value);
        assert_eq!(freq("129.1Hz"), Some(129.1));
        assert_eq!(freq("1,250 Hz"), Some(1250.0));
        assert_eq!(freq("1,250.5 Hz"), Some(1250.5));
        assert_eq!(freq("1.250,5 Hz"), Some(1250.5));
        assert_eq!(freq("31.250 Hz"), Some(31.25));
        assert_eq!(freq("12\u{A0}500 Hz"), Some(12_500.0));
    }

    #[test]
    fn every_encoding_gives_the_same_text() {
        let text = "Preamp: -3 dB # caf\u{e9}";
        let utf16 = |unit: fn(u16) -> [u8; 2]| text.encode_utf16().flat_map(unit);
        let with_mark = |mark: &[u8], rest: Vec<u8>| [mark, &rest].concat();
        for bytes in [
            text.as_bytes().to_vec(),
            with_mark(b"\xEF\xBB\xBF", text.as_bytes().to_vec()),
            with_mark(b"\xFF\xFE", utf16(u16::to_le_bytes).collect()),
            with_mark(b"\xFE\xFF", utf16(u16::to_be_bytes).collect()),
            utf16(u16::to_le_bytes).collect(),
        ] {
            assert_eq!(decode(&bytes), text);
        }
        assert!(decode(b"Preamp: -3 dB # caf\xE9").starts_with("Preamp: -3 dB # caf"));
    }
}
