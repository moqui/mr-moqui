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

//! The surface of the fixture project in `testdata/project` (a shop component and a site component that extends
//! its entity), on a model-only boot with this repository's framework: the same bytes on each run, each kind of
//! fact where it belongs, and `--check`'s view of a stale file.

use std::path::{Path, PathBuf};

use super::*;

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/surface/testdata")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Boot a fresh copy of the fixture project (this repository's framework linked) and make the surface of each of
/// its components, twice for the shop.
fn surfaces(name: &str) -> (Surface, Surface, Surface, PathBuf) {
    let root = std::env::temp_dir().join(format!("moqui-surface-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let framework = std::fs::canonicalize(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework"
    ))
    .unwrap();
    std::fs::create_dir_all(root.join("runtime/components/base")).unwrap();
    moqui_lib::fs_link::link(&framework, &root.join("runtime/components/base/framework")).unwrap();
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime/components/components.xml"),
        root.join("runtime/components/components.xml"),
    )
    .unwrap();
    copy_dir(&testdata().join("project"), &root.join("runtime/components/addon"));
    let root = std::fs::canonicalize(root).unwrap();
    let found = crate::project::detect(&root).unwrap();
    let dirs = found.model_dirs(|| None).unwrap();
    let factory = crate::project::boot(&dirs).unwrap();
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    moqui_core::service::load_definitions().unwrap();
    let index = MemoryIndex::build(&factory);
    let first = generate(&factory, &index, "surface-shop").unwrap();
    let again = generate(&factory, &index, "surface-shop").unwrap();
    let site = generate(&factory, &index, "surface-site").unwrap();
    (first, again, site, root)
}

fn lines(surface: &Surface, file: &str) -> Vec<String> {
    surface.get(file).unwrap().lines().map(str::to_string).collect()
}

