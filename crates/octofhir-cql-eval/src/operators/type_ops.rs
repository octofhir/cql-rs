//! Type Operators for CQL
//!
//! Implements: As, Is, Convert, CanConvert, ToBoolean, ToChars, ToConcept,
//! ToDate, ToDateTime, ToDecimal, ToInteger, ToLong, ToList, ToQuantity,
//! ToRatio, ToString, ToTime, ConvertsToXxx

use crate::comparator::{self, Kept};
use crate::context::EvaluationContext;
use crate::engine::CqlEngine;
use crate::error::{EvalError, EvalResult};
use bigdecimal::BigDecimal;
use num_traits::{One, ToPrimitive, Zero};
use octofhir_cql_elm::{
    AsExpression, CanConvertExpression, ConvertExpression, IsExpression, TypeSpecifier,
    UnaryExpression,
};
use octofhir_cql_types::{
    CqlConcept, CqlDate, CqlDateTime, CqlList, CqlQuantity, CqlRatio, CqlTime, CqlType, CqlValue,
};
use std::str::FromStr;

impl CqlEngine {
    /// Evaluate As operator (type cast)
    pub fn eval_as(
        &self,
        expr: &AsExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;

        if operand.is_null() {
            // For List type, return an empty list instead of null
            // This makes Length(null as List<T>) return 0 as per CQL spec
            if let Some(TypeSpecifier::List(_)) = &expr.as_type_specifier {
                return Ok(CqlValue::List(CqlList::new(CqlType::Any)));
            }
            return Ok(CqlValue::Null);
        }

        let matches = match (&expr.as_type_specifier, &expr.as_type) {
            (Some(ts), _) => test_type(&operand, ts, "As")?,
            (None, Some(name)) => test_named_type(&operand, name, "As")?,
            (None, None) => true,
        };
        if matches {
            Ok(operand)
        } else if expr.strict.unwrap_or(false) {
            Err(EvalError::cast_error(
                operand.get_type().name(),
                type_display(expr),
                "run-time type does not match",
            ))
        } else {
            // CQL 1.5 §22.1 As: a non-strict cast of a mismatching value is null.
            Ok(CqlValue::Null)
        }
    }

    /// Evaluate Is operator (type check)
    pub fn eval_is(
        &self,
        expr: &IsExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;

        if operand.is_null() {
            return Ok(CqlValue::Boolean(false));
        }

        let matches = if let Some(is_type) = &expr.is_type {
            test_named_type(&operand, is_type, "Is")?
        } else if let Some(is_type_specifier) = &expr.is_type_specifier {
            test_type(&operand, is_type_specifier, "Is")?
        } else {
            true // No type specified
        };
        Ok(CqlValue::Boolean(matches))
    }

    /// Evaluate Convert operator
    pub fn eval_convert(
        &self,
        expr: &ConvertExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;

        if operand.is_null() {
            return Ok(CqlValue::Null);
        }

        // Get the target type from to_type or to_type_specifier
        let target_type = if let Some(to_type) = &expr.to_type {
            to_type.clone()
        } else if let Some(TypeSpecifier::Named(n)) = &expr.to_type_specifier {
            // Just use the name - we'll normalize it below
            n.name.clone()
        } else {
            return Ok(operand); // Complex types not yet supported for casting or no type specified
        };

        // Normalize type name (remove various prefixes)
        let target_normalized = target_type
            .strip_prefix("System.")
            .or_else(|| target_type.strip_prefix("{urn:hl7-org:elm-types:r1}"))
            .or_else(|| target_type.strip_prefix("http://hl7.org/fhirpath/System."))
            .unwrap_or(&target_type);

        // Perform conversion based on target type
        match target_normalized {
            "Boolean" => to_boolean(&operand),
            "Integer" => to_integer(&operand),
            "Long" => to_long(&operand),
            "Decimal" => to_decimal(&operand),
            "String" => to_string(&operand),
            "Date" => to_date(&operand),
            "DateTime" => to_datetime(&operand),
            "Time" => to_time(&operand),
            "Quantity" => to_quantity(&operand),
            _ => Ok(operand), // Unknown type, return as-is
        }
    }

    /// Evaluate CanConvert operator
    pub fn eval_can_convert(
        &self,
        expr: &CanConvertExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;

        if operand.is_null() {
            return Ok(CqlValue::Boolean(true)); // Null can convert to any type
        }

        // Simplified - assume conversion is possible
        Ok(CqlValue::Boolean(true))
    }

    /// Evaluate ToBoolean
    pub fn eval_to_boolean(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_boolean(&operand)
    }

    /// Evaluate ToChars - converts string to list of characters
    pub fn eval_to_chars(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;

        match &operand {
            CqlValue::Null => Ok(CqlValue::Null),
            CqlValue::String(s) => {
                let chars: Vec<CqlValue> =
                    s.chars().map(|c| CqlValue::String(c.to_string())).collect();
                Ok(CqlValue::List(CqlList {
                    element_type: CqlType::String,
                    elements: chars,
                }))
            }
            _ => Err(EvalError::conversion_error(
                operand.get_type().name(),
                "List<String>",
            )),
        }
    }

