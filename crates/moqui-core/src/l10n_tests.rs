/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

use moqui_lib::object::Value;

use jiff::tz::TimeZone;

use super::{
    add_period, basic_convert, compare, convert_checked, format_currency, format_value, localize, localize_in,
    parse_timestamp, server_time_zone, server_time_zone_name, time_zone, PeriodUnit,
};
use crate::context::ExecutionContextFactory;

fn entity_context() -> crate::context::ExecutionContext {
    let context = ExecutionContextFactory::test_context();
    context.factory().set_entity(crate::testing::open());
    context
}

fn message(context: &crate::context::ExecutionContext, original: &str, locale: &str, localized: &str) {
    let facade = context.factory().entity().expect("facade");
    let mut row = facade.make_value("moqui.basic.LocalizedMessage").expect("value");
    row.set("original", Value::string(original));
    row.set("locale", Value::string(locale));
    row.set("localized", Value::string(localized));
    row.create(&facade).expect("create");
}

#[test]
fn localize_walks_the_locale_chain_then_default() {
    let context = entity_context();
    let _entered = context.enter();
    message(&context, "Hello", "default", "Hello (default)");
    message(&context, "Hello", "fr", "Bonjour");
    message(&context, "Hello", "fr_CA", "Allo");
    message(&context, "Thing##a", "default", "Thing A");
    assert_eq!(localize_in("Hello", "fr_CA").unwrap(), "Allo");
    assert_eq!(localize_in("Hello", "fr_FR").unwrap(), "Bonjour");
    assert_eq!(localize_in("Hello", "de_DE").unwrap(), "Hello (default)");
    assert_eq!(localize_in("No Row", "de_DE").unwrap(), "No Row");
    assert_eq!(localize_in("Thing##b", "en_US").unwrap(), "Thing");
    assert_eq!(localize_in("", "en_US").unwrap(), "");
    assert_eq!(localize("Hello").unwrap(), "Hello (default)");
}

/// A label's text may be written over several lines in its screen; a message of its own with the line ends wins.
#[test]
fn a_text_of_several_lines_is_found_with_spaces_for_its_line_ends() {
    let context = entity_context();
    let _entered = context.enter();
    message(&context, "One row for each   order", "es", "Una fila por orden");
    assert_eq!(
        localize_in("One row for each\n  order", "es_MX").unwrap(),
        "Una fila por orden"
    );
    message(&context, "Dear reader\nhello", "es", "Hola");
    message(&context, "Dear reader hello", "es", "Otra");
    assert_eq!(localize_in("Dear reader\nhello", "es").unwrap(), "Hola");
    assert_eq!(localize_in("No\nrow", "es").unwrap(), "No\nrow");
    // a line end inside an expression: the row's expression has the space, and is the same one
    message(
        &context,
        "Stored: ${rows.filter(row =>   row.ok).length}",
        "es",
        "Guardados: ${rows.filter(row =>   row.ok).length}",
    );
    assert_eq!(
        localize_in("Stored: ${rows.filter(row =>\n  row.ok).length}", "es").unwrap(),
        "Guardados: ${rows.filter(row =>   row.ok).length}"
    );
    assert_eq!(
        localize_in("Stored: ${rows.filter(row =>\n  row.ok).length}##count", "es").unwrap(),
        "Guardados: ${rows.filter(row =>   row.ok).length}"
    );
}

#[test]
fn a_message_added_after_a_lookup_shows_on_the_next_one() {
    let context = entity_context();
    let _entered = context.enter();
    let cache = context.factory().cache().get_or_create("l10n.message").expect("cache");
    assert_eq!(localize_in("Late Words", "es").unwrap(), "Late Words");
    assert!(
        cache.get(&"Late Words::es".to_string()).unwrap().is_some(),
        "the miss is cached"
    );
    message(&context, "Late Words", "es", "Palabras tardías");
    assert_eq!(localize_in("Late Words", "es").unwrap(), "Palabras tardías");
}

/// SEC-SCR-06: a translation may reorder or drop the original's `${}` expressions but add none; one that adds an
/// expression is not used, so a translator's text never runs as script where the original is expanded.
#[test]
fn a_translation_that_adds_an_expression_is_not_used() {
    let context = entity_context();
    let _entered = context.enter();
    message(
        &context,
        "Order ${orderId} for ${name}",
        "fr",
        "Pour ${name}, commande ${ orderId }",
    );
    message(
        &context,
        "Hello ${name}",
        "fr",
        "Bonjour ${ec.factory.getTool('MailCapture')}",
    );
    message(&context, "Plain words", "fr", "Mots ${name}");
    message(&context, "Escaped", "fr", "Échappé \\${name}");
    assert_eq!(
        localize_in("Order ${orderId} for ${name}", "fr").unwrap(),
        "Pour ${name}, commande ${ orderId }"
    );
    assert_eq!(localize_in("Hello ${name}", "fr").unwrap(), "Hello ${name}");
    assert_eq!(localize_in("Plain words", "fr").unwrap(), "Plain words");
    assert_eq!(localize_in("Escaped", "fr").unwrap(), "Échappé \\${name}");
    // a message key's text is the template itself (seed data, or a write with DATABASE_ADMIN)
    message(&context, "SpecKeyTemplate", "default", "${a ? a + '-' : ''}${b}");
    assert_eq!(localize_in("SpecKeyTemplate", "fr").unwrap(), "${a ? a + '-' : ''}${b}");
}

#[test]
fn a_text_over_255_characters_is_returned_as_it_is() {
    let context = entity_context();
    let _entered = context.enter();
    message(&context, &"x".repeat(255), "default", "two hundred fifty-five");
    assert_eq!(localize(&"x".repeat(255)).unwrap(), "two hundred fifty-five");
    let long = format!("{}##suffix", "y".repeat(300));
    assert_eq!(localize(&long).unwrap(), long, "unchanged, the ## suffix too");
    assert_eq!(localize_in(&"é".repeat(256), "fr").unwrap(), "é".repeat(256));
}

