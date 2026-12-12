mod emit;
mod lower;
mod pool;

use std::collections::{BTreeMap, BTreeSet};

use u18n_ast::{
    CurrencyPrecision, FormatOptions, FormatStyle, Grouping, MessageKey, PluralCase,
    PluralCategory, PluralKind, Precision, Rounding,
};

use crate::{
    cldr::{ConjunctionData, OperandData, PredicateData, RangeData, RuleData, RuleSetData},
    diagnostic::Diagnostic,
    semantic::{LinkedCatalog, LinkedLocale, LinkedMessage, LinkedPattern, LinkedPatternPart},
};

use emit::{EmissionInput, SourceEmitter};
use lower::{
    LocaleProgramData, LowerBuilder, LoweredLocale, LoweredMessageShard, LoweredProgramStore,
    MessageBindingData, MessageProgramData, MessageSignatureData,
};
use pool::StringPool;

pub(super) struct CodeGenerator;

pub(crate) struct GeneratedSource {
    pub(crate) source: String,
    pub(crate) literal_fragments: usize,
    pub(crate) pool_bytes: usize,
    pub(crate) overlap_optimization_enabled: bool,
    pub(crate) keyed_literal_fragments: usize,
    pub(crate) keyed_pool_bytes: usize,
    pub(crate) keyed_shard_count: usize,
    pub(crate) keyed_optimized_shards: usize,
}

#[derive(Clone, Copy)]
pub(super) struct GenerationConfig<'a> {
    pub(super) pool_limit: usize,
    pub(super) atomic_locale: bool,
    pub(super) locale_tag_fallback: bool,
    pub(super) cow_macro_output: bool,
    pub(super) final_fallback_locale: Option<&'a str>,
    pub(super) render_error_fallback_message: Option<&'a str>,
}

pub(super) struct CodegenInput<'a> {
    pub(super) catalog: &'a LinkedCatalog,
    pub(super) locale_variants: &'a [String],
    pub(super) fingerprint: &'a str,
    pub(super) registry_digest: &'a str,
    pub(super) cardinal_digest: &'a str,
    pub(super) ordinal_digest: &'a str,
    pub(super) aliases_digest: &'a str,
    pub(super) supplemental_digest: &'a str,
    pub(super) main_parents: &'a BTreeMap<String, String>,
    pub(super) generation: GenerationConfig<'a>,
}

struct IndexedPattern<'a> {
    message: &'a LinkedMessage,
    key: String,
}

struct InternedPrograms<'a> {
    patterns: BTreeMap<&'a str, &'a LinkedPattern>,
    program_ids: BTreeMap<&'a str, u32>,
    rules: Vec<&'a RuleSetData>,
    rule_indices: BTreeMap<u32, u32>,
}

impl CodeGenerator {
    pub(super) fn locale_variants(
        locales: &[LinkedLocale],
    ) -> Result<Vec<String>, Vec<Diagnostic>> {
        // Keep the first tag in canonical catalog order as the reference for every collision.
        let mut seen: BTreeMap<String, &LinkedLocale> = BTreeMap::new();
        let mut variants = Vec::with_capacity(locales.len());
        let mut diagnostics = Vec::new();
        for locale in locales {
            let variant = match Self::variant_name(&locale.locale_tag) {
                Ok(name) => name,
                Err(message) => {
                    diagnostics.push(Diagnostic::from_span(locale.locale_tag_span, message));
                    continue;
                }
            };
            if let Some(original) = seen.get(&variant) {
                diagnostics.push(
                    Diagnostic::from_span(
                        locale.locale_tag_span,
                        format!(
                            "generated LocaleTag variant `{variant}` collides for `{}` and `{}`",
                            original.locale_tag, locale.locale_tag
                        ),
                    )
                    .with_related_span(
                        original.locale_tag_span,
                        "first locale generating this variant",
                    ),
                );
            } else {
                seen.insert(variant.clone(), locale);
            }
            variants.push(variant);
        }
        if diagnostics.is_empty() {
            Ok(variants)
        } else {
            Err(diagnostics)
        }
    }

    fn variant_name(tag: &str) -> Result<String, String> {
        let mut variant = String::new();
        for subtag in tag.split('-') {
            if subtag.is_empty()
                || subtag.len() > 8
                || !subtag.bytes().all(|byte| byte.is_ascii_alphanumeric())
            {
                return Err(format!(
                    "cannot name a generated variant for locale tag `{tag}`"
                ));
            }
            for (position, byte) in subtag.bytes().enumerate() {
                let normalized = if position == 0 {
                    byte.to_ascii_uppercase()
                } else {
                    byte.to_ascii_lowercase()
                };
                variant.push(char::from(normalized));
            }
        }
        Ok(variant)
    }

