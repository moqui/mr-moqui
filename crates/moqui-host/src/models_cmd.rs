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

//! `moqui models list|fetch <id>|verify [<id>]|remove <id>|hardware` (plans/archive/Machine-Learning.md §2.3, "How
//! catalog models arrive", §2.4 "Detection"): the built-in engine's catalog and store from the command line, as
//! System's Built-in page does them, with no server running. The runtime's conf and components are read as `moqui conf
//! env` reads them (the `ml` element, each component's `ml/catalog.json`); downloads go through the same outbound HTTP
//! client and store as the server's (moqui-llm `local::models`). In builds with the `ml` feature. `hardware` is this
//! machine's detection (moqui-ml-meta's) with what the engine's helper says of itself: the helper `ml@helper` chooses
//! is started and its hello read (what it was built with, the GPUs it opened); without one found, the detection alone,
//! as a CPU helper would have it (plans/archive/ML-Helper.md §2.1).

use moqui_lib::error::Error;

/// `moqui models <subcommand>`.
///
/// # Errors
///
/// An unknown subcommand, a model that is not in a catalog, a fetch or check that failed, or a build without `ml`.
pub fn dispatch(args: &[String]) -> Result<(), Error> {
    #[cfg(feature = "ml")]
    {
        built_in::dispatch(args)
    }
    #[cfg(not(feature = "ml"))]
    {
        let _ = args;
        Err(Error::new(
            "moqui models is not built into this host: the built-in engine is in the Enterprise, Maximal and Debug \
             packages (the ml feature)",
        ))
    }
}

#[cfg(feature = "ml")]
mod built_in {
    use std::io::Write;

    use moqui_lib::error::Error;
    use moqui_llm::local::models::moqui_ml_meta::catalog::{Catalog, CatalogEntry};
    use moqui_llm::local::models::moqui_ml_meta::device::DeviceKind;
    use moqui_llm::local::models::moqui_ml_meta::hardware::Hardware;
    use moqui_llm::local::models::moqui_ml_meta::store::{mib, sha256_file, Progress, Status, Store};
    use moqui_llm::local::models::moqui_ml_proto::types::DownloadPolicy;
    use moqui_llm::local::models::{HttpFetch, MlSettings, Sources, SCRIPTS_SCRATCH};
    use moqui_llm::local::{engine, remote};

    /// The runtime's settings, catalog and store.
    struct Models {
        settings: MlSettings,
        catalog: Catalog,
        store: Store,
    }

    fn models() -> Result<Models, Error> {
        let (runtime, framework) = crate::runtime_framework_dirs();
        let env_path = runtime.join(".env");
        if env_path.is_file() {
            moqui_lib::env::load_dotenv_file(&env_path)?;
        }
        let components = moqui_core::context::discover_components(&runtime, &framework)?;
        let dirs: Vec<std::path::PathBuf> = components.iter().map(|info| info.location.clone()).collect();
        let (conf, _) = match moqui_core::context::merge_component_confs_with(&framework, &runtime, &dirs, false)? {
            Some(merged) => merged,
            None => moqui_core::context::load_merged_conf_with(&framework, &runtime)?,
        };
        let ml = conf.first_named("ml");
        let settings = MlSettings::read(&runtime, |name| {
            ml.as_ref().and_then(|node| node.attribute(name)).unwrap_or_default()
        });
        let named: Vec<(String, std::path::PathBuf)> = components
            .iter()
            .map(|info| (info.name.clone(), info.location.clone()))
            .collect();
        let sources = Sources::new(&framework, &named, runtime.join(SCRIPTS_SCRATCH));
        let catalog = sources.catalog(&settings);
        for problem in &catalog.problems {
            eprintln!("skipped: {problem}");
        }
        let store = settings.store();
        Ok(Models {
            settings,
            catalog,
            store,
        })
    }

    pub(super) fn dispatch(args: &[String]) -> Result<(), Error> {
        let usage = || crate::usage::command_usage("models");
        match args {
            [sub] if sub == "list" => list(&models()?),
            [sub, id] if sub == "fetch" => fetch(&models()?, id, false),
            [sub, id, flag] if sub == "fetch" && flag == "--vision" => fetch(&models()?, id, true),
            [sub, rest @ ..] if sub == "verify" && rest.len() <= 2 => {
                let remove = rest.iter().any(|arg| arg == "--remove");
                let ids: Vec<&String> = rest.iter().filter(|arg| *arg != "--remove").collect();
                match ids.as_slice() {
                    [] => verify(&models()?, None, remove),
                    [id] if !id.starts_with('-') => verify(&models()?, Some(id), remove),
                    _ => Err(usage()),
                }
            }
            [sub, id] if sub == "remove" => remove(&models()?, id),
            [sub] if sub == "hardware" => {
                print!("{}", hardware_text(&hardware(&models()?.settings)));
                Ok(())
            }
            [sub, flag] if sub == "hardware" && flag == "--json" => {
                let found = hardware(&models()?.settings);
                let json = serde_json::to_string_pretty(&found).map_err(|e| Error::new(e.to_string()))?;
                println!("{json}");
                Ok(())
            }
            _ => Err(usage()),
        }
    }

