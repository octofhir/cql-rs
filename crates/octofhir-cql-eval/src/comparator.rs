//! FHIR quantities that carry a comparator (`<15 mg`).
//!
//! Such a quantity has no System.Quantity equivalent, so it is loaded as a
//! tuple that keeps its FHIR elements, and so is a Range or Ratio that holds
//! one. Following FHIRHelpers, using it as a System.Quantity is an error;
//! `ToInterval` and `ToQuantityIgnoringComparator` convert it explicitly.

use crate::error::{EvalError, EvalResult};
use octofhir_cql_model::fhir::json::UCUM_SYSTEM;
use octofhir_cql_types::{CqlInterval, CqlQuantity, CqlTuple, CqlType, CqlValue};

/// A FHIR Quantity with a comparator.
pub struct ComparatorQuantity<'a> {
    comparator: &'a str,
    quantity: CqlQuantity,
}

/// The system type that a kept FHIR value would have been loaded as.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Quantity,
    Range,
    Ratio,
}

fn shaped<'a>(value: &'a CqlValue, elements: &[&str]) -> Option<&'a CqlTuple> {
    let tuple = value.as_tuple()?;
    tuple
        .iter()
        .all(|(key, _)| {
            let key = key.strip_prefix('_').unwrap_or(key);
            matches!(key, "id" | "extension") || elements.contains(&key)
        })
        .then_some(tuple)
}

fn comparator_quantity(value: &CqlValue) -> Option<ComparatorQuantity<'_>> {
    let tuple = value.as_tuple()?;
    let comparator = tuple.get("comparator")?.as_string()?;
    let tuple = shaped(value, &["value", "comparator", "unit", "system", "code"])?;
    let text = |key| tuple.get(key).and_then(CqlValue::as_string);
    let unit = match (text("system"), text("code")) {
        (None | Some(UCUM_SYSTEM), Some(code)) => Some(code),
        _ => text("unit"),
    };
    Some(ComparatorQuantity {
        comparator,
        quantity: CqlQuantity {
            value: tuple.get("value")?.as_decimal()?,
            unit: unit.map(str::to_string),
        },
    })
}

fn holds_comparator(value: &CqlValue, parts: [&str; 2]) -> bool {
    value.as_tuple().is_some_and(|t| {
        parts
            .iter()
            .any(|part| t.get(part).and_then(comparator_quantity).is_some())
    }) && shaped(value, &parts).is_some()
}

/// Recognise a FHIR value that was kept as a tuple because of a comparator.
pub fn kept(value: &CqlValue) -> Option<Kept> {
    if !matches!(value, CqlValue::Tuple(_)) {
        None
    } else if comparator_quantity(value).is_some() {
        Some(Kept::Quantity)
    } else if holds_comparator(value, ["low", "high"]) {
        Some(Kept::Range)
    } else if holds_comparator(value, ["numerator", "denominator"]) {
        Some(Kept::Ratio)
    } else {
        None
    }
}

pub fn unsupported(operator: &str) -> EvalError {
    EvalError::invalid_operand(
        operator,
        "a FHIR Quantity with a comparator cannot be used as a System.Quantity",
    )
}

/// Fail when either operand of a comparison was kept because of a comparator.
pub fn check_operands(operator: &str, left: &CqlValue, right: &CqlValue) -> EvalResult<()> {
    if kept(left).is_some() || kept(right).is_some() {
        return Err(unsupported(operator));
    }
    Ok(())
}

/// FHIRHelpers conversions of quantities, including those with a comparator.
///
/// Returns `None` for calls that this module does not handle.
pub fn fhir_helpers_call(name: &str, args: &[CqlValue]) -> Option<EvalResult<CqlValue>> {
    let [arg] = args else {
        return None;
    };
    if let CqlValue::Quantity(_) = arg {
        return match name {
            "ToQuantityIgnoringComparator" => Some(Ok(arg.clone())),
            "ToInterval" => Some(Ok(CqlValue::Interval(CqlInterval::closed(
                CqlType::Quantity,
                arg.clone(),
                arg.clone(),
            )))),
            _ => None,
        };
    }
    let kind = kept(arg)?;
    let refuse = || Some(Err(unsupported(&format!("FHIRHelpers.{name}"))));
    match (kind, name) {
        (_, "ToValue")
        | (Kept::Quantity, "ToQuantity")
        | (Kept::Range, "ToInterval")
        | (Kept::Ratio, "ToRatio") => refuse(),
        (Kept::Quantity, "ToQuantityIgnoringComparator") => {
            Some(Ok(CqlValue::Quantity(comparator_quantity(arg)?.quantity)))
        }
        (Kept::Quantity, "ToInterval") => {
            let ComparatorQuantity {
                comparator,
                quantity,
            } = comparator_quantity(arg)?;
            let bound = Some(CqlValue::Quantity(quantity));
            let interval = |low, low_closed, high, high_closed| {
                CqlValue::Interval(CqlInterval::new(
                    CqlType::Quantity,
                    low,
                    low_closed,
                    high,
                    high_closed,
                ))
            };
            match comparator {
                "<" => Some(Ok(interval(None, true, bound, false))),
                "<=" => Some(Ok(interval(None, true, bound, true))),
                ">=" => Some(Ok(interval(bound, true, None, true))),
                ">" => Some(Ok(interval(bound, false, None, true))),
                _ => refuse(),
            }
        }
        _ => None,
    }
}
