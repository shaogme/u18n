use std::{cell::OnceCell, iter};

use u18n_ast::{FileId, Span};
use unicode_width::UnicodeWidthStr;

use crate::api::CompilationInput;

enum Origin {
    File(FileId),
    Schema,
    Locales,
}

struct Label {
    origin: Origin,
    start: usize,
    end: usize,
    message: String,
}

pub(super) struct Diagnostic {
    primary: Label,
    related: Vec<Label>,
}

struct Source<'a> {
    path: &'a str,
    text: &'a str,
    starts: OnceCell<Vec<usize>>,
}

pub(super) struct SourceMap<'a> {
    files: Vec<Source<'a>>,
}

impl Label {
    fn from_span(span: Span, message: String) -> Self {
        Self {
            origin: match span.file_id {
                FileId(0) => Origin::Schema,
                id => Origin::File(id),
            },
            start: span.start as usize,
            end: span.end as usize,
            message,
        }
    }
}

impl Diagnostic {
    pub(super) fn at(file: FileId, start: usize, end: usize, message: String) -> Self {
        Self {
            primary: Label {
                origin: Origin::File(file),
                start,
                end,
                message,
            },
            related: Vec::new(),
        }
    }

    pub(super) fn no_locales(message: String) -> Self {
        Self {
            primary: Label {
                origin: Origin::Locales,
                start: 0,
                end: 0,
                message,
            },
            related: Vec::new(),
        }
    }

    pub(super) fn from_span(span: Span, message: String) -> Self {
        Self {
            primary: Label::from_span(span, message),
            related: Vec::new(),
        }
    }

    pub(super) fn with_related_span(mut self, span: Span, label: &str) -> Self {
        self.related.push(Label::from_span(span, label.to_string()));
        self
    }
}

impl<'a> SourceMap<'a> {
    pub(super) fn new(input: &'a CompilationInput) -> Self {
        // File IDs follow the original input order, even when some files produced no AST.
        let files = iter::once(input.schema())
            .chain(input.locales())
            .map(|file| Source {
                path: file.name(),
                text: file.contents(),
                starts: OnceCell::new(),
            })
            .collect();
        Self { files }
    }

    pub(super) fn render(&self, diagnostics: &[Diagnostic]) -> String {
        let mut output = String::new();
        for diagnostic in diagnostics {
            if !output.is_empty() {
                output.push('\n');
            }
            self.render_label(&diagnostic.primary, &mut output);
            for related in &diagnostic.related {
                output.push_str("\nrelated: ");
                self.render_label(related, &mut output);
            }
        }
        output
    }

    fn render_label(&self, label: &Label, output: &mut String) {
        let source = match label.origin {
            Origin::File(FileId(id)) => self.files.get(id as usize),
            Origin::Schema => self.files.first(),
            Origin::Locales => None,
        };
        let path = match label.origin {
            Origin::File(_) => source.map_or("<unknown>", |file| file.path),
            Origin::Schema => "<schema>",
            Origin::Locales => "<locales>",
        };
        if let Some(source) = source {
            source.render(path, label, output);
        } else {
            output.push_str(&format!("{path}:1:1: {}\n  \n  ^", label.message));
        }
    }
}

