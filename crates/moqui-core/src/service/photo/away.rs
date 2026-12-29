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

//! A photo's blocks of metadata read in a process of their own ([`crate::apart`]): it is given the blocks and gives what they
//! say ([`super::details`]).

use std::io;
use std::time::Duration;

use moqui_helper::process::apart::Frames;
use serde_json::{json, Value as Json};

use super::details::{self, Details};
use super::parts::{Block, Parts, Role};
use super::Fault;
use crate::apart;

/// The work's name.
pub(crate) const APART: &str = "photo";
const TIME: Duration = Duration::from_secs(20);

pub(super) fn details(parts: Parts) -> Result<Details, Fault> {
    // where there is nothing to read, or only what this server writes, no process is started: many photos have none
    if !apart::on() || parts.says_nothing() {
        return details::read(parts.sides, parts.blocks);
    }
    let blocks: Vec<Json> = parts
        .blocks
        .iter()
        .map(|block| json!([block.role.name(), block.at, block.bytes.len()]))
        .collect();
    let args = json!({"sides": parts.sides, "blocks": blocks});
    let bytes = match parts.blocks.as_slice() {
        [one] => std::borrow::Cow::Borrowed(one.bytes.as_slice()),
        all => all.iter().flat_map(|block| &block.bytes).copied().collect(),
    };
    let failed = |failed: apart::Failed| Fault::Failed(failed.to_string());
    let answer = apart::read(APART, &args, &bytes, TIME, None)
        .and_then(|mut reading| reading.answer_while(&|| false))
        .map_err(failed)?;
    match answer {
        Ok(details) => serde_json::from_value(details).map_err(|_| failed(apart::Failed::Garbled)),
        Err(code) => Err(Fault::of_code(&code)),
    }
}

/// The other side: read the blocks in this process.
pub(crate) fn work_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    let mut rest = file;
    let mut blocks = Vec::new();
    for block in args["blocks"].as_array().into_iter().flatten() {
        let size = block[2].as_u64().and_then(|size| usize::try_from(size).ok());
        let taken = size.and_then(|size| rest.split_at_checked(size));
        let (Some(role), Some((bytes, after))) = (block[0].as_str().and_then(Role::named), taken) else {
            return apart::refuse(out, Fault::BadInput.code());
        };
        rest = after;
        blocks.push(Block {
            role,
            at: block[1].as_u64().unwrap_or(0),
            bytes: bytes.to_vec(),
        });
    }
    let sides = serde_json::from_value(args["sides"].clone()).unwrap_or(None);
    match details::read(sides, blocks) {
        Ok(details) => apart::answer(out, &json!(details)),
        Err(fault) => apart::refuse(out, fault.code()),
    }
}
