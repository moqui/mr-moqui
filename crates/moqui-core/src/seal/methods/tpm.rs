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

//! The `tpm` method (plans/archive/Sealed-Secrets.md §3.3, the default for BOSS): the root key encrypted by `systemd-creds`
//! with the host's TPM2 and bound to its PCR 7 ([`PCRS`]), so the server unseals itself at an unattended reboot of
//! the same host, under the Secure Boot state it was sealed in, and nowhere else. What the credential states of its key
//! and its PCRs is read before it is kept ([`check_binding`]). The program is never taken from
//! `seal.json`, which a restored bundle supplies: it is `seal@systemd-creds-command`, an absolute path read only from
//! the conf files ([`SealConf::from_gate`]), else the first of [`PROGRAMS`] there is. A call that takes longer
//! than a minute is ended.

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use super::{bytes_field, Method, MethodKind};
use crate::context::Error;
use crate::seal::{encode, RootKey, SealConf};

/// The credential's name, which `systemd-creds` binds into it.
const NAME: &str = "moqui-seal";

/// The PCRs a credential is bound to, always named, as what `systemd-creds` binds without it differs by its version: 7,
/// the Secure Boot state (on or off, its keys and lists, and the authority that signed what was booted), so the TPM
/// gives it up to no system another authority signed, or none. An update of the kernel under the same authority does
/// not change it; a kernel another key signed, a change of Secure Boot, and some updates of the firmware and the boot
/// loader do. On a host that measures no boot, as many virtual machines, PCR 7 holds nothing and binds to the TPM
/// alone. From version 256 a `systemd-creds` run by a user that is not root leaves the key and the PCRs to the system's
/// credentials service and passes neither option on, so what it made is read ([`check_binding`]).
const PCRS: &str = "--tpm2-pcrs=7";

/// The PCR mask of [`PCRS`], as a credential's header states it.
const PCR_MASK: u64 = 1 << 7;

/// The kinds of credential, by the id each starts with (systemd's `src/shared/creds-util.h`: the first two from version
/// 250 on, the two with a pinned SRK in its main branch), whose key is the TPM2's, or the TPM2's and the host's file
/// together, bound to the PCRs of its header and to nothing more. The header of a pinned SRK is after the TPM2's.
const TPM2_KINDS: [[u8; 16]; 4] = [
    // CRED_AES256_GCM_BY_TPM2_HMAC
    [
        0x0c, 0x7c, 0xc0, 0x7b, 0x11, 0x76, 0x45, 0x91, 0x9c, 0x4b, 0x0b, 0xea, 0x08, 0xbc, 0x20, 0xfe,
    ],
    // CRED_AES256_GCM_BY_HOST_AND_TPM2_HMAC
    [
        0x93, 0xa8, 0x94, 0x09, 0x48, 0x74, 0x44, 0x90, 0x90, 0xca, 0xf2, 0xfc, 0x93, 0xca, 0xb5, 0x53,
    ],
    // CRED_AES256_GCM_BY_TPM2_HMAC_PINNED_SRK
    [
        0xd4, 0x06, 0x2d, 0xfb, 0x71, 0xad, 0x4c, 0x86, 0x80, 0x4b, 0x40, 0xef, 0x11, 0x80, 0xf1, 0xfc,
    ],
    // CRED_AES256_GCM_BY_HOST_AND_TPM2_HMAC_PINNED_SRK
    [
        0x14, 0x14, 0x25, 0x88, 0x18, 0xa2, 0x40, 0xcd, 0x90, 0x0b, 0xce, 0x86, 0x2d, 0xb5, 0xc7, 0xb9,
    ],
];

/// The bytes of a credential's first header before its IV: the kind's id, then the sizes of the key, the block, the IV
/// and the tag, 32 bits each, little-endian. The IV follows, and the TPM2 header at the next multiple of 8 bytes.
const HEADER_LEN: usize = 32;

/// Where `systemd-creds` is when `seal@systemd-creds-command` is empty.
pub const PROGRAMS: [&str; 2] = ["/usr/bin/systemd-creds", "/bin/systemd-creds"];

/// What a failed decryption may come from other than a changed PCR.
pub const ACCESS: &str = "look at the access to the TPM: that the server's user may open \
                          /dev/tpmrm0, that the libtss2 libraries are installed, and that the TPM answers in time";

/// Why a `systemd-creds` that is there does not do as it is asked.
const NOT_ROOT: &str = "From version 256 a systemd-creds that is not run by root leaves the work to the system's \
                        credentials service, which does not get the key and the PCRs asked for and may refuse a \
                        system user";

