use std::collections::{BTreeMap, BTreeSet};

use u18n_ast::MessageDef;

use crate::{
    diagnostic::Diagnostic,
    semantic::model::{LinkedLocale, LinkedMessage, LocaleInput, LocaleWork, ResolvedMessage},
};

pub(super) struct FallbackContext<'a, 'input> {
    pub(super) work: &'a [LocaleWork<'input>],
    pub(super) schema_messages: &'a BTreeMap<String, &'a MessageDef>,
    pub(super) schema_source: &'a str,
    pub(super) allow_missing: bool,
}

#[derive(Clone, Copy)]
enum FallbackEdge {
    End,
    Target(usize),
    Invalid,
}

enum KeyResolution<'a> {
    Resolved(&'a LinkedMessage),
    Missing,
    Blocked,
}

pub(super) struct FallbackLinker {
    edges: Vec<FallbackEdge>,
}

impl FallbackLinker {
    pub(super) fn resolve_catalog_locales(
        &self,
        context: FallbackContext<'_, '_>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<LinkedLocale> {
        let mut locales = Vec::new();
        for (locale_index, locale) in context.work.iter().enumerate() {
            let mut resolved_messages = Vec::new();
            for (key, definition) in context.schema_messages {
                let resolution = self.resolve_key(context.work, locale_index, key);
                if matches!(resolution, KeyResolution::Missing) && !context.allow_missing {
                    diagnostics.push(
                        Diagnostic::from_span(
                            &locale.input.path,
                            &locale.input.source,
                            locale.input.ast.locale_span,
                            format!(
                                "locale `{}` is missing schema key `{key}` from its fallback chain",
                                locale.input.ast.locale.source_tag
                            ),
                        )
                        .with_related_span(
                            "<schema>",
                            context.schema_source,
                            definition.key.span,
                            "schema key required by this catalog",
                        ),
                    );
                }
                let message = match resolution {
                    KeyResolution::Resolved(message) => Some(message.clone()),
                    KeyResolution::Missing | KeyResolution::Blocked => None,
                };
                resolved_messages.push(ResolvedMessage {
                    key: definition.key.clone(),
                    message,
                });
            }
            locales.push(LinkedLocale {
                ast: locale.input.ast.clone(),
                messages: resolved_messages,
            });
        }
        locales
    }

    fn resolve_key<'a>(
        &self,
        work: &'a [LocaleWork<'_>],
        mut index: usize,
        key: &str,
    ) -> KeyResolution<'a> {
        while let Some(locale) = work.get(index) {
            if let Some(message) = locale.messages.get(key) {
                return KeyResolution::Resolved(message);
            }
            match self.edges.get(index) {
                Some(FallbackEdge::Target(next)) => index = *next,
                Some(FallbackEdge::End) => return KeyResolution::Missing,
                Some(FallbackEdge::Invalid) | None => return KeyResolution::Blocked,
            }
        }
        KeyResolution::Blocked
    }

    pub(super) fn check_fallbacks(
        locales: &[LocaleWork<'_>],
        locale_inputs: &[LocaleInput],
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
                    &input.path,
                    &input.source,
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
        let mut visited = BTreeSet::new();
        let mut path: Vec<usize> = Vec::new();
        for start in 0..locales.len() {
            path.clear();
            let mut current = start;
            while let Some(FallbackEdge::Target(next)) = edges.get(current).copied() {
                if !visited.insert(current) {
                    // Rejoining an earlier walk is not a cycle in this path.
                    if let Some(first) = path.iter().position(|&index| index == current) {
                        for index in path.iter().skip(first) {
                            if let Some(edge) = edges.get_mut(*index) {
                                *edge = FallbackEdge::Invalid;
                            }
                        }
                        if let (Some(from), Some(to)) = (
                            path.last().and_then(|&index| locales.get(index)),
                            locales.get(current),
                        ) {
                            diagnostics.push(Self::cycle_diagnostic(from, to));
                        }
                    }
                    break;
                }
                path.push(current);
                current = next;
            }
        }
        Self { edges }
    }

    fn cycle_diagnostic(from: &LocaleWork<'_>, to: &LocaleWork<'_>) -> Diagnostic {
        Diagnostic::from_span(
            &from.input.path,
            &from.input.source,
            from.fallback_span.unwrap_or(from.input.ast.locale_span),
            format!(
                "fallback cycle reaches locale `{}`",
                to.input.ast.locale.source_tag
            ),
        )
        .with_related_span(
            &to.input.path,
            &to.input.source,
            to.input.ast.locale.span,
            "locale reached again to close this fallback cycle",
        )
    }
}
