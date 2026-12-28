use octofhir_cql::eval::{DataRetrieverAdapter, TerminologyAdapter};
use octofhir_cql::model::{DataRetriever, DataRetrieverError};
use octofhir_cql::types::{CqlCode, CqlInterval};
use octofhir_fhir_model::{
    error::{ModelError, Result},
    terminology::*,
};

use octofhir_cql::{
    CompiledLibrary,
    eval::{EvalError, fhir::InMemoryFhirData},
    types::CqlValue,
};
use serde_json::json;
use std::sync::Arc;

const URL: &str = "http://example.org/ValueSet/x";

fn library(version: &str) -> CompiledLibrary {
    CompiledLibrary::compile(&format!(
        r#"
        library Repro version '1.0.0'
        using FHIR version '4.0.1'
        valueset "VS": '{URL}' version '{version}'
        define "Retrieve": [Observation: "VS"]
        define "Membership": exists ([Observation] O where O.code in "VS")
        define "Exclusion": not exists [Observation: "VS"]
    "#
    ))
    .unwrap()
}

fn observations() -> InMemoryFhirData {
    let mut data = InMemoryFhirData::new();
    data.add_json(&json!({"resourceType":"Observation","status":"final",
        "code":{"coding":[{"system":"http://loinc.org","code":"1111-1"}]}}));
    data
}

#[test]
fn unresolved_value_set_fails_even_under_negation() {
    let lib = library("missing");
    let data = Arc::new(observations());
    let mut ctx = lib
        .context()
        .with_data_provider(data.clone())
        .with_terminology_provider(data.clone());
    for definition in ["Retrieve", "Membership", "Exclusion"] {
        let err = lib.evaluate_definition(definition, &mut ctx).unwrap_err();
        assert!(
            matches!(err,EvalError::ValueSetNotFound { ref name } if name == &format!("{URL}|missing")),
            "{err}"
        );
    }
    let mut ctx = lib.context().with_data_provider(data);
    assert!(
        matches!(lib.evaluate_definition("Membership",&mut ctx), Err(EvalError::TerminologyError{message}) if message.contains(URL))
    );
    assert!(matches!(
        lib.evaluate_definition("Retrieve", &mut ctx),
        Err(EvalError::ValueSetNotFound { .. })
    ));
}

#[test]
fn versioned_and_empty_expansions_are_distinct() {
    let mut data = observations();
    for (version, contains) in [
        ("1", json!([{"system":"http://loinc.org","code":"1111-1"}])),
        ("2", json!([])),
    ] {
        data.add_json(&json!({"resourceType":"ValueSet","url":URL,"version":version,"expansion":{"contains":contains}}));
    }
    let data = Arc::new(data);
    for (version, expected) in [("1", true), ("2", false)] {
        let lib = library(version);
        assert_eq!(lib.value_set_ids(), [format!("{URL}|{version}")]);
        let mut ctx = lib
            .context()
            .with_data_provider(data.clone())
            .with_terminology_provider(data.clone());
        assert_eq!(
            lib.evaluate_definition("Membership", &mut ctx).unwrap(),
            CqlValue::Boolean(expected)
        );
        assert_eq!(
            lib.evaluate_definition("Exclusion", &mut ctx).unwrap(),
            CqlValue::Boolean(!expected)
        );
        let mut ctx = lib.context().with_data_provider(data.clone());
        assert_eq!(
            lib.evaluate_definition("Exclusion", &mut ctx).unwrap(),
            CqlValue::Boolean(!expected)
        );
    }
}

#[derive(Debug)]
struct Offline;