#[test]
fn epoch_millis_text_is_a_time_stamp_of_this_century() {
    assert_eq!(super::epoch_millis_text("1709647629000"), Some(1_709_647_629_000));
    assert_eq!(super::epoch_millis_text(" 1000000000000 "), Some(1_000_000_000_000));
    for text in [
        "",
        "100050",
        "999999999999",
        "4102444800000",
        "17096476290001",
        "-1709647629000",
        "1709647629000.5",
        "CT-REQ",
    ] {
        assert_eq!(super::epoch_millis_text(text), None, "{text}");
    }
}

#[test]
fn a_date_pattern_is_told_from_a_number_pattern() {
    for pattern in [
        "h:mm a",
        "HH:mm",
        "EEE",
        "mm:ss",
        "yyyy-MM-dd",
        "a",
        "w",
        "z",
        "d MMM 'at' h",
        "Y-ww",
    ] {
        assert!(super::is_date_pattern(pattern), "{pattern}");
    }
    for pattern in [
        "#,##0.00",
        "0",
        "0.###E0",
        "#,##0 'units'",
        "00000",
        "",
        "'hello'",
        "0.0%",
    ] {
        assert!(!super::is_date_pattern(pattern), "{pattern}");
    }
}

#[test]
fn format_covers_numbers_dates_and_currency() {
    let context = entity_context();
    let _entered = context.enter();
    // With no session zone the server's is used, as Java's JVM default, so the test names one.
    crate::user::session::set_time_zone(Some("UTC"));
    let amount = Value::Decimal("1234.125".parse().unwrap());
    assert_eq!(format_value(&amount, None).unwrap(), "1,234.125");
    assert_eq!(format_value(&amount, Some("#,##0.00")).unwrap(), "1,234.12");
    assert_eq!(format_value(&Value::Null, None).unwrap(), "");
    assert_eq!(format_value(&Value::string("as is"), Some("0")).unwrap(), "as is");
    let stamp = Value::Timestamp("2024-03-05T14:07:09Z".parse().unwrap());
    assert_eq!(format_value(&stamp, None).unwrap(), "2024-03-05 14:07");
    assert_eq!(format_currency(&amount, Some("USD"), None, false).unwrap(), "$1,234.12");
    assert_eq!(format_currency(&amount, Some("USD"), None, true).unwrap(), "1,234.12");
    assert_eq!(
        format_currency(&Value::string(""), Some("USD"), None, false).unwrap(),
        ""
    );
    assert_eq!(
        format_currency(&Value::I32(1234), Some("JPY"), None, false).unwrap(),
        "\u{a5}1,234"
    );
}

#[test]
fn a_chinese_session_prints_month_numbers_and_weeks_from_monday() {
    let context = entity_context();
    let _entered = context.enter();
    crate::user::session::set_time_zone(Some("UTC"));
    let march = Value::Timestamp("2024-03-05T14:07:09Z".parse().unwrap());
    let sunday = Value::Timestamp("2023-12-31T12:00:00Z".parse().unwrap());
    assert_eq!(format_value(&march, Some("EEE, d MMM")).unwrap(), "Tue, 5 Mar");
    assert_eq!(format_value(&sunday, Some("Y-ww")).unwrap(), "2024-01");
    crate::user::session::set_locale(Some("zh_CN"));
    assert_eq!(format_value(&march, Some("EEE, d MMM")).unwrap(), "周二, 5 3月");
    assert_eq!(format_value(&sunday, Some("Y-ww")).unwrap(), "2023-53");
    crate::user::session::set_locale(None);
    assert_eq!(
        super::format_value_in(&march, Some("EEEE, MMMM d"), Some("zh-CN")).unwrap(),
        "周二, 3月 5"
    );
    assert_eq!(format_value(&march, Some("EEE, d MMM")).unwrap(), "Tue, 5 Mar");
}

#[test]
fn a_spanish_session_reads_back_the_dates_it_writes() {
    let context = entity_context();
    let _entered = context.enter();
    crate::user::session::set_time_zone(Some("UTC"));
    crate::user::session::set_locale(Some("es_MX"));
    let pattern = Some("EEE, MMM d, yyyy h:mm a");
    let march = Value::Timestamp("2024-03-06T14:07:00Z".parse().unwrap());
    let text = format_value(&march, pattern).unwrap();
    assert_eq!(text, "mié, mar 6, 2024 2:07 p.\u{a0}m.");
    for text in [text.as_str(), "Wed, Mar 6, 2024 2:07 PM"] {
        assert_eq!(
            super::parse_timestamp_format(text, pattern),
            Some(march.clone()),
            "{text}"
        );
    }
    let day = Value::Date(jiff::civil::date(2024, 8, 3));
    let text = format_value(&day, Some("EEEE d MMMM yyyy")).unwrap();
    assert_eq!(text, "sábado 3 agosto 2024");
    assert_eq!(super::parse_date_format(&text, Some("EEEE d MMMM yyyy")), Some(day));
    let time = Value::Time(jiff::civil::time(21, 30, 0, 0));
    let text = format_value(&time, Some("h:mm a")).unwrap();
    assert_eq!(text, "9:30 p.\u{a0}m.");
    // with no pattern too: a form may not name the one it showed
    assert_eq!(super::parse_time_format(&text, None), Some(time));
}

