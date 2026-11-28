//! Persistent record links, not edit sessions. Values participate in normal
//! record revisions; the indexed edges enforce referential integrity.
#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use super::schema::FieldDefinition;
#[cfg(test)]
use super::schema::load_module_fields_initialized_db;
#[cfg(test)]
use crate::api::modules::module_can_for_user_initialized;
use rusqlite::Connection;
#[cfg(test)]
use rusqlite::params;
use serde_json::{Value, json};
use uuid::Uuid;

fn invalid(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(message.into())
}
pub(crate) fn computed(kind: &str) -> bool {
    matches!(kind, "lookup" | "rollup")
}

pub(crate) fn config(kind: &str, value: &Value) -> Result<Value, String> {
    let required = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| match key {
                "target_module_uid" => {
                    "Choose a module in ‘Linked module’ for this relationship field.".to_string()
                }
                "label_field" => {
                    "Choose a field in ‘Display field’ from the linked module.".to_string()
                }
                "relationship_field" => format!(
                    "Choose a field in ‘Relationship’ before configuring this {kind} field."
                ),
                _ => format!("Complete the {kind} field configuration."),
            })
    };
    if kind == "relationship" {
        let module = required("target_module_uid")?;
        let label = required("label_field")?;
        let mappings = value.get("auto_fill").cloned().unwrap_or_else(|| json!([]));
        let Some(items) = mappings.as_array() else {
            return Err("Auto-fill must be a list of field mappings.".into());
        };
        if items.len() > 64 {
            return Err("Configure at most 64 auto-fill mappings.".into());
        }
        let mut destinations = BTreeSet::new();
        for item in items {
            for key in ["source_field", "target_field"] {
                if item
                    .get(key)
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.trim().is_empty())
                {
                    return Err("Choose both a linked source field and a field to fill.".into());
                }
            }
            if !destinations.insert(item["target_field"].as_str().unwrap()) {
                return Err("Each destination field can only be filled once.".into());
            }
        }
        if !items.is_empty() && value.get("multiple") == Some(&Value::Bool(true)) {
            return Err(
                "Auto-fill requires a single linked record, not multiple selections.".into(),
            );
        }
        Ok(
            json!({"target_module_uid":module,"label_field":label,"multiple":value.get("multiple").and_then(Value::as_bool).unwrap_or(false),"on_delete":"restrict","auto_fill":mappings}),
        )
    } else {
        if kind == "rollup" && value["direction"] == "incoming" {
            let source = required("source_module_uid")?;
            let relation = required("relationship_field")?;
            let function = value["function"].as_str().unwrap_or("sum");
            let target = value["target_field"].as_str().unwrap_or("");
            if !matches!(function, "count" | "sum" | "average" | "min" | "max")
                || (function != "count" && target.is_empty())
            {
                return Err("Choose a calculation and a numeric source field.".into());
            }
            return Ok(
                json!({"direction":"incoming","source_module_uid":source,"relationship_field":relation,"target_field":target,"function":function,"filter":value.get("filter").cloned().unwrap_or(Value::Null)}),
            );
        }
        let relationship = required("relationship_field")?;
        let target = value
            .get("target_field")
            .and_then(Value::as_str)
            .unwrap_or("");
        let function = value
            .get("function")
            .and_then(Value::as_str)
            .unwrap_or("sum");
        if kind == "lookup" && target.is_empty() {
            return Err("Choose the field to look up.".into());
        }
        if kind == "rollup"
            && (!matches!(function, "count" | "sum" | "average" | "min" | "max")
                || (function != "count" && target.is_empty()))
        {
            return Err("Choose count, sum, average, min, or max and a numeric field.".into());
        }
        Ok(json!({"relationship_field":relationship,"target_field":target,"function":function}))
    }
}

