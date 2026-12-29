use octofhir_cql::{CompiledLibrary, eval::fhir::InMemoryFhirData, types::CqlValue};
use serde_json::json;
use std::sync::Arc;

#[test]
fn resolve_overloads_by_type_and_conversion_cost() {
    let lib = CompiledLibrary::compile(
        "library Repro
         using FHIR version '4.0.1'
         define function Resource(r FHIR.Condition): 'Condition'
         define function Resource(r FHIR.Observation): 'Observation'
         define function Resource(r FHIR.Identifier): 'Identifier'
         define FhirType: Resource(First([Observation]))
         define ElementType: Resource(First(First([Observation]).identifier))
         define function Number(x Decimal): 'Decimal'
         define function Number(x Integer): 'Integer'
         define ExactMatch: Number(1)
         define RuntimeMatch: Number(1 + 2)
         define function Kind(x Integer): 'Integer'
         define function Kind(x String): 'String'
         define TypedNull: Kind(null as String)
         define NoMatch: Kind(true)
         define Ambiguous: Kind(null)",
    )
    .unwrap();
    let mut data = InMemoryFhirData::new();
    data.add_json(
        &json!({"resourceType":"Observation","identifier":[{"system":"urn:test","value":"1"}]}),
    );
    let mut ctx = lib.context().with_data_provider(Arc::new(data));
    for (name, expected) in [
        ("FhirType", "Observation"),
        ("ElementType", "Identifier"),
        ("ExactMatch", "Integer"),
        ("RuntimeMatch", "Integer"),
        ("TypedNull", "String"),
    ] {
        assert_eq!(
            lib.evaluate_definition(name, &mut ctx).unwrap(),
            CqlValue::string(expected),
            "{name}"
        );
    }
    for name in ["NoMatch", "Ambiguous"] {
        assert!(
            lib.evaluate_definition(name, &mut ctx)
                .unwrap_err()
                .to_string()
                .contains("Kind")
        );
    }
}

#[test]
fn included_overloads_resolve_typed_null_alongside_dynamic_operands() {
    let load = |name: &str, _: Option<&str>| {
        (name == "Shared").then(|| {
            "library Shared
        define function Kind(n Integer, x Integer): 'Integer'
        define function Kind(n Integer, x String): 'String'"
                .to_owned()
        })
    };
    let lib = CompiledLibrary::compile_with(
        "library Main
        include Shared called S
        define Value: S.Kind(Count({1, 2}), null as String)",
        &load,
    )
    .unwrap();
    assert_eq!(
        lib.evaluate_definition("Value", &mut lib.context())
            .unwrap(),
        CqlValue::string("String")
    );
}
