use super::*;

fn workspace_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn framework_model() -> EntityModel {
    let root = workspace_root();
    let conf = MNode::parse_file(root.join("runtime/components/base/framework/conf/MoquiDefaultConf.xml")).unwrap();
    let framework = root.join("runtime/components/base/framework");
    EntityModel::load_paths(&conf, &[&framework.join("entity"), &framework.join("test/entity")]).unwrap()
}

#[test]
fn framework_entities_and_dictionary_load() {
    let model = framework_model();
    assert!(!model.full_names().is_empty());
    let id = model.dictionary_type("id").unwrap();
    assert_eq!(id.java_type, "String");
    assert_eq!(id.default_sql_type, "VARCHAR(40)");
    assert!(model.dictionary_type("text-fts").is_some());

    let enumeration = model.entity("moqui.basic.Enumeration").unwrap();
    assert_eq!(model.entity("Enumeration").unwrap().full_name, enumeration.full_name);
    assert_eq!(enumeration.table_name, "ENUMERATION");
    assert_eq!(enumeration.entity_use, "configuration");
    assert_eq!(enumeration.cache, "true");
    assert_eq!(enumeration.sequence_bank_size, 50);
    assert_eq!(enumeration.sequence_primary_stagger, 1);
    assert_eq!(enumeration.sequence_secondary_padded_length, 2);
    assert!(enumeration.sequence_primary_prefix.is_none());
    assert!(!enumeration.sequence_primary_use_uuid);
    let stamp = enumeration.field("lastUpdatedStamp").unwrap();
    assert_eq!(stamp.field_type, "date-time");
    assert!(!stamp.is_pk);
    assert!(!stamp.not_null);
    assert_eq!(enumeration.masters[0].name, "default");
    assert_eq!(enumeration.masters[0].details[0].relationship, "type");

    let factor = model.entity("moqui.security.UserAuthcFactor").unwrap();
    let factor_id = factor.field("factorId").unwrap();
    assert!(factor_id.is_pk);
    assert!(!factor_id.not_null);
    assert!(factor.field("userId").unwrap().not_null);

    let audit = model.entity("moqui.entity.EntityAuditLog").unwrap();
    assert!(audit.create_only);
    assert!(audit.field("changedEntityName").unwrap().create_only);
    assert!(audit.field("lastUpdatedStamp").unwrap().create_only);
    let index = audit
        .indexes
        .iter()
        .find(|index| index.name == "ENTAUDLOG_PKPRIM")
        .unwrap();
    assert!(!index.unique);
    assert_eq!(index.fields, vec!["pkPrimaryValue".to_string()]);

    let detail = model.entity("moqui.basic.StatusFlowTransitionToDetail").unwrap();
    let condition = detail.entity_condition.as_ref().unwrap();
    assert_eq!(condition.order_by, vec!["sequenceNum".to_string()]);
    assert!(condition.conditions.items.is_empty());
    assert!(!condition.distinct);

    let by_alias = model.entity("artifactGroups").unwrap();
    assert_eq!(by_alias.full_name, "moqui.security.ArtifactGroup");

    let missing = model.entity("moqui.missing.NoSuch").unwrap_err();
    assert!(missing.to_string().contains("NoSuch"));
    assert!(model.entity_full("moqui.missing.NoSuch").is_none());
}

