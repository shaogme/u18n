use core::fmt::Write;

use u18n::{
    CivilDate, CivilTime, Decimal, FormatOptions, FormatRequest, FormatValue, Formatter,
    FormatterError, Instant, Money, OrdinalCount, PluralCount, PluralDecimal,
};
use u18n_single_locale::{
    LocaleTag, m_route_hmap, m_route_smap, m_route_strip_hcard_uv2_us_uh_uu, m_route_uhmap,
    m_route_umap, m_route_usmap, m_route_uumap, t,
};

struct TripFormatter;

impl Formatter for TripFormatter {
    fn format(
        &self,
        request: FormatRequest<'_>,
        output: &mut dyn Write,
    ) -> Result<(), FormatterError> {
        let result = match (request.value, request.options) {
            (FormatValue::Decimal(rate), FormatOptions::Decimal { .. }) => {
                write!(output, "{}e-{}", rate.coefficient(), rate.scale())
            }
            (FormatValue::Money(fare), FormatOptions::Currency { .. }) => write!(
                output,
                "{} {}e-{}",
                fare.currency(),
                fare.amount().coefficient(),
                fare.amount().scale()
            ),
            (FormatValue::Date(day), FormatOptions::Date { .. }) => {
                write!(
                    output,
                    "{:04}-{:02}-{:02}",
                    day.year(),
                    day.month(),
                    day.day()
                )
            }
            (FormatValue::Time(departure), FormatOptions::Time { .. }) => {
                write!(output, "{:02}:{:02}", departure.hour(), departure.minute())
            }
            (FormatValue::Instant(logged), FormatOptions::Instant { time_zone, .. }) => {
                write!(output, "{} {time_zone}", logged.unix_seconds())
            }
            _ => return Err(FormatterError::Unsupported),
        };
        result.map_err(|_| FormatterError::Failed)
    }
}

#[test]
fn encoded_separators_are_distinct_from_literal_escape_sequences() {
    macro_rules! assert_key {
        ($direct:ident, $key:literal, $expected:literal) => {
            assert_eq!($direct! { locale: LocaleTag::En }.as_deref(), Ok($expected));
            assert_eq!(
                t! { name: $key, locale: LocaleTag::En }.as_deref(),
                Ok($expected)
            );
        };
    }

    assert_key!(m_route_smap, "route.map", "dot");
    assert_key!(m_route_hmap, "route-map", "hyphen");
    assert_key!(m_route_umap, "route_map", "underscore");
    assert_key!(m_route_usmap, "route_smap", "literal _s");
    assert_key!(m_route_uhmap, "route_hmap", "literal _h");
    assert_key!(m_route_uumap, "route_umap", "literal _u");
}

#[test]
fn both_entry_points_bind_all_ten_tags_and_a_raw_identifier() {
    let r#type = "express";
    let line = 42;
    let stops = PluralCount::new(1);
    let distance = PluralDecimal::new(100, 2).expect("valid distance");
    let rank = OrdinalCount::new(23);
    let rate = Decimal::new(125, 2);
    let fare = Money::new(Decimal::new(375, 2), "USD").expect("valid currency");
    let day = CivilDate::new(2026, 7, 4).expect("valid date");
    let departure = CivilTime::new(9, 30, 0, 0).expect("valid time");
    let logged = Instant::new(1_783_150_200, 0).expect("valid instant");

    let direct = m_route_strip_hcard_uv2_us_uh_uu! {
        locale: LocaleTag::En,
        formatter: &TripFormatter,
        args: { logged, departure, day, fare, rate, rank, distance, stops, line, r#type },
    };
    let dispatched = t! {
        name: "route.trip-card_v2_s_h_u",
        locale: LocaleTag::En,
        formatter: &TripFormatter,
        args: { r#type: r#type, line, stops, distance, rank, rate, fare, day, departure, logged },
    };

    let expected = concat!(
        "Express 42: 1 stop, 1.00 miles, 23rd\n",
        "Rate: 125e-2; fare: USD 375e-2\n",
        "2026-07-04 at 09:30; logged 1783150200 UTC",
    );
    assert_eq!(direct.as_deref(), Ok(expected));
    assert_eq!(dispatched.as_deref(), Ok(expected));
}