    /// Evaluate ToConcept
    pub fn eval_to_concept(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;

        match &operand {
            CqlValue::Null => Ok(CqlValue::Null),
            CqlValue::Code(code) => Ok(CqlValue::Concept(CqlConcept::from_code(code.clone()))),
            CqlValue::Concept(c) => Ok(CqlValue::Concept(c.clone())),
            _ => Err(EvalError::conversion_error(
                operand.get_type().name(),
                "Concept",
            )),
        }
    }

    /// Evaluate ToDate
    pub fn eval_to_date(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_date(&operand)
    }

    /// Evaluate ToDateTime
    pub fn eval_to_datetime(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_datetime(&operand)
    }

    /// Evaluate ToDecimal
    pub fn eval_to_decimal(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_decimal(&operand)
    }

    /// Evaluate ToInteger
    pub fn eval_to_integer(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_integer(&operand)
    }

    /// Evaluate ToLong
    pub fn eval_to_long(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_long(&operand)
    }

    /// Evaluate ToList
    pub fn eval_to_list(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;

        match &operand {
            CqlValue::Null => Ok(CqlValue::List(CqlList::new(CqlType::Any))),
            CqlValue::List(l) => Ok(CqlValue::List(l.clone())),
            _ => Ok(CqlValue::List(CqlList::from_elements(vec![operand]))),
        }
    }

    /// Evaluate ToQuantity
    pub fn eval_to_quantity(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_quantity(&operand)
    }

    /// Evaluate ToRatio
    pub fn eval_to_ratio(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;

        match &operand {
            CqlValue::Null => Ok(CqlValue::Null),
            CqlValue::Ratio(r) => Ok(CqlValue::Ratio(r.clone())),
            CqlValue::String(s) => parse_ratio_string(s),
            _ => Err(EvalError::conversion_error(
                operand.get_type().name(),
                "Ratio",
            )),
        }
    }

    /// Evaluate ToString
    pub fn eval_to_string(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_string(&operand)
    }

    /// Evaluate ToTime
    pub fn eval_to_time(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        to_time(&operand)
    }

    /// Evaluate ConvertsToBoolean
    pub fn eval_converts_to_boolean(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        Ok(CqlValue::Boolean(to_boolean(&operand).is_ok()))
    }

    /// Evaluate ConvertsToDate
    pub fn eval_converts_to_date(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        Ok(CqlValue::Boolean(
            to_date(&operand).is_ok() && !to_date(&operand)?.is_null(),
        ))
    }

    /// Evaluate ConvertsToDateTime
    pub fn eval_converts_to_datetime(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        Ok(CqlValue::Boolean(
            to_datetime(&operand).is_ok() && !to_datetime(&operand)?.is_null(),
        ))
    }

    /// Evaluate ConvertsToDecimal
    pub fn eval_converts_to_decimal(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        Ok(CqlValue::Boolean(
            to_decimal(&operand).is_ok() && !to_decimal(&operand)?.is_null(),
        ))
    }

    /// Evaluate ConvertsToInteger
    pub fn eval_converts_to_integer(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        Ok(CqlValue::Boolean(
            to_integer(&operand).is_ok() && !to_integer(&operand)?.is_null(),
        ))
    }

    /// Evaluate ConvertsToLong
    pub fn eval_converts_to_long(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        Ok(CqlValue::Boolean(
            to_long(&operand).is_ok() && !to_long(&operand)?.is_null(),
        ))
    }

    /// Evaluate ConvertsToQuantity
    pub fn eval_converts_to_quantity(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        Ok(CqlValue::Boolean(
            to_quantity(&operand).is_ok() && !to_quantity(&operand)?.is_null(),
        ))
    }

    /// Evaluate ConvertsToRatio
    pub fn eval_converts_to_ratio(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        match &operand {
            CqlValue::Ratio(_) => Ok(CqlValue::Boolean(true)),
            CqlValue::String(s) => Ok(CqlValue::Boolean(parse_ratio_string(s).is_ok())),
            _ => Ok(CqlValue::Boolean(false)),
        }
    }

    /// Evaluate ConvertsToString
    pub fn eval_converts_to_string(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        // Everything can convert to string
        Ok(CqlValue::Boolean(true))
    }

