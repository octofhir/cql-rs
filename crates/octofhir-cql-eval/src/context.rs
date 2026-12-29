//! Evaluation context for CQL execution
//!
//! This module provides the EvaluationContext which maintains all state
//! needed during CQL expression evaluation including parameters, libraries,
//! temporal context, and scope management.

use chrono::{DateTime, Datelike, FixedOffset, Local, Timelike};
use indexmap::IndexMap;
use octofhir_cql_elm::Library;
use octofhir_cql_types::{CqlDate, CqlDateTime, CqlTime, CqlValue};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;

use crate::error::{EvalError, EvalResult};
use crate::trace::TraceRecorder;

/// Evaluation context for CQL expression execution
///
/// The context maintains all state needed during evaluation including:
/// - The current evaluation context (e.g., Patient)
/// - Parameter values
/// - Library definitions
/// - Temporal values (Now, Today)
/// - Variable scopes (aliases, let bindings)
/// - Cached expression results
pub struct EvaluationContext {
    /// Current context type (e.g., "Patient")
    pub context_type: Option<String>,
    /// Current context value (e.g., Patient resource)
    pub context_value: Option<CqlValue>,
    /// Parameter values by name
    parameters: HashMap<String, CqlValue>,
    /// Loaded libraries by name
    libraries: HashMap<String, Arc<Library>>,
    /// The main library being evaluated
    main_library: Option<Arc<Library>>,
    /// Libraries whose definitions are currently being evaluated (innermost
    /// last); references without a library qualifier resolve against the top.
    library_stack: Vec<Arc<Library>>,
    /// Evaluation timestamp (used for Now())
    evaluation_timestamp: DateTime<FixedOffset>,
    /// Scope stack for query aliases and let bindings
    scope_stack: Vec<Scope>,
    /// Expression cache for memoization
    expression_cache: RwLock<HashMap<String, CqlValue>>,
    /// Maximum recursion depth
    max_recursion_depth: usize,
    /// Current recursion depth
    current_recursion_depth: usize,
    pub(crate) expression_depth: usize,
    /// Terminology service provider
    terminology_provider: Option<Arc<dyn TerminologyProvider>>,
    /// Data retrieval provider
    data_provider: Option<Arc<dyn DataProvider>>,
    /// Debug trace of the evaluation, when one was asked for
    trace: Option<TraceRecorder>,
}

/// A scope for variable bindings during query evaluation
#[derive(Debug, Clone, Default)]
pub struct Scope {
    /// Query aliases ($this, etc.)
    aliases: IndexMap<String, CqlValue>,
    /// Let clause bindings
    let_bindings: IndexMap<String, CqlValue>,
    /// Special variables ($index, $total)
    special_vars: IndexMap<String, CqlValue>,
}

impl Scope {
    /// Create a new empty scope
    pub fn new() -> Self {
        Self::default()
    }

    /// Set an alias value
    pub fn set_alias(&mut self, name: impl Into<String>, value: CqlValue) {
        self.aliases.insert(name.into(), value);
    }

    /// Get an alias value
    pub fn get_alias(&self, name: &str) -> Option<&CqlValue> {
        self.aliases.get(name)
    }

    /// Set a let binding
    pub fn set_let(&mut self, name: impl Into<String>, value: CqlValue) {
        self.let_bindings.insert(name.into(), value);
    }

    /// Get a let binding
    pub fn get_let(&self, name: &str) -> Option<&CqlValue> {
        self.let_bindings.get(name)
    }

    /// Set a special variable ($this, $index, $total)
    pub fn set_special(&mut self, name: impl Into<String>, value: CqlValue) {
        self.special_vars.insert(name.into(), value);
    }

    /// Get a special variable
    pub fn get_special(&self, name: &str) -> Option<&CqlValue> {
        self.special_vars.get(name)
    }
}