    /// The hardware with the hello of the helper `ml@helper` chooses (started and asked); the detection alone, said
    /// on standard error, when none answers.
    fn hardware(settings: &MlSettings) -> Hardware {
        let chosen = chosen_with_hello(settings, "this machine's hardware alone is shown");
        remote::hardware_of(chosen.hello.as_ref())
    }

    /// The helper `ml@helper` chooses with its hello: `choose` probes only a GPU helper, so the CPU helper it falls back
    /// to (Metal's on a Mac) is started and asked here; `None` when it does not answer, said on standard error with
    /// `instead`.
    fn chosen_with_hello(settings: &MlSettings, instead: &str) -> remote::Chosen {
        let mut chosen = remote::choose(&settings.helper);
        if chosen.hello.is_none() {
            match remote::probe(&chosen.program) {
                Ok(hello) => chosen.hello = Some(hello),
                Err(why) => eprintln!(
                    "the engine's helper {} did not answer ({why}): {instead}",
                    chosen.program
                ),
            }
        }
        // a GPU that is not discrete as its probe against the CPU decided, which a hello does not say
        if let Some(hello) = chosen.hello.as_mut() {
            let (runtime, _) = crate::runtime_framework_dirs();
            if let Some(kernels) = remote::kernel_cache(&settings.models_location, &runtime) {
                remote::take_recorded_probes(hello, &kernels);
            }
        }
        chosen
    }

