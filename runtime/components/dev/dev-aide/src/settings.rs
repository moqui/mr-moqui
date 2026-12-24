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

//! The dev-aide settings (plans/archive/design-dev-aide.md 16): the conf's `dev-aide` element, with what Settings stores over it as
//! instance preferences (plans/archive/Data-Model-Review.md M4, #23): the `moqui.server.InstancePreference` rows
//! `devaide.siteComponents` and `devaide.networkGit`, registered by the component's `data/DevAideSettingsData.xml`.

// hemp: dev-aide:outline/DevSettings
use std::path::PathBuf;
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;

use crate::container_run::agent::Limits;

pub const PREFERENCE: &str = "moqui.server.InstancePreference";

/// The `settingKey` prefix of a Dev AIDE preference.
pub const PREFIX: &str = "devaide.";

#[derive(Clone, Debug)]
pub struct Settings {
    /// The components the site owns, the first the default target of an extension. A root with none is upstream.
    pub site_components: Vec<String>,
    /// A team dev server (D19): network git commands off unless an admin enabled them.
    pub shared: bool,
    pub network_git: bool,
    /// The conf's default for a `DEV_AIDE` user's "Allow editing upstream components".
    pub allow_upstream_edits: bool,
    /// Whether a root that Settings says nothing of is developed here: every repository of a dev instance is, its
    /// components written in place, unless `developed-default` is false or the server is shared.
    pub developed_default: bool,
    pub git_command: String,
    pub git_read_timeout: Duration,
    pub git_network_timeout: Duration,
    /// A write may run hooks (pre-commit), so it has longer than a read.
    pub git_write_timeout: Duration,
    /// Text over this opens read only.
    pub max_edit_bytes: u64,
    /// The most bytes of a file that git marks generated (`linguist-generated`), which its generator writes whole: a
    /// command in a container brings it back, and a change set writes it.
    pub generated_max_bytes: u64,
    /// Roots the conf adds: (location, label).
    pub roots: Vec<(PathBuf, String)>,
    /// Paths left out of every root, as written (`runtime/db/**`).
    pub excludes: Vec<String>,
    /// A run in a job's image (local_run.rs): its memory, processes, time and how many a user may have going.
    pub local_run_memory_mb: i64,
    pub local_run_pids: i64,
    pub local_run_timeout_minutes: u64,
    pub local_run_limit: usize,
    pub local_run_copy_mb: u64,
    /// An agent's specs and commands in a container (container_run/agent.rs): `true`, `false`, or empty for on but on a
    /// shared server; the image; and the limits.
    pub agent_container: String,
    pub agent_image: String,
    pub(crate) agent_run: Limits,
    /// Those of an agent's builds (container_run/build.rs), as many at once as there are build slots, and what the `target`
    /// of one may take.
    pub(crate) agent_build: Limits,
    pub agent_build_target_mb: u64,
}

impl Settings {
    /// The settings of `factory`, with the stored ones when `facade` is given.
    #[must_use]
    pub fn of(factory: &ExecutionContextFactory, facade: Option<&EntityFacade>) -> Self {
        let attr = |name: &str| factory.conf_setting("dev-aide", name);
        let list = |text: &str| -> Vec<String> {
            text.split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        };
        let seconds = |name: &str, default: u64| Duration::from_secs(attr(name).parse().unwrap_or(default));
        let agent_disk_mb = attr("agent-run-disk-mb").parse().unwrap_or(4096);
        let mut settings = Self {
            site_components: list(&attr("site-component")),
            shared: attr("shared") == "true",
            network_git: false,
            allow_upstream_edits: attr("allow-upstream-edits") == "true",
            developed_default: match attr("developed-default").as_str() {
                "" => attr("shared") != "true",
                value => value == "true",
            },
            git_command: Some(attr("git-command"))
                .filter(|command| !command.is_empty())
                .unwrap_or_else(|| "git".into()),
            git_read_timeout: seconds("git-read-timeout-seconds", 15),
            git_network_timeout: seconds("git-network-timeout-seconds", 300),
            git_write_timeout: seconds("git-write-timeout-seconds", 120),
            max_edit_bytes: attr("max-edit-bytes").parse().unwrap_or(2_097_152),
            generated_max_bytes: attr("generated-max-bytes").parse().unwrap_or(16_777_216),
            roots: Vec::new(),
            excludes: Vec::new(),
            local_run_memory_mb: attr("local-run-memory-mb").parse().unwrap_or(4096),
            local_run_pids: attr("local-run-pids").parse().unwrap_or(1024),
            local_run_timeout_minutes: attr("local-run-timeout-minutes").parse().unwrap_or(60),
            local_run_limit: attr("local-run-limit").parse().unwrap_or(2),
            local_run_copy_mb: attr("local-run-copy-mb").parse().unwrap_or(1024),
            agent_container: attr("agent-container"),
            agent_image: attr("agent-image"),
            agent_run: Limits {
                memory_mb: attr("agent-run-memory-mb").parse().unwrap_or(4096),
                cpus: attr("agent-run-cpus").parse().unwrap_or(4.0),
                pids: attr("agent-run-pids").parse().unwrap_or(1024),
                timeout_minutes: attr("agent-run-timeout-minutes").parse().unwrap_or(10),
                disk_mb: agent_disk_mb,
                at_once: attr("agent-run-limit").parse().unwrap_or(4),
            },
            agent_build: Limits {
                memory_mb: attr("agent-build-memory-mb").parse().unwrap_or(16384),
                cpus: attr("agent-build-cpus").parse().unwrap_or(8.0),
                pids: attr("agent-build-pids").parse().unwrap_or(4096),
                timeout_minutes: attr("agent-build-timeout-minutes").parse().unwrap_or(60),
                disk_mb: agent_disk_mb,
                at_once: attr("agent-build-slots").parse().unwrap_or(2),
            },
            agent_build_target_mb: attr("agent-build-target-mb").parse().unwrap_or(81920),
        };
        if let Ok(conf) = MNode::parse_shared("moqui-conf", &factory.conf_text()) {
            for element in conf.named_iter("dev-aide") {
                for root in element.named_iter("root") {
                    if let Some(location) = root.attribute("location").filter(|location| !location.is_empty()) {
                        let label = root.attribute("label").unwrap_or_default();
                        settings.roots.push((PathBuf::from(location), label));
                    }
                }
                for exclude in element.named_iter("exclude") {
                    settings
                        .excludes
                        .extend(exclude.attribute("pattern").filter(|pattern| !pattern.is_empty()));
                }
            }
        }
        if let Some(facade) = facade {
            if let Some(stored) = stored(facade, "siteComponents") {
                settings.site_components = list(&stored);
            }
            settings.network_git = stored(facade, "networkGit").as_deref() == Some("Y");
        }
        settings
    }