/// Terminology service provider trait
///
/// Implementations provide terminology operations like InValueSet, InCodeSystem
pub trait TerminologyProvider: Send + Sync {
    /// Check if a code is in a value set
    fn in_value_set(&self, code: &CqlValue, value_set_id: &str) -> Option<bool>;

    /// Evaluator entry point. IDs include a declared version as `url|version`.
    /// Return `Ok(None)` for unsupported operands and an error for unknown sets.
    /// Legacy providers cannot distinguish the two, so fail closed on ambiguity.
    fn try_in_value_set(&self, code: &CqlValue, value_set_id: &str) -> EvalResult<Option<bool>> {
        self.in_value_set(code, value_set_id)
            .map(Some)
            .ok_or_else(|| EvalError::ValueSetNotFound {
                name: value_set_id.to_owned(),
            })
    }

    /// Check if a code is in a code system
    fn in_code_system(&self, code: &CqlValue, code_system_id: &str) -> Option<bool>;

    /// Expand a value set to its codes
    fn expand_value_set(&self, value_set_id: &str) -> Option<Vec<CqlValue>>;

    /// Return `Ok(None)` to delegate resolution to the data provider.
    /// A successful empty expansion is `Ok(Some(vec![]))`.
    fn try_expand_value_set(&self, value_set_id: &str) -> EvalResult<Option<Vec<CqlValue>>> {
        Ok(self.expand_value_set(value_set_id))
    }

    /// Lookup a code's display name
    fn lookup_display(&self, code: &CqlValue) -> Option<String>;
}

/// Data provider trait for data retrieval
///
/// Implementations provide access to clinical data (FHIR resources, etc.)
pub trait DataProvider: Send + Sync {
    /// Retrieve data of a given type
    #[allow(clippy::too_many_arguments)]
    fn retrieve(
        &self,
        data_type: &str,
        context_type: Option<&str>,
        context_value: Option<&CqlValue>,
        template_id: Option<&str>,
        code_property: Option<&str>,
        codes: Option<&CqlValue>,
        date_property: Option<&str>,
        date_range: Option<&CqlValue>,
    ) -> Vec<CqlValue>;

    /// Evaluator entry point. Override to propagate retrieval errors, including
    /// a value set reference that this provider cannot resolve.
    #[allow(clippy::too_many_arguments)]
    fn try_retrieve(
        &self,
        data_type: &str,
        context_type: Option<&str>,
        context_value: Option<&CqlValue>,
        template_id: Option<&str>,
        code_property: Option<&str>,
        codes: Option<&CqlValue>,
        date_property: Option<&str>,
        date_range: Option<&CqlValue>,
    ) -> EvalResult<Vec<CqlValue>> {
        Ok(self.retrieve(
            data_type,
            context_type,
            context_value,
            template_id,
            code_property,
            codes,
            date_property,
            date_range,
        ))
    }

    /// Get a property value from a resource
    fn get_property(&self, resource: &CqlValue, path: &str) -> Option<CqlValue>;
}

impl Default for EvaluationContext {
    fn default() -> Self {
        Self::new()
    }
}

impl EvaluationContext {
    /// Create a new empty context with current timestamp
    pub fn new() -> Self {
        Self {
            context_type: None,
            context_value: None,
            parameters: HashMap::new(),
            libraries: HashMap::new(),
            main_library: None,
            library_stack: Vec::new(),
            evaluation_timestamp: Local::now().fixed_offset(),
            scope_stack: Vec::new(),
            expression_cache: RwLock::new(HashMap::new()),
            max_recursion_depth: 100,
            current_recursion_depth: 0,
            expression_depth: 0,
            terminology_provider: None,
            data_provider: None,
            trace: None,
        }
    }

    /// Create a context with a specific evaluation timestamp
    pub fn with_timestamp(timestamp: DateTime<FixedOffset>) -> Self {
        Self {
            evaluation_timestamp: timestamp,
            ..Self::new()
        }
    }

