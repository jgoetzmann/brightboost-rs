//! `new Date(value)`, as V8 reads it: ISO 8601 first, then whatever people
//! write. The server's own time zone is UTC, on Node as here.
//!
//! Teachers' browsers send `2026-12-24`. The rest is here because Node took it.

use crate::js::{Js, lossy, to_string};

const MS_PER_SECOND: i64 = 1000;
const MS_PER_MINUTE: i64 = 60 * MS_PER_SECOND;
const MS_PER_HOUR: i64 = 60 * MS_PER_MINUTE;
const MS_PER_DAY: i64 = 24 * MS_PER_HOUR;
/// A `Date` reaches 100 million days either way.
const MOST_MS: i64 = 100_000_000 * MS_PER_DAY;
/// The last year with a day that a `Date` reaches.
const MOST_YEAR: i64 = 275_760;
/// V8 counts the seconds from UTC in 31 bits.
const MOST_ZONE_MS: i64 = i32::MAX as i64 * MS_PER_SECOND;
/// V8 reads this many digits of a number and skips the rest.
const DIGITS_READ: usize = 9;

/// Milliseconds since 1970; `None` for an invalid date.
pub fn date_ms(value: &Js) -> Option<i64> {
    let ms = match value {
        Js::Null => 0,
        Js::Bool(b) => i64::from(*b),
        #[expect(
            clippy::cast_possible_truncation,
            reason = "cut towards zero, and bounded below"
        )]
        Js::Num(n) if n.is_finite() => n.trunc() as i64,
        Js::Num(_) => return None,
        other => parse(&to_string(other)?)?,
    };
    (-MOST_MS..=MOST_MS).contains(&ms).then_some(ms)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    End,
    Number {
        value: i64,
        length: usize,
    },
    Symbol(char),
    Space,
    Month(i64),
    /// Hours to add for `am` or `pm`.
    Half(i64),
    /// Hours from UTC, and whether it was written `Z`.
    Zone(i64, bool),
    /// `T`.
    Time,
    Word,
    Other,
}

impl Token {
    /// A number of just so many digits, within bounds.
    fn fixed(self, digits: usize, from: i64, to: i64) -> Option<i64> {
        match self {
            Self::Number { value, length } if length == digits => {
                (from..=to).contains(&value).then_some(value)
            }
            _ => None,
        }
    }

    fn sign(self) -> Option<i64> {
        match self {
            Self::Symbol('+') => Some(1),
            Self::Symbol('-') => Some(-1),
            _ => None,
        }
    }
}

struct Scanner<'a> {
    rest: std::iter::Peekable<std::str::Chars<'a>>,
    next: Token,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str) -> Self {
        let mut scanner = Self {
            rest: text.chars().peekable(),
            next: Token::End,
        };
        scanner.next = scanner.scan();
        scanner
    }

    fn take(&mut self) -> Token {
        let next = self.scan();
        std::mem::replace(&mut self.next, next)
    }

    fn skip(&mut self, symbol: char) -> bool {
        let found = self.next == Token::Symbol(symbol);
        if found {
            self.take();
        }
        found
    }

    fn scan(&mut self) -> Token {
        let Some(&first) = self.rest.peek() else {
            return Token::End;
        };
        if first.is_ascii_digit() {
            return self.number();
        }
        if crate::js::is_js_space(first) {
            while self.rest.next_if(|c| crate::js::is_js_space(*c)).is_some() {}
            return Token::Space;
        }
        if first >= 'A' {
            return self.word();
        }
        self.rest.next();
        match first {
            ':' | '-' | '+' | '.' | ')' => Token::Symbol(first),
            '(' => {
                let mut open = 1;
                while open > 0 {
                    match self.rest.next() {
                        Some('(') => open += 1,
                        Some(')') => open -= 1,
                        Some(_) => {}
                        None => break,
                    }
                }
                Token::Other
            }
            _ => Token::Other,
        }
    }

    fn number(&mut self) -> Token {
        let (mut value, mut length, mut read) = (0, 0, 0);
        while let Some(digit) = self.rest.next_if(char::is_ascii_digit) {
            length += 1;
            if (read > 0 || digit != '0') && read < DIGITS_READ {
                value = value * 10 + i64::from(u32::from(digit) - u32::from('0'));
                read += 1;
            }
        }
        Token::Number { value, length }
    }

    fn word(&mut self) -> Token {
        const MONTHS: [&str; 12] = [
            "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
        ];
        let mut word = String::new();
        while let Some(c) = self
            .rest
            .next_if(|c| *c >= 'A' && !crate::js::is_js_space(*c))
        {
            word.push(c.to_ascii_lowercase());
        }
        let start: String = word.chars().take(3).collect();
        if let Some(month) = (1..).zip(MONTHS).find(|(_, name)| *name == start) {
            return Token::Month(month.0);
        }
        match word.as_str() {
            "am" => Token::Half(0),
            "pm" => Token::Half(12),
            "ut" | "utc" | "z" | "gmt" => Token::Zone(0, word == "z"),
            "edt" => Token::Zone(-4, false),
            "cdt" | "est" => Token::Zone(-5, false),
            "cst" | "mdt" => Token::Zone(-6, false),
            "mst" | "pdt" => Token::Zone(-7, false),
            "pst" => Token::Zone(-8, false),
            "t" => Token::Time,
            _ => Token::Word,
        }
    }
}

