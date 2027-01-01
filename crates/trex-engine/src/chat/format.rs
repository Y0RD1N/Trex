//! Números, duraciones y horas en español. De `src/intl.ts`, `src/timeFormat.ts` y `src/chatState.ts`.
//!
//! Da los mismos textos que `Intl` con el idioma «es». Las horas salen en la zona del equipo.
use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as Memory};
use std::sync::LazyLock;

use crate::json::number_text;

// --- Números ----------------------------------------------------------------------

/// `Math.round`: la mitad justa sube.
pub fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// Redondea un número ya escrito en decimal a `decimals` cifras tras la coma; un 5 sube.
fn round_text(value: &str, decimals: usize) -> (String, String) {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let mut digits = format!("{whole}{:0<decimals$}", &fraction[..fraction.len().min(decimals)]).into_bytes();
    if fraction.as_bytes().get(decimals).is_some_and(|next| *next >= b'5') {
        let nines = digits.iter().rev().take_while(|digit| **digit == b'9').count();
        let at = digits.len() - nines;
        digits[at..].fill(b'0');
        if at > 0 { digits[at - 1] += 1 } else { digits.insert(0, b'1') }
    }
    let mut whole = String::from_utf8(digits).unwrap_or_default();
    let fraction = whole.split_off(whole.len() - decimals);
    (whole, fraction)
}

/// `value.toFixed(decimals)`: parte del valor binario exacto, así que 1,005 da «1.00».
pub fn to_fixed(value: f64, decimals: usize) -> String {
    if !value.is_finite() || value.abs() >= 1e21 { return number_text(value); }
    let (whole, fraction) = round_text(&format!("{:.*}", decimals + 30, value.abs()), decimals);
    format!("{}{whole}{}{fraction}", if value < 0.0 { "-" } else { "" }, if decimals > 0 { "." } else { "" })
}

/// Entre `min` y `max` decimales, con coma y puntos de millares desde cinco cifras.
fn decimal(value: f64, min: usize, max: usize) -> String {
    if value.is_nan() { return "NaN".into(); }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if value.is_infinite() { return format!("{sign}∞"); }
    let (whole, fraction) = round_text(&value.abs().to_string(), max);
    let fraction = &fraction[..fraction.trim_end_matches('0').len().max(min)];
    let mut text = String::from(sign);
    for (index, digit) in whole.char_indices() {
        if index > 0 && whole.len() > 4 && (whole.len() - index) % 3 == 0 { text.push('.'); }
        text.push(digit);
    }
    if !fraction.is_empty() { text.push(','); }
    text + fraction
}

/// `value.toLocaleString("es")`: tres decimales como mucho.
pub fn format_number(value: f64) -> String { decimal(value, 0, 3) }

/// Con otro máximo de decimales (`maximumFractionDigits`).
pub fn format_number_up_to(value: f64, decimals: usize) -> String { decimal(value, 0, decimals) }

/// Monedas que en español no se escriben con su código.
const CURRENCY_SYMBOLS: [(&str, &str); 8] =
    [("USD", "US$"), ("EUR", "€"), ("ESP", "₧"), ("THB", "฿"), ("VND", "₫"), ("XCG", "Cg."), ("XPF", "CFPF"), ("XXX", "¤")];
/// Monedas que no llevan dos decimales.
const NO_DECIMALS: &str = "ADP AFN ALL BIF BYR CLP COP DJF ESP GNF HUF IDR IQD IRR ISK ITL JPY KMF KPW KRW LAK LBP LUF MGA MGF MMK MRO PKR PYG RWF \
    SLL SOS STD SYP TMM TRL UGX UYI VND VUV XAF XOF XPF YER ZMK ZWD";
const THREE_DECIMALS: &str = "BHD JOD KWD LYD OMR TND";
const FOUR_DECIMALS: &str = "CLF UYW";

/// Importe con su moneda («12,50 US$») y hasta `max` decimales si no bastan los suyos. Nada si el código no son tres letras.
pub fn format_currency(value: f64, currency: &str, max: Option<usize>) -> Option<String> {
    if currency.len() != 3 || !currency.bytes().all(|letter| letter.is_ascii_alphabetic()) { return None; }
    let code = currency.to_ascii_uppercase();
    let listed = |codes: &str| codes.split(' ').any(|other| other == code);
    let decimals = if listed(NO_DECIMALS) { 0 } else if listed(THREE_DECIMALS) { 3 } else if listed(FOUR_DECIMALS) { 4 } else { 2 };
    let symbol = CURRENCY_SYMBOLS.iter().find(|(other, _)| *other == code).map_or(code.as_str(), |(_, symbol)| symbol);
    Some(format!("{}\u{a0}{symbol}", decimal(value, decimals, max.unwrap_or(decimals).max(decimals))))
}