    /// Evaluate ConvertsToTime
    pub fn eval_converts_to_time(
        &self,
        expr: &UnaryExpression,
        ctx: &mut EvaluationContext,
    ) -> EvalResult<CqlValue> {
        let operand = self.evaluate(&expr.operand, ctx)?;
        if operand.is_null() {
            return Ok(CqlValue::Boolean(true));
        }
        Ok(CqlValue::Boolean(
            to_time(&operand).is_ok() && !to_time(&operand)?.is_null(),
        ))
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

/// Convert to Boolean
fn to_boolean(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Boolean(b) => Ok(CqlValue::Boolean(*b)),
        CqlValue::Integer(i) => Ok(CqlValue::Boolean(*i != 0)),
        CqlValue::Long(l) => Ok(CqlValue::Boolean(*l != 0)),
        CqlValue::Decimal(d) => Ok(CqlValue::Boolean(!d.is_zero())),
        CqlValue::String(s) => {
            let lower = s.to_lowercase();
            match lower.as_str() {
                "true" | "t" | "yes" | "y" | "1" => Ok(CqlValue::Boolean(true)),
                "false" | "f" | "no" | "n" | "0" => Ok(CqlValue::Boolean(false)),
                _ => Ok(CqlValue::Null),
            }
        }
        _ => Err(EvalError::conversion_error(
            value.get_type().name(),
            "Boolean",
        )),
    }
}

/// Convert to Integer
fn to_integer(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Integer(i) => Ok(CqlValue::Integer(*i)),
        CqlValue::Long(l) => {
            if *l >= i32::MIN as i64 && *l <= i32::MAX as i64 {
                Ok(CqlValue::Integer(*l as i32))
            } else {
                Ok(CqlValue::Null)
            }
        }
        CqlValue::Decimal(d) => {
            if let Some(i) = d.to_i32() {
                Ok(CqlValue::Integer(i))
            } else {
                Ok(CqlValue::Null)
            }
        }
        CqlValue::Boolean(b) => Ok(CqlValue::Integer(if *b { 1 } else { 0 })),
        CqlValue::String(s) => match s.trim().parse::<i32>() {
            Ok(i) => Ok(CqlValue::Integer(i)),
            Err(_) => Ok(CqlValue::Null),
        },
        _ => Err(EvalError::conversion_error(
            value.get_type().name(),
            "Integer",
        )),
    }
}

/// Convert to Long
fn to_long(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Integer(i) => Ok(CqlValue::Long(*i as i64)),
        CqlValue::Long(l) => Ok(CqlValue::Long(*l)),
        CqlValue::Decimal(d) => {
            if let Some(l) = d.to_i64() {
                Ok(CqlValue::Long(l))
            } else {
                Ok(CqlValue::Null)
            }
        }
        CqlValue::Boolean(b) => Ok(CqlValue::Long(if *b { 1 } else { 0 })),
        CqlValue::String(s) => match s.trim().parse::<i64>() {
            Ok(l) => Ok(CqlValue::Long(l)),
            Err(_) => Ok(CqlValue::Null),
        },
        _ => Err(EvalError::conversion_error(value.get_type().name(), "Long")),
    }
}

/// Convert to Decimal
fn to_decimal(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Integer(i) => Ok(CqlValue::Decimal(BigDecimal::from(*i))),
        CqlValue::Long(l) => Ok(CqlValue::Decimal(BigDecimal::from(*l))),
        CqlValue::Decimal(d) => Ok(CqlValue::Decimal(d.clone())),
        CqlValue::Boolean(b) => Ok(CqlValue::Decimal(if *b {
            BigDecimal::one()
        } else {
            BigDecimal::zero()
        })),
        CqlValue::String(s) => match BigDecimal::from_str(s.trim()) {
            Ok(d) => Ok(CqlValue::Decimal(d)),
            Err(_) => Ok(CqlValue::Null),
        },
        CqlValue::Quantity(q) => Ok(CqlValue::Decimal(q.value.clone())),
        _ => Err(EvalError::conversion_error(
            value.get_type().name(),
            "Decimal",
        )),
    }
}

/// Convert to String
fn to_string(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Boolean(b) => Ok(CqlValue::String(b.to_string())),
        CqlValue::Integer(i) => Ok(CqlValue::String(i.to_string())),
        CqlValue::Long(l) => Ok(CqlValue::String(l.to_string())),
        CqlValue::Decimal(d) => Ok(CqlValue::String(d.to_string())),
        CqlValue::String(s) => Ok(CqlValue::String(s.clone())),
        CqlValue::Date(d) => Ok(CqlValue::String(d.to_string())),
        CqlValue::DateTime(dt) => {
            // ToString for DateTime should NOT include trailing T for date-only DateTimes
            // Format: YYYY-MM-DDTHH:MM:SS.mmm[+/-HH:MM]
            let mut s = format!("{:04}", dt.year);
            if let Some(month) = dt.month {
                s.push_str(&format!("-{:02}", month));
                if let Some(day) = dt.day {
                    s.push_str(&format!("-{:02}", day));
                    if let Some(hour) = dt.hour {
                        s.push_str(&format!("T{:02}", hour));
                        if let Some(minute) = dt.minute {
                            s.push_str(&format!(":{:02}", minute));
                            if let Some(second) = dt.second {
                                s.push_str(&format!(":{:02}", second));
                                if let Some(ms) = dt.millisecond {
                                    s.push_str(&format!(".{:03}", ms));
                                }
                            }
                        }
                        // Timezone
                        if let Some(offset) = dt.timezone_offset {
                            if offset == 0 {
                                s.push('Z');
                            } else {
                                let hours = offset.abs() / 60;
                                let mins = offset.abs() % 60;
                                let sign = if offset >= 0 { '+' } else { '-' };
                                s.push_str(&format!("{}{:02}:{:02}", sign, hours, mins));
                            }
                        }
                    }
                    // No trailing T when no time component
                }
            }
            Ok(CqlValue::String(s))
        }
        CqlValue::Time(t) => Ok(CqlValue::String(t.to_string())),
        CqlValue::Quantity(q) => Ok(CqlValue::String(q.to_string())),
        CqlValue::Ratio(r) => Ok(CqlValue::String(r.to_string())),
        CqlValue::Code(c) => Ok(CqlValue::String(c.to_string())),
        CqlValue::Concept(c) => Ok(CqlValue::String(c.to_string())),
        _ => Ok(CqlValue::String(format!("{}", value))),
    }
}

