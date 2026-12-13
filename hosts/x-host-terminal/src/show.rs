//! The showing of a result (decision X-15): standard output gets exactly one thing, the response
//! or the error. Questions and the line about who acts go to standard error, which is not this
//! module's.
//!
//! `-o json` writes the object as it came, an error as `{"error": {…}}`. `-o text`, the default,
//! is for people and follows the shape of the response:
//!
//! - simple fields first, one `name: value` line each, in field order; a `null` field and an
//!   empty list are not written, and an object of simple values and lists of them is one line,
//!   `fee: denom: uakt, amount: 3750`;
//! - then, a blank line apart, the blocks: any other nested object as its own lines, indented,
//!   and a list of objects as a table when every cell is one short value and the line fits, or
//!   as a list of records otherwise;
//! - the main list has no heading; any other block is headed by `name:`;
//! - a plan is shown steps first, numbered.
//!
//! `-o name` writes the names of the main list's elements, `-o csv` the main list as CSV.
//!
//! A stream (decision X-33) is the one exception to "exactly one thing": standard output gets a
//! line for each item as it comes, [`write_item`], and then the answer or the error as the last
//! thing. In `-o json` each item is one compact object on its line and so are the answer and the
//! error (`{"error": {…}}`), so that every line is one JSON value; `text` writes an item as one
//! line of its fields, and `-o name` and `-o csv` apply to the answer only: no item is written.

use std::io::{self, Write};
use std::process::ExitCode;

use korea_core::neutral::CallError;
use serde_json::{Map, Value};

use crate::contract::ResponseShape;

/// The widest line a table may take.
const TABLE_WIDTH: usize = 100;

/// The formats of `-o`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputFormat {
    #[default]
    Text,
    Json,
    Name,
    Csv,
}

impl OutputFormat {
    pub const ALL: [Self; 4] = [Self::Text, Self::Json, Self::Name, Self::Csv];

    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
            Self::Name => "name",
            Self::Csv => "csv",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|format| format.name() == name)
    }

    /// The formats a response of `shape` can be shown in: `name` needs a main list whose
    /// elements have a name, `csv` a main list.
    pub fn of_shape(shape: &ResponseShape) -> Vec<Self> {
        let mut formats = vec![Self::Text, Self::Json];

        if shape.main_list.is_some() && shape.name_field.is_some() {
            formats.push(Self::Name);
        }
        if shape.main_list.is_some() {
            formats.push(Self::Csv);
        }

        formats
    }
}

/// How a run of `x` ends (decision X-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStatus {
    /// A response.
    Response,
    /// An error, also after the person cancelled.
    Error,
    /// The command is written wrongly.
    Usage,
    /// The response carries a waiting state, or an unfinished one that repeating the command
    /// completes: its field `waiting` or `unfinished` is not null.
    Waiting,
    /// The response carries an unfinished state that nothing completes: the command did part of
    /// its work, and the response says which.
    Unfinished,
}

impl ExitStatus {
    pub fn code(self) -> u8 {
        match self {
            Self::Response => 0,
            Self::Error => 1,
            Self::Usage => 2,
            Self::Waiting => 3,
            Self::Unfinished => 1,
        }
    }

    /// The status of a run that gave `response`.
    pub fn of_response(response: &Value) -> Self {
        let present = |field: &str| response.get(field).filter(|value| !value.is_null());
        let unfinished = present("unfinished")
            .and_then(|state| state.get("completed_by"))
            .and_then(Value::as_str);

        match unfinished {
            Some("nothing") => Self::Unfinished,
            Some(_) => Self::Waiting,
            None if present("waiting").is_some() => Self::Waiting,
            None => Self::Response,
        }
    }
}

impl From<ExitStatus> for ExitCode {
    fn from(status: ExitStatus) -> Self {
        ExitCode::from(status.code())
    }
}

