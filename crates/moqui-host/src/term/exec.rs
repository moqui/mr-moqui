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

//! A program on a pseudo-terminal (plans/archive/Terminal-Fancy.md §7.2, D8), on `rustix` with no `unsafe`. The server
//! opens the pty and starts this binary as `moqui term-exec` with the pty's slave as its stdin, stdout and stderr; the
//! helper makes itself a session leader with the pty as its controlling terminal and then becomes the program, so the
//! pid the server holds is the program's. The program's argv comes in [`EXEC_ENV`], not in the helper's own arguments:
//! the Desktop app's binary reads any `--type=` argument as a browser helper process. The master is read and written on
//! the edge runtime, non-blocking; the program's end is a read of 0 or `EIO`, after what was left is read out.

use std::future::Future;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};

use rustix::fs::{Mode, OFlags};
use rustix::process::{Pid, Signal};
use rustix::pty::OpenptFlags;
use rustix::termios::Winsize;
use tokio::io::unix::AsyncFd;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// The program's argv and its `arg0`, as JSON, for `moqui term-exec`.
pub(crate) const EXEC_ENV: &str = "MOQUI_TERM_EXEC";
/// The command that runs the helper, as a JSON list (its program and the arguments before the program's): this binary
/// and `term-exec` unless the property names another, as a test binary does.
const HELPER_PROPERTY: &str = "terminal_exec_helper";

/// The program `term-exec` becomes: `{"argv": [...], "arg0": "-bash"}`, `arg0` the name it sees as its own (a login
/// shell's starts with `-`). For a program outside a Flatpak's sandbox ([`exec_outside`]) and one as another account
/// ([`super::runas`]) also `env`, all of its environment as `[name, value]` pairs, and for the account `directories`, the first of which the account may enter is where it starts: the helper
/// starts as root, so both are given as data and taken only once it is the account.
#[derive(Default)]
pub(crate) struct ExecSpec {
    pub argv: Vec<String>,
    pub arg0: Option<String>,
    pub env: Option<Vec<(String, String)>>,
    pub directories: Vec<String>,
}

impl ExecSpec {
    pub fn to_json(&self) -> String {
        serde_json::json!({"argv": self.argv, "arg0": self.arg0, "env": self.env, "directories": self.directories})
            .to_string()
    }

    fn from_json(text: &str) -> Result<Self, String> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(|err| err.to_string())?;
        let argv = value
            .get("argv")
            .and_then(serde_json::Value::as_array)
            .ok_or("no argv")?
            .iter()
            .map(|arg| arg.as_str().map(str::to_string).ok_or("an argument is not text"))
            .collect::<Result<Vec<String>, &str>>()?;
        let arg0 = value
            .get("arg0")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let env = value.get("env").and_then(serde_json::Value::as_array).map(|pairs| {
            pairs
                .iter()
                .filter_map(|pair| Some((pair.get(0)?.as_str()?.to_string(), pair.get(1)?.as_str()?.to_string())))
                .collect()
        });
        let directories = value
            .get("directories")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|directory| directory.as_str().map(str::to_string))
            .collect();
        Ok(Self {
            argv,
            arg0,
            env,
            directories,
        })
    }
}

