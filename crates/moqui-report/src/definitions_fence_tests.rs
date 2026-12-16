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

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::fence;
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

/// A tool that changes one document saves that one: not a new one, not who it is shared with, not an alert.
#[test]
fn a_tool_of_one_document_saves_that_document_only() {
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        let mut user = facade.make_value("moqui.security.UserAccount").unwrap();
        for (name, value) in [("userId", "FenceA"), ("username", "fence.a"), ("disabled", "N")] {
            user.set(name, Value::string(value));
        }
        user.create(&facade).unwrap();
        moqui_core::user::internal_login_user("fence.a").unwrap();
    }
    let save = |definition: &Json| {
        facade
            .transactions_for("moqui.report.ReportDefinition")?
            .run(TransactionAttribute::ForceNew, None, || {
                super::save(&ctx, definition, "").map_err(|err| moqui_lib::error::Error::new(err.message()))
            })
    };
    let dashboard = |id: &str| json!({"id": id, "type": "dashboard", "title": id, "body": {"panels": []}});
    for id in ["fence-one", "fence-two"] {
        save(&dashboard(id)).unwrap();
    }
    let tool = fence::enter_document("dashboard_change", fence::Document::new("definitionId", "fence-one"));
    let saved = save(&dashboard("fence-one")).unwrap();
    assert_eq!(saved["version"], 2);
    assert_eq!(tool.violations(), vec![]);
    let refused = |definition: &Json| {
        let err = save(definition).unwrap_err();
        assert!(err.message().contains(fence::FENCE_ERROR), "{}", err.message());
    };
    refused(&dashboard("fence-two"));
    refused(&dashboard("fence-new"));
    let mut moved = dashboard("fence-one");
    moved["body"]["folder"] = json!("Published");
    refused(&moved);
    drop(tool);
    // a sheet is saved by its room, under its edit log, and each time with a question
    let sheet = json!({"id": "fence-sheet", "type": "calcgrid", "title": "Sheet", "body": {}});
    save(&sheet).unwrap();
    let tool = fence::enter_document("sheet_edit", fence::Document::new("definitionId", "fence-sheet"));
    refused(&sheet);
    drop(tool);

    // a group the user may share with is refused all the same
    let _authz = ctx.disable_authz();
    let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
    group.set("userGroupId", Value::string("FenceGroup"));
    group.create(&facade).unwrap();
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("FenceGroup"));
    member.set("userId", Value::string("FenceA"));
    member.set("fromDate", moqui_core::user::now_value());
    member.create(&facade).unwrap();
    let mut shared = dashboard("fence-one");
    shared["userGroupId"] = json!("FenceGroup");
    let tool = fence::enter_document("dashboard_change", fence::Document::new("definitionId", "fence-one"));
    refused(&shared);
    drop(tool);
    save(&shared).unwrap();
}