/// Convert to Date
fn to_date(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Date(d) => Ok(CqlValue::Date(d.clone())),
        CqlValue::DateTime(dt) => Ok(CqlValue::Date(dt.date())),
        CqlValue::String(s) => match CqlDate::parse(s.trim()) {
            Some(d) => Ok(CqlValue::Date(d)),
            None => Ok(CqlValue::Null),
        },
        _ => Err(EvalError::conversion_error(value.get_type().name(), "Date")),
    }
}

/// Convert to DateTime
fn to_datetime(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Date(d) => Ok(CqlValue::DateTime(CqlDateTime::from_date(d.clone()))),
        CqlValue::DateTime(dt) => Ok(CqlValue::DateTime(dt.clone())),
        CqlValue::String(s) => {
            // Try to parse ISO 8601 datetime: YYYY-MM-DDTHH:MM:SS.mmm[+/-HH:MM]
            let trimmed = s.trim();

            // Check for datetime with 'T' separator
            if let Some(t_pos) = trimmed.find('T') {
                let date_part = &trimmed[..t_pos];
                let time_and_tz = &trimmed[t_pos + 1..];

                // Parse date part
                let date = match CqlDate::parse(date_part) {
                    Some(d) => d,
                    None => return Ok(CqlValue::Null),
                };

                // Split timezone from time
                let (time_part, tz_offset) = parse_time_with_timezone(time_and_tz);

                // Parse time part: HH:MM:SS.mmm
                let time_parts: Vec<&str> = time_part.split(':').collect();
                if time_parts.is_empty() {
                    return Ok(CqlValue::Null);
                }

                let hour: u8 = match time_parts[0].parse() {
                    Ok(h) if h < 24 => h,
                    _ => return Ok(CqlValue::Null),
                };

                let minute: Option<u8> = if time_parts.len() > 1 {
                    match time_parts[1].parse::<u8>() {
                        Ok(m) if m < 60 => Some(m),
                        _ => return Ok(CqlValue::Null),
                    }
                } else {
                    None
                };

                let (second, millisecond): (Option<u8>, Option<u16>) = if time_parts.len() > 2 {
                    let sec_parts: Vec<&str> = time_parts[2].split('.').collect();
                    let sec: u8 = match sec_parts[0].parse() {
                        Ok(s) if s < 60 => s,
                        _ => return Ok(CqlValue::Null),
                    };
                    let ms: Option<u16> = if sec_parts.len() > 1 {
                        // Handle milliseconds - normalize to 3 digits
                        let ms_str = sec_parts[1];
                        let ms_val: u16 = match ms_str.len() {
                            1 => ms_str.parse::<u16>().ok().map(|v| v * 100),
                            2 => ms_str.parse::<u16>().ok().map(|v| v * 10),
                            3 => ms_str.parse::<u16>().ok(),
                            _ => ms_str[..3].parse::<u16>().ok(),
                        }
                        .unwrap_or(0);
                        Some(ms_val)
                    } else {
                        None
                    };
                    (Some(sec), ms)
                } else {
                    (None, None)
                };

                let dt = CqlDateTime {
                    year: date.year,
                    month: date.month,
                    day: date.day,
                    hour: Some(hour),
                    minute,
                    second,
                    millisecond,
                    timezone_offset: tz_offset,
                };
                return Ok(CqlValue::DateTime(dt));
            }

            // Try date only
            if let Some(d) = CqlDate::parse(trimmed) {
                return Ok(CqlValue::DateTime(CqlDateTime::from_date(d)));
            }
            Ok(CqlValue::Null)
        }
        _ => Err(EvalError::conversion_error(
            value.get_type().name(),
            "DateTime",
        )),
    }
}

/// Parse time string and extract timezone offset
fn parse_time_with_timezone(s: &str) -> (&str, Option<i16>) {
    // Look for + or - indicating timezone (but not at position 0)
    if let Some(pos) = s[1..].find('+').map(|p| p + 1) {
        let tz_str = &s[pos + 1..];
        if let Some(offset) = parse_timezone_offset(tz_str, false) {
            return (&s[..pos], Some(offset));
        }
    }
    if let Some(pos) = s[1..].find('-').map(|p| p + 1) {
        let tz_str = &s[pos + 1..];
        if let Some(offset) = parse_timezone_offset(tz_str, true) {
            return (&s[..pos], Some(offset));
        }
    }
    // Check for Z (UTC)
    if s.ends_with('Z') || s.ends_with('z') {
        return (&s[..s.len() - 1], Some(0));
    }
    (s, None)
}