/// Writes one item of a stream as one line: in `-o json` a compact object, in `text` its fields
/// on one line (`number: 1`), a backslash written as `\\` and a line break inside a field as
/// `\n`, so the item stays on its line and the two can be told apart. In `-o name` and `-o csv`,
/// which apply to the answer only, an item is not written.
pub fn write_item(out: &mut dyn Write, item: &Value, format: OutputFormat) -> io::Result<()> {
    let line = match format {
        OutputFormat::Json => item.to_string(),
        OutputFormat::Text => line_of(item)
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r"),
        OutputFormat::Name | OutputFormat::Csv => return Ok(()),
    };

    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")?;

    out.flush()
}

/// Writes the last thing of a stream's run, the answer, in `format`: in `-o json` as one compact
/// object on its line, as every line of a stream is, otherwise as [`write_response`] writes it.
pub fn write_stream_answer(
    out: &mut dyn Write,
    response: &Value,
    shape: &ResponseShape,
    format: OutputFormat,
) -> io::Result<()> {
    match format {
        OutputFormat::Json => write_item(out, response, format),
        _ => write_response(out, response, shape, format),
    }
}

/// Writes the last thing of a stream's run, its error: in `-o json` as one compact
/// `{"error": {…}}` on its line, otherwise as [`write_error`] writes it.
pub fn write_stream_error(
    out: &mut dyn Write,
    error: &CallError,
    format: OutputFormat,
) -> io::Result<()> {
    match format {
        OutputFormat::Json => {
            let error = serde_json::to_value(error).expect("an error serializes");

            write_item(out, &serde_json::json!({"error": error}), format)
        }
        _ => write_error(out, error, format),
    }
}

/// Writes a response in `format`. A format the shape does not have was refused by the command
/// line, so it is an error of the caller here.
pub fn write_response(
    out: &mut dyn Write,
    response: &Value,
    shape: &ResponseShape,
    format: OutputFormat,
) -> io::Result<()> {
    let Some(object) = response.as_object() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a response is an object",
        ));
    };

    let text = match format {
        OutputFormat::Json => pretty_json(response),
        OutputFormat::Text => text_of_response(object, shape),
        OutputFormat::Name => names_of_main_list(object, shape)?,
        OutputFormat::Csv => csv_of_main_list(object, shape)?,
    };

    out.write_all(text.as_bytes())
}

/// Writes an error: `{"error": {…}}` in JSON, lines for people in any other format.
pub fn write_error(out: &mut dyn Write, error: &CallError, format: OutputFormat) -> io::Result<()> {
    let text = match format {
        OutputFormat::Json => {
            let error = serde_json::to_value(error).expect("an error serializes");
            pretty_json(&serde_json::json!({"error": error}))
        }
        OutputFormat::Text | OutputFormat::Name | OutputFormat::Csv => {
            let mut text = format!(
                "error: {}\ncode: {}\nkind: {}\n",
                error.message, error.code, error.error_type
            );
            if !error.effects.is_empty() {
                text.push_str("effects:\n");
                for effect in &error.effects {
                    let lines = effect.as_object().map(simple_lines).unwrap_or_default();
                    text.push_str(&record_text(&lines, "  "));
                }
            }
            text
        }
    };

    out.write_all(text.as_bytes())
}

pub fn pretty_json(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("a JSON value serializes");
    text.push('\n');

    text
}

/// A response for people: a plan steps first, then its fields.
fn text_of_response(object: &Map<String, Value>, shape: &ResponseShape) -> String {
    let Some(plan) = object
        .get("plan")
        .filter(|plan| plan.get("steps").is_some())
    else {
        return text_of_object(object, shape.main_list.as_deref());
    };

    let steps: Vec<String> = plan["steps"]
        .as_array()
        .map(|steps| {
            steps
                .iter()
                .enumerate()
                .map(|(index, step)| format!("  {}. {}\n", index + 1, line_of(step)))
                .collect()
        })
        .unwrap_or_default();
    let mut text = format!("plan:\n{}", steps.concat());

    let rest: Map<String, Value> = object
        .iter()
        .filter(|(name, _)| name.as_str() != "plan")
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    if !rest.is_empty() {
        text.push('\n');
        text.push_str(&text_of_object(&rest, None));
    }

    text
}