#[test]
fn parse_by_pattern_number_by_locale_and_round_by_the_currency() {
    use std::str::FromStr;
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    crate::user::session::set_time_zone(Some("America/New_York"));
    // The pattern's offset wins; without one the session zone.
    let with_offset = super::parse_timestamp_format("2024-03-05T10:20:30.000-0800", Some("yyyy-MM-dd'T'HH:mm:ss.SSSZ"));
    let Some(Value::Timestamp(stamp)) = with_offset else {
        panic!("{with_offset:?}")
    };
    assert_eq!(stamp.to_string(), "2024-03-05T18:20:30Z");
    let local = super::parse_timestamp_format("20240305 0930", Some("yyyyMMdd HHmm"));
    let Some(Value::Timestamp(stamp)) = local else {
        panic!("{local:?}")
    };
    assert_eq!(stamp.to_string(), "2024-03-05T14:30:00Z");
    assert!(matches!(
        super::parse_date_format("03/05/2024", None),
        Some(Value::Date(_))
    ));

    crate::user::session::set_locale(Some("de_DE"));
    assert_eq!(
        super::parse_number("1.234,5"),
        Some(Value::Decimal(moqui_lib::format::Decimal::from_str("1234.5").unwrap()))
    );
    crate::user::session::set_locale(None);
    let amount = Value::Decimal(moqui_lib::format::Decimal::from_str("1.23456").unwrap());
    assert_eq!(
        moqui_lib::object::to_plain_string(&super::round_currency(&amount, "BHD", false).unwrap()),
        "1.235"
    );
    assert_eq!(
        moqui_lib::object::to_plain_string(&super::round_currency(&amount, "USD", false).unwrap()),
        "1.23"
    );
    let half = Value::Decimal(moqui_lib::format::Decimal::from_str("2.125").unwrap());
    assert_eq!(
        moqui_lib::object::to_plain_string(&super::round_currency(&half, "USD", false).unwrap()),
        "2.13"
    );
    crate::user::session::set_time_zone(None);
}

#[test]
fn the_request_locale_is_the_fallback_when_the_session_has_none() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let _web = crate::web::install(Default::default());
    crate::web::set_request_locale(Some("fr-CA,fr;q=0.8,en;q=0.5"));
    assert_eq!(super::locale(), "fr_CA");
    crate::user::session::set_locale(Some("de"));
    assert_eq!(super::locale(), "de");
    crate::user::session::set_locale(None);
}

/// Account locale, else the request's `Accept-Language`, else the server locale `instance@default-locale` named at
/// start, else `en_US`. The server locale is held on this thread.
#[test]
fn the_server_locale_is_the_fallback_when_the_session_and_the_request_have_none() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let _web = crate::web::install(Default::default());
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            crate::user::session::set_locale(None);
            crate::web::set_request_locale(None);
        }
    }
    let _clear = Clear;
    crate::user::session::set_locale(None);
    crate::web::set_request_locale(None);

    // `en_US` is the shipped default, so storing it does not change what another test reads. An empty name leaves it.
    {
        struct Restore(Option<String>);
        impl Drop for Restore {
            fn drop(&mut self) {
                *moqui_lib::sync::write(&super::SERVER_LOCALE) = self.0.take();
            }
        }
        let _restore = Restore(moqui_lib::sync::read(&super::SERVER_LOCALE).clone());
        super::init_server_locale("en-US");
        assert_eq!(super::server_locale(), "en_US");
        super::init_server_locale("");
        assert_eq!(moqui_lib::sync::read(&super::SERVER_LOCALE).as_deref(), Some("en_US"));
    }

    super::with_server_locale("", || assert_eq!(super::locale(), "en_US"));
    super::with_server_locale("zh-CN", || assert_eq!(super::locale(), "zh_CN"));
    super::with_server_locale("zh", || {
        assert_eq!(super::locale(), "zh");
        crate::web::set_request_locale(Some("fr-CA,fr;q=0.8,en;q=0.5"));
        assert_eq!(super::locale(), "fr_CA");
        crate::user::session::set_locale(Some("de"));
        assert_eq!(super::locale(), "de");
        crate::web::set_request_locale(None);
        assert_eq!(super::locale(), "de");
    });
    crate::user::session::set_locale(None);
    assert_eq!(super::locale(), "en_US");
}

/// Timestamp text without an offset is read in the session time zone, Java's `ec.user.getTimeZone()`: the user's, else
/// the server's, which a test with no start has as UTC (MoquiDefaultConf's `instance@default-time-zone`). A zone the session
/// names that is not known is the server's too. Offsets, millis and dates are the same in any zone.
#[test]
fn timestamp_text_converts_in_the_session_zone_else_the_servers() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let stamp = |text: &str| Value::Timestamp(text.parse::<jiff::Timestamp>().unwrap());
    let text = Value::string("2016-11-01 08:30");
    assert_eq!(time_zone(), server_time_zone());
    assert_eq!(server_time_zone(), TimeZone::UTC);
    assert_eq!(server_time_zone_name(), "UTC");
    assert_eq!(basic_convert(&text, "Timestamp").value, stamp("2016-11-01T08:30:00Z"));
    crate::user::session::set_time_zone(Some("America/Chicago"));
    assert_eq!(basic_convert(&text, "Timestamp").value, stamp("2016-11-01T13:30:00Z"));
    assert_eq!(convert_checked(&text, "Timestamp"), Some(stamp("2016-11-01T13:30:00Z")));
    assert!(compare(&text, "equals", &stamp("2016-11-01T13:30:00Z"), "Timestamp").unwrap());
    assert_eq!(parse_timestamp("2016-11-01"), Some(stamp("2016-11-01T05:00:00Z")));
    assert_eq!(
        basic_convert(&Value::string("2016-11-01T08:30:00Z"), "Timestamp").value,
        stamp("2016-11-01T08:30:00Z")
    );
    assert_eq!(
        basic_convert(&Value::string("2016-11-01"), "Date").value,
        Value::Date(jiff::civil::date(2016, 11, 1))
    );
    crate::user::session::set_time_zone(Some("US/Central"));
    assert_eq!(time_zone().iana_name(), Some("America/Chicago"));
    assert_eq!(basic_convert(&text, "Timestamp").value, stamp("2016-11-01T13:30:00Z"));
    crate::user::session::set_time_zone(Some("Not/AZone"));
    assert_eq!(time_zone(), server_time_zone());
    crate::user::session::set_time_zone(None);
}