fn has(surface: &Surface, file: &str, line: &str) {
    let found = lines(surface, file);
    assert!(
        found.iter().any(|one| one == line),
        "{file} has no line {line:?}:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_components_surface_is_the_same_bytes_each_time_with_each_fact_in_its_file() {
    let (shop, again, site, root) = surfaces("facts");
    assert_eq!(shop, again, "a second run gives the same bytes");
    assert_eq!(
        shop.files.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        FILES
    );
    for (name, text) in &shop.files {
        let mut sorted: Vec<&str> = text.lines().collect();
        sorted.sort_unstable();
        assert_eq!(text.lines().collect::<Vec<_>>(), sorted, "{name} is sorted");
        assert!(!text.contains("Descriptions are not"), "{name} holds no description");
        assert!(!text.contains(&root.display().to_string()), "{name} holds no file path");
    }

    has(
        &shop,
        "entities.txt",
        "entity surface.order.SurfaceOrder view=N use=transactional deprecated=N",
    );
    has(
        &shop,
        "entities.txt",
        "entity surface.order.SurfaceOrder field placedDate type=date-time pk=N not-null=Y encrypt=N extends=N",
    );
    has(
        &shop,
        "entities.txt",
        "entity surface.order.SurfaceOrder index SURFACE_ORDER_PLACED unique=N fields=placedDate",
    );
    has(
        &shop,
        "entities.txt",
        "entity surface.order.SurfaceOrder relationship surface.order.SurfaceOrderItem type=many keys=orderId short-alias=items",
    );
    has(
        &shop,
        "entities.txt",
        "entity surface.order.SurfaceOrderAndItem member ITM entity=surface.order.SurfaceOrderItem join-from=ORD optional=N keys=orderId",
    );
    // the field the site adds is the site's surface, not the shop's
    assert!(!lines(&shop, "entities.txt")
        .iter()
        .any(|line| line.contains("siteNote")));
    has(
        &site,
        "entities.txt",
        "entity surface.order.SurfaceOrder field siteNote type=text-medium pk=N not-null=N encrypt=N extends=Y",
    );

    has(
        &shop,
        "services.txt",
        "service shop.OrderServices.create#Order in storeId type=String required=N allow-html=None",
    );
    has(
        &shop,
        "services.txt",
        "service shop.OrderServices.create#Order in kind type=String required=Y default=sale allow-html=None",
    );
    has(
        &shop,
        "services.txt",
        "service shop.OrderServices.create#Order in items.item.quantity type=BigDecimal required=N allow-html=None",
    );
    has(
        &shop,
        "services.txt",
        "service shop.OrderServices.create#Order out orderId type=String",
    );
    // auto-parameters expanded against the entity
    assert!(lines(&shop, "services.txt")
        .iter()
        .any(|line| line.starts_with("service shop.OrderServices.update#Order in grandTotal ")));
    assert!(lines(&shop, "services.txt")
        .iter()
        .any(|line| line.starts_with("seca SurfaceOrderCreated ")));

    let orders = "screen component://surface-shop/screen/Shop/Orders.xml";
    has(&shop, "screens.txt", &format!("{orders} parameter statusId required=N"));
    assert!(lines(&shop, "screens.txt").iter().any(|line| line.starts_with(&format!(
        "{orders} transition createOrder any service=shop.OrderServices.create#Order"
    ))));
    has(
        &shop,
        "screens.txt",
        &format!("{orders} form NewOrder field placedDate widget=date-time type=date"),
    );
    has(
        &shop,
        "screens.txt",
        &format!("{orders} form NewOrder field storeId widget=text-line"),
    );

    has(
        &shop,
        "rest.txt",
        "rest /shop/orders get authentication=true entity=surface.order.SurfaceOrder operation=list",
    );
    has(
        &shop,
        "rest.txt",
        "rest /shop/orders post authentication=true service=shop.OrderServices.create#Order",
    );
    has(
        &shop,
        "rest.txt",
        "rest /shop/orders/{orderId} patch authentication=anonymous-all service=shop.OrderServices.update#Order",
    );

    // the group, its member and its authorization, with the group's key given to the nested records; not demo data
    has(&shop, "authz.txt", "authz moqui.security.ArtifactAuthz SURFACE_SHOP_ADMIN artifactGroupId=SURFACE_SHOP authzActionEnumId=AUTHZA_ALL authzTypeEnumId=AUTHZT_ALWAYS userGroupId=ADMIN");
    assert!(lines(&shop, "authz.txt").iter().any(|line| line.starts_with(
        "authz moqui.security.ArtifactGroupMember SURFACE_SHOP,component://surface-shop/screen/Shop.xml"
    )));
    assert!(!shop.get("authz.txt").unwrap().contains("SURFACE_DEMO"));

    has(
        &shop,
        "seed.txt",
        "seed moqui.basic.StatusItem SoPlaced description=Placed sequenceNum=1 statusTypeId=SurfaceOrder",
    );
    has(
        &shop,
        "seed.txt",
        "seed moqui.basic.Enumeration SkSale description=Sale enumTypeId=SurfaceKind",
    );
    has(
        &shop,
        "seed.txt",
        "seed moqui.basic.StatusType SurfaceOrder description=Surface%20order",
    );
    assert!(lines(&shop, "seed.txt")
        .iter()
        .any(|line| line.starts_with("seed moqui.basic.StatusFlowTransition Default,SoPlaced,SoShipped")));
    assert!(
        !shop.get("seed.txt").unwrap().contains("SkDemo"),
        "demo data is not seed"
    );

    // written, it checks clean; a file edited by hand is stale, and a removed fact grades significant
    let out = root.join("out");
    assert_eq!(shop.write(&out).unwrap().len(), FILES.len());
    assert!(shop.stale_in(&out).is_empty());
    assert!(shop.write(&out).unwrap().is_empty(), "nothing is written again");
    let services = out.join("services.txt");
    let text = std::fs::read_to_string(&services).unwrap();
    std::fs::write(
        &services,
        format!("{text}service shop.OrderServices.delete#Order type=inline\n"),
    )
    .unwrap();
    assert_eq!(shop.stale_in(&out), vec!["services.txt".to_string()]);
    let graded = shop.graded_against(&out);
    assert_eq!(graded.len(), 1, "{graded:?}");
    assert_eq!(
        (graded[0].change, graded[0].grade),
        (grade::Change::Removed, grade::Grade::Significant)
    );
    let _ = std::fs::remove_dir_all(&root);
}
