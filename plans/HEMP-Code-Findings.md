# Code findings from writing the HEMP sets

Found while the HEMP sets of mr-mantle, mr-marble, mr-boss and mr-pass were written and reviewed (December 22, 2026), by
reading. The first two sections were rechecked against the code on December 26, 2026: of their 25 entries, 5 had been
fixed since, 14 are fixed, and the owner answered what was left of the other 6 and the five entries that waited for a
decision. What is to be built from those answers is below. The sections after it are not rechecked yet.

## Decided on December 26, 2026, to be built

| Subject | What holds today | Decided |
| --- | --- | --- |
| An event called off (`cancel#EventOccurrence`) | Its registrations and payments stay as they are. Cancelling several registrations at once takes the part paid back, so it can be done by hand. | A separate step after the cancel for an events manager: its registrations are cancelled, everything paid is refunded by default, with a reason. Who only edits calendar events starts no refund |
| A separation in People and what the person owned (`Lifecycle.js`) | Nothing is handed on until the account is disabled too. The guide says so and names the way around. | What they own is looked up when the separation is recorded, run by the system and showing HR names only, with one waiting step for each thing for an identity operator |
| Mailing lists: people added by staff, the two notices, "The person confirms each request" (`MarketingAudiences.js`, `ContactListPolicy.confirmationRequired`) | The texts say what happens: no message goes to people whom staff add, the notices are kept but not sent, and the confirmation setting is read by no check. | All three: the confirmation message, the two notices, and the setting enforced, so that staff no longer accept for a person on a list with the default setting |
| A granted forum appeal (`ForumModeration.js`) | It closes the review item and leaves the post rejected; Restore is a second step with rules of its own. | It also restores the post, under Restore's rules; where they refuse, the approval is refused with that reason |
| A calendar published by a link (`share#Calendar`) | The public page that opens it exists. No BOSS page makes, shows or ends a link. | The owner's form in BOSS Settings, Calendars: make one (view or free/busy, a password, an end date), a new link, end it |
| Marble: purchase approvals and counts | Marble has no page to decide on a purchase approval, and never posts a reviewed count. BOSS does both. | Both in Marble, the count first |
| Held messages in BOSS | Only Channel routing lists them, which case workers with the right to decide cannot open. | A "Held for review" list under Cases for whoever holds `SUPPORT_CASE_EDIT` |

Decided to stay as they are: a stock planner may approve their own request (`InventoryRequests.js`), and an importer who
also does payroll writes a first salary without a second person (`PeopleImport.js`, the decision of November 12, 2026).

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