    fn entry<'a>(models: &'a Models, id: &str) -> Result<&'a CatalogEntry, Error> {
        models.catalog.get(id).ok_or_else(|| {
            Error::new(format!(
                "no catalog model {id}: `moqui models list` shows the models of this runtime's catalogs"
            ))
        })
    }

    fn state(status: Status) -> String {
        match status {
            Status::Present => "present".to_string(),
            Status::Missing => "missing".to_string(),
            Status::Partial { have, need } => format!("partial ({} of {})", mib(have), mib(need)),
        }
    }

    fn list(models: &Models) -> Result<(), Error> {
        let mut out = format!(
            "Models in {} (ml@download {})\n",
            models.store.location().display(),
            models.settings.download_text()
        );
        if models.catalog.models.is_empty() {
            out.push_str("No catalog model: no component of this runtime has an ml/catalog.json that reads.\n");
        } else {
            out.push_str(&format!(
                "{:<32} {:<9} {:>12}  {:<10} LICENCE\n",
                "ID", "MODE", "SIZE", "STATE"
            ));
            for entry in &models.catalog.models {
                out.push_str(&format!(
                    "{:<32} {:<9} {:>12}  {:<10} {} / {}\n",
                    entry.id,
                    entry.mode.name(),
                    mib(entry.download_bytes()),
                    state(models.store.status(entry)),
                    entry.licence.code,
                    entry.licence.weights
                ));
                if let Some(tower) = entry.of_vision() {
                    out.push_str(&format!(
                        "{:<32} {:<9} {:>12}  {:<10} optional, to see images: fetch --vision\n",
                        "",
                        "+ vision",
                        mib(tower.download_bytes()),
                        state(models.store.status(&tower))
                    ));
                }
            }
        }
        out.push_str(&families(models));
        let others: Vec<String> = models
            .store
            .list()
            .into_iter()
            .filter(|installed| models.catalog.get(&installed.id).is_none())
            .map(|installed| format!("{} ({})", installed.id, mib(installed.bytes)))
            .collect();
        if !others.is_empty() {
            out.push_str(&format!("In the store, in no catalog: {}\n", others.join(", ")));
        }
        print!("{out}");
        Ok(())
    }

    /// The catalog's families (plans/archive/ML-Helper.md §2.2, H-6), each variant with its devices, and what a binding
    /// of the family would open here with nothing loaded: on the GPU the helper `ml@helper` chooses reports (started
    /// and asked, the CPU helper too: on a Mac it computes on Metal), else on the CPU.
    fn families(models: &Models) -> String {
        let mut names: Vec<&str> = models
            .catalog
            .models
            .iter()
            .filter_map(|m| m.family.as_deref())
            .collect();
        names.dedup();
        if names.is_empty() {
            return String::new();
        }
        let chosen = chosen_with_hello(&models.settings, "each family is shown on the CPU");
        let gpu = chosen.hello.as_ref().and_then(|hello| {
            let kind = match models.settings.device {
                DeviceKind::Cpu => return None,
                kind => kind,
            };
            // auto passes over an integrated GPU unless it won its probe against the CPU (the record's, taken above),
            // as the helper's own auto does
            hello.devices.iter().find(|d| {
                d.kind.known().is_some_and(|k| {
                    k != DeviceKind::Cpu
                        && (k == kind
                            || (kind == DeviceKind::Auto && (d.integrated != Some(true) || d.beats_cpu == Some(true))))
                })
            })
        });
        let mut out =
            String::from("Families (a binding may name one; each session opens the variant it resolves to):\n");
        let mut seen = Vec::new();
        for name in names {
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
            let members = models.catalog.family(name);
            let variants: Vec<String> = members
                .iter()
                .map(|m| {
                    let devices: Vec<&str> = m
                        .devices
                        .iter()
                        .map(|d| match d {
                            moqui_llm::local::models::moqui_ml_meta::catalog::DeviceHint::Gpu => "gpu",
                            moqui_llm::local::models::moqui_ml_meta::catalog::DeviceHint::Cpu => "cpu",
                        })
                        .collect();
                    let devices = if devices.is_empty() {
                        "cpu, gpu".to_string()
                    } else {
                        devices.join(", ")
                    };
                    format!("{} ({devices})", m.id)
                })
                .collect();
            let here = match engine::family_choice(&members, &models.store, gpu) {
                Some((entry, device)) => format!("{} on {}", entry.id, device.name()),
                None => "none (no variant is downloaded)".to_string(),
            };
            out.push_str(&format!("  {name}: {}; here: {here}\n", variants.join(", ")));
        }
        out
    }

    /// Downloads model `id`, or with `vision` its vision tower alone.
    fn fetch(models: &Models, id: &str, vision: bool) -> Result<(), Error> {
        let model = entry(models, id)?;
        let tower = model.of_vision();
        let entry = match (vision, &tower) {
            (false, _) => model,
            (true, Some(tower)) => tower,
            (true, None) => {
                return Err(Error::new(format!(
                    "{id} has no vision file in the catalog: it reads text only"
                )))
            }
        };
        if let Some(why) = &models.settings.download_refusal {
            return Err(Error::new(format!("nothing is downloaded: {why}")));
        }
        if models.settings.download == DownloadPolicy::Never {
            return Err(Error::new(format!(
                "ml@download is never on this runtime (air-gapped): copy the files of {id} into {}, then `moqui models \
                 verify {id}`",
                models.store.location().join(id).display()
            )));
        }
        let mut err = std::io::stderr();
        let _ = writeln!(err, "{} ({}): {}", entry.name, entry.id, mib(entry.download_bytes()));
        let _ = writeln!(
            err,
            "Licence: {} (code), {} (weights)",
            entry.licence.code, entry.licence.weights
        );
        let _ = writeln!(err, "Attribution: {}", entry.attribution);
        if let Some(notice) = &entry.notice {
            let _ = writeln!(err, "Notice: {notice}");
        }
        if let (Some(repository), Some(revision)) = (&entry.repository, &entry.revision) {
            let mirror = models.settings.download_mirror();
            let by = mirror.map(|mirror| format!(", by {mirror}")).unwrap_or_default();
            let _ = writeln!(err, "From: {repository} at {revision}{by}");
        }
        let mut shown: Option<(String, u64)> = None;
        let mut progress = |progress: &Progress| {
            let percent = progress
                .done
                .saturating_mul(100)
                .checked_div(progress.total)
                .unwrap_or(100);
            let step = percent / 5;
            if shown.as_ref() != Some(&(progress.file.clone(), step)) {
                shown = Some((progress.file.clone(), step));
                let _ = writeln!(
                    std::io::stderr(),
                    "{percent:>3}%  {} of {}  {}",
                    mib(progress.done),
                    mib(progress.total),
                    progress.file
                );
            }
            true
        };
        models
            .store
            .fetch(entry, &HttpFetch::default(), &mut progress)
            .map_err(|error| Error::new(error.to_string()))?;
        println!("{id}: downloaded to {}", models.store.location().join(id).display());
        if let Some(tower) = tower.filter(|tower| !vision && models.store.status(tower) != Status::Present) {
            println!(
                "To have it see images too: moqui models fetch {id} --vision ({})",
                mib(tower.download_bytes())
            );
        }
        Ok(())
    }

    /// What is wrong with `entry`'s files in the store, each named with why; nothing is changed.
    fn check(models: &Models, entry: &CatalogEntry) -> Result<Vec<String>, Error> {
        let mut problems = Vec::new();
        // the vision tower is checked where it is here
        let tower = entry.of_vision();
        let tower = tower
            .iter()
            .filter(|tower| models.store.status(tower) != Status::Missing);
        for file in entry.files.iter().chain(tower.flat_map(|tower| &tower.files)) {
            let path = models
                .store
                .file_path(&entry.id, &file.path)
                .map_err(|error| Error::new(error.to_string()))?;
            match std::fs::metadata(&path) {
                Err(_) => problems.push(format!("{}: missing", file.path)),
                Ok(meta) if meta.len() != file.size => problems.push(format!(
                    "{}: {} bytes, the catalog says {}",
                    file.path,
                    meta.len(),
                    file.size
                )),
                Ok(_) => {
                    let actual = sha256_file(&path).map_err(|error| Error::new(error.to_string()))?;
                    if actual != file.sha256 {
                        problems.push(format!(
                            "{}: SHA-256 {actual} is not the catalog's {}",
                            file.path, file.sha256
                        ));
                    }
                }
            }
        }
        Ok(problems)
    }

    fn verify(models: &Models, id: Option<&str>, remove: bool) -> Result<(), Error> {
        let entries: Vec<&CatalogEntry> = match id {
            Some(id) => vec![entry(models, id)?],
            None => models
                .catalog
                .models
                .iter()
                .filter(|entry| models.store.status(entry) != Status::Missing)
                .collect(),
        };
        if entries.is_empty() {
            println!("No catalog model has files in {}", models.store.location().display());
            return Ok(());
        }
        let mut failed = 0;
        for entry in entries {
            if remove {
                // the store's verify removes each file that does not match
                match models.store.verify(entry) {
                    Ok(()) => println!("{}: ok", entry.id),
                    Err(error) => {
                        failed += 1;
                        println!("{}: {error}", entry.id);
                    }
                }
                continue;
            }
            let problems = check(models, entry)?;
            if problems.is_empty() {
                println!("{}: ok", entry.id);
            } else {
                failed += 1;
                println!("{}: does not verify; {}", entry.id, problems.join("; "));
            }
        }
        if failed > 0 {
            return Err(Error::new(if remove {
                format!("{failed} model(s) did not verify; the files that did not match were removed")
            } else {
                format!(
                    "{failed} model(s) did not verify (nothing was changed; --remove removes the files that do not match, \
                     and `moqui models fetch` gets them again)"
                )
            }));
        }
        Ok(())
    }

    fn remove(models: &Models, id: &str) -> Result<(), Error> {
        let dir = models
            .store
            .model_dir(id)
            .map_err(|error| Error::new(error.to_string()))?;
        if !dir.exists() {
            println!("{id}: not in {}", models.store.location().display());
            return Ok(());
        }
        models.store.remove(id).map_err(|error| Error::new(error.to_string()))?;
        println!("{id}: removed {}", dir.display());
        Ok(())
    }

    fn gib(bytes: Option<u64>) -> String {
        bytes.map_or_else(
            || "unknown".to_string(),
            |b| format!("{:.1} GiB", b as f64 / (1u64 << 30) as f64),
        )
    }

    /// The hardware report as lines of text.
    pub(super) fn hardware_text(found: &Hardware) -> String {
        let cpu = &found.cpu;
        let mut out = format!("System: {} {}\n", found.os, found.arch);
        out.push_str(&format!(
            "CPU: {}, {} physical and {} logical cores\n",
            cpu.model.as_deref().unwrap_or("unknown model"),
            cpu.physical_cores.map_or_else(|| "?".to_string(), |n| n.to_string()),
            cpu.logical_cores
        ));
        if !cpu.features.is_empty() {
            out.push_str(&format!("CPU features: {}\n", cpu.features.join(", ")));
        }
        out.push_str(&format!(
            "Memory: {} total, {} available\n",
            gib(found.memory.total_bytes),
            gib(found.memory.available_bytes)
        ));
        if found.gpus.is_empty() {
            out.push_str("GPU: none found\n");
        }
        for gpu in &found.gpus {
            let vendor = serde_json::to_value(gpu.vendor)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default();
            out.push_str(&format!(
                "GPU: {} ({vendor}), {} total, {} free, {} by this build (from {})\n",
                gpu.name,
                gib(gpu.total_bytes),
                gib(gpu.free_bytes),
                if gpu.used { "used" } else { "not used" },
                gpu.source
            ));
        }
        out.push_str(&format!("Built with: {}\n", found.built_with.join(", ")));
        for hint in &found.hints {
            out.push_str(&format!("Note: {hint}\n"));
        }
        out
    }
}
