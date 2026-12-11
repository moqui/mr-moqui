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

//! The Constitution as resources: `moqui://constitution`, the document that applies to the caller (their active
//! organization's, else the global one) as an agent's prompt carries it, with the MCP agent's domain notes, in the
//! caller's locale; and `moqui://constitution/{ruleId}`, one rule with its notes, as the `rule` tool gives it.

use super::{Listed, MoquiUri, Read};
use crate::constitution::{locale, render, resolve};
use crate::mcp::tools::Ctx;

pub(super) fn listed() -> Vec<Listed> {
    vec![Listed {
        uri: "moqui://constitution".to_string(),
        name: "constitution".to_string(),
        title: "The Constitution".to_string(),
        description: "The shared guidance for people and agents that applies to you: its rules by id (C01), with the \
                      notes for this server's MCP agent"
            .to_string(),
        mime_type: "text/markdown".to_string(),
        last_modified: None,
    }]
}

pub(super) fn read(ctx: &Ctx<'_>, uri: &MoquiUri) -> Option<Read> {
    let resolved = match resolve::resolve(ctx.factory, resolve::Scope::ActiveOf(&ctx.user.user_id)) {
        Ok(resolved) => resolved,
        Err(diagnostics) => {
            tracing::error!(
                "the Constitution for {} could not be resolved: {}",
                ctx.user.user_id,
                diagnostics.join("; ")
            );
            return None;
        }
    };
    let requested = locale::normalize(&moqui_core::l10n::locale()).unwrap_or_else(|| "en".to_string());
    let domains = &ctx.agent.constitution_domains;
    match uri.segments.as_slice() {
        [] => {
            let rendered = render::prompt_section(&resolved.document, &requested, domains);
            Some(Read::markdown(format!(
                "# The Constitution\n\n{}",
                rendered.text.trim()
            )))
        }
        [rule] => render::rule_text(&resolved.document, &requested, domains, rule).map(Read::markdown),
        _ => None,
    }
}