/// An object for people: its simple fields, then its blocks a blank line apart.
fn text_of_object(object: &Map<String, Value>, main_list: Option<&str>) -> String {
    let mut parts = Vec::new();

    let simple = simple_lines(object);
    if !simple.is_empty() {
        parts.push(
            simple
                .iter()
                .map(|line| format!("{line}\n"))
                .collect::<String>(),
        );
    }

    for (name, value) in object {
        match value {
            Value::Object(nested) if !nested.values().all(is_flat) => {
                let inner = text_of_object(nested, None);
                parts.push(format!("{name}:\n{}", indented(&inner, "  ")));
            }
            Value::Array(elements) if is_a_list_of_objects(elements) => {
                let block = list_text(elements);
                if main_list == Some(name.as_str()) {
                    parts.push(block);
                } else {
                    parts.push(format!("{name}:\n{}", indented(&block, "  ")));
                }
            }
            _ => {}
        }
    }

    parts.join("\n")
}

/// The `name: value` lines of the simple fields: no `null`, no empty list, no object with an
/// object or a list of objects in it and no list of objects.
fn simple_lines(object: &Map<String, Value>) -> Vec<String> {
    object
        .iter()
        .filter_map(|(name, value)| match value {
            Value::Null => None,
            Value::Object(nested) if !nested.values().all(is_flat) => None,
            Value::Array(elements) if elements.is_empty() || is_a_list_of_objects(elements) => None,
            value => Some(format!("{name}: {}", line_of(value))),
        })
        .collect()
}

fn is_a_list_of_objects(elements: &[Value]) -> bool {
    !elements.is_empty() && elements.iter().all(Value::is_object)
}

/// A value on one line: text as it is, a list a comma apart, an object of simple values and
/// lists of them as `name: value` a comma apart, without a `null` or an empty list as in the
/// lines of an object's simple fields, anything else as compact JSON.
fn line_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        Value::Array(elements) => elements.iter().map(line_of).collect::<Vec<_>>().join(", "),
        Value::Object(object) if object.values().all(is_flat) => object
            .iter()
            .filter(|(_, value)| !value.is_null() && !value.as_array().is_some_and(Vec::is_empty))
            .map(|(name, value)| format!("{name}: {}", line_of(value)))
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    }
}

fn is_simple(value: &Value) -> bool {
    !matches!(value, Value::Object(_) | Value::Array(_))
}

/// A simple value or a list of simple values: what one line of an object holds.
fn is_flat(value: &Value) -> bool {
    match value {
        Value::Array(elements) => elements.iter().all(is_simple),
        value => is_simple(value),
    }
}

/// A list of objects as a table when every cell is one value and the line fits, or as records.
fn list_text(elements: &[Value]) -> String {
    let objects: Vec<&Map<String, Value>> = elements.iter().filter_map(Value::as_object).collect();
    let columns: Vec<String> = objects
        .first()
        .map(|first| first.keys().cloned().collect())
        .unwrap_or_default();

    let cell_of = |object: &Map<String, Value>, column: &str| -> Option<String> {
        match object.get(column) {
            None | Some(Value::Null) => Some(String::new()),
            Some(Value::Array(_)) => None,
            Some(Value::Object(nested)) if !nested.values().all(is_flat) => None,
            Some(value) => Some(line_of(value)),
        }
    };

    let rows: Option<Vec<Vec<String>>> = objects
        .iter()
        .map(|object| {
            columns
                .iter()
                .map(|column| cell_of(object, column))
                .collect()
        })
        .collect();

    if let Some(rows) = rows {
        let widths: Vec<usize> = columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                rows.iter()
                    .map(|row| row[index].chars().count())
                    .chain(std::iter::once(column.chars().count()))
                    .max()
                    .unwrap_or_default()
            })
            .collect();
        let line_width = widths.iter().sum::<usize>() + 2 * widths.len().saturating_sub(1);

        if line_width <= TABLE_WIDTH {
            let headings: Vec<String> =
                columns.iter().map(|column| column.to_uppercase()).collect();
            let mut text = table_line(&headings, &widths);
            for row in &rows {
                text.push_str(&table_line(row, &widths));
            }

            return text;
        }
    }

    objects
        .iter()
        .map(|object| record_text(&record_lines(object), ""))
        .collect()
}

