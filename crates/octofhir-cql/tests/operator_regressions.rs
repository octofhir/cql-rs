use octofhir_cql::{CompiledLibrary, types::CqlValue};

fn check_expressions(cases: &[(&str, &str)]) {
    let mut source = String::from("library OperatorRegressions version '1.0.0'\n");
    for (index, (expression, expected)) in cases.iter().enumerate() {
        let assertion = if *expected == "null" {
            format!("({expression}) is null")
        } else {
            format!("({expression}) = ({expected})")
        };
        source.push_str(&format!("define Case{index}: {assertion}\n"));
    }

    let library = CompiledLibrary::compile(&source).expect("compile regression expressions");
    let mut context = library.context();
    for (index, (expression, expected)) in cases.iter().enumerate() {
        let result = library.evaluate_definition(&format!("Case{index}"), &mut context);
        assert!(
            matches!(result, Ok(CqlValue::Boolean(true))),
            "{expression} should yield {expected}, assertion yielded {result:?}"
        );
    }
}

#[test]
fn integer_rounding_checks_the_result_range() {
    check_expressions(&[
        ("Ceiling(2147483648.2)", "null"),
        ("Ceiling(-2147483649.2)", "null"),
        ("Ceiling(2147483647.1)", "null"),
        ("Ceiling(-2147483648.9)", "minimum Integer"),
        ("Floor(2147483648.2)", "null"),
        ("Floor(-2147483648.1)", "null"),
        ("Floor(2147483647.9)", "maximum Integer"),
        ("Truncate(2147483648.2)", "null"),
        ("Truncate(-2147483649.2)", "null"),
        ("Truncate(2147483647.9)", "maximum Integer"),
        ("Truncate(-2147483648.9)", "minimum Integer"),
    ]);
}

#[test]
fn round_moves_midpoints_away_from_zero() {
    check_expressions(&[
        ("Round(-0.5)", "-1.0"),
        ("Round(-1.5)", "-2.0"),
        ("Round(-1.25, 1)", "-1.3"),
        ("Round(-15.0, -1)", "-20.0"),
        ("Round(1.25, 1)", "1.3"),
        ("Round(-1.24, 1)", "-1.2"),
    ]);
}

#[test]
fn arithmetic_overflow_returns_null() {
    check_expressions(&[
        ("2147483647 + 1", "null"),
        ("(minimum Integer) - 1", "null"),
        ("(maximum Integer) * 2", "null"),
        ("-(minimum Integer)", "null"),
        ("Abs(minimum Integer)", "null"),
        ("(maximum Long) + 1L", "null"),
        ("1 + (maximum Long)", "null"),
        ("(minimum Long) - 1", "null"),
        ("(maximum Long) * 2L", "null"),
        ("-(minimum Long)", "null"),
        ("Abs(minimum Long)", "null"),
        ("Exp(1000)", "null"),
        ("Exp(0)", "1.0"),
    ]);
}

#[test]
fn calendar_and_ucum_durations_use_cql_comparison_rules() {
    check_expressions(&[
        ("1 day = 1 'd'", "true"),
        ("1 week = 1 'wk'", "true"),
        ("14 days > 10 'd'", "true"),
        ("1 'wk' < 8 days", "true"),
        ("1 week = 7 days", "true"),
        ("1 day = 24 'h'", "true"),
        ("1 second ~ 1000 milliseconds", "true"),
        ("1 day != 24 hours", "false"),
        ("1 year = 12 months", "true"),
        ("1 year = 1 'a'", "null"),
        ("1 year > 365 'd'", "null"),
        ("1 'mo' <= 1 month", "null"),
        ("1 'mo' != 1 month", "null"),
        ("1 'mo' ~ 1 month", "true"),
        ("1 year ~ 1 'a'", "true"),
        ("1 year ~ 365 days", "true"),
        ("30 days ~ 1 month", "true"),
        ("1 year ~ 360 days", "false"),
        ("1 year ~ 365 'd'", "false"),
    ]);
}

#[test]
fn datetime_comparisons_respect_timezone_offsets() {
    // 20:30 UTC on March 1 and 04:00 UTC on March 2.
    check_expressions(&[
        (
            "@2024-03-02T02:00:00+05:30 < @2024-03-01T23:00:00-05:00",
            "true",
        ),
        (
            "@2024-03-01T23:00:00-05:00 >= @2024-03-02T02:00:00+05:30",
            "true",
        ),
        ("@2024-03-02T02:00:00+05:30 = @2024-03-01T20:30:00Z", "true"),
        (
            "@2024-03-02T02:00:00+05:30 = @2024-03-02T02:00:00Z",
            "false",
        ),
        (
            "@2024-03-01T23:00:00-05:00 same or after @2024-03-02T01:00:00Z",
            "true",
        ),
        (
            "@2024-03-01T01:00:00Z same or before @2024-03-01T23:00:00-05:00",
            "true",
        ),
        (
            "@2024-03-01T23:00:00-05:00 after hour of @2024-03-02T02:00:00+05:30",
            "true",
        ),
        (
            "@2024-03-02T02:00:00+05:30 before hour of @2024-03-01T23:00:00-05:00",
            "true",
        ),
        (
            "First({ @2024-03-01T23:00:00-05:00, @2024-03-02T02:00:00+05:30 } D sort asc) = @2024-03-01T20:30:00Z",
            "true",
        ),
    ]);
}