    /// What a build slot may take.
    pub(crate) fn agent_build_target_bytes(&self) -> u64 {
        self.agent_build_target_mb.saturating_mul(1024 * 1024)
    }

    /// The component an extension goes in by default, when there is one.
    #[must_use]
    pub fn default_site(&self) -> Option<&str> {
        self.site_components.first().map(String::as_str)
    }
}

/// A stored Dev AIDE preference (`siteComponents`, `networkGit`): its value, `None` when unset or empty.
#[must_use]
pub fn stored(facade: &EntityFacade, name: &str) -> Option<String> {
    let row = facade
        .find(PREFERENCE)
        .ok()?
        .eq("settingKey", Value::string(format!("{PREFIX}{name}")))
        .disable_authz()
        .one()
        .ok()??;
    row.get("preferenceValue")
        .map(moqui_lib::object::to_plain_string)
        .filter(|value| !value.is_empty())
}

/// Store a Dev AIDE preference with who changed it and when (the audit log keeps each value).
///
/// # Errors
///
/// The write failing.
pub fn store(facade: &EntityFacade, name: &str, value: &str) -> Result<(), moqui_lib::error::Error> {
    let mut row = facade.make_value(PREFERENCE)?;
    row.set("settingKey", Value::string(format!("{PREFIX}{name}")));
    row.set("preferenceValue", Value::string(value));
    if let Some(user_id) = moqui_core::user::current_user_id().ok().flatten() {
        row.set("changedByUserId", Value::string(user_id));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX));
    row.set("changedDate", moqui_core::user::stamp_value(now));
    row.create_or_update(facade)
}

#[cfg(test)]
mod tests {
    /// A build slot holds the debug build of every crate's tests, which took 42,935 MB in an empty target (2026-12-18), with
    /// room for `./moq test-framework`'s build of `moqui` and its scratch runtimes; the conf says the same as the default.
    #[test]
    fn a_build_slot_holds_the_frameworks_tests() {
        let ec = moqui_core::context::ExecutionContextFactory::test_context();
        let settings = super::Settings::of(ec.factory(), None);
        assert!(
            settings.agent_build_target_mb >= 42_935 * 3 / 2,
            "{}",
            settings.agent_build_target_mb
        );
        let conf = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/MoquiConf.xml")).unwrap();
        assert!(
            conf.contains(&format!("agent-build-target-mb=\"{}\"", settings.agent_build_target_mb)),
            "MoquiConf.xml's agent-build-target-mb is the default"
        );
        let xsd = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../base/framework/xsd/mr-moqui-conf.xsd"
        );
        let xsd = std::fs::read_to_string(xsd).unwrap();
        let declared = format!(
            "<xs:attribute name=\"agent-build-target-mb\" type=\"xs:string\" default=\"{}\">",
            settings.agent_build_target_mb
        );
        assert!(xsd.contains(&declared), "the conf schema's default is the same");
    }
}