/// Parse timezone offset string like "01:30" or "0130" and return minutes offset
fn parse_timezone_offset(s: &str, negative: bool) -> Option<i16> {
    let (hours, minutes) = if s.contains(':') {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() >= 2 {
            (parts[0].parse::<i16>().ok()?, parts[1].parse::<i16>().ok()?)
        } else {
            return None;
        }
    } else if s.len() >= 4 {
        (s[..2].parse::<i16>().ok()?, s[2..4].parse::<i16>().ok()?)
    } else {
        return None;
    };

    let offset = hours * 60 + minutes;
    Some(if negative { -offset } else { offset })
}

/// Convert to Time
fn to_time(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Time(t) => Ok(CqlValue::Time(t.clone())),
        CqlValue::DateTime(dt) => match dt.time() {
            Some(t) => Ok(CqlValue::Time(t)),
            None => Ok(CqlValue::Null),
        },
        CqlValue::String(s) => {
            // Try to parse time string HH:MM:SS.mmm or THH:MM:SS.mmm with optional timezone
            let trimmed = s.trim();
            // Strip optional leading 'T'
            let time_str = if trimmed.starts_with('T') || trimmed.starts_with('t') {
                &trimmed[1..]
            } else {
                trimmed
            };

            // Strip timezone suffix if present (Z, +HH:MM, -HH:MM)
            let time_only = if time_str.ends_with('Z') || time_str.ends_with('z') {
                &time_str[..time_str.len() - 1]
            } else if let Some(plus_pos) = time_str.rfind('+') {
                // Only strip if it looks like timezone (not a number)
                if plus_pos > 0 && time_str[plus_pos + 1..].contains(':') {
                    &time_str[..plus_pos]
                } else {
                    time_str
                }
            } else if let Some(minus_pos) = time_str.rfind('-') {
                // Only strip if it looks like timezone (not part of a number)
                if minus_pos > 0 && time_str[minus_pos + 1..].contains(':') {
                    &time_str[..minus_pos]
                } else {
                    time_str
                }
            } else {
                time_str
            };

            let parts: Vec<&str> = time_only.split(':').collect();
            if parts.is_empty() {
                return Ok(CqlValue::Null);
            }

            let hour: u8 = match parts[0].parse() {
                Ok(h) if h < 24 => h,
                _ => return Ok(CqlValue::Null),
            };

            let minute = if parts.len() > 1 {
                match parts[1].parse::<u8>() {
                    Ok(m) if m < 60 => Some(m),
                    _ => return Ok(CqlValue::Null),
                }
            } else {
                None
            };

            let (second, millisecond) = if parts.len() > 2 {
                let sec_parts: Vec<&str> = parts[2].split('.').collect();
                let sec: u8 = match sec_parts[0].parse() {
                    Ok(s) if s < 60 => s,
                    _ => return Ok(CqlValue::Null),
                };
                let ms: Option<u16> = if sec_parts.len() > 1 {
                    // Normalize milliseconds to 3 digits
                    let ms_str = sec_parts[1];
                    match ms_str.len() {
                        1 => ms_str.parse::<u16>().ok().map(|v| v * 100),
                        2 => ms_str.parse::<u16>().ok().map(|v| v * 10),
                        3 => ms_str.parse::<u16>().ok(),
                        _ => ms_str[..3].parse::<u16>().ok(),
                    }
                } else {
                    None
                };
                (Some(sec), ms)
            } else {
                (None, None)
            };

            Ok(CqlValue::Time(CqlTime {
                hour,
                minute,
                second,
                millisecond,
            }))
        }
        _ => Err(EvalError::conversion_error(value.get_type().name(), "Time")),
    }
}

/// Convert to Quantity
fn to_quantity(value: &CqlValue) -> EvalResult<CqlValue> {
    match value {
        CqlValue::Null => Ok(CqlValue::Null),
        CqlValue::Quantity(q) => Ok(CqlValue::Quantity(q.clone())),
        CqlValue::Integer(i) => Ok(CqlValue::Quantity(CqlQuantity::unitless(BigDecimal::from(
            *i,
        )))),
        CqlValue::Long(l) => Ok(CqlValue::Quantity(CqlQuantity::unitless(BigDecimal::from(
            *l,
        )))),
        CqlValue::Decimal(d) => Ok(CqlValue::Quantity(CqlQuantity::unitless(d.clone()))),
        CqlValue::String(s) => parse_quantity_string(s),
        CqlValue::Ratio(r) => {
            // Convert ratio to decimal quantity
            if r.denominator.value.is_zero() {
                Ok(CqlValue::Null)
            } else {
                let value = &r.numerator.value / &r.denominator.value;
                // Combine units
                let unit = match (&r.numerator.unit, &r.denominator.unit) {
                    (Some(n), Some(d)) => Some(format!("{}/{}", n, d)),
                    (Some(n), None) => Some(n.clone()),
                    (None, Some(d)) => Some(format!("1/{}", d)),
                    (None, None) => None,
                };
                Ok(CqlValue::Quantity(CqlQuantity { value, unit }))
            }
        }
        _ if comparator::kept(value).is_some() => Err(comparator::unsupported("ToQuantity")),
        _ => Err(EvalError::conversion_error(
            value.get_type().name(),
            "Quantity",
        )),
    }
}

