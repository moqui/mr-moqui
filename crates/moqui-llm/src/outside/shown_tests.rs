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
use super::*;

const GONE: &str = SEE_LINK;

/// Amounts, times, dates, ranges and abbreviations of an ordinary answer stay as they are.
#[test]
fn ordinary_words_and_numbers_stay() {
    for text in [
        // opening hours and prices with a point
        "9.00-17.00 Uhr",
        "Open 10.00 - 18.00",
        "Mo-Fr 8.30\u{2013}12.00, 13.00\u{2013}17.30 Uhr",
        "Mo-Fr 09.00-12.00 / 14.00-18.00 Uhr",
        "From 9:00 to 17:00, or 9 a.m.-5 p.m.",
        "Ouvert de 9h00 \u{e0} 12h30 et de 14h00 \u{e0} 18h00.",
        "12.50 - 19.90",
        "Between 1299.00 - 1499.00 EUR",
        "10,250.00 - 12,990.00 dollars",
        "10,000.00 - 12,500.50",
        "1.250,00 - 1.900,00 \u{20ac}",
        "1.250.000,00 - 1.500.000,00 \u{20ac}",
        "1000-1500 Euro",
        "\u{20ac} 10000 \u{2013} 15000",
        "Entre 2500 - 3000 pesos",
        "Zwischen 1.500 - 2.000 Euro",
        "10 000 - 15 000 \u{20ac}",
        "Entre 1\u{202f}500 \u{2013} 2\u{202f}000 euros",
        "MXN 1.500 - 2.500",
        "10.000-15.000 km",
        // hours with a break
        "Mo-Fr 8-12 / 14-18 Uhr",
        "Open 10-12/14-18",
        "Hotline: 8-12 / 14-18 Uhr",
        // grouped by threes
        "1.250.000 Euro",
        "1 250 000 pesos",
        "1\u{202f}250\u{202f}000 \u{20ac}",
        "250.000.000 Euro",
        "1,250,000 or 1'250'000",
        "1.250.000 - 1.500.000 Kunden",
        // dates and years
        "15.03.-30.04.",
        "24.12.26-02.01.27",
        "24/12/26 - 02/01/27",
        "12/24/26 - 01/02/27",
        "Vom 15.03. bis 30.04.2027, also 15.03.-30.04.2027.",
        "From 2026-12-31 10:30 to 2027-01-02",
        "2024-2026 or 2024 \u{2013} 2026",
        "Am 15. 03. 2027 um 10 Uhr",
        "El 15 / 03 / 2027",
        "Until 2027/03/15",
        "24/7, 365 days",
        // lines
        "1. Pay 1250.00\n2. Wait\n3. Send 12 boxes",
        "Size 100\n200 x 150\n2027",
        // abbreviations, ordinals, a forgotten space and files
        "EE.UU. y EE. UU.",
        "p.ej. en el 1.er piso o el 3.er piso, n.os 4 y 5, FF.AA., RR.HH., S.A. de C.V.",
        "z.B., z. B., d.h., ggf., u.a., i.d.R., inkl. MwSt., Dr.med. Weber, Dr. med. Weber",
        "e.g., i.e., approx., etc., a.m. and p.m., Ph.D., U.S. and U.K.",
        "p.ex., c.-\u{e0}-d., env. 30 jours, M. Dupont, S.A.R.L.",
        "Innerhalb von 14 Tagen.danach nicht mehr",
        "See invoice.pdf and invoice-2026.pdf",
        "Version 2.4.10",
        "We sold a lot. 12 345 678 people came",
        "Ask her/him (or us).",
    ] {
        assert_eq!(without_addresses(text), text);
    }
}

