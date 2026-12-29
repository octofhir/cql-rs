//! Local dependencies collected after identifier and scope resolution.
use super::{AstLibrary, AstToElmConverter, ExpressionDef, TypeSpecifier};
use octofhir_cql_diagnostics::{CQL0114, CqlError};
use std::collections::HashMap;

#[derive(Debug)]
pub(super) enum Reference {
    Expression(String),
    Call(String, usize, Option<Vec<TypeSpecifier>>),
}

impl AstToElmConverter {
    pub(super) fn check_cycles(
        &self,
        ast: &AstLibrary,
        defs: &[ExpressionDef],
        refs: Vec<Vec<Reference>>,
    ) {
        // An expression and a zero-argument function are distinct declarations.
        let mut index = HashMap::<(&str, Option<usize>), Vec<usize>>::new();
        for (i, def) in defs.iter().enumerate() {
            index
                .entry((&def.name, def.is_function().then(|| def.arity())))
                .or_default()
                .push(i);
        }
        let resolve = |dependency: &Reference| {
            let (name, arity, signature) = match dependency {
                Reference::Expression(name) => (name, None, None),
                Reference::Call(name, arity, signature) => {
                    (name, Some(*arity), signature.as_deref())
                }
            };
            let candidates = index.get(&(name.as_str(), arity))?;
            if let [only] = candidates.as_slice() {
                return Some(*only);
            }
            // A dynamic or ambiguous call to another overload isn't proof of recursion.
            let signature = signature?;
            let mut best = None;
            let mut minimum = usize::MAX;
            for &i in candidates {
                let cost: Option<usize> = defs[i]
                    .operand
                    .as_ref()?
                    .iter()
                    .zip(signature)
                    .map(|(op, arg)| op.operand_type_specifier.as_ref()?.conversion_cost(arg))
                    .sum();
                if let Some(cost) = cost {
                    if cost < minimum {
                        minimum = cost;
                        best = Some(i);
                    } else if cost == minimum {
                        best = None;
                    }
                }
            }
            best
        };
        let edges: Vec<Vec<usize>> = refs
            .iter()
            .map(|dependencies| {
                let mut targets: Vec<_> = dependencies.iter().filter_map(resolve).collect();
                targets.sort_unstable();
                targets.dedup();
                targets
            })
            .collect();

        // Walk iteratively so long forward-reference chains don't consume the stack.
        let mut seen = vec![false; defs.len()];
        let mut active = vec![None; defs.len()];
        let mut path = Vec::new();
        for root in 0..defs.len() {
            if seen[root] || edges[root].is_empty() {
                continue;
            }
            let mut stack = vec![(root, 0)];
            while let Some((node, next)) = stack.pop() {
                if next == 0 {
                    active[node] = Some(path.len());
                    path.push(node);
                    seen[node] = true;
                }
                let Some(&target) = edges[node].get(next) else {
                    active[node] = None;
                    path.pop();
                    continue;
                };
                stack.push((node, next + 1));
                if let Some(start) = active[target] {
                    let cycle = path[start..]
                        .iter()
                        .chain([&target])
                        .map(|&i| defs[i].name.as_str())
                        .collect::<Vec<_>>()
                        .join(" -> ");
                    self.report(
                        CqlError::semantic(CQL0114, format!("circular reference: {cycle}")),
                        Some(ast.statements[node].span),
                    );
                } else if !seen[target] {
                    stack.push((target, 0));
                }
            }
        }
    }
}
