use std::sync::Arc;

use octofhir_cql::{
    CompiledLibrary, diagnostics::CQL0102, eval::fhir::InMemoryFhirData, types::CqlValue,
};
use serde_json::json;

#[test]
fn aliased_and_unqualified_retrieves_find_the_same_observation() {
    let library = CompiledLibrary::compile(
        "library Repro
         using FHIR version '4.0.1' called F
         define Unqualified: Count([Observation])
         define ViaAlias: Count([F.Observation])
         define Typed: 1 is System.Integer",
    )
    .unwrap();
    assert!(library.diagnostics().is_empty());
    let mut data = InMemoryFhirData::new();
    data.add_json(&json!({"resourceType": "Observation", "id": "o1", "status": "final"}));
    let mut ctx = library.context().with_data_provider(Arc::new(data));
    for name in ["Unqualified", "ViaAlias"] {
        assert_eq!(
            library.evaluate_definition(name, &mut ctx).unwrap(),
            CqlValue::Integer(1),
            "{name}"
        );
    }
}

#[test]
fn parameter_type_uses_the_declared_model_name() {
    let library = CompiledLibrary::compile(
        "library Repro
         using FHIR version '4.0.1' called F
         parameter Input F.Observation",
    )
    .unwrap();
    assert!(library.diagnostics().is_empty());
    let parameter = &library.elm().parameters.as_ref().unwrap().defs[0];
    let Some(octofhir_cql::elm::TypeSpecifier::Named(named)) = &parameter.parameter_type_specifier
    else {
        panic!("expected a named parameter type");
    };
    assert_eq!(named.namespace.as_deref(), Some("FHIR"));
    assert_eq!(named.name, "Observation");
}

#[test]
fn undeclared_models_are_reported_per_reference() {
    let library = CompiledLibrary::compile(
        "library Repro
         define Undeclared: Count([Measures.Observation])
         define Exclusion: not exists [Measures.\"Obs\"]
         define Typed: 1 is Measures.Obs
         define MissingUsing: [FHIR.Observation]",
    )
    .unwrap();
    let errors = library.diagnostics();
    assert_eq!(errors.len(), 4, "{errors:?}");
    for (error, model) in errors
        .iter()
        .zip(["Measures", "Measures", "Measures", "FHIR"])
    {
        assert_eq!(error.code(), CQL0102);
        assert!(error.to_string().contains(model), "{error}");
    }
}
