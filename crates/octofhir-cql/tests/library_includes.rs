use octofhir_cql::{CompiledLibrary, diagnostics::CQL0103, types::CqlValue};
use rstest::rstest;

fn load(name: &str, version: Option<&str>) -> Option<String> {
    let source = match (name, version) {
        ("Shared", Some("1.0.0")) => "library Shared version '1.0.0'\ndefine Value: 1",
        ("Shared", None | Some("2.0.0")) => "library Shared version '2.0.0'\ndefine Value: 2",
        ("Other", None) => {
            "library Other
             include Shared version '2.0.0' called S
             define ViaShared: S.Value"
        }
        _ => return None,
    };
    Some(source.to_string())
}

#[rstest]
#[case::direct(
    "library Main
     include Shared version '1.0.0' called S1
     include Shared version '2.0.0' called S2
     define V1: S1.Value
     define V2: S2.Value"
)]
#[case::transitive(
    "library Main
     include Shared version '1.0.0' called S1
     include Other called O
     define V1: S1.Value
     define V2: O.ViaShared"
)]
fn conflicting_include_versions_fail_compilation(#[case] source: &str) {
    let error = CompiledLibrary::compile_with(source, &load).unwrap_err();
    assert_eq!(error.code(), CQL0103);
    let message = error.to_string();
    for detail in ["Shared", "1.0.0", "2.0.0"] {
        assert!(message.contains(detail), "missing {detail:?} in {message}");
    }
}

#[test]
fn includes_resolving_to_the_same_version_share_one_library() {
    let source = "library Main
                  include Shared called S
                  include Other called O
                  define Direct: S.Value
                  define Transitive: O.ViaShared";
    let library = CompiledLibrary::compile_with(source, &load).unwrap();
    assert!(library.diagnostics().is_empty());
    assert_eq!(
        library.included().map(|(name, _)| name).collect::<Vec<_>>(),
        ["Shared", "Other"]
    );
    let results = library.evaluate(&mut library.context()).unwrap();
    assert_eq!(results["Direct"], CqlValue::Integer(2));
    assert_eq!(results["Transitive"], CqlValue::Integer(2));
}
