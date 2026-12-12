pub(crate) use linked_parts::{LinkedPatternPart, LinkedPluralBranch, LinkedSelectBranch};

use std::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};

use u18n_ast::{LocaleAst, MessageDef, MessageKey, ParameterDef, PluralKind, Span};

use crate::cldr::RuleSetData;

pub(crate) struct LocaleInput<'a> {
    pub(crate) source: &'a str,
    pub(crate) ast: LocaleAst,
}

pub(crate) struct LocaleParseStatus {
    pub(crate) had_errors: bool,
    pub(crate) unavailable_tags: BTreeSet<String>,
}

pub(crate) struct LinkedPattern {
    pub(crate) parts: Vec<LinkedPatternPart>,
    pub(crate) span: Span,
}

pub(crate) struct LinkedMessage {
    pub(crate) key: String,
    pub(crate) pattern: LinkedPattern,
    pub(crate) author_locale: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum KeyResolution {
    Resolved(usize),
    Missing,
    Blocked,
}

impl KeyResolution {
    // Both the linked message pool and its codegen index use the same author IDs.
    pub(crate) fn lookup<T>(self, table: &[T]) -> Result<Option<&T>, String> {
        match self {
            Self::Resolved(id) => table
                .get(id)
                .map(Some)
                .ok_or_else(|| "resolved message has an invalid author ID".to_string()),
            Self::Missing => Ok(None),
            Self::Blocked => Err("invalid fallback edge reached a validated catalog".to_string()),
        }
    }
}

pub(crate) struct LinkedLocale {
    pub(crate) locale_tag: String,
    pub(crate) locale_tag_span: Span,
    pub(crate) fallback: Option<String>,
    pub(crate) messages: Vec<KeyResolution>,
}

pub(crate) struct LinkedCatalog {
    pub(crate) authored: Vec<LinkedMessage>,
    pub(crate) messages: Vec<MessageDef>,
    pub(crate) locales: Vec<LinkedLocale>,
    pub(crate) rule_sets: Vec<RuleSetData>,
}

pub(super) enum ParameterBinding<'a> {
    Unique {
        slot: u32,
        parameter: &'a ParameterDef,
    },
    Ambiguous {
        first_span: Span,
    },
}

pub(super) struct SchemaSignature<'a> {
    pub(super) key: &'a MessageKey,
    pub(super) span: Span,
    pub(super) parameters: BTreeMap<&'a str, ParameterBinding<'a>>,
}

pub(super) struct LocaleWork<'a> {
    pub(super) input: &'a LocaleInput<'a>,
    pub(super) fallback: Option<String>,
    pub(super) fallback_span: Option<Span>,
    pub(super) rules: BTreeMap<PluralKind, RuleSetData>,
    pub(super) rule_set_indices: BTreeMap<PluralKind, u32>,
    pub(super) rule_errors: BTreeMap<PluralKind, String>,
    pub(super) messages: BTreeMap<String, usize>,
}

mod linked_parts {
    use std::{string::String, vec::Vec};

    use u18n_ast::{FormatOptions, PluralCase, PluralKind, Span};

    use super::LinkedPattern;

    pub(crate) struct LinkedPluralBranch {
        pub(crate) case: PluralCase,
        pub(crate) pattern: LinkedPattern,
        pub(crate) span: Span,
    }

    pub(crate) struct LinkedSelectBranch {
        pub(crate) value: String,
        pub(crate) pattern: LinkedPattern,
        pub(crate) span: Span,
    }

    pub(crate) enum LinkedPatternPart {
        Text {
            value: String,
            span: Span,
        },
        LineBreak {
            span: Span,
        },
        Argument {
            slot: u32,
            span: Span,
        },
        Plural {
            slot: u32,
            kind: PluralKind,
            rule_set_index: u32,
            branches: Vec<LinkedPluralBranch>,
            span: Span,
        },
        Select {
            slot: u32,
            branches: Vec<LinkedSelectBranch>,
            span: Span,
        },
        Format {
            slot: u32,
            options: FormatOptions,
            span: Span,
        },
        Pound {
            span: Span,
        },
    }
}