/// Parse a quantity from a string like "10 'mg'"
fn parse_quantity_string(s: &str) -> EvalResult<CqlValue> {
    let trimmed = s.trim();

    // Try to find where the number ends
    let mut num_end = 0;
    let chars: Vec<char> = trimmed.chars().collect();

    for (i, c) in chars.iter().enumerate() {
        if c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+' {
            num_end = i + 1;
        } else if !c.is_whitespace() {
            break;
        }
    }

    if num_end == 0 {
        return Ok(CqlValue::Null);
    }

    let num_str = &trimmed[..num_end];
    let unit_str = trimmed[num_end..].trim();

    let value = match BigDecimal::from_str(num_str) {
        Ok(d) => d,
        Err(_) => return Ok(CqlValue::Null),
    };

    // Parse unit (may be in single quotes)
    let unit = if unit_str.is_empty() {
        None
    } else if unit_str.starts_with('\'') && unit_str.ends_with('\'') && unit_str.len() > 2 {
        Some(unit_str[1..unit_str.len() - 1].to_string())
    } else {
        Some(unit_str.to_string())
    };

    Ok(CqlValue::Quantity(CqlQuantity { value, unit }))
}

/// Parse a ratio from a string like "1 'mg' : 2 'mL'"
fn parse_ratio_string(s: &str) -> EvalResult<CqlValue> {
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() != 2 {
        return Err(EvalError::conversion_error("String", "Ratio"));
    }

    let numerator = match parse_quantity_string(parts[0])? {
        CqlValue::Quantity(q) => q,
        _ => return Err(EvalError::conversion_error("String", "Ratio")),
    };

    let denominator = match parse_quantity_string(parts[1])? {
        CqlValue::Quantity(q) => q,
        _ => return Err(EvalError::conversion_error("String", "Ratio")),
    };

    Ok(CqlValue::Ratio(CqlRatio::new(numerator, denominator)))
}

/// Whether a (non-null) value is an instance of the type described by `ts`.
///
/// `List<T>` matches lists whose non-null elements are all `T`; `Interval<T>`
/// matches intervals whose boundaries are `T`; `Choice<...>` matches any of its
/// alternatives; `Tuple { ... }` matches tuples that have every declared element.
pub(crate) fn value_is_type(value: &CqlValue, ts: &TypeSpecifier) -> bool {
    match (ts, value) {
        (TypeSpecifier::Named(n), _) => match n.namespace.as_deref() {
            Some("FHIR") => fhir_type_matches(value, &n.name),
            _ => named_type_matches(value, &n.name),
        },
        (TypeSpecifier::List(list), CqlValue::List(items)) => items
            .iter()
            .filter(|v| !v.is_null())
            .all(|v| value_is_type(v, &list.element_type)),
        (TypeSpecifier::Interval(interval), CqlValue::Interval(i)) => [&i.low, &i.high]
            .into_iter()
            .flatten()
            .filter(|v| !v.is_null())
            .all(|v| value_is_type(v, &interval.point_type)),
        (TypeSpecifier::Choice(choice), _) => choice.choice.iter().any(|t| value_is_type(value, t)),
        (TypeSpecifier::Tuple(tuple), CqlValue::Tuple(t)) => {
            tuple.element.iter().all(|e| t.get(&e.name).is_some())
        }
        _ => false,
    }
}

/// [`value_is_type`] for `as` and `is`: asking whether a quantity with a
/// comparator is a System.Quantity is an error, since `false` or `null` would
/// silently drop the value.
fn test_type(value: &CqlValue, ts: &TypeSpecifier, operator: &str) -> EvalResult<bool> {
    if value_is_type(value, ts) {
        return Ok(true);
    }
    if needs_system_quantity(value, ts) {
        return Err(comparator::unsupported(operator));
    }
    Ok(false)
}

fn test_named_type(value: &CqlValue, name: &str, operator: &str) -> EvalResult<bool> {
    if named_type_matches(value, name) {
        return Ok(true);
    }
    if is_system_counterpart(value, name) {
        return Err(comparator::unsupported(operator));
    }
    Ok(false)
}

fn needs_system_quantity(value: &CqlValue, ts: &TypeSpecifier) -> bool {
    match (ts, value) {
        (TypeSpecifier::Named(n), _) => {
            n.namespace.as_deref() != Some("FHIR") && is_system_counterpart(value, &n.name)
        }
        (TypeSpecifier::List(list), CqlValue::List(items)) => items
            .iter()
            .any(|v| needs_system_quantity(v, &list.element_type)),
        (TypeSpecifier::Interval(interval), _) => {
            comparator::kept(value) == Some(Kept::Range)
                && system_type_name(&interval.point_type)
                    .is_some_and(|n| n.eq_ignore_ascii_case("Quantity"))
        }
        (TypeSpecifier::Choice(choice), _) => choice
            .choice
            .iter()
            .any(|t| needs_system_quantity(value, t)),
        _ => false,
    }
}

