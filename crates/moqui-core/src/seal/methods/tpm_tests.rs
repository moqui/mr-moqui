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

//! What the header of a `systemd-creds` credential has to state before the seal or the manager link keeps it.

use super::{check_binding, stated_binding, INSTEAD, TPM2_KINDS};

/// The headers of a credential of the kind `id` bound to `mask`, as `systemd-creds` writes them, in base64 lines.
fn credential(id: &[u8; 16], iv: usize, mask: u64) -> Vec<u8> {
    let mut bytes = id.to_vec();
    for size in [32, 1, u32::try_from(iv).unwrap(), 16] {
        bytes.extend(size.to_le_bytes());
    }
    bytes.extend(vec![0xff; iv]);
    bytes.resize(bytes.len().next_multiple_of(8), 0);
    bytes.extend(mask.to_le_bytes());
    // the PCR bank (SHA-256), the primary key's algorithm (ECC), the sizes of the blob and the policy, and both
    bytes.extend([0x0b, 0, 0x23, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 1, 1, 1]);
    let text = crate::seal::encode(&bytes);
    let lines: Vec<&str> = text
        .as_bytes()
        .chunks(76)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    (lines.join("\n") + "\n").into_bytes()
}

/// A credential is kept when its key is the TPM2's, the host's file with it or not, and its PCR mask is 7 alone.
#[test]
fn a_credential_is_kept_only_when_it_states_the_tpm_and_pcr_7_alone() {
    for kind in &TPM2_KINDS {
        assert_eq!(stated_binding(&credential(kind, 12, 1 << 7)), Ok(()));
        assert_eq!(
            stated_binding(&credential(kind, 16, 1 << 7)),
            Ok(()),
            "another IV's length"
        );
        for (mask, stated) in [
            (0, "bound to no PCR"),
            (1 << 11, "bound to PCR 11"),
            ((1 << 7) | (1 << 11), "bound to PCR 7+11"),
        ] {
            let said = stated_binding(&credential(kind, 12, mask)).unwrap_err();
            assert!(said.ends_with(stated), "{said}");
        }
    }
    // CRED_AES256_GCM_BY_HOST: the host's file alone, and one of no known kind
    let host = [
        0x5a, 0x1c, 0x6a, 0x86, 0xdf, 0x9d, 0x40, 0x96, 0xb1, 0xd5, 0xa6, 0x5e, 0x08, 0x62, 0xf1, 0x9a,
    ];
    for kind in [&host, &[0; 16]] {
        let said = stated_binding(&credential(kind, 12, 1 << 7)).unwrap_err();
        assert!(said.contains("no key of the TPM2"), "{said}");
    }
}

/// What is no credential, or ends before its PCRs, is refused, whatever sizes it states.
#[test]
fn a_credential_that_is_cut_or_none_is_refused() {
    let whole = crate::seal::decode(&crate::seal::encode(&TPM2_KINDS[0])).unwrap();
    let mut endless = whole.clone();
    endless.extend([0xff; 40]);
    let mut cut = whole.clone();
    cut.extend([32, 0, 0, 0, 1, 0, 0, 0, 12, 0, 0, 0, 16, 0, 0, 0]);
    cut.extend([0; 20]);
    for bytes in [Vec::new(), whole, endless, cut] {
        assert!(stated_binding(crate::seal::encode(&bytes).as_bytes()).is_err());
    }
    assert!(stated_binding(b"not base64!").is_err());
    let said = check_binding("/usr/bin/systemd-creds", b"", INSTEAD)
        .unwrap_err()
        .to_string();
    assert!(
        said.contains("not run by root") && said.contains("Use another method"),
        "{said}"
    );
}
