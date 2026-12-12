use std::collections::{BTreeMap, btree_map::Entry};

use u18n_ast::{MessageKey, ParameterDef, SchemaAst, Span};

use crate::{
    diagnostic::Diagnostic,
    semantic::{
        model::{LinkedMessage, LocaleWork, ParameterBinding, SchemaSignature},
        pattern::{PatternLinkContext, PatternLinker},
    },
};

pub(super) struct SchemaLinker;

impl SchemaLinker {
    pub(super) fn check_schema<'schema>(
        schema: &'schema SchemaAst,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> BTreeMap<String, SchemaSignature<'schema>> {
        let mut messages: BTreeMap<String, SchemaSignature<'schema>> = BTreeMap::new();
        for message in &schema.messages {
            let entry = messages.entry(Self::key_text(&message.key));
            if let Entry::Occupied(first) = &entry {
                diagnostics.push(
                    Diagnostic::from_span(
                        message.key.span,
                        format!("duplicate schema message key `{}`", first.key()),
                    )
                    .with_related_span(first.get().key.span, "first schema declaration"),
                );
            }
            let parameters = Self::check_parameters(entry.key(), &message.parameters, diagnostics);
            entry.or_insert(SchemaSignature {
                key: &message.key,
                span: message.span,
                parameters,
            });
        }
        messages
    }

    fn check_parameters<'schema>(
        key: &str,
        declarations: &'schema [ParameterDef],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> BTreeMap<&'schema str, ParameterBinding<'schema>> {
        let mut parameters = BTreeMap::new();
        for (index, parameter) in declarations.iter().enumerate() {
            let name = parameter.name.text.as_str();
            match parameters.entry(name) {
                Entry::Vacant(binding) => {
                    binding.insert(ParameterBinding::Unique {
                        slot: u32::try_from(index).unwrap_or(u32::MAX),
                        parameter,
                    });
                }
                Entry::Occupied(mut binding) => {
                    let first_span = match binding.get() {
                        ParameterBinding::Unique { parameter, .. } => parameter.name.span,
                        ParameterBinding::Ambiguous { first_span } => *first_span,
                    };
                    diagnostics.push(
                        Diagnostic::from_span(
                            parameter.name.span,
                            format!("duplicate parameter `{name}` in message `{key}`"),
                        )
                        .with_related_span(first_span, "first parameter declaration"),
                    );
                    binding.insert(ParameterBinding::Ambiguous { first_span });
                }
            }
        }
        parameters
    }

    pub(super) fn link_locale_messages(
        locale: &mut LocaleWork<'_>,
        authored: &mut Vec<LinkedMessage>,
        schema_messages: &BTreeMap<String, SchemaSignature<'_>>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut first_declarations: BTreeMap<String, Span> = BTreeMap::new();
        for message in &locale.input.ast.messages {
            let key = Self::key_text(&message.key);
            let duplicate = first_declarations.get(&key).copied();
            if let Some(first_span) = duplicate {
                diagnostics.push(
                    Diagnostic::from_span(
                        message.key.span,
                        format!("duplicate locale message key `{key}`"),
                    )
                    .with_related_span(first_span, "first locale declaration"),
                );
            } else {
                first_declarations.insert(key.clone(), message.key.span);
            }
            let Some(signature) = schema_messages.get(&key) else {
                diagnostics.push(Diagnostic::from_span(
                    message.key.span,
                    format!("locale key `{key}` is not declared in the schema"),
                ));
                continue;
            };
            let linked_pattern = {
                let context = PatternLinkContext {
                    signature,
                    rules: &locale.rules,
                    rule_set_indices: &locale.rule_set_indices,
                    rule_errors: &locale.rule_errors,
                };
                PatternLinker::new(context, diagnostics).link(&message.pattern, false)
            };
            if duplicate.is_none() {
                locale.messages.insert(key.clone(), authored.len());
                authored.push(LinkedMessage {
                    key,
                    pattern: linked_pattern,
                    author_locale: locale.input.ast.locale.source_tag.clone(),
                });
            }
        }
    }

    pub(super) fn key_text(key: &MessageKey) -> String {
        key.segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join(".")
    }
}
