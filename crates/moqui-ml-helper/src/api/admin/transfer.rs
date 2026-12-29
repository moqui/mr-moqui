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

//! A single worker process started before serving. Only this process can write to the managed
//! store. Only the operator's catalog and exact mirror bases can initiate downloads, with
//! Landlock limiting TCP connects to HTTPS, DNS and the explicitly permitted mirror ports.
//! Its private pipes carry one request at a time, never the owner's credentials.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

use moqui_ml_meta::store::{
    download::{self, Get, Transport},
    Fetch, Progress, Sink,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::{control::rooted, lock, Args, Standalone};
use crate::standalone::{http::Https, settings};

#[derive(Serialize, Deserialize)]
pub(super) struct Job {
    pub action: String,
    pub model: String,
    pub source: Option<String>,
    pub vision: bool,
}

pub(super) struct Worker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    pub fn start(args: &Args) -> Result<Self, String> {
        for mirror in &args.copy_from {
            base(mirror)?;
        }
        let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        cmd.arg("transfer-worker");
        if let Some(config) = &args.flags.config {
            cmd.arg("--config").arg(config);
        }
        if let Some(models) = &args.flags.models {
            cmd.arg("--models").arg(models);
        }
        for mirror in &args.copy_from {
            cmd.arg("--copy-from").arg(mirror);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start transfer worker: {e}"))?;
        let input = child.stdin.take().ok_or("transfer worker has no input")?;
        let output = BufReader::new(child.stdout.take().ok_or("transfer worker has no output")?);
        let mut worker = Self { child, input, output };
        worker.answer(&Mutex::default())?;
        Ok(worker)
    }

    pub fn run(&mut self, job: &Job, progress: &Mutex<Json>) -> Result<(), String> {
        writeln!(self.input, "{}", json!(job)).map_err(|e| format!("transfer worker failed: {e}"))?;
        self.answer(progress)
    }

    fn answer(&mut self, progress: &Mutex<Json>) -> Result<(), String> {
        loop {
            let mut line = String::new();
            let count = self
                .output
                .by_ref()
                .take(256 * 1024)
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            if count == 0 || !line.ends_with('\n') {
                return Err("transfer worker stopped".into());
            }
            let reply: Json = serde_json::from_str(&line).map_err(|_| "invalid reply from transfer worker")?;
            if let Some(why) = reply["error"].as_str() {
                return Err(why.to_string());
            }
            if reply["ok"] == true {
                return Ok(());
            }
            *lock(progress) = reply;
        }
    }
}

fn base(text: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(text).map_err(|_| "invalid --copy-from URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.has_host()
    {
        return Err("--copy-from must name an HTTP or HTTPS directory without credentials, query or fragment".into());
    }
    Ok(url)
}

/// The helper binary's internal command, taking requests only over standard input.
pub fn worker(args: &[String]) -> i32 {
    match serve(args) {
        Ok(()) => 0,
        Err(why) => {
            let _ = writeln!(std::io::stdout(), "{}", json!({"error":why}));
            1
        }
    }
}

fn serve(args: &[String]) -> Result<(), String> {
    let args = super::super::cli::parse(args)?;
    let mut settings = settings::read(&args.flags)?;
    // The worker owns the managed store only. No model override can redirect its writes.
    settings.models.clear();
    for path in &mut settings.engine.model_roots {
        *path = path.canonicalize().map_err(|e| e.to_string())?;
    }
    let standalone = Standalone::open(settings)?;
    let mut ports = vec![53, 443];
    for mirror in &args.copy_from {
        ports.push(base(mirror)?.port_or_known_default().ok_or("the mirror has no port")?);
    }
    confine(&standalone, &ports)?;
    let mut out = std::io::stdout().lock();
    let send = |out: &mut dyn Write, value: &Json| {
        writeln!(out, "{value}")
            .and_then(|()| out.flush())
            .map_err(|e| e.to_string())
    };
    send(&mut out, &json!({"ok":true}))?;
    let mut input = std::io::stdin().lock();
    loop {
        let mut line = String::new();
        if input
            .by_ref()
            .take(128 * 1024)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?
            == 0
        {
            return Ok(());
        }
        let job = serde_json::from_str(&line).map_err(|_| "invalid transfer job")?;
        let mut last = None;
        let result = run(&standalone, &args.copy_from, job, &mut |progress| {
            let now = std::time::Instant::now();
            if last.is_some_and(|then| now.duration_since(then).as_millis() < 100)
                && progress.file_done != progress.file_total
            {
                return true;
            }
            last = Some(now);
            send(&mut out, &json!(progress)).is_ok()
        });
        let reply = match result {
            Ok(()) => json!({"ok":true}),
            Err(why) => json!({"error":why}),
        };
        send(&mut out, &reply)?;
    }
}

#[cfg(target_os = "linux")]
fn confine(standalone: &Standalone, ports: &[u16]) -> Result<(), String> {
    use landlock::{
        make_bitflags, path_beneath_rules, Access, AccessFs, AccessNet, CompatLevel, Compatible, NetPort, Ruleset,
        RulesetAttr, RulesetCreatedAttr, RulesetStatus, ABI,
    };
    let read = make_bitflags!(AccessFs::{ReadFile|ReadDir});
    let write = read | make_bitflags!(AccessFs::{WriteFile|MakeDir|MakeReg|RemoveDir|RemoveFile|Refer|Truncate});
    let system = [
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/gai.conf",
        "/etc/ssl/certs",
        "/etc/pki",
        "/usr/share/ca-certificates",
        "/dev/urandom",
    ];
    let roots = system
        .iter()
        .map(Path::new)
        .filter(|p| p.exists())
        .chain(standalone.store.roots().iter().map(|p| p.as_path()));
    let mut rules = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V4))
        .and_then(|r| r.handle_access(AccessNet::from_all(ABI::V4)))
        .and_then(|r| r.create())
        .and_then(|r| r.add_rules(path_beneath_rules(roots, read)))
        .and_then(|r| r.add_rules(path_beneath_rules([standalone.store.location()], write)))
        .map_err(|e| format!("transfer worker needs Landlock ABI 4: {e}"))?;
    for port in ports {
        rules = rules
            .add_rule(NetPort::new(*port, AccessNet::ConnectTcp))
            .map_err(|e| e.to_string())?;
    }
    if rules.restrict_self().map_err(|e| e.to_string())?.ruleset != RulesetStatus::FullyEnforced {
        return Err("the transfer worker is not confined".into());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn confine(_standalone: &Standalone, _ports: &[u16]) -> Result<(), String> {
    Err("the transfer worker needs Linux Landlock ABI 4".into())
}

fn run(
    standalone: &Standalone,
    mirrors: &[String],
    job: Job,
    progress: &mut dyn FnMut(&Progress) -> bool,
) -> Result<(), String> {
    let entry = standalone
        .catalog
        .get(&job.model)
        .ok_or("the model is not in the catalog")?;
    let store = &standalone.store;
    let mut entry = entry.clone();
    if job.vision && matches!(job.action.as_str(), "pull" | "copy") {
        // Managed setup's "Include vision" imports the whole model in one operation.
        // A transfer skips any target or projector file already verified.
        entry.files.push(entry.vision.take().ok_or("no vision file")?);
    }
    match job.action.as_str() {
        "check" => store.verify(&entry),
        "remove" => store.remove(&entry.id),
        "pull" => store.fetch(&entry, &Https::fetch()?, progress),
        "copy" => {
            let source = job.source.ok_or("missing copy source")?;
            if mirrors.contains(&source) {
                let mirror = base(&source)?;
                for file in &mut entry.files {
                    let mut url = mirror.clone();
                    url.path_segments_mut()
                        .map_err(|_| "a mirror needs a base path")?
                        .pop_if_empty()
                        .extend(file.path.split('/'));
                    file.url = url.into();
                }
                store.fetch(&entry, &Mirror(Https::new(download::STALL, &[])?), progress)
            } else {
                let root = rooted(standalone, Path::new(&source))?;
                for file in &mut entry.files {
                    file.url.clone_from(&file.path);
                }
                store.fetch(&entry, &Disk(&root), progress)
            }
        }
        _ => return Err("unknown transfer request".into()),
    }
    .map_err(|e| e.to_string())
}

/// Only an exact operator-approved base URL. A redirect cannot expand this permission.
struct Mirror(Https);

impl Fetch for Mirror {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        let headers = if offset == 0 {
            vec![]
        } else {
            vec![("Range".to_string(), format!("bytes={offset}-"))]
        };
        let mut answer = self.0.get(Get {
            url: url.to_owned(),
            headers,
            timeout: download::FILE_TIMEOUT,
            abort: std::sync::Arc::new(|| false),
        })?;
        let start = match answer.status {
            200 => 0,
            206 if download::range_start(&answer.headers) == Some(offset) => offset,
            status => return Err(format!("the configured mirror returned HTTP {status}")),
        };
        copy(&mut answer.reader, start, sink).map_err(|e| e.to_string())
    }
}

struct Disk<'a>(&'a Path);
impl Fetch for Disk<'_> {
    fn get(&self, path: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        let source = self.0.join(path).canonicalize().map_err(|e| e.to_string())?;
        if !source.starts_with(self.0) || !source.is_file() {
            return Err("a file is outside its source directory".into());
        }
        let mut file = File::open(&source).map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        copy(&mut file, offset, sink).map_err(|e| e.to_string())
    }
}

fn copy(input: &mut dyn Read, offset: u64, sink: &mut dyn Sink) -> std::io::Result<()> {
    sink.begin(offset)?;
    let mut buffer = vec![0; 128 * 1024];
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }
        sink.write(&buffer[..read])?;
    }
}