/// Tokens en corto: «950», «22 k», «1,2 M».
pub fn format_tokens(count: u64) -> String {
    let value = count as f64;
    if count >= 999_500 { return format!("{} M", format_number_up_to(value / 1e6, 1)); }
    if count >= 1000 { return format!("{} k", format_number_up_to(value / 1000.0, if count >= 100_000 { 0 } else { 1 })); }
    count.to_string()
}

/// «59 s», «2 min», «2 min 5 s».
pub fn format_duration(ms: u64) -> String {
    let seconds = js_round(ms as f64 / 1000.0) as u64;
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds} s"),
        (minutes, 0) => format!("{minutes} min"),
        (minutes, seconds) => format!("{minutes} min {seconds} s"),
    }
}

// --- Horas ------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TimeFormat {
    #[default]
    #[serde(rename = "24h")]
    Hours24,
    #[serde(rename = "12h")]
    Hours12,
}

pub fn normalize_time_format(value: &str) -> TimeFormat { if value == "12h" { TimeFormat::Hours12 } else { TimeFormat::Hours24 } }

/// El formato elegido en Ajustes, para los textos que se escriben una vez y quedan en el chat.
static TWELVE_HOURS: AtomicBool = AtomicBool::new(false);

pub fn get_time_format() -> TimeFormat { if TWELVE_HOURS.load(Memory::Relaxed) { TimeFormat::Hours12 } else { TimeFormat::Hours24 } }

pub fn apply_time_format(format: TimeFormat) { TWELVE_HOURS.store(format == TimeFormat::Hours12, Memory::Relaxed); }

/// Lo que se escribe cuando no hay una fecha válida.
const NO_DATE: &str = "—";
const MONTHS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"];
const WEEKDAYS: [&str; 7] = ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"];

/// Fecha y hora de pared en la zona del equipo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Local { year: i32, month: usize, day: u32, weekday: usize, hour: u32, minute: u32, second: u32 }

/// Windows pregunta la zona al sistema: la biblioteca de C se fiaría de una variable `TZ` heredada de una terminal.
#[cfg(windows)]
fn local(ms: u64) -> Option<Local> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx};
    // Décimas de microsegundo desde 1601.
    let ticks = ms.checked_add(11_644_473_600_000)?.checked_mul(10_000)?;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let zero = SYSTEMTIME { wYear: 0, wMonth: 0, wDayOfWeek: 0, wDay: 0, wHour: 0, wMinute: 0, wSecond: 0, wMilliseconds: 0 };
    let (mut utc, mut local) = (zero, zero);
    // SAFETY: las estructuras son nuestras y viven durante las llamadas; la zona nula es la del equipo.
    let read = unsafe { FileTimeToSystemTime(&file, &mut utc) != 0 && SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) != 0 };
    read.then(|| Local { year: local.wYear.into(), month: local.wMonth.into(), day: local.wDay.into(), weekday: local.wDayOfWeek.into(),
        hour: local.wHour.into(), minute: local.wMinute.into(), second: local.wSecond.into() })
}

#[cfg(unix)]
fn local(ms: u64) -> Option<Local> {
    // El último instante que admite `Date`. La biblioteca de C sigue bastante más allá.
    if ms > 8_640_000_000_000_000 { return None; }
    let seconds = libc::time_t::try_from(ms / 1000).ok()?;
    let mut fields = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `localtime_r` rellena la estructura entera o devuelve nulo.
    let fields = unsafe { if libc::localtime_r(&seconds, fields.as_mut_ptr()).is_null() { return None } else { fields.assume_init() } };
    Some(Local { year: fields.tm_year + 1900, month: fields.tm_mon as usize + 1, day: fields.tm_mday as u32, weekday: fields.tm_wday as usize,
        hour: fields.tm_hour as u32, minute: fields.tm_min as u32, second: fields.tm_sec as u32 })
}

