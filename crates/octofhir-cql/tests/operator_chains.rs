use octofhir_cql::{CompiledLibrary, types::CqlValue};

#[test]
fn long_chains_on_a_worker_stack() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            for (term, op, n, expected) in [
                ("false", " or ", 101, CqlValue::Boolean(false)),
                ("false", " or ", 3000, CqlValue::Boolean(false)),
                ("true", " and ", 2000, CqlValue::Boolean(true)),
                ("1", " + ", 101, CqlValue::Integer(101)),
                ("1", " - ", 101, CqlValue::Integer(-99)),
            ] {
                let source = format!("library Repro\ndefine Chain: {}", vec![term; n].join(op));
                let lib = CompiledLibrary::compile(&source).unwrap();
                for depth in [100, 10000] {
                    let mut ctx = lib.context().with_max_recursion_depth(depth);
                    assert_eq!(
                        lib.evaluate_definition("Chain", &mut ctx).unwrap(),
                        expected
                    );
                }
            }
            for expr in [
                vec!["prop"; 3000].join("."),
                vec!["1"; 3000].join(" - "),
                format!("{}true", "not ".repeat(3000)),
            ] {
                assert!(
                    CompiledLibrary::compile(&format!("library Repro\ndefine Chain: {expr}"))
                        .is_err()
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn mixed_logical_runs_preserve_left_associativity() {
    let lib = CompiledLibrary::compile(
        "library Repro
        define Mixed: true or false xor true
        define Unknown: null or false or false
        define function Loop(n Integer): Loop(n)
        define Recursive: Loop(1)",
    )
    .unwrap();
    let mut ctx = lib.context().with_max_recursion_depth(3);
    assert!(matches!(
        lib.evaluate_definition("Recursive", &mut ctx),
        Err(octofhir_cql::eval::EvalError::RecursionLimit)
    ));
    assert_eq!(ctx.recursion_depth(), 0);
    assert_eq!(
        lib.evaluate_definition("Mixed", &mut ctx).unwrap(),
        CqlValue::Boolean(false)
    );
    assert_eq!(
        lib.evaluate_definition("Unknown", &mut ctx).unwrap(),
        CqlValue::Null
    );
}
