//! Built-in FHIRHelpers conversions apply however the library is included.

use octofhir_cql_elm::Library;
use octofhir_cql_eval::{CqlEngine, EvalError, EvaluationContext};
use octofhir_cql_types::CqlValue;
use serde_json::{Value, json};
use std::sync::Arc;

const NAMESPACED: &str = "http://hl7.org/fhir/Library/FHIRHelpers";

fn integer(n: i32) -> Value {
    json!({"type": "Literal", "valueType": "{urn:hl7-org:elm-types:r1}Integer", "value": n.to_string()})
}

fn library(elm: Value) -> Library {
    Library::from_json(&json!({ "library": elm }).to_string()).unwrap()
}

/// A library whose `ToInteger` always returns 0, so a result of 0 shows that
/// the call reached the loaded library.
fn helpers() -> Library {
    library(json!({
        "identifier": {"id": "FHIRHelpers", "version": "4.0.1"},
        "statements": {"def": [{
            "type": "FunctionDef", "name": "ToInteger",
            "operand": [{"name": "value"}],
            "expression": integer(0)
        }]}
    }))
}

fn call(path: &str, loaded: bool) -> Result<CqlValue, EvalError> {
    let main = library(json!({
        "identifier": {"id": "Main", "version": "1.0.0"},
        "includes": {"def": [{"localIdentifier": "Helpers", "path": path, "version": "4.0.1"}]},
        "statements": {"def": [{"name": "Result", "expression": {
            "type": "FunctionRef", "libraryName": "Helpers", "name": "ToInteger",
            "operand": [integer(5)]
        }}]}
    }));
    let mut ctx = EvaluationContext::new();
    ctx.set_main_library(Arc::new(main.clone()));
    if loaded {
        ctx.add_library(path, helpers());
    }
    CqlEngine::new().evaluate_expression(&main, "Result", &mut ctx)
}

#[test]
fn conversions_apply_to_plain_and_namespaced_includes() {
    for path in ["FHIRHelpers", NAMESPACED] {
        for loaded in [false, true] {
            assert_eq!(
                call(path, loaded).unwrap(),
                CqlValue::Integer(5),
                "{path}, loaded: {loaded}"
            );
        }
    }
}

#[test]
fn other_libraries_keep_their_own_functions() {
    for path in [
        "MyFHIRHelpers",
        "http://example.org/fhir/Library/MyFHIRHelpers",
    ] {
        assert_eq!(call(path, true).unwrap(), CqlValue::Integer(0), "{path}");
        assert!(matches!(
            call(path, false),
            Err(EvalError::UndefinedLibrary { .. })
        ));
    }
}