/// The lines of a record: its simple fields, then each list of objects in it under its name, one
/// line for each element, so what a list holds is not left out of the text.
fn record_lines(object: &Map<String, Value>) -> Vec<String> {
    let mut lines = simple_lines(object);
    for (name, value) in object {
        let Value::Array(elements) = value else {
            continue;
        };
        if !is_a_list_of_objects(elements) {
            continue;
        }
        lines.push(format!("{name}:"));
        lines.extend(
            elements
                .iter()
                .filter_map(Value::as_object)
                .map(|element| format!("  - {}", element_line(element))),
        );
    }

    lines
}

/// An element of a list on one line: its fields a comma apart as `name: value`, a field that is
/// `null` as `no name` (underscores as spaces).
fn element_line(object: &Map<String, Value>) -> String {
    object
        .iter()
        .map(|(name, value)| match value {
            Value::Null => format!("no {}", name.replace('_', " ")),
            value => format!("{name}: {}", inline(value)),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A value inside an element's line: a text always quoted and escaped as in JSON (so `""` for
/// none needs no case of its own, and a separator inside a text cannot fake the structure of the
/// line), a list in brackets, an object of simple values as its values a space apart, any other
/// object as `name: value` a semicolon apart, without a field that is an empty list.
fn inline(value: &Value) -> String {
    match value {
        Value::String(text) => serde_json::to_string(text).expect("a text is JSON"),
        Value::Null => String::new(),
        Value::Array(elements) => {
            format!(
                "[{}]",
                elements.iter().map(inline).collect::<Vec<_>>().join(", ")
            )
        }
        Value::Object(object) if object.values().all(is_simple) => {
            object.values().map(inline).collect::<Vec<_>>().join(" ")
        }
        Value::Object(object) => object
            .iter()
            .filter(|(_, value)| !matches!(value, Value::Array(elements) if elements.is_empty()))
            .map(|(name, value)| match value {
                Value::Null => format!("no {}", name.replace('_', " ")),
                value => format!("{name}: {}", inline(value)),
            })
            .collect::<Vec<_>>()
            .join("; "),
        other => other.to_string(),
    }
}

fn table_line(cells: &[String], widths: &[usize]) -> String {
    let padded: Vec<String> = cells
        .iter()
        .zip(widths)
        .map(|(cell, width)| format!("{cell:width$}"))
        .collect();

    format!("{}\n", padded.join("  ").trim_end())
}

/// A record: its first line marked `- `, the others indented under it.
fn record_text(lines: &[String], indent: &str) -> String {
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let mark = if index == 0 { "- " } else { "  " };
            format!("{indent}{mark}{line}\n")
        })
        .collect()
}

fn indented(text: &str, indent: &str) -> String {
    text.lines()
        .map(|line| {
            if line.is_empty() {
                "\n".to_owned()
            } else {
                format!("{indent}{line}\n")
            }
        })
        .collect()
}

fn main_list<'a>(object: &'a Map<String, Value>, shape: &ResponseShape) -> io::Result<&'a [Value]> {
    shape
        .main_list
        .as_deref()
        .and_then(|field| object.get(field))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the response has no main list"))
}

