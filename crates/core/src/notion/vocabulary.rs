//! The names Notion and Mnemo use for the same field types, colours, formats and filters. Both
//! directions read these tables.

/// Notion's type, Mnemo's type and the name of an unnamed field. Notion's other types become text.
const TYPES: [(&str, &str, &str); 13] = [
    ("title", "title", "Name"),
    ("rich_text", "text", "Text"),
    ("number", "number", "Number"),
    ("select", "select", "Select"),
    ("multi_select", "multi", "Multi-select"),
    ("status", "status", "Status"),
    ("date", "date", "Date"),
    ("checkbox", "check", "Checkbox"),
    ("url", "url", "URL"),
    ("email", "email", "Email"),
    ("phone_number", "phone", "Phone"),
    ("created_time", "created", "Created"),
    ("last_edited_time", "edited", "Edited"),
];

pub fn mnemo_type(notion: &str) -> Option<&'static str> {
    TYPES.iter().find(|(name, ..)| *name == notion).map(|(_, mnemo, _)| *mnemo)
}

pub fn notion_type(mnemo: &str) -> Option<&'static str> {
    TYPES.iter().find(|(_, name, _)| *name == mnemo).map(|(notion, ..)| *notion)
}

pub fn type_label(mnemo: &str) -> &'static str {
    TYPES.iter().find(|(_, name, _)| *name == mnemo).map_or("Text", |(.., label)| *label)
}

/// Notion's option colour and Mnemo's tint. Back to Notion, the first match counts.
const TINTS: [(&str, &str); 9] = [
    ("gray", "grey"),
    ("yellow", "amber"),
    ("orange", "amber"),
    ("brown", "amber"),
    ("green", "green"),
    ("blue", "blue"),
    ("purple", "violet"),
    ("pink", "pink"),
    ("red", "red"),
];

pub fn tint(color: &str) -> Option<&'static str> {
    TINTS.iter().find(|(notion, _)| *notion == color).map(|(_, tint)| *tint)
}

pub fn option_color(tint: &str) -> &'static str {
    match tint {
        "teal" => "green",
        _ => TINTS.iter().find(|(_, mnemo)| *mnemo == tint).map_or("default", |(notion, _)| *notion),
    }
}

/// Mnemo's status groups with the names Notion gives them, in Notion's order.
pub const STATUS_GROUPS: [(&str, &str); 3] = [("todo", "To-do"), ("doing", "In progress"), ("done", "Complete")];

const CURRENCIES: [(&str, &str); 41] = [
    ("dollar", "USD"),
    ("australian_dollar", "AUD"),
    ("canadian_dollar", "CAD"),
    ("singapore_dollar", "SGD"),
    ("euro", "EUR"),
    ("pound", "GBP"),
    ("yen", "JPY"),
    ("ruble", "RUB"),
    ("rupee", "INR"),
    ("won", "KRW"),
    ("yuan", "CNY"),
    ("real", "BRL"),
    ("lira", "TRY"),
    ("rupiah", "IDR"),
    ("franc", "CHF"),
    ("hong_kong_dollar", "HKD"),
    ("new_zealand_dollar", "NZD"),
    ("krona", "SEK"),
    ("norwegian_krone", "NOK"),
    ("mexican_peso", "MXN"),
    ("rand", "ZAR"),
    ("new_taiwan_dollar", "TWD"),
    ("danish_krone", "DKK"),
    ("zloty", "PLN"),
    ("baht", "THB"),
    ("forint", "HUF"),
    ("koruna", "CZK"),
    ("shekel", "ILS"),
    ("chilean_peso", "CLP"),
    ("philippine_peso", "PHP"),
    ("dirham", "AED"),
    ("colombian_peso", "COP"),
    ("riyal", "SAR"),
    ("ringgit", "MYR"),
    ("leu", "RON"),
    ("argentine_peso", "ARS"),
    ("uruguayan_peso", "UYU"),
    ("peruvian_sol", "PEN"),
    ("vietnamese_dong", "VND"),
    ("pakistani_rupee", "PKR"),
    ("nigerian_naira", "NGN"),
];

pub fn currency_code(format: &str) -> Option<&'static str> {
    CURRENCIES.iter().find(|(name, _)| *name == format).map(|(_, code)| *code)
}

pub fn currency_format(code: &str) -> Option<&'static str> {
    CURRENCIES.iter().find(|(_, name)| *name == code).map(|(format, _)| *format)
}

/// Conditions that take no value.
pub const EMPTINESS: [&str; 2] = ["is_empty", "is_not_empty"];

type Conditions = &'static [(&'static str, &'static str)];

/// The filter conditions of a Mnemo type, as Mnemo's name and Notion's.
pub fn conditions(mnemo: &str) -> Conditions {
    match mnemo {
        "number" => &[
            ("is", "equals"),
            ("is_not", "does_not_equal"),
            ("gt", "greater_than"),
            ("lt", "less_than"),
            ("gte", "greater_than_or_equal_to"),
            ("lte", "less_than_or_equal_to"),
        ],
        "select" | "status" | "check" => &[("is", "equals"), ("is_not", "does_not_equal")],
        "multi" => &[("contains", "contains"), ("does_not_contain", "does_not_contain")],
        "date" | "created" | "edited" => &[
            ("is", "equals"),
            ("before", "before"),
            ("after", "after"),
            ("on_or_before", "on_or_before"),
            ("on_or_after", "on_or_after"),
        ],
        _ => &[
            ("contains", "contains"),
            ("does_not_contain", "does_not_contain"),
            ("is", "equals"),
            ("is_not", "does_not_equal"),
            ("starts_with", "starts_with"),
            ("ends_with", "ends_with"),
        ],
    }
}