/// Backend-independent validation. Database implementations retain their own
/// read errors; validation failures keep the existing messages and field rules.
pub(crate) trait ConfigurationError {
    fn configuration(message: impl Into<String>) -> Self;
}
impl ConfigurationError for rusqlite::Error {
    fn configuration(message: impl Into<String>) -> Self {
        invalid(message)
    }
}
impl ConfigurationError for String {
    fn configuration(message: impl Into<String>) -> Self {
        message.into()
    }
}
pub(crate) trait FieldSchema {
    type Error: ConfigurationError;
    fn active(&self, module: &str) -> Result<bool, Self::Error>;
    fn fields(&self, module: &str) -> Result<Vec<FieldDefinition>, Self::Error>;
}
#[cfg(test)]
struct SqliteFieldSchema<'a>(&'a Connection);
#[cfg(test)]
impl FieldSchema for SqliteFieldSchema<'_> {
    type Error = rusqlite::Error;
    fn active(&self, module: &str) -> rusqlite::Result<bool> {
        self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM mx_modules WHERE uid=?1 AND active=1)",
            [module],
            |r| r.get(0),
        )
    }
    fn fields(&self, module: &str) -> rusqlite::Result<Vec<FieldDefinition>> {
        load_module_fields_initialized_db(self.0, module, false)
    }
}
#[cfg(test)]
pub(crate) fn validate_config(
    c: &Connection,
    module: &str,
    field_key: &str,
    kind: &str,
    config: &Value,
) -> rusqlite::Result<()> {
    validate_catalog(&SqliteFieldSchema(c), module, field_key, kind, config)
}

pub(crate) fn validate_catalog<C: FieldSchema>(
    c: &C,
    module: &str,
    field_key: &str,
    kind: &str,
    config: &Value,
) -> Result<(), C::Error> {
    if kind == "rollup" && config["direction"] == "incoming" {
        let source = config["source_module_uid"].as_str().unwrap_or("");
        if !c.active(source)? {
            return Err(C::Error::configuration(
                "MX_CONFIG:The incoming aggregate's source module is unavailable. Choose an active source module.",
            ));
        }
        let source_fields = c.fields(source)?;
        let relation=source_fields.iter().find(|f|f.field_type=="relationship"&&f.key==config["relationship_field"].as_str().unwrap_or("")&&f.config["target_module_uid"]==module).ok_or_else(||C::Error::configuration("MX_CONFIG:Choose a relationship in the source module that links back to this module."))?;
        if config["function"] != "count" {
            let target = source_fields
                .iter()
                .find(|f| f.key == config["target_field"].as_str().unwrap_or(""))
                .ok_or_else(|| {
                    C::Error::configuration("MX_CONFIG:Choose an active numeric source field.")
                })?;
            if !super::calculated::numeric(target)
                || super::calculated::live(target, &source_fields)
                || target.field_type == "select"
            {
                return Err(C::Error::configuration(
                    "MX_CONFIG:Aggregate a saved numeric field or a numeric formula using local values; live linked calculations cannot be aggregated recursively.",
                ));
            }
        }
        if !config["filter"].is_null() {
            super::form_rules::validate_filter(&config["filter"], &source_fields)
                .map_err(|e| C::Error::configuration(format!("MX_CONFIG:{e}")))?;
        }
        let _ = relation;
        return Ok(());
    }
    if kind == "relationship" {
        let target = config["target_module_uid"].as_str().unwrap_or("");
        let valid: bool = c.active(target)?;
        if !valid {
            return Err(C::Error::configuration(
                "MX_CONFIG:The selected linked module is unavailable or archived. Choose an active module in ‘Linked module’.",
            ));
        }
        let label = config["label_field"].as_str().unwrap_or("");
        let fields = c.fields(target)?;
        if !fields.iter().any(|f| {
            f.key == label
                && !matches!(
                    f.field_type.as_str(),
                    "attachments" | "relationship" | "lookup" | "rollup"
                )
        }) {
            return Err(C::Error::configuration(
                "MX_CONFIG:The selected display field is unavailable. Choose an active display field in ‘Display field’ from the linked module.",
            ));
        }
        let local = c.fields(module)?;
        for mapping in config["auto_fill"].as_array().into_iter().flatten() {
            let source = fields
                .iter()
                .find(|f| Some(f.key.as_str()) == mapping["source_field"].as_str())
                .ok_or_else(|| {
                    C::Error::configuration("MX_CONFIG:Choose an active linked source field.")
                })?;
            let destination = local
                .iter()
                .find(|f| Some(f.key.as_str()) == mapping["target_field"].as_str())
                .ok_or_else(|| {
                    C::Error::configuration(
                        "MX_CONFIG:Choose an existing active field to fill in this module.",
                    )
                })?;
            let source_kind =
                if source.field_type == "formula" && super::calculated::text(&source.config) {
                    "text"
                } else {
                    &source.field_type
                };
            if !compatible(source_kind, &destination.field_type) {
                return Err(C::Error::configuration(
                    "MX_CONFIG:Auto-fill fields must have compatible types. Calculated fields, links and attachments cannot be filled.",
                ));
            }
            if local.iter().any(|f| {
                f.field_type == "relationship"
                    && f.key != field_key
                    && f.config["auto_fill"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|m| m["target_field"] == mapping["target_field"])
            }) {
                return Err(C::Error::configuration(
                    "MX_CONFIG:This destination is already filled by another relationship.",
                ));
            }
        }
    } else if computed(kind) {
        let fields = c.fields(module)?;
        let relationship = fields
            .iter()
            .find(|f| {
                f.key == config["relationship_field"].as_str().unwrap_or("")
                    && f.field_type == "relationship"
            })
            .ok_or_else(|| {
                C::Error::configuration(
                    "MX_CONFIG:Choose an active relationship field in this module.",
                )
            })?;
        let target = relationship.config["target_module_uid"]
            .as_str()
            .unwrap_or("");
        let targets = c.fields(target)?;
        let key = config["target_field"].as_str().unwrap_or("");
        if kind == "rollup" && config["function"] == "count" {
            return Ok(());
        }
        let field = targets.iter().find(|f| f.key == key).ok_or_else(|| {
            C::Error::configuration("MX_CONFIG:Choose an active field in the linked module.")
        })?;
        if matches!(
            field.field_type.as_str(),
            "attachments" | "relationship" | "lookup" | "rollup"
        ) || (kind == "rollup"
            && !matches!(
                field.field_type.as_str(),
                "integer" | "decimal" | "auto_number" | "formula"
            ))
        {
            return Err(C::Error::configuration(
                "MX_CONFIG:Unsupported lookup or nonnumeric rollup target.",
            ));
        }
    }
    Ok(())
}