fn names_of_main_list(object: &Map<String, Value>, shape: &ResponseShape) -> io::Result<String> {
    let elements = main_list(object, shape)?;
    let name_field = shape
        .name_field
        .as_deref()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the list names no element"))?;

    Ok(elements
        .iter()
        .map(|element| format!("{}\n", line_of(&element[name_field])))
        .collect())
}

fn csv_of_main_list(object: &Map<String, Value>, shape: &ResponseShape) -> io::Result<String> {
    let elements = main_list(object, shape)?;
    // The columns are the element's fields in the order of its schema, so an empty list still
    // has its header.
    let columns = &shape.main_list_fields;

    let mut writer = csv::Writer::from_writer(Vec::new());
    writer.write_record(columns).map_err(io::Error::other)?;
    for element in elements {
        let record: Vec<String> = columns
            .iter()
            .map(|column| match &element[column.as_str()] {
                Value::String(text) => text.clone(),
                Value::Null => String::new(),
                Value::Object(_) | Value::Array(_) => element[column.as_str()].to_string(),
                other => other.to_string(),
            })
            .collect();
        writer.write_record(&record).map_err(io::Error::other)?;
    }

    let bytes = writer
        .into_inner()
        .map_err(|error| io::Error::other(error.to_string()))?;

    String::from_utf8(bytes).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn written(item: &Value, format: OutputFormat) -> String {
        let mut out = Vec::new();
        write_item(&mut out, item, format).unwrap();

        String::from_utf8(out).unwrap()
    }

    #[test]
    fn an_item_is_one_line_in_text_and_one_compact_object_in_json() {
        let item = json!({"number": 1, "name": "one"});

        assert_eq!(written(&item, OutputFormat::Text), "number: 1, name: one\n");
        assert_eq!(
            written(&item, OutputFormat::Json),
            "{\"number\":1,\"name\":\"one\"}\n"
        );
    }

    #[test]
    fn a_line_break_inside_a_text_field_stays_on_the_items_line() {
        let item = json!({"note": "first\nsecond\r\nthird"});

        let line = written(&item, OutputFormat::Text);

        assert_eq!(line, "note: first\\nsecond\\r\\nthird\n");
        assert_eq!(line.lines().count(), 1);
    }

    #[test]
    fn a_literal_backslash_n_and_a_real_line_break_print_differently() {
        let literal = json!({"note": "a\\nb"});
        let real = json!({"note": "a\nb"});

        assert_eq!(written(&literal, OutputFormat::Text), "note: a\\\\nb\n");
        assert_eq!(written(&real, OutputFormat::Text), "note: a\\nb\n");
    }

    #[test]
    fn a_text_inside_an_elements_line_is_quoted_and_escaped_whatever_it_holds() {
        for (text, shown) in [
            ("", "\"\""),
            ("plain", "\"plain\""),
            ("a\"b", "\"a\\\"b\""),
            ("a\\b", "\"a\\\\b\""),
            ("a\u{1b}b", "\"a\\u001bb\""),
            ("a\rb\nc", "\"a\\rb\\nc\""),
            ("]; excluded: [", "\"]; excluded: [\""),
        ] {
            assert_eq!(inline(&json!(text)), shown, "{text:?}");
        }
        let element = json!({"type": "dns_name", "value": "x\"], excluded: [\"y"});
        let line = inline(&element);
        assert_eq!(line, "\"dns_name\" \"x\\\"], excluded: [\\\"y\"");
    }

    #[test]
    fn an_empty_list_inside_an_object_is_not_written() {
        let element = json!({"permitted": [], "excluded": [{"type": "dns_name", "value": "a"}]});

        assert_eq!(inline(&element), "excluded: [\"dns_name\" \"a\"]");
        assert_eq!(inline(&json!([])), "[]");
    }

    #[test]
    fn no_item_is_written_in_name_or_csv() {
        let item = json!({"number": 1});

        assert_eq!(written(&item, OutputFormat::Name), "");
        assert_eq!(written(&item, OutputFormat::Csv), "");
    }
}
