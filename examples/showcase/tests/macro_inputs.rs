use core::fmt::Write;
use std::{borrow::Cow, cell::RefCell};

use u18n::{Decimal, FormatRequest, Formatter, FormatterError, Money, RenderError};
use u18n_showcase::{LocaleTag, m_cart_stotal, m_cart_styped_utotal, t};

struct RequestFormatter;

impl Formatter for RequestFormatter {
    fn format(
        &self,
        request: FormatRequest<'_>,
        output: &mut dyn Write,
    ) -> Result<(), FormatterError> {
        output
            .write_str(request.locale)
            .map_err(|_| FormatterError::Failed)
    }
}

#[test]
fn existing_trait_object_sink_can_be_used_for_every_render_mode() {
    fn append(out: &mut dyn Write) -> Result<(), RenderError> {
        let amount = Decimal::new(1234, 2);
        let charge = Money::new(amount, "USD").expect("valid currency");
        let locale = LocaleTag::En;
        t! { name: "app.title", locale: locale, sink: out }?;
        m_cart_stotal! {
            locale: locale, sink: out,
            args: { currency: String::from("EUR").as_str(), amount: String::from("25") }
        }?;
        m_cart_styped_utotal! {
            locale: locale, formatter: &RequestFormatter, sink: out, args: {amount, charge}
        }?;
        t! {
            name: "cart.typed_total", locale: locale,
            formatter: &RequestFormatter, sink: out, args: {charge, amount}
        }?;
        out.write_char('!').map_err(|_| RenderError::WriteFailed)
    }

    let mut output = String::new();
    assert_eq!(append(&mut output), Ok(()));
    assert_eq!(
        output,
        "Tiny CartTotal: 25 EURTotal: en; charge: enTotal: en; charge: en!"
    );
}

#[test]
fn temporary_borrows_and_non_copy_display_values_keep_written_order() {
    let trace = RefCell::new(Vec::new());
    let value = |s| {
        trace.borrow_mut().push(s);
        String::from(s)
    };
    let direct = m_cart_stotal! {
        locale: LocaleTag::En,
        args: { currency: value("USD").as_str(), amount: value("42") }
    };
    assert_eq!(direct, Ok(Cow::Owned(String::from("Total: 42 USD"))));
    assert_eq!(trace.take(), ["USD", "42"]);
    let dispatched = t! {
        name: "cart.total", locale: LocaleTag::En,
        args: { currency: value("EUR").as_str(), amount: value("33") }
    };
    assert_eq!(dispatched, Cow::<str>::Owned(String::from("Total: 33 EUR")));
    assert_eq!(trace.take(), ["EUR", "33"]);
}

#[test]
fn argument_short_circuiting_stays_in_the_callers_scope() {
    fn append(out: &mut String, currency: Option<String>, direct: bool) -> Option<()> {
        let amount = || String::from("12");
        if direct {
            m_cart_stotal! {
                locale: LocaleTag::En, sink: out,
                args: { currency: currency?.as_str(), amount: amount() }
            }
            .ok()?;
        } else {
            t! {
                name: "cart.total", locale: LocaleTag::En, sink: out,
                args: { currency: currency?.as_str(), amount: amount() }
            }
            .ok()?;
        }
        Some(())
    }

    for direct in [true, false] {
        let mut output = String::new();
        assert_eq!(append(&mut output, None, direct), None);
        assert!(output.is_empty());
        assert_eq!(
            append(&mut output, Some(String::from("USD")), direct),
            Some(())
        );
        assert_eq!(output, "Total: 12 USD");
    }
}
