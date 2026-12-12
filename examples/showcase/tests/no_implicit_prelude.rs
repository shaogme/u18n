#![no_implicit_prelude]

extern crate u18n;
extern crate u18n_showcase;

use ::std::{assert, assert_eq, borrow::Cow, matches, result::Result::Err, string::String};
use u18n::{Locale, RenderError};
use u18n_showcase::{LocaleTag, catalogs, t};

#[test]
fn fallback_borrows_text_without_prelude_traits() {
    let english = &catalogs::locale_en::LOCALE;
    let invalid = Locale::new_trusted(english.index(), "wrong-tag");
    let title: Cow<'static, str> = t! { name: "app.title", locale: &invalid };
    let total: Cow<'static, str> = t! {
        name: "cart.total", locale: &invalid, args: { amount: 12, currency: "USD" }
    };
    assert!(matches!(title, Cow::Borrowed("Unable to render message")));
    assert!(matches!(total, Cow::Borrowed("Unable to render message")));
    assert_eq!(t! { name: "app.title", locale: LocaleTag::En }, "Tiny Cart");

    let mut output = String::new();
    let result = t! { name: "app.title", locale: &invalid, sink: &mut output };
    assert_eq!(result, Err(RenderError::LocaleMismatch));
    assert!(output.is_empty());
}
