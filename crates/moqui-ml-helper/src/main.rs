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

//! `moqui-ml-helper`: the built-in machine learning engine as a process the server starts and talks to over its
//! standard input and output (plans/archive/ML-Helper.md §2.1; docs/interfaces/Ml-Helper.md). With no arguments it is
//! that: everything it runs with comes in the server's configure. `--version` says its build and what it was built
//! with; `serve ...` serves
//! OpenAI's API over HTTP instead (plans/Candle-Vulkan.md §6, RH2; `moqui_ml_helper::api`), and `pull ...` and
//! `list ...` download and list catalog models for it (RH3; `moqui_ml_helper::standalone`).

use std::io::{Read, Write};

fn main() {
    // before anything starts a thread or a GPU runtime
    moqui_ml_helper::hello::set_own_env();
    if std::env::args().nth(1).as_deref() == Some("--version") {
        // what it was built with too, which ./moq archive reads (candle's Vulkan in a release helper)
        println!(
            "moqui-ml-helper {} (revision {}, built with {})",
            moqui_ml_helper::VERSION,
            moqui_ml_helper::REVISION,
            moqui_ml::device::built_with().names().join(", ")
        );
        return;
    }
    moqui_ml_helper::log::init();
    if let Err(error) = moqui_ml_helper::sandbox::no_core_dumps() {
        tracing::warn!("core dumps were not turned off (RLIMIT_CORE=0): {error}");
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some((first, rest)) = args.split_first() {
        let code = match first.as_str() {
            "serve" => moqui_ml_helper::api::cli::main(rest),
            // the network is pull's alone: it runs unconfined, and serve never reaches it
            "pull" => moqui_ml_helper::standalone::pull::main(rest),
            "list" => moqui_ml_helper::standalone::pull::list_main(rest),
            _ => {
                eprintln!(
                    "moqui-ml-helper: {first} is not a command (serve, pull, list, --version, or none to speak to a \
                     server)"
                );
                moqui_ml_helper::api::cli::EXIT_USAGE
            }
        };
        std::process::exit(code);
    }
    let (input, output) = protocol_pipes();
    let code = moqui_ml_helper::serve(input, output, moqui_ml_helper::Options::helper());
    std::process::exit(code);
}

/// The protocol's input and output. On Unix its output is standard output's descriptor taken aside, and standard output
/// then points at standard error, so a library that prints (a GPU runtime's notice) writes to the log, never into a
/// frame.
fn protocol_pipes() -> (Box<dyn Read + Send>, Box<dyn Write + Send>) {
    let input: Box<dyn Read + Send> = Box::new(std::io::stdin());
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        if let Ok(own) = rustix::io::dup(std::io::stdout().as_fd()) {
            if rustix::stdio::dup2_stdout(std::io::stderr().as_fd()).is_ok() {
                return (input, Box::new(std::fs::File::from(own)));
            }
        }
        tracing::warn!("standard output was not taken aside for the protocol: a library's print would break a frame");
    }
    (input, Box::new(std::io::stdout()))
}