fn compatible(source: &str, target: &str) -> bool {
    match target {
        "text" | "long_text" | "select" => matches!(source, "text" | "long_text" | "select"),
        "integer" => matches!(source, "integer" | "auto_number"),
        "decimal" => matches!(source, "integer" | "auto_number" | "decimal" | "formula"),
        "date" => source == "date",
        "boolean" => source == "boolean",
        _ => false,
    }
}

// Copies are ordinary record values. No edit sessions or extra version store.
#[cfg(test)]
fn mapped_values(
    c: &Connection,
    fields: &[FieldDefinition],
    field: &FieldDefinition,
    value: &Value,
    explicit: &BTreeMap<String, Value>,
    actor: &str,
) -> rusqlite::Result<BTreeMap<String, Value>> {
    let mappings = field.config["auto_fill"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if mappings.is_empty() {
        return Ok(BTreeMap::new());
    }
    validate_config(
        c,
        &c.query_row(
            "SELECT module_uid FROM mx_fields WHERE uid=?1",
            [&field.uid],
            |r| r.get::<_, String>(0),
        )?,
        &field.key,
        "relationship",
        &field.config,
    )?;
    let linked = ids(value);
    let source_values = if let Some(id) = linked.first() {
        let target = field.config["target_module_uid"].as_str().unwrap_or("");
        let source_fields = load_module_fields_initialized_db(c, target, false)?;
        let level = super::privacy::level(c, actor)?;
        let hidden = super::privacy::restricted(
            &source_fields,
            super::privacy::creator(c, id)?.as_deref() == Some(actor),
            level,
        );
        if mappings.iter().any(|mapping| {
            mapping["source_field"]
                .as_str()
                .is_some_and(|key| hidden.contains(key))
        }) {
            return Err(invalid(
                "Access to an automatic source value is restricted. No values were copied.",
            ));
        }
        let mut values = super::records::load_record_values(c, std::slice::from_ref(id))?
            .remove(id)
            .unwrap_or_default();
        super::records::calculate_formula_json_values(&source_fields, &mut values)
            .map_err(invalid)?;
        values
    } else {
        BTreeMap::new()
    };
    let mut result = BTreeMap::new();
    for mapping in mappings {
        let key = mapping["target_field"].as_str().unwrap_or("");
        if explicit.contains_key(key) {
            continue;
        }
        let destination = fields
            .iter()
            .find(|f| f.key == key)
            .ok_or_else(|| invalid("Refresh this module's auto-fill configuration."))?;
        let value = source_values
            .get(mapping["source_field"].as_str().unwrap_or(""))
            .cloned()
            .unwrap_or(Value::Null);
        super::records::validate_autofill_value(destination, &value).map_err(invalid)?;
        result.insert(key.to_owned(), value);
    }
    Ok(result)
}

#[cfg(test)]
pub(crate) fn fill_missing(
    c: &Connection,
    fields: &[FieldDefinition],
    changes: &mut BTreeMap<String, Value>,
    actor: &str,
) -> rusqlite::Result<()> {
    validate_selection(c, fields, changes, actor)?;
    let mut fills = BTreeMap::new();
    for field in fields.iter().filter(|f| f.field_type == "relationship") {
        if let Some(value) = changes.get(&field.key) {
            // Explicitly supplied destination values are intentional overrides.
            if field.config["auto_fill"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|m| changes.contains_key(m["target_field"].as_str().unwrap_or("")))
            {
                continue;
            }
            fills.extend(mapped_values(c, fields, field, value, changes, actor)?);
        }
    }
    for (key, value) in fills {
        changes.entry(key).or_insert(value);
    }
    Ok(())
}

pub(crate) fn normalize(field: &FieldDefinition, value: &Value) -> Result<Option<String>, String> {
    let multiple = field.config["multiple"].as_bool().unwrap_or(false);
    let mut ids = if value.is_null() || value.as_str() == Some("") {
        vec![]
    } else if multiple {
        value
            .as_array()
            .ok_or_else(|| format!("{} must contain record selections.", field.label))?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "Select valid records.".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        vec![
            value
                .as_str()
                .ok_or_else(|| "Select a record.".to_string())?
                .to_owned(),
        ]
    };
    if ids.len() > 100 {
        return Err("Select at most 100 linked records per field.".into());
    }
    for id in &ids {
        if Uuid::parse_str(id).is_err() {
            return Err("Select a valid record, not a typed label.".into());
        }
    }
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        Ok(None)
    } else if multiple {
        Ok(Some(json!(ids).to_string()))
    } else {
        Ok(ids.pop())
    }
}
pub(crate) fn ids(value: &Value) -> Vec<String> {
    if let Some(items) = value.as_array() {
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    } else {
        value
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_owned()])
            .unwrap_or_default()
    }
}

