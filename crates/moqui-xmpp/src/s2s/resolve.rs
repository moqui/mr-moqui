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

//! Where a remote domain's server is (RFC 6120 §3.2, XEP-0368): its `_xmpps-server._tcp` records first (direct TLS),
//! then its `_xmpp-server._tcp` records (STARTTLS), each by priority and then weight (RFC 2782), and with neither the
//! domain itself on 5269. The lookups are the host's ([`Resolver`]); a target's A and AAAA records are looked up as it
//! is connected to ([`super::Connector`]).

use std::future::Future;
use std::pin::Pin;

/// The port of a domain with no SRV records (RFC 6120 §3.2.2).
pub const DEFAULT_PORT: u16 = 5269;

/// An SRV record (RFC 2782).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Srv {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    /// The target host; `.` says the service is not offered.
    pub target: String,
}

/// The SRV lookups, which the host makes (moqui-xmpp has no DNS client).
pub trait Resolver: Send + Sync {
    /// The SRV records of `name` (`_xmpp-server._tcp.example.com`); none when it has none.
    fn srv<'a>(&'a self, name: &'a str) -> Pin<Box<dyn Future<Output = Result<Vec<Srv>, String>> + Send + 'a>>;
}

/// A host and port to try, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    /// TLS at once (XEP-0368, ALPN `xmpp-server`) rather than STARTTLS.
    pub direct_tls: bool,
}

/// The targets of `domain` in the order to try them. `random(n)` is a number below `n` (the weighted pick).
pub async fn targets(
    resolver: &dyn Resolver,
    domain: &str,
    random: &mut (dyn FnMut(u32) -> u32 + Send),
) -> Vec<Target> {
    let direct = lookup(resolver, &format!("_xmpps-server._tcp.{domain}")).await;
    let starttls = lookup(resolver, &format!("_xmpp-server._tcp.{domain}")).await;
    if direct.is_empty() && starttls.is_empty() {
        return vec![Target {
            host: domain.to_string(),
            port: DEFAULT_PORT,
            direct_tls: false,
        }];
    }
    let mut targets = Vec::new();
    for (records, direct_tls) in [(direct, true), (starttls, false)] {
        // a lone "." says the service is not offered (RFC 2782)
        if records.len() == 1 && is_none(&records[0].target) {
            continue;
        }
        for record in order(records, random) {
            if is_none(&record.target) {
                continue;
            }
            targets.push(Target {
                host: record.target.trim_end_matches('.').to_string(),
                port: record.port,
                direct_tls,
            });
        }
    }
    targets
}

/// A lookup's records; a failed lookup has none, as when there are no records (RFC 6120 §3.2.1).
async fn lookup(resolver: &dyn Resolver, name: &str) -> Vec<Srv> {
    match resolver.srv(name).await {
        Ok(records) => records,
        Err(err) => {
            tracing::debug!("XMPP s2s: the SRV lookup of {name} failed: {err}");
            Vec::new()
        }
    }
}

fn is_none(target: &str) -> bool {
    target.trim_end_matches('.').is_empty()
}

/// Records by priority, lowest first, and within a priority by RFC 2782's weighted pick.
pub fn order(mut records: Vec<Srv>, random: &mut (dyn FnMut(u32) -> u32 + Send)) -> Vec<Srv> {
    records.sort_by_key(|record| record.priority);
    let mut ordered = Vec::with_capacity(records.len());
    while !records.is_empty() {
        let priority = records[0].priority;
        let same = records.iter().take_while(|record| record.priority == priority).count();
        let mut group: Vec<Srv> = records.drain(..same).collect();
        // the weight-0 records first, so each has a small chance to be picked (RFC 2782)
        group.sort_by_key(|record| record.weight != 0);
        while !group.is_empty() {
            let total: u32 = group.iter().map(|record| u32::from(record.weight)).sum();
            let pick = random(total + 1);
            let mut sum = 0_u32;
            let mut chosen = group.len() - 1;
            for (index, record) in group.iter().enumerate() {
                sum += u32::from(record.weight);
                if sum >= pick {
                    chosen = index;
                    break;
                }
            }
            ordered.push(group.remove(chosen));
        }
    }
    ordered
}

/// A random number below `n`, for [`targets`].
pub fn random_below(n: u32) -> u32 {
    if n <= 1 {
        return 0;
    }
    let mut bytes = [0_u8; 4];
    if getrandom::fill(&mut bytes).is_err() {
        return 0;
    }
    u32::from_le_bytes(bytes) % n
}
