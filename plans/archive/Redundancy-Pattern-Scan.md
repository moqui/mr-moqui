# Pattern scan

Checkout: /home/claude/moqui/mr-moqui. Test directories excluded. Each count is a candidate, not a finding.

## Line patterns by component

| Pattern | framework | tools | webroot | basic-comms | dev-aide | mr-mantle | mr-boss | mr-marble | mr-pass |
|---|---|---|---|---|---|---|---|---|---|
| content storage entity named directly (DbResource/ContentBlob/GitObject) | 28 |  |  |  |  | 38 | 4 |  |  |
| getStackNameString (caller inspection) |  |  |  |  |  | 1 |  |  |  |
| hand-built qvt markup with empty tui twins (5+ in a screen) |  | 1 |  | 5 |  |  | 7 |  |  |
| hard-coded user group name in screen/service | 38 | 2 |  | 2 | 1 | 57 | 76 | 4 |  |
| isInGroup (group check, not a permission) | 20 |  |  | 2 | 1 | 38 | 74 | 4 |  |
| list() then filter in JS |  |  | 1 |  |  |  |  |  |  |
| own empty check (compare 'empty' / ObjectUtilities exist) | 33 | 2 | 1 | 1 |  | 142 | 45 | 9 |  |
| own in-effect date check (filterMapListByDate/EntityLib.active exist) | 1 |  |  |  |  | 37 | 5 | 2 |  |
| pass-through service (one service-call) | 6 |  |  | 1 |  | 18 | 3 |  |  |
| randomString as a record id | 6 |  |  |  |  | 30 | 1 |  | 7 |
| raw fetch/XHR from a screen |  | 1 | 41 | 3 |  |  | 5 |  | 14 |
| screen with an inline script over 40 lines |  | 38 | 3 | 9 | 5 |  | 47 | 8 | 1 |
| service body is one script over 60 lines | 67 | 2 |  | 17 |  | 99 | 84 |  | 1 |

## Helpers defined in 8 or more files