pub(crate) fn ensure(c: &Connection) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(c) {
        return Ok(());
    }
    c.execute_batch(r#"
      CREATE TABLE IF NOT EXISTS mx_record_links (
        record_uid TEXT NOT NULL REFERENCES mx_records(uid) ON DELETE CASCADE,
        field_uid TEXT NOT NULL REFERENCES mx_fields(uid) ON DELETE CASCADE,
        target_uid TEXT NOT NULL REFERENCES mx_records(uid) ON DELETE RESTRICT,
        PRIMARY KEY(record_uid,field_uid,target_uid));
      CREATE INDEX IF NOT EXISTS mx_record_links_target ON mx_record_links(target_uid,field_uid,record_uid);
      CREATE TRIGGER IF NOT EXISTS mx_link_insert AFTER INSERT ON mx_record_values
      WHEN (SELECT field_type FROM mx_fields WHERE uid=NEW.field_uid)='relationship' BEGIN
        SELECT CASE WHEN EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(NEW.value_text) THEN NEW.value_text ELSE json_array(NEW.value_text) END) j
          WHERE NOT EXISTS(SELECT 1 FROM mx_records r JOIN mx_fields f ON f.uid=NEW.field_uid WHERE r.uid=j.value AND r.deleted_at IS NULL AND r.module_uid=json_extract(f.config_json,'$.target_module_uid')))
          THEN RAISE(ABORT,'Linked record is unavailable or belongs to another module.') END;
        INSERT INTO mx_record_links SELECT NEW.record_uid,NEW.field_uid,value FROM json_each(CASE WHEN json_valid(NEW.value_text) THEN NEW.value_text ELSE json_array(NEW.value_text) END);
      END;
      CREATE TRIGGER IF NOT EXISTS mx_link_remove AFTER DELETE ON mx_record_values BEGIN
        DELETE FROM mx_record_links WHERE record_uid=OLD.record_uid AND field_uid=OLD.field_uid;
      END;
      CREATE TRIGGER IF NOT EXISTS mx_link_update AFTER UPDATE ON mx_record_values
      WHEN (SELECT field_type FROM mx_fields WHERE uid=NEW.field_uid)='relationship' BEGIN
        DELETE FROM mx_record_links WHERE record_uid=OLD.record_uid AND field_uid=OLD.field_uid;
        SELECT CASE WHEN EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(NEW.value_text) THEN NEW.value_text ELSE json_array(NEW.value_text) END) j
          WHERE NOT EXISTS(SELECT 1 FROM mx_records r JOIN mx_fields f ON f.uid=NEW.field_uid WHERE r.uid=j.value AND r.deleted_at IS NULL AND r.module_uid=json_extract(f.config_json,'$.target_module_uid')))
          THEN RAISE(ABORT,'Linked record is unavailable or belongs to another module.') END;
        INSERT INTO mx_record_links SELECT NEW.record_uid,NEW.field_uid,value FROM json_each(CASE WHEN json_valid(NEW.value_text) THEN NEW.value_text ELSE json_array(NEW.value_text) END);
      END;
      CREATE TRIGGER IF NOT EXISTS mx_link_restrict_trash BEFORE UPDATE OF deleted_at ON mx_records
      WHEN OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL BEGIN
        SELECT CASE WHEN EXISTS(SELECT 1 FROM mx_record_links l JOIN mx_records r ON r.uid=l.record_uid WHERE l.target_uid=OLD.uid AND r.deleted_at IS NULL AND r.uid!=OLD.uid)
          THEN RAISE(ABORT,'Remove active record relationships before deleting this record.') END;
      END;
      CREATE TRIGGER IF NOT EXISTS mx_link_restrict_module BEFORE DELETE ON mx_modules BEGIN
        SELECT CASE WHEN EXISTS(SELECT 1 FROM mx_fields WHERE module_uid!=OLD.uid AND active=1 AND field_type='relationship' AND json_extract(config_json,'$.target_module_uid')=OLD.uid)
          THEN RAISE(ABORT,'Remove relationships to this module before deleting it.') END;
      END;
      CREATE TRIGGER IF NOT EXISTS mx_link_restore BEFORE UPDATE OF deleted_at ON mx_records
      WHEN OLD.deleted_at IS NOT NULL AND NEW.deleted_at IS NULL BEGIN
        SELECT CASE WHEN EXISTS(SELECT 1 FROM mx_record_links l JOIN mx_records t ON t.uid=l.target_uid WHERE l.record_uid=OLD.uid AND t.deleted_at IS NOT NULL)
          THEN RAISE(ABORT,'Restore the linked records before restoring this record.') END;
      END;
    "#)
}

