use bityzba::requires;
use serde_json::Value;

/// Remove source attribution from a serialized syntax or morphology tree.
#[requires(true)]
#[bityzba::ensures(value.as_object().is_none_or(|fields| !fields.contains_key("span") && !fields.contains_key("dialect_origin")))]
pub fn remove_source_span_fields(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("span");
            fields.remove("dialect_origin");
            for child in fields.values_mut() {
                remove_source_span_fields(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                remove_source_span_fields(item);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}
