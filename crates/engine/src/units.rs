//! Units of measurement and currencies.

use crate::value::{err, CalcError};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// Exponents of: length, mass, time, current, temperature, amount, data, angle, money.
pub type Dim = [i32; 9];

#[derive(Debug, PartialEq)]
pub struct UnitDef {
    pub sym: String,
    /// Used when the amount is exactly 1 ("1 day").
    pub singular: Option<String>,
    pub dim: Dim,
    /// Size in base units. Currencies use the exchange rate instead.
    pub factor: f64,
    /// Added after scaling; only temperatures have one.
    pub offset: f64,
    pub currency: bool,
}

/// A product of units with powers, such as km·h⁻¹.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Unit(pub Vec<(Arc<UnitDef>, i32)>);

/// Exchange rates: units of each currency per US dollar.
pub type Rates = HashMap<String, f64>;

pub const ZERO_DECIMAL: [&str; 7] = ["JPY", "KRW", "VND", "CLP", "ISK", "UGX", "PYG"];

const CODES: &str = "USD AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BGN BHD BIF BMD BND BOB \
BRL BSD BTN BWP BYN BZD CAD CDF CHF CLP CNH CNY COP CRC CUP CVE CZK DJF DKK DOP DZD EGP ERN ETB EUR \
FJD FKP FOK GBP GEL GGP GHS GIP GMD GNF GTQ GYD HKD HNL HRK HTG HUF IDR ILS IMP INR IQD IRR ISK JEP \
JMD JOD JPY KES KGS KHR KID KMF KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD MMK MNT MOP \
MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PGK PHP PKR PLN PYG QAR RON RSD RUB \
RWF SAR SBD SCR SDG SEK SGD SHP SLE SLL SOS SRD SSP STN SYP SZL THB TJS TMT TND TOP TRY TTD TVD TWD \
TZS UAH UGX UYU UZS VES VND VUV WST XAF XCD XOF XPF YER ZAR ZMW ZWL";

/// Units worth suggesting, most useful first, with their full names.
pub const COMMON: &[(&str, &str)] = &[
    ("USD", "US dollar"), ("EUR", "euro"), ("GBP", "British pound"), ("AUD", "Australian dollar"),
    ("JPY", "Japanese yen"), ("CAD", "Canadian dollar"), ("NZD", "New Zealand dollar"), ("CHF", "Swiss franc"),
    ("CNY", "Chinese yuan"), ("INR", "Indian rupee"), ("SGD", "Singapore dollar"), ("HKD", "Hong Kong dollar"),
    ("KRW", "South Korean won"), ("THB", "Thai baht"), ("IDR", "Indonesian rupiah"), ("MYR", "Malaysian ringgit"),
    ("PHP", "Philippine peso"), ("VND", "Vietnamese dong"), ("BDT", "Bangladeshi taka"), ("PKR", "Pakistani rupee"),
    ("AED", "UAE dirham"), ("SAR", "Saudi riyal"), ("TRY", "Turkish lira"), ("ZAR", "South African rand"),
    ("SEK", "Swedish krona"), ("NOK", "Norwegian krone"), ("DKK", "Danish krone"), ("PLN", "Polish zloty"),
    ("CZK", "Czech koruna"), ("HUF", "Hungarian forint"), ("MXN", "Mexican peso"), ("BRL", "Brazilian real"),
    ("km", "kilometres"), ("m", "metres"), ("cm", "centimetres"), ("mm", "millimetres"), ("mi", "miles"),
    ("ft", "feet"), ("in", "inches"), ("yd", "yards"),
    ("kg", "kilograms"), ("g", "grams"), ("mg", "milligrams"), ("lb", "pounds"), ("oz", "ounces"),
    ("st", "stone"), ("t", "tonnes"),
    ("hours", "hours"), ("min", "minutes"), ("s", "seconds"), ("ms", "milliseconds"), ("days", "days"),
    ("weeks", "weeks"), ("months", "months"), ("years", "years"),
    ("kJ", "kilojoules"), ("cal", "food calories"), ("kWh", "kilowatt hours"), ("J", "joules"),
    ("L", "litres"), ("mL", "millilitres"), ("cups", "cups"), ("tbsp", "tablespoons"), ("tsp", "teaspoons"),
    ("gal", "gallons"), ("pt", "pints"), ("floz", "fluid ounces"), ("m3", "cubic metres"),
    ("m2", "square metres"), ("sqft", "square feet"), ("ha", "hectares"), ("acres", "acres"), ("km2", "square kilometres"),
    ("kmh", "kilometres per hour"), ("mph", "miles per hour"), ("knots", "knots"),
    ("C", "celsius"), ("F", "fahrenheit"), ("K", "kelvin"),
    ("W", "watts"), ("kW", "kilowatts"), ("hp", "horsepower"),
    ("MB", "megabytes"), ("GB", "gigabytes"), ("TB", "terabytes"), ("KB", "kilobytes"), ("MiB", "mebibytes"),
    ("GiB", "gibibytes"), ("Mbps", "megabits per second"), ("Gbps", "gigabits per second"),
    ("kPa", "kilopascals"), ("psi", "pounds per square inch"), ("bar", "bars"), ("atm", "atmospheres"),
    ("deg", "degrees"), ("rad", "radians"), ("Hz", "hertz"), ("rpm", "turns per minute"),
];