/// En la página del móvil la sabe el navegador.
#[cfg(target_family = "wasm")]
fn local(ms: u64) -> Option<Local> {
    let date = js_sys::Date::new(&(ms as f64).into());
    if date.get_time().is_nan() { return None; }
    Some(Local { year: date.get_full_year() as i32, month: date.get_month() as usize + 1, day: date.get_date(), weekday: date.get_day() as usize,
        hour: date.get_hours(), minute: date.get_minutes(), second: date.get_seconds() })
}

/// La hora y, en el formato de 12, su mitad del día.
fn clock(local: Local, format: TimeFormat, seconds: bool) -> (String, Option<&'static str>) {
    let hour = if format == TimeFormat::Hours12 { (local.hour + 11) % 12 + 1 } else { local.hour };
    let text = format!("{hour:02}:{:02}", local.minute) + &if seconds { format!(":{:02}", local.second) } else { String::new() };
    (text, (format == TimeFormat::Hours12).then_some(if local.hour < 12 { "a. m." } else { "p. m." }))
}

/// Hora y minutos en el formato elegido en Ajustes.
pub fn format_clock(ms: u64) -> String { format_clock_as(ms, get_time_format(), false) }

pub fn format_clock_as(ms: u64, format: TimeFormat, seconds: bool) -> String {
    match local(ms).map(|local| clock(local, format, seconds)) {
        Some((text, Some(period))) => format!("{text} {period}"),
        Some((text, None)) => text,
        None => NO_DATE.into(),
    }
}

/// Intervalo «inicio → fin». En 12 h, si las dos horas caen en la misma mitad del día solo lo dice la segunda. Los
/// espacios de cada hora son duros para que no se parta entre líneas.
pub fn format_clock_range(start: u64, end: u64, format: TimeFormat) -> String {
    let (Some(from), Some(to)) = (local(start), local(end)) else { return NO_DATE.into() };
    let ((from, from_period), (to, to_period)) = (clock(from, format, false), clock(to, format, false));
    let hard = |period: Option<&str>| period.map(|period| format!(" {period}").replace(' ', "\u{a0}")).unwrap_or_default();
    format!("{from}{} → {to}{}", hard(from_period.filter(|period| Some(*period) != to_period)), hard(to_period))
}

/// «9 sept 2026, 15:47:09».
pub fn format_date_time(ms: u64, format: TimeFormat) -> String {
    let Some(local) = local(ms) else { return NO_DATE.into() };
    format!("{} {}, {}", day_and_month(local), local.year, format_clock_as(ms, format, true))
}

fn day_and_month(local: Local) -> String { format!("{} {}", local.day, MONTHS[(local.month + 11) % 12]) }

/// «jueves».
pub fn format_weekday(ms: u64) -> &'static str { local(ms).map_or(NO_DATE, |local| WEEKDAYS[local.weekday % 7]) }

/// «9 sept».
pub fn format_day_month(ms: u64) -> String { local(ms).map_or(NO_DATE.into(), day_and_month) }

// --- Orden alfabético -------------------------------------------------------------

/// Signos, cifras y letras en el orden de `Intl`. Las que van juntas solo se distinguen por la tilde.
const ALPHABET: &str = "_ - , ; : ! ¡ ? ¿ . · ' \" « » ( ) [ ] { } § ¶ @ * / \\ & # % ` ´ ^ ¯ ¨ ¸ ° © ® + ± ÷ × < = > ¬ | ¦ ~ ¤ ¢ $ £ ¥ \
    0 1¹ 2² 3³ 4 5 6 7 8 9 aªáàâåäã æ b cç dð eéèêë f g h iíìîï j k l m n ñ oºóòôöõø p q r s ß t uúùûü v w x yýÿ z þ µ";

/// Lo que pesa un carácter al ordenar: la letra, su tilde y si es mayúscula.
#[derive(Clone, Copy, Default)]
struct Weight { letter: u32, accent: u32, upper: bool }

