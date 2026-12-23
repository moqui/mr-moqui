# Code findings from writing the HEMP sets

Found while the HEMP sets of mr-mantle, mr-marble, mr-boss and mr-pass were written and reviewed (December 22, 2026).
Everything here was found by reading. Nothing was run and no code was changed. "Read twice" means that the code was read
again after a reviewer reported it. Permission grants (which group holds which right) were not reviewed, so a grant may
still refuse a call named below.

## Rights and money

| Where | What | Read twice |
| --- | --- | --- |
| BOSS Projects, new project, `ProjectServices.xml:1064-1071` (`save#ProjectModules`) | Links a repository the user may only view. `link#Repository` (`CodeServices.xml:290-303`) asks for the delete right, since a project's leads become maintainers of its repositories. | yes |
| Marble Bulk Cost Update, `FindAsset.xml:35`, `AssetServices.xml:490-532` | No permission check. Correcting one asset asks for `ACCOUNTING_POSTED_EDIT`. | yes |
| Marble Adjust on an invoice, `EditInvoice.xml:634`, `InvoiceServices.xml:1084-1129` | No permission, reason or limit but the unpaid total, so it passes by the approval of write-offs. | yes |
| Mantle `adjust#FinancialAccount` | No permission check. | no |
| BOSS and Mantle events, `EventServices.xml:1514` | Cancelling an event leaves its registrations and payments as they are; `plan/design-marketing.md:1316` says the cancellation policy is applied. | in part |
| BOSS Marketing `Registrations.xml:135-142` | Cancelling several registrations has no field for the part paid back, though the service takes one. | no |
| Marble `ProjectSummary.xml:184-198`, EditProject | Rates and profit shown without `TIME_ENTRY_RATE`. | no |
| Mantle `PayrollAssignments.js:1134` | A payroll editor may change their own payroll bank account; the other writers of pay refuse one's own. | no |
| Mantle `InventoryRequests.js:93-137` | A stock planner may approve their own request. | no |
| tools ConnectionDetail, "All fields" | Shows stored secrets to the administrator of the instance. | no |

## Does not do what it says

| Where | What | Read twice |
| --- | --- | --- |
| PASS `View.js:1905-1926`, `Forum.js:2424, 2484` | Saving a site's mounts deletes the Smithy mount, adds `/forum` and turns disabled mounts on. | by the reviewer |
| PASS `View.js:692-699`, `SiteDetail.xml:393-459` | "Save registration policy" turns off the approval of new members. | by the reviewer |
| PASS `Login.xml:8`, `View.js:510-522` | Sign-in by a provider fails unless the visitor came from the code pages; afterwards they land on the forum. | by the reviewer |
| PASS private conversations | Links use the wrong anchors and lose `rootCommEventId`: page not found. | by the reviewer |
| Mantle `Lifecycle.js:602-624` | Disabling an account on a later day pauses its reports and alerts at once. | yes |
| Mantle `Lifecycle.js:1285`, BOSS `Provisioning.js:117` | A separation in People offers nothing for handover until the account is disabled too. | yes |
| BOSS `BillingServices.xml:642-643`, `InvoiceWorkflow.js:58, 462` | Projects offers "Resume changes" and "Cancel the invoice" on a posted invoice; both are refused. | yes |
| Mantle `InvoiceEntities.xml:59-62`, `Approvals.js:907` | Nobody is told that a customer's invoice or credit waits for approval, and BOSS's Approvals page leaves it out. | yes |
| BOSS `Manufacturing/WorkOrders/Find.xml:56` | A card that may not be moved ends in a script error instead of the reason. | yes |
| BOSS Marketing `ListDetail.xml:117`, `MarketingPortal.js:268, 417-419` | Says that people added by staff are asked to confirm; no mail goes to them. | no |
| Mantle `MarketingAudiences.js:28-33` | A list's subscribe and unsubscribe notices can be chosen but are never sent. | no |
| BOSS `DueMaintenance.xml:212-235`, `DueHistory.xml:54-66` | Offers to combine fewer than two dates, which is refused; an overdue plan counted from its last completion cannot be skipped. `:216-224` shows the reading form to people who are then refused. | no |
| Marble `SelectAsset.xml`, `StockMoves.js:33-60` | "Create Container ID" and "To Pool" are ignored. | no |
| Mantle `ContactListPolicy.confirmationRequired` | Has no effect. | no |
| tools `InstanceDetail.xml:164-165` | Removing an instance with its volumes does not say that its data goes too. | no |

## For a decision

- A granted forum appeal does not bring the refused post back (`ForumModeration.js:514-560, 813-826`): change the code or the text?
- A calendar can be published by a link only by a program. No BOSS page makes, shows or ends such a link
  (`CalendarServices.xml:374`; `mr-boss` `CalendarServices.xml:1180` leaves it out of the shares).
- An import of employees records a first salary without a second person if the importer also does payroll (documented).
- Marble has no place to decide on a purchase approval, and its counts are reviewed but never posted.
- In BOSS, only Channel routing shows held messages, which case workers with the right to decide cannot open.

## Broken links and missing pieces

- Marble: `PickLocationMoves.xml:22`; `FindRequest.xml:27`; `PartyTimeEntries.xml:193`; `EditRequest.xml:135`;
  `BudgetAccountsEntry.xml:22`; `EditFeatureGroup.xml:125` (`categoryName`); unused transitions `FindPhysicalInventory.xml:27, 30`;
  the handheld screens are mounted nowhere.
- Mantle: `CustomerFinanceServices.xml:198` (`orderDate`); `ManufacturingServices.xml:178` (`productIdTo`);
  `TenantSubscriptionServices.xml:50, 63, 72` (services that do not exist); `AssetServices.xml:887` (never reached);
  `PayrollServices.xml:914, 969` (no quantity, unlike `:528, :531`); `Accounting.xml:124, 229` (`PeriodRunKind` twice).
- BOSS: Quick create's "More options" for a task only opens the list; "Create a case" is missing in the Inbox's message actions;
  the filter of `Automations.xml:100` lacks three triggers; `Content.xml:77` offers a kind that cannot be linked.
- PASS: Sign in in the forum's header has no `returnTo`; the mailing list setting is documented but not on `Categories.xml`.

## Texts that are out of date

- BOSS: `PayGroups.xml:225`; `ProjectDetail/Settings.xml:301`; `AutomationDetail.xml:318`; `CampaignDetail.xml:232, 540`;
  `SendDetail.xml:280`; `WorkPolicy.xml:188`; `StoreDetail.xml:193`; `TemplateEditorTui.xml:75` (shows a permission id);
  `MaintenanceCostReport.xml:58, 117` (not localized); `docs/screen/products/Product-Import.md:3, 13`.
- Mantle: `PayrollEntities.xml:228` and the texts that no pay group can be live; `AutomationServices.xml:52`; `Invoice-Status.md:77`.
- PASS: `Registration.xml:7`.

## Not supported yet

Payroll rules of any country (only a group calculated by an outside provider can be live), tax filing, GRNI accrual,
revaluation of foreign currency, consolidation, cash forecast, conversion of transfer suggestions, SSCC labels, EDI 860, 865, 824, 999 and
TA1 and EDIFACT, a notice to a refused applicant.
