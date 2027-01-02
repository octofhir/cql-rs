//! FHIR quantities with a comparator (`<15 'mg'`) follow FHIRHelpers.

use octofhir_cql::elm::Library;
use octofhir_cql::eval::fhir::InMemoryFhirData;
use octofhir_cql::eval::{CqlEngine, EvalError, EvalResult, EvaluationContext};
use octofhir_cql::model::fhir::json::fhir_to_cql;
use octofhir_cql::types::CqlValue;
use octofhir_cql::{CompiledLibrary, NoLibraries};
use serde_json::{Value, json};
use std::sync::Arc;

fn quantity(value: i32, comparator: Option<&str>) -> Value {
    let mut q =
        json!({"value": value, "unit": "mg", "system": "http://unitsofmeasure.org", "code": "mg"});
    if let Some(comparator) = comparator {
        q["comparator"] = json!(comparator);
    }
    q
}

/// Evaluate `expression` with `V` bound to the value of one Observation.
fn evaluate(key: &str, value: Value, expression: &str) -> EvalResult<CqlValue> {
    let source = format!(
        "library Comparator version '1.0.0'
         using FHIR version '4.0.1'
         include FHIRHelpers version '4.0.1'
         define V: First([Observation]).value
         define Result: {expression}"
    );
    let library = CompiledLibrary::compile_with(&source, &NoLibraries)
        .unwrap_or_else(|e| panic!("{expression}: {e}"));
    let mut observation = json!({"resourceType": "Observation", "id": "o1", "status": "final"});
    observation[key] = value;
    let mut data = InMemoryFhirData::new();
    data.add_json(&observation);
    let mut ctx = library.context().with_data_provider(Arc::new(data));
    library.evaluate_definition("Result", &mut ctx)
}

fn bounded(expression: &str) -> EvalResult<CqlValue> {
    evaluate("valueQuantity", quantity(15, Some("<")), expression)
}

fn assert_refused(result: EvalResult<CqlValue>, expression: &str) {
    match result {
        Err(EvalError::InvalidOperand { message, .. }) if message.contains("comparator") => {}
        other => panic!("{expression}: expected a comparator error, got {other:?}"),
    }
}

#[test]
fn use_as_a_system_quantity_is_an_error() {
    for expression in [
        "V as Quantity",
        "V as System.Quantity",
        "V is Quantity",
        "V = 15 'mg'",
        "V ~ 15 'mg'",
        "V < 20 'mg'",
        "V in Interval[10 'mg', 20 'mg']",
        "V in { 15 'mg' }",
        "Max({ V, 20 'mg' })",
        "{ V, 20 'mg' } X sort asc",
        "FHIRHelpers.ToQuantity(V)",
        "FHIRHelpers.ToValue(V)",
    ] {
        assert_refused(bounded(expression), expression);
    }
}

#[test]
fn fhir_elements_stay_readable() {
    for expression in [
        "V is FHIR.Quantity",
        "(V as FHIR.Quantity).comparator = '<'",
        "V.value = 15",
        "not (V is FHIR.CodeableConcept)",
        "not (V is String)",
        "V is not null",
    ] {
        assert_eq!(
            bounded(expression).unwrap(),
            CqlValue::Boolean(true),
            "{expression}"
        );
    }
}

