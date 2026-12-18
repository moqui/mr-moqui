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

//! The daily retention (`expire#RunData`) without a container: the log chunks an ended job left.

use moqui_core::entity::EntityValue;
use moqui_core::user::stamp_value;
use moqui_lib::object::Value;

use super::super::{field, now_millis, JOB_RUN, LOG_CHUNK};
use super::expire;
use crate::server::tests::{fixture_with, Fixture};

fn row(fixture: &Fixture, entity: &str, fields: &[(&str, Value)]) {
    let mut row = EntityValue::make(&fixture.entity, entity).unwrap();
    for (name, value) in fields {
        row.set(*name, value.clone());
    }
    row.create(&fixture.entity).unwrap();
}

fn s(text: &str) -> Value {
    Value::string(text)
}

#[test]
fn the_chunks_an_ended_job_left_become_its_log() {
    let fixture = fixture_with("ci-stale-chunks", moqui_core::context::framework_dir(), "");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let now = now_millis();
    let ended = now - 2 * 60 * 60 * 1000;
    // an ended job two hours ago, one that ended a minute ago and one still running, each with a chunk as old
    for (job, status, finished) in [
        ("J_OLD", "failure", Some(ended)),
        ("J_NEW", "success", Some(now - 60_000)),
        ("J_RUN", "running", None),
    ] {
        row(
            &fixture,
            JOB_RUN,
            &[
                ("gitJobRunId", s(job)),
                ("pipelineRunId", s("R1")),
                ("repositoryId", s("app")),
                ("jobName", s(job)),
                ("attempt", Value::I64(1)),
                ("statusId", super::super::status_value(super::super::JOB_RUN, status)),
                ("nextChunkSeq", Value::I64(2)),
                ("startedDate", stamp_value(ended)),
                ("finishedDate", finished.map_or(Value::Null, stamp_value)),
            ],
        );
        row(
            &fixture,
            LOG_CHUNK,
            &[
                ("gitJobRunId", s(job)),
                ("chunkSeq", Value::I64(1)),
                ("stepSeq", Value::I64(1)),
                ("byteOffset", Value::I64(0)),
                ("chunkText", s("a line of the log\n")),
                ("createdDate", stamp_value(ended)),
            ],
        );
    }
    let expired = expire(&fixture.entity, now).unwrap();
    assert_eq!(expired.chunks, 1, "{expired:?}");
    let job = |id: &str| {
        fixture
            .entity
            .find(JOB_RUN)
            .unwrap()
            .eq("gitJobRunId", s(id))
            .one()
            .unwrap()
            .unwrap()
    };
    let chunks = |id: &str| {
        fixture
            .entity
            .find(LOG_CHUNK)
            .unwrap()
            .eq("gitJobRunId", s(id))
            .list()
            .unwrap()
            .len()
    };
    assert!(
        field(&job("J_OLD"), "logBlobId").is_some(),
        "the old job's log is a blob"
    );
    assert_eq!(chunks("J_OLD"), 0);
    for id in ["J_NEW", "J_RUN"] {
        assert!(field(&job(id), "logBlobId").is_none(), "{id}");
        assert_eq!(chunks(id), 1, "{id}");
    }
}