    /// Set the context type and value
    pub fn with_context(mut self, context_type: impl Into<String>, value: CqlValue) -> Self {
        self.context_type = Some(context_type.into());
        self.context_value = Some(value);
        self
    }

    /// Set the main library
    pub fn with_library(mut self, library: Library) -> Self {
        self.main_library = Some(Arc::new(library));
        self
    }

    /// Set the terminology provider
    pub fn with_terminology_provider(mut self, provider: Arc<dyn TerminologyProvider>) -> Self {
        self.terminology_provider = Some(provider);
        self
    }

    /// Set the data provider
    pub fn with_data_provider(mut self, provider: Arc<dyn DataProvider>) -> Self {
        self.data_provider = Some(provider);
        self
    }

    /// Set maximum recursion depth
    pub fn with_max_recursion_depth(mut self, depth: usize) -> Self {
        self.max_recursion_depth = depth;
        self
    }

    // === Parameter Management ===

    /// Set a parameter value
    pub fn set_parameter(&mut self, name: impl Into<String>, value: CqlValue) {
        self.parameters.insert(name.into(), value);
    }

    /// Get a parameter value
    pub fn get_parameter(&self, name: &str) -> Option<&CqlValue> {
        self.parameters.get(name)
    }

    /// Get a supplied parameter value.
    ///
    /// Supplied parameter values apply by name to the main library and to
    /// every included library that declares a parameter of that name (the
    /// usual convention for measure parameters such as `"Measurement
    /// Period"`), so the library qualifier does not narrow the lookup.
    /// Parameters without a supplied value fall back to their declared
    /// default, which the engine evaluates.
    pub fn get_parameter_qualified(
        &self,
        _library_name: Option<&str>,
        name: &str,
    ) -> Option<&CqlValue> {
        self.parameters.get(name)
    }

    // === Library Management ===

    /// Add a library that the main library (or another library) includes.
    ///
    /// `name` is the library name used in `include` declarations (the ELM
    /// `IncludeDef.path`, i.e. the library identifier), not the local alias.
    pub fn add_library(&mut self, name: impl Into<String>, library: Library) {
        self.libraries.insert(name.into(), Arc::new(library));
    }

    /// Add an already shared library (see [`add_library`](Self::add_library)).
    pub fn add_library_arc(&mut self, name: impl Into<String>, library: Arc<Library>) {
        self.libraries.insert(name.into(), library);
    }

    /// Set the main library from a shared reference.
    pub fn set_main_library(&mut self, library: Arc<Library>) {
        self.main_library = Some(library);
    }

    /// The library that unqualified references currently resolve against:
    /// the innermost library being evaluated, else the main library.
    pub fn current_library(&self) -> Option<Arc<Library>> {
        self.library_stack
            .last()
            .cloned()
            .or_else(|| self.main_library.clone())
    }

    /// Resolve an include alias of the current library to the loaded library.
    ///
    /// Falls back to treating `alias` as a library name, so a library added
    /// under its own name is found even without a matching include.
    pub fn resolve_included(&self, alias: &str) -> Option<Arc<Library>> {
        let path = self
            .current_library()
            .and_then(|lib| {
                lib.includes.as_ref().and_then(|includes| {
                    includes
                        .defs
                        .iter()
                        .find(|i| i.local_identifier == alias)
                        .map(|i| i.path.clone())
                })
            })
            .unwrap_or_else(|| alias.to_string());
        self.libraries.get(&path).cloned().or_else(|| {
            self.main_library
                .clone()
                .filter(|main| main.identifier.id == path)
        })
    }

    /// The library name (include path) that `alias` refers to in the current library.
    pub fn include_path(&self, alias: &str) -> Option<String> {
        self.current_library().and_then(|lib| {
            lib.includes.as_ref().and_then(|includes| {
                includes
                    .defs
                    .iter()
                    .find(|i| i.local_identifier == alias)
                    .map(|i| i.path.clone())
            })
        })
    }