#[test]
fn explicit_conversions_follow_fhir_helpers() {
    let check = |comparator, expression: &str| {
        assert_eq!(
            evaluate("valueQuantity", quantity(15, comparator), expression).unwrap(),
            CqlValue::Boolean(true),
            "{comparator:?}: {expression}"
        );
    };
    check(
        Some("<"),
        "FHIRHelpers.ToQuantityIgnoringComparator(V) = 15 'mg'",
    );
    for (comparator, expected) in [
        (Some("<"), "Interval[null as Quantity, 15 'mg')"),
        (Some("<="), "Interval[null as Quantity, 15 'mg']"),
        (Some(">="), "Interval[15 'mg', null as Quantity]"),
        (Some(">"), "Interval(15 'mg', null as Quantity]"),
        (None, "Interval[15 'mg', 15 'mg']"),
    ] {
        let result = evaluate(
            "valueQuantity",
            quantity(15, comparator),
            "FHIRHelpers.ToInterval(V)",
        )
        .unwrap();
        let expected = evaluate("valueQuantity", quantity(15, comparator), expected).unwrap();
        let (result, expected) = (
            result.as_interval().unwrap(),
            expected.as_interval().unwrap(),
        );
        assert_eq!(result.low(), expected.low(), "{comparator:?}");
        assert_eq!(result.high(), expected.high(), "{comparator:?}");
        assert_eq!(result.low_closed, expected.low_closed, "{comparator:?}");
        assert_eq!(result.high_closed, expected.high_closed, "{comparator:?}");
    }
    check(None, "V.comparator is null");
    check(
        None,
        "FHIRHelpers.ToQuantityIgnoringComparator(V) = 15 'mg'",
    );
    check(None, "(V as Quantity) < 20 'mg'");
}

#[test]
fn ranges_and_ratios_holding_a_comparator_are_refused() {
    let range = json!({"low": quantity(15, Some(">")), "high": quantity(20, None)});
    let ratio = json!({"numerator": quantity(15, Some("<")), "denominator": quantity(1, None)});
    for (key, value, fhir_type, refused) in [
        (
            "valueRange",
            &range,
            "FHIR.Range",
            ["V as Interval<Quantity>", "FHIRHelpers.ToInterval(V)"],
        ),
        (
            "valueRatio",
            &ratio,
            "FHIR.Ratio",
            ["V as Ratio", "FHIRHelpers.ToRatio(V)"],
        ),
    ] {
        assert_eq!(
            evaluate(key, value.clone(), &format!("V is {fhir_type}")).unwrap(),
            CqlValue::Boolean(true)
        );
        for expression in refused.into_iter().chain(["FHIRHelpers.ToValue(V)"]) {
            assert_refused(evaluate(key, value.clone(), expression), expression);
        }
    }
}

#[test]
fn reference_elm_is_handled_with_or_without_a_loaded_library() {
    let library = |elm: Value| Library::from_json(&json!({ "library": elm }).to_string()).unwrap();
    let cast = json!({"type": "As", "operand": {"type": "ParameterRef", "name": "V"},
        "asType": "{http://hl7.org/fhir}Quantity", "strict": false});
    let call = |name: &str| json!({"type": "FunctionRef", "libraryName": "FHIRHelpers", "name": name, "operand": [cast]});
    let main = library(json!({
        "identifier": {"id": "Main"},
        "includes": {"def": [{"localIdentifier": "FHIRHelpers", "path": "FHIRHelpers"}]},
        "parameters": {"def": [{"name": "V"}]},
        "statements": {"def": [
            {"name": "Cast", "expression": cast},
            {"name": "Quantity", "expression": call("ToQuantity")},
            {"name": "Interval", "expression": call("ToInterval")}
        ]}
    }));
    let helpers = library(json!({
        "identifier": {"id": "FHIRHelpers"},
        "statements": {"def": [{"type": "FunctionDef", "name": "ToQuantity",
            "operand": [{"name": "quantity"}], "expression": {"type": "Null"}}]}
    }));
    let value = fhir_to_cql(&quantity(15, Some("<")));
    for loaded in [false, true] {
        let mut ctx = EvaluationContext::new();
        ctx.set_main_library(Arc::new(main.clone()));
        ctx.set_parameter("V", value.clone());
        if loaded {
            ctx.add_library("FHIRHelpers", helpers.clone());
        }
        let mut run = |name| CqlEngine::new().evaluate_expression(&main, name, &mut ctx);
        assert_eq!(run("Cast").unwrap(), value);
        assert_refused(run("Quantity"), "ToQuantity");
        assert!(matches!(run("Interval").unwrap(), CqlValue::Interval(_)));
    }
}
