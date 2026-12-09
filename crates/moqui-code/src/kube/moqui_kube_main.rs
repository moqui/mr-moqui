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

//! `moqui-kube`: the PoC session Pod tool (moqui_code::kube), for deploy/poc/poc.sh.
//!
//! | Command | Effect |
//! |---|---|
//! | `manifest <conversation> <runId> <generation>` | Print the Pod manifest. |
//! | `ensure <conversation> <runId> [generation]` | Make or reuse the Pod. Print `<pod> <generation> created|reused`. |
//! | `revoke <conversation> <generation>` | Delete the Pod. Print the next generation. |
//!
//! `KUBECTL` (default `kubectl`), `KUBE_CONTEXT`, `KUBE_NAMESPACE` (default `default`) and `MOQUI_SESSION_IMAGE`
//! (default `localhost/moqui-session:poc`) set the binding.

use std::path::PathBuf;

use moqui_code::kube::{session_pod, Kubectl, SessionSpec, Sessions};

fn fail(message: &str) -> ! {
    eprintln!("moqui-kube: {message}");
    std::process::exit(2);
}

fn number(text: Option<&String>) -> u64 {
    text.map_or(0, |t| t.parse().unwrap_or_else(|_| fail("generation must be a number")))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let image = std::env::var("MOQUI_SESSION_IMAGE").unwrap_or_else(|_| "localhost/moqui-session:poc".to_owned());
    let api = Kubectl {
        bin: PathBuf::from(std::env::var("KUBECTL").unwrap_or_else(|_| "kubectl".to_owned())),
        context: std::env::var("KUBE_CONTEXT").ok(),
        namespace: std::env::var("KUBE_NAMESPACE").unwrap_or_else(|_| "default".to_owned()),
    };
    let mut sessions = Sessions::new(api, image.clone());
    match args.first().map(String::as_str) {
        Some("manifest") if args.len() == 4 => {
            let spec = SessionSpec {
                conversation_id: args[1].clone(),
                run_id: args[2].clone(),
                generation: number(args.get(3)),
                image,
            };
            println!("{}", session_pod(&spec));
        }
        Some("ensure") if (3..=4).contains(&args.len()) => {
            sessions.restore(&args[1], number(args.get(3)));
            match sessions.ensure(&args[1], &args[2]) {
                Ok(lease) => {
                    let how = if lease.created { "created" } else { "reused" };
                    println!("{} {} {how}", lease.pod, lease.generation);
                }
                Err(err) => fail(&format!("{err:?}")),
            }
        }
        Some("revoke") if args.len() == 3 => {
            sessions.restore(&args[1], number(args.get(2)));
            match sessions.revoke(&args[1]) {
                Ok(next) => println!("{next}"),
                Err(err) => fail(&format!("{err:?}")),
            }
        }
        _ => fail("usage: moqui-kube manifest|ensure|revoke ... (see the module docs)"),
    }
}