#[async_trait::async_trait]
impl TerminologyProvider for Offline {
    async fn validate_code_vs(
        &self,
        id: &str,
        _: Option<&str>,
        _: &str,
        _: Option<&str>,
    ) -> Result<ValidationResult> {
        assert_eq!(id, format!("{URL}|1"));
        Err(ModelError::generic("offline"))
    }
    async fn expand_valueset(
        &self,
        id: &str,
        _: Option<&ExpansionParameters>,
    ) -> Result<ValueSetExpansion> {
        assert_eq!(id, format!("{URL}|1"));
        Err(ModelError::generic("offline"))
    }
    async fn validate_code(&self, _: &str, _: &str, _: Option<&str>) -> Result<bool> {
        unreachable!()
    }
    async fn translate_code(&self, _: &str, _: &str, _: Option<&str>) -> Result<TranslationResult> {
        unreachable!()
    }
    async fn lookup_code(
        &self,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: Option<Vec<&str>>,
    ) -> Result<LookupResult> {
        unreachable!()
    }
    async fn subsumes(&self, _: &str, _: &str, _: &str) -> Result<SubsumptionResult> {
        unreachable!()
    }
    async fn test_connection(&self) -> Result<ConnectionStatus> {
        unreachable!()
    }
}

#[test]
fn terminology_errors_reach_all_definitions() {
    let lib = library("1");
    let mut ctx = lib
        .context()
        .with_data_provider(Arc::new(observations()))
        .with_terminology_provider(Arc::new(TerminologyAdapter::new(Arc::new(Offline))));
    for name in ["Retrieve", "Membership", "Exclusion"] {
        let err = lib.evaluate_definition(name, &mut ctx).unwrap_err();
        assert!(
            matches!(err,EvalError::TerminologyError{ref message} if message.contains("offline") && message.contains(&format!("{URL}|1"))),
            "{err}"
        );
    }
}

#[async_trait::async_trait]
impl DataRetriever for Offline {
    async fn retrieve(
        &self,
        _: &str,
        _: &str,
        _: Option<&str>,
        codes: Option<&[CqlCode]>,
        vs: Option<&str>,
        _: Option<&str>,
        _: Option<&CqlInterval>,
    ) -> std::result::Result<Vec<CqlValue>, DataRetrieverError> {
        assert_eq!(codes.unwrap().len(), 1);
        assert!(vs.is_none());
        Err(DataRetrieverError::NetworkError("offline".into()))
    }
}

#[test]
fn retriever_never_receives_a_dropped_filter_and_reports_errors() {
    let adapter = Arc::new(DataRetrieverAdapter::new(Arc::new(Offline), "Patient"));
    let lib = library("1");
    let mut ctx = lib.context().with_data_provider(adapter.clone());
    assert!(
        matches!(lib.evaluate_definition("Retrieve",&mut ctx),Err(EvalError::ValueSetNotFound{name}) if name==format!("{URL}|1"))
    );
    for empty in [true, false] {
        let mut data = observations();
        let contains = if empty {
            json!([])
        } else {
            json!([{"system":"s","code":"c"}])
        };
        data.add_json(&json!({"resourceType":"ValueSet","url":URL,"version":"1","expansion":{"contains":contains}}));
        let mut ctx = lib
            .context()
            .with_data_provider(adapter.clone())
            .with_terminology_provider(Arc::new(data));
        let result = lib.evaluate_definition("Exclusion", &mut ctx);
        if empty {
            assert_eq!(result.unwrap(), CqlValue::Boolean(true));
        } else {
            assert!(
                matches!(result,Err(EvalError::DataProviderError{message}) if message.contains("offline"))
            );
        }
    }
}

#[test]
fn unversioned_lookup_and_unsupported_operands() {
    use octofhir_cql::eval::TerminologyProvider as _;
    let mut data = observations();
    data.add_json(&json!({"resourceType":"ValueSet","url":URL,"expansion":{"contains":[]}}));
    assert_eq!(
        data.try_in_value_set(&CqlValue::Integer(1), URL).unwrap(),
        None
    );
    let lib = CompiledLibrary::compile(&format!(
        r#"
        library Unversioned
        using FHIR version '4.0.1'
        valueset "VS": '{URL}'
        define "Exclusion": not exists [Observation: "VS"]
    "#
    ))
    .unwrap();
    let data = Arc::new(data);
    let mut ctx = lib
        .context()
        .with_data_provider(data.clone())
        .with_terminology_provider(data);
    assert_eq!(
        lib.evaluate_definition("Exclusion", &mut ctx).unwrap(),
        CqlValue::Boolean(true)
    );
}
