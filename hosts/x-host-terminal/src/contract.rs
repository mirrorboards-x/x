//! The contract as the terminal reads it: the operations of the routers' OpenAPI documents, one
//! document per router, the host's contract being their sum. The shape of a document is the one
//! `korea_core::neutral::contract` writes: every operation is a POST at
//! `/<groups>/<kind>/<name>` without parameters, and extensions carry the words, the
//! presentation hints, the network need and the key requirement (`x-korea-identity`).
//!
//! A document this model cannot represent is refused with the operation and the field it stopped
//! at: a terminal that shows a wrong command is worse than none.

use std::fmt;

use serde_json::{Map, Value};
use x_flow::ExampleEnd;

/// The extension that says whether the operation takes a key: `required` or `optional`, and no
/// key without it.
pub const IDENTITY_EXTENSION: &str = "x-korea-identity";

/// The schema of the framework's plan digest, a field the host fills and nobody types.
const PLAN_DIGEST_SCHEMA: &str = "KoreaPlanDigest";

/// A contract the terminal cannot represent, and where it stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractError(String);

impl fmt::Display for ContractError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ContractError {}

fn refuse<T>(operation_id: &str, problem: impl fmt::Display) -> Result<T, ContractError> {
    Err(ContractError(format!(
        "operation `{operation_id}`: {problem}"
    )))
}

/// The operations of every router the host mounts.
#[derive(Debug, Clone, PartialEq)]
pub struct HostContract {
    pub routers: Vec<RouterDescription>,
    pub operations: Vec<Operation>,
}

/// A router's own sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouterDescription {
    pub namespace: String,
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    Query,
    Command,
    /// A stream: items, then one answer or one error (decision X-33). One with a plan, the query
    /// of the same name, changes something, as a command does.
    Stream,
}

/// Whether the operation takes a key (`identity` of `#[operation]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyNeed {
    Required,
    Optional,
    None,
}

/// The value of a request's field, as the command line takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldValue {
    Text,
    Integer,
    Boolean,
    /// A list of texts, given by repeating the flag: `--backup a:sync --backup b:sync`.
    TextList,
}

/// A field of a request a person gives: a word or a flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestField {
    pub name: String,
    pub description: String,
    pub value: FieldValue,
    pub required: bool,
    pub is_word: bool,
}

impl RequestField {
    /// The flag of the field: its name with `-` for `_`, e.g. `--control-key`.
    pub fn flag(&self) -> String {
        self.name.replace('_', "-")
    }

    /// The placeholder of its value, e.g. `<CONTROL_KEY>`.
    pub fn value_name(&self) -> String {
        self.name.to_uppercase()
    }
}

/// What the terminal knows of a response's shape (`x-korea-presentation`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResponseShape {
    /// The field with the main list, for `-o name` and `-o csv`.
    pub main_list: Option<String>,
    /// The field of a main list's element that names it, for `-o name`.
    pub name_field: Option<String>,
    /// The fields of a main list's element, in the order of its schema: the columns of
    /// `-o csv`, also of an empty list.
    pub main_list_fields: Vec<String>,
}

/// A named example: a request and what it gives: the response, or for a stream its items and
/// then its end.
#[derive(Debug, Clone, PartialEq)]
pub struct Example {
    pub name: String,
    pub request: Map<String, Value>,
    /// The items of a stream in order; empty for any other operation.
    pub items: Vec<Value>,
    pub end: ExampleEnd,
}

/// One operation as the contract describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Operation {
    /// `<namespace>.<groups>.<kind>.<name>`, e.g. `identity.query.show`.
    pub id: String,
    pub namespace: String,
    pub groups: Vec<String>,
    pub kind: OperationKind,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub key: KeyNeed,
    pub reaches_a_network: bool,
    /// The fields a person gives, words first in their order, then flags in field order.
    pub fields: Vec<RequestField>,
    /// The shape of the response: for a stream, of the answer that ends it.
    pub response: ResponseShape,
    /// For a command and a stream that changes: its plan's operation and whether it needs
    /// consent.
    pub plan: Option<Plan>,
    pub examples: Vec<Example>,
}

/// The plan of a command or a stream that changes: the query of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub operation_id: String,
    pub needs_consent: bool,
}

impl Operation {
    /// The words of the command: namespace and groups with `-` for `_`, then the name.
    pub fn command_words(&self) -> Vec<String> {
        std::iter::once(&self.namespace)
            .chain(&self.groups)
            .chain(std::iter::once(&self.name))
            .map(|word| word.replace('_', "-"))
            .collect()
    }

