# Permission review index

The 317 entries use the review’s original classes, even where the later decisions change the outcome. The last column identifies the original part or the rule to recheck. Service counts refer to exact BOSS operation members. A service entry grant does not replace checks on status, owner, amount, audience, fields or a different user. An unlisted operation retains its previous domain gate.

## Class A

| Permission | Part | Treatment | Historical review evidence |
|---|---|---|---|
| `ADMIN_AUDIT_VIEW` | P1 | Framework service authorization policy | P1-02 |
| `ADMIN_BACKUP_RUN` | P1 | Framework service authorization policy | P1-02 |
| `ADMIN_BACKUP_VIEW` | P1 | Framework service authorization policy | P1-02 |
| `DRIVE_OWNER_CHANGE` | P1 | Parameter filter and owner guard | P1-03 |
| `EMAIL_ACCOUNT_OWNER_CHANGE` | P1 | Parameter filter and owner guard | P1-03 |
| `REPORT_OWNER_CHANGE` | P1 | Parameter filter and owner guard | P1-03 |
| `SHIPPING_CARRIER_EDIT` | P4 | Service grant for 2 operations with domain checks | Whole carrier setup services and needs DENY plus ALWAYS because the Warehouse root allows every member. |
| `COMMERCE_CHANNEL_OPERATE` | P5 | Service grant for 22 operations with domain checks | Whole service gate on channel operations inside the store scope. |
| `COMMERCE_MERCHANDISE` | P5 | Service grant for 8 operations with domain checks | Whole service gate on merchandising and review moderation and some sites only return a flag. |
| `COMMERCE_ORDER_VIEW` | P5 | Service grant for 15 operations with domain checks | Gate on store order and subscription reads and BOSS_COM_ORDERS repeats it for screens. |
| `COMMERCE_PLACEMENT_RESOLVE` | P5 | Service grant for 1 operation with domain checks | Gate on resolving a stuck placement (ShopOperations.js:372). |
| `COMMERCE_PROMOTION_EDIT` | P5 | Service grant for 7 operations with domain checks | Gate on promotion services. Same grant set as COMMERCE_STORE_EDIT. |
| `COMMERCE_RECOVERY` | P5 | Service grant for 1 operation with domain checks | Gate on cart recovery actions. |
| `COMMERCE_STORE_EDIT` | P5 | Service grant for 17 operations with domain checks | Gate on store edits (StoreAdmin.js:136). |
| `COMMERCE_SUBSCRIPTION_MANAGE` | P5 | Service grant for 3 operations with domain checks | Gate on subscription actions. |
| `COMMERCE_THEME_EDIT` | P5 | Service grant for 8 operations with domain checks | Gate on theme authoring. |
| `COMMERCE_THEME_PUBLISH` | P5 | Service grant for 2 operations with domain checks | Gate on theme publication. Same grant set as COMMERCE_PUBLISH. |
| `MARKETING_AUDIENCE_EDIT` | P5 | Service grant for 14 operations with domain checks | Gate on audience edits and two screen flags. Same grant set as the other four audience permissions. |
| `MARKETING_AUDIENCE_EXPORT` | P5 | Service grant for 1 operation with domain checks | Gate on export (P5-17). |
| `MARKETING_AUDIENCE_IMPORT` | P5 | Service grant for 3 operations with domain checks | Gate on import (P5-17). |
| `MARKETING_CAMPAIGN_EDIT` | P5 | Service grant for 12 operations with domain checks | Gate through the capability `campaignEdit`. Same grant set as content and send edit. |
| `MARKETING_CONFIGURE` | P5 | Service grant for 6 operations with domain checks | Settings gate and BOSS_MKT_SETTINGS repeats it. Same grant set as three other administrator permissions. |
| `MARKETING_SEND_EDIT` | P5 | Service grant for 16 operations with domain checks | Gate on send edits and also one of the readers of sending profiles. |
| `MESSAGE_SENDING_CONFIGURE` | P5 | Service grant for 1 operation with domain checks | Gate on sending profile edits and rows by organization (P5-11). |
| `MESSAGE_TEMPLATE_EDIT` | P5 | Service grant for 5 operations with domain checks | Gate on template edits. |
| `SALES_AGREEMENT_EDIT` | P5 | Service grant for 8 operations with domain checks | Gate on agreement edits and rows by organization. Same grant set as SALES_RECURRENCE_MANAGE. |
| `SALES_CONFIGURE` | P5 | Service grant for 7 operations with domain checks | Settings gate, mostly menu lines and BOSS_SAL_SETTINGS repeats it. |
| `SALES_CUSTOMER_INVITE` | P5 | Service grant for 1 operation with domain checks | Gate on customer invitations. |
| `SALES_IMPORT` | P5 | Service grant for 2 operations with domain checks | Gate on import, with SALES_OPPORTUNITY_EDIT. Same grant set as SALES_CUSTOMER_INVITE and SALES_TEAM_MANAGE. |
| `SALES_OPPORTUNITY_EDIT` | P5 | Service grant for 12 operations with domain checks | Gate on edits of a deal the user already sees. Same grant set as SALES_FORECAST_EDIT. |
| `SALES_QUOTE_EDIT` | P5 | Service grant for 18 operations with domain checks | Gate on quote edits and template management needs it with team manage or configure. |
| `SUPPORT_CONTACT_INVITE` | P5 | Service grant for 1 operation with domain checks | Gate on customer contact invitations. |
| `SUPPORT_KNOWLEDGE_EDIT` | P5 | Service grant for 3 operations with domain checks | Gate on knowledge review and article creation. |
| `EVIDENCE_VERIFY` | P6 | Service grant for 1 operation with domain checks | One service gate and the importer and second verifier rules stay in code. No BOSS group but ADMIN. |
| `INSIGHTS_AUTHOR` | P6 | Operation grant and credential restrictions | Parallel to `BOSS_INS_REPORT_AUTHOR` (rows not opened). |
| `INSIGHTS_DATASET_EDIT` | P6 | Operation grant and credential restrictions | Parallel to `BOSS_INS_DATASET_EDIT`. |
| `INSIGHTS_DATASET_VIEW` | P6 | Operation grant and credential restrictions | Always with DATASET_EDIT (one group). Area `datasets` already from authz. |
| `INSIGHTS_DISTRIBUTE` | P6 | Operation grant and credential restrictions | Settings.js:196 names its groups for a note. |
| `INSIGHTS_FLOW_EDIT` | P6 | Operation grant and credential restrictions | Parallel to `BOSS_INS_REPORT_FLOW` (lead). |
| `INSIGHTS_SCHEDULE` | P6 | Operation grant and credential restrictions | Five reading groups and parallel groups in file 12. |
| `INSIGHTS_SETTINGS_VIEW` | P6 | Operation grant and credential restrictions | Always with SETTINGS_EDIT (one group). |
| `INSIGHTS_VIEW` | P6 | Operation grant and credential restrictions | Same six groups as `BOSS_INS_REPORT_READ`. Site is the capability table only. |
| `PEOPLE_KIOSK_PUNCH` | P6 | Direct service grant plus device and PIN proof | Doubled by `BOSS_PPL_KIOSK`. |
## Class B