fn system_type_name(ts: &TypeSpecifier) -> Option<&str> {
    match ts {
        TypeSpecifier::Named(n) if n.namespace.as_deref() != Some("FHIR") => {
            Some(strip_system_prefix(&n.name))
        }
        _ => None,
    }
}

fn strip_system_prefix(name: &str) -> &str {
    name.strip_prefix("System.")
        .or_else(|| name.strip_prefix("{urn:hl7-org:elm-types:r1}"))
        .or_else(|| name.strip_prefix("http://hl7.org/fhirpath/System."))
        .unwrap_or(name)
}

/// Whether `name` is the system type that `value` would have without its comparator.
fn is_system_counterpart(value: &CqlValue, name: &str) -> bool {
    let counterpart = match comparator::kept(value) {
        Some(Kept::Quantity) => "Quantity",
        Some(Kept::Ratio) => "Ratio",
        Some(Kept::Range) => "Interval",
        None => return false,
    };
    strip_system_prefix(name).eq_ignore_ascii_case(counterpart)
}

/// Target type of an `as` expression, for messages.
fn type_display(expr: &AsExpression) -> String {
    match (&expr.as_type_specifier, &expr.as_type) {
        (Some(TypeSpecifier::Named(n)), _) => n.name.clone(),
        (Some(TypeSpecifier::List(_)), _) => "List".to_string(),
        (Some(TypeSpecifier::Interval(_)), _) => "Interval".to_string(),
        (Some(TypeSpecifier::Tuple(_)), _) => "Tuple".to_string(),
        (Some(TypeSpecifier::Choice(_)), _) => "Choice".to_string(),
        (None, Some(name)) => name.clone(),
        (None, None) => "Any".to_string(),
    }
}

/// Whether a value matches a FHIR model type name, given that FHIR data is
/// presented as CQL system values (primitives as system primitives,
/// `Coding` as Code, `CodeableConcept` as Concept, `Period`/`Range` as
/// intervals, `Quantity` as Quantity) and resources as tuples carrying
/// `resourceType`.
fn fhir_type_matches(value: &CqlValue, fhir_type: &str) -> bool {
    if let CqlValue::Tuple(t) = value {
        if let Some(CqlValue::String(tag)) = t.get("__type") {
            return tag.rsplit(['}', '.']).next() == Some(fhir_type);
        }
        // Untagged FHIR JSON elements retain their fields, not their type name.
        if t.get("resourceType").is_none() && fhir_type == "Identifier" {
            return t
                .get("value")
                .is_some_and(|v| matches!(v, CqlValue::String(_)))
                && t.iter().all(|(k, _)| {
                    matches!(
                        k.as_str(),
                        "id" | "extension"
                            | "use"
                            | "type"
                            | "system"
                            | "value"
                            | "period"
                            | "assigner"
                    )
                });
        }
    }
    match fhir_type {
        "boolean" => matches!(value, CqlValue::Boolean(_)),
        "integer" | "positiveInt" | "unsignedInt" | "integer64" => {
            matches!(value, CqlValue::Integer(_) | CqlValue::Long(_))
        }
        "decimal" => matches!(value, CqlValue::Decimal(_) | CqlValue::Integer(_)),
        "string" | "code" | "id" | "uri" | "url" | "canonical" | "oid" | "uuid" | "markdown"
        | "base64Binary" | "xhtml" => matches!(value, CqlValue::String(_)),
        "date" => matches!(value, CqlValue::Date(_)),
        "dateTime" | "instant" => matches!(value, CqlValue::DateTime(_) | CqlValue::Date(_)),
        "time" => matches!(value, CqlValue::Time(_)),
        "Quantity" | "Age" | "Duration" | "Distance" | "Count" | "SimpleQuantity"
        | "MoneyQuantity" => {
            matches!(value, CqlValue::Quantity(_))
                || comparator::kept(value) == Some(Kept::Quantity)
        }
        "Coding" => matches!(value, CqlValue::Code(_)),
        "CodeableConcept" => matches!(value, CqlValue::Concept(_)),
        "Period" => matches!(value, CqlValue::Interval(_)),
        "Range" => {
            matches!(value, CqlValue::Interval(_)) || comparator::kept(value) == Some(Kept::Range)
        }
        "Ratio" => {
            matches!(value, CqlValue::Ratio(_)) || comparator::kept(value) == Some(Kept::Ratio)
        }
        "Resource" | "DomainResource" => {
            matches!(value, CqlValue::Tuple(t) if t.get("resourceType").is_some())
        }
        _ => match value {
            CqlValue::Tuple(t) => {
                matches!(t.get("resourceType"), Some(CqlValue::String(rt)) if rt == fhir_type)
            }
            _ => false,
        },
    }
}

