"""Check assignment mappings against populated tables from the frozen Java schema."""

import hashlib
import json
import os
import re
import socket
import secrets
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path.cwd()
WORK = ROOT / "target/data-model"
JAVA = WORK / "java"
sys.path.insert(0, str(ROOT / "scripts/data-model"))
from postgres_single import execute, report

os.umask(0o077)
binary = Path(sys.argv[1]).resolve()
import binary as build  # noqa: E402

build.check(binary, ROOT)
snapshot = json.loads((JAVA / "source.json").read_text())["snapshot"]
assert hashlib.sha256((JAVA / "source.dump").read_bytes()).hexdigest() == snapshot
work = Path(tempfile.mkdtemp(prefix="assignments-", dir=WORK))
print(work, flush=True)
sets = {
    "java-work-links": ["work_effort_assoc", "work_effort_recurrence_instance"],
    "java-work-assignments": ["work_effort_party", "work_effort_product", "work_effort_asset_assign", "work_effort_contact_mech"],
    "java-asset-links": ["asset_party_assignment", "asset_meter", "asset_pool_party", "asset_pool_store"],
}
people = sys.argv[2:] == ["--people"]
business = sys.argv[2:] == ["--business-roles"]
marketing = sys.argv[2:] == ["--marketing"]
store = sys.argv[2:] == ["--store-policies"]
if store:
    sets = {"java-store-policies": ["product_store_setting", "product_store_email"]}
owners = sys.argv[2:] == ["--owners"]
owner_packages = {
    "budget": "mantle.other.budget",
    "budget_item": "mantle.other.budget",
    "budget_item_detail": "mantle.other.budget",
    "budget_party": "mantle.other.budget",
    "budget_revision": "mantle.other.budget",
    "budget_revision_impact": "mantle.other.budget",
    "tax_statement": "mantle.other.tax",
    "return_header": "mantle.order.return",
    "return_item": "mantle.order.return",
    "return_item_billing": "mantle.order.return",
    "request": "mantle.request",
    "requirement": "mantle.request.requirement",
    "work_effort": "mantle.work.effort",
    "asset_receipt": "mantle.product.receipt",
    "asset_issuance": "mantle.product.issuance",
    "asset_detail": "mantle.product.asset",
    "physical_inventory": "mantle.product.asset",
    "physical_inventory_count": "mantle.product.asset",
    "product_review": "mantle.product",
    "subscription": "mantle.product.subscription",
}
if owners:
    sets = {"java-owners": list(owner_packages)}
orders = sys.argv[2:] == ["--orders"]
ledger = sys.argv[2:] == ["--ledger"]
payments = sys.argv[2:] == ["--payments"]
invoices = payments or sys.argv[2:] == ["--invoices"]
if invoices:
    sets = {"java-invoices": ["invoice", "invoice_organization", "invoice_item", "invoice_party"]}
shipment_tables = ["shipment", "shipment_item", "shipment_route_segment", "shipment_package", "shipment_package_content",
                   "shipment_package_route_seg", "shipment_package_label"]
if orders:
    # the shipments come first: the order set's shipment lines name their items
    sets = {"java-shipments": shipment_tables, "java-orders": ["order_header", "order_part", "order_item", "order_part_contact_mech", "order_part_party",
                            "order_part_term", "order_item_party", "order_item_work_effort", "order_item_billing",
                            "shipment_item_source", "order_content"]}
if payments or orders:
    sets["java-payments"] = ["payment", "payment_application", "payment_organization", "payment_leg", "acctg_trans",
                             "acctg_trans_entry", "payment_method_trans"]
if orders:
    sets["java-payments"].append("payment_gateway_response")
if ledger:
    sets = {"java-ledger": ["acctg_trans", "acctg_trans_entry", "payment_method_trans"]}
content = sys.argv[2:] == ["--content"]
if content:
    stored = ["db_resource", "db_resource_file", "db_resource_file_history"]
    sets = {"java-files": stored, "java-content": ["record_content", "protected_content_use", "party_content"]}
prices = sys.argv[2:] == ["--prices"]
if prices:
    sets = {"java-prices": ["product_price_modify", "product_price_modify_parameter", "product_price"]}
audit = sys.argv[2:] == ["--audit"]
if audit:
    # Run last in each target, over the key maps of the sets before it.
    # the shipments before the orders, whose shipment lines name their items
    sets = {"java-sequences": ["sequence_value_item"], "java-party-contacts": ["party_contact_mech"], "java-asset-links": sets["java-asset-links"],
            "java-shipments": shipment_tables,
            "java-orders": ["order_header", "order_part", "order_item", "order_part_contact_mech", "order_part_party",
                            "order_part_term", "order_item_party", "order_item_work_effort", "order_item_billing",
                            "shipment_item_source", "order_content"],
            "java-audit": ["entity_audit_log"]}
notes = sys.argv[2:] == ["--notes"]
if notes:
    sets = {"java-notes": ["communication_event", "communication_event_party", "request_comm_event",
                           "work_effort_comm_event", "order_communication_event", "communication_event_record",
                           "communication_event_purpose"]}
assert ledger or audit or prices or notes or content or orders or invoices or owners or store or people or business or marketing or len(sys.argv) == 2
marketing_packages = {
    "marketing_campaign": "mantle.marketing.campaign",
    "marketing_campaign_party": "mantle.marketing.campaign",
    "contact_list_party": "mantle.marketing.contact",
    "market_segment_party": "mantle.marketing.segment",
    "tracking_code_visit": "mantle.marketing.tracking",
    "contact_list_policy": "mantle.marketing.contact",
}
if marketing:
    sets = {"java-marketing": list(marketing_packages)}
role_packages = {
    "gl_account_category_member": "mantle.ledger.account",
    "tax_authority_party": "mantle.other.tax",
    "request_party": "mantle.request",
    "requirement_party": "mantle.request.requirement",
    "sales_opportunity_party": "mantle.sales.opportunity",
}
if business:
    sets = {"java-business-roles": list(role_packages)}
if people:
    sets = {"java-people": [
        "empl_position_class_party", "empl_position_party", "employment_benefit", "employment_salary",
        "pay_grade_salary", "payroll_adj_calc_parameter", "payroll_garnish_min_wage", "empl_position_class_skill",
        "employment_leave", "employment_pay_history", "employment_pay_detail",
    ]}
tables = [t for names in sets.values() for t in names]


def artifact(name):
    entity = "".join(x.title() for x in name.split("_"))
    package = "mantle.work.effort" if name.startswith("work_") else (
        "mantle.product.maintenance" if name == "asset_meter" else "mantle.product.asset"
    )
    if notes:
        package = {"request_comm_event": "mantle.request", "order_communication_event": "mantle.order",
                   "work_effort_comm_event": "mantle.work.effort"}.get(name, "mantle.party.communication")
    if prices:
        package = "mantle.product"
    if content:
        package = {"record_content": "mantle.record", "party_content": "mantle.party"}.get(name, "moqui.resource")
    if audit and not name.startswith("asset_"):
        package = {"party_contact_mech": "mantle.party.contact", "entity_audit_log": "moqui.entity",
                   "sequence_value_item": "moqui.entity",
                   "shipment_item_source": "mantle.shipment"}.get(name, "mantle.shipment" if name.startswith("shipment")
                                                                  else "mantle.order")
    if invoices:
        package = "mantle.account.invoice"
    if orders:
        package = "mantle.shipment" if name.startswith("shipment") else "mantle.order"
    if (payments or orders or ledger) and name in sets.get("java-payments", sets.get("java-ledger", [])):
        package = "mantle.ledger.transaction" if name.startswith("acctg_") else (
            "mantle.account.method" if name in ("payment_method_trans", "payment_gateway_response")
            else "mantle.account.payment")
    if owners:
        package = owner_packages[name]
    if store:
        package = "mantle.product.store"
    if marketing:
        package = marketing_packages[name]
    if business:
        package = role_packages[name]
    if people:
        area = "position" if name.startswith("empl_") else "rate" if name == "pay_grade_salary" else "employment"
        package = "mantle.humanres." + area
    return (f'<moqui.security.ArtifactGroupMember artifactGroupId="ProofTypes" artifactTypeEnumId="AT_ENTITY" '
            f'nameIsPattern="N" inheritAuthz="N" artifactName="{package}.{entity}"/>')



password = secrets.token_hex(20)
# A synthetic operator confined to the two disposable, non-serving targets.
operator = work / "operator.xml"
reversal_auth = """<moqui.security.ArtifactGroup artifactGroupId="ProofPosting" description="Link imported reversals"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofPosting" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N"
        inheritAuthz="N" artifactName="mantle.ledger.transaction.AcctgTrans"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotLink" userGroupId="ImportMapping" artifactGroupId="ProofPosting"
        authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_UPDATE"/>""" if payments or orders or notes or ledger else ""