impl Source<'_> {
    fn line_starts(&self) -> &[usize] {
        self.starts.get_or_init(|| {
            let mut starts = vec![0];
            let mut bytes = self.text.bytes().enumerate().peekable();
            while let Some((offset, byte)) = bytes.next() {
                match byte {
                    b'\r' if bytes.peek().is_some_and(|(_, next)| *next == b'\n') => {}
                    b'\r' | b'\n' => starts.push(offset + 1),
                    _ => {}
                }
            }
            starts
        })
    }

    fn line_index(&self, position: usize) -> usize {
        self.line_starts()
            .partition_point(|&offset| offset <= position)
            .saturating_sub(1)
    }

    fn line(&self, index: usize) -> (usize, &str) {
        let starts = self.line_starts();
        let start = starts.get(index).copied().unwrap_or(self.text.len());
        let end = starts.get(index + 1).copied().unwrap_or(self.text.len());
        let text = self.text.get(start..end).unwrap_or_default();
        (start, text.trim_end_matches(['\r', '\n']))
    }

    fn column(&self, line: usize, position: usize) -> usize {
        let (start, text) = self.line(line);
        let offset = position.saturating_sub(start).min(text.len());
        text.get(..offset).unwrap_or_default().chars().count() + 1
    }

    fn render(&self, path: &str, label: &Label, output: &mut String) {
        let start = self.text.floor_char_boundary(label.start);
        let end = self.text.ceil_char_boundary(label.end).max(start);
        let first = self.line_index(start);
        let column = self.column(first, start);
        output.push_str(&format!("{path}:{}:{column}: {}", first + 1, label.message));

        // The exclusive endpoint may be on a line containing no selected bytes.
        let last = self.line_index(end.saturating_sub(1).max(start));
        let end_line = self.line_index(end);
        if end_line > first {
            let end_column = self.column(end_line, end);
            output.push_str(&format!(" (ends at {}:{end_column})", end_line + 1));
        }
        self.render_line(first, start, end, output);
        if last > first {
            if last == first + 2 {
                self.render_line(first + 1, start, end, output);
            } else if last > first + 2 {
                output.push_str("\n  ...");
            }
            self.render_line(last, start, end, output);
        }
    }

    fn render_line(&self, index: usize, start: usize, end: usize, output: &mut String) {
        let (line_start, line) = self.line(index);
        let left = start.saturating_sub(line_start).min(line.len());
        let right = end.saturating_sub(line_start).min(line.len());
        let prefix = line.get(..left).unwrap_or_default();
        let selected = line.get(left..right).unwrap_or_default();
        let suffix = line.get(right..).unwrap_or_default();

        output.push_str("\n  ");
        let padding = Self::append_text(output, prefix, 0);
        let width = Self::append_text(output, selected, padding) - padding;
        Self::append_text(output, suffix, padding + width);
        output.push_str("\n  ");
        output.push_str(&" ".repeat(padding));
        output.push_str(&"^".repeat(width.max(1)));
    }

    fn append_text(output: &mut String, text: &str, mut cells: usize) -> usize {
        for (index, part) in text.split('\t').enumerate() {
            if index != 0 {
                let spaces = 4 - cells % 4;
                output.push_str(&" ".repeat(spaces));
                cells += spaces;
            }
            output.push_str(part);
            cells += part.width();
        }
        cells
    }
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use u18n_ast::{FileId, Span};

    use crate::api::{CompilationInput, SourceFile};

    use super::{Diagnostic, SourceMap};

    fn render(source: &str, start: usize, end: usize) -> String {
        let input = CompilationInput::new(
            SourceFile::new("schema.u18n", ""),
            vec![SourceFile::new("locale.u18n", source)],
        );
        let diagnostic = Diagnostic::at(FileId(1), start, end, "bad".into());
        SourceMap::new(&input).render(&[diagnostic])
    }

    #[test]
    fn reports_the_same_line_and_column_for_all_source_line_endings() {
        for eol in ["\n", "\r\n", "\r"] {
            let source = format!("header{eol}message x");
            let start = source.find('x').expect("fixture contains x");
            assert_eq!(
                render(&source, start, start + 1),
                "locale.u18n:2:9: bad\n  message x\n          ^"
            );
        }
    }

    #[test]
    fn keeps_scalar_columns_but_marks_each_line_in_display_cells() {
        for eol in ["\n", "\r\n", "\r"] {
            let source = format!("header{eol}\t中x{eol}文!{eol}z");
            let start = source.find('x').expect("fixture contains x");
            let end = source.find('!').expect("fixture contains !");
            assert_eq!(
                render(&source, start, end),
                "locale.u18n:2:3: bad (ends at 3:2)\n      中x\n        ^\n  文!\n  ^^"
            );
        }
        assert_eq!(
            render("a\tx", 1, 2),
            "locale.u18n:1:2: bad\n  a   x\n   ^^^"
        );
        assert_eq!(
            render("e\u{301}x", 3, 4),
            "locale.u18n:1:3: bad\n  e\u{301}x\n   ^"
        );
    }

    #[test]
    fn marks_empty_ranges_without_selecting_past_an_exclusive_line_boundary() {
        for eol in ["\n", "\r\n", "\r"] {
            let source = format!("abc{eol}xyz{eol}");
            assert_eq!(render(&source, 3, 3), "locale.u18n:1:4: bad\n  abc\n     ^");
            assert_eq!(
                render(&source, 1, 3 + eol.len()),
                "locale.u18n:1:2: bad (ends at 2:1)\n  abc\n   ^^"
            );
            assert_eq!(
                render(&source, source.len(), source.len()),
                "locale.u18n:3:1: bad\n  \n  ^"
            );
        }
    }

    #[test]
    fn bounds_long_multiline_excerpts_and_clamps_offsets() {
        let source = "abc\nsecond\nthird\nlast!";
        assert_eq!(
            render(source, 1, source.len() - 1),
            "locale.u18n:1:2: bad (ends at 4:5)\n  abc\n   ^^\n  ...\n  last!\n  ^^^^"
        );
        assert_eq!(
            render("中", 1, usize::MAX),
            "locale.u18n:1:1: bad\n  中\n  ^^"
        );
    }

    #[test]
    fn shares_input_text_and_line_index_across_primary_and_related_labels() {
        let input = CompilationInput::new(
            SourceFile::new("schema.u18n", "A\nB"),
            vec![
                SourceFile::new("first.u18n", "first"),
                SourceFile::new("second.u18n", "second"),
            ],
        );
        let sources = SourceMap::new(&input);
        let schema = sources.files.first().expect("schema source");
        assert!(ptr::eq(schema.text, input.schema().contents()));
        assert!(ptr::eq(schema.path, input.schema().name()));
        assert!(schema.starts.get().is_none());

        let first = Diagnostic::at(FileId(0), 0, 1, "syntax".into());
        assert_eq!(
            sources.render(&[first]),
            "schema.u18n:1:1: syntax\n  A\n  ^"
        );
        let index = schema
            .starts
            .get()
            .expect("indexed by first label")
            .as_ptr();
        let second = Diagnostic::at(FileId(2), 0, 6, "error".into())
            .with_related_span(
                Span {
                    file_id: FileId(1),
                    start: 0,
                    end: 5,
                },
                "original",
            )
            .with_related_span(
                Span {
                    file_id: FileId(0),
                    start: 0,
                    end: 3,
                },
                "signature",
            );
        assert_eq!(
            sources.render(&[second]),
            concat!(
                "second.u18n:1:1: error\n  second\n  ^^^^^^",
                "\nrelated: first.u18n:1:1: original\n  first\n  ^^^^^",
                "\nrelated: <schema>:1:1: signature (ends at 2:2)\n  A\n  ^\n  B\n  ^"
            )
        );
        assert_eq!(index, schema.line_starts().as_ptr());
    }
}