fn dollar_placeholders(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            break;
        };
        found.push(&rest[start..start + 2 + end + 1]);
        rest = &after[end + 1..];
    }
    found
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !ch.is_alphabetic()).any(|part| part == word)
}

/// The Spanish pack is data the loader can read: one row per original and locale, placeholders intact,
/// and the neutral catalog stays free of the Spain-only words.
/// The originals in the `unchanged-*.txt` files of a catalog directory: messages kept as the original in that
/// language (the same word, or text with nothing to translate), so the catalog has no row for them.
fn unchanged_originals(root: &std::path::Path) -> std::collections::BTreeSet<String> {
    let mut unchanged = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(root).expect("data directory") {
        let path = entry.expect("entry").path();
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
        if !(name.starts_with("unchanged-") && name.ends_with(".txt")) {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            assert!(unchanged.insert(line.to_string()), "duplicate unchanged {line}");
        }
    }
    unchanged
}

/// The catalog tests read the mr-l10n add-on component (addons.xml), which a checkout may not have: without it they
/// pass with a note instead of failing.
fn l10n_component_present(dir: &std::path::Path) -> bool {
    if dir.is_dir() {
        return true;
    }
    eprintln!(
        "skipped: {} is not here (the mr-l10n component is not in this runtime)",
        dir.display()
    );
    false
}

#[test]
fn spanish_catalog_files_match_the_message_keys() {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use moqui_lib::node::MNode;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/addon/mr-l10n/data/es");
    if !l10n_component_present(&root) {
        return;
    }
    let mut seen: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut files = 0u32;
    let locked = [
        "Add",
        "Create",
        "Delete",
        "Description",
        "Find",
        "Name",
        "Status",
        "Type",
        "Update",
    ];
    for entry in std::fs::read_dir(&root).expect("l10n data directory") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("xml") {
            continue;
        }
        files += 1;
        let node = MNode::parse_file(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        assert!(node.has_name("entity-facade-xml"), "{}", path.display());
        assert_eq!(node.attribute("type").as_deref(), Some("es"), "{}", path.display());
        for child in node.children() {
            assert!(
                child.has_name("moqui.basic.LocalizedMessage"),
                "{} {}",
                path.display(),
                child.name()
            );
            let original = child.attribute("original").expect("original");
            let locale = child.attribute("locale").expect("locale");
            let localized = child.attribute("localized").expect("localized");
            assert!(matches!(locale.as_str(), "es" | "es_ES" | "es_MX"), "{locale}");
            assert!(original.chars().count() <= 255, "{original}");
            assert!(
                localized.chars().count() <= 255 && !localized.trim().is_empty(),
                "{original}"
            );
            // UserAuthcOtpMessage is a key. Its Spanish value is the template, which introduces ${code}.
            // A mantle name or message key is the same shape: the original has no ${}, and the Spanish
            // value is the template. A label whose original already has placeholders keeps them in order.
            let original_placeholders = dollar_placeholders(&original);
            if original == "UserAuthcOtpMessage" {
                assert!(localized.contains("${code}"), "{localized}");
            } else if !original_placeholders.is_empty() {
                assert_same_placeholders(&original, &localized);
            }
            if let Some(code) = reason_code(&original) {
                assert!(
                    localized.starts_with(code),
                    "{original} -> {localized} loses its reason code"
                );
            }
            let key = (original.clone(), locale.clone());
            assert!(
                seen.insert(key, localized.clone()).is_none(),
                "duplicate {original} {locale}"
            );
            if locale == "es" {
                // A missing row returns the original, so a copy of it is not stored.
                assert_ne!(localized, original, "identity row {original}");
                assert!(!locked.contains(&original.as_str()), "{original}");
                // a phone is a teléfono, and a moving average is a promedio móvil
                let words = localized.replace("promedio móvil", "");
                for word in ["ordenador", "fichero", "ficheros", "vosotros", "móvil"] {
                    assert!(!has_word(&words, word), "{original} -> {localized}");
                }
            }
        }
    }
    assert!(files >= 47, "catalog files {files}");
    for original in unchanged_originals(&root) {
        assert!(
            !seen.contains_key(&(original.clone(), "es".to_string())),
            "unchanged key was translated: {original}"
        );
    }
    let es = |original: &str| seen.get(&(original.to_string(), "es".to_string())).cloned();
    assert_eq!(es("Save").as_deref(), Some("Guardar"));
    assert_eq!(es("Invoice").as_deref(), Some("Factura"));
    assert_eq!(es("Order").as_deref(), Some("Orden"));
    assert_eq!(es("Shipment").as_deref(), Some("Envío"));
    assert_eq!(es("Germany").as_deref(), Some("Alemania"));
    assert_eq!(es("United States").as_deref(), Some("Estados Unidos"));
    assert_eq!(es("Active").as_deref(), Some("Activo"));
    assert_eq!(es("File").as_deref(), Some("Archivo"));
    assert_eq!(es("Settings").as_deref(), Some("Configuración"));
    assert_eq!(es("Mobile").as_deref(), Some("Celular"));
    assert_eq!(
        es("Value entered ({0}) could not be converted to a {1}{2,choice,0#|1# using format [}{3}{2,choice,0#|1#]}")
            .as_deref(),
        Some(
            "El valor introducido ({0}) no se pudo convertir a {1}{2,choice,0#|1# con el formato [}{3}{2,choice,0#|1#]}"
        )
    );
    assert_eq!(
        seen.get(&("File".to_string(), "es_ES".to_string())).map(String::as_str),
        Some("Fichero")
    );
    assert_eq!(
        seen.get(&("Settings".to_string(), "es_ES".to_string()))
            .map(String::as_str),
        Some("Ajustes")
    );
    assert_eq!(
        seen.get(&("Mobile".to_string(), "es_ES".to_string()))
            .map(String::as_str),
        Some("Móvil")
    );
    // es_MX falls back to es, so a copy of the es text is not stored.
    assert!(!seen.contains_key(&("File".to_string(), "es_MX".to_string())));
    for ((original, locale), localized) in &seen {
        if locale == "es_MX" {
            assert_ne!(
                seen.get(&(original.clone(), "es".to_string())).map(String::as_str),
                Some(localized.as_str()),
                "{original}"
            );
        }
    }
}