if notes:
    reversal_auth = reversal_auth.replace("mantle.ledger.transaction.AcctgTrans", "mantle.party.communication.CommunicationEvent").replace("Link imported reversals", "Link imported messages")
if audit:
    reversal_auth = """<moqui.security.ArtifactGroup artifactGroupId="ProofRaise" description="Raise the sequences"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofRaise" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N"
        inheritAuthz="N" artifactName="moqui.entity.SequenceValueItem"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="SequenceRaise" userGroupId="ImportMapping" artifactGroupId="ProofRaise"
        authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_UPDATE"/>"""
operator.write_text(f"""<entity-facade-xml type="install">
    <moqui.security.UserAccount userId="IMPORT_OPERATOR" username="operator" userFullName="Import operator"
        currentPassword="{hashlib.sha1(password.encode()).hexdigest()}" passwordHashType="SHA" locale="en_US" timeZone="UTC"/>
    <moqui.security.UserGroupMember userGroupMemberId="ProofOperator" userGroupId="ADMIN" userId="IMPORT_OPERATOR" fromDate="1265184000000"/>
    <moqui.security.UserGroup userGroupId="ImportMapping" description="Offline mapping operator"/>
    <moqui.security.UserGroupMember userGroupMemberId="ProofOperatorScope" userGroupId="ImportMapping" userId="IMPORT_OPERATOR" fromDate="1265184000000"/>
    <moqui.security.ArtifactGroup artifactGroupId="ProofTypes" description="Proof mappings"/>
    {reversal_auth}
    {"".join(artifact(t) for t in tables)}
    <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotCreate" userGroupId="ImportMapping" artifactGroupId="ProofTypes" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_CREATE"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotView" userGroupId="ImportMapping" artifactGroupId="ProofTypes" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_VIEW"/>
    <moqui.security.ArtifactGroup artifactGroupId="ProofMeta" description="Check sequence reservations"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofMeta" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N" inheritAuthz="N" artifactName="moqui.entity.SequenceValueItem"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotMeta" userGroupId="ImportMapping" artifactGroupId="ProofMeta" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_VIEW"/>
</entity-facade-xml>""")
parents = work / "parents.xml"
business_parents = """<entity-facade-xml type="install">
<mantle.party.Party partyId="PROOF_A" partyTypeEnumId="PtyOrganization"/>
<mantle.party.Party partyId="PROOF_B" partyTypeEnumId="PtyPerson"/>
<mantle.ledger.account.GlAccount glAccountId="PROOF_ACCOUNT" glAccountClassEnumId="GEN_ADMIN_EXPENSE" accountName="Test expense"/>
<mantle.ledger.account.GlAccountCategory glAccountCategoryId="PROOF_CAT"/>
<mantle.other.tax.TaxAuthority taxAuthorityId="PROOF_TAX"/>
<mantle.request.Request requestId="PROOF_CASE"/>
<mantle.request.requirement.Requirement requirementId="PROOF_REQ"/>
<mantle.sales.opportunity.SalesOpportunity salesOpportunityId="PROOF_DEAL"/>
</entity-facade-xml>"""
store_parents = """<entity-facade-xml type="install">
<mantle.product.store.ProductStore productStoreId="PROOF_STORE" storeName="Test store"/>
<moqui.basic.email.EmailTemplate emailTemplateId="PROOF_TEMPLATE" description="Test notification"/>
</entity-facade-xml>"""
marketing_parents = """<entity-facade-xml type="install">
<mantle.party.Party partyId="PROOF_ORG" partyTypeEnumId="PtyOrganization"/>
<mantle.party.Party partyId="PROOF_PARTY" partyTypeEnumId="PtyPerson"/>
<mantle.marketing.contact.ContactList contactListId="PROOF_LIST"/>
<mantle.marketing.segment.MarketSegment marketSegmentId="PROOF_SEGMENT"/>
<mantle.marketing.tracking.TrackingCode trackingCodeId="PROOF_CODE"/>
<moqui.server.Visit visitId="PROOF_VISIT" fromDate="1265184000000"/>
<moqui.basic.email.EmailTemplate emailTemplateId="PROOF_TEMPLATE" description="Test notification"/>
<moqui.basic.email.EmailTemplate emailTemplateId="PROOF_VERIFY" description="Test verification"/>
</entity-facade-xml>"""
people_parents = """<entity-facade-xml type="install">
<mantle.party.Party partyId="PROOF_PARTY" partyTypeEnumId="PtyPerson"/>
<mantle.party.Party partyId="PROOF_ORG" partyTypeEnumId="PtyOrganization"/>
<mantle.party.PartyRelationship partyRelationshipId="PROOF_JOB" fromPartyId="PROOF_PARTY" toPartyId="PROOF_ORG" relationshipTypeEnumId="PrtEmployee" fromDate="1265184000000"/>
<mantle.humanres.employment.Employment partyRelationshipId="PROOF_JOB"/>
<mantle.humanres.position.EmplPositionClass emplPositionClassId="PROOF_CLASS" title="Test"/>
<mantle.humanres.position.EmplPosition emplPositionId="PROOF_POS" emplPositionClassId="PROOF_CLASS"/>
<moqui.basic.Enumeration enumId="PROOF_SKILL" enumTypeId="SkillType"/>
<mantle.humanres.employment.BenefitType benefitTypeId="PROOF_BEN"/>
<mantle.humanres.rate.PayGrade payGradeId="PROOF_GRADE"/>
<moqui.service.ServiceRegister serviceRegisterId="PROOF_REGISTER" serviceTypeEnumId="PayrollAdjustmentCalc"/>
<mantle.humanres.employment.PayrollAdjCalcService adjCalcServiceId="PROOF_ADJ" serviceRegisterId="PROOF_REGISTER"/>
</entity-facade-xml>"""
work_parents = """<entity-facade-xml type="install">
<mantle.work.effort.WorkEffort workEffortId="PROOF_JOB" workEffortTypeEnumId="WetTask" statusId="WeInPlanning"/>
<mantle.work.effort.WorkEffort workEffortId="PROOF_INSTANCE" workEffortTypeEnumId="WetTask" statusId="WeInPlanning"/>
<mantle.work.effort.WorkEffort workEffortId="PROOF_OTHER" workEffortTypeEnumId="WetTask" statusId="WeInPlanning"/>
<mantle.party.Party partyId="PROOF_PARTY" partyTypeEnumId="PtyPerson"/>
<mantle.party.contact.ContactMech contactMechId="PROOF_EMAIL" contactMechTypeEnumId="CmtEmailAddress" infoString="proof@example.org"/>
<mantle.product.Product productId="PROOF_PRODUCT" productName="Test item"/>
<mantle.product.maintenance.ProductMeter productMeterId="PROOF_METER" productId="PROOF_PRODUCT"/>
<mantle.product.asset.Asset assetId="PROOF_ASSET" productId="PROOF_PRODUCT"/>
<mantle.product.asset.AssetPool assetPoolId="PROOF_POOL" description="Test pool"/>
<mantle.product.store.ProductStore productStoreId="PROOF_STORE" storeName="Test store"/>
</entity-facade-xml>"""
owner_parents = """<entity-facade-xml type="install">
<mantle.party.Party partyId="PROOF_ORG" partyTypeEnumId="PtyOrganization"/>
<mantle.party.Party partyId="PROOF_OTHER" partyTypeEnumId="PtyOrganization"/>
<mantle.party.Party partyId="PROOF_EXTERNAL" partyTypeEnumId="PtyPerson"/>
<mantle.party.PartyRole partyId="PROOF_ORG" roleTypeId="OrgInternal"/>
<mantle.party.PartyRole partyId="PROOF_OTHER" roleTypeId="OrgInternal"/>
<mantle.facility.Facility facilityId="PROOF_WH" ownerPartyId="PROOF_ORG"/>
<mantle.party.time.TimePeriod timePeriodId="PROOF_FY" partyId="PROOF_ORG" timePeriodTypeId="FiscalYear" fromDate="2024-01-01" thruDate="2024-12-31"/>
<mantle.product.store.ProductStore productStoreId="PROOF_STORE" organizationPartyId="PROOF_ORG" storeName="Proof"/>
<mantle.product.asset.Asset assetId="PROOF_ASSET" ownerPartyId="PROOF_ORG" facilityId="PROOF_WH"/>
</entity-facade-xml>"""
order_parents = """<entity-facade-xml type="install">
<mantle.party.Party partyId="PROOF_A" partyTypeEnumId="PtyOrganization"/>
<mantle.party.Party partyId="PROOF_B" partyTypeEnumId="PtyOrganization"/>
<mantle.party.Party partyId="PROOF_CUSTOMER" partyTypeEnumId="PtyPerson"/>
<mantle.party.PartyRole partyId="PROOF_A" roleTypeId="OrgInternal"/>
<mantle.party.PartyRole partyId="PROOF_B" roleTypeId="OrgInternal"/>
<mantle.product.Product productId="PROOF_STOCK" productName="Shipped product"/>
</entity-facade-xml>"""
# java-shipments brings the shipments, before java-orders; their facilities are the target's
shipment_parents = order_parents.replace("</entity-facade-xml>", """
<mantle.facility.Facility facilityId="PROOF_WH1" ownerPartyId="PROOF_B"/>
<mantle.facility.Facility facilityId="PROOF_WH2" ownerPartyId="PROOF_B"/>
</entity-facade-xml>""")
ledger_parents = """<entity-facade-xml type="install">
<mantle.party.Party partyId="PROOF_B" partyTypeEnumId="PtyOrganization"/>
<mantle.party.PartyRole partyId="PROOF_B" roleTypeId="OrgInternal"/>
<mantle.ledger.account.GlAccount glAccountId="PROOF_CASH" glAccountClassEnumId="CASH_EQUIVALENT" accountName="Checking"/>
<mantle.ledger.account.GlAccount glAccountId="PROOF_COGS" glAccountClassEnumId="COST_OF_SALES" accountName="Cost of sales"/>
<mantle.ledger.account.GlAccount glAccountId="PROOF_FEES" glAccountClassEnumId="GEN_ADMIN_EXPENSE" accountName="Bank fees"/>
<mantle.ledger.account.GlAccount glAccountId="PROOF_STOCK" glAccountClassEnumId="INVENTORY_ASSET" accountName="Inventory"/>
<mantle.account.method.PaymentMethod paymentMethodId="PROOF_BANK" ownerPartyId="PROOF_B" paymentMethodTypeEnumId="PmtBankAccount"/>
</entity-facade-xml>"""
content_parents = owner_parents.replace("</entity-facade-xml>", """
<mantle.request.Request requestId="PROOF_CASE" organizationPartyId="PROOF_ORG"/>
<mantle.account.invoice.Invoice invoiceId="PROOF_BILL" invoiceTypeEnumId="InvoiceSales" fromPartyId="PROOF_ORG"
    toPartyId="PROOF_EXTERNAL" currencyUomId="USD" statusId="InvoiceSent"/>
</entity-facade-xml>""")
notes_parents = owner_parents.replace("</entity-facade-xml>", """
<mantle.request.Request requestId="PROOF_CASE" organizationPartyId="PROOF_ORG"/>
<mantle.work.effort.WorkEffort workEffortId="PROOF_JOB" workEffortTypeEnumId="WetProject" statusId="WeInPlanning"/>
<mantle.work.effort.WorkEffort workEffortId="PROOF_TASK" rootWorkEffortId="PROOF_JOB" workEffortTypeEnumId="WetTask" statusId="WeInPlanning"/>
<mantle.request.Request requestId="PROOF_TASK_REQ" rootWorkEffortId="PROOF_JOB" organizationPartyId="PROOF_ORG"/>
<mantle.order.OrderHeader orderId="PROOF_EXTERNAL" currencyUomId="USD" statusId="OrderOpen"/>
<mantle.marketing.campaign.MarketingCampaign marketingCampaignId="PROOF_CAMPAIGN" organizationPartyId="PROOF_ORG"/>
</entity-facade-xml>""")
price_parents = """<entity-facade-xml type="install">
<mantle.party.Party partyId="PROOF_ORG" partyTypeEnumId="PtyOrganization"/>
<mantle.party.Party partyId="PROOF_SUPPLIER" partyTypeEnumId="PtyOrganization"/>
<mantle.party.Party partyId="PROOF_CUSTOMER" partyTypeEnumId="PtyPerson"/>
<mantle.product.Product productId="PROOF_PRODUCT" productName="Priced item"/>
<mantle.party.agreement.Agreement agreementId="PROOF_AGR" organizationPartyId="PROOF_ORG" otherPartyId="PROOF_CUSTOMER"/>
<mantle.party.agreement.AgreementItem agreementId="PROOF_AGR" agreementItemSeqId="01" productId="PROOF_PRODUCT"/>
<mantle.product.store.ProductStore productStoreId="PROOF_STORE" organizationPartyId="PROOF_ORG" storeName="Proof"/>
<moqui.service.ServiceRegister serviceRegisterId="PROOF_REGISTER" serviceTypeEnumId="ProductPriceModify"/>
</entity-facade-xml>"""
audit_parents = order_parents.replace("</entity-facade-xml>", """
<mantle.party.contact.ContactMech contactMechId="PROOF_EMAIL" contactMechTypeEnumId="CmtEmailAddress" infoString="proof@example.org"/>
<mantle.product.asset.Asset assetId="PROOF_ASSET" productId="PROOF_STOCK"/>
<moqui.entity.SequenceValueItem seqName="PROOF_AHEAD" seqNum="500000"/>
<moqui.entity.SequenceValueItem seqName="PROOF_BEHIND" seqNum="100050"/>
</entity-facade-xml>""")
fixture, parent_xml = (
    ("audit", audit_parents.replace("</entity-facade-xml>", """
<mantle.facility.Facility facilityId="PROOF_WH1" ownerPartyId="PROOF_B"/>
<mantle.facility.Facility facilityId="PROOF_WH2" ownerPartyId="PROOF_B"/>
</entity-facade-xml>""")) if audit else
    ("prices", price_parents) if prices else
    ("notes", notes_parents) if notes else
    ("content", content_parents) if content else
    ("orders", shipment_parents) if orders else
    ("ledger", ledger_parents) if ledger else
    ("invoices", owner_parents) if invoices else
    ("owners", owner_parents) if owners else
    ("store-policies", store_parents) if store else
    ("marketing", marketing_parents) if marketing else
    ("business-roles", business_parents) if business else
    ("people", people_parents) if people else
    ("assignments", work_parents)
)
if payments:
    parent_xml = parent_xml.replace("</entity-facade-xml>", """
<mantle.account.method.PaymentMethod paymentMethodId="PROOF_FROM" ownerPartyId="PROOF_OTHER" paymentMethodTypeEnumId="PmtBankAccount"/>
<mantle.account.method.PaymentMethod paymentMethodId="PROOF_TO" ownerPartyId="PROOF_ORG" paymentMethodTypeEnumId="PmtBankAccount"/>
</entity-facade-xml>""")
parents.write_text(parent_xml)