    pub fn field(&self, name: &str) -> Option<&RequestField> {
        self.fields.iter().find(|field| field.name == name)
    }
}

impl HostContract {
    /// The sum of the routers' contract documents, or the first thing that cannot be
    /// represented.
    pub fn from_documents(documents: &[Value]) -> Result<Self, ContractError> {
        let mut routers = Vec::new();
        let mut operations = Vec::new();

        for document in documents {
            let namespace = document
                .pointer("/info/title")
                .and_then(Value::as_str)
                .ok_or_else(|| ContractError("a contract has no `info.title`".to_owned()))?;
            let description = document
                .pointer("/info/description")
                .and_then(Value::as_str)
                .unwrap_or_default();

            routers.push(RouterDescription {
                namespace: namespace.to_owned(),
                description: description.to_owned(),
            });
            operations.extend(read_operations(namespace, document)?);
        }

        attach_plans(&mut operations);

        Ok(Self {
            routers,
            operations,
        })
    }

    pub fn operation(&self, id: &str) -> Option<&Operation> {
        self.operations.iter().find(|operation| operation.id == id)
    }

    /// The command a person writes for the operation `id`, e.g. `x identity show` for
    /// `identity.query.show`; the plan of a command is the command with `--preview`.
    pub fn command_of(&self, id: &str) -> Option<String> {
        let command_of_plan = self.operations.iter().find(|command| {
            command
                .plan
                .as_ref()
                .is_some_and(|plan| plan.operation_id == id)
        });

        match command_of_plan {
            Some(command) => Some(format!("x {} --preview", command.command_words().join(" "))),
            None => self
                .operation(id)
                .map(|operation| format!("x {}", operation.command_words().join(" "))),
        }
    }

    /// `text` with every operation id in it written as its command in backticks, e.g.
    /// `identity.command.create acts with a key` as `` `x identity create` acts with a key ``:
    /// what the terminal shows names commands, which a person types, and never ids.
    pub fn with_commands_for_ids(&self, text: &str) -> String {
        let is_part_of_an_id =
            |character: char| character.is_ascii_alphanumeric() || "._-".contains(character);
        let mut written = String::with_capacity(text.len());
        let mut rest = text;

        while let Some(start) = rest.find(|character: char| character.is_ascii_alphanumeric()) {
            let (before, from_start) = rest.split_at(start);
            written.push_str(before);

            let length = from_start
                .find(|character: char| !is_part_of_an_id(character))
                .unwrap_or(from_start.len());
            let (word, after) = from_start.split_at(length);
            // A sentence's full stop is no part of the id before it.
            let id = word.trim_end_matches('.');
            match self.command_of(id) {
                Some(command) => {
                    written.push_str(&format!("`{command}`"));
                    written.push_str(&word[id.len()..]);
                }
                None => written.push_str(word),
            }
            rest = after;
        }
        written.push_str(rest);

        written
    }
}

fn read_operations(namespace: &str, document: &Value) -> Result<Vec<Operation>, ContractError> {
    let empty = Map::new();
    let schemas = document
        .pointer("/components/schemas")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let paths = document
        .get("paths")
        .and_then(Value::as_object)
        .ok_or_else(|| ContractError(format!("the contract `{namespace}` has no `paths`")))?;

    let mut operations = Vec::new();

    for (path, methods) in paths {
        let Some(post) = methods.get("post") else {
            return Err(ContractError(format!("the path `{path}` is no POST")));
        };
        operations.push(read_operation(namespace, path, post, schemas)?);
    }

    Ok(operations)
}

