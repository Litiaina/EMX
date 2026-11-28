use super::{import_parser::Cell, schema::FieldDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub column: u32,
    pub key: String,
    #[serde(default)]
    pub fill_down: bool,
    #[serde(default)]
    pub date_format: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub index: u32,
    pub header_row: u32,
    pub first_data_row: u32,
    pub columns: Vec<Column>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    pub sheets: Vec<Mapping>,
}

pub(crate) fn writable(field: &FieldDefinition) -> bool {
    field.active
        && !matches!(
            field.field_type.as_str(),
            "attachments" | "auto_number" | "formula" | "lookup" | "rollup"
        )
}
pub(crate) fn convert(cell: &Cell, field: &FieldDefinition, format: &str) -> Result<Value, String> {
    if cell.kind == "error" {
        return Err(cell.text.clone());
    }
    let text = cell.text.trim();
    if text.is_empty() {
        return Ok(Value::Null);
    }
    match field.field_type.as_str() {
        "date" => {
            let fmt = if cell.kind == "date" {
                "%Y-%m-%d"
            } else {
                match format {
                    "dmy" => "%d/%m/%Y",
                    "mdy" => "%m/%d/%Y",
                    "mdy-short-dot" => "%m.%d.%y",
                    "month-long" => "%B %d %Y",
                    "month-short" => "%b %d,%Y",
                    _ => "%Y-%m-%d",
                }
            };
            let text = if cell.kind == "date" {
                text.get(..10).unwrap_or(text)
            } else {
                text
            };
            chrono::NaiveDate::parse_from_str(text,fmt).map(|d|json!(d.to_string())).map_err(|_|format!("Invalid date '{text}'. Choose the matching date format or correct this row."))
        }
        "boolean" => match text.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => Ok(json!(true)),
            "false" | "no" | "0" => Ok(json!(false)),
            _ => Err("Use Yes/No, True/False or 1/0.".into()),
        },
        "select" => {
            let options: Vec<&str> = field.config["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if let Some(exact) = options.iter().find(|o| **o == text) {
                return Ok(json!(exact));
            }
            let matches: Vec<&str> = options
                .into_iter()
                .filter(|o| o.eq_ignore_ascii_case(text))
                .collect();
            match matches.as_slice() {
                [only] => Ok(json!(only)),
                [] => Err(format!(
                    "Unknown choice '{text}'. Use one of this field's configured values or correct the row after importing."
                )),
                _ => Err(
                    "This choice matches multiple configured values. Use their exact spelling."
                        .into(),
                ),
            }
        }
        "relationship" => {
            if field.config["multiple"] == true {
                serde_json::from_str(text).map_err(|_| {
                    "Use a JSON array of MX record IDs for a multiple relationship.".into()
                })
            } else {
                Ok(json!(text))
            }
        }
        _ => Ok(json!(cell.text)),
    }
}