    /// Make `library` the current library until the matching
    /// [`pop_library`](Self::pop_library).
    pub fn push_library(&mut self, library: Arc<Library>) {
        self.library_stack.push(library);
    }

    /// Restore the previously current library.
    pub fn pop_library(&mut self) {
        self.library_stack.pop();
    }

    /// Run `f` with every query/let scope hidden, so a function body or a
    /// referenced definition cannot see the caller's aliases.
    /// Record a debug trace of what this context evaluates.
    pub fn record_trace(&mut self, recorder: TraceRecorder) {
        self.trace = Some(recorder);
    }

    /// The recorded trace.
    pub fn take_trace(&mut self) -> Option<TraceRecorder> {
        self.trace.take()
    }

    pub(crate) fn trace_mut(&mut self) -> Option<&mut TraceRecorder> {
        self.trace.as_mut()
    }

    pub fn with_isolated_scopes<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::take(&mut self.scope_stack);
        let result = f(self);
        self.scope_stack = saved;
        result
    }

    /// Get the main library
    pub fn main_library(&self) -> Option<&Library> {
        self.main_library.as_deref()
    }

    /// Get the main library as a cloned Arc (useful for avoiding borrow conflicts)
    pub fn main_library_arc(&self) -> Option<Arc<Library>> {
        self.main_library.clone()
    }

    /// Look up by identifier directly, independent of aliases in the current scope.
    pub(crate) fn registered_library(&self, library: &Library) -> Option<Arc<Library>> {
        let id = &library.identifier;
        self.main_library
            .iter()
            .chain(self.libraries.get(&id.id))
            .find(|lib| lib.identifier.id == id.id && lib.identifier.version == id.version)
            .cloned()
    }

    /// Get a library by name
    pub fn get_library(&self, name: &str) -> Option<&Library> {
        self.libraries.get(name).map(|l| l.as_ref())
    }

    // === Temporal Context ===

    /// Get the evaluation timestamp as CQL DateTime
    pub fn now(&self) -> CqlDateTime {
        let dt = self.evaluation_timestamp;
        CqlDateTime::new(
            dt.year(),
            dt.month() as u8,
            dt.day() as u8,
            dt.hour() as u8,
            dt.minute() as u8,
            dt.second() as u8,
            (dt.nanosecond() / 1_000_000) as u16,
            Some((dt.offset().local_minus_utc() / 60) as i16),
        )
    }

    /// Get today's date as CQL Date
    pub fn today(&self) -> CqlDate {
        let dt = self.evaluation_timestamp;
        CqlDate::new(dt.year(), dt.month() as u8, dt.day() as u8)
    }

    /// Get current time as CQL Time
    pub fn time_of_day(&self) -> CqlTime {
        let dt = self.evaluation_timestamp;
        CqlTime::new(
            dt.hour() as u8,
            dt.minute() as u8,
            dt.second() as u8,
            (dt.nanosecond() / 1_000_000) as u16,
        )
    }

    /// Get the timezone offset in minutes
    pub fn timezone_offset(&self) -> i16 {
        (self.evaluation_timestamp.offset().local_minus_utc() / 60) as i16
    }

    // === Scope Management ===

    /// Push a new scope
    pub fn push_scope(&mut self) {
        self.scope_stack.push(Scope::new());
    }

    /// Pop the current scope
    pub fn pop_scope(&mut self) {
        self.scope_stack.pop();
    }

    /// Get the current scope (mutable)
    pub fn current_scope_mut(&mut self) -> Option<&mut Scope> {
        self.scope_stack.last_mut()
    }

    /// Get the current scope
    pub fn current_scope(&self) -> Option<&Scope> {
        self.scope_stack.last()
    }

    /// Set an alias in the current scope
    pub fn set_alias(&mut self, name: impl Into<String>, value: CqlValue) {
        if let Some(scope) = self.scope_stack.last_mut() {
            scope.set_alias(name, value);
        }
    }

    /// Get an alias from any scope (searches from innermost to outermost)
    pub fn get_alias(&self, name: &str) -> Option<&CqlValue> {
        for scope in self.scope_stack.iter().rev() {
            if let Some(value) = scope.get_alias(name) {
                return Some(value);
            }
        }
        None
    }

    /// Set a let binding in the current scope
    pub fn set_let(&mut self, name: impl Into<String>, value: CqlValue) {
        if let Some(scope) = self.scope_stack.last_mut() {
            scope.set_let(name, value);
        }
    }

    /// Get a let binding from any scope
    pub fn get_let(&self, name: &str) -> Option<&CqlValue> {
        for scope in self.scope_stack.iter().rev() {
            if let Some(value) = scope.get_let(name) {
                return Some(value);
            }
        }
        None
    }

    /// Set a special variable ($this, $index, $total)
    pub fn set_special(&mut self, name: impl Into<String>, value: CqlValue) {
        if let Some(scope) = self.scope_stack.last_mut() {
            scope.set_special(name, value);
        }
    }

    /// Get a special variable
    pub fn get_special(&self, name: &str) -> Option<&CqlValue> {
        for scope in self.scope_stack.iter().rev() {
            if let Some(value) = scope.get_special(name) {
                return Some(value);
            }
        }
        None
    }

    // === Expression Cache ===

    /// Get a cached expression result
    pub fn get_cached(&self, key: &str) -> Option<CqlValue> {
        self.expression_cache.read().get(key).cloned()
    }

    /// Cache an expression result
    pub fn cache_result(&self, key: impl Into<String>, value: CqlValue) {
        self.expression_cache.write().insert(key.into(), value);
    }

    /// Clear the expression cache
    pub fn clear_cache(&self) {
        self.expression_cache.write().clear();
    }

    // === Recursion Management ===

    /// Enter a recursive call, returns false if limit exceeded
    pub fn enter_recursion(&mut self) -> bool {
        if self.current_recursion_depth >= self.max_recursion_depth {
            return false;
        }
        self.current_recursion_depth += 1;
        true
    }

    /// Exit a recursive call
    pub fn exit_recursion(&mut self) {
        if self.current_recursion_depth > 0 {
            self.current_recursion_depth -= 1;
        }
    }

    /// Get current recursion depth
    pub fn recursion_depth(&self) -> usize {
        self.current_recursion_depth
    }

    // === Provider Access ===

    /// Get the terminology provider
    pub fn terminology_provider(&self) -> Option<&dyn TerminologyProvider> {
        self.terminology_provider.as_deref()
    }

    /// Get the data provider
    pub fn data_provider(&self) -> Option<&dyn DataProvider> {
        self.data_provider.as_deref()
    }
}

