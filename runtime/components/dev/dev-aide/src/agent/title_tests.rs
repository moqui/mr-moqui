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

//! The lines of the dev tools' calls (docs/ai/Assist.md, "Tool lines"), as `moqui_llm::tools::title` makes them.

use moqui_llm::tools::{registered, title};
use serde_json::json;

#[test]
fn a_dev_tools_call_says_what_it_works_on() {
    let services = "component://mr-mantle/service/mantle/order/OrderServices.xml";
    for (name, args, wanted) in [
        (
            "source",
            json!({"file": services, "from": 120, "to": 180}),
            "source · mr-mantle/…/OrderServices.xml 120-180",
        ),
        (
            "source",
            json!({"file": services, "from": "40"}),
            "source · mr-mantle/…/OrderServices.xml from 40",
        ),
        (
            "source",
            json!({"file": "mr-mantle:service", "grep": "createOrder"}),
            "source · grep \"createOrder\" in mr-mantle/service",
        ),
        (
            "source",
            json!({"file": "mr-boss:screen/OrderDetail.xml", "outline": true}),
            "source · outline mr-boss/screen/OrderDetail.xml",
        ),
        (
            "source",
            json!({"artifact": "entity:mantle.order.OrderHeader"}),
            "source · entity:mantle.order.OrderHeader",
        ),
        ("source", json!({}), "source · roots"),
        (
            "artifact",
            json!({"action": "find", "text": "OrdHdr"}),
            "artifact · find \"OrdHdr\"",
        ),
        (
            "artifact",
            json!({"action": "refs", "id": "service:a.B.place#Order"}),
            "artifact · refs service:a.B.place#Order",
        ),
        (
            "artifact",
            json!({"action": "at", "file": services, "line": 12}),
            "artifact · at mr-mantle/…/OrderServices.xml:12",
        ),
        (
            "check",
            json!({"file": services, "text": "<services/>"}),
            "check · mr-mantle/…/OrderServices.xml as proposed",
        ),
        ("check", json!({}), "check · the last reloads"),
        (
            "propose_edit",
            json!({"summary": "x", "files": [{"file": "my-site:entity/OrderEntities.xml"},
                {"file": "component://my-site/screen/OrderDetail.xml"}, {"file": "my-site:data/A.xml"}]}),
            "propose_edit · 3 files: OrderEntities.xml, OrderDetail.xml, …",
        ),
        (
            "run_specs",
            json!({"component": "mr-mantle", "specs": "OrderFlow, OrderSplit", "feature": "places"}),
            "run_specs · mr-mantle OrderFlow, OrderSplit \"places\"",
        ),
        (
            "container",
            json!({"command": "npm ci\nnpm run format", "root": "mr-mantle", "keep": ["src/**"]}),
            "container · npm ci ⏎ npm run format in mr-mantle",
        ),
        (
            "container",
            json!({"command": "PASSWORD=hunter2 ls"}),
            "container · PASSWORD=[redacted] ls",
        ),
        (
            "try_service",
            json!({"service": "a.B.place#Order", "parameters": {"password": "hunter2"}, "real": true}),
            "try_service · a.B.place#Order for real",
        ),
        (
            "vcs",
            json!({"action": "diff", "root": "mr-mantle", "path": "service/mantle/order/OrderServices.xml"}),
            "vcs · diff mr-mantle/…/OrderServices.xml",
        ),
        (
            "vcs",
            json!({"action": "commit", "root": "my-site", "files": ["a", "b"], "summary": "Ship dates"}),
            "vcs · commit 2 files in my-site: Ship dates",
        ),
        (
            "vcs",
            json!({"action": "push", "root": "my-site"}),
            "vcs · push my-site",
        ),
        (
            "hosting",
            json!({"action": "comment", "root": "my-site", "number": 3, "path": "screen/A.xml", "line": 12}),
            "hosting · comment !3 screen/A.xml:12 in my-site",
        ),
        (
            "hosting",
            json!({"action": "issue", "root": "my-site", "issue": "I-9"}),
            "hosting · issue I-9 in my-site",
        ),
        // a secret typed into a shell, by its name and by its shape
        (
            "terminal",
            json!({"action": "send", "text": "export DB_PASSWORD=hunter2 T=ghp_abcdefghijklmnop1234\n"}),
            "terminal · send: export DB_PASSWORD=[redacted] T=[redacted] ⏎",
        ),
    ] {
        // through run_tool, as the model calls the lazy ones, and by itself
        let tool = registered().iter().find(|tool| tool.spec().name == name).expect(name);
        let own = title::of_call(name, Some(tool.as_ref()), &args, &[]);
        assert_eq!(own.as_deref(), Some(wanted), "{name} {args}");
        let run = json!({"name": name, "parameters": args});
        assert_eq!(title::of_call("run_tool", None, &run, &[]), own);
    }
}