| Helper | Files | Variants | By component | First seen |
|---|---|---|---|---|
| `text` | 252 | 21 | framework 22, tools 9, mr-mantle 202, mr-boss 14, mr-marble 4, mr-pass 1 | base/framework/service/org/moqui/admin/ConfigurationLib.js:22 |
| `blank` | 231 | 8 | framework 29, mr-mantle 154, mr-boss 40, mr-marble 8 | base/framework/service/org/moqui/chat/ChatExpiry.js:65 |
| `nowMs` | 119 | 9 | framework 22, mr-mantle 93, mr-boss 3, mr-pass 1 | base/framework/service/org/moqui/admin/Readiness.js:36 |
| `L` | 100 | 5 | framework 16, mr-mantle 42, mr-boss 40, mr-marble 2 | base/framework/service/org/moqui/chat/MeshRadio.js:44 |
| `enumText` | 94 | 4 | mr-mantle 75, mr-boss 19 | addon/mr-mantle/service/mantle/request/CaseSummary.js:30 |
| `find` | 66 | 14 | framework 44, mr-mantle 22 | base/framework/service/org/moqui/admin/ConfigurationLib.js:7 |
| `dec` | 65 | 3 | mr-mantle 51, mr-boss 11, mr-marble 3 | addon/mr-mantle/service/mantle/sales/SalesAnalysis.js:34 |
| `statusText` | 61 | 9 | framework 1, mr-mantle 43, mr-boss 17 | base/framework/service/org/moqui/maps/GeoData.js:188 |
| `one` | 58 | 12 | framework 37, mr-mantle 20, mr-pass 1 | base/framework/service/org/moqui/admin/ConfigurationLib.js:8 |
| `likeText` | 51 | 4 | framework 1, mr-mantle 32, mr-boss 18 | base/framework/service/org/moqui/admin/ConfigurationLocalization.js:31 |
| `zero` | 46 | 1 | mr-mantle 44, mr-boss 2 | addon/mr-mantle/service/mantle/sales/SalesAnalysis.js:33 |
| `unique` | 43 | 11 | framework 1, mr-mantle 27, mr-boss 15 | base/framework/service/org/moqui/maps/MapOgc.js:80 |
| `now` | 42 | 7 | framework 7, mr-mantle 28, mr-boss 7 | base/framework/service/org/moqui/admin/OperationTopics.js:47 |
| `yes` | 39 | 8 | framework 15, mr-mantle 21, mr-boss 2, mr-pass 1 | base/framework/service/org/moqui/admin/ConfigurationProtocols.js:54 |
| `quantityText` | 38 | 9 | mr-mantle 18, mr-boss 20 | addon/mr-mantle/service/mantle/order/ShopCart.js:65 |
| `t` | 37 | 1 | tools 4, basic-comms 19, mr-boss 14 | base/tools/screen/Maps/Browse.qvue:534 |
| `partyName` | 37 | 3 | mr-mantle 37 | addon/mr-mantle/service/mantle/sales/SalesForecasts.js:59 |
| `stamp` | 35 | 8 | framework 2, mr-mantle 33 | base/framework/service/org/moqui/admin/ConfigurationLib.js:21 |
| `number` | 34 | 7 | framework 1, mr-mantle 18, mr-boss 15 | base/framework/service/org/moqui/admin/OperationJobs.js:71 |
| `truthy` | 33 | 4 | framework 1, mr-mantle 29, mr-boss 1, mr-marble 2 | base/framework/service/org/moqui/call/Calls.js:108 |
| `dayText` | 33 | 11 | mr-mantle 21, mr-boss 12 | addon/mr-mantle/service/mantle/sales/SalesAccounts.js:26 |
| `unavailable` | 32 | 24 | mr-mantle 32 | addon/mr-mantle/service/mantle/request/CaseFeedback.js:75 |
| `flag` | 31 | 5 | framework 2, tools 2, mr-mantle 26, mr-boss 1 | base/framework/service/org/moqui/report/ReportWrites.js:19 |
| `dateText` | 31 | 13 | framework 1, tools 2, mr-mantle 24, mr-boss 3, mr-marble 1 | base/framework/service/org/moqui/maps/MapPackages.js:745 |
| `rows` | 29 | 8 | framework 20, mr-mantle 8, mr-boss 1 | base/framework/service/org/moqui/admin/ConfigurationLib.js:9 |
| `isInternal` | 29 | 4 | mr-mantle 23, mr-boss 5, mr-marble 1 | addon/mr-mantle/service/mantle/request/PurchaseRequests.js:86 |
| `revisionOf` | 28 | 17 | tools 1, mr-mantle 27 | base/tools/template/ReportDelivery.js:577 |
| `ms` | 28 | 6 | framework 20, mr-mantle 6, mr-boss 1, mr-marble 1 | base/framework/service/org/moqui/admin/AccessHistory.js:29 |
| `approvals` | 25 | 4 | mr-mantle 24, mr-boss 1 | addon/mr-mantle/service/mantle/sales/SalesSettings.js:866 |
| `given` | 23 | 7 | framework 3, mr-mantle 20 | base/framework/service/org/moqui/admin/OperationJobs.js:609 |
| `call` | 21 | 7 | framework 3, mr-mantle 10, mr-boss 7, mr-pass 1 | base/framework/service/org/moqui/admin/AccessMatrix.js:28 |
| `policy` | 20 | 9 | mr-mantle 19, mr-boss 1 | addon/mr-mantle/service/mantle/facility/ReorderRules.js:9 |
| `stampOf` | 18 | 3 | mr-mantle 18 | addon/mr-mantle/service/mantle/sales/SalesIntake.js:626 |
| `refused` | 18 | 7 | framework 6, mr-mantle 7, mr-boss 5 | base/framework/service/org/moqui/admin/ConfigurationLib.js:36 |
| `organizationName` | 17 | 4 | mr-mantle 17 | addon/mr-mantle/service/mantle/request/PeopleCases.js:210 |
| `money` | 17 | 12 | mr-mantle 10, mr-boss 3, mr-marble 1, mr-pass 3 | addon/mr-mantle/service/mantle/shipment/carrier/TestCarrier.js:33 |
| `iso` | 17 | 6 | framework 3, mr-mantle 13, mr-pass 1 | base/framework/service/org/moqui/admin/ConfigurationLib.js:19 |
| `fail` | 17 | 1 | framework 1, mr-mantle 11, mr-pass 5 | base/framework/service/org/moqui/public/Account.js:3 |
| `statusLabels` | 16 | 1 | mr-mantle 14, mr-boss 2 | addon/mr-mantle/service/mantle/request/PurchaseRequests.js:74 |
| `publicApps` | 16 | 1 | mr-mantle 16 | addon/mr-mantle/service/mantle/public/StoreTopics.js:24 |

## Service bodies