fn weight(letter: char) -> Weight {
    static LATIN: LazyLock<[(u32, u32); 256]> = LazyLock::new(|| {
        let mut table = [(0, 0); 256];
        for (index, space) in "\t\n\u{b}\u{c}\r\u{85} ".chars().enumerate() { table[space as usize] = (index as u32 + 1, 0); }
        table[0xa0] = (7, 1);
        for (index, group) in ALPHABET.split(' ').enumerate() {
            for (accent, letter) in group.chars().enumerate() { if let Some(slot) = table.get_mut(letter as usize) { *slot = (index as u32 + 10, accent as u32); } }
        }
        table
    });
    let mut lower = letter.to_lowercase();
    let lower = match (lower.next(), lower.next()) { (Some(single), None) => single, _ => letter };
    let (base, accent) = match lower {
        // Una tilde suelta detrás de su letra, como las escribe macOS.
        '\u{300}'..='\u{36f}' => (0, lower as u32),
        _ => LATIN.get(lower as usize).copied().unwrap_or((1000 + lower as u32, 0)),
    };
    Weight { letter: base, accent, upper: lower != letter }
}

/// `a.localeCompare(b)`: mandan las letras; si son las mismas, las tildes y después las minúsculas antes que las mayúsculas.
/// Es exacto con el alfabeto latino occidental; las demás escrituras van detrás, por código.
pub fn compare_text(a: &str, b: &str) -> Ordering {
    let letters = |value: &str| value.chars().map(|letter| weight(letter).letter).filter(|letter| *letter > 0).collect::<Vec<_>>();
    let (left, right) = (|| a.chars().map(weight), || b.chars().map(weight));
    letters(a).cmp(&letters(b))
        .then_with(|| left().map(|weight| weight.accent).cmp(right().map(|weight| weight.accent)))
        .then_with(|| left().map(|weight| weight.upper).cmp(right().map(|weight| weight.upper)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::parse_date;

    /// Una hora de pared del equipo en ms desde epoch.
    fn at(wall: &str) -> u64 {
        let utc = parse_date(&format!("{wall}Z")).unwrap();
        let Local { year, month, day, hour, minute, second, .. } = local(utc).unwrap();
        let shown = parse_date(&format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")).unwrap();
        utc + utc - shown
    }

    #[test]
    fn numbers_read_as_in_spanish() {
        let texts = [0.0, 950.0, 1234.0, 1234.5, 9999.995, 10000.0, 1234567.0, 0.0005, -0.4, 1e21].map(format_number);
        assert_eq!(texts, ["0", "950", "1234", "1234,5", "9999,995", "10.000", "1.234.567", "0,001", "-0,4", "1.000.000.000.000.000.000.000"]);
        assert_eq!([0.15, 1.05, 1.25, 1.005, 2.5, 999.96].map(|value| format_number_up_to(value, 1)), ["0,2", "1,1", "1,3", "1", "2,5", "1000"]);
        assert_eq!([2.5, 999.5, 12345.678, -0.4].map(|value| format_number_up_to(value, 0)), ["3", "1000", "12.346", "-0"]);
        assert_eq!(format_number_up_to(1.005, 2), "1,01", "se redondea el número escrito, no su valor binario");
    }

    #[test]
    fn to_fixed_rounds_the_binary_value() {
        assert_eq!([1.005, 2.5, 0.125, -1.45, 1234.5].map(|value| to_fixed(value, 2)), ["1.00", "2.50", "0.13", "-1.45", "1234.50"]);
        assert_eq!([2.5, 0.5, 1.5, 8.345, -2.5].map(|value| to_fixed(value, 0)), ["3", "1", "2", "8", "-3"]);
        assert_eq!((to_fixed(1e21, 2), to_fixed(f64::NAN, 1)), ("1e+21".to_string(), "NaN".to_string()));
        assert_eq!([0.49999999999999994, 2.5, -2.5, -0.6].map(js_round), [0.0, 3.0, -2.0, -1.0]);
    }

    #[test]
    fn amounts_use_the_symbol_and_the_decimals_of_each_currency() {
        let amount = |value, currency| format_currency(value, currency, None);
        assert_eq!(amount(1234.5, "USD").as_deref(), Some("1234,50\u{a0}US$"));
        assert_eq!(amount(-12345.678, "eur").as_deref(), Some("-12.345,68\u{a0}€"));
        assert_eq!(amount(1234.5, "JPY").as_deref(), Some("1235\u{a0}JPY"));
        assert_eq!(amount(1.0, "KWD").as_deref(), Some("1,000\u{a0}KWD"));
        assert_eq!(amount(1.0, "ABC").as_deref(), Some("1,00\u{a0}ABC"));
        assert_eq!([amount(1.0, "US"), amount(1.0, "U1D"), amount(1.0, "créditos"), amount(1.0, "")], [None, None, None, None]);
        assert_eq!([0.0001, 0.0123, 0.5, 0.99999].map(|value| format_currency(value, "USD", Some(4)).unwrap()),
            ["0,0001\u{a0}US$", "0,0123\u{a0}US$", "0,50\u{a0}US$", "1,00\u{a0}US$"]);
    }

    #[test]
    fn tokens_and_durations_are_short() {
        assert_eq!([950, 1000, 21966, 99_950, 258_400, 999_499, 999_500, 1_000_000, 1_250_000].map(format_tokens),
            ["950", "1 k", "22 k", "100 k", "258 k", "999 k", "1 M", "1 M", "1,3 M"]);
        assert_eq!([0, 499, 500, 59_400, 59_500, 120_000, 125_000, 3_600_000].map(format_duration), ["0 s", "0 s", "1 s", "59 s", "1 min", "2 min", "2 min 5 s", "60 min"]);
    }

    #[test]
    fn the_clock_follows_the_12_or_24_hour_setting() {
        for (wall, hours24, hours12) in [("2026-01-01T00:05", "00:05", "12:05 a. m."), ("2026-01-01T12:05", "12:05", "12:05 p. m."),
            ("2026-01-01T17:05", "17:05", "05:05 p. m."), ("2026-01-01T23:05", "23:05", "11:05 p. m.")] {
            assert_eq!(format_clock_as(at(wall), TimeFormat::Hours24, false), hours24);
            assert_eq!(format_clock_as(at(wall), TimeFormat::Hours12, false), hours12);
        }
        assert_eq!(format_clock_as(at("2026-01-01T05:05:09"), TimeFormat::Hours12, true), "05:05:09 a. m.");
        assert_eq!(["12h", "24h", "invalid", ""].map(normalize_time_format), [TimeFormat::Hours12, TimeFormat::Hours24, TimeFormat::Hours24, TimeFormat::Hours24]);
        assert_eq!(serde_json::to_string(&TimeFormat::Hours12).unwrap(), "\"12h\"");
        assert_eq!(format_clock_as(u64::MAX, TimeFormat::Hours24, false), "—");
    }

    #[test]
    fn clock_ranges_share_the_day_period_once_and_never_break_inside_a_time() {
        let range = |from, to, format| format_clock_range(at(from), at(to), format);
        assert_eq!(range("2026-01-01T15:47", "2026-01-01T16:02", TimeFormat::Hours12), "03:47 → 04:02\u{a0}p.\u{a0}m.");
        assert_eq!(range("2026-01-01T11:50", "2026-01-01T12:10", TimeFormat::Hours12), "11:50\u{a0}a.\u{a0}m. → 12:10\u{a0}p.\u{a0}m.");
        assert_eq!(range("2026-01-01T15:47", "2026-01-01T16:02", TimeFormat::Hours24), "15:47 → 16:02");
        assert_eq!(format_clock_range(u64::MAX, 0, TimeFormat::Hours24), "—");
    }

    #[test]
    fn dates_are_written_in_spanish() {
        assert_eq!(format_date_time(at("2026-09-09T15:47:09"), TimeFormat::Hours24), "9 sept 2026, 15:47:09");
        assert_eq!(format_date_time(at("2026-12-30T00:00:00"), TimeFormat::Hours12), "30 dic 2026, 12:00:00 a. m.");
        assert_eq!((format_weekday(at("2026-11-07T00:00")), format_weekday(at("2026-11-04T23:59"))), ("sábado", "miércoles"));
        assert_eq!((format_day_month(at("2026-09-01T00:00")), format_day_month(at("2028-02-29T12:00"))), ("1 sept".into(), "29 feb".into()));
    }

    #[test]
    fn text_sorts_like_locale_compare() {
        let sorted = ["src/_b.ts", "src/a-b.ts", "src/a.ts", "src/A.ts", "src/á.ts", "src/ab.ts", "src/n.ts", "src/ñ.ts", "src/o.ts", "src1", "srcA", "日本"];
        for pair in sorted.windows(2) { assert_eq!((compare_text(pair[0], pair[1]), compare_text(pair[1], pair[0])), (Ordering::Less, Ordering::Greater), "{pair:?}"); }
        assert_eq!(compare_text("áb", "az"), Ordering::Less, "la tilde solo decide si las letras coinciden");
        assert_eq!(compare_text("Ab", "ac"), Ordering::Less);
        assert_eq!(compare_text("igual", "igual"), Ordering::Equal);
    }
}