/// The first three digits of a fraction.
fn milliseconds(value: i64, length: usize) -> i64 {
    let digits = u32::try_from(length.min(DIGITS_READ)).unwrap_or(0);
    match digits {
        0..3 => value * 10_i64.pow(3 - digits),
        _ => value / 10_i64.pow(digits - 3),
    }
}

#[derive(Default)]
struct Parsed {
    days: Vec<i64>,
    month: Option<i64>,
    iso: bool,
    times: Vec<i64>,
    half: Option<i64>,
    sign: Option<i64>,
    zone_hour: Option<i64>,
    zone_minute: Option<i64>,
}

const DATE_PARTS: usize = 3;
const TIME_PARTS: usize = 4;

impl Parsed {
    fn add_time(&mut self, part: i64) -> Option<()> {
        (self.times.len() < TIME_PARTS).then(|| self.times.push(part))
    }

    /// The last part; one too many is ignored.
    fn end_time(&mut self, part: i64) {
        self.times.push(part);
        self.times.resize(TIME_PARTS, 0);
    }

    /// Whether a number can be the next part of a time that has begun.
    fn expects(&self, part: i64) -> bool {
        match self.times.len() {
            1 | 2 => (0..=59).contains(&part),
            3 => (0..=999).contains(&part),
            _ => false,
        }
    }

    fn set_zone(&mut self, hours: i64) {
        self.sign = Some(if hours < 0 { -1 } else { 1 });
        self.zone_hour = Some(hours.abs());
        self.zone_minute = Some(0);
    }

    fn date(&mut self) -> Option<(i64, i64, i64)> {
        if self.days.is_empty() {
            return None;
        }
        self.days.resize(DATE_PARTS, 1);
        let [a, b, c] = self.days[..] else {
            return None;
        };
        let is_day = |n: i64| (1..=31).contains(&n);
        let (mut year, month, day) = match self.month {
            None if self.iso || !is_day(a) => (a, b, c),
            None => (c, a, b),
            Some(month) if !is_day(a) => (a, month, b),
            Some(month) => (b, month, a),
        };
        if !self.iso {
            year += match year {
                0..=49 => 2000,
                50..=99 => 1900,
                _ => 0,
            };
        }
        let fits = year.abs() <= MOST_YEAR && (1..=12).contains(&month) && is_day(day);
        fits.then_some((year, month, day))
    }

