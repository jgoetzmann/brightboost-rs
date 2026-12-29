//! JavaScript number semantics on `f64`.

use alloc::{format, string::String};
/// `Number.MAX_SAFE_INTEGER`.
pub const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// `Number::toString` uses an exponent when the decimal point would sit outside this range of digits.
const LAST_PLAIN_POINT: i32 = 21;
const FIRST_PLAIN_POINT: i32 = -5;

/// `Math.trunc`. Written out, like the rest here, because `core` has no such method and `std` stays out.
#[must_use]
pub const fn trunc(x: f64) -> f64 {
    /// From 2^52 up, every double is whole.
    const ALL_WHOLE: f64 = 4_503_599_627_370_496.0;
    if x.abs() < ALL_WHOLE {
        (x as i64 as f64).copysign(x)
    } else {
        x
    }
}

/// `Math.floor`.
#[must_use]
pub const fn floor(x: f64) -> f64 {
    let whole = trunc(x);
    if whole > x { whole - 1.0 } else { whole }
}

/// `Math.ceil`.
#[must_use]
pub const fn ceil(x: f64) -> f64 {
    -floor(-x)
}

/// `Number.isInteger`.
#[must_use]
pub const fn is_integer(x: f64) -> bool {
    x.is_finite() && trunc(x) == x
}

/// `Number.isSafeInteger`.
#[must_use]
pub fn is_safe_integer(x: f64) -> bool {
    is_integer(x) && x.abs() <= MAX_SAFE_INTEGER
}

/// `Math.round`: halves go up, towards +∞, and a negative that rounds to zero is `-0`.
#[must_use]
pub fn round(x: f64) -> f64 {
    let floor = floor(x);
    // `x - floor` cannot round across one half, so this needs no `x + 0.5` (which can).
    let rounded = if x - floor >= 0.5 { floor + 1.0 } else { floor };
    if rounded == 0.0 {
        rounded.copysign(x)
    } else {
        rounded
    }
}

/// `x >>> 0`: truncate, then wrap modulo 2^32.
#[must_use]
pub fn to_uint32(x: f64) -> u32 {
    const TWO_32: f64 = 4_294_967_296.0;
    if !x.is_finite() {
        return 0;
    }
    let rest = trunc(x) % TWO_32;
    if rest < 0.0 {
        (rest + TWO_32) as u32
    } else {
        rest as u32
    }
}

/// `Object.is`: tells `0` from `-0` and calls `NaN` equal to itself.
#[must_use]
pub fn object_is(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

/// Appends a decimal integer. Every number the engine itself makes is one.
pub fn write_int(out: &mut String, n: i64) {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    let mut rest = n.unsigned_abs();
    loop {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    if n < 0 {
        out.push('-');
    }
    out.push_str(core::str::from_utf8(&digits[at..]).unwrap_or_default());
}

/// The fewest digits that read back as `x`, nearest to it, and the exponent of the first.
///
/// Rust and JavaScript agree on all of that except when two answers are equally near: Rust takes the upper one,
/// JavaScript the one that ends in an even digit.
fn shortest_digits(x: f64) -> (String, i32) {
    /// No double has more significant digits than this, so an expansion this long is exact.
    const EVERY_DIGIT: usize = 767;
    let split = |scientific: String| {
        let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
        let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
        (digits, exponent.parse().unwrap_or(0))
    };
    let (mut digits, exponent) = split(format!("{x:e}"));
    if let Some(last @ (b'1' | b'3' | b'5' | b'7' | b'9')) = digits.bytes().last() {
        let lower = char::from(last - 1);
        digits.pop();
        // Halfway means the exact value is the lower answer followed by 5 and nothing more.
        let (next, _) = split(format!("{x:.*e}", digits.len() + 1));
        let halfway = || {
            let (exact, _) = split(format!("{x:.EVERY_DIGIT$e}"));
            exact.trim_end_matches('0') == next
        };
        let tie = next.ends_with('5') && next[digits.len()..].starts_with(lower) && halfway();
        digits.push(if tie { lower } else { char::from(last) });
    }
    (digits, exponent)
}

/// Appends `String(x)`: `1`, not `1.0`; `0` for `-0`; `1e+21` and `1e-7` outside the plain range.
pub fn write_number(out: &mut String, x: f64) {
    if is_safe_integer(x) {
        return write_int(out, x as i64);
    }
    if x.is_nan() {
        return out.push_str("NaN");
    }
    if x < 0.0 {
        out.push('-');
    }
    if x.is_infinite() {
        return out.push_str("Infinity");
    }
    let (digits, exponent) = shortest_digits(x.abs());
    // The specification's `n`: the value is `0.digits × 10^point`.
    let point = exponent + 1;
    let count = digits.len() as i32;
    if !(FIRST_PLAIN_POINT..=LAST_PLAIN_POINT).contains(&point) {
        out.push_str(&digits[..1]);
        if count > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if exponent < 0 { '-' } else { '+' });
        write_int(out, i64::from(exponent.abs()));
    } else if point <= 0 {
        out.push_str("0.");
        out.extend((point..0).map(|_| '0'));
        out.push_str(&digits);
    } else if count <= point {
        out.push_str(&digits);
        out.extend((count..point).map(|_| '0'));
    } else {
        let (whole, fraction) = digits.split_at(point as usize);
        out.push_str(whole);
        out.push('.');
        out.push_str(fraction);
    }
}

/// `String(x)`.
#[must_use]
pub fn to_js_string(x: f64) -> String {
    let mut out = String::new();
    write_number(&mut out, x);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(
        clippy::excessive_precision,
        reason = "the digits past the tie are the test"
    )]
    fn prints_as_javascript_does() {
        for (x, text) in [
            (1.0, "1"),
            (-0.0, "0"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (123_456_789_012_345_680_000.0, "123456789012345680000"),
            (1e-6, "0.000001"),
            (1.5e-7, "1.5e-7"),
            (-2.5, "-2.5"),
            (5e-324, "5e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
            // Two answers equally near. Rust alone would print …063 and …7.3.
            (20_411_038_538_441.062_5, "20411038538441.062"),
            (2_251_799_813_685_247.25, "2251799813685247.2"),
            (2_251_799_813_685_247.75, "2251799813685247.8"),
        ] {
            assert_eq!(to_js_string(x), text);
        }
    }

    #[test]
    fn rounds_halves_up_not_away_from_zero() {
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(0.499_999_999_999_999_94), 0.0);
        assert!(object_is(round(-0.2), -0.0));
        assert_eq!(round(4_503_599_627_370_495.5), 4_503_599_627_370_496.0);
        assert!(round(f64::NAN).is_nan());
    }

    #[test]
    fn wraps_like_an_unsigned_shift() {
        assert_eq!(to_uint32(-1.0), u32::MAX);
        assert_eq!(to_uint32(4_294_967_296.0 + 7.9), 7);
        assert_eq!(to_uint32(f64::INFINITY), 0);
    }
}