/// Why a credential that opened before may not after an upgrade of the host.
pub const NEW_SYSTEMD: &str = "If the host's systemd is now of version 256 or later, its systemd-creds leaves the \
                               decryption by a user that is not root to the system's credentials service, which may \
                               refuse the server's user";

/// What to seal with where the `tpm` method is refused.
const INSTEAD: &str = "Use another method: kms or transit unseal with no operator, passphrase and shamir by one";

/// The longest a `systemd-creds` call may take.
const TIMEOUT: Duration = Duration::from_secs(60);

/// The `tpm` method.
pub struct Tpm;

/// The program to run.
fn program(conf: &SealConf) -> Result<String, Error> {
    if !conf.systemd_creds_command.is_empty() {
        return Ok(conf.systemd_creds_command.clone());
    }
    PROGRAMS
        .iter()
        .find(|program| Path::new(program).is_file())
        .map(|program| (*program).to_string())
        .ok_or_else(|| {
            Error::new(format!(
                "no systemd-creds at {}: the tpm method needs systemd with a TPM2",
                PROGRAMS.join(" or ")
            ))
        })
}

/// Run `command` with `args`, `input` on its standard input, and give its standard output. Of the server's environment
/// it gets the names every child gets ([`moqui_lib::env::limit_child_env`]) and systemd's own, the credentials
/// directory among them.
pub(crate) fn run(command: &str, args: &[&str], input: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut started = Command::new(command);
    moqui_lib::env::limit_child_env(&mut started, &["CREDENTIALS_DIRECTORY", "SYSTEMD_*"]);
    let mut child = started
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| Error::new(format!("could not run {command}")).with_source(err))?;
    // it ended without reading all its input: a refusal at once, which its status and error output say, or no answer
    let mut unread = false;
    if let Some(mut stdin) = child.stdin.take() {
        match stdin.write_all(input) {
            Err(err) if err.kind() == std::io::ErrorKind::BrokenPipe => unread = true,
            Err(err) => return Err(Error::new(format!("could not write to {command}")).with_source(err)),
            Ok(()) => {}
        }
    }
    // its output is a credential or a key, far under a pipe's buffer, so it is read once the program has ended
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(format!(
                    "{command} did not finish in {} s",
                    TIMEOUT.as_secs()
                )));
            }
            Err(err) => return Err(Error::new(format!("{command} did not finish")).with_source(err)),
        }
    };
    let mut stdout = Zeroizing::new(Vec::new());
    if let Some(mut out) = child.stdout.take() {
        out.read_to_end(&mut stdout)
            .map_err(|err| Error::new(format!("could not read {command}")).with_source(err))?;
    }
    if !status.success() {
        let mut stderr = String::new();
        if let Some(mut err) = child.stderr.take() {
            let _ = err.read_to_string(&mut stderr);
        }
        return Err(Error::new(format!(
            "{command} {} failed ({status}): {}",
            args.first().copied().unwrap_or_default(),
            stderr.trim()
        )));
    }
    // a success with its input unread answered nothing of it
    if unread {
        return Err(Error::new(format!("{command} ended before reading its input")));
    }
    Ok(stdout)
}

/// The program of `command`, an absolute path, else the first of [`PROGRAMS`] there is.
fn program_of(command: &str) -> Result<String, Error> {
    let mut conf = SealConf::with_purpose("");
    conf.systemd_creds_command = command.trim().to_string();
    program(&conf)
}

/// Refuse `credential`, as `command` wrote it (base64), when its header does not state a TPM2 key bound to PCR 7 and to
/// no other. `instead` says what to use where this host makes no such credential.
fn check_binding(command: &str, credential: &[u8], instead: &str) -> Result<(), Error> {
    stated_binding(credential).map_err(|stated| {
        Error::new(format!(
            "{command} did not bind the key to the TPM and its PCR 7 as it was asked to, so the key is not kept: {stated}. \
             {NOT_ROOT}. {instead}"
        ))
    })
}

