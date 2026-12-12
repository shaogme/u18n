use std::collections::{BTreeMap, BTreeSet};

use crate::{
    diagnostic::Diagnostic,
    semantic::model::{KeyResolution, LinkedLocale, LocaleInput, LocaleWork, SchemaSignature},
};

pub(super) struct FallbackContext<'a, 'input> {
    pub(super) work: &'a [LocaleWork<'input>],
    pub(super) schema_messages: &'a BTreeMap<String, SchemaSignature<'a>>,
    pub(super) allow_missing: bool,
}

#[derive(Clone, Copy)]
enum FallbackEdge {
    End,
    Target(usize),
    Invalid,
}

#[derive(Clone, Copy)]
enum Visit {
    New,
    Active(usize),
    Done,
}

pub(super) struct FallbackLinker {
    edges: Vec<FallbackEdge>,
    parent_first: Vec<usize>,
}

impl FallbackLinker {
    pub(super) fn resolve_catalog_locales(
        &self,
        context: FallbackContext<'_, '_>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<LinkedLocale> {
        let mut locales = context
            .work
            .iter()
            .map(|locale| LinkedLocale {
                locale_tag: locale.input.ast.locale.source_tag.clone(),
                locale_tag_span: locale.input.ast.locale.span,
                fallback: locale.fallback.clone(),
                messages: Vec::new(),
            })
            .collect::<Vec<_>>();
        let key_indices = context
            .schema_messages
            .keys()
            .enumerate()
            .map(|(index, key)| (key.as_str(), index))
            .collect::<BTreeMap<_, _>>();

        // Start with the completed parent row, then shadow just the authored keys.
        // Invalid edges block inheritance but never hide a local declaration.
        for &index in &self.parent_first {
            let Some(locale) = context.work.get(index) else {
                continue;
            };
            let mut messages = match self.edges.get(index) {
                Some(FallbackEdge::End) => vec![KeyResolution::Missing; key_indices.len()],
                Some(FallbackEdge::Target(parent)) => locales
                    .get(*parent)
                    .map(|parent| parent.messages.clone())
                    .unwrap_or_default(),
                Some(FallbackEdge::Invalid) | None => {
                    vec![KeyResolution::Blocked; key_indices.len()]
                }
            };
            for (key, &author_id) in &locale.messages {
                if let Some(slot) = key_indices
                    .get(key.as_str())
                    .and_then(|&id| messages.get_mut(id))
                {
                    *slot = KeyResolution::Resolved(author_id);
                }
            }
            if let Some(resolved) = locales.get_mut(index) {
                resolved.messages = messages;
            }
        }

        // Diagnostics follow catalog and schema order, not the graph traversal order.
        if !context.allow_missing {
            for (locale, resolved) in context.work.iter().zip(&locales) {
                for ((key, definition), resolution) in
                    context.schema_messages.iter().zip(&resolved.messages)
                {
                    if *resolution == KeyResolution::Missing {
                        diagnostics.push(
                            Diagnostic::from_span(
                                locale.input.ast.locale_span,
                                format!(
                                    "locale `{}` is missing schema key `{key}` from its fallback chain",
                                    resolved.locale_tag
                                ),
                            )
                            .with_related_span(definition.key.span, "schema key required by this catalog"),
                        );
                    }
                }
            }
        }
        locales
    }

    pub(super) fn check_fallbacks(
        locales: &[LocaleWork<'_>],
        locale_inputs: &[LocaleInput<'_>],
        locale_indices: &BTreeMap<String, usize>,
        unavailable_tags: &BTreeSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Self {
        // Check every header, including duplicate tags excluded from the canonical graph.
        for input in locale_inputs {
            let Some(target) = &input.ast.fallback else {
                continue;
            };
            if !locale_indices.contains_key(&target.source_tag)
                && !unavailable_tags.contains(&target.source_tag)
            {
                diagnostics.push(Diagnostic::from_span(
                    target.span,
                    format!(
                        "fallback locale `{}` is not present in the input set",
                        target.source_tag
                    ),
                ));
            }
        }
        let mut edges: Vec<_> = locales
            .iter()
            .map(|locale| match &locale.fallback {
                None => FallbackEdge::End,
                Some(tag) => match locale_indices.get(tag) {
                    Some(&index) => FallbackEdge::Target(index),
                    None => FallbackEdge::Invalid,
                },
            })
            .collect();
        let mut visits = vec![Visit::New; locales.len()];
        let mut parent_first = Vec::with_capacity(locales.len());
        let mut path = Vec::new();
        for start in 0..locales.len() {
            let mut current = start;
            while let Some(visit) = visits.get_mut(current) {
                match *visit {
                    Visit::Done => break,
                    Visit::Active(first) => {
                        // Only the cycle suffix loses its edges, not the path leading into it.
                        for &index in path.iter().skip(first) {
                            if let Some(edge) = edges.get_mut(index) {
                                *edge = FallbackEdge::Invalid;
                            }
                        }
                        if let (Some(from), Some(to)) = (
                            path.last().and_then(|&index| locales.get(index)),
                            locales.get(current),
                        ) {
                            diagnostics.push(Self::cycle_diagnostic(from, to));
                        }
                        break;
                    }
                    Visit::New => {
                        *visit = Visit::Active(path.len());
                        path.push(current);
                        let Some(FallbackEdge::Target(next)) = edges.get(current) else {
                            break;
                        };
                        current = *next;
                    }
                }
            }
            for index in path.drain(..).rev() {
                if let Some(visit) = visits.get_mut(index) {
                    *visit = Visit::Done;
                }
                parent_first.push(index);
            }
        }
        Self {
            edges,
            parent_first,
        }
    }

    fn cycle_diagnostic(from: &LocaleWork<'_>, to: &LocaleWork<'_>) -> Diagnostic {
        Diagnostic::from_span(
            from.fallback_span.unwrap_or(from.input.ast.locale_span),
            format!(
                "fallback cycle reaches locale `{}`",
                to.input.ast.locale.source_tag
            ),
        )
        .with_related_span(
            to.input.ast.locale.span,
            "locale reached again to close this fallback cycle",
        )
    }
}
