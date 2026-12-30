//! Quick & interactive unit conversion for Tools and Converter panel
//! (Length, Weight, Temperature, Data, Speed, Time, Area, Volume).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Category {
    #[default]
    Length,
    Weight,
    Temp,
    Data,
    Speed,
    Time,
    Area,
    Volume,
}

impl Category {
    pub const ALL: [Category; 8] = [
        Category::Length,
        Category::Weight,
        Category::Temp,
        Category::Data,
        Category::Speed,
        Category::Time,
        Category::Area,
        Category::Volume,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Category::Length => "Length",
            Category::Weight => "Weight",
            Category::Temp => "Temp",
            Category::Data => "Data",
            Category::Speed => "Speed",
            Category::Time => "Time",
            Category::Area => "Area",
            Category::Volume => "Volume",
        }
    }

    pub const fn units(self) -> &'static [Unit] {
        use Unit::*;
        match self {
            Category::Length => &[Mm, Cm, M, Km, In, Ft, Yd, Mi],
            Category::Weight => &[Mg, G, Kg, Oz, Lb, St],
            Category::Temp => &[C, F, K],
            Category::Data => &[Kb, Mb, Gb, Tb],
            Category::Speed => &[Ms, Kmh, Mph],
            Category::Time => &[Sec, Min, Hr, Day, Wk],
            Category::Area => &[SqM, SqKm, SqFt, Acre, Ha],
            Category::Volume => &[Ml, L, FlOz, Cup, Gal],
        }
    }

    pub const fn default_pair(self) -> (Unit, Unit) {
        use Unit::*;
        match self {
            Category::Length => (Km, Mi),
            Category::Weight => (Kg, Lb),
            Category::Temp => (C, F),
            Category::Data => (Gb, Mb),
            Category::Speed => (Kmh, Mph),
            Category::Time => (Hr, Min),
            Category::Area => (SqM, SqFt),
            Category::Volume => (L, Gal),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    // Length (base: meter)
    Mm,
    Cm,
    M,
    Km,
    In,
    Ft,
    Yd,
    Mi,
    // Weight (base: gram)
    Mg,
    G,
    Kg,
    Oz,
    Lb,
    St,
    // Temperature (base: Celsius)
    C,
    F,
    K,
    // Volume (base: milliliter)
    Ml,
    L,
    FlOz,
    Cup,
    Gal,
    // Speed (base: m/s)
    Ms,
    Kmh,
    Mph,
    // Data (base: kilobyte, binary 1024)
    Kb,
    Mb,
    Gb,
    Tb,
    // Time (base: second)
    Sec,
    Min,
    Hr,
    Day,
    Wk,
    // Area (base: square meter)
    SqM,
    SqKm,
    SqFt,
    Acre,
    Ha,
}

impl Unit {
    pub const fn category(self) -> Category {
        use Unit::*;
        match self {
            Mm | Cm | M | Km | In | Ft | Yd | Mi => Category::Length,
            Mg | G | Kg | Oz | Lb | St => Category::Weight,
            C | F | K => Category::Temp,
            Ml | L | FlOz | Cup | Gal => Category::Volume,
            Ms | Kmh | Mph => Category::Speed,
            Kb | Mb | Gb | Tb => Category::Data,
            Sec | Min | Hr | Day | Wk => Category::Time,
            SqM | SqKm | SqFt | Acre | Ha => Category::Area,
        }
    }

    pub fn symbol(self) -> &'static str {
        use Unit::*;
        match self {
            Mm => "mm",
            Cm => "cm",
            M => "m",
            Km => "km",
            In => "in",
            Ft => "ft",
            Yd => "yd",
            Mi => "mi",
            Mg => "mg",
            G => "g",
            Kg => "kg",
            Oz => "oz",
            Lb => "lb",
            St => "st",
            C => "°C",
            F => "°F",
            K => "K",
            Ml => "ml",
            L => "L",
            FlOz => "fl oz",
            Cup => "cup",
            Gal => "gal",
            Ms => "m/s",
            Kmh => "km/h",
            Mph => "mph",
            Kb => "KB",
            Mb => "MB",
            Gb => "GB",
            Tb => "TB",
            Sec => "s",
            Min => "min",
            Hr => "h",
            Day => "d",
            Wk => "wk",
            SqM => "m²",
            SqKm => "km²",
            SqFt => "ft²",
            Acre => "ac",
            Ha => "ha",
        }
    }

    pub fn counterpart(self) -> Unit {
        use Unit::*;
        match self {
            Mm | Cm => In,
            M => Ft,
            Km => Mi,
            In => Cm,
            Ft | Yd => M,
            Mi => Km,
            Mg => G,
            G => Oz,
            Kg => Lb,
            Oz => G,
            Lb | St => Kg,
            C | K => F,
            F => C,
            Ml | Cup => FlOz,
            L => Gal,
            FlOz => Ml,
            Gal => L,
            Ms | Mph => Kmh,
            Kmh => Mph,
            Kb => Mb,
            Mb => Gb,
            Gb => Mb,
            Tb => Gb,
            Sec => Min,
            Min => Hr,
            Hr => Min,
            Day => Hr,
            Wk => Day,
            SqM | Ha => SqFt,
            SqKm => Acre,
            SqFt => SqM,
            Acre => Ha,
        }
    }

    pub fn parse(raw: &str) -> Option<Unit> {
        let s = raw.trim().trim_start_matches('°').to_ascii_lowercase();
        use Unit::*;
        Some(match s.as_str() {
            "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => Mm,
            "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Cm,
            "m" | "meter" | "meters" | "metre" | "metres" => M,
            "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Km,
            "in" | "inch" | "inches" | "\"" => In,
            "ft" | "foot" | "feet" | "'" => Ft,
            "yd" | "yard" | "yards" => Yd,
            "mi" | "mile" | "miles" => Mi,

            "mg" | "milligram" | "milligrams" => Mg,
            "g" | "gram" | "grams" => G,
            "kg" | "kilogram" | "kilograms" | "kilo" | "kilos" => Kg,
            "oz" | "ounce" | "ounces" => Oz,
            "lb" | "lbs" | "pound" | "pounds" => Lb,
            "st" | "stone" | "stones" => St,

            "c" | "celsius" | "centigrade" => C,
            "f" | "fahrenheit" => F,
            "k" | "kelvin" => K,

            "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => Ml,
            "l" | "liter" | "liters" | "litre" | "litres" => L,
            "floz" | "fl oz" | "fl.oz" | "fl. oz" => FlOz,
            "cup" | "cups" => Cup,
            "gal" | "gallon" | "gallons" => Gal,

            "m/s" | "mps" => Ms,
            "km/h" | "kmh" | "kph" => Kmh,
            "mph" => Mph,

            "kb" => Kb,
            "mb" => Mb,
            "gb" => Gb,
            "tb" => Tb,

            "s" | "sec" | "secs" | "second" | "seconds" => Sec,
            "min" | "mins" | "minute" | "minutes" => Min,
            "h" | "hr" | "hrs" | "hour" | "hours" => Hr,
            "d" | "day" | "days" => Day,
            "wk" | "wks" | "week" | "weeks" => Wk,

            "m2" | "m²" | "sqm" | "sq m" => SqM,
            "km2" | "km²" | "sqkm" | "sq km" => SqKm,
            "ft2" | "ft²" | "sqft" | "sq ft" => SqFt,
            "ac" | "acre" | "acres" => Acre,
            "ha" | "hectare" | "hectares" => Ha,
            _ => return None,
        })
    }

    fn factor(self) -> f64 {
        use Unit::*;
        match self {
            Mm => 0.001,
            Cm => 0.01,
            M => 1.0,
            Km => 1000.0,
            In => 0.0254,
            Ft => 0.3048,
            Yd => 0.9144,
            Mi => 1609.344,

            Mg => 0.001,
            G => 1.0,
            Kg => 1000.0,
            Oz => 28.349_523_125,
            Lb => 453.592_37,
            St => 6_350.293_18,

            Ml => 1.0,
            L => 1000.0,
            FlOz => 29.573_529_562_5,
            Cup => 236.588_236_5,
            Gal => 3_785.411_784,

            Ms => 1.0,
            Kmh => 1.0 / 3.6,
            Mph => 0.447_04,

            Kb => 1.0,
            Mb => 1024.0,
            Gb => 1024.0 * 1024.0,
            Tb => 1024.0 * 1024.0 * 1024.0,

            Sec => 1.0,
            Min => 60.0,
            Hr => 3600.0,
            Day => 86_400.0,
            Wk => 604_800.0,

            SqM => 1.0,
            SqKm => 1_000_000.0,
            SqFt => 0.092_903_04,
            Acre => 4_046.856_422_4,
            Ha => 10_000.0,

            C | F | K => 1.0,
        }
    }

    pub fn convert(self, v: f64, to: Unit) -> Option<f64> {
        if self.category() != to.category() || !v.is_finite() {
            return None;
        }
        let out = if self.category() == Category::Temp {
            let c = match self {
                Unit::C => v,
                Unit::F => (v - 32.0) * 5.0 / 9.0,
                Unit::K => v - 273.15,
                _ => unreachable!(),
            };
            match to {
                Unit::C => c,
                Unit::F => c * 9.0 / 5.0 + 32.0,
                Unit::K => c + 273.15,
                _ => unreachable!(),
            }
        } else {
            v * self.factor() / to.factor()
        };
        out.is_finite().then_some(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conversion {
    pub value: f64,
    pub from: Unit,
    pub to: Unit,
    pub result: f64,
}

impl Conversion {
    pub fn lhs(&self) -> String {
        format!("{} {}", format_num(self.value), self.from.symbol())
    }
    pub fn rhs(&self) -> String {
        format!("{} {}", format_num(self.result), self.to.symbol())
    }
    pub fn equation(&self) -> String {
        format!("{} = {}", self.lhs(), self.rhs())
    }
}

/// Presets cycled by the Tools Convert pills (`km↔mi`, `kg↔lb`, `°C↔°F`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preset {
    pub kind: u8,
    pub reversed: bool,
}

impl Preset {
    pub const LABELS: [&'static str; 3] = ["km↔mi", "kg↔lb", "°C↔°F"];

    pub fn units(self) -> (Unit, Unit) {
        let (a, b) = match self.kind % 3 {
            0 => (Unit::Km, Unit::Mi),
            1 => (Unit::Kg, Unit::Lb),
            _ => (Unit::C, Unit::F),
        };
        if self.reversed { (b, a) } else { (a, b) }
    }

    pub fn default_value(self) -> f64 {
        match (self.kind % 3, self.reversed) {
            (2, false) => 20.0,
            (2, true) => 68.0,
            _ => 1.0,
        }
    }

    pub fn select(&mut self, kind: u8) {
        let kind = kind % 3;
        if self.kind == kind {
            self.reversed = !self.reversed;
        } else {
            self.kind = kind;
            self.reversed = false;
        }
    }
}

/// Format a converted value cleanly up to 6 decimal places (e.g. `0.621371`).
pub fn format_num(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let rounded = (v * 1_000_000.0).round() / 1_000_000.0;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    if (rounded - rounded.trunc()).abs() < 1e-9 && rounded.abs() < 1e15 {
        return format!("{}", rounded as i64);
    }
    let s = format!("{rounded:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0" } else { s }.to_string()
}

/// Parse a leading number and return `(value, remainder)`.
fn parse_number(src: &str) -> Option<(f64, &str)> {
    let s = src.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }
    let start_digits = i;
    let mut saw_digit = false;
    let mut saw_dot = false;
    while i < bytes.len() {
        match bytes[i] {
            b'0'..=b'9' => {
                saw_digit = true;
                i += 1;
            }
            b'.' if !saw_dot => {
                saw_dot = true;
                i += 1;
            }
            b',' if !saw_dot && saw_digit => {
                // Allow either decimal comma (e.g. "1,5 km") or thousands comma ("1,000 m").
                i += 1;
            }
            _ => break,
        }
    }
    if !saw_digit {
        return None;
    }
    let num_str = &s[..i];
    let normalized = if num_str.contains(',') && !num_str.contains('.') {
        let parts: Vec<&str> = num_str[start_digits..].split(',').collect();
        if parts.len() > 1 && parts[1..].iter().all(|p| p.len() == 3) {
            num_str.replace(',', "")
        } else {
            num_str.replace(',', ".")
        }
    } else {
        num_str.replace(',', "")
    };
    let val = normalized.parse::<f64>().ok()?;
    val.is_finite().then_some((val, &s[i..]))
}

/// Parse a unit conversion query such as `"1 km"`, `"72 f to c"`, `"5 lb in kg"`, or `"100 cm -> in"`.
pub fn eval(query: &str) -> Option<Conversion> {
    let (value, rest) = parse_number(query)?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    let (from, to) = parse_units(rest)?;
    let result = from.convert(value, to)?;
    Some(Conversion { value, from, to, result })
}

/// Evaluate `query` if it names units, convert a bare number using `preset`, or show the preset's
/// live reference conversion when `query` is empty.
pub fn eval_with_preset(query: &str, preset: Preset) -> Option<Conversion> {
    let trimmed = query.trim();
    let (p_from, p_to) = preset.units();
    if trimmed.is_empty() {
        let value = preset.default_value();
        let result = p_from.convert(value, p_to)?;
        return Some(Conversion { value, from: p_from, to: p_to, result });
    }
    if let Some(conv) = eval(trimmed) {
        return Some(conv);
    }
    if let Some((value, rest)) = parse_number(trimmed) {
        if rest.trim().is_empty() {
            let result = p_from.convert(value, p_to)?;
            return Some(Conversion { value, from: p_from, to: p_to, result });
        }
    }
    None
}

fn parse_units(rest: &str) -> Option<(Unit, Unit)> {
    // Check explicit separators first: "km to mi", "f in c", "kg -> lb", "c => f", "km = mi".
    let lower = rest.to_ascii_lowercase();
    for sep in [" into ", " to ", " in ", "->", "=>", "="] {
        if let Some(pos) = lower.find(sep) {
            let a = &rest[..pos];
            let b = &rest[pos + sep.len()..];
            if let (Some(from), Some(to)) = (Unit::parse(a), Unit::parse(b)) {
                return (from.category() == to.category()).then_some((from, to));
            }
        }
    }
    // Single unit ("1 km", "72 °f", "250 fl oz").
    if let Some(from) = Unit::parse(rest) {
        return Some((from, from.counterpart()));
    }
    // Two whitespace-separated units without keyword ("10 km mi", "72 f c", "500 ml fl oz").
    let mut split_at = rest.find(char::is_whitespace)?;
    while split_at < rest.len() {
        let left = rest[..split_at].trim();
        let right = rest[split_at..].trim();
        if let (Some(from), Some(to)) = (Unit::parse(left), Unit::parse(right)) {
            if from.category() == to.category() {
                return Some((from, to));
            }
        }
        let next = rest[split_at + 1..].find(char::is_whitespace)?;
        split_at += 1 + next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_default_and_core_conversions() {
        let km = eval("1 km").unwrap();
        assert_eq!(km.equation(), "1 km = 0.621371 mi");

        assert_eq!(eval("1 km to mi").unwrap().rhs(), "0.621371 mi");
        assert_eq!(eval("100 cm to in").unwrap().rhs(), "39.370079 in");
        assert_eq!(eval("1 m in ft").unwrap().rhs(), "3.28084 ft");
        assert_eq!(eval("1 kg").unwrap().rhs(), "2.204623 lb");
        assert_eq!(eval("10 lb to kg").unwrap().rhs(), "4.535924 kg");
        assert_eq!(eval("0 c").unwrap().rhs(), "32 °F");
        assert_eq!(eval("100 °C to °F").unwrap().rhs(), "212 °F");
        assert_eq!(eval("-40 f to c").unwrap().rhs(), "-40 °C");
        assert_eq!(eval("273.15 k to c").unwrap().rhs(), "0 °C");
        assert_eq!(eval("100 km/h").unwrap().rhs(), "62.137119 mph");
        assert_eq!(eval("1 gb to mb").unwrap().rhs(), "1024 MB");
        assert_eq!(eval("100 ml fl oz").unwrap().rhs(), "3.381402 fl oz");
        assert_eq!(eval("2 hr to min").unwrap().rhs(), "120 min");
        assert_eq!(eval("100 m2 to ft2").unwrap().rhs(), "1076.391042 ft²");
        assert_eq!(Category::ALL.len(), 8);
        for cat in Category::ALL {
            let (a, b) = cat.default_pair();
            assert_eq!(a.category(), cat);
            assert_eq!(b.category(), cat);
            assert!(a.convert(1.0, b).is_some());
        }
    }

    #[test]
    fn rejects_mismatched_or_invalid_queries() {
        for bad in ["", "   ", "hello", "10", "10 km to kg", "5 c to mi", "100 foo to bar", "km to mi"] {
            assert_eq!(eval(bad), None, "{bad}");
        }
    }

    #[test]
    fn preset_handles_empty_bare_numbers_and_direction_flip() {
        let mut p = Preset::default();
        assert_eq!(eval_with_preset("", p).unwrap().equation(), "1 km = 0.621371 mi");
        assert_eq!(eval_with_preset("10", p).unwrap().equation(), "10 km = 6.213712 mi");
        // Clicking the same preset flips direction.
        p.select(0);
        assert!(p.reversed);
        assert_eq!(eval_with_preset("1", p).unwrap().equation(), "1 mi = 1.609344 km");
        // Explicit unit in query overrides preset.
        assert_eq!(eval_with_preset("32 f", p).unwrap().equation(), "32 °F = 0 °C");
        // Switch to temperature preset.
        p.select(2);
        assert!(!p.reversed);
        assert_eq!(eval_with_preset("", p).unwrap().equation(), "20 °C = 68 °F");
    }
}