/// Builder for constructing EvaluationContext
pub struct EvaluationContextBuilder {
    context: EvaluationContext,
}

impl EvaluationContextBuilder {
    /// Create a new builder
    pub fn new() -> Self {
        Self {
            context: EvaluationContext::new(),
        }
    }

    /// Set the context type and value
    pub fn context(mut self, context_type: impl Into<String>, value: CqlValue) -> Self {
        self.context.context_type = Some(context_type.into());
        self.context.context_value = Some(value);
        self
    }

    /// Set the evaluation timestamp
    pub fn timestamp(mut self, timestamp: DateTime<FixedOffset>) -> Self {
        self.context.evaluation_timestamp = timestamp;
        self
    }

    /// Set the main library
    pub fn library(mut self, library: Library) -> Self {
        self.context.main_library = Some(Arc::new(library));
        self
    }

    /// Add a parameter
    pub fn parameter(mut self, name: impl Into<String>, value: CqlValue) -> Self {
        self.context.parameters.insert(name.into(), value);
        self
    }

    /// Add multiple parameters
    pub fn parameters(mut self, params: impl IntoIterator<Item = (String, CqlValue)>) -> Self {
        for (name, value) in params {
            self.context.parameters.insert(name, value);
        }
        self
    }

    /// Set the terminology provider
    pub fn terminology_provider(mut self, provider: Arc<dyn TerminologyProvider>) -> Self {
        self.context.terminology_provider = Some(provider);
        self
    }