/// `${...}` with quoted text removed, so a translated literal still matches the expression.
fn mask_quotes(expr: &str) -> String {
    let mut out = String::new();
    let mut chars = expr.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' || ch == '"' {
            out.push(ch);
            while let Some(inner) = chars.next() {
                if inner == '\\' {
                    chars.next();
                    continue;
                }
                if inner == ch {
                    break;
                }
            }
            out.push(ch);
        } else {
            out.push(ch);
        }
    }
    out
}

fn quoted_literals(expr: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = expr;
    while let Some(start) = rest.find(['\'', '"']) {
        let quote = rest[start..].chars().next().unwrap();
        let after = &rest[start + quote.len_utf8()..];
        let Some(end) = after.find(quote) else {
            break;
        };
        found.push(&after[..end]);
        rest = &after[end + quote.len_utf8()..];
    }
    found
}

/// Format patterns and other non-words stay byte for byte. A sentence inside quotes may change.
fn frozen_literal(literal: &str) -> bool {
    let text = literal.trim();
    if text.is_empty() {
        return true;
    }
    let format_marks = text.contains('#') || text.contains("yyyy") || text.contains("MMM");
    format_marks && !text.chars().any(|ch| ch.is_ascii_alphabetic() && ch != 'E')
        || text.contains("yyyy")
        || text.contains("MMM")
}

/// Whether an expression only puts the ending of an English plural (`count === 1 ? '' : 's'`), which a language without
/// one leaves out.
fn is_plural_ending(expression: &str) -> bool {
    let tight: String = expression.chars().filter(|ch| !ch.is_whitespace()).collect();
    ["?'':'s'", "?'':'es'", "?'s':''", "?'es':''"]
        .iter()
        .any(|ending| tight.contains(ending))
}

/// A translation has the placeholders of its original, each as often, in the order its language puts them, but for the
/// ending of an English plural. Only the words quoted in one may be translated, and not a format.
fn assert_same_placeholders(original: &str, localized: &str) {
    let masked = |text: &str| {
        let mut found: Vec<String> = dollar_placeholders(text)
            .into_iter()
            .filter(|part| !is_plural_ending(part))
            .map(mask_quotes)
            .collect();
        found.sort();
        found
    };
    assert_eq!(masked(original), masked(localized), "{original}");
    let kept = dollar_placeholders(localized);
    for literal in dollar_placeholders(original).into_iter().flat_map(quoted_literals) {
        if frozen_literal(literal) {
            assert!(
                kept.iter().any(|part| part.contains(literal)),
                "{original} lost {literal}"
            );
        }
    }
}

/// The reason code a message starts with (`RECORD_UNAVAILABLE: `), which code reads back with `/^([A-Z][A-Z0-9_]+):/`, so a
/// translation keeps it as written, with the ASCII colon and space. A prose word (`NOTE: `, `HR: `) has no `_` and is not one.
fn reason_code(text: &str) -> Option<&str> {
    let end = text.find(": ")?;
    let code = &text[..end];
    let shaped = code.contains('_')
        && code.starts_with(|c: char| c.is_ascii_uppercase())
        && code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    shaped.then(|| &text[..end + 2])
}

fn brace_marks(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for mark in ["{0}", "{1}", "{2}", "{3}", "{2,choice,0#|1#"] {
        let mut rest = text;
        while let Some(start) = rest.find(mark) {
            found.push(mark);
            rest = &rest[start + mark.len()..];
        }
    }
    found
}

