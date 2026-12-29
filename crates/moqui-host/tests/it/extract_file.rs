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

//! `run#Extract` with a file (docs/ai/Assist.md, "AI tasks and AI fields"): a picture in Files is opened with its caller's
//! rights and goes to the model as a picture; another user's is not found, and no location or other path gets around that.

use std::collections::BTreeMap;

use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::provider::fake;
use serde_json::json;

const ENDPOINT: &str = "extract-file-fake";

#[test]
fn a_picture_in_files_is_read_with_the_callers_rights() {
    if !crate::common::own_process() {
        return;
    }
    let data = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="EXTRACT_OTHER" username="extract.other" userFullName="Other" currentPassword="x" disabled="N"/>
    <moqui.security.UserGroupMember userId="EXTRACT_OTHER" userGroupId="BASIC_COMMS_USERS" fromDate="0"/>
    <moqui.llm.LlmEndpoint llmEndpointId="{ENDPOINT}" protocol="fake" isLocal="Y"/>
    <moqui.llm.LlmModel modelId="{ENDPOINT}" llmEndpointId="{ENDPOINT}" providerModel="claude-fake" contextWindow="200000"/>
    <moqui.llm.LlmFeatureBinding featureId="extract" modelId="{ENDPOINT}" reasoningLevel="none"/>
</entity-facade-xml>"#
    );
    let gate = crate::common::start_with_files_and_links("extract-file", Some(&data), &[], &[], &[]);
    let context = gate.server.factory().new_context();
    let _entered = context.enter();
    // as from a screen of an app that authorizes the services: a drive's own rights are checked all the same
    let _authz = context.disable_authz();
    let call = |service: &str, parameters: serde_json::Value| -> (BTreeMap<String, Value>, String) {
        let Value::Map(parameters) = moqui_lib::json::from_json(&parameters) else {
            panic!("not a map")
        };
        let parameters = parameters.into_iter().collect();
        let answer = crate::common::through_screen("component://basic-comms/screen/BasicComms.xml", || {
            moqui_core::service::sync(service, &parameters)
        });
        let (out, failed) = match answer {
            Ok(out) => (out, String::new()),
            Err(error) => (BTreeMap::new(), error.to_string()),
        };
        let errors = format!("{failed}{}", context.message().errors().join("; "));
        context.message().clear_errors();
        (out, errors)
    };
    let extract = |file: serde_json::Value| {
        let mut parameters = json!({"fieldMap": {"total": "The total paid"}});
        for (name, value) in file.as_object().unwrap() {
            parameters[name] = value.clone();
        }
        call("org.moqui.agent.AiTaskServices.run#Extract", parameters)
    };
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let picture = include_bytes!("../../../../runtime/components/base/tools/test/agent/images/delivery-note.png");
    let base64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, picture);
    let (kept, errors) = call(
        "org.moqui.resource.FileServices.capture#File",
        json!({"contentType": "image/png", "fileName": "receipt.png", "data": base64}),
    );
    assert_eq!(errors, "");
    let text = |key: &str| kept.get(key).map(to_plain_string).unwrap_or_default();
    let file = json!({"driveId": text("driveId"), "path": text("path")});

    fake::clear(ENDPOINT);
    let (out, errors) = extract(file.clone());
    assert_eq!(errors, "");
    assert!(
        moqui_lib::json::to_json(out.get("valueMap").unwrap())
            .get("total")
            .is_some(),
        "{out:?}"
    );
    let sent = fake::requests(ENDPOINT);
    assert_eq!(
        sent[0]["messages"][0]["images"].as_array().map(Vec::len),
        Some(1),
        "{}",
        sent[0]["messages"]
    );

    let (_, errors) = extract(json!({"file": "dbresource://drive/x.png"}));
    assert!(errors.contains("uploaded file"), "{errors}");
    moqui_core::user::internal_login_user("extract.other").unwrap();
    let (_, errors) = extract(file);
    assert!(errors.contains("File not found"), "{errors}");
    let (_, errors) = extract(json!({"driveId": text("driveId"), "path": format!("../{}", text("path"))}));
    assert!(errors.contains("File not found"), "{errors}");
    assert_eq!(fake::requests(ENDPOINT).len(), 1, "nothing of it went to a model");
}