pub fn currencies() -> impl Iterator<Item = &'static str> {
    CODES.split_whitespace()
}

/// Codes that are also everyday words; these must be typed in capitals.
const WORDY: [&str; 15] = [
    "ALL", "TOP", "TRY", "CUP", "GEL", "MOP", "COP", "BOB", "LAK", "SOS", "BAM", "PEN", "MAD",
    "RON", "KID",
];

const L: Dim = [1, 0, 0, 0, 0, 0, 0, 0, 0];
const M: Dim = [0, 1, 0, 0, 0, 0, 0, 0, 0];
const T: Dim = [0, 0, 1, 0, 0, 0, 0, 0, 0];
const A: Dim = [0, 0, 0, 1, 0, 0, 0, 0, 0];
const K: Dim = [0, 0, 0, 0, 1, 0, 0, 0, 0];
const MOL: Dim = [0, 0, 0, 0, 0, 1, 0, 0, 0];
const DATA: Dim = [0, 0, 0, 0, 0, 0, 1, 0, 0];
const ANG: Dim = [0, 0, 0, 0, 0, 0, 0, 1, 0];
const MONEY: Dim = [0, 0, 0, 0, 0, 0, 0, 0, 1];
const NONE: Dim = [0; 9];
const AREA: Dim = [2, 0, 0, 0, 0, 0, 0, 0, 0];
const VOL: Dim = [3, 0, 0, 0, 0, 0, 0, 0, 0];
const SPEED: Dim = [1, 0, -1, 0, 0, 0, 0, 0, 0];
const FORCE: Dim = [1, 1, -2, 0, 0, 0, 0, 0, 0];
const ENERGY: Dim = [2, 1, -2, 0, 0, 0, 0, 0, 0];
const POWER: Dim = [2, 1, -3, 0, 0, 0, 0, 0, 0];
const PRESSURE: Dim = [-1, 1, -2, 0, 0, 0, 0, 0, 0];
const FREQ: Dim = [0, 0, -1, 0, 0, 0, 0, 0, 0];
const VOLT: Dim = [2, 1, -3, -1, 0, 0, 0, 0, 0];
const OHM: Dim = [2, 1, -3, -2, 0, 0, 0, 0, 0];
const CHARGE: Dim = [0, 0, 1, 1, 0, 0, 0, 0, 0];
const RATE: Dim = [0, 0, -1, 0, 0, 0, 1, 0, 0];

const FT: f64 = 0.3048;
const LB: f64 = 0.45359237;
const DAY: f64 = 86400.0;
const GAL: f64 = 0.003785411784;