times = {}


def run(runtime, name, *command, expect=None):
    log = runtime / (name + ".log")
    env = {k: v for k, v in os.environ.items() if not k.lower().startswith("moqui_")}
    env.update(
        MOQUI_RUNTIME=str(runtime),
        MOQUI_SHARED_RUNTIME="off",
        moqui_conf__user_facade__login__history_store="false",
    )
    start = time.monotonic()
    with log.open("wb") as f:
        p = subprocess.run(
            check=False,
            args=[binary, *command],
            env=env,
            input=password.encode() if command[0] == "import-snapshot" else b"",
            stdout=f,
            stderr=subprocess.STDOUT,
        )
    times[runtime.name + "/" + name] = round(time.monotonic() - start, 3)
    print(runtime.name, name, p.returncode, times[runtime.name + "/" + name], flush=True)
    data = log.read_text()
    if expect:
        assert p.returncode and expect in data, log
    else:
        assert p.returncode == 0 and " ERROR " not in data, log
        if command[0] == "import-snapshot":
            assert "outcomes=" in data, log
    return data


def target(name):
    runtime = work / name
    comps = runtime / "components"
    comps.mkdir(parents=True)
    for group in ["base", "dev"]:
        (comps / group).symlink_to(ROOT / "runtime/components" / group)
    (comps / "addon").mkdir()
    (comps / "addon/mr-mantle").symlink_to(ROOT / "runtime/components/addon/mr-mantle")
    shutil.copy(ROOT / "runtime/components/components.xml", comps)
    shutil.copytree(ROOT / "runtime/conf", runtime / "conf")
    run(runtime, "seed", "load")
    run(runtime, "operator", "load", "location=" + str(operator))
    run(runtime, "parents", "load", "location=" + str(parents))
    return runtime


# Build a private database from the schema alone. Keep every source primary key in its Java order.
pg, = (ROOT / "runtime/install/postgres").glob("*/bin/pg_restore")
pg = pg.parent
database = work / "source"
dbpass = secrets.token_hex(20)
subprocess.run(
    [pg / "initdb", "-D", database, "-A", "scram-sha-256", "--pwfile=/dev/stdin", "--locale=C", "-E", "UTF8"],
    input=dbpass + "\n", text=True, stdout=subprocess.DEVNULL, check=True,
)
src = tables if people or business or store or prices else ["work_effort"] + [x for x in tables if x != "work_effort_recurrence_instance"]
if marketing:
    src = [t if t != "contact_list_policy" else "contact_list_email" for t in tables]