fn read_operation(
    namespace: &str,
    path: &str,
    post: &Value,
    schemas: &Map<String, Value>,
) -> Result<Operation, ContractError> {
    let id = post
        .get("operationId")
        .and_then(Value::as_str)
        .ok_or_else(|| ContractError(format!("the path `{path}` has no operationId")))?
        .to_owned();

    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let [groups @ .., kind, name] = segments.as_slice() else {
        return refuse(&id, format!("the path `{path}` has no kind and name"));
    };
    let kind = match *kind {
        "query" => OperationKind::Query,
        "command" => OperationKind::Command,
        "stream" => OperationKind::Stream,
        other => return refuse(&id, format!("the kind `{other}` has no command")),
    };

    let text = |key: &str| {
        post.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };

    if post.get("parameters").is_some() {
        return refuse(
            &id,
            "it has `parameters`, which a neutral operation does not have",
        );
    }
    let key = match post.get(IDENTITY_EXTENSION) {
        None => KeyNeed::None,
        Some(identity) if identity == "required" => KeyNeed::Required,
        Some(identity) if identity == "optional" => KeyNeed::Optional,
        Some(other) => {
            return refuse(
                &id,
                format!("its `{IDENTITY_EXTENSION}` is {other}, not `required` or `optional`"),
            );
        }
    };

    let request_schema = schema_at(
        post,
        "/requestBody/content/application~1json/schema",
        schemas,
    )
    .ok_or_else(|| ContractError(format!("operation `{id}`: it has no request schema")))?;
    // The items of a stream are shown as their fields on a line, so only the answer has a shape.
    let response_schema = if kind == OperationKind::Stream {
        let (_, response) = stream_schemas(post, schemas).ok_or_else(|| {
            ContractError(format!(
                "operation `{id}`: its 200 is no `anyOf` of an item and a response, in that order"
            ))
        })?;

        response
    } else {
        schema_at(
            post,
            "/responses/200/content/application~1json/schema",
            schemas,
        )
        .ok_or_else(|| ContractError(format!("operation `{id}`: it has no response schema")))?
    };

    let fields = read_fields(&id, request_schema, schemas)?;
    let response = shape_of(&id, response_schema, schemas)?;
    let needs_consent = response_schema
        .pointer("/properties/plan/$ref")
        .and_then(Value::as_str)
        .is_some_and(|reference| reference.ends_with("/KoreaPlanWithConsent"));

    let examples = read_examples(post, kind);

    Ok(Operation {
        id,
        namespace: namespace.to_owned(),
        groups: groups.iter().map(|group| (*group).to_owned()).collect(),
        kind,
        name: (*name).to_owned(),
        summary: text("summary"),
        description: text("description"),
        key,
        reaches_a_network: post.get("x-korea-network").and_then(Value::as_str) != Some("none"),
        fields,
        response,
        // A query's own plan flag says it answers with a plan; `attach_plans` moves it to its
        // command.
        plan: needs_consent.then(|| Plan {
            operation_id: String::new(),
            needs_consent: true,
        }),
        examples,
    })
}

/// What the terminal knows of the shape of a response schema, from its presentation hints.
fn shape_of(
    id: &str,
    schema: &Value,
    schemas: &Map<String, Value>,
) -> Result<ResponseShape, ContractError> {
    let presentation = schema.get("x-korea-presentation");
    let main_list = presentation
        .and_then(|hints| hints.get("list"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let main_list_fields = match &main_list {
        Some(list) => element_fields(id, schema, list, schemas)?,
        None => Vec::new(),
    };

    Ok(ResponseShape {
        main_list,
        name_field: presentation
            .and_then(|hints| hints.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        main_list_fields,
    })
}

/// The item schema and the response schema of a stream, by their position in the 200's `anyOf`:
/// the item first, the answer second, which is the contract's rule.
fn stream_schemas<'a>(
    post: &'a Value,
    schemas: &'a Map<String, Value>,
) -> Option<(&'a Value, &'a Value)> {
    let alternatives = post
        .pointer("/responses/200/content/text~1event-stream/schema/anyOf")?
        .as_array()?;
    let [item, response] = alternatives.as_slice() else {
        return None;
    };
    let resolve = |alternative: &'a Value| {
        let name = alternative.get("$ref")?.as_str()?.rsplit('/').next()?;

        schemas.get(name)
    };

    Some((resolve(item)?, resolve(response)?))
}

/// The fields of an element of the list `list` of a response, in the order of its schema.
fn element_fields(
    id: &str,
    response_schema: &Value,
    list: &str,
    schemas: &Map<String, Value>,
) -> Result<Vec<String>, ContractError> {
    let Some(items) = response_schema.pointer(&format!("/properties/{list}/items")) else {
        return refuse(id, format!("the main list `{list}` is no list"));
    };
    let element = match items.get("$ref").and_then(Value::as_str) {
        Some(reference) => reference
            .rsplit('/')
            .next()
            .and_then(|name| schemas.get(name)),
        None => Some(items),
    };
    let Some(properties) = element
        .and_then(|element| element.get("properties"))
        .and_then(Value::as_object)
    else {
        return refuse(
            id,
            format!("an element of the main list `{list}` is no object"),
        );
    };

    Ok(properties.keys().cloned().collect())
}

/// The schema at `pointer` of the operation, through its `$ref`.
fn schema_at<'a>(
    post: &'a Value,
    pointer: &str,
    schemas: &'a Map<String, Value>,
) -> Option<&'a Value> {
    let reference = post.pointer(&format!("{pointer}/$ref"))?.as_str()?;
    let name = reference.rsplit('/').next()?;

    schemas.get(name)
}