/// `moqui term-exec`: become the session leader with stdin as the controlling terminal, then the program [`EXEC_ENV`]
/// names. Answers only when it could not: the exit status, after a message on stderr (the pty, so the user sees it).
pub fn term_exec() -> i32 {
    let fail = |message: String| {
        eprintln!("{message}");
        127
    };
    let args: Vec<String> = std::env::args().skip_while(|arg| arg != "term-exec").skip(1).collect();
    if args.iter().any(|arg| arg == "--print-setup") {
        let exe = std::env::current_exe().unwrap_or_default();
        let unsafe_why = super::runas::exec_safe(&exe).err();
        let user = std::env::var("USER").unwrap_or_else(|_| "moqui".to_string());
        print!(
            "{}",
            super::runas::setup_text(&user, &exe.to_string_lossy(), unsafe_why.as_deref())
        );
        return 0;
    }
    let stdin = io::stdin();
    if !rustix::termios::isatty(stdin.as_fd()) {
        return fail("term-exec runs a program on a terminal; its stdin is not one".to_string());
    }
    // as root through sudo: check the account, and start and supervise the program as it (plans/archive/Terminal-Fancy2.md §4.6)
    if args.iter().any(|arg| arg == "--run-as") {
        return super::runas::supervise(&args);
    }
    // the child the root parent started: the account first, then the program
    if let Some(drop) = std::env::var_os(super::runas::DROP_ENV) {
        if let Err(err) = super::runas::drop_privileges(&drop.to_string_lossy()) {
            return fail(format!("term-exec: the account was not taken: {err}"));
        }
    }
    let Some(spec) = std::env::var_os(EXEC_ENV) else {
        return fail(format!("term-exec needs {EXEC_ENV}"));
    };
    let spec = match ExecSpec::from_json(&spec.to_string_lossy()) {
        Ok(spec) => spec,
        Err(err) => return fail(format!("term-exec: {EXEC_ENV} is not a program: {err}")),
    };
    let Some((program, args)) = spec.argv.split_first() else {
        return fail("term-exec: no program".to_string());
    };
    if let Err(err) = rustix::process::setsid() {
        return fail(format!("term-exec: setsid: {err}"));
    }
    #[cfg(target_os = "linux")]
    if std::env::var_os(super::runas::DROP_ENV).is_none() && moqui_lib::flatpak::host_commands() {
        return fail(format!("{program}: {}", exec_outside(program, args, &spec)));
    }
    if let Err(err) = rustix::process::ioctl_tiocsctty(stdin.as_fd()) {
        return fail(format!("term-exec: the terminal did not become this session's: {err}"));
    }
    if !spec.directories.is_empty()
        && !spec
            .directories
            .iter()
            .any(|directory| std::env::set_current_dir(directory).is_ok())
    {
        return fail(format!("term-exec: may not enter {}", spec.directories.join(" or ")));
    }
    let mut command = std::process::Command::new(program);
    if let Some(env) = &spec.env {
        command.env_clear().envs(env.iter().map(|(name, value)| (name, value)));
    }
    command
        .args(args)
        .env_remove(EXEC_ENV)
        .env_remove(super::runas::DROP_ENV);
    if let Some(arg0) = &spec.arg0 {
        command.arg0(arg0);
    }
    // exec answers only with the error
    let err = command.exec();
    fail(format!("{program}: {err}"))
}

/// The session bus in a Flatpak, by which programs outside its sandbox are started.
const FLATPAK_BUS: &str = "unix:path=/run/flatpak/bus";

/// Become `flatpak-spawn`, which runs `program` outside the Flatpak's sandbox on this terminal and ends with it; answers only
/// with the error. Flatpak makes the terminal the program's controlling one, which it cannot once it is this session's: so
/// this session has none. The environment goes by a descriptor, as it has the session's token and a command line is
/// anyone's to read.
#[cfg(target_os = "linux")]
fn exec_outside(program: &str, args: &[String], spec: &ExecSpec) -> io::Error {
    use std::io::{Seek, Write};
    use std::os::fd::AsRawFd;

    let env: Vec<u8> = spec
        .env
        .iter()
        .flatten()
        .flat_map(|(name, value)| format!("{name}={value}\0").into_bytes())
        .collect();
    // not close-on-exec: flatpak-spawn reads it
    let file = rustix::fs::memfd_create("moqui-term-env", rustix::fs::MemfdFlags::empty())
        .map_err(io::Error::from)
        .and_then(|fd| {
            let mut file = std::fs::File::from(fd);
            file.write_all(&env)?;
            file.rewind()?;
            Ok(file)
        });
    let (file, directory) = match file.and_then(|file| Ok((file, std::env::current_dir()?))) {
        Ok(both) => both,
        Err(err) => return err,
    };
    let mut command = std::process::Command::new("flatpak-spawn");
    command
        .args(["--host", "--watch-bus"])
        .arg(format!("--env-fd={}", file.as_raw_fd()))
        .arg(format!("--directory={}", directory.display()))
        .arg(program);
    if spec.arg0.as_deref().is_some_and(|arg0| arg0.starts_with('-')) {
        command.arg(login_flag(program));
    }
    command.args(args).exec()
}

/// The argument that makes the shell `program` a login shell, where its name cannot be given.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn login_flag(program: &str) -> &'static str {
    match Path::new(program).file_name().and_then(|name| name.to_str()) {
        Some("bash" | "zsh" | "fish") => "--login",
        _ => "-l",
    }
}