| Component | XML actions only | XML actions with script | native/location/interface | pass-through (one service-call) | script: one-line module call | script: over 10 lines | script: up to 10 lines |
|---|---|---|---|---|---|---|---|
| framework | 87 | 44 | 1006 | 6 | 724 | 286 | 66 |
| tools | 0 | 0 | 117 | 0 | 0 | 5 | 0 |
| basic-comms | 2 | 3 | 16 | 1 | 0 | 77 | 7 |
| dev-aide | 0 | 0 | 305 | 0 | 1 | 0 | 3 |
| mr-mantle | 2071 | 536 | 383 | 18 | 833 | 343 | 55 |
| mr-boss | 418 | 134 | 30 | 3 | 148 | 406 | 93 |
| mr-marble | 0 | 2 | 0 | 0 | 1 | 0 | 0 |
| mr-pass | 0 | 0 | 0 | 0 | 1 | 1 | 0 |

## Screens

| Component | empty tui twins | entity-find in screen | qvt text blocks | screens | screens with a script over 40 lines | screens with entity-find | screens with isInGroup | service-call in screen |
|---|---|---|---|---|---|---|---|---|
| framework | 0 | 0 | 0 | 10 | 0 | 0 | 0 | 0 |
| tools | 23 | 241 | 123 | 319 | 38 | 95 | 0 | 490 |
| webroot | 2 | 2 | 1 | 31 | 3 | 1 | 0 | 34 |
| basic-comms | 46 | 7 | 46 | 80 | 9 | 2 | 0 | 130 |
| dev-aide | 1 | 0 | 5 | 83 | 5 | 0 | 1 | 239 |
| mr-boss | 124 | 195 | 751 | 1238 | 47 | 102 | 18 | 2655 |
| mr-marble | 0 | 1480 | 4 | 413 | 8 | 285 | 1 | 1041 |
| mr-pass | 0 | 0 | 0 | 173 | 1 | 0 | 0 | 0 |

Same verb#noun defined in two components: 207

## Samples