if prices:
    src = tables + ["party_role", "product_store", "agreement", "agreement_item", "enumeration", "uom", "tax_authority"]
if owners:
    src = tables + ["party_role", "facility", "time_period", "product_store", "work_effort_party",
                    "request_party", "requirement_party", "asset", "order_header", "order_item", "order_part", "shipment_route_segment"]
if invoices:
    src = ["invoice", "invoice_item", "invoice_party", "party_role", "acctg_trans", "entity_audit_log"]
if audit:
    src = [t for t in tables if t != "shipment_package_label"] + [
        "party_role", "uom", "product_store", "shipment_contact_mech", "shipment_party", "facility", "asset",
        "asset_issuance", "asset_receipt", "invoice", "payment"]
if payments:
    src.append("order_header")
if orders:
    src = sets["java-orders"] + ["party_role", "uom", "product_store", "shipment", "shipment_route_segment", "facility",
                                 "asset", "asset_issuance", "asset_receipt", "invoice", "invoice_item", "acctg_trans",
                                 "shipment_item", "shipment_contact_mech", "shipment_party", "shipment_package",
                                 "shipment_package_content", "shipment_package_route_seg"]
if payments or orders:
    src.extend(["payment", "payment_application", "payment_method", "payment_method_file", "payment_method_trans", "acctg_trans_entry",
                "payment_gateway_response"])
if ledger:
    # the postings, the payment evidence the statement lines are read with, and what a posting may name
    src = ["acctg_trans", "acctg_trans_entry", "payment_method_trans", "party_role", "payment_method", "payment_method_file",
           "payment", "invoice", "asset", "asset_issuance", "asset_receipt", "physical_inventory", "shipment", "work_effort",
           "financial_account_trans", "party", "gl_journal", "gl_account", "product"]
if content:
    src = stored + [
           "party", "party_role", "facility", "product_store", "work_effort", "work_effort_party", "request_party", "asset",
           "invoice", "payment", "payment_method", "agreement", "request", "communication_event", "asset_maintenance",
           "invoice_content", "payment_content", "payment_method_content", "agreement_content", "request_content",
           "facility_content", "communication_event_content", "asset_maintenance_content", "party_content"]
if notes:
    src = [name for name in tables if name != "communication_event_record"] + [
        "party_note", "order_note", "request_note", "work_effort_note", "facility_note", "marketing_campaign_note",
        "party_role", "request", "work_effort", "user_account", "work_effort_party", "party_relationship",
        "uom","product_store","payment","invoice","shipment","shipment_route_segment","facility","asset","asset_issuance","asset_receipt",
        "order_header","order_part","order_item"]
schema = subprocess.check_output([
    pg / "pg_restore", "-s", *[arg for t in src for arg in ["-t", t]], "-f", "-", JAVA / "source.dump"
], text=True)
ddl = re.findall(r"CREATE TABLE public\..*?\n\);", schema, re.S)
assert len(ddl) == len(src)
here = Path(__file__).parent
keys = {fields[0]: fields[3] for line in (ROOT / "scripts/data-model/inventory.tsv").read_text().splitlines()
        if len(fields := line.split("\t")) > 3}
sql = ddl + [f"ALTER TABLE {t} ADD PRIMARY KEY ({keys[t]})" for t in src]
if audit:
    sql.extend((here / f"{name}-v1.sql").read_text().strip() for name in ["orders", "shipments"])
sql.append((here / f"{fixture}-v1.sql").read_text().strip())
if orders:
    sql.extend((here / f"{name}-v1.sql").read_text().strip() for name in ["shipments", "captures"])
if payments:
    sql.append((here / "payments-v1.sql").read_text().strip())
snapshot = hashlib.sha256("\n".join(sql).encode()).hexdigest()
if content:
    binary_copy = bytes([0, 255, 128, 1])
    digest = hashlib.sha256(binary_copy).hexdigest()
    (work / digest).write_bytes(binary_copy)
    index_file = work / "files.json"
    entries = [dict(table=t + "_content", id="SHARED", location="dbresource://proof/" + name,
                    observedAt="2026-01-02T00:00:00Z", sha256=digest, originalHash=original)
               for t, name, original in [("invoice", "sent.pdf", digest), ("facility", "map", None), ("party", "scan", "0" * 64)]]
    entries.append(dict(table="party_content", id="PROOF_FACE", location="https://old.example/face.png",
                        observedAt="2026-01-02T00:00:00Z", sha256=digest))
    index_file.write_text(json.dumps(dict(snapshot=snapshot, entries=entries)))
    index_file.chmod(0o600)
if notes:
    # Exercise the existing Mantle path with the same cases and MR-only status updates.
    fill = (here / "audience-backfill.sql").read_text()
    sql.append((here / "audience-proof.sql").read_text().replace("-- BACKFILL", fill + "\n" + fill))
sql.extend([f"CREATE USER snapshot_reader PASSWORD '{dbpass}'", "GRANT SELECT ON ALL TABLES IN SCHEMA public TO snapshot_reader"])
result = subprocess.run(
    [pg / "postgres", "--single", "-j", "-D", database, "postgres"],
    input="".join(q.rstrip(";") + ";\n\n" for q in sql), capture_output=True, text=True, check=True,
)
assert "ERROR:" not in result.stderr, result.stderr.replace(dbpass, "_")[:300]
with socket.socket() as sock:
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
config = work / "source.json"
config.write_text(json.dumps(dict(snapshot=snapshot, db_type="postgres", host="127.0.0.1", port=port,
                                  database="postgres", user="snapshot_reader", password=dbpass,
                                  time_zone="UTC", server_time_zone="UTC")))