/// Simplified Chinese mirrors the Spanish keys (a place name spelled the same in Spanish is a key by its line in
/// `data/es/unchanged-places.txt`): locale `zh` only, placeholders intact, and the mainland wording from the mr-l10n
/// README.
#[test]
fn chinese_catalog_files_match_the_message_keys() {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    use moqui_lib::node::MNode;

    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/addon/mr-l10n/data");
    if !l10n_component_present(&data) {
        return;
    }
    let es_root = data.join("es");
    let zh_root = data.join("zh");
    let locked = [
        "Add",
        "Create",
        "Delete",
        "Description",
        "Find",
        "Name",
        "Status",
        "Type",
        "Update",
    ];
    let reject = [
        "軟體", "資訊", "預設", "檔案", "設定", "網路", "視窗", "螢幕", "滑鼠", "資料", "嘅", "喺", "唔", "佢", "咗",
        "啲", "帐户", "定单", "装运",
    ];

    let mut es_originals: BTreeSet<String> = BTreeSet::new();
    for entry in std::fs::read_dir(&es_root).expect("es data directory") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("xml") {
            continue;
        }
        let node = MNode::parse_file(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        for child in node.children() {
            if child.attribute("locale").as_deref() == Some("es") {
                es_originals.insert(child.attribute("original").expect("original"));
            }
        }
    }

    // a message the same in Spanish has no es row, and is a key all the same
    es_originals.extend(unchanged_originals(&es_root));
    let unchanged = unchanged_originals(&zh_root);

    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut files = 0u32;
    for entry in std::fs::read_dir(&zh_root).expect("zh data directory") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("xml") {
            continue;
        }
        files += 1;
        let node = MNode::parse_file(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        assert!(node.has_name("entity-facade-xml"), "{}", path.display());
        assert_eq!(node.attribute("type").as_deref(), Some("zh"), "{}", path.display());
        for child in node.children() {
            // one record's own word, where its English word means something else in the rest of the catalog
            if child.has_name("moqui.basic.LocalizedEntityField") {
                let of = |name: &str| child.attribute(name).unwrap_or_default();
                for name in ["entityName", "fieldName", "pkValue", "localized"] {
                    assert!(!of(name).trim().is_empty(), "{} {name}", path.display());
                }
                assert_eq!(of("locale"), "zh", "{}", of("pkValue"));
                continue;
            }
            assert!(
                child.has_name("moqui.basic.LocalizedMessage"),
                "{} {}",
                path.display(),
                child.name()
            );
            let original = child.attribute("original").expect("original");
            let locale = child.attribute("locale").expect("locale");
            let localized = child.attribute("localized").expect("localized");
            assert_eq!(locale, "zh", "{original}");
            assert!(original.chars().count() <= 255, "{original}");
            assert!(
                localized.chars().count() <= 255 && !localized.trim().is_empty(),
                "{original}"
            );
            assert_ne!(localized, original, "identity row {original}");
            assert!(!locked.contains(&original.as_str()), "{original}");
            assert!(
                !unchanged.contains(&original),
                "translated and listed unchanged: {original}"
            );
            let original_placeholders = dollar_placeholders(&original);
            if original == "UserAuthcOtpMessage" {
                assert!(localized.contains("${code}"), "{localized}");
            } else if !original_placeholders.is_empty() {
                assert_same_placeholders(&original, &localized);
            }
            assert_eq!(brace_marks(&original), brace_marks(&localized), "{original}");
            if let Some(code) = reason_code(&original) {
                assert!(
                    localized.starts_with(code),
                    "{original} -> {localized} loses its reason code"
                );
            }
            let without_equation = localized.replace("方程式", "");
            assert!(!without_equation.contains("程式"), "{original} -> {localized}");
            for word in reject {
                assert!(!localized.contains(word), "{original} -> {localized}");
            }
            assert!(
                seen.insert(original.clone(), localized).is_none(),
                "duplicate {original}"
            );
        }
    }
    assert_eq!(files, 153, "catalog files {files}");

    for original in &es_originals {
        if !seen.contains_key(original) {
            assert!(unchanged.contains(original), "missing {original}");
        }
    }
    for original in seen.keys() {
        // a part of a sentence with a space outside it, the same in Spanish: the list of those holds it without the space
        let listed = es_originals.contains(original) || es_originals.contains(original.trim());
        assert!(listed, "extra {original}");
    }
    for original in &unchanged {
        assert!(
            es_originals.contains(original),
            "unchanged key is not in es: {original}"
        );
        assert!(!seen.contains_key(original), "unchanged key was translated: {original}");
    }

    let zh = |original: &str| seen.get(original).map(String::as_str);
    assert_eq!(zh("Save"), Some("保存"));
    assert_eq!(zh("Cancel"), Some("取消"));
    assert_eq!(zh("Settings"), Some("设置"));
    assert_eq!(zh("File"), Some("文件"));
    assert_eq!(zh("Invoice"), Some("发票"));
    assert_eq!(zh("Order"), Some("订单"));
    assert_eq!(zh("Shipment"), Some("发货单"));
    assert_eq!(zh("Party"), Some("参与方"));
    assert_eq!(zh("Active"), Some("有效"));
    assert_eq!(zh("Password"), Some("密码"));
    assert_eq!(zh("Email"), Some("电子邮件"));
    assert_eq!(zh("Germany"), Some("德国"));
    assert_eq!(zh("United States"), Some("美国"));
    assert_eq!(zh("China"), Some("中国"));
    assert_eq!(zh("Hong Kong"), Some("中国香港"));
    assert_eq!(zh("Macao"), Some("澳门特别行政区"));
    assert_eq!(zh("HongKong"), Some("香港特别行政区"));
    assert_eq!(zh("Anhui"), Some("安徽省"));
    assert_eq!(zh("Georgia"), None);
    assert_eq!(zh("Mobile"), Some("手机"));
    let choice =
        "Value entered ({0}) could not be converted to a {1}{2,choice,0#|1# using format [}{3}{2,choice,0#|1#]}";
    let choice_zh = zh(choice).unwrap_or_else(|| panic!("missing choice message"));
    assert_ne!(choice_zh, choice);
    assert!(choice_zh.contains("{0}") && choice_zh.contains("{1}") && choice_zh.contains("{3}"));
    assert_eq!(choice_zh.matches("{2,choice,0#|1#").count(), 2);
}