| Permission | Part | Treatment | Historical review evidence |
|---|---|---|---|
| `BANK_RECONCILE` | P2 | Service grant for 8 operations with domain checks | `check#BankAccess` need reconcile. Also a second requirement on bank account store (CustomerFinanceServices.xml:458). |
| `BUDGET_EDIT` | P2 | Service grant for 8 operations with domain checks | `budgetScope` writes. Budget filter rows exist (OrganizationFilters.xml:38-51). Also a budget reader alternative in purchasing. |
| `FISCAL_REOPEN` | P2 | Service grant for 1 operation with domain checks | Service gate plus TimePeriod filter (P2-09). |
| `INVOICE_HOLD` | P2 | Service grant for 1 operation with domain checks | `hold#Invoice` gate in the bill's organization. InvoiceHold has a filter row. |
| `INVOICE_MATCH` | P2 | Service grant for 2 operations with domain checks | Match writes in the bill's organization. Also a read alternative and one of three permissions that may ask for a hold release. |
| `PAYABLE_IMPORT` | P2 | Service grant for 1 operation with domain checks | Two whole services plus organization. Held by purchasing too. |
| `PAYMENT_VIEW` | P2 | Retain the domain gate alongside area and row checks | The broad payment read in an organization (PaymentWorkflow.js:389-391). |
| `TAX_STATEMENT_EDIT` | P2 | Service grant for 5 operations with domain checks | Tax identification store through `check#CustomerScope`. The `taxEdit` capability uses were not opened. |
| `MAINTENANCE_IMPORT` | P3 | Service grant for 2 operations with domain checks | Gate, needed together with `MAINTENANCE_RESOURCE_EDIT`, then an organization of the scope. |
| `MAINTENANCE_REQUEST` | P3 | Service grant for 1 operation with domain checks | Gate on reporting a problem, for the requester's own organizations. |
| `MAINTENANCE_RESOURCE_VIEW` | P3 | Retain the domain gate alongside area and row checks | Read gate for equipment and facilities plus scope. Two menu items. |
| `MAINTENANCE_SETTINGS_EDIT` | P3 | Service grant for 3 operations with domain checks | Gate plus organization. BOSS already has a DENY group and six menu gates for it. |
| `MAINTENANCE_VIEW` | P3 | Retain the domain gate alongside area and row checks | Read gate plus organization. Its absence turns on the assigned-only rule. |
| `METHOD_COST_APPROVE` | P3 | Retain the domain gate alongside area and row checks | Alternative to `PRODUCT_COST_APPROVE` in one capability. Use sites not opened beyond `WorkCenters.js:50`. |
| `METHOD_COST_EDIT` | P3 | Retain the domain gate alongside area and row checks | Alternative to the product cost permissions in one capability. |
| `METHOD_VIEW` | P3 | Retain the domain gate alongside area and row checks | Read list member only. |
| `PRODUCTION_COST_REVIEW` | P3 | Service grant for 1 operation with domain checks | Gate on the review request, read alternative, one flag. |
| `PRODUCTION_POLICY_EDIT` | P3 | Service grant for 2 operations with domain checks | Gate on policy edit, read alternative, organization from request checked. |
| `PRODUCTION_SCHEDULE` | P3 | Service grant for 1 operation with domain checks | First-step gates on scheduling and work center offline time. Uses of `canSchedule` not opened. |
| `PRODUCTION_VIEW` | P3 | Retain the domain gate alongside area and row checks | Read gate, often any-of with operate, supervise or `STOCK_ISSUE`. Row rule is the run's organization. |
| `QUALITY_INSPECT` | P3 | Service grant for 2 operations with domain checks | Gates on create, save, submit. Status flags in the read. Holder lookups (P3-16). |
| `QUALITY_TEMPLATE_EDIT` | P3 | Service grant for 1 operation with domain checks | One gate plus the template's organization. |
| `QUALITY_VERIFY` | P3 | Service grant for 1 operation with domain checks | Gate on verify. The submitter-may-not-verify rule stays in code. |
| `STOCK_POLICY_PLAN` | P3 | Service grant for 1 operation with domain checks | Gate on request approval and policy writes, with `STOCK_POLICY_MANAGE` as alternative. |
| `SUPPLY_PLAN_RUN` | P3 | Service grant for 3 operations with domain checks | Gates on run and schedule services. Organization and facilities from request, checked. |
| `SUPPLY_PLAN_VIEW` | P3 | Retain the domain gate alongside area and row checks | Read list member only. One grant group. |
| `WORK_PROCESS_EDIT` | P3 | Service grant for 5 operations with domain checks | Process policy's edit permission for maintenance procedures. |
| `WORK_PROCESS_VIEW` | P3 | Retain the domain gate alongside area and row checks | Reader of procedures. One menu item. |
| `PRODUCT_CATALOG_ADMIN` | P4 | Retain the domain gate alongside area and row checks | Top catalog tier and catalog and pricing settings by organization and BOSS Settings area already admin only. |
| `PRODUCT_CATALOG_EDIT` | P4 | Service grant for 4 operations with domain checks | Catalog writes by product owner, same rule as the Product filter row and shared products stay admin only. |
| `PRODUCT_CATALOG_VIEW` | P4 | Retain the domain gate alongside area and row checks | Gates whole catalog reads and row rule equals the Product filter row and held by most app root groups. |
| `PRODUCT_COST_ESTIMATE` | P4 | Service grant for 2 operations with domain checks | Drafts cost estimates of the user's organization and `ProductStandardCost` has no filter row. |
| `PURCHASE_POLICY_EDIT` | P4 | Service grant for 8 operations with domain checks | Purchasing settings by organization and doubles the admin-only `BOSS_PUR_SETTINGS` area. |
| `RETURN_POLICY_EDIT` | P4 | Service grant for 2 operations with domain checks | Return policy by organization and narrower than the BOSS Customer Service Settings area. |
| `SHIPMENT_LOAD_EDIT` | P4 | Service grant for 5 operations with domain checks | Load and wave services at a facility of the user's organizations and also addresses short pick notices. |
| `SHIPMENT_PACK` | P4 | Service grant for 4 operations with domain checks | Pack verbs at a facility of the user's organizations and no BOSS area group today. |
| `SHIPMENT_PICK` | P4 | Service grant for 2 operations with domain checks | Pick verbs at a facility of the user's organizations and BOSS Picking area exists. |
| `SHIPMENT_SHIP` | P4 | Service grant for 3 operations with domain checks | Ship, label, tracking and delivery verbs by facility owner and one of several alternates in transfers and return labels. |
| `SUPPLIER_SCORECARD_EDIT` | P4 | Service grant for 2 operations with domain checks | Scorecard services by organization and always granted with `PURCHASE_ORDER_EDIT`. |
| `COMMERCE_ALL_ORGANIZATIONS` | P5 | Retired in favor of the protected root | Sealed switch from the user's organizations to all (StoreAdmin.js:144, Commerce.js:82). Same grant set as COMMERCE_PLACEMENT_RESOLVE. |
| `MARKETING_ALL_ORGANIZATIONS` | P5 | Retired in favor of the protected root | Sealed switch and also read by the message services. |
| `MARKETING_REPORT_VIEW` | P5 | Retain the domain gate alongside area and row checks | Report read in the organization scope and dataset row filter (P5-16). |
| `MARKETING_VIEW` | P5 | Retain the domain gate alongside area and row checks | Root read and organization scope (P5-10). Also hides two fields on Sales forms. |
| `MESSAGE_TEMPLATE_VIEW` | P5 | Retain the domain gate alongside area and row checks | Template read in the member organizations (P5-11). |
| `SALES_ACCOUNT_EDIT` | P5 | Service grant for 6 operations with domain checks | Edit of an account whose owner organization is in scope. |
| `SALES_ALL_ORGANIZATIONS` | P5 | Retired in favor of the protected root | Sealed switch (SalesAccess.js:78-89). |
| `SALES_ORDER_EDIT` | P5 | Service grant for 7 operations with domain checks | Edit of an order whose vendor is an organization of the user. Same grant set as the two quote permissions. |
| `SALES_RECURRENCE_MANAGE` | P5 | Service grant for 2 operations with domain checks | Recurrence read and manage in the organization. |
| `SALES_REPORT_VIEW` | P5 | Retain the domain gate alongside area and row checks | Report read and BOSS_SAL_REPORTS repeats it and dataset row filter adds the assignment rule. |
| `ADMIN_ALL_ORGANIZATIONS` | P6 | Retired in favor of the protected root | Sealed switch, already paired with the `MANTLE_ACTIVE_ORG` row. ADMIN only, no bundle. |
| `EVIDENCE_ADMIN` | P6 | Service grant for 3 operations with domain checks | Organization from the request. No BOSS group but ADMIN. |
| `INSIGHTS_ALL_ORGANIZATIONS` | P6 | Retired in favor of the protected root | Same. |
| `INSIGHTS_SETTINGS_EDIT` | P6 | Operation grant and credential restrictions | Plus organization in scope. |
| `PARTY_LOCATION_EDIT` | P6 | Retain the domain gate alongside area and row checks | Reach mirrors the Party organization filter. |
| `PAYROLL_CONFIGURE` | P6 | Service grant for 5 operations with domain checks | Capability plus employer and use sites not opened. |
| `PEOPLE_ALL_ORGANIZATIONS` | P6 | Retired in favor of the protected root | Sealed switch read alone. Held by `BOSS_PEOPLE_ADMIN` too. P6-03. |
| `PEOPLE_CONFIGURE` | P6 | Service grant for 1 operation with domain checks | Employer scope and Lookups (shared vocabularies) is a plain gate. |
| `PEOPLE_DEVELOP_EDIT` | P6 | Service grant for 2 operations with domain checks | Capability plus employer. |
| `PEOPLE_EXPENSE_MANAGE` | P6 | Retain the domain gate alongside area and row checks | Capability plus employer and use sites not opened. |
| `PEOPLE_IMPORT` | P6 | Service grant for 2 operations with domain checks | Gate plus importer's organizations. |
| `PEOPLE_RECRUIT_VIEW` | P6 | Retain the domain gate alongside area and row checks | Capability plus employer (Recruiting.js:107-121). Always with RECRUIT_EDIT. |
| `PROJECT_ALL_ORGANIZATIONS` | P6 | Retired in favor of the protected root | Sealed switch read alone at 11 Mantle sites and one mr-boss site. ADMIN only, no bundle. |
| `PURCHASING_ALL_ORGANIZATIONS` | P6 | Retired in favor of the protected root | Same. |
| `RESOURCE_POLICY_EDIT` | P6 | Service grant for 2 operations with domain checks | Same and named as the mover of booking approvals (WorkOrders.js:188). |
| `RESOURCE_POLICY_VIEW` | P6 | Retain the domain gate alongside area and row checks | Capability plus organization and menu read. Always with POLICY_EDIT and OVERRIDE. |
| `SUPPORT_ALL_ORGANIZATIONS` | P6 | Retired in favor of the protected root | Same and `administrator` is the row alone. |
## Class C