def load(name):
    runtime = target(name)
    for kind in sets:
        journal = work / (kind + ".db")
        args = ["import-snapshot", "--set", kind, "--source", config, "--snapshot", snapshot,
                "--journal", journal, "--operator", "operator", "--page-size", "1"]
        if kind == "java-content":
            args.extend(["--content-index", index_file])
        if kind == "java-audit":
            args.extend(["--key-maps", work])
        if owners or kind == "java-content":
            args.extend(["--owner-as-of", "1706745600000"])  # 2024-02-01 UTC, milliseconds
        if name == "resumed":
            run(runtime, "interrupt-" + kind, *args, "--create", "--interrupt-after-page", "1",
                expect="Requested interruption")
        run(runtime, "import-" + kind, *args)
    for i in range(2):
        run(runtime, f"reseed-{i}", "load", "types=seed")
    if people:
        return check_people(runtime)
    values = execute(runtime, [
        report(f"SELECT coalesce(json_agg(row_to_json(t)), '[]'::json) FROM (SELECT * FROM {table} ORDER BY 1) t")
        for table in tables if not (content and table in stored)
    ])
    if notes:
        events, parties, cases, tasks, orders_found, links, purposes = values
        assert [len(rows) for rows in values] == [15, 3, 5, 4, 1, 2, 0]
        by_id = {r["communication_event_id"]: r for r in events}
        assert len(by_id) == 15 and all(e["audience_enum_id"] for e in events)
        public = {k for k, row in by_id.items() if row["audience_enum_id"] == "RecExternal"}
        supplier = orders_found[0]["communication_event_id"]
        assert public == {"PROOF_VISIBLE", "PROOF_PARTY", "PROOF_TASK_MAIL", "PROOF_REQUEST", supplier}
        assert by_id[supplier]["note_organization_party_id"] == orders_found[0]["organization_party_id"] == "PROOF_ORG"
        assert by_id[supplier]["note_order_id"] == "PROOF_EXTERNAL"
        assert by_id[supplier]["body"] == "Supplier entry"
        assert by_id["PROOF_HIDDEN"]["audience_review_code"] == "shared"
        assert by_id["PROOF_REVIEW"]["audience_review_code"]
        assert by_id["PROOF_NO_CONTACT"]["audience_review_code"] == "project"
        assert by_id["PROOF_NO_CONTACT"]["root_comm_event_id"] == "PROOF_TASK_MAIL"
        assert not purposes
        for rows in (parties, cases, tasks, orders_found, links):
            assert all(row["communication_event_id"] in by_id for row in rows)
        note_ids = {k for k, r in by_id.items() if r["is_record_note"] == "Y"}
        assert len(note_ids) == 6
        assert any(p["role_type_id"] == "_NA_" and by_id[p["communication_event_id"]]["body"] == "Party entry"
                   and by_id[p["communication_event_id"]]["from_party_id"] == "PROOF_EXTERNAL" for p in parties)
        assert any(by_id[c["communication_event_id"]]["body"] == "Request item 01\nCase entry" for c in cases)
        assert {link["record_id"] for link in links} == {"PROOF_CAMPAIGN", "PROOF_WH"}
        return [sorted(rows, key=lambda r: json.dumps(r, sort_keys=True)) for rows in values]
    if content:
        # Read back the stored chunks on both targets without using the working file.
        data = execute(runtime, [report(f"""SELECT to_json(encode(string_agg(c.chunk_data, ''::bytea ORDER BY c.chunk_seq),'hex'))
            FROM content_blob b JOIN content_blob_chunk c USING(storage_key) WHERE b.blob_id='{digest}'""")],
            database="moqui_content")
        assert data == [binary_copy.hex()]
        # Each file by its path, as the server finds it, with the versions of the logo. A copied slot file is new on each
        # target, so its ID and its time are the target's own.
        files, logo = execute(runtime, [report("""WITH RECURSIVE tree(id,path) AS (
                SELECT resource_id, filename::text FROM db_resource WHERE parent_resource_id IS NULL
                UNION ALL SELECT n.resource_id, t.path || '/' || n.filename FROM db_resource n JOIN tree t ON n.parent_resource_id=t.id)
            SELECT json_object_agg(path, encode(f.file_data,'hex')) FROM tree JOIN db_resource_file f ON resource_id=id
            WHERE path LIKE 'proof/%' OR path LIKE '%PROOF_FACE%'"""), report("""SELECT json_agg(json_build_array(
                h.version_name, encode(h.file_data,'hex'), h.last_updated_stamp AT TIME ZONE 'UTC') ORDER BY h.version_name)
            FROM db_resource_file_history h JOIN db_resource n USING(resource_id) WHERE n.filename='logo'""")],
            database="moqui_content")
        face = "mantle/content/party/PROOF_ORG/content_PROOF_FACE/face.png"
        assert files == {"proof/document": b"a story".hex(), "proof/logo": b"new logo".hex(), face: binary_copy.hex()}
        assert logo == [["01", b"old logo".hex(), "2024-01-03T00:00:00"], ["02", None, "2024-01-03T00:00:00"]]
        attachments, uses, slots = values
        assert len(attachments) == len(uses) == 5
        # The source names no user, and the import is not the one who attached these.
        assert all(row["user_id"] is None for row in attachments + slots)
        assert [(s["party_content_id"], s["content_location"]) for s in slots] == [
            ("PROOF_FACE", "dbresource://" + face), ("PROOF_LOGO", "dbresource://proof/logo")]
        assert len({a["record_content_id"] for a in attachments}) == 5
        for a in attachments:
            use, = [u for u in uses if u["content_use_id"] == a["content_use_id"]]
            assert (use["record_entity_name"], use["record_id"], use["blob_id"]) == (
                a["record_entity_name"], a["record_id"], a["content_hash"])
            shared = a["content_type_enum_id"] == "RqCntDocumentation"
            # the documentation is a file of the source's own database
            expected = "unverified" if shared else {"PROOF_ORG": "mismatch", "PROOF_WH": "unverified",
                                                    "PROOF_BILL": "verified", "PROOF_CASE": "missing"}[a["record_id"]]
            assert a["imported_evidence_status"] == expected
            assert a["organization_party_id"] == (None if a["record_id"] == "PROOF_ORG" else "PROOF_ORG")
            assert a["audience_enum_id"] == ("RecExternal" if shared else "RecInternal")
            assert use["audience"] == ("external" if shared else "internal")
            assert use["verified"] == ("Y" if expected == "verified" else "N")
            assert a["content_hash"] == (None if expected == "missing" else
                                         hashlib.sha256(b"a story").hexdigest() if shared else digest)
            assert bool(a["observed_date"]) == (expected != "missing")
            if expected == "verified":
                assert use["purpose"] == "invoice-pdf"
        return values + [files, logo]
    if ledger:
        check_ledger(dict(zip(tables, values, strict=True)))
        return values
    if orders:
        saved = dict(zip(tables, values, strict=True))
        for rows in values:
            rows.sort(key=lambda row: json.dumps(row, sort_keys=True))
        check_orders(saved)
        return values
    if invoices:
        headers, books, items, parties = values[:4]
        books.sort(key=lambda r: (r["invoice_id"], r["direction"]))
        assert [(h["invoice_id"], h["status_id"], h["unpaid_total"]) for h in headers] == [
            ("PROOF_BILL", "InvoiceFinalized", 42), ("PROOF_SHARED", "InvoiceSent", 60)]
        assert [(b["invoice_id"], b["organization_party_id"], b["direction"], b["status_id"]) for b in books] == [
            ("PROOF_BILL", "PROOF_ORG", "payable", "InvoiceReceived"),
            ("PROOF_SHARED", "PROOF_OTHER", "payable", "InvoiceApproved"),
            ("PROOF_SHARED", "PROOF_ORG", "receivable", "InvoiceSent")]
        # no approver is supplied: a book keeps none (its approval is in mantle.approval, M5)
        assert all(b.get("approved_date") is None and b.get("approved_by_user_id") is None for b in books)
        assert all(row["invoice_to_party_id"] == ("PROOF_ORG" if row["invoice_id"] == "PROOF_BILL" else "PROOF_OTHER")
                   for row in items + parties)
        if payments:
            check_payments(values[4:])
        else:
            assert execute(runtime, [report("SELECT count(*) FROM acctg_trans WHERE invoice_id LIKE 'PROOF_%'")]) == [0]
        return values
    if owners:
        scoped = []
        for table, records in zip(tables, values, strict=True):
            pk = keys[table].split(",")[0]
            rows = [r for r in records or [] if str(r[pk]).startswith("PROOF_")]
            scoped.append(rows)
            for row in rows:
                shared = row.get("return_id") == "PROOF_SHARED"
                private = row.get("request_id") == "PROOF_HR"
                assert row["organization_party_id"] == (None if shared or private else "PROOF_ORG"), table
                if table == "return_header":
                    assert row["intercompany"] == ("Y" if shared else "N")
                if table == "return_item":
                    assert row["return_vendor_party_id"] == "PROOF_ORG"
                    assert row["return_customer_party_id"] == ("PROOF_OTHER" if shared else None)
        assert sum(map(len, scoped)) == 17
        return scoped
    if audit:
        return check_audit(dict(zip(tables, values, strict=True)))
    if prices:
        # The target's seed has a rule too, with the stamp of its own load.
        rules, parameters, rows = values = [
            [r for r in rows if r[key].startswith("PROOF_")]
            for key, rows in zip(["price_modify_id", "price_modify_id", "product_price_id"], values, strict=True)]
        assert [r["service_register_id"] for r in rules] == ["PROOF_REGISTER"]
        assert [r["parameter_value"] for r in parameters] == ["10"]
        own = {r["product_price_id"]: r for r in rows}
        assert {key: row["price"] for key, row in own.items()} == {
            "PROOF_FIRST": 10.5, "PROOF_NEXT": 11, "PROOF_TIER": 9.25, "PROOF_OWN": 8, "PROOF_BOUGHT": 4}
        customer = own["PROOF_OWN"]
        assert (customer["vendor_party_id"], customer["customer_party_id"]) == ("PROOF_ORG", "PROOF_CUSTOMER")
        assert (customer["agreement_id"], customer["agreement_item_seq_id"]) == ("PROOF_AGR", "01")
        assert own["PROOF_FIRST"]["thru_date"] == own["PROOF_NEXT"]["from_date"]
        return values
    if store:
        settings, emails = [sorted(items, key=lambda r: r["from_date"]) for items in values]
        assert [row["setting_value"] for row in settings] == ["first", "second"]
        assert [row["header_image_path"] for row in emails] == ["header1", "header2"]
        assert all(row["email_template_id"] == "PROOF_TEMPLATE" for row in emails)
        assert settings[0]["thru_date"] < settings[1]["from_date"]
        assert emails[0]["thru_date"] == emails[1]["from_date"]
        return values
    if marketing:
        check_marketing(dict(zip(tables, values, strict=True)))
        return values
    if business:
        check_roles(dict(zip(tables, values, strict=True)))
        return values
    for table, rows in zip(tables, values, strict=True):
        assert len(rows or []) == (2 if table in ("work_effort_party", "work_effort_product") else 1), table
    saved = dict(zip(tables, values, strict=True))
    link = saved["work_effort_assoc"][0]
    assert (link["work_effort_id"], link["to_work_effort_id"], link["work_effort_assoc_type_enum_id"]) == (
        "PROOF_JOB", "PROOF_OTHER", "WeatDependsOn")
    instance = saved["work_effort_recurrence_instance"][0]
    assert (instance["series_work_effort_id"], instance["work_effort_id"]) == ("PROOF_JOB", "PROOF_INSTANCE")
    assert instance["recurrence_date"].startswith("2024-01-02")
    first, second = sorted(saved["work_effort_party"], key=lambda row: row["from_date"])
    assert all(row["party_id"] == "PROOF_PARTY" and row["role_type_id"] == "Assignee" for row in (first, second))
    assert first["from_date"].startswith("2024-01-01") and first["thru_date"].startswith("2024-02-01")
    assert second["from_date"].startswith("2024-03-01") and second["thru_date"] is None
    assert {row["type_enum_id"] for row in saved["work_effort_product"]} == {"WeptConsume", "WeptProduce"}
    assert saved["work_effort_contact_mech"][0]["contact_mech_purpose_id"] == "EmailPrimary"
    assert saved["work_effort_asset_assign"][0]["asset_id"] == "PROOF_ASSET"
    assert saved["asset_party_assignment"][0]["role_type_id"] == "Custodian"
    assert saved["asset_meter"][0]["meter_value"] == 2
    assert saved["asset_meter"][0]["product_meter_id"] == "PROOF_METER"
    for pool in ("asset_pool_party", "asset_pool_store"):
        entry = saved[pool][0]
        assert entry["asset_pool_id"] == "PROOF_POOL" and entry["from_date"] is None and entry["thru_date"] is None
    return values