- **content storage entity named directly (DbResource/ContentBlob/GitObject):** base/framework/conf/MoquiDefaultConf.xml:990; base/framework/service/org/moqui/resource/ResourceServices.xml:15; base/framework/service/org/moqui/resource/ResourceServices.xml:21; base/framework/service/org/moqui/git/GitServices.xml:842; base/framework/service/org/moqui/git/GitServices.xml:843; base/framework/entity/GitCiEntities.xml:119; base/framework/entity/GitCiEntities.xml:172; base/framework/entity/ResourceEntities.xml:21
- **hard-coded user group name in screen/service:** base/framework/service/org/moqui/admin/AccessCapabilities.js:599; base/framework/service/org/moqui/admin/OperationTopics.js:83; base/framework/service/org/moqui/admin/OperationTopics.js:87; base/framework/service/org/moqui/admin/OperationJobs.js:476; base/framework/service/org/moqui/admin/Readiness.js:295; base/framework/service/org/moqui/admin/Identity.js:32; base/framework/service/org/moqui/admin/Identity.js:124; base/framework/service/org/moqui/admin/EndpointSecrets.js:35
- **isInGroup (group check, not a permission):** base/framework/service/org/moqui/admin/ConfigurationProviders.js:284; base/framework/service/org/moqui/admin/EndpointSecrets.js:35; base/framework/service/org/moqui/admin/Access.js:108; base/framework/service/org/moqui/admin/Access.js:145; base/framework/service/org/moqui/admin/Access.js:199; base/framework/service/org/moqui/admin/Access.js:214; base/framework/service/org/moqui/admin/Access.js:222; base/framework/service/org/moqui/admin/Access.js:261
- **own in-effect date check (filterMapListByDate/EntityLib.active exist):** base/framework/service/org/moqui/ui/UnitPolicy.js:37; addon/mr-mantle/service/mantle/sales/SalesSettings.js:204; addon/mr-mantle/service/mantle/sales/SalesSettings.js:440; addon/mr-mantle/service/mantle/sales/SalesSettings.js:470; addon/mr-mantle/service/mantle/sales/SalesSettings.js:572; addon/mr-mantle/service/mantle/sales/SalesSettings.js:647; addon/mr-mantle/service/mantle/sales/SalesIntake.js:499; addon/mr-mantle/service/mantle/sales/SalesIntake.js:513
- **own empty check (compare 'empty' / ObjectUtilities exist):** base/framework/service/org/moqui/ui/ShellServices.xml:128; base/framework/service/org/moqui/chat/ChatExpiry.js:65; base/framework/service/org/moqui/chat/ChatKeys.js:85; base/framework/service/org/moqui/chat/ChatPeople.js:82; base/framework/service/org/moqui/chat/ChatBlocks.js:46; base/framework/service/org/moqui/chat/MeshRadio.js:43; base/framework/service/org/moqui/chat/ChatSchedule.js:63; base/framework/service/org/moqui/chat/GroupMe.js:35
- **randomString as a record id:** base/framework/service/org/moqui/public/Account.js:213; base/framework/service/org/moqui/public/Account.js:370; base/framework/service/org/moqui/public/Account.js:493; base/framework/service/org/moqui/chat/ChatKeys.js:253; base/framework/service/org/moqui/call/Calls.js:2220; base/framework/service/org/moqui/maps/LocationShares.js:555; addon/mr-mantle/service/mantle/request/SupportPortal.js:506; addon/mr-mantle/service/mantle/smithy/SmithySite.js:869
- **raw fetch/XHR from a screen:** base/tools/screen/Tools/Sql.qvue:484; base/webroot/screen/webroot/sw.js:88; base/webroot/screen/webroot/sw.js:121; base/webroot/screen/webroot/js/WebrootCrypto.js:141; base/webroot/screen/webroot/js/WebrootReport.js:586; base/webroot/screen/webroot/js/WebrootReport.js:1092; base/webroot/screen/webroot/js/WebrootReport.js:1561; base/webroot/screen/webroot/js/WebrootReport.js:1838
- **list() then filter in JS:** base/webroot/screen/webroot/js/WebrootVue.qvt.js:12306
- **getStackNameString (caller inspection):** addon/mr-mantle/service/mantle/product/AssetServices.xml:2314
- **service body is one script over 60 lines:** base/framework/service/org/moqui/ui/NotificationServices.xml get#UserNotifications (95 lines); base/framework/service/org/moqui/ui/StatusServices.xml get#StatusBar (84 lines); base/framework/service/org/moqui/edge/ClientSyncServices.xml upload#Chunk (81 lines); base/framework/service/org/moqui/resource/FileServices.xml get#DriveAccess (97 lines); base/framework/service/org/moqui/resource/FileServices.xml create#Drive (69 lines); base/framework/service/org/moqui/resource/FileServices.xml list#Folder (148 lines); base/framework/service/org/moqui/resource/FileServices.xml find#Resources (155 lines); base/framework/service/org/moqui/resource/FileServices.xml upload#Resource (130 lines)
- **pass-through service (one service-call):** base/framework/service/org/moqui/ui/NotificationServices.xml approve#NotificationMessage -> org.moqui.ui.NotificationServices.decide#NotificationMessage; base/framework/service/org/moqui/ui/NotificationServices.xml refuse#NotificationMessage -> org.moqui.ui.NotificationServices.decide#NotificationMessage; base/framework/service/org/moqui/agent/ConversationServices.xml start#Run -> org.moqui.agent.ConversationServices.call#Operation; base/framework/service/org/moqui/agent/ConversationServices.xml cancel#Run -> org.moqui.agent.ConversationServices.call#Operation; base/framework/service/org/moqui/agent/ConversationServices.xml submit#Input -> org.moqui.agent.ConversationServices.call#Operation; base/framework/service/org/moqui/agent/ConversationServices.xml get#Events -> org.moqui.agent.ConversationServices.call#Operation; base/basic-comms/service/org/moqui/comms/BoardServices.xml create#Board -> org.moqui.resource.WikiServices.create#WikiBoard; addon/mr-mantle/service/mantle/facility/FacilityServices.xml create#FacilityNote -> mantle.party.CommunicationServices.log#RecordNote
- **screen with an inline script over 40 lines:** base/tools/screen/Maps/LocalMap.xml (58 lines); base/tools/screen/Maps/Browse.xml (104 lines); base/tools/screen/Maps/Configuration/Settings.xml (53 lines); base/tools/screen/Tools/Etl.xml (58 lines); base/tools/screen/Tools/Home.xml (184 lines); base/tools/screen/Tools/SqlTui.xml (42 lines); base/tools/screen/Tools/Database/Activity.xml (45 lines); base/tools/screen/Tools/Database/SpeedTest.xml (118 lines)
- **hand-built qvt markup with empty tui twins (5+ in a screen):** base/tools/screen/System/Home.xml (5); base/basic-comms/screen/BasicComms/Home.xml (9); base/basic-comms/screen/BasicComms/Settings/MailAccounts/List.xml (6); base/basic-comms/screen/BasicComms/Settings/MailAccounts/Account.xml (11); base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add/Test.xml (10); base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add/Connect.xml (8); addon/mr-boss/screen/Projects/Home.xml (5); addon/mr-boss/screen/Projects/Projects/Roadmap.xml (5)