/// Whether a value's runtime type matches a named type (`Integer`,
/// `System.Code`, `{urn:hl7-org:elm-types:r1}DateTime`, ...).
fn named_type_matches(value: &CqlValue, target_type: &str) -> bool {
    let mut operand_type_name = value.get_type().name().to_string();

    // For tuples with __type field, use the __type value as the type name
    if let CqlValue::Tuple(t) = value
        && let Some(CqlValue::String(type_str)) = t.get("__type")
    {
        operand_type_name = type_str
            .rsplit('}')
            .next()
            .unwrap_or(type_str)
            .rsplit('.')
            .next()
            .unwrap_or(type_str)
            .to_string();
    }

    let target_normalized = target_type
        .strip_prefix("System.")
        .or_else(|| target_type.strip_prefix("{urn:hl7-org:elm-types:r1}"))
        .or_else(|| target_type.strip_prefix("http://hl7.org/fhirpath/System."))
        .unwrap_or(target_type);

    if let Some(fhir_type) = target_type
        .strip_prefix("FHIR.")
        .or_else(|| target_type.strip_prefix("{http://hl7.org/fhir}"))
    {
        return fhir_type_matches(value, fhir_type);
    }

    operand_type_name.eq_ignore_ascii_case(target_normalized)
        || is_subtype_of(&operand_type_name, target_normalized)
        || (!is_system_type_name(target_normalized) && fhir_type_matches(value, target_normalized))
}

/// Whether `name` is a CQL System type name.
fn is_system_type_name(name: &str) -> bool {
    matches!(
        name,
        "Any"
            | "Boolean"
            | "Integer"
            | "Long"
            | "Decimal"
            | "String"
            | "Date"
            | "DateTime"
            | "Time"
            | "Quantity"
            | "Ratio"
            | "Code"
            | "Concept"
            | "ValueSet"
            | "CodeSystem"
            | "Vocabulary"
    )
}

/// Check if a type is a subtype of another type in CQL's type hierarchy
fn is_subtype_of(subtype: &str, supertype: &str) -> bool {
    match (
        subtype.to_lowercase().as_str(),
        supertype.to_lowercase().as_str(),
    ) {
        // Vocabulary hierarchy
        ("valueset", "vocabulary") => true,
        ("codesystem", "vocabulary") => true,
        // Numeric hierarchy
        ("integer", "decimal") => true,
        ("integer", "long") => true,
        // Any type accepts all
        (_, "any") => true,
        // Default: not a subtype
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_boolean() {
        assert_eq!(
            to_boolean(&CqlValue::Boolean(true)).unwrap(),
            CqlValue::Boolean(true)
        );
        assert_eq!(
            to_boolean(&CqlValue::Integer(1)).unwrap(),
            CqlValue::Boolean(true)
        );
        assert_eq!(
            to_boolean(&CqlValue::Integer(0)).unwrap(),
            CqlValue::Boolean(false)
        );
        assert_eq!(
            to_boolean(&CqlValue::String("true".to_string())).unwrap(),
            CqlValue::Boolean(true)
        );
        assert_eq!(
            to_boolean(&CqlValue::String("false".to_string())).unwrap(),
            CqlValue::Boolean(false)
        );
    }

    #[test]
    fn test_to_integer() {
        assert_eq!(
            to_integer(&CqlValue::Integer(42)).unwrap(),
            CqlValue::Integer(42)
        );
        assert_eq!(
            to_integer(&CqlValue::Long(42)).unwrap(),
            CqlValue::Integer(42)
        );
        assert_eq!(
            to_integer(&CqlValue::String("42".to_string())).unwrap(),
            CqlValue::Integer(42)
        );
        assert!(
            to_integer(&CqlValue::String("not a number".to_string()))
                .unwrap()
                .is_null()
        );
    }

    #[test]
    fn test_to_decimal() {
        assert_eq!(
            to_decimal(&CqlValue::Integer(42)).unwrap(),
            CqlValue::Decimal(BigDecimal::from(42))
        );
        assert_eq!(
            to_decimal(&CqlValue::String("3.14".to_string())).unwrap(),
            CqlValue::Decimal(BigDecimal::from_str("3.14").unwrap())
        );
    }

    #[test]
    fn test_to_string() {
        assert_eq!(
            to_string(&CqlValue::Integer(42)).unwrap(),
            CqlValue::String("42".to_string())
        );
        assert_eq!(
            to_string(&CqlValue::Boolean(true)).unwrap(),
            CqlValue::String("true".to_string())
        );
    }

    #[test]
    fn test_to_date() {
        let result = to_date(&CqlValue::String("2024-01-15".to_string())).unwrap();
        assert!(matches!(result, CqlValue::Date(_)));
    }

    #[test]
    fn test_parse_quantity() {
        let result = parse_quantity_string("10 'mg'").unwrap();
        if let CqlValue::Quantity(q) = result {
            assert_eq!(q.value, BigDecimal::from(10));
            assert_eq!(q.unit, Some("mg".to_string()));
        } else {
            panic!("Expected Quantity");
        }
    }
}