fn read_fields(
    id: &str,
    schema: &Value,
    schemas: &Map<String, Value>,
) -> Result<Vec<RequestField>, ContractError> {
    let empty = Map::new();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let words: Vec<&str> = schema
        .get("x-korea-words")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let mut fields = Vec::new();

    for (name, property) in properties {
        let is_the_plan_digest = property.to_string().contains(PLAN_DIGEST_SCHEMA);
        if is_the_plan_digest {
            continue;
        }
        let property = without_null(property);

        let Some(value) = value_of(property, schemas) else {
            return refuse(
                id,
                format!("the field `{name}` has a type the terminal does not take"),
            );
        };

        fields.push(RequestField {
            name: name.clone(),
            description: property
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .replace('\n', " "),
            value,
            required: required.contains(&name.as_str()),
            is_word: words.contains(&name.as_str()),
        });
    }

    // Words first, in the order of the words, then the flags in field order.
    fields.sort_by_key(|field| {
        words
            .iter()
            .position(|word| *word == field.name)
            .unwrap_or(usize::MAX)
    });

    Ok(fields)
}

/// The schema of a property without its `null`: an optional field whose type is a schema of
/// its own, e.g. `Option<DecimalString>`, is `oneOf` of `null` and that schema, which carries
/// the description.
fn without_null(property: &Value) -> &Value {
    let Some(Value::Array(alternatives)) = property.get("oneOf") else {
        return property;
    };
    let is_null = |schema: &Value| schema.get("type").and_then(Value::as_str) == Some("null");

    match alternatives.as_slice() {
        [first, second] if is_null(first) => second,
        [first, second] if is_null(second) => first,
        _ => property,
    }
}

/// The value of a property: text, a whole number or a yes/no, optional or not. A property whose
/// type is a schema of its own, e.g. `KoreaDecimalString` or `KeyLabel`, takes the value of
/// that schema in `schemas`.
fn value_of(property: &Value, schemas: &Map<String, Value>) -> Option<FieldValue> {
    match property.get("$ref").and_then(Value::as_str) {
        Some(reference) => reference
            .strip_prefix("#/components/schemas/")
            .and_then(|name| schemas.get(name))
            .and_then(value_of_types),
        None => value_of_types(property),
    }
}

/// Whether `property` is an array whose items are texts.
fn is_a_list_of_texts(property: &Value) -> bool {
    property.pointer("/items/type").and_then(Value::as_str) == Some("string")
}