/// As Java's template, a `<set value>` (a GString there) is not localized, in a body of only sets (the native plan)
/// or in a larger one, while a message is (plans/archive/Profiling3.md W14, D1).
#[test]
fn a_set_value_is_not_localized_and_a_message_is() {
    let context = entity_context();
    let _entered = context.enter();
    message(&context, "Open", "default", "Opened (localized)");
    crate::script::run_actions(r#"<actions><set field="plain" value="Open"/></actions>"#).unwrap();
    crate::script::run_actions(
        r#"<actions>
            <set field="inBody" value="Open"/>
            <set field="expanded" value="${inBody} now"/>
            <message>Open</message>
        </actions>"#,
    )
    .unwrap();
    for check in ["plain === 'Open'", "inBody === 'Open'", "expanded === 'Open now'"] {
        assert!(crate::script::eval_condition(check).unwrap(), "{check}");
    }
    let messages: Vec<String> = context.message().messages().to_vec();
    assert!(messages.iter().any(|text| text == "Opened (localized)"), "{messages:?}");
    crate::script::clear_context_stack();
}

/// The words an expression of a localized text shows have rows of their own; what is compared stays, and a
/// translation that looks like a template is only text. A text that is not localized keeps its words.
#[test]
fn the_words_an_expression_shows_are_localized_on_their_own() {
    let context = entity_context();
    let _entered = context.enter();
    message(
        &context,
        "Order ${orderId}: ${open ? 'Open' : 'Closed'}",
        "default",
        "Pedido ${orderId}: ${open ? 'Open' : 'Closed'}",
    );
    message(&context, "Open", "default", "Abierto");
    message(&context, "Closed", "default", "Cerrado ${orderId}");
    crate::script::run_actions(
        r#"<actions><set field="orderId" value="1001"/><set field="open" from="true"/><set field="state" value="Open"/></actions>"#,
    )
    .unwrap();
    let text = "Order ${orderId}: ${open ? 'Open' : 'Closed'}";
    assert_eq!(crate::script::expand_localized(text).unwrap(), "Pedido 1001: Abierto");
    assert_eq!(crate::script::expand(text).unwrap(), "Order 1001: Open");
    let path = "List?state=${open ? 'Open' : 'Closed'}";
    assert_eq!(crate::script::expand_localized_url(path).unwrap(), "List?state=Open");
    for check in [
        "ec.resource.expand(\"${state === 'Open' ? 'Open' : 'Closed'}\", '') === 'Abierto'",
        "ec.resource.expand(\"${state === 'Open' ? 'Closed' : ''}\", '') === 'Cerrado ${orderId}'",
        "ec.resource.expandNoL10n(\"${open ? 'Open' : 'Closed'}\", '') === 'Open'",
    ] {
        assert!(crate::script::eval_condition(check).unwrap(), "{check}");
    }
    assert_eq!(
        crate::screen::sri::context_value("", "Open").unwrap(),
        Value::string("Open"),
        "a link's parameter is data"
    );
    crate::script::clear_context_stack();
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-1.3.10 (docs/security/proofs/V1-Encoding-and-Sanitization.md),
/// in-process: a format string from untrusted text resolves to nothing but its own text. `ec.l10n.format`
/// ([`format_value`], and the script call over it) gives a string value back as it is, whatever printf, ICU,
/// MessageFormat or expression directives it holds and whatever pattern comes with it. A number or date pattern is only
/// that: the directives in a number pattern are literal text around the one number given (a `%` scales it by 100 and a
/// `.` is the decimal point, as in Java's DecimalFormat), never another argument or an expanded expression, so the
/// signed-in user's name in the context never shows; and a letter a date pattern does not have is refused. Rust format strings are literals checked
/// at compile time and the script engine has no printf, so this covers the formatting the framework does with a
/// pattern from data. Localized message templates are `a_translation_that_adds_an_expression_is_not_used`.
#[test]
fn a_format_string_from_untrusted_text_resolves_to_nothing_but_its_text() {
    let context = entity_context();
    let _entered = context.enter();
    crate::user::session::set_time_zone(Some("UTC"));
    crate::user::session::set_user("FMT_PROOF", "format.proof.user");
    let hostile = "%s %n %x %08d %1$s %p {0} {0,number} ${ec.user.username} ${1+1} #{x}";
    for pattern in [None, Some(""), Some("#,##0.00"), Some("yyyy-MM-dd"), Some(hostile)] {
        assert_eq!(
            format_value(&Value::string(hostile), pattern).unwrap(),
            hostile,
            "{pattern:?}"
        );
    }
    let amount = Value::Decimal("1234.5".parse().unwrap());
    assert_eq!(
        format_value(&amount, Some("%s %n {x} ${username} #,##0.00")).unwrap(),
        "%s %n {x} ${username} 123,450.00"
    );
    assert_eq!(format_value(&amount, Some("#,##0.00")).unwrap(), "1,234.50");
    // an expression's dots are a number pattern's decimal points: still only the pattern's characters and the digits
    let pattern = "${ec.user.username} %s #,##0.00";
    let formatted = format_value(&amount, Some(pattern)).unwrap();
    assert!(
        formatted.chars().all(|ch| pattern.contains(ch) || ch.is_ascii_digit()),
        "{formatted}"
    );
    assert!(!formatted.contains("format.proof.user"), "{formatted}");
    let stamp = Value::Timestamp("2024-03-05T14:07:09Z".parse().unwrap());
    assert_eq!(
        format_value(&stamp, Some("yyyy-MM-dd '%s ${ec.user.username}'")).unwrap(),
        "2024-03-05 %s ${ec.user.username}"
    );
    for pattern in ["%n", "{0,number}", "yyyy ${ec.user.username}"] {
        let err = format_value(&stamp, Some(pattern)).unwrap_err();
        assert!(err.message().contains("is not supported"), "{pattern}: {err}");
    }
    // the same through the call a script makes
    let script = |expression: &str| moqui_lib::object::to_plain_string(&crate::script::eval_value(expression).unwrap());
    assert_eq!(
        script("ec.l10n.format('%s %n ${ec.user.username} {0}', '#,##0')"),
        "%s %n ${ec.user.username} {0}"
    );
    assert_eq!(
        script("ec.l10n.format(1234.5, '%n {x} ${username} #,##0.00')"),
        "%n {x} ${username} 123,450.00"
    );
    assert_eq!(
        script("ec.user.username"),
        "format.proof.user",
        "the user the checks above never show"
    );
    crate::script::clear_context_stack();
}

#[test]
fn a_held_time_zone_answers_for_its_body_only() {
    let before = super::time_zone().iana_name().map(str::to_string);
    let held = super::with_time_zone("Asia/Tokyo", || super::time_zone().iana_name().map(str::to_string));
    assert_eq!(held.as_deref(), Some("Asia/Tokyo"));
    assert_eq!(super::time_zone().iana_name().map(str::to_string), before);
    // an unknown zone holds nothing
    let unknown = super::with_time_zone("Not/AZone", || super::time_zone().iana_name().map(str::to_string));
    assert_eq!(unknown, before);
}

// ===== add_period: exact units below a day, the calendar from a day up =====

fn chicago() -> TimeZone {
    TimeZone::get("America/Chicago").expect("zone")
}
fn stamp_at(text: &str, zone: &TimeZone) -> jiff::Timestamp {
    let civil: jiff::civil::DateTime = text.parse().expect("civil");
    civil.to_zoned_datetime(zone.clone()).expect("zoned").timestamp()
}
fn moved(stamp: jiff::Timestamp, amount: f64, unit: &str, zone: &TimeZone) -> jiff::Timestamp {
    let unit = PeriodUnit::parse(unit).expect("unit");
    match add_period(&Value::Timestamp(stamp), amount, unit, Some(zone)).expect("moved") {
        Value::Timestamp(stamp) => stamp,
        other => panic!("not a timestamp: {other:?}"),
    }
}
fn wall(stamp: jiff::Timestamp, zone: &TimeZone) -> String {
    stamp.to_zoned_datetime(zone.clone()).datetime().to_string()
}

#[test]
fn a_day_keeps_the_wall_time_across_both_dst_changes() {
    let zone = chicago();
    // March 7, 2026 09:00 CST; the clocks go forward on March 8
    let spring = stamp_at("2026-03-07T09:00", &zone);
    let next = moved(spring, 1.0, "TF_day", &zone);
    assert_eq!(wall(next, &zone), "2026-03-08T09:00:00");
    assert_eq!(next.as_millisecond() - spring.as_millisecond(), 23 * 3_600_000);
    // October 31, 2026 09:00 CDT; the clocks go back on November 1
    let fall = stamp_at("2026-10-31T09:00", &zone);
    let next = moved(fall, 1.0, "day", &zone);
    assert_eq!(wall(next, &zone), "2026-11-01T09:00:00");
    assert_eq!(next.as_millisecond() - fall.as_millisecond(), 25 * 3_600_000);
    // a week back across the change keeps 09:00 too
    assert_eq!(wall(moved(next, -1.0, "TF_wk", &zone), &zone), "2026-10-25T09:00:00");
}

#[test]
fn exact_units_are_fixed_lengths_across_a_dst_change() {
    let zone = chicago();
    let before = stamp_at("2026-03-08T01:30", &zone);
    let later = moved(before, 2.0, "TF_hr", &zone);
    assert_eq!(later.as_millisecond() - before.as_millisecond(), 2 * 3_600_000);
    // 01:30 CST and two hours is 04:30 CDT: the hour from 02:00 does not exist
    assert_eq!(wall(later, &zone), "2026-03-08T04:30:00");
    assert_eq!(
        moved(before, 90.0, "TF_min", &zone).as_millisecond() - before.as_millisecond(),
        5_400_000
    );
}

#[test]
fn months_and_years_keep_the_day_or_take_the_last_of_a_shorter_month() {
    let zone = chicago();
    let end_of_january = stamp_at("2026-01-31T10:00", &zone);
    assert_eq!(
        wall(moved(end_of_january, 1.0, "TF_mon", &zone), &zone),
        "2026-02-28T10:00:00"
    );
    assert_eq!(
        wall(moved(end_of_january, 3.0, "month", &zone), &zone),
        "2026-04-30T10:00:00"
    );
    let leap_day = stamp_at("2028-02-29T10:00", &zone);
    assert_eq!(wall(moved(leap_day, 1.0, "TF_yr", &zone), &zone), "2029-02-28T10:00:00");
    // across the March change a month still keeps 10:00
    let february = stamp_at("2026-02-15T10:00", &zone);
    assert_eq!(
        wall(moved(february, 1.0, "TF_mon", &zone), &zone),
        "2026-03-15T10:00:00"
    );
}

#[test]
fn a_fraction_of_a_day_is_exact_after_its_whole_days() {
    let zone = chicago();
    let start = stamp_at("2026-03-07T09:00", &zone);
    // two calendar days to March 9 09:00 CDT, then twelve hours
    assert_eq!(wall(moved(start, 2.5, "TF_day", &zone), &zone), "2026-03-09T21:00:00");
    assert_eq!(wall(moved(start, -0.5, "TF_day", &zone), &zone), "2026-03-06T21:00:00");
}

#[test]
fn a_date_moves_as_a_date_with_no_zone() {
    let unit = |name: &str| PeriodUnit::parse(name).expect("unit");
    let text = |value: Value| match value {
        Value::String(text) => text,
        other => panic!("not text: {other:?}"),
    };
    assert_eq!(
        text(add_period(&Value::string("2026-12-13"), 12.0, unit("TF_day"), None).expect("date")),
        "2026-12-25"
    );
    assert_eq!(
        text(add_period(&Value::string("2026-01-31"), 1.0, unit("TF_mon"), None).expect("date")),
        "2026-02-28"
    );
    assert_eq!(
        text(add_period(&Value::string("2026-03-02"), -1.0, unit("TF_wk"), None).expect("date")),
        "2026-02-23"
    );
    let date: jiff::civil::Date = "2026-12-31".parse().expect("date");
    match add_period(&Value::Date(date), 1.0, unit("TF_yr"), None).expect("date") {
        Value::Date(date) => assert_eq!(date.to_string(), "2027-12-31"),
        other => panic!("not a date: {other:?}"),
    }
    assert!(matches!(
        add_period(&Value::Null, 1.0, unit("TF_day"), None),
        Ok(Value::Null)
    ));
}

#[test]
fn a_period_refuses_what_it_cannot_count() {
    let zone = chicago();
    let start = Value::Timestamp(stamp_at("2026-01-31T10:00", &zone));
    let month = PeriodUnit::parse("TF_mon").expect("unit");
    assert!(add_period(&start, 1.5, month, Some(&zone)).is_err());
    assert!(add_period(&start, f64::NAN, month, Some(&zone)).is_err());
    assert!(PeriodUnit::parse("TF_fortnight").is_none());
    let hour = PeriodUnit::parse("TF_hr").expect("unit");
    assert!(add_period(&Value::string("2026-01-31"), 2.0, hour, None).is_err());
    assert!(add_period(&Value::string("2026-01-31"), 1.5, PeriodUnit::Day, None).is_err());
    assert!(add_period(&Value::string("not a time"), 1.0, PeriodUnit::Day, Some(&zone)).is_err());
}