/// The first name is the one shown. "one|many" gives a separate singular.
const TABLE: &[(&str, Dim, f64)] = &[
    ("m metre metres meter meters", L, 1.0),
    ("in inch inches", L, 0.0254),
    ("ft foot feet", L, FT),
    ("yd yard yards", L, 0.9144),
    ("mi mile miles", L, 1609.344),
    ("nmi", L, 1852.0),
    ("ly lightyear lightyears", L, 9.4607304725808e15),
    ("au", L, 1.495978707e11),
    ("g gram grams", M, 1e-3),
    ("lb lbs pound pounds", M, LB),
    ("oz ounce ounces", M, LB / 16.0),
    ("st stone stones", M, LB * 14.0),
    ("t tonne tonnes", M, 1000.0),
    ("ton|tons", M, LB * 2000.0),
    ("s sec secs second seconds", T, 1.0),
    ("min mins minute minutes", T, 60.0),
    ("h hr hrs hour hours", T, 3600.0),
    ("day|days d", T, DAY),
    ("week|weeks wk wks", T, DAY * 7.0),
    ("fortnight|fortnights", T, DAY * 14.0),
    ("month|months", T, DAY * 365.25 / 12.0),
    ("year|years yr yrs", T, DAY * 365.25),
    ("A amp amps ampere amperes", A, 1.0),
    ("Ah", CHARGE, 3600.0),
    ("mol", MOL, 1.0),
    ("V volt volts", VOLT, 1.0),
    ("Ω ohm ohms", OHM, 1.0),
    ("m² sqm", AREA, 1.0),
    ("ft² sqft", AREA, FT * FT),
    ("mi² sqmi", AREA, 1609.344 * 1609.344),
    ("km² sqkm", AREA, 1e6),
    ("ha hectare hectares", AREA, 1e4),
    ("acre|acres ac", AREA, 4046.8564224),
    ("L l litre litres liter liters", VOL, 1e-3),
    ("cc", VOL, 1e-6),
    ("gal gallon gallons", VOL, GAL),
    ("qt quart quarts", VOL, GAL / 4.0),
    ("pt pint pints", VOL, GAL / 8.0),
    ("cup|cups", VOL, GAL / 16.0),
    ("floz", VOL, GAL / 128.0),
    ("tbsp tablespoon tablespoons", VOL, GAL / 256.0),
    ("tsp teaspoon teaspoons", VOL, GAL / 768.0),
    ("mph", SPEED, 1609.344 / 3600.0),
    ("kph kmh kmph", SPEED, 1000.0 / 3600.0),
    ("knot|knots kn kt", SPEED, 1852.0 / 3600.0),
    ("N newton newtons", FORCE, 1.0),
    ("lbf", FORCE, LB * 9.80665),
    ("J joule joules", ENERGY, 1.0),
    // Food calories: the user asked for "cal" to mean what nutrition labels mean.
    ("cal kcal Cal calorie calories", ENERGY, 4184.0),
    ("smallcal", ENERGY, 4.184),
    ("Wh", ENERGY, 3600.0),
    ("BTU btu", ENERGY, 1055.05585262),
    ("eV", ENERGY, 1.602176634e-19),
    ("W watt watts", POWER, 1.0),
    ("hp horsepower", POWER, 745.6998715822702),
    ("Pa pascal pascals", PRESSURE, 1.0),
    ("bar bars", PRESSURE, 1e5),
    ("psi", PRESSURE, 6894.757293168),
    ("atm", PRESSURE, 101325.0),
    ("mmHg", PRESSURE, 133.322387415),
    ("Hz hertz", FREQ, 1.0),
    ("rpm", FREQ, 1.0 / 60.0),
    ("B byte bytes", DATA, 8.0),
    ("bit bits", DATA, 1.0),
    ("KB kb", DATA, 8e3),
    ("MB mb Mb", DATA, 8e6),
    ("GB gb Gb", DATA, 8e9),
    ("TB tb Tb", DATA, 8e12),
    ("KiB kib", DATA, 8.0 * 1024.0),
    ("MiB mib", DATA, 8.0 * 1048576.0),
    ("GiB gib", DATA, 8.0 * 1073741824.0),
    ("TiB tib", DATA, 8.0 * 1099511627776.0),
    ("kbps", RATE, 1e3),
    ("Mbps mbps", RATE, 1e6),
    ("Gbps gbps", RATE, 1e9),
    ("rad radian radians", ANG, 1.0),
    ("deg ° degree degrees", ANG, std::f64::consts::PI / 180.0),
    ("K kelvin", K, 1.0),
    ("%", NONE, 0.01),
];

/// Bases that accept metric prefixes.
const PREFIXABLE: [&str; 15] =
    ["m", "g", "s", "L", "l", "J", "W", "Wh", "Pa", "Hz", "N", "V", "A", "Ah", "eV"];
const PREFIXES: &[(&str, f64)] = &[
    ("k", 1e3), ("M", 1e6), ("G", 1e9), ("T", 1e12), ("m", 1e-3), ("u", 1e-6), ("µ", 1e-6),
    ("μ", 1e-6), ("n", 1e-9), ("c", 1e-2), ("d", 1e-1), ("h", 1e2), ("p", 1e-12),
];

struct Lookup {
    exact: HashMap<String, Arc<UnitDef>>,
    lower: HashMap<String, Arc<UnitDef>>,
}