| Permission | Part | Treatment | Historical review evidence |
|---|---|---|---|
| `MAINTENANCE_ASSIGNED_VIEW` | P3 | Area row policy plus record checks | Work assigned to the user's party. Id-list filter on `WorkEffort` (P3-09). |
| `MAINTENANCE_REQUEST_VIEW_OWN` | P3 | Area row policy plus record checks | Requests the user filed. Existing `filedByPartyId` filter form (P3-10). |
| `PRICE_EDIT` | P4 | Area row policy plus record checks | Writes sales direction price rows and lists of the user's organization and needs a new filter on `ProductPrice`. |
| `SUPPLIER_PRICE_EDIT` | P4 | Area row policy plus record checks | Writes purchase direction price rows and also publishes awarded prices (`Sourcing.js:946`). |
| `COMMERCE_VIEW` | P5 | Area row policy plus record checks | Root read and carries the organization and StoreStaff store limit (P5-08). |
| `SALES_FORECAST_EDIT` | P5 | Area row policy plus record checks | Submit own or managed team forecast, never another person's (P5-03). |
| `SALES_TEAM_VIEW` | P5 | Area row policy plus record checks | Switch from own or team rows to all rows of the organization (P5-02). |
| `SALES_VIEW` | P5 | Area row policy plus record checks | Root read and own or team rows (P5-02). |
| `ORG_CONSTITUTION_EDIT` | P6 | Administered organizations via Identity | Needs the administered set and one site, low value. |
| `PEOPLE_ROSTER_EDIT` | P6 | Area row policy plus record checks | Manager or HR scope by its description and use sites (Shifts.js) not opened. |
| `PEOPLE_SELF_SERVICE` | P6 | Area row policy plus record checks | Own party rule. Also a BOSS area (`BOSS_PPL_SELF`). |
| `PEOPLE_TEAM_VIEW` | P6 | Area row policy plus record checks | Reporting line pairs and needs a context value. |
| `PROJECT_VIEW_ALL` | P6 | Area row policy plus record checks | A switch inside the visibility rule. No BOSS group holds it but ADMIN. |
| `RESOURCE_BOOKING_VIEW_ASSIGNED` | P6 | Area row policy plus record checks | Rows of resources the user approves and only the table and a menu read were opened. |
## Class E

