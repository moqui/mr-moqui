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

use super::*;

#[test]
fn a_fence_nests_lifts_and_keeps_what_it_refused() {
    assert!(!active());
    assert!(check_write("moqui.basic.Enumeration", "create").is_ok());
    let outer = enter("tool data");
    assert!(active());
    assert_eq!(label().as_deref(), Some("tool data"));
    let refused = check_write("moqui.basic.Enumeration", "create").unwrap_err();
    assert!(is_fence_error(&refused), "{refused}");
    assert!(
        refused.message().contains("create of moqui.basic.Enumeration"),
        "{refused}"
    );
    assert!(refused.message().contains("tool data"), "{refused}");
    assert!(check_write("moqui.agent.AgentRunEvent", "create").is_ok());
    assert!(check_write("moqui.llm.LlmCall", "create").is_ok());
    // the agent's configuration and the user's decisions are not run bookkeeping
    for entity in [
        "moqui.agent.AgentApproval",
        "moqui.agent.AgentToolPolicy",
        "moqui.agent.AgentMemory",
        "moqui.llm.LlmEndpoint",
    ] {
        assert!(check_write(entity, "update").is_err(), "{entity}");
    }
    assert!(check_write("moqui.entity.SequenceValueItem", "update").is_ok());
    assert!(check_write("moqui.agentx.Other", "create").is_err());
    {
        let lifted = lift();
        assert!(!active());
        assert!(check_effect(Effect::Mail, "send#EmailTemplate").is_ok());
        {
            let inner = enter("render /apps/x");
            assert!(check_effect(Effect::AsyncCall, "a#B").is_err());
            assert_eq!(inner.violations().len(), 1);
        }
        assert!(!active());
        drop(lifted);
    }
    assert!(active());
    assert_eq!(
        outer.violations(),
        vec![
            Violation::Write {
                entity: "moqui.basic.Enumeration".to_string(),
                operation: "create".to_string()
            },
            Violation::Write {
                entity: "moqui.agent.AgentApproval".to_string(),
                operation: "update".to_string()
            },
            Violation::Write {
                entity: "moqui.agent.AgentToolPolicy".to_string(),
                operation: "update".to_string()
            },
            Violation::Write {
                entity: "moqui.agent.AgentMemory".to_string(),
                operation: "update".to_string()
            },
            Violation::Write {
                entity: "moqui.llm.LlmEndpoint".to_string(),
                operation: "update".to_string()
            },
            Violation::Write {
                entity: "moqui.agentx.Other".to_string(),
                operation: "create".to_string()
            },
        ]
    );
    drop(outer);
    assert!(!active());
}

#[test]
fn a_sim_preview_writes_entities_and_refuses_every_effect_through_a_lift() {
    let guard = enter_sim("the preview of approval A1");
    assert!(active());
    assert!(
        check_write("moqui.basic.Enumeration", "create").is_ok(),
        "into the overlay"
    );
    assert!(
        check_write("moqui.agent.AgentApproval", "update").is_err(),
        "the agent's records stay real"
    );
    assert!(
        check_write("moqui.entity.SequenceValueItem", "update").is_err(),
        "a sequence bank stays real"
    );
    assert!(check_effect(Effect::AsyncCall, "a#B").is_ok(), "sim skips it");
    {
        // an approved transition inside the preview's render: the read fence lifts, the sim fence stays
        let _render = enter("render /apps/x");
        assert!(check_write("moqui.basic.Enumeration", "update").is_err());
        let _lifted = lift();
        assert!(check_write("moqui.basic.Enumeration", "update").is_ok());
        for effect in [
            Effect::Resource,
            Effect::Notify,
            Effect::Mail,
            Effect::RemoteCall,
            Effect::Print,
        ] {
            let refused = check_effect(effect, "x").unwrap_err();
            assert!(refused.message().contains("writes only to the sim"), "{refused}");
        }
        assert!(check_sql("delete from enumeration").is_err());
    }
    assert_eq!(guard.violations().len(), 8, "{:?}", guard.violations());
    drop(guard);
    assert!(!active());
    // the read fence refuses the new effects as well
    let read = enter("tool read_thing");
    assert!(check_effect(Effect::Resource, "runtime://x").is_err());
    assert!(check_effect(Effect::Notify, "Topic").is_err());
    assert_eq!(read.violations().len(), 2);
}