    fn ms(mut self) -> Option<i64> {
        let (year, month, day) = self.date()?;
        self.times.resize(TIME_PARTS, 0);
        let [mut hour, minute, second, ms] = self.times[..] else {
            return None;
        };
        if let Some(half) = self.half {
            if !(0..=12).contains(&hour) {
                return None;
            }
            hour = hour % 12 + half;
        }
        let fits = (0..=23).contains(&hour)
            && (0..=59).contains(&minute)
            && (0..=59).contains(&second)
            && (0..=999).contains(&ms);
        if !fits && (hour, minute, second, ms) != (24, 0, 0, 0) {
            return None;
        }
        let zone = match self.sign {
            None => 0,
            Some(sign) => {
                let hours = self.zone_hour.unwrap_or(0) * MS_PER_HOUR;
                let zone = hours + self.zone_minute.unwrap_or(0) * MS_PER_MINUTE;
                (zone <= MOST_ZONE_MS).then_some(sign * zone)?
            }
        };
        Some(
            days_from_civil(year, month, day) * MS_PER_DAY
                + hour * MS_PER_HOUR
                + minute * MS_PER_MINUTE
                + second * MS_PER_SECOND
                + ms
                - zone,
        )
    }
}

/// Days since 1970 of a date in the Gregorian calendar, whatever the day of the
/// month: 30 February is 1 or 2 March.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn parse(text: &str) -> Option<i64> {
    // V8 takes a zero for the end of the text, but not half a character.
    let text = lossy(text);
    let mut scanner = Scanner::new(text.split('\0').next().unwrap_or_default());
    let mut parsed = Parsed::default();
    let first = iso(&mut scanner, &mut parsed)?;
    if first != Token::End {
        legacy(first, &mut scanner, &mut parsed)?;
    }
    parsed.ms()
}

/// Reads an ISO date and time. Gives the token the other reader goes on from,
/// or `None` if the text can be no date at all.
fn iso(scanner: &mut Scanner, parsed: &mut Parsed) -> Option<Token> {
    if let Some(sign) = scanner.next.sign() {
        let token = scanner.take();
        let Some(year) = scanner.next.fixed(6, 0, i64::MAX) else {
            return Some(token);
        };
        scanner.take();
        if sign < 0 && year == 0 {
            return Some(token);
        }
        parsed.days.push(sign * year);
    } else if let Some(year) = scanner.next.fixed(4, 0, i64::MAX) {
        scanner.take();
        parsed.days.push(year);
    } else {
        return Some(scanner.take());
    }
    for most in [12, 31] {
        if !scanner.skip('-') {
            break;
        }
        let part = scanner.next.fixed(2, 1, most);
        let token = scanner.take();
        match part {
            Some(part) => parsed.days.push(part),
            None => return Some(token),
        }
    }
    if scanner.next == Token::Time {
        scanner.take();
        iso_time(scanner, parsed)?;
    } else if scanner.next != Token::End {
        return Some(scanner.take());
    }
    parsed.iso = true;
    Some(Token::End)
}

fn iso_time(scanner: &mut Scanner, parsed: &mut Parsed) -> Option<()> {
    let two = |scanner: &mut Scanner, most: i64| {
        let part = scanner.next.fixed(2, 0, most)?;
        scanner.take();
        Some(part)
    };
    let hour = two(scanner, 24)?;
    // 24:00 ends a day, and nothing comes after it.
    let most = if hour == 24 { 0 } else { 59 };
    parsed.times.push(hour);
    scanner.skip(':').then_some(())?;
    parsed.times.push(two(scanner, most)?);
    if scanner.skip(':') {
        parsed.times.push(two(scanner, most)?);
        if scanner.skip('.') {
            let Token::Number { value, length } = scanner.take() else {
                return None;
            };
            if hour == 24 && value > 0 {
                return None;
            }
            parsed.times.push(milliseconds(value, length));
        }
    }
    if let Token::Zone(_, true) = scanner.next {
        scanner.take();
        parsed.set_zone(0);
    } else if let Some(sign) = scanner.next.sign() {
        scanner.take();
        parsed.sign = Some(sign);
        let (hour, minute) = match scanner.next.fixed(4, 0, 2359) {
            Some(both) => {
                scanner.take();
                (both / 100, both % 100)
            }
            None => {
                let hour = two(scanner, 23)?;
                scanner.skip(':').then_some(())?;
                (hour, two(scanner, 59)?)
            }
        };
        (minute <= 59).then_some(())?;
        parsed.zone_hour = Some(hour);
        parsed.zone_minute = Some(minute);
    }
    (scanner.next == Token::End).then_some(())
}