#[test]
fn artifact_authz_check_view_keeps_members() {
    let model = framework_model();
    let view = model.entity("moqui.security.ArtifactAuthzCheckView").unwrap();
    assert!(view.is_view);
    assert_eq!(view.full_name, "moqui.security.ArtifactAuthzCheckView");
    let member = view.member("AAZ").unwrap();
    assert_eq!(member.entity_name, "moqui.security.ArtifactAuthz");
    let group_member = view.member("AGM").unwrap();
    assert_eq!(group_member.relationship.as_deref(), Some("groupMembers"));
    assert_eq!(group_member.entity_name, "moqui.security.ArtifactGroupMember");
    assert_eq!(group_member.join_from_alias.as_deref(), Some("AAZ"));
    assert_eq!(
        group_member.key_map,
        vec![KeyMap {
            field_name: "artifactGroupId".to_string(),
            related: Some("artifactGroupId".to_string()),
        }]
    );
    let alias = view.alias("artifactName").unwrap();
    assert_eq!(alias.entity_alias.as_deref(), Some("AGM"));
    assert!(alias.field.is_none());
    assert_eq!(
        alias.member_entity.as_deref(),
        Some("moqui.security.ArtifactGroupMember")
    );
    assert_eq!(alias.field_type.as_deref(), Some("text-medium"));
    assert_eq!(alias.java_type, "String");
    assert!(alias.is_pk);
    assert_eq!(
        view.pk_field_names(),
        vec![
            "artifactAuthzId",
            "artifactGroupId",
            "artifactName",
            "artifactTypeEnumId"
        ]
    );
}

#[test]
fn extend_entity_adds_a_field() {
    let root = workspace_root();
    let conf = MNode::parse_file(root.join("runtime/components/base/framework/conf/MoquiDefaultConf.xml")).unwrap();
    let mut documents =
        entity_documents(&root.join("runtime/components/base/framework/entity"), &mut Vec::new()).unwrap();
    documents.push(
        MNode::parse_text(
            "inline-extend.xml",
            r#"<entities>
                <extend-entity entity-name="Geo" package="moqui.basic">
                    <field name="extraNote" type="text-short"/>
                </extend-entity>
            </entities>"#,
        )
        .unwrap(),
    );
    let model = EntityModel::load(&conf, &documents).unwrap();
    let geo = model.entity("moqui.basic.Geo").unwrap();
    let field = geo.field("extraNote").unwrap();
    assert_eq!(field.field_type, "text-short");
    assert!(!field.is_pk);
    assert!(!field.not_null);
    assert!(geo.field("geoId").unwrap().is_pk);
}

#[test]
fn auto_reverse_swaps_the_uom_conversion_key_map() {
    let model = framework_model();
    let conversion = model.entity("moqui.basic.UomConversion").unwrap();
    let forward = conversion.relationship("To#moqui.basic.Uom").unwrap();
    assert_eq!(forward.relationship_type, "one");
    assert!(!forward.is_auto_reverse);
    assert_eq!(forward.key_map.len(), 1);
    assert_eq!(forward.key_map[0].field_name, "toUomId");
    assert_eq!(forward.key_map[0].related.as_deref(), Some("uomId"));

    let uom = model.entity("moqui.basic.Uom").unwrap();
    let reverse = uom.relationship("To#moqui.basic.UomConversion").unwrap();
    assert!(reverse.is_auto_reverse);
    assert_eq!(reverse.relationship_type, "many");
    assert_eq!(reverse.related, "moqui.basic.UomConversion");
    assert!(reverse.mutable);
    assert_eq!(reverse.key_map.len(), 1);
    assert_eq!(reverse.key_map[0].field_name, "uomId");
    assert_eq!(reverse.key_map[0].related.as_deref(), Some("toUomId"));
    assert!(uom.has_dependents);
    assert!(uom.relationship("toConversions").is_some());
}

fn id_conf() -> MNode {
    MNode::parse_text(
        "conf.xml",
        r#"<database-list>
            <dictionary-type type="id" java-type="String" default-sql-type="VARCHAR(40)"/>
        </database-list>"#,
    )
    .unwrap()
}

#[test]
fn a_short_name_in_two_packages_means_the_framework_one_or_the_last_full_name() {
    let document = MNode::parse_text(
        "entities.xml",
        r#"<entities>
            <entity entity-name="Same" package="two.b" no-update-stamp="true">
                <field name="id" type="id" is-pk="true"/>
            </entity>
            <entity entity-name="Same" package="one.a" no-update-stamp="true">
                <field name="id" type="id" is-pk="true"/>
            </entity>
            <entity entity-name="Other" package="zz.c" no-update-stamp="true">
                <field name="id" type="id" is-pk="true"/>
            </entity>
            <entity entity-name="Other" package="moqui.c" no-update-stamp="true">
                <field name="id" type="id" is-pk="true"/>
            </entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[document]).unwrap();
    assert!(model.entity("one.a.Same").is_ok());
    assert!(model.entity("two.b.Same").is_ok());
    assert_eq!(model.entity("Same").unwrap().full_name, "two.b.Same");
    assert_eq!(model.entity("Other").unwrap().full_name, "moqui.c.Other");
    assert_eq!(model.full_names().len(), 4);
    assert!(model.entity("one.a.Same").unwrap().field("lastUpdatedStamp").is_none());
}

