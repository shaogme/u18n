use u18n_showcase::{LocaleTag, m_cart_sitems, m_report_svalues, t};

fn main() {
    let locale = LocaleTag::En;
    let owner = "Ada";
    let gender = "other";
    let count = 42_u8;
    let second = vec![1, 2];

    let _ = m_cart_sitems! { locale: locale, args: { gender, owner, count: 42_u8 } };
    let _ = t! { name: "cart.items", locale: locale, args: { owner, count, gender } };
    let _ = m_report_svalues! { locale: locale, args: { second: 23, first: vec![1, 2] } };
    let _ = t! { name: "report.values", locale: locale, args: { second, first: 23 } };
    let _ = t! {
        name: "cart.items", locale: locale,
        args: { gender, count: {
            let invalid = 42_u8;
            invalid
        }, owner }
    };
}