fn legacy(first: Token, scanner: &mut Scanner, parsed: &mut Parsed) -> Option<()> {
    let mut has_number = !parsed.days.is_empty();
    let mut token = first;
    while token != Token::End {
        match token {
            Token::Number { value, .. } => {
                has_number = true;
                legacy_number(value, scanner, parsed)?;
            }
            Token::Half(hours) if !parsed.times.is_empty() => parsed.half = Some(hours),
            Token::Month(month) => {
                parsed.month = Some(month);
                scanner.skip('-');
            }
            Token::Zone(hours, _) if has_number => parsed.set_zone(hours),
            // Words before the first number are passed over, such as the weekday.
            Token::Half(_) | Token::Zone(..) | Token::Time | Token::Word => {
                if has_number || matches!(scanner.next, Token::Number { .. }) {
                    return None;
                }
            }
            Token::Symbol('+' | '-')
                if !parsed.times.is_empty()
                    || (parsed.zone_hour, parsed.zone_minute) == (Some(0), Some(0)) =>
            {
                parsed.sign = token.sign();
                has_number = true;
                let (value, length) = match scanner.next {
                    Token::Number { value, length } => {
                        scanner.take();
                        (value, length)
                    }
                    _ => (0, 0),
                };
                (parsed.zone_hour, parsed.zone_minute) = match length {
                    _ if scanner.next == Token::Symbol(':') => (Some(value), None),
                    1 | 2 => (Some(value), Some(0)),
                    3 | 4 => (Some(value / 100), Some(value % 100)),
                    _ => return None,
                };
            }
            Token::Symbol('+' | '-' | ')') if has_number => return None,
            _ => {}
        }
        token = scanner.take();
    }
    Some(())
}

fn legacy_number(value: i64, scanner: &mut Scanner, parsed: &mut Parsed) -> Option<()> {
    if scanner.skip(':') {
        if scanner.skip(':') {
            parsed.times.is_empty().then_some(())?;
            parsed.times.extend([value, 0]);
        } else {
            parsed.add_time(value)?;
            scanner.skip('.');
        }
        return Some(());
    }
    if scanner.skip('.') && parsed.expects(value) {
        parsed.add_time(value)?;
        let Token::Number { value, length } = scanner.take() else {
            return None;
        };
        parsed.end_time(milliseconds(value, length));
        return Some(());
    }
    let zone_minute = parsed.zone_hour.is_some() && parsed.zone_minute.is_none();
    if zone_minute && (0..=59).contains(&value) {
        parsed.zone_minute = Some(value);
    } else if parsed.expects(value) {
        parsed.end_time(value);
        let next = scanner.next;
        let ends = matches!(next, Token::End | Token::Space | Token::Zone(_, true));
        if !ends && next.sign().is_none() {
            return None;
        }
    } else {
        if parsed.days.len() == DATE_PARTS {
            return None;
        }
        parsed.days.push(value);
        scanner.skip('-');
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::date_ms;
    use crate::js::Js;

    #[test]
    fn dates_are_read_as_v8_reads_them() {
        assert_eq!(date_ms(&Js::Null), Some(0));
        let table = include_str!("../data/v8-dates.tsv");
        for line in table.lines().filter(|line| !line.starts_with('#')) {
            let (want, text) = line.split_once('\t').expect("two columns");
            assert_eq!(date_ms(&text.into()), want.parse().ok(), "{text:?}");
            let ended = format!("{text}\0 1");
            assert_eq!(
                date_ms(&ended.into()),
                want.parse().ok(),
                "{text:?} and a zero"
            );
        }
    }
}