def check_marketing(rows):
    # the campaign's organization is its field alone, from its MarketingOrganization row, which stays as history (12 #48)
    assert [r["organization_party_id"] for r in rows["marketing_campaign"]] == ["PROOF_ORG"]
    assert len(rows["marketing_campaign_party"]) == 1
    assert len(rows["tracking_code_visit"]) == 2
    assert len(rows["market_segment_party"]) == 1 and rows["market_segment_party"][0]["from_date"] is None
    members = sorted(rows["contact_list_party"], key=lambda r: r["from_date"])
    assert [r["status_id"] for r in members] == ["CLPT_UNSUBSCRIBED", "CLPT_ACCEPTED"]
    policies = sorted(rows["contact_list_policy"], key=lambda r: r["from_date"])
    assert [p["unsubscribe_confirmation_required"] for p in policies] == list("NYNYN")
    assert [p["from_date"][:10] for p in policies] == [f"2024-01-0{day}" for day in range(1, 6)]
    assert [p["thru_date"] for p in policies] == [p["from_date"] for p in policies[1:]] + [None]
    assert all(p["notice_email_template_id"] == "PROOF_TEMPLATE" for p in policies)
    assert [p["unsubscribe_verify_email_template_id"] for p in policies] == [None, "PROOF_VERIFY", None, None, None]


def check_orders(data):
    headers = {r["order_id"]: r for r in data["order_header"]}
    single = headers.pop("PROOF_SINGLE")
    assert single["lead_order_id"] is None and single["organization_party_id"] == "PROOF_A"
    lead = headers.pop("PROOF_SPLIT")
    sibling, = headers.values()
    assert (lead["organization_party_id"], lead["lead_order_id"], lead["display_id"], lead["external_id"]) == (
        "PROOF_B", None, "Customer number", "UP-2")
    assert sibling["lead_order_id"] == lead["order_id"] and sibling["order_id"].startswith("JAVA_SO_")
    assert sibling["display_id"] is None and sibling["external_id"] is None
    assert len(data["shipment_item_source"]) == 2
    assert len(data["order_item"]) == 4 and len(data["order_part"]) == 3
    # PROOF_CARD moves once for each of its two captures (captures-v1.sql)
    assert len(data["payment"]) == len(data["payment_organization"]) == 3 and len(data["payment_leg"]) == 4
    captures = sorted((r for r in data["payment_leg"] if r["payment_gateway_response_id"]), key=lambda r: r["amount"])
    assert [(r["payment_id"], r["payment_gateway_response_id"], r["amount"], r["organization_party_id"], r["leg_role"])
            for r in captures] == [("PROOF_CARD", "PROOF_CAPTURE_B", 36, "PROOF_B", "incoming"),
                                   ("PROOF_CARD", "PROOF_CAPTURE_A", 54, "PROOF_B", "incoming")]
    assert len(data["payment_gateway_response"]) == 4
    assert all(r["scope_to_party_id"] == "PROOF_B" and r["scope_from_party_id"] == "PROOF_CUSTOMER"
               for r in data["payment_gateway_response"])
    check_shipments(data)
    for order, org, seq, unit, discount, pay, amount in [
        (sibling, "PROOF_A", "01", 60, -6, "PROOF_PART", 10),
        (lead, "PROOF_B", "02", 40, -4, "PROOF_SHARED", 30),
    ]:
        oid = order["order_id"]
        assert (order["organization_party_id"], order["grand_total"], order["remaining_sub_total"]) == (org, unit + discount, unit)
        part, = [r for r in data["order_part"] if r["order_id"] == oid]
        assert (part["organization_party_id"], part["vendor_party_id"], part["order_part_seq_id"], part["part_total"]) == (
            org, org, seq, unit + discount)
        lines = [r for r in data["order_item"] if r["order_id"] == oid]
        assert {(r["order_item_seq_id"], r["unit_amount"]) for r in lines} == {("00" + seq, unit), ("0003", discount)}
        assert all(r["order_part_seq_id"] == seq and r["organization_party_id"] == org for r in lines)
        source, = [r for r in data["shipment_item_source"] if r["order_id"] == oid]
        assert (source["shipment_id"], source["order_part_seq_id"], source["order_item_seq_id"], source["quantity"]) == (
            "PROOF_SHIP", seq, "00" + seq, 1)
        assert (source["vendor_party_id"], source["stock_owner_party_id"], source["dispatch_organization_party_id"],
                source["receipt_organization_party_id"]) == (org, org, "PROOF_B", None)
        payment, = [r for r in data["payment"] if r["payment_id"] == pay]
        assert (payment["order_id"], payment["to_party_id"], payment["amount"]) == (oid, org, amount)
        if pay == "PROOF_SHARED":
            assert (payment["status_id"], payment["payment_ref_num"], payment["order_part_seq_id"],
                    payment["is_group_payment"]) == ("PmntAuthorized", "ORIGINAL", None, "Y")
        else:
            assert payment["order_part_seq_id"] == seq and payment["is_group_payment"] is None
        book, = [r for r in data["payment_organization"] if r["payment_id"] == pay]
        leg, = [r for r in data["payment_leg"] if r["payment_id"] == pay and not r["payment_gateway_response_id"]]
        assert (book["organization_party_id"], book["direction"]) == (org, "receivable")
        assert (leg["organization_party_id"], leg["leg_role"], leg["amount"]) == (org, "incoming", amount)
    document, = data["order_content"]
    assert (document["organization_party_id"], document["order_id"], document["order_item_seq_id"]) == (
        "PROOF_A", sibling["order_id"], "0001")
    assert all(not data[t] for t in tables if t not in {
        "order_header", "order_part", "order_item", "order_content", "shipment_item_source",
        "payment", "payment_leg", "payment_organization", "payment_gateway_response", *shipment_tables})


def check_shipments(data):
    assert sorted(r["shipment_id"] for r in data["shipment"]) == ["PROOF_MOVE", "PROOF_SHIP"]
    assert [(r["shipment_id"], r["product_id"], r["quantity"]) for r in data["shipment_item"]] == [
        ("PROOF_SHIP", "PROOF_STOCK", 2)]
    assert len(data["shipment_route_segment"]) == len(data["shipment_package"]) == 2
    assert len(data["shipment_package_content"]) == 1
    # the shipment of two sellers' lines has no organization; the transfer between PROOF_B's facilities is PROOF_B's
    segments = {r["shipment_id"]: r for r in data["shipment_package_route_seg"]}
    assert (segments["PROOF_SHIP"]["organization_party_id"], segments["PROOF_MOVE"]["organization_party_id"]) == (
        None, "PROOF_B")
    assert segments["PROOF_SHIP"]["return_tracking_code"] == "RT-TYPED"
    labels = sorted(data["shipment_package_label"], key=lambda r: r["shipment_id"])
    assert [(r["shipment_id"], r["is_return_label"], r["status_id"], r["tracking_code"], r["gateway_label_id"],
             r["gateway_refund_id"], r["label_amount"], r["label_amount_uom_id"], r["carrier_party_id"],
             r["organization_party_id"]) for r in labels] == [
        ("PROOF_MOVE", "Y", "SplIssued", "1Z002", "LBL-2", None, 4.25, "USD", "_NA_", "PROOF_B"),
        ("PROOF_SHIP", "N", "SplRefunded", "1Z001", "LBL-1", "RF-1", 7.5, "USD", "_NA_", None)]
    assert all(r["shipment_package_label_id"].startswith("JAVA_SL_") and r["issued_date"] for r in labels)