#[test]
fn only_a_plain_query_is_run_under_the_fence() {
    assert!(check_sql("DELETE FROM x").is_ok(), "not fenced");
    let guard = enter("tool data");
    for query in [
        "SELECT * FROM moqui_basic_enumeration",
        "with t as (select 1) select * from t",
        "EXPLAIN SELECT 1",
        "show search_path",
    ] {
        assert!(check_sql(query).is_ok(), "{query}");
    }
    for write in [
        "UPDATE enumeration SET description = 'x'",
        "with d as (delete from enumeration returning *) select * from d",
        "select * into copy_of from enumeration",
        "select nextval('seq')",
        "select 1; drop table enumeration",
        "INSERT INTO t VALUES (1) RETURNING id",
        "vacuum",
    ] {
        let refused = check_sql(write).unwrap_err();
        assert!(is_fence_error(&refused), "{write}");
    }
    assert_eq!(guard.violations().len(), 7);
}

#[test]
fn a_remote_permit_lets_only_its_origin_through_and_never_in_a_sim() {
    assert!(check_remote("https://a.example:443", "x").is_ok(), "not fenced");
    let read = enter("tool run_tool");
    assert!(check_remote("https://a.example:443", "MCP a").is_err(), "no permit");
    {
        let _permit = enter_remote("MCP a", "https://A.example:443");
        assert!(active(), "a permit is no lift");
        assert!(check_remote("https://a.example:443", "MCP a").is_ok());
        assert!(
            check_remote("https://b.example:443", "MCP b").is_err(),
            "another origin"
        );
        assert!(
            check_write("moqui.basic.Enumeration", "create").is_err(),
            "still no writes"
        );
        assert!(
            check_effect(Effect::RemoteCall, "HTTP GET x").is_err(),
            "nor other remote calls"
        );
        assert_eq!(label().as_deref(), Some("tool run_tool"));
    }
    assert!(
        check_remote("https://a.example:443", "MCP a").is_err(),
        "the permit is gone"
    );
    assert_eq!(
        read.violations().len(),
        5,
        "kept on the read fence: {:?}",
        read.violations()
    );
    drop(read);
    let sim = enter_sim("the preview of approval A1");
    {
        let _permit = enter_remote("MCP a", "https://a.example:443");
        assert!(
            check_remote("https://a.example:443", "MCP a").is_err(),
            "a sim refuses it"
        );
    }
    {
        let _render = enter("render");
        let _permit = enter_remote("MCP a", "https://a.example:443");
        assert!(
            check_remote("https://a.example:443", "MCP a").is_err(),
            "a render in a sim too"
        );
    }
    assert_eq!(sim.violations().len(), 1);
}

#[test]
fn a_thread_kept_in_calls_nothing_whatever_permits_it() {
    let origin = "https://a.example:443";
    let refused = || check_remote(origin, "MCP a").is_err() && check_effect(Effect::RemoteCall, "HTTP GET x").is_err();
    let kept = keep_in();
    assert!(refused(), "with no fence");
    assert!(check_effect(Effect::Mail, "x").is_ok(), "remote calls alone");
    let read = enter("tool run_tool");
    {
        let _permit = enter_remote("MCP a", origin);
        assert!(refused());
    }
    {
        let _lifted = lift();
        assert!(refused());
    }
    drop(read);
    drop(kept);
    assert!(check_remote(origin, "MCP a").is_ok());
    let _leaked = keep_in();
    clear();
    assert!(check_remote(origin, "MCP a").is_ok(), "nor does it outlast its work");
}