/// Whether the header of `credential` (base64) states a TPM2 key and exactly PCR 7; if not, what it states.
fn stated_binding(credential: &[u8]) -> Result<(), String> {
    let text: String = String::from_utf8_lossy(credential).split_ascii_whitespace().collect();
    let bytes = crate::seal::decode(&text)
        .ok()
        .filter(|bytes| bytes.len() >= HEADER_LEN)
        .ok_or("what it wrote is not a credential")?;
    if !TPM2_KINDS.iter().any(|kind| bytes.starts_with(kind)) {
        let mut id = String::new();
        for byte in &bytes[..16] {
            let _ = write!(id, "{byte:02x}");
        }
        return Err(format!(
            "the credential states no key of the TPM2 bound to PCRs alone (its kind is {id})"
        ));
    }
    let iv_size = u32::from_le_bytes(bytes[24..28].try_into().unwrap_or_default());
    let mask = usize::try_from(iv_size)
        .ok()
        .and_then(|iv_size| HEADER_LEN.checked_add(iv_size)?.checked_next_multiple_of(8))
        .and_then(|at| bytes.get(at..at.checked_add(8)?)?.try_into().ok())
        .map(u64::from_le_bytes)
        .ok_or("the credential ends before it states its PCRs")?;
    if mask == PCR_MASK {
        return Ok(());
    }
    let pcrs: Vec<String> = (0..u64::BITS)
        .filter(|pcr| mask & (1 << pcr) != 0)
        .map(|pcr| pcr.to_string())
        .collect();
    Err(if pcrs.is_empty() {
        "the credential is bound to no PCR".to_string()
    } else {
        format!("the credential is bound to PCR {}", pcrs.join("+"))
    })
}

/// The arguments that encrypt a credential, whose name is the argument `name`, from standard input to standard output.
fn encrypt_args(name: &str) -> [&str; 6] {
    ["encrypt", "--with-key=tpm2", PCRS, name, "-", "-"]
}

/// `data` as a credential named `name`, encrypted by `systemd-creds` with the host's TPM2 and bound to its Secure Boot
/// state ([`PCRS`]): for a key that must open while the server is sealed and only on this host (the manager link's key,
/// plans/archive/Vault-Instances.md §4.4). `instead` is the sentence that says what to use where this host makes none
/// bound so.
///
/// # Errors
///
/// No `systemd-creds`, it failed, or what it made is not bound so.
pub fn encrypt_credential(command: &str, name: &str, data: &[u8], instead: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
    encrypt(&program_of(command)?, name, data, instead)
}

/// `data` encrypted by `program` as a credential named `name`, whose binding was read ([`check_binding`]).
fn encrypt(program: &str, name: &str, data: &[u8], instead: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
    let name = format!("--name={name}");
    let credential = run(program, &encrypt_args(&name), data)
        .map_err(|err| Error::new(format!("{err}: {ACCESS}. {NOT_ROOT}. {instead}")))?;
    check_binding(program, &credential, instead)?;
    Ok(credential)
}

/// A credential [`encrypt_credential`] made, opened.
///
/// # Errors
///
/// No `systemd-creds`, or the credential does not open on this host, or not under its Secure Boot state now.
pub fn decrypt_credential(command: &str, name: &str, credential: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let name = format!("--name={name}");
    run(&program_of(command)?, &["decrypt", &name, "-", "-"], credential)
}

impl Method for Tpm {
    fn kind(&self) -> MethodKind {
        MethodKind::Tpm
    }

    fn wrap(&self, root: &RootKey, conf: &SealConf) -> Result<Map<String, Value>, Error> {
        let credential = encrypt(&program(conf)?, NAME, root.expose(), INSTEAD)?;
        let Value::Object(metadata) = json!({
            "name": NAME,
            "credential": encode(&credential),
        }) else {
            unreachable!("a json! object literal is an object");
        };
        Ok(metadata)
    }

    fn unwrap(&self, metadata: &Map<String, Value>, conf: &SealConf) -> Result<RootKey, Error> {
        let name = format!("--name={NAME}");
        let root = run(
            &program(conf)?,
            &["decrypt", &name, "-", "-"],
            &bytes_field(metadata, "credential")?,
        )
        .map_err(|err| {
            Error::new(format!(
                "{err}. If Secure Boot, the firmware or the boot loader changed since the seal was made, the TPM does \
                 not give its key: open the seal with the recovery shares (`moqui operator unseal --recovery`), then \
                 bind it again (`moqui operator rekey --method tpm`). {NEW_SYSTEMD}: open it with the recovery \
                 shares too, then `moqui operator rekey` to another method (kms, transit, passphrase or shamir). If none \
                 of these changed: {ACCESS}, then start the server again"
            ))
        })?;
        RootKey::from_slice(&root)
    }
}

#[cfg(test)]
#[path = "tpm_tests.rs"]
mod tests;