| Permission | Part | Treatment | Historical review evidence |
|---|---|---|---|
| `ADMIN_ACCESS_VIEW` | P1 | Keep the mixed checks on existing entry and record paths | P1-01. Entry gates could move, flags and `Audit.js:574` stay |
| `ADMIN_CONNECTION_MANAGE` | P1 | Keep the mixed checks on existing entry and record paths | P1-01 |
| `ADMIN_CONNECTION_VIEW` | P1 | Keep the mixed checks on existing entry and record paths | P1-01. Also registry data (P1-08) |
| `ADMIN_IDENTITY_MANAGE` | P1 | Keep the mixed checks on existing entry and record paths | P1-01 and P1-05 (B part already done in Mantle) |
| `ADMIN_IDENTITY_VIEW` | P1 | Keep the mixed checks on existing entry and record paths | P1-01 and P1-05 |
| `ADMIN_OPERATION_MANAGE` | P1 | Keep the mixed checks on existing entry and record paths | P1-01 |
| `ADMIN_OPERATION_VIEW` | P1 | Keep the mixed checks on existing entry and record paths | P1-01. Also a chat command's permission (data) |
| `ADMIN_OVERVIEW_VIEW` | P1 | Keep the mixed checks on existing entry and record paths | Readiness provider gates could move, 16 registry rows name it (P1-08) |
| `ADMIN_SETTINGS_MANAGE` | P1 | Keep the mixed checks on existing entry and record paths | P1-01 and P1-05 (hand-written organization test in two places) |
| `ADMIN_SETTINGS_VIEW` | P1 | Keep the mixed checks on existing entry and record paths | P1-01 |
| `ADMIN_TRANSFER_RUN` | P1 | Keep the mixed checks on existing entry and record paths | P1-01. Per-target permissions stay (`DataTransferLib.js:45`) |
| `ADMIN_TRANSFER_VIEW` | P1 | Keep the mixed checks on existing entry and record paths | P1-01. In reports it is "see every owner's rows" (`crates/moqui-report/src/delivery.rs:1685`, `:1778`) |
| `AgentAdmin` | P1 | Keep the mixed checks on existing entry and record paths | Screen and service gates under System (P1-07). Own-or-admin rules stay (`crates/moqui-llm/src/constitution/services.rs:745`) |
| `CHAT_COMMAND` | P1 | Keep the mixed checks on existing entry and record paths | P1-14 |
| `ChatBridgeAdmin` | P1 | Keep the mixed checks on existing entry and record paths | Service gates (`FW/service/org/moqui/chat/MeshRadio.js:67-69`) and own-or-admin row rules (`FW/service/org/moqui/chat/Mesh.js:299`) |
| `EXTERNAL_USER` | P1 | Audience and client filters plus direct checks | P1-04. Framework — a mark (D). Apps — audience rule (C, half done) |
| `ACCOUNTING_ADMIN` | P2 | Service grant for 9 operations with domain checks | Settings and policy writes in an organization are class B (InvoiceMatchServices.xml:355, Collections.js:508, CostingRates.js:95). Elsewhere it is an alternative in read gates. Two demo loaders are plain class A (mr-boss/service/ironstone/warehouse/DemoServices.xml:24, :46). |
| `ACCOUNTING_GL_POST` | P2 | Service grant for 7 operations with domain checks | Journal and period services are B. Manual posting rule is D (PostingGuard.js:521). Also a cost reader alternative in product cost modules. |
| `ACCOUNTING_VIEW` | P2 | Keep the mixed checks on existing entry and record paths | About 45 field flags outside finance (D). Finance read gates and ledger reads are B. |
| `CUSTOMER_CREDIT_VIEW` | P2 | Keep the mixed checks on existing entry and record paths | Credit status service is B (Credit.js:496). In order changes it only includes a section of the answer. |
| `FISCAL_CLOSE` | P2 | Service grant for 2 operations with domain checks | Close service is B through the `fiscalClose` capability. Closing entry posting is D (PostingGuard.js:523). |
| `PAYABLE_EDIT` | P2 | Keep the mixed checks on existing entry and record paths | Run and bill writes are B. Record writes pick it by the book's side (C). Capability flags and return rules are D. |
| `PAYABLE_VIEW` | P2 | Keep the mixed checks on existing entry and record paths | List reads are B. Record reads by side are C. Other modules use it to include invoice facts. |
| `PAYMENT_EDIT` | P2 | Service grant for 2 operations with domain checks | Run execution, transfers and refunds are B. Needs PAYMENT_VIEW too for payment writes (PaymentWorkflow.js:404). Gateway and check image reads are field rules. |
| `RECEIVABLE_EDIT` | P2 | Keep the mixed checks on existing entry and record paths | Organization level writes are B. Record writes by side are C. Borrowed by four other areas. |
| `RECEIVABLE_VIEW` | P2 | Keep the mixed checks on existing entry and record paths | List reads are B. Record reads by side are C. Other modules use it to include invoice and amount facts. |
| `FACILITY_EDIT` | P3 | Service grant for 6 operations with domain checks | Gates on setup, putaway, printer and box services (B). Per-record predicates in `MapPlaces.js` stay. |
| `MAINTENANCE_COST_VIEW` | P3 | Keep the mixed checks on existing entry and record paths | Gate on cost services plus scope (B). Hides cost fields inside shared reads (D). Also hides two BOSS tabs. |
| `MAINTENANCE_PLAN` | P3 | Keep the mixed checks on existing entry and record paths | Gates on plans, purchases, materials, requests (B). Threshold and status rules in work actions (D). Holder lookups. |
| `MAINTENANCE_RESOURCE_EDIT` | P3 | Service grant for 2 operations with domain checks | Gate plus scope (B). Custody change also open to an executing technician on the work (D). |
| `MAINTENANCE_SUPERVISE` | P3 | Keep the mixed checks on existing entry and record paths | Gates (B). Override of assignment, approval over threshold, status steps (D). |
| `METHOD_EDIT` | P3 | Service grant for 7 operations with domain checks | Capability gate with catalog owner scope (B). Amendment request branch (D). |
| `METHOD_RESOURCES` | P3 | Keep the mixed checks on existing entry and record paths | Gates on work center and outage services (B). Calendar predicate by record (D). |
| `PRODUCTION_COST_POST` | P3 | Keep the mixed checks on existing entry and record paths | Gates on preview, post and return (B, with accounting scope). Close action and approval kind (D). Financial field visibility. |
| `PRODUCTION_OPERATE` | P3 | Keep the mixed checks on existing entry and record paths | First-step gates on shop floor postings (B). Downtime action branch (D). |
| `PRODUCTION_PLAN` | P3 | Keep the mixed checks on existing entry and record paths | First-step gates on create, release, lines, split, clone (B). Transition table and field-change rule (D). |
| `PRODUCTION_SUPERVISE` | P3 | Keep the mixed checks on existing entry and record paths | Gates (B). Eight approval kinds, transition table, self-approval, unassigned start (D). |
| `QUALITY_DISPOSE` | P3 | Keep the mixed checks on existing entry and record paths | Gate on disposition (B). Conditional alternative on scrap, held-stock return, return side choice (D). |
| `STOCK_ADJUST` | P3 | Keep the mixed checks on existing entry and record paths | First-step gates (gate half A). Scrap alternative, lot field rule, blind count visibility (D). |
| `STOCK_COUNT` | P3 | Keep the mixed checks on existing entry and record paths | Gates. Short-pick branch (D). Assignee must hold it (holder lookup). |
| `STOCK_COUNT_REVIEW` | P3 | Keep the mixed checks on existing entry and record paths | Gates on review, recount, resolve. Blind count visibility (D). |
| `STOCK_ISSUE` | P3 | Keep the mixed checks on existing entry and record paths | First-step gates on issue, return, output receipt, backflush, maintenance issue. Three conditional checks (D). |
| `STOCK_MOVE` | P3 | Keep the mixed checks on existing entry and record paths | Ten first-step gates and three read gates. One check after a preview branch (D). |
| `STOCK_POLICY_MANAGE` | P3 | Service grant for 3 operations with domain checks | Gates on reservation repair and pools. Tracking default rule by row level (D). Notice recipient. |
| `STOCK_RECEIVE` | P3 | Keep the mixed checks on existing entry and record paths | First-step gates. Person-call-only checks and return side choice (D). |
| `EDI_ADMIN` | P4 | Keep the mixed checks on existing entry and record paths | Two retry gates (ADMIN only) and one every-connection switch by store. |
| `ORDER_CHANGE_REQUEST` | P4 | Keep the mixed checks on existing entry and record paths | Staff filing of any change kind on an order of the user's organization and kind and customer side rules stay. |
| `PRICE_VIEW` | P4 | Keep the mixed checks on existing entry and record paths | Hides purchase rows by direction (C) and hides amounts, labels and menu items elsewhere (D). |
| `PRODUCT_COST_VIEW` | P4 | Keep the mixed checks on existing entry and record paths | Gates cost reads (B) and withholds cost and margin fields in sales, production and insights results (D). |
| `PURCHASE_ORDER_EDIT` | P4 | Service grant for 5 operations with domain checks | Buyer writes by buying organization (B, equals the OrderPart row) and own request, side, link and notification rules stay. |
| `RETURN_AUTHORIZE` | P4 | Keep the mixed checks on existing entry and record paths | Customer return steps — organization (B), side and status (stay) and alternates with `SUPPORT_CASE_EDIT`. |
| `SUPPLIER_PRICE_VIEW` | P4 | Keep the mixed checks on existing entry and record paths | Hides sales rows by direction (C) and supplier prices inside planning, subcontract and maintenance results (D). |
| `SUPPLIER_PROFILE_EDIT` | P4 | Keep the mixed checks on existing entry and record paths | Buying fields of a supplier profile by organization (B) and field split and approval status step stay. |
| `SUPPLIER_RETURN_AUTHORIZE` | P4 | Keep the mixed checks on existing entry and record paths | Supplier return steps — organization (B), side and status (stay). |
| `COMMERCE_PUBLISH` | P5 | Keep the mixed checks on existing entry and record paths | Gate on page publication, plus the author check when a scheduled publication runs (D). |
| `CONTACT_ADMIN` | P5 | Keep the mixed checks on existing entry and record paths | Gates (duplicates scan, directory import) and in-call rules (delete, merge, shared party, all lists and blocks) (P5-12). |
| `MARKETING_AUDIENCE_VIEW` | P5 | Keep the mixed checks on existing entry and record paths | A read of the organization scope (B), a menu check, and the unmasked address rule (D). |
| `MARKETING_CONSENT_EDIT` | P5 | Keep the mixed checks on existing entry and record paths | Gate on consent changes and an option rule inside import (D). |
| `MARKETING_CONTENT_EDIT` | P5 | Keep the mixed checks on existing entry and record paths | Gate on content, plus the issuer rule for survey links (D). |
| `MARKETING_EVENT_MANAGE` | P5 | Keep the mixed checks on existing entry and record paths | Gate on event services, plus the issuer rule for registration links (D). |
| `MESSAGE_DELIVERY_REVIEW` | P5 | Keep the mixed checks on existing entry and record paths | Gate on reconcile (A) and a status rule (D). |
| `MESSAGE_SUPPRESSION_REVIEW` | P5 | Keep the mixed checks on existing entry and record paths | Reads every organization's blocks and alone ends one. |
| `SALES_QUOTE_SEND` | P5 | Keep the mixed checks on existing entry and record paths | Gate on quote issue (A) and issuer of customer quote links (D). |
| `SALES_TEAM_MANAGE` | P5 | Keep the mixed checks on existing entry and record paths | Team settings (A), targets and merges and templates in combination (D), manager sight of forecasts (C). |
| `SUPPORT_CASE_EDIT` | P5 | Keep the mixed checks on existing entry and record paths | Case and return work in the organization (B), queue rule in BOSS (C), "mine" rule, issuer of links and the customer claim (D). |
| `SUPPORT_CASE_MANAGE` | P5 | Keep the mixed checks on existing entry and record paths | Gates (merge, clock correction, members) and overrides (another agent's case, manage required moves). Same grant set as SUPPORT_CONTACT_INVITE. |
| `SUPPORT_POLICY_EDIT` | P5 | Service grant for 18 operations with domain checks | Settings gates (A) and a few rules that stay (P5-07). |
| `PAYROLL_EDIT` | P6 | Keep the mixed checks on existing entry and record paths | B with PAYROLL_VIEW and D as the `canEditPay` flag. |
| `PAYROLL_VIEW` | P6 | Keep the mixed checks on existing entry and record paths | Area A, employer B, `payrollOrigin` C, flags and engine D. |
| `PEOPLE_DEVELOP_VIEW` | P6 | Keep the mixed checks on existing entry and record paths | B rows and D levels (Development.js:126-140). Always with DEVELOP_EDIT. |
| `PEOPLE_DIRECTORY_VIEW` | P6 | Keep the mixed checks on existing entry and record paths | B for employer rows, D for the field level. Nine groups hold it, three apps. |
| `PEOPLE_HR_EDIT` | P6 | Keep the mixed checks on existing entry and record paths | B for writes and D where HR officers are listed among other users. |
| `PEOPLE_HR_VIEW` | P6 | Keep the mixed checks on existing entry and record paths | B rows, D field level and one menu read. Always with HR_EDIT in BOSS. |
| `PEOPLE_RECRUIT_EDIT` | P6 | Service grant for 4 operations with domain checks | B and D at Recruiting.js:1612 (another user's holding). |
| `PROJECT_CLIENT` | P6 | Audience and client filters plus direct checks | Marker of a kind of user. Rows done, reads stay. No bundle. |
| `PROJECT_MANAGE` | P6 | Management services and transitions plus record checks | Gates A (P6-08), role decisions C with P6-07, flags. |
## Class D

| Permission | Part | Treatment | Historical review evidence |
|---|---|---|---|
| `A2aServerUse` | P1 | Keep the domain permission | HTTP endpoint sign-in, no artifact frame (`crates/moqui-llm/src/a2a/mod.rs:441-442`). No grant |
| `ADMIN_ACCESS_MANAGE` | P1 | Keep the domain permission | S. Entry gates as P1-01, but sealed and used as `delegablePermissionId` data |
| `ADMIN_BACKUP_DOWNLOAD` | P1 | Keep the domain permission | S. Also a field-level switch for full exports (site list) |
| `ADMIN_CONSTITUTION_GLOBAL` | P1 | Keep the domain permission | S. Instance editor flag beside an organization test (`ConstitutionServices.xml:111`) |
| `ADMIN_IDENTITY_GLOBAL` | P1 | Keep the domain permission | S. Override that needs the record's other organizations (P1-05) |
| `ADMIN_LOGIN_AS` | P1 | Keep the domain permission | S. Bounded by what the target account holds (record data) |
| `ADMIN_PASSWORD` | P1 | Keep the domain permission | S. A flag inside `update#Password` (`FW/service/org/moqui/impl/UserServices.xml:221`) |
| `AIDE_READ` | P1 | Keep the domain permission | P1-11 |
| `AgentAudit` | P1 | Keep the domain permission | Own rows, or another user's with a log row per read (`crates/moqui-llm/src/assist/audit.rs:134-140`). No grant |
| `AgentCodeAdmin` | P1 | Keep the domain permission | S. Only the constant read (`crates/moqui-code/src/lib.rs:44`) |
| `AgentCodeHost` | P1 | Keep the domain permission | S. Only the constant read |
| `AgentCodeUse` | P1 | Keep the domain permission | Only the constant read. Class from the description, see Not checked |
| `AgentSkillAuthor` | P1 | Keep the domain permission | Only the constant read. Class from the description, see Not checked |
| `AgentUse` | P1 | Keep the domain permission | Checked for other users and on message and HTTP paths (`crates/moqui-llm/src/run/step.rs:1345`), withheld from external users |
| `COMPONENT_DEPLOY` | P1 | Keep the domain permission | S |
| `CONF_EDIT` | P1 | Keep the domain permission | S. Asked with ADMIN group membership (`crates/moqui-devkit/src/deploy/conf_edit.rs:48-55`) |
| `ChatStickerAdmin` | P1 | Keep the domain permission | Operator power. Uses of `isAdmin` not opened |
| `DATABASE_ADMIN` | P1 | Keep the domain permission | S. Includes field-level guards (`FW/entity/Wiki.eecas.xml:43-46`) |
| `DATABASE_EXTERNAL` | P1 | Keep the domain permission | S. Also "not production" (`crates/moqui-tools/src/ext.rs:57`) |
| `DEV_AIDE` | P1 | Keep the domain permission | P1-11 |
| `DEV_AIDE_EXTEND` | P1 | Keep the domain permission | P1-11 |
| `DEV_AIDE_VIEW` | P1 | Keep the domain permission | P1-11. No grant |
| `DashboardRemote` | P1 | Keep the domain permission | S. Servlet filter init-param (`FW/conf/MoquiDefaultConf.xml:771-772`) |
| `EMAIL_ACCOUNT_HOSTED` | P1 | Keep the domain permission | Decides fields of one record — an address, plain sign-in, a quota (`FW/service/org/moqui/mail/EmailClientServices.xml:268-274`, `:409`) |
| `ENCRYPTION_REWRAP` | P1 | Keep the domain permission | S |
| `ExamplePerm` | P1 | Keep the domain permission | Demo data, no site |
| `GIT_CI_ADMIN` | P1 | Keep the domain permission | S. Or authorization disabled (`crates/moqui-git/src/ci/service/pools.rs:72-75`) |
| `GIT_REPOSITORY_ADMIN` | P1 | Keep the domain permission | S. In BOSS it gates whole transitions (P1-10), but sealed |
| `INSTANCE_ADMIN` | P1 | Keep the domain permission | S |
| `KEY_ROTATE` | P1 | Keep the domain permission | S. With a recent sign-in (`crates/moqui-core/src/service/keys.rs:36-37`) |
| `LISTENER_CONTROL` | P1 | Keep the domain permission | S |
| `LOAD_RUNNER` | P1 | Keep the domain permission | S. Also a menu condition (`TOOLS/screen/Tools.xml:20-21`) |
| `LlmGatewayUse` | P1 | Keep the domain permission | S. HTTP endpoint. No grant |
| `MESH_ADMIN` | P1 | Keep the domain permission | S |
| `MESH_ADMIN_TRUST` | P1 | Keep the domain permission | S |
| `MESH_RADIO_KEY` | P1 | Keep the domain permission | S |
| `ML_MODEL_ADMIN` | P1 | Keep the domain permission | S. Asked with AgentAdmin (`crates/moqui-llm/src/local/admin.rs:157-166`) |
| `MONITOR_EVAL` | P1 | Keep the domain permission | Operator power under System (P1-07). A in form |
| `MONITOR_EVAL_RUN` | P1 | Keep the domain permission | As above |
| `MONITOR_INCIDENT` | P1 | Keep the domain permission | Also asked of an incident's owner, another user, with authorization off (`crates/moqui-report/src/incident.rs:346-347`) |
| `MONITOR_INGEST` | P1 | Keep the domain permission | An ingest key's owner must hold it (`crates/moqui-instance/src/monitor.rs:261-263`) |
| `MONITOR_PRIVATE_NETWORK` | P1 | Keep the domain permission | Sets one field of a record (`crates/moqui-instance/src/monitor.rs:342-343`) |
| `MONITOR_RECOVER` | P1 | Keep the domain permission | Operator power (P1-07). A in form |
| `MONITOR_RECOVER_ADMIN` | P1 | Keep the domain permission | As above. One site only decides whether an id's existence is told (`TOOLS/screen/System/Monitor/Recovery.xml:18-19`) |
| `MONITOR_REPLAY` | P1 | Keep the domain permission | Operator power (P1-07). A in form |
| `MONITOR_SETTINGS` | P1 | Keep the domain permission | As above |
| `McpServerUse` | P1 | Keep the domain permission | HTTP endpoint (`crates/moqui-llm/src/mcp/server.rs:494-495`) |
| `PushHealthAdmin` | P1 | Keep the domain permission | Operator power. One service gate (`FW/service/org/moqui/ui/NotificationServices.xml:673`), A in form |
| `REPORT_SAVE_LOCATION` | P1 | Keep the domain permission | S. One option of a schedule (`crates/moqui-report/src/schedule.rs:201-207`) |
| `REST_SCHEMA` | P1 | Keep the domain permission | S. Asked "even when artifact authorization is off" (`crates/moqui-core/src/screen/schema.rs:74-75`) |
| `SQL_RUNNER_WEB` | P1 | Keep the domain permission | S. Asked together with authz on the Tools root (P1-07) |
| `SSH_GIT` | P1 | Keep the domain permission | P1-13 |
| `SSH_SFTP` | P1 | Keep the domain permission | SSH server, no artifact frame |
| `SSH_SHELL` | P1 | Keep the domain permission | S |
| `SearchRemote` | P1 | Keep the domain permission | S. Servlet filter init-param (`FW/conf/MoquiDefaultConf.xml:767-768`) |
| `TERMINAL_HOST` | P1 | Keep the domain permission | S |
| `VAULT_ADMIN` | P1 | Keep the domain permission | S. Checked after authorization is turned off (`crates/moqui-vault-server/src/machine.rs:377-381`) |
| `VAULT_RECOVERY` | P1 | Keep the domain permission | S. With a recent sign-in (`crates/moqui-vault-server/src/recovery/mod.rs:66-72`). No grant |
| `VoiceAdmin` | P1 | Keep the domain permission | Operator power. Only `isAdmin` read (`FW/service/org/moqui/call/Voice.js:104-106`) |
| `WIKI_ANY_HTML` | P1 | Keep the domain permission | S. One field of a record (`FW/entity/Wiki.eecas.xml:48-49`) |
| `ACCOUNTING_ALL_ORGANIZATIONS` | P2 | Retired in favor of the protected root | Sealed every organization switch, read for other users too (P2-10). |
| `ACCOUNTING_POSTED_EDIT` | P2 | Keep the domain permission | Call stack rule in PostingGuard.js:574. Two Marble transitions could be authz rows. |
| `ACCOUNTING_SELF_APPROVAL` | P2 | Keep the domain permission | One setting's change to on. Screen and service both check. |
| `BUDGET_APPROVE` | P2 | Keep the domain permission | Decider of AakBudget, transition permission, self approval rule. |
| `BUDGET_OVERRIDE` | P2 | Keep the domain permission | Overrides a blocked amount check. Notification audience. |
| `CARD_NUMBER_EDIT` | P2 | Check every nonblank submission against an existing card on both write paths | Shows two form inputs. No server check found. |
| `CREDIT_HOLD_RELEASE` | P2 | Keep the domain permission | Decider of AakCreditHold, hold type `enumCode`, audience, also edits a customer's credit policy (Credit.js:556). |
| `GL_POST_CLOSED` | P2 | Keep the domain permission | Read only for a force post to a closed period. Screen and service both check. |
| `INVOICE_APPROVE` | P2 | Keep the domain permission | Decider, audience, tolerance and self approval rules (P2-07). |
| `INVOICE_HOLD_RELEASE` | P2 | Keep the domain permission | Placer may not release. Audience of release requests. |
| `PAYMENT_HOLD_RELEASE` | P2 | Keep the domain permission | Only as the `enumCode` of the payment hold type. |
| `PAYMENT_NUMBER_VIEW` | P2 | Keep the domain permission | Whole numbers in one service answer. |
| `PAYMENT_RUN_APPROVE` | P2 | Service grant for 1 operation with domain checks | Decider of AakPaymentRun, audience, creator may not approve. Also lets a holder import bank returns. |
| `FACILITY_ALL_ORGANIZATIONS` | P3 | Retired in favor of the protected root | Sealed. Returns the null scope. BOSS also requires an active-organization ALWAYS row. |
| `LOT_EXPIRY_EXTEND` | P3 | Keep the domain permission | One field (expiry extended) inside `correct#LotMetadata`. |
| `MAINTENANCE_ALL_ORGANIZATIONS` | P3 | Retired in favor of the protected root | Sealed. Returns the null scope only with a read capability. |
| `MAINTENANCE_EXECUTE` | P3 | Keep the domain permission | Used with assignment and status in every action rule. Holder lookup for readiness. |
| `METHOD_APPROVE` | P3 | Service grant for 1 operation with domain checks | Approval step permission in data and an action branch for amendments. |
| `WORK_PROCESS_APPROVE` | P3 | Keep the domain permission | Approval step permission in data. Holder lookup for approvers. |
| `ORDER_APPROVE` | P4 | Keep the domain permission | Order approval step by side and gate and release permission of the Manual hold type. |
| `ORDER_CHANGE_APPLY` | P4 | Keep the domain permission | Apply step, needed only for cancel and substitute kinds and also places Change holds. |
| `ORDER_CHANGE_APPROVE` | P4 | Keep the domain permission | Decide permission of approval kind `OakOrderChange`, no self approval. |
| `ORDER_CHANGE_HOLD_RELEASE` | P4 | Keep the domain permission | Release permission named on hold type `OhtChange`. |
| `PRODUCT_COST_APPROVE` | P4 | Service grant for 1 operation with domain checks | Decide permission of approval kind `AakStandardCost` and also in cost read lists. |
| `PRODUCT_COST_SELF_APPROVAL` | P4 | Keep the domain permission | Guards turning one setting on and no grant, ADMIN passes implicitly. |
| `PURCHASE_APPROVE` | P4 | Keep the domain permission | Decide permission of five purchasing approval kinds and approver lists and budget view and supplier approval status. |
| `PURCHASE_HOLD_RELEASE` | P4 | Keep the domain permission | Release permission named on hold type `OhtPurchase`. |
| `PURCHASE_ORDER_APPROVE` | P4 | Keep the domain permission | Approve step of a purchase part when the approval gate is off and Manual holds by side. |
| `RETURN_CREDIT_APPROVE` | P4 | Keep the domain permission | Needed only for a credit without receipt, together with `INVOICE_APPROVE`. |
| `RETURN_EXCEPTION_APPROVE` | P4 | Keep the domain permission | Decide permission of approval kind `RakReturnException` and approver list. |
| `SHIPMENT_UNSHIP` | P4 | Service grant for 1 operation with domain checks | Status step back from shipped or delivered, kept apart from shipping by decision. |
| `SUPPLIER_TERMS_EDIT` | P4 | Keep the domain permission | Finance fields of the supplier profile and a flag in a read that needs an accounting permission. |
| `WARRANTY_APPROVE` | P4 | Keep the domain permission | Decide permission of approval kind `RqkWarrantyException` and also a read permission for claims. |
| `COMMERCE_THEME_CODE` | P5 | Keep the domain permission | Needed inside one call depending on the file path (ThemeAuthoring.js:972). |
| `CONTACT_BOOK_OWNER_CHANGE` | P5 | Keep the domain permission | Another user's books (P5-13). |
| `MARKETING_APPROVE` | P5 | Keep the domain permission | Decide permission of approval kinds, self approval off, approver lists for other users (P5-04). |
| `MARKETING_CHECKIN` | P5 | Keep the domain permission | Device group permission tied to a registered tablet. |
| `MARKETING_DISPATCH` | P5 | Keep the domain permission | Status dependent, kept apart from approval by seed, issuer of survey links. Same grant set as MESSAGE_DELIVERY_REVIEW. |
| `MARKETING_OWNER_CHANGE` | P5 | Keep the domain permission | Another user's campaign roles (P5-13). |
| `PUBLIC_SITE_OPERATE` | P5 | Keep the domain permission | Sealed operator power over every public site (P5-15). |
| `SALES_APPROVE` | P5 | Keep the domain permission | Decide permission, approver groups, approver only sight of quotes (P5-04). Same grant set as SALES_ORDER_APPROVE. |
| `SALES_ORDER_APPROVE` | P5 | Keep the domain permission | Approver reach by status and decision (P5-04). |
| `SALES_ORDER_CHANGE` | P5 | Keep the domain permission | Change operator reach by status (P5-04). |
| `SALES_OWNER_CHANGE` | P5 | Keep the domain permission | Another user's assignments (P5-13). |
| `ALLOCATION_APPROVE` | P6 | Keep the domain permission | Engine kind, holder lists. |
| `CALENDAR_OWNER_CHANGE` | P6 | Keep the domain permission | Another user's calendars. |
| `MILESTONE_APPROVE` | P6 | Keep the domain permission | Makes a viewer a gate manager. P6-18. |
| `PAYROLL_APPROVE` | P6 | Keep the domain permission | Engine `decidePermissionId` and candidate lists. |
| `PAYROLL_REPAIR` | P6 | Keep the domain permission | Decides inside a call. ADMIN only, no bundle. |
| `PEOPLE_APPROVAL_OWNER_CHANGE` | P6 | Keep the domain permission | Another user's rules. No bundle. |
| `PEOPLE_CASE_HANDLE` | P6 | Keep the domain permission | Needs the Assignee row and handlers listed among users (PeopleCases.js:103-110, :220-235). |
| `PEOPLE_REQUEST_APPROVE` | P6 | Keep the domain permission | Engine `decidePermissionId` and screen flags. |
| `RECORD_NOTE_ADMIN` | P6 | Keep the domain permission | Author override. No BOSS group holds it but ADMIN. |
| `RESOURCE_BOOKING_APPROVE` | P6 | Keep the domain permission | Then "approves this resource". Always with VIEW_ASSIGNED. |
| `RESOURCE_BOOKING_OVERRIDE` | P6 | Keep the domain permission | Policy flag, scope and reason. |
| `TIMESHEET_APPROVE` | P6 | Keep the domain permission | Policy "any" and organization staff. |
| `TIME_ENTRY_RATE` | P6 | Keep the domain permission | `managesMoney()` — shows or hides money fields. |
| `WORKING_HOURS_EDIT` | P6 | Keep the domain permission | One of four alternative rights with record data. |

The twelve scope switches are retired across classes. The same system-wide decision covers switches that were not independent inventory entries.
