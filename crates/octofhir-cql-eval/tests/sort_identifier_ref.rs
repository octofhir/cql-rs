//! `IdentifierRef` inside a sort expression names a property of the element being sorted.

use octofhir_cql_elm::Expression;
use octofhir_cql_eval::{CqlEngine, EvalError, EvaluationContext};
use octofhir_cql_types::CqlValue;
use serde_json::{Value, json};

fn row(n: i32) -> Value {
    json!({"type": "Tuple", "element": [{"name": "n", "value": {
        "type": "Literal", "valueType": "{urn:hl7-org:elm-types:r1}Integer", "value": n.to_string()
    }}]})
}

fn evaluate(elm: Value) -> Result<CqlValue, EvalError> {
    let expr: Expression = serde_json::from_value(elm).unwrap();
    CqlEngine::new().evaluate(&expr, &mut EvaluationContext::new())
}

#[test]
fn sort_expression_reads_properties_of_the_sorted_element() {
    // `{ Tuple { n: 3 }, ... } X sort by n + 0 desc`, as the reference translator emits it.
    let sorted = evaluate(json!({
        "type": "Query",
        "source": [{"alias": "X", "expression": {"type": "List", "element": [row(1), row(3), row(2)]}}],
        "sort": {"by": [{"type": "ByExpression", "direction": "desc", "expression": {
            "type": "Add",
            "operand": [
                {"type": "IdentifierRef", "name": "n"},
                {"type": "Literal", "valueType": "{urn:hl7-org:elm-types:r1}Integer", "value": "0"}
            ]
        }}]}
    }))
    .unwrap();
    let keys: Vec<_> = sorted
        .as_list()
        .unwrap()
        .iter()
        .map(|r| {
            r.as_tuple()
                .unwrap()
                .get("n")
                .unwrap()
                .as_integer()
                .unwrap()
        })
        .collect();
    assert_eq!(keys, [3, 2, 1]);
}

#[test]
fn identifier_ref_outside_a_sort_is_still_undefined() {
    let error = evaluate(json!({"type": "IdentifierRef", "name": "n"})).unwrap_err();
    assert!(matches!(error, EvalError::UndefinedAlias { .. }), "{error}");
}