/// A started program: the pty's master both ways, and how to resize, hang up and end it.
pub(crate) struct Started {
    pub reader: PtyReader,
    pub writer: PtyWriter,
    pub master: Arc<AsyncFd<OwnedFd>>,
    pub pid: Option<Pid>,
    pub child: std::process::Child,
}

fn winsize(cols: u16, rows: u16) -> Winsize {
    Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

/// The pty's master: close-on-exec (a flag of `openpt` on Linux; set after it elsewhere, or every later child of the
/// server would hold it), not the server's own terminal.
fn open_master() -> io::Result<OwnedFd> {
    #[cfg(target_os = "linux")]
    let master = rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    #[cfg(not(target_os = "linux"))]
    let master = {
        let master = rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
        rustix::io::fcntl_setfd(&master, rustix::io::FdFlags::CLOEXEC)?;
        master
    };
    rustix::pty::grantpt(&master)?;
    rustix::pty::unlockpt(&master)?;
    Ok(master)
}

/// The command line of a helper mode of this binary, `term-exec` or `term-hold`: the process property
/// `terminal_exec_helper` that a test binary sets, never the environment or `runtime/.env` (a JSON list;
/// the mode is told by the environment, [`EXEC_ENV`] or `MOQUI_TERM_HOLD`), else this binary and the mode.
pub(crate) fn helper(mode: &str) -> io::Result<(String, Vec<String>)> {
    if let Some(configured) = moqui_lib::env::get_property(HELPER_PROPERTY) {
        let list: Vec<String> = serde_json::from_str(&configured)
            .map_err(|err| io::Error::other(format!("{HELPER_PROPERTY} is not a JSON list: {err}")))?;
        if let Some((program, args)) = list.split_first() {
            return Ok((program.clone(), args.to_vec()));
        }
    }
    let exe = std::env::current_exe()?;
    Ok((exe.to_string_lossy().into_owned(), vec![mode.to_string()]))
}

/// Start `argv` (with `arg0` as its own name) in `directory` with exactly `env`, on a new pty of `cols` by `rows`,
/// through `helper` (`term-exec`'s command line, [`helper`]). Must be called in a runtime's context, which reads the
/// master.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
    helper: &(String, Vec<String>),
    argv: &[String],
    arg0: Option<&str>,
    directory: &Path,
    env: &[(String, String)],
    cols: u16,
    rows: u16,
) -> io::Result<Started> {
    let master = open_master()?;
    let name = rustix::pty::ptsname(&master, Vec::new())?;
    let slave = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    // after the slave is open: on macOS a size set on a master whose slave is not yet open is ENOTTY
    rustix::termios::tcsetwinsize(&master, winsize(cols, rows))?;
    // for a program outside a Flatpak's sandbox `env` is that program's alone; the helper has what it needs to start it
    let outside = moqui_lib::flatpak::host_commands();
    let spec = ExecSpec {
        argv: argv.to_vec(),
        arg0: arg0.map(str::to_string),
        env: outside.then(|| env.to_vec()),
        ..ExecSpec::default()
    }
    .to_json();
    let flatpak = [
        ("DBUS_SESSION_BUS_ADDRESS".to_string(), FLATPAK_BUS.to_string()),
        ("PATH".to_string(), "/usr/bin".to_string()),
    ];
    let helper_env = if outside { &flatpak[..] } else { env };
    let child = {
        let mut command = std::process::Command::new(&helper.0);
        command
            .args(&helper.1)
            .env_clear()
            .envs(helper_env.iter().map(|(name, value)| (name, value)))
            .env(EXEC_ENV, spec)
            .current_dir(directory)
            .stdin(std::process::Stdio::from(slave.try_clone()?))
            .stdout(std::process::Stdio::from(slave.try_clone()?))
            .stderr(std::process::Stdio::from(slave));
        // the command, and the server's copies of the slave with it, go when this block ends, or the program's end
        // would never be seen
        command.spawn()?
    };
    rustix::io::ioctl_fionbio(&master, true)?;
    // AsyncFd::new is deprecated for a T that may not own its descriptor (tokio#8587); an OwnedFd owns it, and is
    // closed only when the AsyncFd is dropped, so it is sound here without the unsafe register.
    #[allow(deprecated)]
    let master = Arc::new(AsyncFd::new(master)?);
    let pid = i32::try_from(child.id()).ok().and_then(Pid::from_raw);
    Ok(Started {
        reader: PtyReader(Arc::clone(&master)),
        writer: PtyWriter(Arc::clone(&master)),
        master,
        pid,
        child,
    })
}