    pub(super) fn generate(input: CodegenInput<'_>) -> Result<GeneratedSource, String> {
        let CodegenInput {
            catalog,
            locale_variants,
            fingerprint,
            registry_digest,
            cardinal_digest,
            ordinal_digest,
            aliases_digest,
            supplemental_digest,
            main_parents,
            generation,
        } = input;
        // IDs are only for reuse. Deduplication and program order still use full structural keys.
        let indexed = catalog
            .authored
            .iter()
            .map(|message| {
                Ok(IndexedPattern {
                    message,
                    key: Self::pattern_key(&message.pattern, &catalog.rule_sets)?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let formatted_keys = catalog
            .authored
            .iter()
            .filter(|message| Self::has_format(&message.pattern))
            .map(|message| message.key.clone())
            .collect::<BTreeSet<_>>();
        let interned = Self::intern_patterns(indexed.iter(), &catalog.rule_sets)?;
        let pool = Self::build_pool(&interned, generation.pool_limit)?;
        let mut locales = Vec::new();
        for (locale_index, locale) in catalog.locales.iter().enumerate() {
            locales.push(Self::lower_locale(
                locale,
                &indexed,
                &interned,
                Self::checked_index(locale_index)?,
            )?);
        }
        let signatures = Self::message_signatures(catalog)?;
        let store = Self::lower_programs(interned, &pool, signatures)?;
        let message_shards = Self::lower_message_shards(catalog, &indexed, generation.pool_limit)?;
        let final_fallback = generation
            .final_fallback_locale
            .map(|tag| {
                locales
                    .iter()
                    .find(|locale| locale.locale_tag == tag)
                    .ok_or_else(|| {
                        format!("validated final fallback locale `{tag}` was not lowered")
                    })
            })
            .transpose()?;
        let output = SourceEmitter::emit(EmissionInput {
            catalog,
            locale_variants,
            fingerprint,
            registry_digest,
            cardinal_digest,
            ordinal_digest,
            aliases_digest,
            supplemental_digest,
            main_parents,
            generation,
            locales: &locales,
            store: &store,
            message_shards: &message_shards,
            final_fallback,
            text_pool: pool.value(),
            formatted_keys: &formatted_keys,
        })?;
        Ok(GeneratedSource {
            source: output,
            literal_fragments: pool.fragment_count(),
            pool_bytes: pool.value().len(),
            overlap_optimization_enabled: pool.overlap_optimization_enabled(),
            keyed_literal_fragments: message_shards
                .iter()
                .map(|shard| shard.literal_fragments)
                .sum(),
            keyed_pool_bytes: message_shards
                .iter()
                .map(|shard| shard.text_pool.len())
                .sum(),
            keyed_shard_count: message_shards.len(),
            keyed_optimized_shards: message_shards
                .iter()
                .filter(|shard| shard.overlap_optimization_enabled)
                .count(),
        })
    }

    fn intern_patterns<'a>(
        patterns: impl IntoIterator<Item = &'a IndexedPattern<'a>>,
        source_rules: &'a [RuleSetData],
    ) -> Result<InternedPrograms<'a>, String> {
        let mut interned_patterns = BTreeMap::new();
        for pattern in patterns {
            interned_patterns
                .entry(pattern.key.as_str())
                .or_insert(&pattern.message.pattern);
        }
        let mut referenced_rules = BTreeSet::new();
        for pattern in interned_patterns.values() {
            Self::collect_rule_sets(pattern, &mut referenced_rules);
        }
        let mut canonical_rules = BTreeMap::new();
        let mut source_rule_keys = BTreeMap::new();
        for source_index in &referenced_rules {
            let position = usize::try_from(*source_index)
                .map_err(|_| "plural rule-set index exceeds the host index limit".to_string())?;
            let rule_set = source_rules
                .get(position)
                .ok_or_else(|| "linked plural references an unavailable rule set".to_string())?;
            let key = Self::rule_set_key(rule_set);
            canonical_rules.entry(key.clone()).or_insert(rule_set);
            source_rule_keys.insert(*source_index, key);
        }
        let rule_ids = canonical_rules
            .keys()
            .enumerate()
            .map(|(index, key)| Self::checked_index(index).map(|id| (key.clone(), id)))
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let rule_indices = source_rule_keys
            .into_iter()
            .map(|(source_index, key)| {
                rule_ids
                    .get(&key)
                    .copied()
                    .map(|index| (source_index, index))
                    .ok_or_else(|| "interned plural rule set is missing".to_string())
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let program_ids = interned_patterns
            .keys()
            .enumerate()
            .map(|(index, &key)| Self::checked_index(index).map(|id| (key, id)))
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        Ok(InternedPrograms {
            patterns: interned_patterns,
            program_ids,
            rules: canonical_rules.into_values().collect(),
            rule_indices,
        })
    }

    fn lower_programs<'a>(
        interned: InternedPrograms<'a>,
        pool: &StringPool,
        signatures: Vec<MessageSignatureData>,
    ) -> Result<LoweredProgramStore<'a>, String> {
        let mut builder = LowerBuilder::new(interned.rule_indices);
        let mut programs = Vec::new();
        for pattern in interned.patterns.values() {
            let start = Self::checked_index(builder.instruction_count())?;
            builder.compile_pattern(pattern, pool)?;
            let end = Self::checked_index(builder.instruction_count())?;
            programs.push(MessageProgramData {
                instruction_start: start,
                instruction_end: end,
                static_text: Self::flatten_static_text(pattern),
            });
            builder.drain_selector_tasks(pool)?;
        }
        Ok(builder.finish(signatures, programs, interned.rules))
    }

    fn message_signatures(catalog: &LinkedCatalog) -> Result<Vec<MessageSignatureData>, String> {
        catalog
            .messages
            .iter()
            .map(|message| {
                Ok(MessageSignatureData {
                    argument_count: Self::checked_index(message.parameters.len())?,
                })
            })
            .collect()
    }

    fn flatten_static_text(pattern: &LinkedPattern) -> Option<String> {
        let mut text = String::new();
        for part in &pattern.parts {
            match part {
                LinkedPatternPart::Text { value, .. } => text.push_str(value),
                LinkedPatternPart::LineBreak { .. } => text.push('\n'),
                LinkedPatternPart::Argument { .. }
                | LinkedPatternPart::Pound { .. }
                | LinkedPatternPart::Plural { .. }
                | LinkedPatternPart::Select { .. }
                | LinkedPatternPart::Format { .. } => return None,
            }
        }
        Some(text)
    }

    fn lower_message_shards<'a>(
        catalog: &'a LinkedCatalog,
        indexed: &'a [IndexedPattern<'a>],
        pool_limit: usize,
    ) -> Result<Vec<LoweredMessageShard<'a>>, String> {
        let mut shards = Vec::with_capacity(catalog.messages.len());
        for (message_id, definition) in catalog.messages.iter().enumerate() {
            let key = Self::key_text(&definition.key);
            let resolved = catalog
                .locales
                .iter()
                .map(|locale| {
                    let pattern = locale
                        .messages
                        .get(message_id)
                        .ok_or_else(|| format!("locale `{}` lacks key `{key}`", locale.locale_tag))?
                        .lookup(indexed)?
                        .ok_or_else(|| {
                            format!(
                                "resolved message `{key}` is missing from locale `{}`",
                                locale.locale_tag
                            )
                        })?;
                    if pattern.message.key != key {
                        return Err(format!(
                            "resolved message order differs for locale `{}`",
                            locale.locale_tag
                        ));
                    }
                    Ok(pattern)
                })
                .collect::<Result<Vec<_>, String>>()?;
            let interned = Self::intern_patterns(resolved.iter().copied(), &catalog.rule_sets)?;
            let pool = Self::build_pool(&interned, pool_limit)?;
            let argument_count = Self::checked_index(definition.parameters.len())?;
            let locale_programs = catalog
                .locales
                .iter()
                .zip(resolved)
                .map(|(locale, pattern)| {
                    let program_id = interned
                        .program_ids
                        .get(pattern.key.as_str())
                        .copied()
                        .ok_or_else(|| "resolved message has no keyed program".to_string())?;
                    Ok(LocaleProgramData {
                        locale_tag: locale.locale_tag.clone(),
                        program_id,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let signature = MessageSignatureData { argument_count };
            let store = Self::lower_programs(interned, &pool, vec![signature])?;
            shards.push(LoweredMessageShard {
                message_id: Self::checked_index(message_id)?,
                argument_count,
                locale_programs,
                store,
                text_pool: pool.value().to_string(),
                literal_fragments: pool.fragment_count(),
                overlap_optimization_enabled: pool.overlap_optimization_enabled(),
            });
        }
        Ok(shards)
    }

    fn lower_locale(
        locale: &LinkedLocale,
        indexed: &[IndexedPattern<'_>],
        interned: &InternedPrograms<'_>,
        locale_index: u32,
    ) -> Result<LoweredLocale, String> {
        let locale_tag = locale.locale_tag.clone();
        let mut bindings = Vec::new();
        for (message_id, resolved) in locale.messages.iter().enumerate() {
            let Some(pattern) = resolved.lookup(indexed)? else {
                continue;
            };
            if pattern.message.author_locale != locale_tag {
                continue;
            }
            let program_id = interned
                .program_ids
                .get(pattern.key.as_str())
                .copied()
                .ok_or_else(|| "authored message has no interned program".to_string())?;
            bindings.push(MessageBindingData {
                message_id: Self::checked_index(message_id)?,
                program_id,
            });
        }
        let fallback_module = locale.fallback.as_deref().map(Self::locale_module);
        Ok(LoweredLocale {
            locale_index,
            module: Self::locale_module(&locale_tag),
            locale_tag,
            fallback_module,
            bindings,
        })
    }

    fn pattern_key(pattern: &LinkedPattern, rules: &[RuleSetData]) -> Result<String, String> {
        let mut output = String::new();
        Self::encode_pattern(pattern, rules, &mut output)?;
        Ok(output)
    }

    fn encode_pattern(
        pattern: &LinkedPattern,
        rules: &[RuleSetData],
        output: &mut String,
    ) -> Result<(), String> {
        output.push('P');
        Self::push_number(output, pattern.parts.len());
        for part in &pattern.parts {
            match part {
                LinkedPatternPart::Text { value, .. } => {
                    output.push('T');
                    Self::push_atom(output, value);
                }
                LinkedPatternPart::LineBreak { .. } => output.push('B'),
                LinkedPatternPart::Argument { slot, .. } => {
                    output.push('A');
                    Self::push_number(output, *slot);
                }
                LinkedPatternPart::Pound { .. } => output.push('H'),
                LinkedPatternPart::Plural {
                    slot,
                    kind,
                    rule_set_index,
                    branches,
                    ..
                } => {
                    output.push('L');
                    Self::push_number(output, *slot);
                    output.push(Self::plural_kind_code(*kind));
                    let rule_index = usize::try_from(*rule_set_index)
                        .map_err(|_| "plural rule-set index exceeds host limit".to_string())?;
                    let rule_set = rules.get(rule_index).ok_or_else(|| {
                        "linked plural references an unavailable rule set".to_string()
                    })?;
                    Self::push_atom(output, &Self::rule_set_key(rule_set));
                    let mut ordered = branches.iter().collect::<Vec<_>>();
                    ordered.sort_by_key(|branch| Self::case_rank(branch.case));
                    Self::push_number(output, ordered.len());
                    for branch in ordered {
                        Self::push_case(output, branch.case);
                        Self::encode_pattern(&branch.pattern, rules, output)?;
                    }
                }
                LinkedPatternPart::Select { slot, branches, .. } => {
                    output.push('S');
                    Self::push_number(output, *slot);
                    let mut ordered = branches.iter().collect::<Vec<_>>();
                    ordered.sort_by(|left, right| left.value.cmp(&right.value));
                    Self::push_number(output, ordered.len());
                    for branch in ordered {
                        Self::push_atom(output, &branch.value);
                        Self::encode_pattern(&branch.pattern, rules, output)?;
                    }
                }
                LinkedPatternPart::Format { slot, options, .. } => {
                    output.push('F');
                    Self::push_number(output, *slot);
                    Self::push_atom(output, &Self::format_options_key(options));
                }
            }
        }
        Ok(())
    }

    fn rule_set_key(rule_set: &RuleSetData) -> String {
        let mut output = String::new();
        output.push(Self::plural_kind_code(rule_set.kind));
        let mut categories = rule_set.categories.to_vec();
        categories.sort_by_key(|category| Self::category_code(*category));
        Self::push_number(&mut output, categories.len());
        for category in categories {
            output.push(char::from(b'0' + Self::category_code(category)));
        }
        let mut rules = rule_set
            .rules
            .iter()
            .map(|rule| (Self::category_code(rule.category), Self::rule_key(rule)))
            .collect::<Vec<_>>();
        rules.sort();
        Self::push_number(&mut output, rules.len());
        for (category, key) in rules {
            output.push(char::from(b'0' + category));
            Self::push_atom(&mut output, &key);
        }
        output
    }

    fn rule_key(rule: &RuleData) -> String {
        let mut alternatives = rule
            .alternatives
            .iter()
            .map(Self::conjunction_key)
            .collect::<Vec<_>>();
        alternatives.sort();
        let mut output = String::new();
        Self::push_number(&mut output, alternatives.len());
        for alternative in alternatives {
            Self::push_atom(&mut output, &alternative);
        }
        output
    }

    fn conjunction_key(conjunction: &ConjunctionData) -> String {
        let mut predicates = conjunction
            .predicates
            .iter()
            .map(Self::predicate_key)
            .collect::<Vec<_>>();
        predicates.sort();
        let mut output = String::new();
        Self::push_number(&mut output, predicates.len());
        for predicate in predicates {
            Self::push_atom(&mut output, &predicate);
        }
        output
    }

    fn predicate_key(predicate: &PredicateData) -> String {
        let mut ranges = predicate
            .ranges
            .iter()
            .map(Self::range_key)
            .collect::<Vec<_>>();
        ranges.sort();
        let mut output = String::new();
        output.push(Self::operand_code(predicate.operand));
        match predicate.modulus {
            Some(value) => {
                output.push('M');
                Self::push_number(&mut output, value);
            }
            None => output.push('N'),
        }
        output.push(if predicate.negated { '1' } else { '0' });
        output.push(if predicate.within { '1' } else { '0' });
        Self::push_number(&mut output, ranges.len());
        for range in ranges {
            Self::push_atom(&mut output, &range);
        }
        output
    }

    fn range_key(range: &RangeData) -> String {
        format!(
            "{}:{}:{}:{}",
            range.start.coefficient, range.start.scale, range.end.coefficient, range.end.scale
        )
    }

    fn collect_rule_sets(pattern: &LinkedPattern, referenced: &mut BTreeSet<u32>) {
        for part in &pattern.parts {
            match part {
                LinkedPatternPart::Plural {
                    rule_set_index,
                    branches,
                    ..
                } => {
                    referenced.insert(*rule_set_index);
                    for branch in branches {
                        Self::collect_rule_sets(&branch.pattern, referenced);
                    }
                }
                LinkedPatternPart::Select { branches, .. } => {
                    for branch in branches {
                        Self::collect_rule_sets(&branch.pattern, referenced);
                    }
                }
                LinkedPatternPart::Text { .. }
                | LinkedPatternPart::LineBreak { .. }
                | LinkedPatternPart::Argument { .. }
                | LinkedPatternPart::Format { .. }
                | LinkedPatternPart::Pound { .. } => {}
            }
        }
    }

    fn build_pool(
        interned: &InternedPrograms<'_>,
        pool_limit: usize,
    ) -> Result<StringPool, String> {
        let mut fragments = BTreeSet::new();
        for pattern in interned.patterns.values() {
            Self::collect_pattern_fragments(pattern, &mut fragments);
        }
        StringPool::build(fragments, pool_limit)
    }

    fn collect_pattern_fragments(pattern: &LinkedPattern, fragments: &mut BTreeSet<String>) {
        for part in &pattern.parts {
            match part {
                LinkedPatternPart::Text { value, .. } => {
                    if !value.is_empty() {
                        fragments.insert(value.clone());
                    }
                }
                LinkedPatternPart::Plural { branches, .. } => {
                    for branch in branches {
                        Self::collect_pattern_fragments(&branch.pattern, fragments);
                    }
                }
                LinkedPatternPart::Select { branches, .. } => {
                    for branch in branches {
                        if !branch.value.is_empty() {
                            fragments.insert(branch.value.clone());
                        }
                        Self::collect_pattern_fragments(&branch.pattern, fragments);
                    }
                }
                LinkedPatternPart::Argument { .. }
                | LinkedPatternPart::LineBreak { .. }
                | LinkedPatternPart::Format { .. }
                | LinkedPatternPart::Pound { .. } => {}
            }
        }
    }

    fn has_format(pattern: &LinkedPattern) -> bool {
        pattern.parts.iter().any(|part| match part {
            LinkedPatternPart::Format { .. } => true,
            LinkedPatternPart::Plural { branches, .. } => branches
                .iter()
                .any(|branch| Self::has_format(&branch.pattern)),
            LinkedPatternPart::Select { branches, .. } => branches
                .iter()
                .any(|branch| Self::has_format(&branch.pattern)),
            LinkedPatternPart::Text { .. }
            | LinkedPatternPart::LineBreak { .. }
            | LinkedPatternPart::Argument { .. }
            | LinkedPatternPart::Pound { .. } => false,
        })
    }

    fn format_options_key(options: &FormatOptions) -> String {
        match options {
            FormatOptions::Decimal {
                grouping,
                precision,
                rounding,
            } => format!(
                "D{}:{}:{}",
                match grouping {
                    Grouping::None => 'N',
                    Grouping::Auto => 'A',
                },
                match precision {
                    Precision::Input => "I".to_string(),
                    Precision::Fixed(digits) => format!("F{digits}"),
                },
                Self::rounding_code(*rounding)
            ),
            FormatOptions::Currency {
                precision,
                rounding,
            } => format!(
                "C{}:{}",
                match precision {
                    CurrencyPrecision::CurrencyDefault => "C".to_string(),
                    CurrencyPrecision::Fixed(digits) => format!("F{digits}"),
                },
                Self::rounding_code(*rounding)
            ),
            FormatOptions::Date { style } => format!("d{}", Self::style_code(*style)),
            FormatOptions::Time { style } => format!("t{}", Self::style_code(*style)),
            FormatOptions::Instant { style, time_zone } => {
                let mut key = format!("i{}", Self::style_code(*style));
                Self::push_atom(&mut key, time_zone);
                key
            }
        }
    }

    fn case_rank(case: PluralCase) -> (u8, u64) {
        match case {
            PluralCase::Exact(value) => (0, value),
            PluralCase::Category(category) => (1 + Self::category_code(category), 0),
        }
    }

    fn push_case(output: &mut String, case: PluralCase) {
        match case {
            PluralCase::Exact(value) => {
                output.push('E');
                Self::push_number(output, value);
            }
            PluralCase::Category(category) => {
                output.push('C');
                output.push(char::from(b'0' + Self::category_code(category)));
            }
        }
    }

    fn plural_kind_code(kind: PluralKind) -> char {
        match kind {
            PluralKind::Cardinal => 'C',
            PluralKind::Ordinal => 'O',
        }
    }

    fn category_code(category: PluralCategory) -> u8 {
        match category {
            PluralCategory::Zero => 0,
            PluralCategory::One => 1,
            PluralCategory::Two => 2,
            PluralCategory::Few => 3,
            PluralCategory::Many => 4,
            PluralCategory::Other => 5,
        }
    }

    fn operand_code(operand: OperandData) -> char {
        match operand {
            OperandData::N => 'n',
            OperandData::I => 'i',
            OperandData::V => 'v',
            OperandData::W => 'w',
            OperandData::F => 'f',
            OperandData::T => 't',
            OperandData::C => 'c',
            OperandData::E => 'e',
        }
    }

    fn rounding_code(rounding: Rounding) -> char {
        match rounding {
            Rounding::HalfEven => 'e',
            Rounding::HalfUp => 'u',
            Rounding::TowardZero => 't',
            Rounding::AwayFromZero => 'a',
        }
    }

    fn style_code(style: FormatStyle) -> char {
        match style {
            FormatStyle::Short => 's',
            FormatStyle::Medium => 'm',
            FormatStyle::Long => 'l',
            FormatStyle::Full => 'f',
        }
    }

    fn push_atom(output: &mut String, value: &str) {
        output.push_str(&value.len().to_string());
        output.push(':');
        output.push_str(value);
    }

    fn push_number(output: &mut String, value: impl ToString) {
        Self::push_atom(output, &value.to_string());
    }

    fn checked_index(value: usize) -> Result<u32, String> {
        u32::try_from(value).map_err(|_| "generated table exceeds the u32 index limit".to_string())
    }

    fn locale_module(tag: &str) -> String {
        format!("locale_{}", tag.to_ascii_lowercase().replace('-', "_"))
    }

    fn key_text(key: &MessageKey) -> String {
        key.segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join(".")
    }
}

#[cfg(test)]
mod tests {
    use super::CodeGenerator;

    #[test]
    fn variant_names_concatenate_normalized_subtags() {
        assert_eq!(CodeGenerator::variant_name("en"), Ok("En".to_string()));
        assert_eq!(
            CodeGenerator::variant_name("es-419"),
            Ok("Es419".to_string())
        );
        assert_eq!(
            CodeGenerator::variant_name("en-x-private"),
            Ok("EnXPrivate".to_string())
        );
        assert_eq!(
            CodeGenerator::variant_name("zh-Hant-HK"),
            Ok("ZhHantHk".to_string())
        );
    }
}
