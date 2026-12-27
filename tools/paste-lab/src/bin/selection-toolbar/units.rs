//! Two useful alternatives for a complete, unambiguous measurement. Never
//! evaluate expressions or treat a bare number as a known unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label {
    value: u128,
    places: u8,
    unit: &'static str,
    rounded: bool,
}

impl Label {
    pub fn text(self) -> String {
        let mut value = format!("{:0width$}", self.value, width = self.places as usize + 1);
        if self.places > 0 {
            value.insert(value.len() - self.places as usize, '.');
        }
        let prefix = if self.rounded {
            platform_win::locale::pick("约 ", "≈ ", "約 ")
        } else {
            ""
        };
        format!("{prefix}{value} {}", self.unit)
    }
}

type Ratio = (&'static str, u128);
const BYTE: Ratio = ("B", 1);
const KB: Ratio = ("KB", 1000);
const MB: Ratio = ("MB", 1_000_000);
const GB: Ratio = ("GB", 1_000_000_000);
const KIB: Ratio = ("KiB", 1024);
const MIB: Ratio = ("MiB", 1_048_576);
const GIB: Ratio = ("GiB", 1_073_741_824);
const MS: Ratio = ("ms", 1);
const S: Ratio = ("s", 1000);
const MIN: Ratio = ("min", 60_000);
const H: Ratio = ("h", 3_600_000);
const MM: Ratio = ("mm", 1);
const CM: Ratio = ("cm", 10);
const M: Ratio = ("m", 1000);
const KM: Ratio = ("km", 1_000_000);

fn ratios(unit: &str, separated: bool) -> Option<(Ratio, Ratio, Ratio)> {
    Some(match unit {
        "B" => (BYTE, KB, KIB),
        "KB" => (KB, KIB, BYTE),
        "KiB" => (KIB, KB, BYTE),
        "MB" => (MB, MIB, BYTE),
        "MiB" => (MIB, MB, BYTE),
        "GB" => (GB, GIB, MB),
        "GiB" => (GIB, MIB, GB),
        "ms" => (MS, S, MIN),
        "s" => (S, MS, MIN),
        "min" => (MIN, S, H),
        "h" => (H, MIN, S),
        "mm" => (MM, CM, M),
        "cm" => (CM, MM, M),
        "m" if separated => (M, CM, KM),
        "km" => (KM, M, CM),
        _ => return None,
    })
}

fn converted(n: u128, denominator: u128, target: Ratio) -> Option<Label> {
    let d = denominator.checked_mul(target.1)?;
    let (mut value, mut remainder) = (n / d, n % d);
    let mut places = 0;
    // Long division avoids multiplying a large exact integer by 10^12.
    while remainder != 0 && places < 12 {
        remainder = remainder.checked_mul(10)?;
        value = value.checked_mul(10)?.checked_add(remainder / d)?;
        remainder %= d;
        places += 1;
    }
    if remainder.checked_mul(2)? >= d {
        value = value.checked_add(1)?;
    }
    // Don't label a non-zero quantity as zero after rounding.
    if value == 0 && n != 0 {
        return None;
    }
    while places > 0 && value % 10 == 0 {
        value /= 10;
        places -= 1;
    }
    Some(Label {
        value,
        places,
        rounded: remainder != 0,
        unit: target.0,
    })
}

pub fn choices(text: &str) -> Option<[Label; 2]> {
    if text.len() > 48 || !text.is_ascii() {
        return None;
    }
    let text = text.trim_matches([' ', '\t']);
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let (number, suffix) = text.split_at(end);
    let unit = suffix.trim_start_matches([' ', '\t']);
    let (source, left, right) = ratios(unit, suffix.len() != unit.len())?;
    let (whole, fraction) = match number.split_once('.') {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (number, ""),
    };
    if whole.is_empty()
        || whole.len() > 15
        || fraction.len() > 6
        || whole.len() > 1 && whole.starts_with('0')
        || !fraction.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let denominator = 10u128.pow(fraction.len() as u32);
    let numerator = format!("{whole}{fraction}")
        .parse::<u128>()
        .ok()?
        .checked_mul(source.1)?;
    Some([
        converted(numerator, denominator, left)?,
        converted(numerator, denominator, right)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_si_iec_duration_and_length_outputs_keep_their_units() {
        for (input, expected) in [
            ("5 MiB", ["5.24288 MB", "5242880 B"]),
            ("2GiB", ["2048 MiB", "2.147483648 GB"]),
            ("1.5 h", ["90 min", "5400 s"]),
            ("500.000 ms", ["0.5 s", ""]),
            ("5 m", ["500 cm", "0.005 km"]),
            ("  3.2km ", ["3200 m", "320000 cm"]),
            ("1 KB", ["0.9765625 KiB", "1000 B"]),
            ("3.04 cm", ["30.4 mm", "0.0304 m"]),
            ("0 B", ["0 KB", "0 KiB"]),
        ] {
            let results = choices(input).unwrap();
            for (value, text) in results.into_iter().zip(expected) {
                if text.is_empty() {
                    assert!(value.rounded);
                } else {
                    assert_eq!(value.text(), text);
                }
            }
        }
    }

    #[test]
    fn ambiguous_tokens_and_unbounded_input_leave_the_original_toolbar_untouched() {
        for text in [
            "5 Mb",
            "5m",
            "1,234 KB",
            "00123 B",
            "20 mb",
            "2 gB",
            "2.0.1 km",
            "12ms and 2s",
            "5 MiB\n",
            "https://t.test/2MiB",
            "x=5 MiB",
            "1 + 2 cm",
            "-1 h",
            "+2 mm",
            "NaN h",
            "1. h",
            ".5h",
            "90",
            "14:18",
            "2026-12-31",
            "1.0000000 s",
            "1.2.3 h",
            "0x42 KiB",
            "1000000000000000 cm",
            "1e3s",
            "5 MB/s",
        ] {
            assert!(choices(text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn rounding_is_explicit_and_large_exact_values_avoid_floating_point() {
        let value = choices("1 s").unwrap()[1];
        assert!(value.rounded);
        assert!(value.text().ends_with("0.016666666667 min"));
        assert!(choices("0.000001 B").unwrap()[1].value > 0);
        assert_eq!(
            choices("999999999999999 MiB").unwrap()[1].text(),
            "1048575999999998951424 B"
        );
    }
}