def check_ledger(data):
    posts = {r["acctg_trans_id"]: r for r in data["acctg_trans"]}
    assert sorted(posts) == ["PROOF_DRAFT", "PROOF_FEE", "PROOF_ISSUED", "PROOF_UNISSUED"]
    assert all(p["organization_party_id"] == "PROOF_B" for p in posts.values())
    assert posts["PROOF_DRAFT"]["is_posted"] == "N" and posts["PROOF_ISSUED"]["transaction_date"].startswith("2024-01-15")
    assert posts["PROOF_ISSUED"]["reversed_by_acctg_trans_id"] == "PROOF_UNISSUED"
    assert posts["PROOF_UNISSUED"]["reverse_of_acctg_trans_id"] == "PROOF_ISSUED"
    assert len(data["acctg_trans_entry"]) == 7
    for post in ("PROOF_FEE", "PROOF_ISSUED", "PROOF_UNISSUED"):
        entries = [e for e in data["acctg_trans_entry"] if e["acctg_trans_id"] == post]
        assert sum(e["amount"] for e in entries if e["debit_credit_flag"] == "D") == sum(
            e["amount"] for e in entries if e["debit_credit_flag"] == "C"), post
    line, = data["payment_method_trans"]
    assert (line["organization_party_id"], line["acctg_trans_id"], line["payment_leg_id"]) == (
        "PROOF_B", "PROOF_FEE", None)


def check_audit(data):
    contact, = [row["party_contact_mech_id"] for row in data["party_contact_mech"] if row["party_id"] == "PROOF_CUSTOMER"]
    meter, = [row["asset_meter_id"] for row in data["asset_meter"] if row["user_id"] is None]
    sibling, = [row["order_id"] for row in data["order_header"] if row["lead_order_id"] == "PROOF_SPLIT"]
    # The target logs its own changes under its own IDs.
    rows = [row for row in data["entity_audit_log"] if row["audit_history_seq_id"].startswith("JA")]
    assert len(rows) == 8
    last = {row["seq_name"]: row["seq_num"] for row in data["sequence_value_item"] if row["seq_name"].startswith("PROOF_")}
    assert last == {"PROOF_AHEAD": 500000, "PROOF_BEHIND": 200000, "PROOF_NEW": 150000}
    assert all(row["changed_by_user_id"] == "OLD_USER" and row["changed_date"].startswith("2024-01-03") for row in rows)
    keys = {(row["changed_entity_name"].split(".")[-1], row["pk_primary_value"], row["pk_secondary_value"]) for row in rows}
    for key in [("PartyContactMech", contact, None), ("AssetMeter", meter, None), ("OrderHeader", "PROOF_SPLIT", None),
                ("OrderPart", sibling, "01"), ("Product", "PROOF_STOCK", None)]:
        assert key in keys, key
    marked = sorted((row["pk_primary_value"][:2], key["primary"], key["secondary"]) for row in rows
                    if row["pk_primary_value"].startswith(("JH", "JM")) and (key := json.loads(row["original_key_json"])))
    # a product Java deleted: the target can give its ID to a new one
    assert marked == [("JH", "100001", None), ("JH", "PROOF_CUSTOMER", "DELETED"), ("JM", "PROOF_SPLIT", "0003")]
    codes = [row for row in rows if row["changed_field_name"] == "verifyCode"]
    assert len(codes) == 2 and all(row["new_value_text"] == "_VALUE_NOT_IMPORTED_" for row in codes)
    assert not any(code in json.dumps(rows) for code in ("123456", "111111", "222222"))
    return [rows]


def check_order_maps(db, kind, data):
    # A seller slot reads the same old keys, including those it explicitly excludes.
    oid = "PROOF_SPLIT"
    sibling, = [r["order_id"] for r in data["order_header"] if r["lead_order_id"] == oid]
    expected, exclusions = {}, {}
    if kind == "java-orders":
        expected = {
            ("order_header", (oid,)): (oid,),
            ("order_header", ("PROOF_SINGLE",)): ("PROOF_SINGLE",),
            ("order_header_seller_2", (oid,)): (sibling,),
            ("order_part", ("PROOF_SINGLE", "01")): ("PROOF_SINGLE", "01"),
            ("order_content", ("PROOF_DOCUMENT",)): ("PROOF_DOCUMENT",),
            ("order_item", (oid, "0003")): (oid, "0003"),
            ("order_item_seller_2", (oid, "0003")): (sibling, "0003"),
        }
        exclusions["order_header_seller_2", ("PROOF_SINGLE",)] = "no_sibling"
        # neither order recurs: no OrderRecurrence for either, nor for a seller's order (K5)
        for mapping in ["order_recurrence", "order_recurrence_seller_2"]:
            for order in [oid, "PROOF_SINGLE"]:
                exclusions[mapping, (order,)] = "not_recurring"
        for seq, seller, source in [("01", sibling, "PROOF_SRC_A"), ("02", oid, "PROOF_SRC_B")]:
            expected["order_part", (oid, seq)] = (seller, seq)
            expected["order_item", (oid, "00" + seq)] = (seller, "00" + seq)
            expected["shipment_item_source", (source,)] = (source,)
            exclusions["order_item_seller_2", (oid, "00" + seq)] = "no_allocation"
    elif kind == "java-shipments":
        def label(key, role):
            encoded = json.dumps([{"Text": part} for part in key], separators=(",", ":"))
            return ("JAVA_SL_" + hashlib.sha256((encoded + role).encode()).hexdigest()[:32],)
        for ship in ["PROOF_MOVE", "PROOF_SHIP"]:
            expected["shipment", (ship,)] = (ship,)
            for table in ["shipment_route_segment", "shipment_package"]:
                expected[table, (ship, "01")] = (ship, "01")
            expected["shipment_package_route_seg", (ship, "01", "01")] = (ship, "01", "01")
        expected["shipment_item", ("PROOF_SHIP", "PROOF_STOCK")] = ("PROOF_SHIP", "PROOF_STOCK")
        expected["shipment_package_content", ("PROOF_SHIP", "01", "PROOF_STOCK")] = ("PROOF_SHIP", "01", "PROOF_STOCK")
        expected["shipment_label_out", ("PROOF_SHIP", "01", "01")] = label(("PROOF_SHIP", "01", "01"), "outgoing")
        expected["shipment_label_return", ("PROOF_MOVE", "01", "01")] = label(("PROOF_MOVE", "01", "01"), "return")
        exclusions["shipment_label_return", ("PROOF_SHIP", "01", "01")] = "tracking_by_hand"
        exclusions["shipment_label_out", ("PROOF_MOVE", "01", "01")] = "no_label"
    else:
        for row in data["payment_leg"]:
            payment = row["payment_id"]
            expected["payment", (payment,)] = (payment,)
            expected["payment_in", (payment,)] = (payment, row["organization_party_id"], "receivable")
            if row["payment_gateway_response_id"]:
                # a capture of the shared PROOF_CARD: the payment's own leg moves per capture
                expected["capture_leg_in", (row["payment_gateway_response_id"],)] = (row["payment_leg_id"],)
                exclusions["capture_leg_out", (row["payment_gateway_response_id"],)] = "no_movement"
                exclusions["leg_in", (payment,)] = "moves_per_capture"
            else:
                expected["leg_in", (payment,)] = (row["payment_leg_id"],)
            exclusions["payment_seller_2", (payment,)] = "no_seller_application"
            for name in ["payment_out", "leg_out"]:
                exclusions[name, (payment,)] = "no_movement"
        for row in data["payment_gateway_response"]:
            response = row["payment_gateway_response_id"]
            expected["payment_gateway_response", (response,)] = (response,)
            if response in ("PROOF_AUTH", "PROOF_DECLINED"):
                for name in ["capture_leg_out", "capture_leg_in"]:
                    exclusions[name, (response,)] = "not_a_capture"

    def key(encoded):
        return tuple(v["Text"] for v in json.loads(encoded))

    keys = {(m, key(old)): key(new) for m, old, new in db.execute("SELECT mapping,source_key,target_key FROM etl_key_map")}
    assert keys == expected, (kind, keys)
    targets = db.execute("SELECT target FROM etl_set_run").fetchall()
    assert len(targets) == 2
    for target in targets:
        records = db.execute("SELECT mapping,source_key,state,reason FROM outcome WHERE target=?", target)
        outcomes = {(m, key(old)): (state, reason) for m, old, state, reason in records}
        assert outcomes == ({k: ("written", None) for k in expected} |
                            {k: ("excluded", reason) for k, reason in exclusions.items()}), (kind, outcomes)