#[test]
fn a_cleared_thread_is_not_fenced_and_a_late_guard_drop_is_harmless() {
    let guard = enter("leaked");
    clear();
    assert!(!active());
    drop(guard);
    let again = enter("next");
    assert!(active());
    drop(again);
    assert!(!active());
}

#[test]
fn a_named_lock_row_lock_is_allowed_by_its_scope_not_by_the_entity() {
    // the read fence lets a provider call's quota lock through (LlmQuota) and no other scope; a preview refuses it, as
    // it refuses the agent's own records, and takes any other
    assert!(check_lock("LlmQuota").is_ok());
    let read = enter("tool data");
    assert!(check_lock("LlmQuota").is_ok());
    let refused = check_lock("CallLimit").unwrap_err();
    assert!(
        refused.message().contains("lock CallLimit of moqui.server.NamedLock"),
        "{refused}"
    );
    assert!(
        check_write("moqui.server.NamedLock", "create").is_err(),
        "the entity itself is not allowed"
    );
    drop(read);
    let sim = enter_sim("the preview of approval A1");
    assert!(check_lock("LlmQuota").is_err());
    assert!(check_lock("CallLimit").is_ok());
    drop(sim);
    assert!(!active());
}

/// What a request marked as an act of Assist's in the user's page calls may lift the fence for an agent's records: not this one.
#[test]
fn a_firm_fence_is_not_lifted() {
    let fence = enter_firm("an act");
    let _read = enter("a render in it");
    let _lifted = lift();
    let _permit = enter_remote("a tool", "https://mcp.example");
    assert!(active());
    assert_eq!(firm_label().as_deref(), Some("an act"));
    assert!(check_write("moqui.agent.AgentMemory", "create").is_err());
    assert!(check_write("moqui.agent.AgentRun", "create").is_err(), "no run starts");
    assert!(check_write("moqui.server.Visit", "create").is_ok());
    assert!(check_remote("https://mcp.example", "a tool").is_err());
    assert!(check_effect(Effect::Notify, "a topic").is_err());
    assert_eq!(fence.violations().len(), 4, "kept on the fence itself");
}

#[test]
fn local_actions_allow_entity_writes_but_cannot_lift_remote_or_async_restrictions() {
    let _local = enter_local("test");
    assert!(check_write("moqui.test.TestEntity", "create").is_ok());
    for effect in [
        Effect::AsyncCall,
        Effect::Mail,
        Effect::Process,
        Effect::RemoteCall,
        Effect::Sql,
    ] {
        assert!(check_effect(effect, "test").is_err());
    }
    let _read = enter("read");
    assert!(check_write("moqui.test.TestEntity", "create").is_err());
    let _remote = enter_remote("remote", "https://example.invalid");
    assert!(check_remote("https://example.invalid", "request").is_err());
    let _lift = lift();
    assert!(check_effect(Effect::Mail, "test").is_err());
}