/// The value of a schema's `type`: text, a whole number or a yes/no, optional or not.
fn value_of_types(property: &Value) -> Option<FieldValue> {
    let types: Vec<&str> = match property.get("type") {
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let without_null: Vec<&str> = types.into_iter().filter(|kind| *kind != "null").collect();

    match without_null.as_slice() {
        ["array"] if is_a_list_of_texts(property) => Some(FieldValue::TextList),
        ["string"] => Some(FieldValue::Text),
        ["integer"] => Some(FieldValue::Integer),
        ["boolean"] => Some(FieldValue::Boolean),
        _ => None,
    }
}

fn read_examples(post: &Value, kind: OperationKind) -> Vec<Example> {
    let empty = Map::new();
    let requests = post
        .pointer("/requestBody/content/application~1json/examples")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let content = if kind == OperationKind::Stream {
        "text~1event-stream"
    } else {
        "application~1json"
    };
    let responses = post
        .pointer(&format!("/responses/200/content/{content}/examples"))
        .and_then(Value::as_object)
        .unwrap_or(&empty);

    requests
        .iter()
        .map(|(name, request)| {
            let given = responses
                .get(name)
                .map(|response| response["value"].clone())
                .unwrap_or(Value::Null);
            let (items, end) = if kind == OperationKind::Stream {
                let items = given["items"].as_array().cloned().unwrap_or_default();
                let end = match (given.get("response"), given.get("error")) {
                    (Some(response), _) => ExampleEnd::Response(response.clone()),
                    (None, Some(error)) => ExampleEnd::Error(error.clone()),
                    (None, None) => ExampleEnd::Continues,
                };

                (items, end)
            } else {
                (Vec::new(), ExampleEnd::Response(given))
            };

            Example {
                name: name.clone(),
                request: request["value"].as_object().cloned().unwrap_or_default(),
                items,
                end,
            }
        })
        .collect()
}

/// Gives every command and every stream its plan, the query of the same groups and name, if it
/// has one, and takes the plan flag off the queries.
fn attach_plans(operations: &mut [Operation]) {
    let plans: Vec<(String, Vec<String>, String, bool)> = operations
        .iter()
        .filter(|operation| operation.kind == OperationKind::Query)
        .map(|operation| {
            (
                operation.namespace.clone(),
                operation.groups.clone(),
                operation.name.clone(),
                operation.plan.is_some(),
            )
        })
        .collect();

    for operation in operations.iter_mut() {
        match operation.kind {
            OperationKind::Query => operation.plan = None,
            OperationKind::Command | OperationKind::Stream => {
                let plan = plans.iter().find(|(namespace, groups, name, _)| {
                    *namespace == operation.namespace
                        && *groups == operation.groups
                        && *name == operation.name
                });

                operation.plan = plan.map(|(namespace, groups, name, needs_consent)| {
                    let mut id = vec![namespace.clone()];
                    id.extend(groups.iter().cloned());
                    id.push("query".to_owned());
                    id.push(name.clone());

                    Plan {
                        operation_id: id.join("."),
                        needs_consent: *needs_consent,
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// An optional field of a schema of its own is `oneOf` of `null` and that schema, in either
    /// order; the schema, with its description, is what the field is.
    #[test]
    fn an_optional_field_of_a_schema_of_its_own_is_that_schema() {
        let schema = json!({"$ref": "#/components/schemas/KeyLabel", "description": "A label."});
        let nothing = json!({"type": "null"});

        let first = json!({"oneOf": [nothing, schema]});
        let second = json!({"oneOf": [schema, nothing]});

        assert_eq!(without_null(&first), &schema);
        assert_eq!(without_null(&second), &schema);
    }

    /// Anything else stays as it is: a plain type, `oneOf` without `null`, and `oneOf` of more
    /// than two schemas.
    #[test]
    fn a_field_that_is_no_optional_schema_stays() {
        let plain = json!({"type": ["string", "null"]});
        let two_schemas = json!({"oneOf": [{"type": "string"}, {"type": "integer"}]});
        let three = json!({"oneOf": [{"type": "null"}, {"type": "string"}, {"type": "integer"}]});

        for property in [plain, two_schemas, three] {
            assert_eq!(without_null(&property), &property);
        }
    }

    /// A field of a schema of its own takes the value of that schema's type.
    #[test]
    fn a_field_of_a_schema_of_its_own_takes_its_value() {
        let schemas = json!({
            "KeyLabel": {"type": "string", "pattern": "^[a-z][a-z0-9_-]{0,79}$"},
            "KoreaSafeInteger": {"type": "integer"},
        });
        let schemas = schemas.as_object().unwrap();
        let reference = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});

        assert_eq!(
            value_of(&reference("KeyLabel"), schemas),
            Some(FieldValue::Text)
        );
        assert_eq!(
            value_of(&reference("KoreaSafeInteger"), schemas),
            Some(FieldValue::Integer)
        );
        assert_eq!(value_of(&reference("Nowhere"), schemas), None);
    }

    /// The terminal refuses what is no neutral operation in the same words as Korea's readers.
    #[test]
    fn an_operation_with_parameters_or_an_unknown_identity_is_refused() {
        let schemas = Map::new();
        let refused = |post: Value| {
            read_operation("notes", "/query/show", &post, &schemas)
                .err()
                .unwrap()
                .to_string()
        };

        let with_parameters = json!({"operationId": "notes.query.show", "parameters": []});
        let named_none = json!({"operationId": "notes.query.show", "x-korea-identity": "none"});

        assert_eq!(
            refused(with_parameters),
            "operation `notes.query.show`: it has `parameters`, which a neutral operation does \
             not have"
        );
        assert_eq!(
            refused(named_none),
            "operation `notes.query.show`: its `x-korea-identity` is \"none\", not `required` \
             or `optional`"
        );
    }
}
