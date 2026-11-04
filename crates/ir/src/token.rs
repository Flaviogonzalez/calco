//! Tipado de tokens por su forma, sin saber qué representan.
//!
//! Regla de separadores, la misma para `.` y `,`: un separador seguido de exactamente tres
//! dígitos agrupa miles; si aparecen los dos, el último es el decimal. Así `57.743.319`,
//! `1.234,5`, `1,234.5` y `12,5` se leen sin conocer el idioma. Un token como `1.234` es
//! ambiguo para un lector humano y acá se lee como miles: el texto original viaja igual en
//! la celda.

use crate::Value;

/// Símbolos y códigos de moneda que pueden ir antes de un número.
const CURRENCIES: [&str; 10] = ["US$", "U$S", "u$s", "R$", "$", "€", "£", "USD", "EUR", "ARS"];

pub fn value(s: &str) -> Option<Value> {
    let t = s.trim();
    if let Some(d) = date(t) {
        return Some(Value::Date(d));
    }
    if let Some(p) = t.strip_suffix('%') {
        return number(p.trim_end()).map(Value::Percent);
    }
    if let Some((currency, rest)) = currency_prefix(t) {
        return number(rest.trim_start()).map(|num| Value::Money { num, currency: currency.into() });
    }
    number(t).map(Value::Num)
}

pub fn currency_prefix(t: &str) -> Option<(&'static str, &str)> {
    CURRENCIES.iter().find_map(|c| t.strip_prefix(c).map(|rest| (*c, rest)))
}

pub fn is_currency(s: &str) -> bool {
    CURRENCIES.contains(&s)
}

/// Número, importe con moneda o porcentaje: lo que se alinea en columnas.
pub fn is_quantity(s: &str) -> bool {
    matches!(value(s), Some(Value::Num(_) | Value::Money { .. } | Value::Percent(_)))
}

/// Tiene forma de número (con signo o paréntesis), sin moneda ni porcentaje.
pub fn number_like(s: &str) -> bool {
    number(s.trim()).is_some()
}

fn number(s: &str) -> Option<String> {
    let (neg, core) = if let Some(inner) = s.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        (true, inner.trim())
    } else if let Some(r) = s.strip_prefix('-').or_else(|| s.strip_prefix('\u{2212}')) {
        (true, r.trim_start())
    } else {
        (false, s)
    };
    let digits_at_ends = core.chars().next().is_some_and(|c| c.is_ascii_digit()) && core.chars().last().is_some_and(|c| c.is_ascii_digit());
    if !digits_at_ends || !core.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return None;
    }
    let (has_dot, has_comma) = (core.contains('.'), core.contains(','));
    let (int, frac) = match (has_dot, has_comma) {
        (false, false) => (core.to_string(), None),
        (true, true) => {
            let dec = if core.rfind('.') > core.rfind(',') { '.' } else { ',' };
            let group = if dec == '.' { ',' } else { '.' };
            let (i, f) = core.rsplit_once(dec)?;
            if f.contains(group) || i.contains(dec) {
                return None;
            }
            (grouped(i, group)?, Some(f))
        }
        _ => {
            let sep = if has_dot { '.' } else { ',' };
            let parts: Vec<&str> = core.split(sep).collect();
            if parts[1..].iter().all(|p| p.len() == 3) {
                (grouped(core, sep)?, None)
            } else if parts.len() == 2 {
                (parts[0].to_string(), Some(parts[1]))
            } else {
                return None;
            }
        }
    };
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let frac = frac.map(|f| f.trim_end_matches('0')).filter(|f| !f.is_empty());
    let zero = int == "0" && frac.is_none();
    let mut out = String::new();
    if neg && !zero {
        out.push('-');
    }
    out.push_str(int);
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    Some(out)
}

/// `57.743.319` → `57743319`, si los grupos son 1-3 dígitos y después de a 3.
fn grouped(s: &str, sep: char) -> Option<String> {
    let parts: Vec<&str> = s.split(sep).collect();
    let ok = (1..=3).contains(&parts[0].len()) || parts.len() == 1;
    (ok && parts[1..].iter().all(|p| p.len() == 3)).then(|| parts.concat())
}

/// `30/06/2026`, `30-06-2026`, `30.06.2026` (día primero) o `2026-06-30`.
fn date(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.split(['/', '-', '.']).collect();
    if parts.len() != 3 || !parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let n = |p: &str| p.parse::<u32>().ok();
    let (y, m, d) = if parts[0].len() == 4 && s.contains('-') {
        (parts[0], n(parts[1])?, n(parts[2])?)
    } else if parts[2].len() == 4 && parts[0].len() <= 2 && parts[1].len() <= 2 {
        (parts[2], n(parts[1])?, n(parts[0])?)
    } else {
        return None;
    };
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| format!("{y}-{m:02}-{d:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(s: &str) -> Option<String> {
        match value(s) {
            Some(Value::Num(n)) => Some(n),
            _ => None,
        }
    }

    #[test]
    fn numbers_by_shape() {
        assert_eq!(num("57.743.319").as_deref(), Some("57743319"));
        assert_eq!(num("(582.217.367)").as_deref(), Some("-582217367"));
        assert_eq!(num("-1.234,50").as_deref(), Some("-1234.5"));
        assert_eq!(num("1,234,567.89").as_deref(), Some("1234567.89"));
        assert_eq!(num("12,5").as_deref(), Some("12.5"));
        assert_eq!(num("7").as_deref(), Some("7"));
        assert_eq!(num("0").as_deref(), Some("0"));
        assert_eq!(num("(0)").as_deref(), Some("0"));
        for bad in ["", "-", "1.23.456", "12.34.567", "1.2.3", "abc", "1.234.56", "1,2,3", ".5", "5."] {
            assert_eq!(num(bad), None, "{bad}");
        }
    }

    #[test]
    fn dates_and_percents() {
        assert_eq!(value("30/06/2026"), Some(Value::Date("2026-06-30".into())));
        assert_eq!(value("1-7-2025"), Some(Value::Date("2025-07-01".into())));
        assert_eq!(value("2026-06-30"), Some(Value::Date("2026-06-30".into())));
        assert_eq!(value("31/13/2026"), None);
        assert_eq!(value("12,5%"), Some(Value::Percent("12.5".into())));
        assert_eq!(value("Pesos"), None);
        assert_eq!(value("$ 306.050.399"), Some(Value::Money { num: "306050399".into(), currency: "$".into() }));
        assert_eq!(value("US$1.000,5"), Some(Value::Money { num: "1000.5".into(), currency: "US$".into() }));
        assert!(is_quantity("(110.683.700)") && is_quantity("12%") && !is_quantity("30/06/2026"));
    }
}