fn lookup() -> &'static Lookup {
    static T: OnceLock<Lookup> = OnceLock::new();
    T.get_or_init(|| {
        let mut l = Lookup { exact: HashMap::new(), lower: HashMap::new() };
        let mut add = |names: Vec<String>, def: UnitDef| {
            let def = Arc::new(def);
            for n in names {
                l.lower.entry(n.to_lowercase()).or_insert_with(|| def.clone());
                l.exact.entry(n).or_insert_with(|| def.clone());
            }
        };
        let plain = |sym: &str, dim, factor, offset| UnitDef {
            sym: sym.into(), singular: None, dim, factor, offset, currency: false,
        };
        for (names, dim, factor) in TABLE {
            let mut list: Vec<String> = names.split(' ').map(String::from).collect();
            let mut def = plain(&list[0], *dim, *factor, 0.0);
            if let Some((one, many)) = list[0].clone().split_once('|') {
                def.singular = Some(one.into());
                def.sym = many.into();
                list[0] = one.into();
                list.push(many.into());
            }
            add(list, def);
        }
        let names = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        add(names("°C degC C celsius"), plain("°C", K, 1.0, 273.15));
        add(names("°F degF F fahrenheit"), plain("°F", K, 5.0 / 9.0, 459.67 * 5.0 / 9.0));
        for (p, scale) in PREFIXES {
            for base in PREFIXABLE {
                let d = TABLE.iter().find(|t| t.0.split(' ').any(|n| n == base)).unwrap();
                let shown = if base == "l" { "L" } else { base };
                let p2 = if *p == "u" || *p == "μ" { "µ" } else { p };
                add(vec![format!("{p}{base}")], plain(&format!("{p2}{shown}"), d.1, d.2 * scale, 0.0));
            }
        }
        add(names("kilogram kilograms kilo kilos"), plain("kg", M, 1.0, 0.0));
        add(names("milligram milligrams"), plain("mg", M, 1e-6, 0.0));
        add(names("kilometre kilometres kilometer kilometers"), plain("km", L, 1e3, 0.0));
        add(names("centimetre centimetres centimeter centimeters"), plain("cm", L, 1e-2, 0.0));
        add(names("millimetre millimetres millimeter millimeters"), plain("mm", L, 1e-3, 0.0));
        add(names("millilitre millilitres milliliter milliliters"), plain("mL", VOL, 1e-6, 0.0));
        add(names("kilojoule kilojoules"), plain("kJ", ENERGY, 1e3, 0.0));
        for code in CODES.split_whitespace() {
            let def = UnitDef { currency: true, ..plain(code, MONEY, 1.0, 0.0) };
            let mut list = vec![code.to_string()];
            match code {
                "USD" => list.extend(names("$ US$ dollars dollar")),
                "EUR" => list.extend(names("€ euro euros")),
                "GBP" => list.push("£".into()),
                "JPY" => list.extend(names("¥ yen")),
                "INR" => list.extend(names("₹ rupees")),
                _ => {}
            }
            let def = Arc::new(def);
            for n in list {
                if !WORDY.contains(&code) {
                    l.lower.entry(n.to_lowercase()).or_insert_with(|| def.clone());
                }
                l.exact.entry(n).or_insert_with(|| def.clone());
            }
        }
        l
    })
}

/// Finds a unit by name: exact capitals first ("mW" and "MW" differ), then any ("kj").
/// A trailing 2 or 3 is a power, so "m2" is square metres.
pub fn find(name: &str) -> Option<Unit> {
    let l = lookup();
    let get = |n: &str| l.exact.get(n).or_else(|| l.lower.get(&n.to_lowercase())).cloned();
    if let Some(d) = get(name) {
        return Some(Unit(vec![(d, 1)]));
    }
    let (base, p) = name
        .strip_suffix(['2', '²'])
        .map(|b| (b, 2))
        .or_else(|| name.strip_suffix(['3', '³']).map(|b| (b, 3)))?;
    let d = get(base)?;
    (d.dim == L).then(|| Unit(vec![(d, p)]))
}

impl Unit {
    pub fn none() -> Unit {
        Unit(vec![])
    }
    pub fn is_none(&self) -> bool {
        self.0.is_empty()
    }
    pub fn is_percent(&self) -> bool {
        matches!(&self.0[..], [(d, 1)] if d.sym == "%")
    }
    pub fn currency(&self) -> Option<&str> {
        match &self.0[..] {
            [(d, 1)] if d.currency => Some(&d.sym),
            _ => None,
        }
    }
    /// The calendar units get special treatment when added to dates.
    pub fn calendar_months(&self) -> Option<f64> {
        match &self.0[..] {
            [(d, 1)] if d.sym == "months" => Some(1.0),
            [(d, 1)] if d.sym == "years" => Some(12.0),
            _ => None,
        }
    }