def check_payments(values):
    payments, apps, books, legs, posts, entries, statements = values
    assert len(payments) == 1 and payments[0]["applied_total"] == 40
    assert [(r["amount_applied"], r["amount_originally_applied"]) for r in apps] == [(40, 40), (0, 15)]
    books.sort(key=lambda r: r["direction"])
    assert [(r["direction"], r["organization_party_id"]) for r in books] == [
        ("payable", "PROOF_OTHER"), ("receivable", "PROOF_ORG")]
    assert len(legs) == len(statements) == 2
    for line in statements:
        leg, = [leg for leg in legs if leg["payment_leg_id"] == line["payment_leg_id"]]
        assert all(leg[k] == line[k] for k in ("payment_id", "payment_method_id", "organization_party_id", "acctg_trans_id"))
        assert leg["leg_role"] == ("outgoing" if line["trans_amount"] < 0 else "incoming")
    by_id = {post["acctg_trans_id"]: post for post in posts}
    assert len(by_id) == 8 and len(entries) == 16
    entries.sort(key=lambda r: (r["acctg_trans_id"], r["acctg_trans_entry_seq_id"]))
    assert by_id["PROOF_OLD"]["reversed_by_acctg_trans_id"] == "PROOF_UNDO"
    assert by_id["PROOF_UNDO"]["reverse_of_acctg_trans_id"] == "PROOF_OLD"
    for book, expected in [("PROOF_ORG", 60), ("PROOF_OTHER", 54)]:
        def amount(post):
            return next(e["amount"] for e in entries if e["acctg_trans_id"] == post and e["debit_credit_flag"] == "D")
        open_amount = sum(amount(k) * (1 if p["invoice_id"] else -1)
                          for k, p in by_id.items() if p["organization_party_id"] == book and
                          (p["invoice_id"] or p["payment_application_id"] == "PROOF_ACTIVE"))
        assert open_amount == expected


def check_roles(rows):
    assert [r["amount_percentage"] for r in rows["gl_account_category_member"]] == [25]
    # plain in the Java database, ciphertext here (TaxAuthorityParty.partyTaxId is encrypted)
    registration, = rows["tax_authority_party"]
    tax_id = registration["party_tax_id"]
    assert tax_id.startswith("v2:") and "SYNTHETIC" not in tax_id
    # the ciphertext is random on each target, its length is not: the two targets are compared by that
    registration["party_tax_id"] = f"sealed, {len(tax_id)} characters"
    assert [r["role_type_id"] for r in rows["requirement_party"]] == ["OrgInternal"]
    assert len(rows["request_party"]) == 4
    for table, role in [("request_party", "Assignee"), ("sales_opportunity_party", "SalesRepresentative")]:
        periods = sorted((r for r in rows[table] if r["role_type_id"] == role), key=lambda r: r["from_date"])
        assert [r["party_id"] for r in periods] == ["PROOF_A", "PROOF_B", "PROOF_A"]
        assert periods[0]["thru_date"] == periods[1]["from_date"]
        assert periods[1]["thru_date"] == periods[2]["from_date"]
        assert periods[2]["thru_date"] is None


def check_people(runtime):
    values = execute(runtime, [
        report(f"SELECT coalesce(json_agg(row_to_json(t)), '[]'::json) FROM (SELECT * FROM {table} ORDER BY 1) t")
        for table in tables
    ])
    for table, rows in zip(tables, values, strict=True):
        assert len(rows or []) == (4 if table == "payroll_garnish_min_wage" else 1), table
    saved = dict(zip(tables, values, strict=True))
    for row in saved["payroll_garnish_min_wage"]:
        assert row["payroll_garnish_min_wage_id"] == "US_2010_" + row["time_period_type_id"].removeprefix("Payroll")
        assert row["minimum_wage"] == 7.25
        # The install loader records its own run time.
        del row["last_updated_stamp"]
    header = saved["employment_pay_history"][0]
    detail = saved["employment_pay_detail"][0]
    assert detail["adj_calc_service_id"] == "PROOF_ADJ"
    assert detail["employment_pay_history_id"] == header["employment_pay_history_id"]
    assert header["pay_amount"] == detail["amount"] == 22
    assert saved["empl_position_class_skill"][0]["from_date"] is None
    return values


subprocess.run([pg / "pg_ctl", "-D", database, "-l", work / "pg.log", "-o",
                f"-h 127.0.0.1 -p {port} -c unix_socket_directories='' -c default_transaction_read_only=on", "-w", "start"], check=True)
try:
    resumed = load("resumed")
    clean = load("clean")
    assert resumed == clean, [a for a, b in zip(resumed, clean) if a != b]
    for kind, names in sets.items():
        with sqlite3.connect(work / (kind + ".db")) as db:
            assert not db.execute("SELECT count(*) FROM outcome WHERE state NOT IN ('written','excluded')").fetchone()[0]
            if notes:
                assert db.execute("SELECT count(*) FROM etl_key_map").fetchone() == (31,)
                assert db.execute("SELECT count(*) FROM outcome WHERE state='written' GROUP BY target").fetchall() == [(31,), (31,)]
                assert db.execute("SELECT count(*) FROM outcome WHERE state='excluded' GROUP BY target").fetchall() == [(9,), (9,)]
                continue
            if content:
                written, excluded = (8, []) if kind == "java-files" else (12, [(5,), (5,)])
                assert db.execute("SELECT count(*) FROM etl_key_map").fetchone() == (written,)
                assert db.execute("SELECT count(*) FROM outcome WHERE state='written' GROUP BY target").fetchall() == [(written,), (written,)]
                assert db.execute("SELECT count(*) FROM outcome WHERE state='excluded' GROUP BY target").fetchall() == excluded
                continue
            if audit:
                if kind == "java-audit":
                    assert db.execute("SELECT count(*) FROM etl_key_map").fetchone() == (8,)
                    assert db.execute("SELECT count(*) FROM outcome WHERE state='written' GROUP BY target").fetchall() == [(8,), (8,)]
                continue
            if orders:
                check_order_maps(db, kind, dict(zip(tables, clean, strict=True)))
                continue
            for table in names:
                if table in ("payment_organization", "payment_leg"):
                    for role in ("in", "out"):
                        mapping = ("leg_" if table == "payment_leg" else "payment_") + role
                        assert db.execute("SELECT count(*) FROM etl_key_map WHERE mapping=?", (mapping,)).fetchone()[0] == 1
                        assert db.execute("""SELECT count(*) FROM outcome WHERE mapping=? AND state='written'
                            GROUP BY target""", (mapping,)).fetchall() == [(1,), (1,)]
                    continue
                if table == "invoice_organization":
                    for mapping, expected in [("invoice_receivable", 1), ("invoice_payable", 2)]:
                        assert db.execute("SELECT count(*) FROM etl_key_map WHERE mapping=?", (mapping,)).fetchone()[0] == expected
                        assert db.execute("""SELECT count(*), count(*) FILTER (WHERE state='written')
                            FROM outcome WHERE mapping=? GROUP BY target""", (mapping,)).fetchall() == [(2, expected)] * 2
                    continue
                if table == "contact_list_policy":
                    # The three source keys contribute seven times to five distinct periods.
                    assert db.execute("""SELECT count(DISTINCT s.source_key), count(*), count(DISTINCT k.target_key)
                        FROM contact_policy_source s JOIN etl_key_map k ON k.mapping=s.mapping AND k.source_key=s.owner
                    """).fetchone() == (3, 7, 5)
                    assert db.execute("""SELECT count(*) FROM outcome WHERE mapping LIKE 'contact_list_email%'
                        GROUP BY target""").fetchall() == [(6,), (6,)]
                    continue
                count = db.execute("SELECT count(*) FROM etl_key_map WHERE mapping=?", (table,)).fetchone()[0]
                assert count == len(clean[tables.index(table)]), table
                states = db.execute(
                    "SELECT target, state, count(*) FROM outcome WHERE mapping=? GROUP BY target, state", (table,)
                ).fetchall()
                if owners and not count:
                    assert not states
                    continue
                assert len({target for target, _, _ in states}) == 2
                assert sorted(n for _, state, n in states if state == "written") == [count, count]
                assert [n for _, state, n in states if state == "excluded"] == (
                    [1, 1] if kind == "java-work-links" else []
                )
    print(f"PASS {len(sets)} sets, {sum(map(len, clean))} target rows, {len(tables)} tables, 2 targets, 2 seed reloads each")
finally:
    subprocess.run([pg / "pg_ctl", "-D", database, "-w", "stop"], check=True)