/// The window's new size.
pub(crate) fn resize(master: &AsyncFd<OwnedFd>, cols: u16, rows: u16) {
    if let Err(err) = rustix::termios::tcsetwinsize(master.get_ref(), winsize(cols, rows)) {
        tracing::debug!("a terminal's size was not set: {err}");
    }
}

/// A signal to the program's process group (it is its session's leader, so its group is its pid). A program started as
/// another account (plans/archive/Terminal-Fancy2.md §4.6) is `sudo`'s pid, with no group of its own: it is signalled itself,
/// and sudo relays the signal to the root supervisor; a SIGKILL there is a SIGTERM, which sudo can relay (it cannot a
/// SIGKILL), and the supervisor kills the program itself 5 seconds after.
pub(crate) fn signal(pid: Option<Pid>, signal: Signal) {
    if let Some(pid) = pid {
        if let Err(err) = rustix::process::kill_process_group(pid, signal) {
            let to = if signal == Signal::KILL { Signal::TERM } else { signal };
            if let Err(again) = rustix::process::kill_process(pid, to) {
                tracing::debug!("a terminal program was not signalled: {err}; {again}");
            }
        }
    }
}

/// The master read as the program's output; `EIO` (Linux, after the last slave closed) is the end.
pub(crate) struct PtyReader(Arc<AsyncFd<OwnedFd>>);

impl AsyncRead for PtyReader {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        loop {
            let mut guard = ready!(self.0.poll_read_ready(cx))?;
            let unfilled = buf.initialize_unfilled();
            match guard.try_io(|fd| rustix::io::read(fd.get_ref(), &mut *unfilled).map_err(io::Error::from)) {
                Ok(Ok(read)) => {
                    buf.advance(read);
                    return Poll::Ready(Ok(()));
                }
                Ok(Err(err)) if err.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) => {
                    return Poll::Ready(Ok(()));
                }
                Ok(Err(err)) => return Poll::Ready(Err(err)),
                Err(_would_block) => {}
            }
        }
    }
}

/// How long the output is read after the program exited, for what it wrote before it did.
const DRAIN_AFTER_EXIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The program's output, which ends with the program: once `exited` says it is gone, what it wrote is read for
/// [`DRAIN_AFTER_EXIT`] at most, then the output ends though a process it left still holds the terminal (a `sleep &` of
/// a shell that passes no hang-up to its jobs, as `sh` does). The session ends with its program, as a terminal window
/// does; the master closing then hangs up what is left.
pub(crate) struct UntilExit<R> {
    inner: R,
    exited: Option<tokio::sync::oneshot::Receiver<()>>,
    drained_by: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<R> UntilExit<R> {
    /// `inner` until `exited` is sent (or its sender dropped) and the drain time passed.
    pub fn new(inner: R, exited: tokio::sync::oneshot::Receiver<()>) -> Self {
        Self {
            inner,
            exited: Some(exited),
            drained_by: None,
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for UntilExit<R> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if let Some(exited) = this.exited.as_mut() {
            if Pin::new(exited).poll(cx).is_ready() {
                this.exited = None;
                this.drained_by = Some(Box::pin(tokio::time::sleep(DRAIN_AFTER_EXIT)));
            }
        }
        // past the drain time the output ends, though something left keeps writing
        if let Some(drained_by) = this.drained_by.as_mut() {
            if drained_by.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Ok(()));
            }
        }
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

/// The master written as the program's input.
pub(crate) struct PtyWriter(Arc<AsyncFd<OwnedFd>>);

impl PtyWriter {
    /// Another writer of the same master.
    pub fn of(master: &Arc<AsyncFd<OwnedFd>>) -> Self {
        Self(Arc::clone(master))
    }
}

impl AsyncWrite for PtyWriter {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        loop {
            let mut guard = ready!(self.0.poll_write_ready(cx))?;
            match guard.try_io(|fd| rustix::io::write(fd.get_ref(), bytes).map_err(io::Error::from)) {
                Ok(result) => return Poll::Ready(result),
                Err(_would_block) => {}
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
