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

use super::{client_config, fingerprint_in, txt, ALPN, TXT_FINGERPRINT, TXT_NAME};

#[test]
fn the_txt_record_carries_the_name_and_the_fingerprint_and_reads_back() {
    let pin = [0xab_u8; 32];
    let properties = txt("Acme ERP", &pin);
    assert_eq!(properties[0], (TXT_NAME.to_string(), "Acme ERP".to_string()));
    assert_eq!(properties[1].0, TXT_FINGERPRINT);
    assert_eq!(properties[1].1, "ab".repeat(32));
    let read = fingerprint_in(properties.iter().map(|(key, value)| (key.as_str(), value.as_str())));
    assert_eq!(read, Some(pin));
    // a key in capitals, and none or a bad value
    assert_eq!(fingerprint_in([("FP", "ab".repeat(32).as_str())]), Some(pin));
    assert_eq!(fingerprint_in([("name", "x")]), None);
    assert_eq!(fingerprint_in([("fp", "not hex")]), None);
}

#[test]
fn a_long_name_is_cut_on_a_character_boundary() {
    let name = "é".repeat(150);
    let properties = txt(&name, &[0; 32]);
    assert!(properties[0].1.len() <= 200);
    assert!(name.starts_with(&properties[0].1));
}

#[test]
fn the_client_settings_offer_the_lan_alpn_then_http_1_1() {
    let config = client_config(&[[1; 32]]).unwrap();
    assert_eq!(config.alpn_protocols, vec![ALPN.to_vec(), b"http/1.1".to_vec()]);
}
