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

//! Standalone `moqui-capacity` controller binary (plan 01 §3.1, §6.1, IP-1.2).

use std::thread;
use std::time::Duration;

use moqui_kube::{reconcile_once, CapacityConfig, HttpKubeClient, KubeConfig};

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_owned())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let once = args.iter().any(|a| a == "--once");
    let context = args
        .windows(2)
        .find(|w| w[0] == "--context")
        .map(|w| w[1].as_str());

    let cfg = CapacityConfig {
        namespace: env_or("MOQUI_CAPACITY_NAMESPACE", "moqui-system"),
        lease_name: env_or("MOQUI_CAPACITY_LEASE", "moqui-capacity-leader"),
        holder_identity: env_or("HOSTNAME", "moqui-capacity-0"),
        lease_duration_secs: env_or("MOQUI_CAPACITY_LEASE_SECS", "15")
            .parse()
            .unwrap_or(15),
        heavy_slots: env_or("MOQUI_CAPACITY_HEAVY_SLOTS", "1").parse().unwrap_or(1),
        advertise_unlabeled_nodes: env_or("MOQUI_CAPACITY_ADVERTISE_UNLABELED", "true") == "true",
    };
    let poll_secs: u64 = env_or("MOQUI_CAPACITY_POLL_SECS", "5").parse().unwrap_or(5).max(1);

    let kube_cfg = match KubeConfig::detect(context) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("moqui-capacity: {e}");
            std::process::exit(1);
        }
    };
    let client = match HttpKubeClient::new(kube_cfg) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("moqui-capacity: {e}");
            std::process::exit(1);
        }
    };

    loop {
        let now_ms = jiff::Timestamp::now().as_millisecond();
        match reconcile_once(&client, &cfg, now_ms) {
            Ok(report) => {
                println!(
                    "moqui-capacity: leader={} nodes={} heavy_advertised={} taints_added={} taints_removed={} foreign_pvs={} gpu_nodes={}",
                    report.is_leader,
                    report.nodes_seen,
                    report.heavy_advertised.len(),
                    report.taints_added.len(),
                    report.taints_removed.len(),
                    report.foreign_pvs.len(),
                    report.gpu_nodes.len(),
                );
            }
            Err(e) => {
                eprintln!("moqui-capacity: reconcile error: {e}");
                if once {
                    std::process::exit(1);
                }
            }
        }
        if once {
            break;
        }
        thread::sleep(Duration::from_secs(poll_secs));
    }
}