    pub fn dim(&self) -> Dim {
        let mut out = NONE;
        for (d, p) in &self.0 {
            for (o, x) in out.iter_mut().zip(d.dim) {
                *o += x * p;
            }
        }
        out
    }

    pub fn label(&self, n: f64) -> String {
        if let [(d, 1)] = &self.0[..] {
            return match &d.singular {
                Some(s) if n == 1.0 => s.clone(),
                _ => d.sym.clone(),
            };
        }
        let show = |positive: bool| {
            self.0
                .iter()
                .filter(|(_, p)| (*p > 0) == positive)
                .map(|(d, p)| {
                    let name = d.singular.as_ref().filter(|_| !positive).unwrap_or(&d.sym);
                    match p.abs() {
                        1 => name.clone(),
                        2 => format!("{name}²"),
                        3 => format!("{name}³"),
                        n => format!("{name}^{n}"),
                    }
                })
                .collect::<Vec<_>>()
                .join("·")
        };
        let (top, bottom) = (show(true), show(false));
        match (top.is_empty(), bottom.is_empty()) {
            (false, true) => top,
            (false, false) => format!("{top}/{bottom}"),
            (true, _) => format!("per {bottom}"),
        }
    }

    fn factor(&self, rates: &Rates) -> Result<f64, CalcError> {
        let mut f = 1.0;
        for (d, p) in &self.0 {
            f *= def_factor(d, rates)?.powi(*p);
        }
        Ok(f)
    }

    fn offset(&self) -> f64 {
        match &self.0[..] {
            [(d, 1)] => d.offset,
            _ => 0.0,
        }
    }

    pub fn pow(&self, n: i32) -> Unit {
        if n == 0 { Unit::none() } else { Unit(self.0.iter().map(|(d, p)| (d.clone(), p * n)).collect()) }
    }

    pub fn sqrt(&self) -> Option<Unit> {
        self.0.iter().all(|(_, p)| p % 2 == 0)
            .then(|| Unit(self.0.iter().map(|(d, p)| (d.clone(), p / 2)).collect()))
    }
}

fn def_factor(d: &UnitDef, rates: &Rates) -> Result<f64, CalcError> {
    if !d.currency {
        return Ok(d.factor);
    }
    match rates.get(&d.sym) {
        Some(r) if *r > 0.0 => Ok(1.0 / r),
        _ if rates.is_empty() => err("#RATES", "Exchange rates have not been downloaded yet"),
        _ => err("#RATES", format!("There is no exchange rate for {}", d.sym)),
    }
}

/// Converts an amount between units that measure the same thing.
pub fn convert(n: f64, from: &Unit, to: &Unit, rates: &Rates) -> Result<f64, CalcError> {
    if from == to {
        return Ok(n);
    }
    if from.dim() != to.dim() {
        let name = |u: &Unit| if u.is_none() { "a plain number".into() } else { u.label(2.0) };
        return err("#UNIT!", format!("Cannot convert {} to {}", name(from), name(to)));
    }
    Ok((n * from.factor(rates)? + from.offset() - to.offset()) / to.factor(rates)?)
}

/// Multiplies `a` by `b` to the power `sign`, merging units that measure the same thing.
pub fn multiply(
    (n, a): (f64, &Unit),
    (m, b): (f64, &Unit),
    sign: i32,
    rates: &Rates,
) -> Result<(f64, Unit), CalcError> {
    let mut value = if sign > 0 { n * m } else { n / m };
    let mut out = a.0.clone();
    for (d, p) in &b.0 {
        let p = p * sign;
        if let Some(slot) = out.iter_mut().find(|(o, _)| o.dim == d.dim) {
            if slot.0 != *d {
                value *= (def_factor(d, rates)? / def_factor(&slot.0, rates)?).powi(p);
            }
            slot.1 += p;
        } else {
            out.push((d.clone(), p));
        }
    }
    out.retain(|(_, p)| *p != 0);
    let unit = Unit(out);
    // Something like 1 L / 1 m³ has no dimension left, so it is just a number.
    if !unit.is_none() && unit.dim() == NONE {
        value *= unit.factor(rates)?;
        return Ok((value, Unit::none()));
    }
    Ok((value, unit))
}
