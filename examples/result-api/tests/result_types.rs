use u18n::{__dispatch_translation, Locale, RenderError, RenderedMessage};
use u18n_result_api_example::{catalogs, m_app_sgreeting, m_app_stitle, t};

#[test]
fn default_translation_signatures_preserve_static_and_owned_results() {
    let english = &catalogs::locale_en::LOCALE;
    let title: Result<&'static str, RenderError> = t! { name: "app.title", locale: english };
    let greeting: Result<String, RenderError> =
        t! { name: "app.greeting", locale: english, args: { name: "Ada" } };
    let macro_title: Result<&'static str, RenderError> = m_app_stitle! { locale: english };
    let macro_greeting: Result<String, RenderError> =
        m_app_sgreeting! { locale: english, args: {name: "Ada"} };

    assert_eq!(title, Ok("Result-based rendering"));
    assert_eq!(greeting, Ok(String::from("Hello, Ada!")));
    assert_eq!(macro_title, Ok("Result-based rendering"));
    assert_eq!(macro_greeting, Ok(String::from("Hello, Ada!")));
    let rendered: RenderedMessage = catalogs::locale_en::CATALOG
        .render(1, &[])
        .expect("dynamic rendering uses the Cow result type");
    assert_eq!(rendered, "Result-based rendering");
}

#[test]
fn default_output_mode_supports_keyed_sink_calls() {
    let english = &catalogs::locale_en::LOCALE;
    let mut output = String::from("prefix: ");
    let title: Result<(), RenderError> = m_app_stitle! { locale: english, sink: &mut output };
    assert_eq!(title, Ok(()));
    assert_eq!(output, "prefix: Result-based rendering");

    let mut output = String::from("prefix: ");
    let greeting: Result<(), RenderError> =
        t! { name: "app.greeting", locale: english, sink: &mut output, args: { name: "Ada" } };
    assert_eq!(greeting, Ok(()));
    assert_eq!(output, "prefix: Hello, Ada!");
}

#[test]
fn reborrows_existing_string_sinks_and_keeps_temporary_arguments_alive() {
    fn append(out: &mut String) -> Result<(), RenderError> {
        let english = &catalogs::locale_en::LOCALE;
        m_app_stitle! { locale: english, sink: out }?;
        t! {
            name: "app.greeting", locale: english, sink: out,
            args: { name: String::from("Ada").as_str() }
        }?;
        out.push('!');
        Ok(())
    }

    let mut output = String::new();
    assert_eq!(append(&mut output), Ok(()));
    assert_eq!(output, "Result-based renderingHello, Ada!!");
    let english = &catalogs::locale_en::LOCALE;
    let direct: Result<String, RenderError> =
        m_app_sgreeting! { locale: english, args: { name: String::from("Ada").as_str() } };
    let dispatched: Result<String, RenderError> =
        t! { name: "app.greeting", locale: english, args: { name: String::from("Ada").as_str() } };
    assert_eq!(direct.as_deref(), Ok("Hello, Ada!"));
    assert_eq!(dispatched, direct);
}

#[test]
fn generated_bindings_do_not_capture_call_site_constants() {
    use core::char::{
        REPLACEMENT_CHARACTER as __u18n_arguments, REPLACEMENT_CHARACTER as __u18n_locale,
        REPLACEMENT_CHARACTER as __u18n_message_data, REPLACEMENT_CHARACTER as __u18n_sink,
        REPLACEMENT_CHARACTER as __u18n_value_0,
    };

    let english = &catalogs::locale_en::LOCALE;
    let mut output = String::new();
    assert_eq!(
        m_app_stitle! { locale: english },
        Ok("Result-based rendering")
    );
    assert_eq!(
        t! { name: "app.greeting", locale: english, sink: &mut output, args: { name: "Ada" } },
        Ok(())
    );
    assert_eq!(output, "Hello, Ada!");
    assert_eq!(
        [
            __u18n_arguments,
            __u18n_locale,
            __u18n_message_data,
            __u18n_sink,
            __u18n_value_0
        ],
        ['\u{fffd}'; 5]
    );
}

#[test]
fn generated_bindings_do_not_capture_call_site_locals() {
    let __u18n_locale = &catalogs::locale_en::LOCALE;
    let __u18n_arguments = String::from("Ada");
    let __u18n_value_0 = __u18n_arguments.as_str();
    let mut __u18n_sink = String::new();
    assert_eq!(
        m_app_sgreeting! {
            locale: __u18n_locale, sink: &mut __u18n_sink, args: { name: __u18n_value_0 }
        },
        Ok(())
    );
    assert_eq!(__u18n_sink, "Hello, Ada!");
    assert_eq!(__u18n_value_0, "Ada");
}

#[test]
fn fixed_fallback_preserves_static_and_owned_output_types() {
    let english = &catalogs::locale_en::LOCALE;
    let invalid = Locale::new_trusted(english.index(), "wrong-tag");
    // Supply the optional fallback to the dispatcher without changing this
    // fixture's default, Result-returning t! macro.
    let title: &'static str = __dispatch_translation! {
        false, [u18n_result_api_example], "Unavailable";
        name: "app.title", locale: &invalid
    };
    let greeting: String = __dispatch_translation! {
        false, [u18n_result_api_example], "Unavailable";
        name: "app.greeting", locale: &invalid, args: { name: "Ada" }
    };
    assert_eq!(title, "Unavailable");
    assert_eq!(greeting, "Unavailable");
}