#[cfg(test)]
pub(crate) fn validate_selection(
    c: &Connection,
    fields: &[FieldDefinition],
    values: &BTreeMap<String, Value>,
    actor: &str,
) -> rusqlite::Result<()> {
    if !fields
        .iter()
        .any(|f| f.field_type == "relationship" && values.contains_key(&f.key))
    {
        return Ok(());
    }
    let level: i64 = c.query_row(
        "SELECT access_level FROM users WHERE uid=?1",
        [actor],
        |r| r.get(0),
    )?;
    for field in fields.iter().filter(|f| f.field_type == "relationship") {
        let Some(value) = values.get(&field.key) else {
            continue;
        };
        let target = field.config["target_module_uid"].as_str().unwrap_or("");
        if !ids(value).is_empty()
            && !module_can_for_user_initialized(c, target, actor, level, "read")?
        {
            return Err(invalid("You cannot select records from that module."));
        }
        for id in ids(value) {
            let exists:bool = c.query_row("SELECT EXISTS(SELECT 1 FROM mx_records WHERE uid=?1 AND module_uid=?2 AND deleted_at IS NULL)",params![id,target],|r|r.get(0))?;
            if !exists || !super::privacy::record_allowed(c, &id, actor, level)? {
                return Err(invalid(
                    "The selected related record is unavailable. Choose another record.",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A database-free schema view: PostgreSQL can supply a transactional
    // snapshot without opening a scratch SQLite database to validate it.
    #[derive(Debug, PartialEq, Eq)]
    enum CatalogError {
        Configuration(String),
        SourceUnavailable,
    }
    impl ConfigurationError for CatalogError {
        fn configuration(message: impl Into<String>) -> Self {
            Self::Configuration(message.into())
        }
    }
    struct Snapshot {
        modules: BTreeMap<String, Vec<FieldDefinition>>,
        failed: bool,
    }
    impl FieldSchema for Snapshot {
        type Error = CatalogError;
        fn active(&self, module: &str) -> Result<bool, Self::Error> {
            if self.failed {
                return Err(CatalogError::SourceUnavailable);
            }
            Ok(self.modules.contains_key(module))
        }
        fn fields(&self, module: &str) -> Result<Vec<FieldDefinition>, Self::Error> {
            if self.failed {
                return Err(CatalogError::SourceUnavailable);
            }
            Ok(self.modules.get(module).cloned().unwrap_or_default())
        }
    }
    fn definition(key: &str, kind: &str, config: Value) -> FieldDefinition {
        FieldDefinition {
            uid: key.into(),
            key: key.into(),
            label: key.into(),
            field_type: kind.into(),
            required: false,
            unique_value: false,
            searchable: true,
            sortable: true,
            table_visible: true,
            table_priority: 50,
            position: 0,
            active: true,
            config,
        }
    }
    #[test]
    fn catalog_validation_preserves_link_and_autofill_contract_without_sqlite() {
        let relationship = json!({"target_module_uid":"employees","label_field":"name", "auto_fill":[{"source_field":"quota","target_field":"amount"}]});
        let mut snapshot = Snapshot {
            failed: false,
            modules: BTreeMap::from([
                (
                    "employees".into(),
                    vec![
                        definition("name", "text", json!({})),
                        definition("quota", "integer", json!({})),
                    ],
                ),
                (
                    "requests".into(),
                    vec![definition("amount", "decimal", json!({}))],
                ),
            ]),
        };
        assert!(
            validate_catalog(
                &snapshot,
                "requests",
                "employee",
                "relationship",
                &relationship
            )
            .is_ok()
        );
        snapshot.modules.get_mut("requests").unwrap()[0].field_type = "boolean".into();
        let error = validate_catalog(
            &snapshot,
            "requests",
            "employee",
            "relationship",
            &relationship,
        )
        .unwrap_err();
        assert!(
            matches!(error,CatalogError::Configuration(ref s) if s.contains("compatible types"))
        );
        snapshot.modules.get_mut("requests").unwrap()[0].field_type = "decimal".into();
        snapshot
            .modules
            .get_mut("requests")
            .unwrap()
            .push(definition("other", "relationship", relationship.clone()));
        let error = validate_catalog(
            &snapshot,
            "requests",
            "employee",
            "relationship",
            &relationship,
        )
        .unwrap_err();
        assert!(
            matches!(error,CatalogError::Configuration(ref s) if s.contains("another relationship"))
        );
        snapshot.modules.remove("employees");
        let error = validate_catalog(
            &snapshot,
            "requests",
            "employee",
            "relationship",
            &relationship,
        )
        .unwrap_err();
        assert!(
            matches!(error,CatalogError::Configuration(ref s) if s.contains("unavailable or archived"))
        );
    }
    #[test]
    fn catalog_validation_preserves_incoming_totals_and_lookup_rules() {
        let mut snapshot = Snapshot {
            failed: false,
            modules: BTreeMap::from([
                (
                    "employees".into(),
                    vec![definition("name", "text", json!({}))],
                ),
                (
                    "requests".into(),
                    vec![
                        definition("amount", "integer", json!({})),
                        definition(
                            "employee",
                            "relationship",
                            json!({"target_module_uid":"employees"}),
                        ),
                    ],
                ),
            ]),
        };
        let incoming = json!({"direction":"incoming","source_module_uid":"requests","relationship_field":"employee","target_field":"amount","function":"sum"});
        assert!(validate_catalog(&snapshot, "employees", "used", "rollup", &incoming).is_ok());
        snapshot.modules.get_mut("requests").unwrap()[0].field_type = "select".into();
        let error =
            validate_catalog(&snapshot, "employees", "used", "rollup", &incoming).unwrap_err();
        assert!(
            matches!(error,CatalogError::Configuration(ref s) if s.contains("saved numeric field"))
        );
        let lookup = json!({"relationship_field":"employee","target_field":"name"});
        assert!(validate_catalog(&snapshot, "requests", "name_copy", "lookup", &lookup).is_ok());
        snapshot.modules.get_mut("employees").unwrap()[0].field_type = "attachments".into();
        let error =
            validate_catalog(&snapshot, "requests", "name_copy", "lookup", &lookup).unwrap_err();
        assert!(
            matches!(error,CatalogError::Configuration(ref s) if s.contains("Unsupported lookup"))
        );
    }
    #[test]
    fn catalog_read_failure_is_not_mislabeled_as_bad_configuration() {
        let snapshot = Snapshot {
            failed: true,
            modules: BTreeMap::new(),
        };
        assert_eq!(
            validate_catalog(
                &snapshot,
                "requests",
                "employee",
                "relationship",
                &json!({"target_module_uid":"employees"})
            )
            .unwrap_err(),
            CatalogError::SourceUnavailable
        );
    }
    #[test]
    fn missing_relationship_settings_name_the_operator_controls() {
        assert!(
            config("relationship", &json!({}))
                .unwrap_err()
                .contains("Linked module")
        );
        assert!(
            config("relationship", &json!({"target_module_uid":"employees"}))
                .unwrap_err()
                .contains("Display field")
        );
        assert!(
            config("lookup", &json!({}))
                .unwrap_err()
                .contains("Relationship")
        );
    }
    #[test]
    fn auto_fill_configuration_requires_unambiguous_single_record_mappings() {
        let base = json!({"target_module_uid":"employees","label_field":"name"});
        assert_eq!(
            config("relationship", &base).unwrap()["auto_fill"],
            json!([])
        );
        let mut config_value = base;
        config_value["auto_fill"] =
            json!([{"source_field":"class","target_field":"classification"}]);
        assert_eq!(
            config("relationship", &config_value).unwrap()["auto_fill"],
            config_value["auto_fill"]
        );
        config_value["multiple"] = json!(true);
        assert!(config("relationship", &config_value).is_err());
        config_value["multiple"] = json!(false);
        config_value["auto_fill"] = json!([{"source_field":"a","target_field":"b"},{"source_field":"c","target_field":"b"}]);
        assert!(config("relationship", &config_value).is_err());
        config_value["auto_fill"] = json!([{"source_field":"a"}]);
        assert!(config("relationship", &config_value).is_err());
        config_value["auto_fill"] = json!({});
        assert!(config("relationship", &config_value).is_err());
    }
    #[test]
    fn auto_fill_type_compatibility_does_not_allow_calculated_or_lossy_destinations() {
        assert!(compatible("select", "text"));
        assert!(compatible("text", "select"));
        assert!(compatible("auto_number", "integer"));
        assert!(compatible("formula", "decimal"));
        assert!(compatible("boolean", "boolean"));
        assert!(!compatible("decimal", "integer"));
        assert!(!compatible("text", "boolean"));
        for kind in [
            "relationship",
            "lookup",
            "rollup",
            "attachments",
            "formula",
            "auto_number",
        ] {
            assert!(!compatible("text", kind));
        }
    }
    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON;CREATE TABLE mx_modules(uid TEXT PRIMARY KEY);INSERT INTO mx_modules VALUES('a'),('b');CREATE TABLE mx_records(uid TEXT PRIMARY KEY,module_uid TEXT,deleted_at INTEGER);INSERT INTO mx_records VALUES('source','a',NULL),('target','b',NULL),('other','a',NULL);CREATE TABLE mx_fields(uid TEXT PRIMARY KEY,module_uid TEXT,field_type TEXT,config_json TEXT,active INTEGER);INSERT INTO mx_fields VALUES('link','a','relationship','{\"target_module_uid\":\"b\"}',1);CREATE TABLE mx_record_values(record_uid TEXT,field_uid TEXT,value_text TEXT);").unwrap();
        ensure(&c).unwrap();
        c
    }
    #[test]
    fn edges_follow_value_changes_and_restrict_trash_and_module_deletion() {
        let c = db();
        c.execute(
            "INSERT INTO mx_record_values VALUES('source','link','target')",
            [],
        )
        .unwrap();
        assert_eq!(
            c.query_row("SELECT COUNT(*) FROM mx_record_links", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert!(
            c.execute("UPDATE mx_records SET deleted_at=1 WHERE uid='target'", [])
                .is_err()
        );
        assert!(
            c.execute("DELETE FROM mx_modules WHERE uid='b'", [])
                .is_err()
        );
        assert!(
            c.execute("UPDATE mx_record_values SET value_text='other'", [])
                .is_err()
        );
        assert_eq!(
            c.query_row("SELECT target_uid FROM mx_record_links", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "target"
        );
        c.execute("DELETE FROM mx_record_values", []).unwrap();
        c.execute("UPDATE mx_records SET deleted_at=1 WHERE uid='target'", [])
            .unwrap();
        assert!(
            c.execute(
                "INSERT INTO mx_record_values VALUES('source','link','target')",
                []
            )
            .is_err()
        );
    }
    #[test]
    fn a_trashed_source_cannot_be_restored_with_missing_targets() {
        let c = db();
        c.execute(
            "INSERT INTO mx_record_values VALUES('source','link','target')",
            [],
        )
        .unwrap();
        c.execute("UPDATE mx_records SET deleted_at=1 WHERE uid='source'", [])
            .unwrap();
        c.execute("UPDATE mx_records SET deleted_at=1 WHERE uid='target'", [])
            .unwrap();
        assert!(
            c.execute(
                "UPDATE mx_records SET deleted_at=NULL WHERE uid='source'",
                []
            )
            .is_err()
        );
        c.execute(
            "UPDATE mx_records SET deleted_at=NULL WHERE uid='target'",
            [],
        )
        .unwrap();
        c.execute(
            "UPDATE mx_records SET deleted_at=NULL WHERE uid='source'",
            [],
        )
        .unwrap();
    }
}
