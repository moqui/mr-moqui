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

//! The reviewed list of the tables that kept their shape, in the order their foreign keys need: each Java table that
//! MR's entity of the same table has with Java's primary key and every Java column as a field (the review compared the
//! rehearsal's Java catalog, testdata/java-schema.tsv, with MR's entity definitions). Left out on purpose: MR's test
//! entities (`foo`, `test_entity`, `test_int_pk`); the instance entities, which convert with `AppInstance`
//! (Framework-Core.md 7); the security configuration of Java's artifacts (`artifact_group`, `artifact_group_member`,
//! `artifact_authz`, `artifact_authz_filter`, `entity_filter`, `entity_filter_set`), which the target's seed defines for
//! MR's and a site reviews by hand; and the running state of `artifact_tarpit` and `artifact_tarpit_lock`.
//! scripts/data-model/dispositions.py marks each of these tables `copy`.

use super::{c, Copied, Seed};

pub(in crate::etl::snapshot) static EARLY: [Copied; 255] = [
    Copied {
        seed: Seed::Kept,
        ..c("enumeration_type", "moqui.basic.EnumerationType", "enum_type_id")
    },
    Copied {
        seed: Seed::Kept,
        links: "parent_type_id",
        ..c("status_type", "moqui.basic.StatusType", "status_type_id")
    },
    Copied {
        seed: Seed::Kept,
        ..c("status_flow", "moqui.basic.StatusFlow", "status_flow_id")
    },
    Copied {
        seed: Seed::Kept,
        ..c("enumeration", "moqui.basic.Enumeration", "enum_id")
    },
    Copied {
        seed: Seed::Kept,
        ..c("status_item", "moqui.basic.StatusItem", "status_id")
    },
    c("data_source", "moqui.basic.DataSource", "data_source_id"),
    Copied {
        links: "owner_party_id",
        ..c("party", "mantle.party.Party", "party_id")
    },
    Copied {
        seed: Seed::Kept,
        links: "parent_type_id",
        ..c("role_type", "mantle.party.RoleType", "role_type_id")
    },
    Copied {
        seed: Seed::Kept,
        ..c("uom", "moqui.basic.Uom", "uom_id")
    },
    Copied {
        links: "template_agreement_id",
        ..c("agreement", "mantle.party.agreement.Agreement", "agreement_id")
    },
    Copied {
        seed: Seed::Kept,
        ..c("geo", "moqui.basic.Geo", "geo_id")
    },
    c(
        "agreement_assoc",
        "mantle.party.agreement.AgreementAssoc",
        "agreement_assoc_id",
    ),
    c(
        "shipment_box_type",
        "mantle.shipment.ShipmentBoxType",
        "shipment_box_type_id",
    ),
    c("product", "mantle.product.Product", "product_id"),
    c(
        "agreement_item",
        "mantle.party.agreement.AgreementItem",
        "agreement_id agreement_item_seq_id",
    ),
    c(
        "agreement_party",
        "mantle.party.agreement.AgreementParty",
        "agreement_id party_id role_type_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c(
            "service_register",
            "moqui.service.ServiceRegister",
            "service_register_id",
        )
    },
    c(
        "settlement_term",
        "mantle.account.invoice.SettlementTerm",
        "settlement_term_id",
    ),
    c(
        "agreement_term",
        "mantle.party.agreement.AgreementTerm",
        "agreement_term_id",
    ),
    c(
        "artifact_authz_failure",
        "moqui.security.ArtifactAuthzFailure",
        "failure_id",
    ),
    c("asset_pool", "mantle.product.asset.AssetPool", "asset_pool_id"),
    Copied {
        seed: Seed::Kept,
        ..c("geo_point", "moqui.basic.GeoPoint", "geo_point_id")
    },
    Copied {
        links: "parent_facility_id",
        ..c("facility", "mantle.facility.Facility", "facility_id")
    },
    c("container", "mantle.product.asset.Container", "container_id"),
    c("lot", "mantle.product.asset.Lot", "lot_id"),
    Copied {
        links: "parent_asset_id",
        later: "acquire_order_id acquire_order_item_seq_id acquire_shipment_id acquire_work_effort_id",
        ..c("asset", "mantle.product.asset.Asset", "asset_id")
    },
    Copied {
        seed: Seed::Kept,
        links: "parent_period_type_id",
        ..c(
            "time_period_type",
            "mantle.party.time.TimePeriodType",
            "time_period_type_id",
        )
    },
    Copied {
        links: "parent_period_id previous_period_id",
        ..c("time_period", "mantle.party.time.TimePeriod", "time_period_id")
    },
    Copied {
        later: "acctg_trans_id",
        ..c(
            "asset_depreciation",
            "mantle.product.asset.AssetDepreciation",
            "asset_id time_period_id",
        )
    },
    Copied {
        links: "parent_gl_account_id",
        ..c("gl_account", "mantle.ledger.account.GlAccount", "gl_account_id")
    },
    c(
        "asset_gl_appl",
        "mantle.product.asset.AssetGlAppl",
        "asset_id gl_account_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c(
            "product_meter_type",
            "mantle.product.maintenance.ProductMeterType",
            "product_meter_type_id",
        )
    },
    c(
        "product_meter",
        "mantle.product.maintenance.ProductMeter",
        "product_meter_id",
    ),
    Copied {
        later: "template_work_effort_id",
        ..c(
            "product_maintenance",
            "mantle.product.maintenance.ProductMaintenance",
            "product_maintenance_id",
        )
    },
    c("user_account", "moqui.security.UserAccount", "user_id"),
    Copied {
        later: "purchase_order_id task_work_effort_id",
        ..c(
            "asset_maintenance",
            "mantle.product.maintenance.AssetMaintenance",
            "asset_maintenance_id",
        )
    },
    c(
        "asset_registration",
        "mantle.product.maintenance.AssetRegistration",
        "asset_id asset_reg_seq_id",
    ),
    Copied {
        later: "order_id order_item_seq_id",
        ..c(
            "asset_reservation",
            "mantle.product.issuance.AssetReservation",
            "asset_reservation_id",
        )
    },
    c(
        "asset_type_gl_account",
        "mantle.ledger.config.AssetTypeGlAccount",
        "asset_type_gl_account_id",
    ),
    c("contact_mech", "mantle.party.contact.ContactMech", "contact_mech_id"),
    c(
        "telecom_number",
        "mantle.party.contact.TelecomNumber",
        "contact_mech_id",
    ),
    c(
        "postal_address",
        "mantle.party.contact.PostalAddress",
        "contact_mech_id",
    ),
    Copied {
        seed: Seed::Kept,
        links: "parent_type_id",
        ..c(
            "financial_account_type",
            "mantle.account.financial.FinancialAccountType",
            "fin_account_type_id",
        )
    },
    Copied {
        links: "replenish_payment_id",
        secret: "fin_account_code fin_account_pin",
        ..c(
            "financial_account",
            "mantle.account.financial.FinancialAccount",
            "fin_account_id",
        )
    },
    Copied {
        later: "payment_gateway_config_id",
        ..c(
            "payment_method",
            "mantle.account.method.PaymentMethod",
            "payment_method_id",
        )
    },
    c("bank_account", "mantle.account.method.BankAccount", "payment_method_id"),
    Copied {
        later: "payment_id",
        ..c(
            "bank_account_check",
            "mantle.account.method.BankAccountCheck",
            "payment_method_id check_number",
        )
    },
    Copied {
        seed: Seed::Kept,
        links: "parent_type_id",
        ..c(
            "benefit_type",
            "mantle.humanres.employment.BenefitType",
            "benefit_type_id",
        )
    },
    c(
        "carrier_shipment_box_type",
        "mantle.shipment.carrier.CarrierShipmentBoxType",
        "carrier_party_id shipment_box_type_id",
    ),
    c(
        "carrier_shipment_method",
        "mantle.shipment.carrier.CarrierShipmentMethod",
        "carrier_party_id shipment_method_enum_id",
    ),
    Copied {
        seed: Seed::Kept,
        links: "parent_type_id",
        ..c(
            "communication_event_type",
            "mantle.party.communication.CommunicationEventType",
            "communication_event_type_id",
        )
    },
    Copied {
        later: "marketing_campaign_id",
        ..c(
            "contact_list",
            "mantle.marketing.contact.ContactList",
            "contact_list_id",
        )
    },
    c(
        "contact_mech_purpose",
        "mantle.party.contact.ContactMechPurpose",
        "contact_mech_purpose_id",
    ),
    Copied {
        secret: "card_number",
        cleared: "card_security_code",
        // a hash of a card number gives the number back by trying each one
        dropped: "card_number_lookup_hash",
        ..c("credit_card", "mantle.account.method.CreditCard", "payment_method_id")
    },
    c(
        "credit_card_type_gl_account",
        "mantle.ledger.config.CreditCardTypeGlAccount",
        "credit_card_type_enum_id organization_party_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c(
            "data_document",
            "moqui.entity.document.DataDocument",
            "data_document_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.entity.document.DataDocument data_document_id",
        ..c(
            "data_document_condition",
            "moqui.entity.document.DataDocumentCondition",
            "data_document_id condition_seq_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.entity.document.DataDocument data_document_id",
        ..c(
            "data_document_field",
            "moqui.entity.document.DataDocumentField",
            "data_document_id field_seq_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.entity.document.DataDocument data_document_id",
        ..c(
            "data_document_link",
            "moqui.entity.document.DataDocumentLink",
            "data_document_id link_seq_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.entity.document.DataDocument data_document_id",
        ..c(
            "data_document_rel_alias",
            "moqui.entity.document.DataDocumentRelAlias",
            "data_document_id relationship_name",
        )
    },
    Copied {
        seed: Seed::Kept,
        guarded: "ip_allowed require_authc_factor",
        ..c("user_group", "moqui.security.UserGroup", "user_group_id")
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.entity.document.DataDocument data_document_id",
        ..c(
            "data_document_user_group",
            "moqui.entity.document.DataDocumentUserGroup",
            "data_document_id user_group_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        ..c("data_feed", "moqui.entity.feed.DataFeed", "data_feed_id")
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.entity.feed.DataFeed data_feed_id",
        ..c(
            "data_feed_document",
            "moqui.entity.feed.DataFeedDocument",
            "data_feed_id data_document_id",
        )
    },
    c("db_form", "moqui.screen.form.DbForm", "form_id"),
    c("db_form_field", "moqui.screen.form.DbFormField", "form_id field_name"),
    c(
        "db_form_field_attribute",
        "moqui.screen.form.DbFormFieldAttribute",
        "form_id field_name attribute_name",
    ),
    c(
        "db_form_field_ent_opts",
        "moqui.screen.form.DbFormFieldEntOpts",
        "form_id field_name sequence_num",
    ),
    c(
        "db_form_field_ent_opts_cond",
        "moqui.screen.form.DbFormFieldEntOptsCond",
        "form_id field_name sequence_num entity_field_name",
    ),
    c(
        "db_form_field_ent_opts_order",
        "moqui.screen.form.DbFormFieldEntOptsOrder",
        "form_id field_name sequence_num order_sequence_num",
    ),
    c(
        "db_form_field_option",
        "moqui.screen.form.DbFormFieldOption",
        "form_id field_name sequence_num",
    ),
    c(
        "db_form_user_group",
        "moqui.screen.form.DbFormUserGroup",
        "form_id user_group_id",
    ),
    c(
        "db_view_entity",
        "moqui.entity.view.DbViewEntity",
        "db_view_entity_name",
    ),
    Copied {
        links: "join_from_alias",
        ..c(
            "db_view_entity_member",
            "moqui.entity.view.DbViewEntityMember",
            "db_view_entity_name entity_alias",
        )
    },
    c(
        "db_view_entity_alias",
        "moqui.entity.view.DbViewEntityAlias",
        "db_view_entity_name field_alias",
    ),
    c(
        "db_view_entity_key_map",
        "moqui.entity.view.DbViewEntityKeyMap",
        "db_view_entity_name join_from_alias entity_alias field_name",
    ),
    Copied {
        later: "payment_id",
        ..c("deduction", "mantle.account.payment.Deduction", "deduction_id")
    },
    c("deliverable", "mantle.work.effort.Deliverable", "deliverable_id"),
    c("delivery", "mantle.shipment.carrier.Delivery", "delivery_id"),
    Copied {
        secret: "mail_password",
        ..c("email_server", "moqui.basic.email.EmailServer", "email_server_id")
    },
    Copied {
        seed: Seed::Kept,
        guarded: "from_address reply_to_addresses cc_addresses bcc_addresses bounce_address",
        ..c("email_template", "moqui.basic.email.EmailTemplate", "email_template_id")
    },
    Copied {
        links: "parent_email_message_id root_email_message_id",
        ..c("email_message", "moqui.basic.email.EmailMessage", "email_message_id")
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.basic.email.EmailTemplate email_template_id",
        ..c(
            "email_template_attachment",
            "moqui.basic.email.EmailTemplateAttachment",
            "email_template_id file_name",
        )
    },
    c(
        "empl_position_class",
        "mantle.humanres.position.EmplPositionClass",
        "empl_position_class_id",
    ),
    c("pay_grade", "mantle.humanres.rate.PayGrade", "pay_grade_id"),
    Copied {
        later: "budget_id budget_item_seq_id",
        ..c(
            "empl_position",
            "mantle.humanres.position.EmplPosition",
            "empl_position_id",
        )
    },
    c(
        "empl_position_class_work_type",
        "mantle.humanres.position.EmplPositionClassWorkType",
        "empl_position_class_id work_type_enum_id",
    ),
    c("employee", "mantle.humanres.employment.Employee", "party_id"),
    c(
        "party_relationship",
        "mantle.party.PartyRelationship",
        "party_relationship_id",
    ),
    c(
        "employment",
        "mantle.humanres.employment.Employment",
        "party_relationship_id",
    ),
    c(
        "employment_application",
        "mantle.humanres.employment.EmploymentApplication",
        "employment_application_id",
    ),
    Copied {
        secret: "target_password",
        ..c("entity_sync", "moqui.entity.sync.EntitySync", "entity_sync_id")
    },
    c(
        "entity_sync_artifact",
        "moqui.entity.sync.EntitySyncArtifact",
        "entity_sync_id artifact_group_id",
    ),
    Copied {
        seed: Seed::Kept,
        parent: "moqui.basic.Enumeration enum_group_enum_id",
        ..c(
            "enum_group_member",
            "moqui.basic.EnumGroupMember",
            "enum_group_enum_id enum_id",
        )
    },
    c(
        "facility_box_type",
        "mantle.facility.FacilityBoxType",
        "facility_id shipment_box_type_id",
    ),
    c(
        "facility_certification",
        "mantle.facility.FacilityCertification",
        "facility_certification_id",
    ),
    c(
        "facility_gl_appl",
        "mantle.facility.FacilityGlAppl",
        "facility_id gl_account_id",
    ),
    Copied {
        links: "parent_group_id",
        ..c("facility_group", "mantle.facility.FacilityGroup", "facility_group_id")
    },
    c(
        "facility_group_party",
        "mantle.facility.FacilityGroupParty",
        "facility_group_id party_id role_type_id",
    ),
    c(
        "facility_location",
        "mantle.facility.FacilityLocation",
        "facility_id location_seq_id",
    ),
    c(
        "facility_location_type",
        "mantle.facility.FacilityLocationType",
        "facility_id location_type_enum_id",
    ),
    c(
        "network_printer",
        "moqui.basic.print.NetworkPrinter",
        "network_printer_id",
    ),
    c(
        "facility_printer",
        "mantle.facility.FacilityPrinter",
        "facility_id printer_purpose_enum_id",
    ),
    Copied {
        later: "payment_id",
        ..c(
            "financial_account_auth",
            "mantle.account.financial.FinancialAccountAuth",
            "fin_account_auth_id",
        )
    },
    c(
        "financial_account_reason_gl_account",
        "mantle.ledger.config.FinancialAccountReasonGlAccount",
        "reason_enum_id organization_party_id",
    ),
    c(
        "financial_account_type_gl_account",
        "mantle.ledger.config.FinancialAccountTypeGlAccount",
        "fin_account_type_id organization_party_id",
    ),
    // the seed's saved forms and finds (its reports') are MR's; a site's own, of other ids, come with their fields
    Copied {
        seed: Seed::Kept,
        ..c("form_config", "moqui.screen.form.FormConfig", "form_config_id")
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.screen.form.FormConfig form_config_id",
        ..c(
            "form_config_field",
            "moqui.screen.form.FormConfigField",
            "form_config_id field_name",
        )
    },
    c(
        "form_config_user",
        "moqui.screen.form.FormConfigUser",
        "form_location user_id",
    ),
    c(
        "form_config_user_group",
        "moqui.screen.form.FormConfigUserGroup",
        "form_config_id user_group_id",
    ),
    c(
        "form_config_user_type",
        "moqui.screen.form.FormConfigUserType",
        "form_location user_id config_type_enum_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c("form_list_find", "moqui.screen.form.FormListFind", "form_list_find_id")
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.screen.form.FormListFind form_list_find_id",
        ..c(
            "form_list_find_field",
            "moqui.screen.form.FormListFindField",
            "form_list_find_id field_name",
        )
    },
    c(
        "form_list_find_user",
        "moqui.screen.form.FormListFindUser",
        "form_list_find_id user_id",
    ),
    c(
        "form_list_find_user_default",
        "moqui.screen.form.FormListFindUserDefault",
        "screen_location user_id",
    ),
    c(
        "form_list_find_user_group",
        "moqui.screen.form.FormListFindUserGroup",
        "form_list_find_id user_group_id",
    ),
    c("form_response", "moqui.screen.form.FormResponse", "form_response_id"),
    c(
        "form_response_answer",
        "moqui.screen.form.FormResponseAnswer",
        "form_response_answer_id",
    ),
    Copied {
        seed: Seed::Kept,
        parent: "moqui.basic.Geo geo_id",
        ..c("geo_assoc", "moqui.basic.GeoAssoc", "geo_id to_geo_id")
    },
    c(
        "gl_account_category",
        "mantle.ledger.account.GlAccountCategory",
        "gl_account_category_id",
    ),
    c(
        "gl_account_enum_appl",
        "mantle.ledger.account.GlAccountEnumAppl",
        "gl_account_id enum_id",
    ),
    c(
        "gl_account_group",
        "mantle.ledger.account.GlAccountGroup",
        "gl_account_group_id",
    ),
    c(
        "gl_account_group_member",
        "mantle.ledger.account.GlAccountGroupMember",
        "gl_account_id group_type_enum_id",
    ),
    c(
        "gl_account_org_time_period",
        "mantle.ledger.account.GlAccountOrgTimePeriod",
        "gl_account_id organization_party_id time_period_id",
    ),
    c(
        "gl_account_organization",
        "mantle.ledger.account.GlAccountOrganization",
        "gl_account_id organization_party_id",
    ),
    c(
        "gl_account_type_default",
        "mantle.ledger.config.GlAccountTypeDefault",
        "gl_account_type_enum_id organization_party_id",
    ),
    c("gl_journal", "mantle.ledger.transaction.GlJournal", "gl_journal_id"),
    Copied {
        later: "invoice_id invoice_item_seq_id to_invoice_id to_invoice_item_seq_id",
        ..c(
            "invoice_item_assoc",
            "mantle.account.invoice.InvoiceItemAssoc",
            "invoice_item_assoc_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        ..c(
            "localized_entity_field",
            "moqui.basic.LocalizedEntityField",
            "entity_name field_name pk_value locale",
        )
    },
    Copied {
        seed: Seed::Kept,
        ..c("localized_message", "moqui.basic.LocalizedMessage", "original locale")
    },
    Copied {
        seed: Seed::Kept,
        ..c("screen_theme", "moqui.screen.ScreenTheme", "screen_theme_id")
    },
    c("wiki_space", "moqui.resource.wiki.WikiSpace", "wiki_space_id"),
    c(
        "tax_gateway_config",
        "mantle.other.tax.TaxGatewayConfig",
        "tax_gateway_config_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c(
            "system_message_type",
            "moqui.service.message.SystemMessageType",
            "system_message_type_id",
        )
    },
    Copied {
        links: "pre_auth_message_remote_id product_store_id",
        secret: "password private_key shared_secret send_shared_secret",
        ..c(
            "system_message_remote",
            "moqui.service.message.SystemMessageRemote",
            "system_message_remote_id",
        )
    },
    Copied {
        dropped: "yot_po_config_id",
        ..c("product_store", "mantle.product.store.ProductStore", "product_store_id")
    },
    Copied {
        links: "parent_market_segment_id",
        ..c(
            "market_segment",
            "mantle.marketing.segment.MarketSegment",
            "market_segment_id",
        )
    },
    Copied {
        links: "parent_classification_id",
        ..c(
            "party_classification",
            "mantle.party.PartyClassification",
            "party_classification_id",
        )
    },
    c(
        "market_segment_classification",
        "mantle.marketing.segment.MarketSegmentClassification",
        "market_segment_id party_classification_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c(
            "uom_dimension_type",
            "moqui.basic.UomDimensionType",
            "uom_dimension_type_id",
        )
    },
    c(
        "market_segment_dimension",
        "mantle.marketing.segment.MarketSegmentDimension",
        "market_segment_id uom_dimension_type_id",
    ),
    c(
        "market_segment_geo",
        "mantle.marketing.segment.MarketSegmentGeo",
        "market_segment_id geo_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c(
            "measurement_type",
            "mantle.work.measurement.MeasurementType",
            "measurement_type_id",
        )
    },
    Copied {
        later: "work_effort_id",
        ..c("measurement", "mantle.work.measurement.Measurement", "measurement_id")
    },
    c(
        "notification_message",
        "moqui.security.user.NotificationMessage",
        "notification_message_id",
    ),
    c(
        "notification_message_user",
        "moqui.security.user.NotificationMessageUser",
        "notification_message_id user_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c("notification_topic", "moqui.security.user.NotificationTopic", "topic")
    },
    c(
        "notification_topic_user",
        "moqui.security.user.NotificationTopicUser",
        "topic user_id",
    ),
    c("organization", "mantle.party.Organization", "party_id"),
    c("party_badge", "mantle.party.PartyBadge", "party_badge_id"),
    Copied {
        seed: Seed::Kept,
        ..c(
            "party_setting_type",
            "mantle.party.PartySettingType",
            "party_setting_type_id",
        )
    },
    c(
        "party_relationship_setting",
        "mantle.party.PartyRelationshipSetting",
        "party_relationship_id party_setting_type_id",
    ),
    c("party_role", "mantle.party.PartyRole", "party_id role_type_id"),
    c(
        "party_setting",
        "mantle.party.PartySetting",
        "party_id party_setting_type_id",
    ),
    Copied {
        seed: Seed::Kept,
        parent: "mantle.party.PartySettingType party_setting_type_id",
        ..c(
            "party_setting_type_role",
            "mantle.party.PartySettingTypeRole",
            "party_setting_type_id role_type_id",
        )
    },
    c(
        "party_skill",
        "mantle.humanres.ability.PartySkill",
        "party_id skill_type_enum_id",
    ),
    c(
        "payment_method_file",
        "mantle.account.method.PaymentMethodFile",
        "payment_method_file_id",
    ),
    c(
        "payment_method_file_type",
        "mantle.account.method.PaymentMethodFileType",
        "payment_method_id file_type_enum_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c(
            "payroll_adj_calc_service",
            "mantle.humanres.employment.PayrollAdjCalcService",
            "adj_calc_service_id",
        )
    },
    c("tax_authority", "mantle.other.tax.TaxAuthority", "tax_authority_id"),
    Copied {
        seed: Seed::Kept,
        ..c(
            "payroll_adjustment",
            "mantle.humanres.employment.PayrollAdjustment",
            "payroll_adjustment_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "mantle.humanres.employment.PayrollAdjustment payroll_adjustment_id",
        ..c(
            "payroll_adjustment_detail",
            "mantle.humanres.employment.PayrollAdjustmentDetail",
            "payroll_adjustment_id detail_seq_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "mantle.humanres.employment.PayrollAdjustment payroll_adjustment_id",
        ..c(
            "payroll_adjustment_exempt",
            "mantle.humanres.employment.PayrollAdjustmentExempt",
            "payroll_adjustment_id tax_exempt_enum_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "mantle.humanres.employment.PayrollAdjustment payroll_adjustment_id",
        ..c(
            "payroll_adjustment_fed_stts",
            "mantle.humanres.employment.PayrollAdjustmentFedStts",
            "payroll_adjustment_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "mantle.humanres.employment.PayrollAdjustment payroll_adjustment_id",
        ..c(
            "payroll_adjustment_state_stts",
            "mantle.humanres.employment.PayrollAdjustmentStateStts",
            "payroll_adjustment_id tax_state_status_enum_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        ..c(
            "payroll_allowance",
            "mantle.humanres.employment.PayrollAllowance",
            "payroll_allowance_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        ..c(
            "payroll_std_deduction",
            "mantle.humanres.employment.PayrollStdDeduction",
            "payroll_std_deduction_id",
        )
    },
    Copied {
        secret: "mothers_maiden_name",
        ..c("person", "mantle.party.Person", "party_id")
    },
    c("print_job", "moqui.basic.print.PrintJob", "print_job_id"),
    c(
        "product_category",
        "mantle.product.category.ProductCategory",
        "product_category_id",
    ),
    c(
        "product_category_content",
        "mantle.product.category.ProductCategoryContent",
        "product_category_content_id",
    ),
    c(
        "product_category_gl_account",
        "mantle.ledger.config.ProductCategoryGlAccount",
        "product_category_id organization_party_id gl_account_type_enum_id",
    ),
    c(
        "product_category_ident",
        "mantle.product.category.ProductCategoryIdent",
        "product_category_ident_id",
    ),
    c(
        "product_feature",
        "mantle.product.feature.ProductFeature",
        "product_feature_id",
    ),
    c("product_content", "mantle.product.ProductContent", "product_content_id"),
    c(
        "product_facility",
        "mantle.facility.ProductFacility",
        "product_id facility_id",
    ),
    c(
        "product_facility_location",
        "mantle.facility.ProductFacilityLocation",
        "product_id facility_id location_seq_id",
    ),
    c(
        "product_feature_group",
        "mantle.product.feature.ProductFeatureGroup",
        "product_feature_group_id",
    ),
    c(
        "product_feature_iactn",
        "mantle.product.feature.ProductFeatureIactn",
        "product_feature_id to_product_feature_id",
    ),
    c(
        "product_gl_account",
        "mantle.ledger.config.ProductGlAccount",
        "product_id organization_party_id gl_account_type_enum_id",
    ),
    c(
        "product_gl_appl",
        "mantle.product.ProductGlAppl",
        "product_id gl_account_id",
    ),
    c(
        "product_store_approve",
        "mantle.product.store.ProductStoreApprove",
        "store_approve_id",
    ),
    c(
        "product_store_approve_param",
        "mantle.product.store.ProductStoreApproveParam",
        "store_approve_id parameter_name",
    ),
    c(
        "product_store_data_document",
        "mantle.product.store.ProductStoreDataDocument",
        "product_store_id type_enum_id",
    ),
    c(
        "product_store_group",
        "mantle.product.store.ProductStoreGroup",
        "product_store_group_id",
    ),
    Copied {
        later: "payment_gateway_config_id",
        ..c(
            "product_store_payment_gateway",
            "mantle.product.store.ProductStorePaymentGateway",
            "product_store_id payment_instrument_enum_id",
        )
    },
    c(
        "product_store_promotion",
        "mantle.product.store.ProductStorePromotion",
        "store_promotion_id",
    ),
    c(
        "product_store_promo_code",
        "mantle.product.store.ProductStorePromoCode",
        "promo_code_id",
    ),
    c(
        "product_store_promo_code_party",
        "mantle.product.store.ProductStorePromoCodeParty",
        "promo_code_id party_id",
    ),
    c(
        "product_store_promo_parameter",
        "mantle.product.store.ProductStorePromoParameter",
        "store_promotion_id parameter_name",
    ),
    c(
        "product_store_promo_product",
        "mantle.product.store.ProductStorePromoProduct",
        "store_promotion_id product_id",
    ),
    c(
        "product_store_ship_option",
        "mantle.product.store.ProductStoreShipOption",
        "product_store_id carrier_party_id shipment_method_enum_id",
    ),
    c(
        "shipping_gateway_config",
        "mantle.shipment.carrier.ShippingGatewayConfig",
        "shipping_gateway_config_id",
    ),
    c(
        "product_store_shipping_gateway",
        "mantle.product.store.ProductStoreShippingGateway",
        "product_store_id carrier_party_id",
    ),
    c(
        "product_store_wiki_content",
        "mantle.product.store.ProductStoreWikiContent",
        "store_wiki_content_id",
    ),
    c(
        "product_store_wiki_space",
        "mantle.product.store.ProductStoreWikiSpace",
        "store_wiki_space_id",
    ),
    c(
        "product_uom_dimension",
        "mantle.product.ProductUomDimension",
        "product_uom_dimension_id",
    ),
    Copied {
        later: "work_effort_id",
        ..c("rate_amount", "mantle.humanres.rate.RateAmount", "rate_amount_id")
    },
    Copied {
        links: "parent_category_id",
        ..c(
            "request_category",
            "mantle.request.RequestCategory",
            "request_category_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.basic.Enumeration role_group_enum_id",
        ..c(
            "role_group_member",
            "mantle.party.RoleGroupMember",
            "role_group_enum_id role_type_id",
        )
    },
    Copied {
        links: "parent_sales_forecast_id",
        ..c(
            "sales_forecast",
            "mantle.sales.forecast.SalesForecast",
            "sales_forecast_id",
        )
    },
    c(
        "sales_forecast_detail",
        "mantle.sales.forecast.SalesForecastDetail",
        "sales_forecast_id sales_forecast_detail_seq_id",
    ),
    c(
        "sales_opportunity_stage",
        "mantle.sales.opportunity.SalesOpportunityStage",
        "opportunity_stage_id",
    ),
    Copied {
        later: "marketing_campaign_id",
        ..c(
            "sales_opportunity",
            "mantle.sales.opportunity.SalesOpportunity",
            "sales_opportunity_id",
        )
    },
    c(
        "sales_opportunity_competitor",
        "mantle.sales.opportunity.SalesOpportunityCompetitor",
        "sales_opportunity_id competitor_party_id",
    ),
    Copied {
        later: "marketing_campaign_id",
        ..c(
            "tracking_code",
            "mantle.marketing.tracking.TrackingCode",
            "tracking_code_id",
        )
    },
    c(
        "sales_opportunity_tracking",
        "mantle.sales.opportunity.SalesOpportunityTracking",
        "sales_opportunity_id tracking_code_id",
    ),
    Copied {
        seed: Seed::Kept,
        ..c(
            "screen_document",
            "moqui.screen.ScreenDocument",
            "screen_location doc_index",
        )
    },
    c(
        "screen_scheduled",
        "moqui.screen.ScreenScheduled",
        "screen_scheduled_id",
    ),
    c(
        "screen_scheduled_lock",
        "moqui.screen.ScreenScheduledLock",
        "screen_scheduled_id",
    ),
    Copied {
        seed: Seed::Kept,
        parent: "moqui.screen.ScreenTheme screen_theme_id",
        ..c(
            "screen_theme_icon",
            "moqui.screen.ScreenThemeIcon",
            "screen_theme_id text_pattern",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.screen.ScreenTheme screen_theme_id",
        ..c(
            "screen_theme_resource",
            "moqui.screen.ScreenThemeResource",
            "screen_theme_id sequence_num",
        )
    },
    Copied {
        seed: Seed::Kept,
        guarded: "paused",
        ..c("service_job", "moqui.service.job.ServiceJob", "job_name")
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.service.job.ServiceJob job_name",
        ..c(
            "service_job_parameter",
            "moqui.service.job.ServiceJobParameter",
            "job_name parameter_name",
        )
    },
    c("service_job_run", "moqui.service.job.ServiceJobRun", "job_run_id"),
    Copied {
        cleared: "job_run_id",
        ..c(
            "service_job_run_lock",
            "moqui.service.job.ServiceJobRunLock",
            "job_name",
        )
    },
    c(
        "service_job_user",
        "moqui.service.job.ServiceJobUser",
        "job_name user_id",
    ),
    Copied {
        later: "shipment_id",
        ..c(
            "shipment_content",
            "mantle.shipment.ShipmentContent",
            "shipment_content_id",
        )
    },
    c(
        "shipping_gateway_box_type",
        "mantle.shipment.carrier.ShippingGatewayBoxType",
        "shipping_gateway_config_id shipment_box_type_id",
    ),
    c(
        "shipping_gateway_carrier",
        "mantle.shipment.carrier.ShippingGatewayCarrier",
        "shipping_gateway_config_id carrier_party_id",
    ),
    c(
        "shipping_gateway_method",
        "mantle.shipment.carrier.ShippingGatewayMethod",
        "shipping_gateway_config_id carrier_party_id shipment_method_enum_id",
    ),
    c(
        "shipping_gateway_option",
        "mantle.shipment.carrier.ShippingGatewayOption",
        "shipping_gateway_config_id option_enum_id",
    ),
    Copied {
        seed: Seed::Kept,
        parent: "moqui.basic.StatusFlow status_flow_id",
        ..c(
            "status_flow_item",
            "moqui.basic.StatusFlowItem",
            "status_flow_id status_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.basic.StatusFlow status_flow_id",
        ..c(
            "status_flow_transition",
            "moqui.basic.StatusFlowTransition",
            "status_flow_id status_id to_status_id",
        )
    },
    Copied {
        seed: Seed::Kept,
        ..c(
            "subscreens_default",
            "moqui.screen.SubscreensDefault",
            "screen_location default_seq_id",
        )
    },
    c(
        "subscreens_item",
        "moqui.screen.SubscreensItem",
        "screen_location subscreen_name user_group_id",
    ),
    Copied {
        links: "parent_resource_id",
        ..c(
            "subscription_resource",
            "mantle.product.subscription.SubscriptionResource",
            "subscription_resource_id",
        )
    },
    c("visit", "moqui.server.Visit", "visit_id"),
    Copied {
        links: "ack_message_id parent_message_id",
        later: "invoice_id order_id return_id shipment_id",
        ..c(
            "system_message",
            "moqui.service.message.SystemMessage",
            "system_message_id",
        )
    },
    c(
        "system_message_enum_map",
        "moqui.service.message.SystemMessageEnumMap",
        "system_message_remote_id enum_id",
    ),
    c(
        "tax_authority_category",
        "mantle.other.tax.TaxAuthorityCategory",
        "tax_authority_id product_category_id",
    ),
    c("timesheet", "mantle.work.time.Timesheet", "timesheet_id"),
    Copied {
        links: "parent_entry_id",
        later: "invoice_id invoice_item_seq_id vendor_invoice_id vendor_invoice_item_seq_id work_effort_id",
        ..c("time_entry", "mantle.work.time.TimeEntry", "time_entry_id")
    },
    Copied {
        seed: Seed::Kept,
        parent: "moqui.basic.Enumeration uom_dim_type_group_enum_id",
        ..c(
            "uom_dim_type_group_member",
            "moqui.basic.UomDimTypeGroupMember",
            "uom_dim_type_group_enum_id uom_dimension_type_id",
        )
    },
    Copied {
        secret: "factor_option",
        ..c("user_authc_factor", "moqui.security.UserAuthcFactor", "factor_id")
    },
    c(
        "user_group_preference",
        "moqui.security.UserGroupPreference",
        "user_group_id preference_key",
    ),
    c(
        "user_group_screen_theme",
        "moqui.security.UserGroupScreenTheme",
        "user_group_id screen_theme_type_enum_id",
    ),
    c("user_login_key", "moqui.security.UserLoginKey", "login_key"),
    Copied {
        seed: Seed::Kept,
        ..c("user_permission", "moqui.security.UserPermission", "user_permission_id")
    },
    c(
        "user_preference",
        "moqui.security.UserPreference",
        "user_id preference_key",
    ),
    c(
        "user_screen_theme",
        "moqui.security.UserScreenTheme",
        "user_id screen_theme_type_enum_id",
    ),
    c("visitor", "moqui.server.Visitor", "visitor_id"),
    c("wiki_page", "moqui.resource.wiki.WikiPage", "wiki_page_id"),
    c("wiki_blog", "moqui.resource.wiki.WikiBlog", "wiki_blog_id"),
    c(
        "wiki_page_category",
        "moqui.resource.wiki.WikiPageCategory",
        "wiki_page_category_id",
    ),
    c(
        "wiki_blog_category",
        "moqui.resource.wiki.WikiBlogCategory",
        "wiki_page_category_id wiki_blog_id",
    ),
    c(
        "wiki_page_alias",
        "moqui.resource.wiki.WikiPageAlias",
        "wiki_space_id alias_path",
    ),
    c(
        "wiki_page_category_member",
        "moqui.resource.wiki.WikiPageCategoryMember",
        "wiki_page_category_id wiki_page_id",
    ),
    c(
        "wiki_page_history",
        "moqui.resource.wiki.WikiPageHistory",
        "wiki_page_id history_seq_id",
    ),
    c(
        "wiki_page_user",
        "moqui.resource.wiki.WikiPageUser",
        "wiki_page_id user_id",
    ),
    c(
        "wiki_space_user",
        "moqui.resource.wiki.WikiSpaceUser",
        "wiki_space_id user_id",
    ),
    c(
        "work_effort_category",
        "mantle.work.effort.WorkEffortCategory",
        "work_effort_category_id",
    ),
    Copied {
        later: "work_effort_id",
        ..c(
            "work_effort_content",
            "mantle.work.effort.WorkEffortContent",
            "work_effort_content_id",
        )
    },
    c(
        "work_type_gl_override",
        "mantle.humanres.employment.WorkTypeGlOverride",
        "organization_party_id work_type_enum_id item_type_enum_id",
    ),
    c(
        "work_type_risk_class",
        "mantle.humanres.employment.WorkTypeRiskClass",
        "geo_id work_type_enum_id",
    ),
];

pub(in crate::etl::snapshot) static LATE: [Copied; 33] = [
    c(
        "asset_issuance_party",
        "mantle.product.issuance.AssetIssuanceParty",
        "asset_issuance_id party_id role_type_id",
    ),
    c(
        "asset_maintenance_order_item",
        "mantle.product.maintenance.AssetMaintenanceOrderItem",
        "asset_maintenance_id order_id order_item_seq_id",
    ),
    c(
        "communication_event_product",
        "mantle.party.communication.CommunicationEventProduct",
        "product_id communication_event_id",
    ),
    c(
        "contact_list_comm_status",
        "mantle.marketing.contact.ContactListCommStatus",
        "contact_list_id communication_event_id contact_mech_id",
    ),
    c(
        "invoice_contact_mech",
        "mantle.account.invoice.InvoiceContactMech",
        "invoice_id contact_mech_purpose_id contact_mech_id",
    ),
    c(
        "invoice_email_message",
        "mantle.account.invoice.InvoiceEmailMessage",
        "invoice_id email_message_id",
    ),
    c(
        "invoice_item_detail",
        "mantle.account.invoice.InvoiceItemDetail",
        "invoice_item_detail_id",
    ),
    c(
        "order_email_message",
        "mantle.order.OrderEmailMessage",
        "order_id email_message_id",
    ),
    c(
        "order_item_form_response",
        "mantle.order.OrderItemFormResponse",
        "order_id order_item_seq_id form_response_id",
    ),
    c(
        "order_promo_code",
        "mantle.order.OrderPromoCode",
        "order_id promo_code_id",
    ),
    c(
        "order_system_message",
        "mantle.order.OrderSystemMessage",
        "order_id system_message_id",
    ),
    c(
        "request_email_message",
        "mantle.request.RequestEmailMessage",
        "request_id email_message_id",
    ),
    c(
        "request_item",
        "mantle.request.RequestItem",
        "request_id request_item_seq_id",
    ),
    c(
        "request_item_assoc",
        "mantle.request.RequestItemAssoc",
        "request_id request_item_seq_id other_request_id other_request_item_seq_id",
    ),
    c(
        "request_work_effort",
        "mantle.request.RequestWorkEffort",
        "request_id work_effort_id",
    ),
    c(
        "requirement_order_item",
        "mantle.request.requirement.RequirementOrderItem",
        "requirement_id order_id order_item_seq_id",
    ),
    c(
        "requirement_request_item",
        "mantle.request.requirement.RequirementRequestItem",
        "requirement_id request_id request_item_seq_id",
    ),
    c(
        "sales_opportunity_order",
        "mantle.sales.opportunity.SalesOpportunityOrder",
        "sales_opportunity_id order_id",
    ),
    c(
        "sales_opportunity_work_effort",
        "mantle.sales.opportunity.SalesOpportunityWorkEffort",
        "sales_opportunity_id work_effort_id",
    ),
    c(
        "shipment_email_message",
        "mantle.shipment.ShipmentEmailMessage",
        "shipment_id email_message_id",
    ),
    c(
        "tracking_code_order",
        "mantle.marketing.tracking.TrackingCodeOrder",
        "order_id tracking_code_type_enum_id",
    ),
    c(
        "wiki_page_communication_event",
        "mantle.party.communication.WikiPageCommunicationEvent",
        "wiki_page_id communication_event_id",
    ),
    c(
        "wiki_page_request",
        "mantle.request.WikiPageRequest",
        "wiki_page_id request_id",
    ),
    c(
        "wiki_page_work_effort",
        "mantle.work.effort.WikiPageWorkEffort",
        "wiki_page_id work_effort_id",
    ),
    c(
        "work_effort_asset_needed",
        "mantle.work.effort.WorkEffortAssetNeeded",
        "work_effort_id asset_product_id",
    ),
    c(
        "work_effort_billing",
        "mantle.work.effort.WorkEffortBilling",
        "work_effort_id invoice_id invoice_item_seq_id",
    ),
    c(
        "work_effort_category_appl",
        "mantle.work.effort.WorkEffortCategoryAppl",
        "work_effort_id work_effort_category_id",
    ),
    c(
        "work_effort_deliverable_prod",
        "mantle.work.effort.WorkEffortDeliverableProd",
        "work_effort_id deliverable_id",
    ),
    c(
        "work_effort_facility",
        "mantle.work.effort.WorkEffortFacility",
        "work_effort_id facility_id",
    ),
    c(
        "work_effort_invoice",
        "mantle.work.effort.WorkEffortInvoice",
        "invoice_id work_effort_id",
    ),
    c(
        "work_effort_skill_standard",
        "mantle.work.effort.WorkEffortSkillStandard",
        "work_effort_id skill_type_enum_id",
    ),
    c(
        "request_item_order",
        "mantle.request.RequestItemOrder",
        "request_item_order_id",
    ),
    // create-only (its entity's): written whole once its payment, invoice and order are, its reversal of an earlier one
    // with it; only the reversal of it, which may come later, is filled by a pass
    Copied {
        links: "reversed_by_trans_id",
        ..c(
            "financial_account_trans",
            "mantle.account.financial.FinancialAccountTrans",
            "fin_account_trans_id",
        )
    },
];

/// Other sets' tables whose reference to a row written after them their sets leave empty ([`super::deferring`]) and
/// `java-copy-late` fills by its `<table>_filled` pass, in the rows the target holds under their Java keys: a
/// `financial_account_trans` row (create-only, so written whole in `java-copy-late`, after the payments, invoices and
/// orders it names) of `java-invoices`', `java-owners`', `java-payments`' and `java-ledger`'s rows, a refund payment of
/// a return item, an issuance or receipt of an order line's billing. An order item is not here: `java-orders` gives a
/// seller's part another key.
pub(in crate::etl::snapshot) static FILLED: [Copied; 5] = [
    Copied {
        later: "fin_account_trans_id",
        ..c("payment", "mantle.account.payment.Payment", "payment_id")
    },
    Copied {
        later: "fin_account_trans_id",
        ..c(
            "invoice_item",
            "mantle.account.invoice.InvoiceItem",
            "invoice_id invoice_item_seq_id",
        )
    },
    // and the refund payment java-payments writes after java-owners
    Copied {
        later: "fin_account_trans_id refund_payment_id",
        ..c(
            "return_item",
            "mantle.order.return.ReturnItem",
            "return_id return_item_seq_id",
        )
    },
    // a posting of java-payments or java-ledger, each under its Java id
    Copied {
        later: "fin_account_trans_id",
        ..c("acctg_trans", "mantle.ledger.transaction.AcctgTrans", "acctg_trans_id")
    },
    // the issuance and receipt java-owners writes after java-orders
    Copied {
        later: "asset_issuance_id asset_receipt_id",
        ..c(
            "order_item_billing",
            "mantle.order.OrderItemBilling",
            "order_item_billing_id",
        )
    },
];
