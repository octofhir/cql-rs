use octofhir_cql::{CompiledLibrary, diagnostics::CQL0114, types::CqlValue};

#[test]
fn report_cycles_but_keep_the_library_usable() {
    let lib = CompiledLibrary::compile(
        r#"library Repro
         define "A": "B"
         define "B": "A"
         define function Countdown(n Integer): if n <= 0 then 0 else Countdown(n - 1)
         define "Recursive": Countdown(3)
         define "Unrelated": 1
         define function F(n Integer): F('valid')
         define function F(n String): n
         define Valid: F(1)
         define function Loop(x Integer): Loop(x)
         define function Loop(x String): x
         define Mixed: Back()
         define function Back(): Mixed"#,
    )
    .unwrap();
    let diags = lib.diagnostics();
    assert_eq!(diags.len(), 4, "{diags:?}");
    for (error, cycle) in diags.iter().zip([
        "A -> B -> A",
        "Countdown -> Countdown",
        "Loop -> Loop",
        "Mixed -> Back -> Mixed",
    ]) {
        assert_eq!(error.code(), CQL0114);
        assert!(error.to_string().contains(cycle), "{error}");
    }
    let mut ctx = lib.context();
    assert_eq!(
        lib.evaluate_definition("Unrelated", &mut ctx).unwrap(),
        CqlValue::Integer(1)
    );
    assert_eq!(
        lib.evaluate_definition("Recursive", &mut ctx).unwrap(),
        CqlValue::Integer(0)
    );
    assert_eq!(
        lib.evaluate_definition("Valid", &mut ctx).unwrap(),
        CqlValue::string("valid")
    );
}