/// A tool of one document: its live changes and its save go on, nothing else does.
#[test]
fn a_document_fence_lets_through_its_own_document_alone() {
    let page = [("wikiPageId", "P1")];
    let other = [("wikiPageId", "P2")];
    assert!(check_live(&page).is_ok(), "not fenced");
    assert!(own_save(&page).is_none(), "a save outside a fence needs nothing");
    let fence = enter_document("board_draw", Document::new("wikiPageId", "P1"));
    assert!(check_live(&page).is_ok());
    assert!(
        check_live(&[("roomId", "R1"), ("wikiPageId", "P1")]).is_ok(),
        "by any of its names"
    );
    let refused = check_live(&other).unwrap_err();
    assert!(refused.message().contains("wikiPageId P2"), "{refused}");
    assert!(
        refused.message().contains("may change only its own document"),
        "{refused}"
    );
    assert!(
        check_live(&[("definitionId", "P1")]).is_err(),
        "the same id of another kind"
    );
    assert!(
        check_effect(Effect::Live, "wikiPageId P1").is_err(),
        "a document not named"
    );
    assert!(check_write("moqui.resource.wiki.WikiPage", "update").is_err());
    assert!(check_write("moqui.agent.AgentRunEvent", "create").is_ok());
    assert!(check_effect(Effect::Mail, "x").is_err());
    assert!(own_save(&other).is_none());
    let before = fence.violations().len();
    {
        let _save = own_save(&page).expect("its own save");
        let _nested = own_save(&page).expect("a save in the save");
        assert!(check_write("moqui.resource.wiki.WikiPage", "update").is_ok());
        assert!(check_write("moqui.agent.AgentMemory", "create").is_err());
        for effect in [Effect::Live, Effect::Resource, Effect::Notify, Effect::AsyncCall] {
            assert!(check_effect(effect, "x").is_ok(), "{effect:?}");
        }
        for effect in [
            Effect::Mail,
            Effect::RemoteCall,
            Effect::Print,
            Effect::Sql,
            Effect::Process,
        ] {
            assert!(check_effect(effect, "x").is_err(), "{effect:?}");
        }
        assert!(check_remote("https://a.example:443", "x").is_err());
        let _render = enter("a render in it");
        assert!(check_write("moqui.resource.wiki.WikiPage", "update").is_err());
        assert!(check_live(&page).is_err());
    }
    assert_eq!(fence.violations().len(), before + 7, "{:?}", fence.violations());
    assert!(
        check_write("moqui.resource.wiki.WikiPage", "update").is_err(),
        "the save is over"
    );
    drop(fence);
    assert!(!active());
}

#[test]
fn a_document_fence_widens_no_fence_around_it() {
    let page = [("wikiPageId", "P1")];
    for (name, around) in [
        ("read", enter as fn(&'static str) -> FenceGuard),
        ("firm", enter_firm),
        ("sim", enter_sim),
    ] {
        let _around = around("around");
        assert!(check_live(&page).is_err(), "{name}: a live change is refused");
        let _tool = enter_document("board_draw", Document::new("wikiPageId", "P1"));
        assert!(check_live(&page).is_err(), "{name}");
        assert!(own_save(&page).is_none(), "{name}");
        assert_eq!(
            check_write("moqui.resource.wiki.WikiPage", "update").is_ok(),
            name == "sim",
            "{name}: only a sim's overlay takes the write"
        );
    }
    assert_eq!(Effect::parse("live"), Some(Effect::Live));
}

#[test]
fn local_actions_and_document_fences_never_allow_external_effects_together() {
    let page = [("wikiPageId", "P1")];
    let document = || enter_document("board_draw", Document::new("wikiPageId", "P1"));
    let refused = || {
        assert!(own_save(&page).is_none());
        assert!(check_live(&page).is_err());
        let _remote = enter_remote("remote", "https://example.invalid");
        assert!(check_remote("https://example.invalid", "request").is_err());
        for effect in [
            Effect::Live,
            Effect::Resource,
            Effect::Notify,
            Effect::AsyncCall,
            Effect::Mail,
            Effect::Process,
        ] {
            assert!(check_effect(effect, "test").is_err(), "{effect:?}");
        }
    };
    {
        let _local = enter_local("workflow");
        let _document = document();
        assert!(check_write("moqui.resource.wiki.WikiPage", "update").is_err());
        refused();
    }
    let _document = document();
    {
        let _local = enter_local("workflow");
        assert!(check_write("moqui.resource.wiki.WikiPage", "update").is_err());
        refused();
    }
    assert!(check_live(&page).is_ok());
    let _save = own_save(&page).expect("document save restored");
    {
        let _local = enter_local("workflow");
        assert!(check_write("moqui.agent.AgentMemory", "create").is_err());
        refused();
    }
    assert!(check_effect(Effect::Notify, "test").is_ok());
}