#[test]
fn an_entity_defined_again_overrides_and_an_unmatched_extend_is_skipped() {
    let first = MNode::parse_text(
        "first.xml",
        r#"<entities>
            <entity entity-name="Twice" package="one.a" no-update-stamp="true">
                <field name="id" type="id" is-pk="true"/>
                <field name="old" type="id"/>
            </entity>
        </entities>"#,
    )
    .unwrap();
    let second = MNode::parse_text(
        "second.xml",
        r#"<entities>
            <entity entity-name="Twice" package="one.a" no-update-stamp="true">
                <field name="id" type="id" is-pk="true"/>
                <field name="new" type="id"/>
            </entity>
            <extend-entity entity-name="Twice" package="other.pkg"><field name="extra" type="id"/></extend-entity>
            <extend-entity entity-name="Missing" package="one.a"><field name="extra" type="id"/></extend-entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[first, second]).unwrap();
    let twice = model.entity("one.a.Twice").unwrap();
    assert!(twice.field("new").is_some() && twice.field("old").is_none());
    assert!(twice.field("extra").is_none());
    assert_eq!(model.full_names().len(), 1);
}

/// A file being edited is often broken for a moment: a definition again that does not parse keeps the one before it,
/// with its extends, and is a problem.
#[test]
fn an_entity_defined_again_that_does_not_parse_keeps_the_earlier_definition() {
    let document = |name: &str, field: &str| {
        MNode::parse_text(
            name,
            &format!(
                r#"<entities>
                    <entity entity-name="Twice" package="one.a" no-update-stamp="true">
                        <field name="id" type="id" is-pk="true"/>{field}
                    </entity>
                </entities>"#
            ),
        )
        .unwrap()
    };
    let extend = MNode::parse_text(
        "extend.xml",
        r#"<entities>
            <extend-entity entity-name="Twice" package="one.a"><field name="extra" type="id"/></extend-entity>
        </entities>"#,
    )
    .unwrap();
    let documents = [
        document("first.xml", r#"<field name="first" type="id"/>"#),
        document("second.xml", r#"<field name="second" type="id"/>"#),
        document("broken.xml", r#"<field type="id"/>"#),
        extend,
    ];
    let model = EntityModel::load(&id_conf(), &documents).unwrap();
    let twice = model.entity("one.a.Twice").expect("the earlier definition is kept");
    assert!(twice.field("second").is_some() && twice.field("first").is_none());
    assert!(twice.field("extra").is_some(), "the extend applies to it");
    let problems = model.problems().join("\n");
    assert!(
        problems.contains("Left out entity one.a.Twice at broken.xml"),
        "{problems}"
    );
    assert!(problems.contains("using its definition at second.xml"), "{problems}");
}

#[test]
fn load_paths_reads_explicit_files_and_entity_directories_one_level_deep() {
    let dir = std::env::temp_dir().join(format!("moqui-model-paths-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("entity/account/extra.xml")).unwrap();
    for (path, name) in [
        ("entity/Z.xml", "InRoot"),
        ("entity/account/B.xml", "InAccount"),
        ("entity/account/extra.xml/Ignored.xml", "TooDeep"),
        ("entity/account/T.eecas.xml", "AnEeca"),
        ("Extra.xml", "InFile"),
    ] {
        std::fs::write(
            dir.join(path),
            format!(r#"<entities><entity entity-name="{name}" package="p" no-update-stamp="true"><field name="id" type="id" is-pk="true"/></entity></entities>"#),
        )
        .unwrap();
    }
    std::fs::write(
        dir.join("entity/account/C.xml"),
        r#"<entities><extend-entity entity-name="InRoot" package="p"><field name="extra" type="id"/></extend-entity></entities>"#,
    )
    .unwrap();
    let model = EntityModel::load_paths(&id_conf(), &[&dir.join("entity"), &dir.join("Extra.xml")]);
    let _ = std::fs::remove_dir_all(&dir);
    let model = model.unwrap();
    assert!(model.problems().is_empty(), "{:?}", model.problems());
    assert_eq!(model.full_names(), ["p.InRoot", "p.InAccount", "p.InFile"]);
    assert!(model.entity("p.InRoot").unwrap().field("extra").is_some());
}

/// A `pq-expression` alias is kept apart from the view's fields with its expression, as Java's `pqExpressionNodeMap`,
/// and its name keeps `alias-all` from aliasing a member field of the same name. `default-display` is kept on an alias.
#[test]
fn a_pq_expression_alias_is_kept_apart_and_default_display_is_kept() {
    let document = MNode::parse_text(
        "entities.xml",
        r#"<entities>
            <entity entity-name="Item" package="t" no-update-stamp="true">
                <field name="itemId" type="id" is-pk="true"/><field name="code" type="id"/>
                <field name="label" type="id"/></entity>
            <view-entity entity-name="ItemView" package="t">
                <member-entity entity-alias="I" entity-name="t.Item"/>
                <alias name="itemId" entity-alias="I"/>
                <alias name="code" entity-alias="I" default-display="false"/>
                <alias name="shown" pq-expression="code + '!'" default-display="true"/>
                <alias name="label" pq-expression="itemId + ':' + code"/>
                <alias-all entity-alias="I"/>
            </view-entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[document]).unwrap();
    let view = model.entity("t.ItemView").unwrap();
    assert_eq!(view.field_names(), ["itemId", "code"]);
    assert!(!view.has_field("shown") && !view.has_field("label"));
    assert_eq!(view.alias("code").unwrap().default_display, Some(false));
    assert_eq!(view.alias("itemId").unwrap().default_display, None);
    assert_eq!(
        view.pq_aliases,
        [
            PqAlias {
                name: "shown".to_string(),
                expression: "code + '!'".to_string(),
                default_display: true,
            },
            PqAlias {
                name: "label".to_string(),
                expression: "itemId + ':' + code".to_string(),
                default_display: false,
            },
        ]
    );
    assert_eq!(view.pq_alias("label").unwrap().expression, "itemId + ':' + code");
    assert!(view.pq_alias("code").is_none());
}

/// An encrypted alias of a view knows the aliases that hold its member's primary key, here the field the member is
/// joined on, as the alias-all of the other member takes the member's own name (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn an_encrypted_view_alias_finds_its_member_key_through_the_join() {
    let model = framework_model();
    let view = model.entity("moqui.test.FooAndSecret").unwrap();
    let alias = view.alias("secretText").unwrap();
    assert!(alias.encrypt);
    assert_eq!(alias.member_entity.as_deref(), Some("moqui.test.TestSecret"));
    assert_eq!(alias.encrypt_key, ["fooId"]);
    let unencrypted = view.alias("fooText").unwrap();
    assert!(unencrypted.encrypt_key.is_empty());
}

/// A field found by value (`index="blind"`) has a column of its own for its blind index, `<field>Bidx`, and an index on
/// the field is on that column; a view's alias of the field is given an alias of the column; `index="blind"` on a field
/// that is not encrypted is refused (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn a_field_found_by_value_has_a_blind_index_column_and_alias() {
    let document = MNode::parse_text(
        "share.xml",
        r#"<entities>
            <entity entity-name="Share" package="t" no-update-stamp="true">
                <field name="shareId" type="id" is-pk="true"/>
                <field name="token" type="id" encrypt="true" index="blind"/>
                <index name="SHARE_TOKEN" unique="true"><index-field name="token"/></index>
            </entity>
            <view-entity entity-name="ShareView" package="t">
                <member-entity entity-alias="S" entity-name="t.Share"/>
                <alias name="shareId" entity-alias="S"/>
                <alias name="shareToken" entity-alias="S" field="token"/>
            </view-entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&text_conf(), &[document]).unwrap();
    let share = model.entity("t.Share").unwrap();
    let index = share.field("tokenBidx").expect("the blind index column");
    assert!(!index.encrypt && !index.is_pk);
    assert!(super::is_blind_index_of(share, "tokenBidx"));
    assert_eq!(share.indexes[0].fields, ["tokenBidx"]);
    let view = model.entity("t.ShareView").unwrap();
    let alias = view.alias("shareToken").unwrap();
    assert!(alias.encrypt && alias.blind_index);
    assert_eq!(alias.blind_index_alias.as_deref(), Some("shareTokenBidx"));
    let index_alias = view.alias("shareTokenBidx").unwrap();
    assert!(index_alias.is_blind_index);
    assert_eq!(index_alias.field_name(), "tokenBidx");

    let plain = MNode::parse_text(
        "bad.xml",
        r#"<entities><entity entity-name="Bad" package="t" no-update-stamp="true">
            <field name="badId" type="id" is-pk="true"/><field name="code" type="id" index="blind"/>
        </entity></entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&text_conf(), &[plain]).unwrap();
    assert!(
        model.entity("t.Bad").is_err(),
        "index=blind on a field that is not encrypted is refused"
    );
    assert!(
        model
            .problems()
            .join("\n")
            .contains("has index=\"blind\" but is not encrypt=\"true\""),
        "{:?}",
        model.problems()
    );
}

fn text_conf() -> MNode {
    MNode::parse_text(
        "conf.xml",
        r#"<database-list>
            <dictionary-type type="id" java-type="String" default-sql-type="VARCHAR(40)"/>
            <dictionary-type type="text-medium" java-type="String" default-sql-type="VARCHAR(255)"/>
        </database-list>"#,
    )
    .unwrap()
}

#[test]
fn audit_identity_must_be_plain_and_explicit() {
    let document = MNode::parse_text(
        "entities.xml",
        r#"<entities>
            <entity entity-name="Period" package="t" no-update-stamp="true">
                <field name="periodId" type="id" is-pk="true"/>
                <field name="ownerId" type="id" audit-identity="true"/>
            </entity>
            <entity entity-name="Invalid" package="t" no-update-stamp="true">
                <field name="token" type="id" encrypt="true" audit-identity="true"/>
            </entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[document]).unwrap();
    let period = model.entity("t.Period").unwrap();
    assert!(period.field("ownerId").unwrap().audit_identity);
    assert!(!period.field("periodId").unwrap().audit_identity);
    assert!(model.entity("t.Invalid").is_err());
    assert_eq!(model.problems().len(), 1);
    assert!(model.problems()[0].contains("encrypted field token"));
}

#[test]
fn model_marks_survive_extensions_and_view_aliases_without_removing_storage() {
    let document = MNode::parse_text(
        "entities.xml",
        r#"<entities>
            <entity entity-name="Item" package="t" no-update-stamp="true" runtime="true">
                <field name="itemId" type="id" is-pk="true"/>
                <field name="label" type="id"/>
            </entity>
            <extend-entity entity-name="Item" package="t" deprecated="true">
                <field name="label" type="id" deprecated="true"/>
            </extend-entity>
            <view-entity entity-name="ItemView" package="t">
                <member-entity entity-alias="I" entity-name="t.Item"/>
                <alias name="caption" entity-alias="I" field="label"/>
            </view-entity>
            <entity entity-name="Search" package="t" no-update-stamp="true" rebuilt="true">
                <field name="itemId" type="id" is-pk="true"/>
            </entity>
            <entity entity-name="Conflict" package="t" runtime="true" rebuilt="true">
                <field name="itemId" type="id" is-pk="true"/>
            </entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[document]).unwrap();
    let item = model.entity("t.Item").unwrap();
    assert!(item.runtime && item.deprecated && !item.rebuilt);
    assert_eq!(item.field_names(), ["itemId", "label"]);
    assert!(!item.field("itemId").unwrap().deprecated);
    assert!(item.field("label").unwrap().deprecated);
    assert!(model.entity("t.ItemView").unwrap().alias("caption").unwrap().deprecated);
    let search = model.entity("t.Search").unwrap();
    assert!(search.rebuilt && !search.runtime && !search.deprecated);
    assert!(model.entity("t.Conflict").is_err());
    assert_eq!(model.problems().len(), 1);
}

#[test]
fn status_flow_field_requires_a_separate_text_column_and_status() {
    let doc = MNode::parse_text(
        "flows.xml",
        r#"<entities>
        <entity entity-name="Missing" package="t" no-update-stamp="true" status-flow-field="flow">
            <field name="statusId" type="id" is-pk="true"/>
        </entity>
        <entity entity-name="NoStatus" package="t" no-update-stamp="true" status-flow-field="flow">
            <field name="flow" type="id" is-pk="true"/>
        </entity>
        <entity entity-name="Wrong" package="t" no-update-stamp="true" status-flow-field="statusId">
            <field name="statusId" type="id" is-pk="true"/>
        </entity>
        <entity entity-name="Changeable" package="t" no-update-stamp="true" status-flow-field="flow">
            <field name="itemId" type="id" is-pk="true"/>
            <field name="statusId" type="id"/>
            <field name="flow" type="id"/>
        </entity>
        <entity entity-name="Fixed" package="t" no-update-stamp="true" status-flow-field="flow">
            <field name="itemId" type="id" is-pk="true"/>
            <field name="statusId" type="id"/>
            <field name="flow" type="id" create-only="true"/>
        </entity>
    </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[doc]).unwrap();
    // A flow field that an update can change is refused too: the next status change would be checked in its new flow.
    for name in ["t.Missing", "t.NoStatus", "t.Wrong", "t.Changeable"] {
        assert!(model.entity(name).is_err(), "{name}");
    }
    assert!(model.entity("t.Fixed").is_ok());
}

/// An alias of a member's key field is a key field of the view, but for one that says `is-pk="false"`.
#[test]
fn a_view_alias_may_leave_a_member_key_out_of_the_view_key() {
    let document = MNode::parse_text(
        "entities.xml",
        r#"<entities>
            <entity entity-name="Owner" package="t" no-update-stamp="true">
                <field name="ownerId" type="id" is-pk="true"/>
            </entity>
            <entity entity-name="Method" package="t" no-update-stamp="true">
                <field name="methodId" type="id" is-pk="true"/>
                <field name="ownerId" type="id"/>
            </entity>
            <view-entity entity-name="MethodDetail" package="t">
                <member-entity entity-alias="M" entity-name="t.Method"/>
                <member-entity entity-alias="O" entity-name="t.Owner" join-from-alias="M">
                    <key-map field-name="ownerId"/></member-entity>
                <alias-all entity-alias="M"/>
                <alias entity-alias="O" name="oOwnerId" field="ownerId" default-select="false" is-pk="false"/>
            </view-entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[document]).unwrap();
    assert!(model.problems().is_empty(), "{:?}", model.problems());
    let view = model.entity("t.MethodDetail").unwrap();
    assert_eq!(view.pk_field_names(), ["methodId"]);
    assert!(view.alias("oOwnerId").is_some());
}

/// A relationship marked `filter-through` leads to the record that holds the row, by its whole primary key.
#[test]
fn a_filter_through_mark_leads_to_the_record_that_holds_the_row() {
    let document = MNode::parse_text(
        "entities.xml",
        r#"<entities>
            <entity entity-name="Order" package="t" no-update-stamp="true">
                <field name="orderId" type="id" is-pk="true"/>
            </entity>
            <entity entity-name="Part" package="t" no-update-stamp="true">
                <field name="partId" type="id" is-pk="true"/>
                <field name="orderId" type="id"/>
                <relationship type="one" related="t.Order" filter-through="all"/>
            </entity>
            <entity entity-name="Note" package="t" no-update-stamp="true">
                <field name="noteId" type="id" is-pk="true"/>
                <field name="partId" type="id"/>
                <field name="aboutId" type="id"/>
                <relationship type="one-nofk" related="t.Part" filter-through="any" filter-empty="shared"/>
                <relationship type="one" title="About" related="t.Order" filter-through="any">
                    <key-map field-name="aboutId" related="orderId"/></relationship>
            </entity>
            <entity entity-name="Plain" package="t" no-update-stamp="true">
                <field name="orderId" type="id" is-pk="true"/>
                <relationship type="one" related="t.Order"/>
            </entity>
            <extend-entity entity-name="Plain" package="t">
                <field name="partId" type="id"/>
                <relationship type="one" related="t.Part" filter-through="all"/>
            </extend-entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[document]).unwrap();
    assert!(model.problems().is_empty(), "{:?}", model.problems());
    let parents = |name: &str| match &model.entity(name).unwrap().filter_parents {
        FilterParents::Held(parents) => parents.clone(),
        other => panic!("{name}: {other:?}"),
    };
    let parent = |entity: &str, keys: (&str, &str), through, empty| FilterParent {
        entity_name: entity.to_string(),
        key_pairs: vec![(keys.0.to_string(), keys.1.to_string())],
        through,
        empty,
    };
    assert_eq!(
        parents("t.Part"),
        [parent(
            "t.Order",
            ("orderId", "orderId"),
            FilterThrough::All,
            FilterEmpty::Nobody
        )]
    );
    assert_eq!(
        parents("t.Note"),
        [
            parent("t.Part", ("partId", "partId"), FilterThrough::Any, FilterEmpty::Shared),
            parent(
                "t.Order",
                ("aboutId", "orderId"),
                FilterThrough::Any,
                FilterEmpty::Nobody
            ),
        ]
    );
    assert_eq!(parents("t.Plain")[0].entity_name, "t.Part");
    assert_eq!(model.entity("t.Order").unwrap().filter_parents, FilterParents::None);
}

/// A mark that does not lead to one record is a problem of the model, and closes the entity to a filter set.
#[test]
fn a_filter_through_mark_needs_one_record_by_its_whole_key() {
    let document = MNode::parse_text(
        "entities.xml",
        r#"<entities>
            <entity entity-name="Order" package="t" no-update-stamp="true">
                <field name="orderId" type="id" is-pk="true"/>
                <relationship type="many" related="t.Part" filter-through="all"><key-map field-name="orderId"/></relationship>
            </entity>
            <entity entity-name="Part" package="t" no-update-stamp="true">
                <field name="orderId" type="id" is-pk="true"/>
                <field name="partSeqId" type="id" is-pk="true"/>
            </entity>
            <entity entity-name="HalfKey" package="t" no-update-stamp="true">
                <field name="orderId" type="id" is-pk="true"/>
                <relationship type="one-nofk" related="t.Part" filter-through="all"><key-map field-name="orderId"/></relationship>
            </entity>
            <entity entity-name="Self" package="t" no-update-stamp="true">
                <field name="selfId" type="id" is-pk="true"/>
                <field name="parentId" type="id"/>
                <relationship type="one" title="Parent" related="t.Self" filter-through="all">
                    <key-map field-name="parentId" related="selfId"/></relationship>
            </entity>
            <entity entity-name="Word" package="t" no-update-stamp="true">
                <field name="orderId" type="id" is-pk="true"/>
                <relationship type="one" related="t.Order" filter-through="some"/>
            </entity>
        </entities>"#,
    )
    .unwrap();
    let model = EntityModel::load(&id_conf(), &[document]).unwrap();
    for name in ["t.Order", "t.HalfKey", "t.Self", "t.Word"] {
        assert_eq!(
            model.entity(name).unwrap().filter_parents,
            FilterParents::Invalid,
            "{name}"
        );
        assert!(
            model
                .problems()
                .iter()
                .any(|problem| problem.contains(&format!("Entity {name} "))),
            "{name}: {:?}",
            model.problems()
        );
    }
    assert_eq!(model.problems().len(), 4);
}