    /// Set the data provider
    pub fn data_provider(mut self, provider: Arc<dyn DataProvider>) -> Self {
        self.context.data_provider = Some(provider);
        self
    }

    /// Set maximum recursion depth
    pub fn max_recursion_depth(mut self, depth: usize) -> Self {
        self.context.max_recursion_depth = depth;
        self
    }

    /// Build the context
    pub fn build(self) -> EvaluationContext {
        self.context
    }
}

impl Default for EvaluationContextBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_context_creation() {
        let ctx = EvaluationContext::new();
        assert!(ctx.context_type.is_none());
        assert!(ctx.context_value.is_none());
    }

    #[test]
    fn test_context_with_patient() {
        let patient = CqlValue::Tuple(octofhir_cql_types::CqlTuple::from_elements([(
            "id",
            CqlValue::string("123"),
        )]));
        let ctx = EvaluationContext::new().with_context("Patient", patient);
        assert_eq!(ctx.context_type, Some("Patient".to_string()));
    }

    #[test]
    fn test_parameter_management() {
        let mut ctx = EvaluationContext::new();
        ctx.set_parameter("MeasurementPeriod", CqlValue::integer(2024));
        assert_eq!(
            ctx.get_parameter("MeasurementPeriod"),
            Some(&CqlValue::integer(2024))
        );
    }

    #[test]
    fn test_scope_management() {
        let mut ctx = EvaluationContext::new();
        ctx.push_scope();
        ctx.set_alias("E", CqlValue::integer(1));
        assert_eq!(ctx.get_alias("E"), Some(&CqlValue::integer(1)));
        ctx.pop_scope();
        assert_eq!(ctx.get_alias("E"), None);
    }

    #[test]
    fn test_nested_scopes() {
        let mut ctx = EvaluationContext::new();
        ctx.push_scope();
        ctx.set_alias("outer", CqlValue::integer(1));
        ctx.push_scope();
        ctx.set_alias("inner", CqlValue::integer(2));
        // Inner scope can access outer
        assert_eq!(ctx.get_alias("outer"), Some(&CqlValue::integer(1)));
        assert_eq!(ctx.get_alias("inner"), Some(&CqlValue::integer(2)));
        ctx.pop_scope();
        // After pop, inner is gone but outer remains
        assert_eq!(ctx.get_alias("outer"), Some(&CqlValue::integer(1)));
        assert_eq!(ctx.get_alias("inner"), None);
    }

    #[test]
    fn test_temporal_context() {
        let ctx = EvaluationContext::new();
        let now = ctx.now();
        let today = ctx.today();
        let time = ctx.time_of_day();

        // Just verify they return valid values
        assert!(now.year >= 2024);
        assert!(today.year >= 2024);
        assert!(time.hour < 24);
    }

    #[test]
    fn test_recursion_limit() {
        let mut ctx = EvaluationContext::new().with_max_recursion_depth(3);
        assert!(ctx.enter_recursion()); // 1
        assert!(ctx.enter_recursion()); // 2
        assert!(ctx.enter_recursion()); // 3
        assert!(!ctx.enter_recursion()); // exceeds limit
        ctx.exit_recursion();
        assert!(ctx.enter_recursion()); // now works again
    }

    #[test]
    fn test_builder() {
        let ctx = EvaluationContextBuilder::new()
            .parameter("test", CqlValue::boolean(true))
            .max_recursion_depth(50)
            .build();

        assert_eq!(ctx.get_parameter("test"), Some(&CqlValue::boolean(true)));
    }
}