/// Addresses and phone numbers go, however they are written.
#[test]
fn addresses_and_phone_numbers_go() {
    for (text, what) in [
        ("Call +1 (555) 010-9999 now", "+1 (555) 010-9999"),
        ("Call 1 555 010-9999 now", "1 555 010-9999"),
        ("Call 1 800 555 0199 now", "1 800 555 0199"),
        ("Call 1.800.555.0199 now", "1.800.555.0199"),
        ("Call 555.010.9999 now", "555.010.9999"),
        ("Call 555-0199 now", "555-0199"),
        ("Call 2024-5550199 now", "2024-5550199"),
        ("Rufen Sie 030 5550199 an", "030 5550199"),
        ("Tel. 0171 234 56 78", "0171 234 56 78"),
        ("Tel. 030/555 01 99-0", "030/555 01 99-0"),
        ("Llame al 612 345 678 hoy", "612 345 678"),
        ("O al 912.345.678 hoy", "912.345.678"),
        ("Llame al 29 123 456 hoy", "29 123 456"),
        ("Appelez le 01 23 45 67 89 demain", "01 23 45 67 89"),
        ("Appelez le 06.12.34.56.78 demain", "06.12.34.56.78"),
        ("+34 612 345 678 euros", "+34 612 345 678"),
        ("Tel. 12 345 678", "12 345 678"),
        ("Write to us. Tel. 29 123 456", "29 123 456"),
        ("T\u{e9}l. 91 234 567", "91 234 567"),
        ("Fon. 1 234 567", "1 234 567"),
        ("Tel.-Nr. 12 345 678", "12 345 678"),
        ("Hotline: 12 345 678", "12 345 678"),
        ("Kontakt: 12.345.678", "12.345.678"),
        ("Contactez-nous au 12 345 678", "12 345 678"),
        ("Cont\u{e1}ctenos al 12 345 678", "12 345 678"),
        ("Our number is 12 345 678", "12 345 678"),
        ("Call 10-12/14-18", "10-12/14-18"),
        ("Call +1 2010 2020 now", "+1 2010 2020"),
        ("Call 0475 12.11.10 now", "0475 12.11.10"),
        ("Go to 192.168.178.20 now", "192.168.178.20"),
        ("See evil-shop.com/refund now", "evil-shop.com/refund"),
        ("See EVIL.COM now", "EVIL.COM"),
        ("See shop.example.co.uk now", "shop.example.co.uk"),
        ("See evil.de now", "evil.de"),
        ("See t.me/evil now", "t.me/evil"),
        ("See evil.whatever/pay now", "evil.whatever/pay"),
        ("See evil-shop.whatever now", "evil-shop.whatever"),
        ("See shop24.whatever now", "shop24.whatever"),
        ("See 163.com now", "163.com"),
        ("See EE.UU.example.com now", "EE.UU.example.com"),
        ("Write to ann.b@evil.whatever now", "ann.b@evil.whatever"),
        ("See http://10.0.0.1/x now", "http://10.0.0.1/x"),
        ("See [here](evil.money) now", "evil.money"),
        ("See //evil.money now", "//evil.money"),
    ] {
        assert_eq!(without_addresses(text), text.replace(what, GONE), "{text}");
    }
}

/// Ids of sources go in each language, and a word that is a link's id as well stays where it is a word.
#[test]
fn ids_go_and_words_stay() {
    let ids = ["a1", "a2", "support", "shop"];
    for (said, shown) in [
        ("Send it back [a1 und a2].", "Send it back."),
        ("Send it back [a1 y a2].", "Send it back."),
        ("Send it back [a1, a2 et support].", "Send it back."),
        ("Send it back (a1).", "Send it back."),
        ("Send it back [Quelle: a1].", "Send it back."),
        ("Env\u{ed}elo.\nEnlaces: a1 y a2", "Env\u{ed}elo."),
        ("Send it.\nUseful links: a1, a2", "Send it."),
        ("Send it.\n**Links:** a1", "Send it."),
        ("Send it.\n**Links**: a1 oder a2", "Send it."),
        ("Send it.\n- a1\n- shop\nThen wait.", "Send it.\nThen wait."),
        ("See [support] for help.", "See [support] for help."),
        ("Ask (support) for help.", "Ask (support) for help."),
        ("Ask one of:\n- support\n- shop", "Ask one of:\n- support\n- shop"),
        ("Kontakt: support", "Kontakt: support"),
        ("Ask support in the shop.", "Ask support in the shop."),
        ("Paper of size a11 [a12]", "Paper of size a11 [a12]"),
        ("One.\n\nTwo.\n", "One.\n\nTwo.\n"),
    ] {
        assert_eq!(without_ids(said, &ids), shown, "{said}");
    }
}
