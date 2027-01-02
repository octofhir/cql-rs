//! `Message` with severity `Error` stops evaluation.

use octofhir_cql::{CompiledLibrary, eval::EvalError, eval::EvalResult, types::CqlValue};

fn evaluate(expression: &str) -> EvalResult<CqlValue> {
    let source = format!("library MessageSeverity version '1.0.0'\ndefine Result: {expression}\n");
    let library = CompiledLibrary::compile(&source).expect("compile Message expression");
    let mut context = library.context();
    library.evaluate_definition("Result", &mut context)
}

#[test]
fn error_severity_stops_evaluation() {
    let error = evaluate("Message(1, true, 'E100', 'Error', 'Invalid input')").unwrap_err();
    match &error {
        EvalError::Message { code, message } => {
            assert_eq!(code, "E100");
            assert_eq!(message, "Invalid input");
        }
        other => panic!("expected a Message error, got {other:?}"),
    }
    assert!(error.to_string().contains("E100: Invalid input"), "{error}");
}

#[test]
fn other_messages_return_the_source() {
    for expression in [
        "Message(1, false, 'E100', 'Error', 'Invalid input')",
        "Message(1, null as Boolean, 'E100', 'Error', 'Invalid input')",
        "Message(1, true, 'W100', 'Warning', 'Check input')",
        "Message(1, true, 'T100', 'Trace', 'Input seen')",
        "Message(1, true, 'M100', 'Message', 'Input seen')",
    ] {
        assert_eq!(
            evaluate(expression).unwrap(),
            CqlValue::Integer(1),
            "{expression}"
        );
    }
}
