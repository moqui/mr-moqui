# HEMP

**企业自动化整体流程：一种面向分析与设计的敏捷方法**

David E. Jones

本书是《HEMP: An agile approach to analysis and design》修订版 1.0（2013 年，ISBN-13 978-1484184226，ISBN-10 148418422X）的重新发行。作者按本仓库的条款，以 CC0 1.0 及其专利授权（仓库根目录的 `LICENSE.md`）发布这些文件。纸质版保持原样，它是本电子版的母本。

本书随 MR Moqui 发布，本身没有独立的修订号：它的发布版本就是仓库的版本号（仓库 `Cargo.toml` 中 `[workspace.package]` 的 `version`，目前为 0.1.0），Book 屏幕会显示它。各次发布之间改了什么，就是本目录的 git 历史：本目录的第一次提交就是当初出版的修订版 1.0，此后每一次改动都是一次独立的提交。

Dev AIDE 在它的 Book 屏幕（开发实例上的 [/qapps/dev/Book](/qapps/dev/Book)）中展示本书。凡是 Dev AIDE 有对应屏幕的 HEMP 工件，讲它的那一章就说明该步骤在那里怎么做；于是本书既是这些屏幕的指南，也是 dev agent 的 skill（Dev AIDE 的 `skill/hemp-*.md`，它们按需读取本书的章节）所引用的依据。

## 自修订版 1.0 以来的变更

- 本书的网站地址已从前言中删除：那个网站已不在线。
- 前言中的“All Rights Reserved”以及请求作者许可的那段话，改为本版按 CC0 1.0 发布。
- 纸质版的目录就是下面的“目录”。
- 前言的“关于本书”说明了本版是什么。
- 第 8 章围绕 git 中的组件为 Dev AIDE 重写：工具应当具备的功能保留；2013 年的 wiki、项目管理工具与代码托管，换成了 `hemp/` 文件、Workspace、Artifact Browser、Tasks 与群组服务器，并写明 Dev AIDE 将为 HEMP 在这些之上补充什么。
- 附录把每个示例同时按 HEMP 集合的文件形式给出，示例组件把它们保存在自己的 `hemp/` 目录里。
- 第 1 章说明 Dev AIDE 把工件和工具放在哪里，以及 Overview 如何取代一张图。
- 第 2 章在每项高层活动之后，说明它对应 Dev AIDE 的哪个菜单项、该步骤在那里怎么做；它的引言介绍菜单与 Overview。
- 第 3 章在每件工件的小节之后，说明它在 Dev AIDE 的 Requirements 屏幕中怎么做：哪个屏幕、`hemp/` 下的哪个文件、要写哪些链接、保存时跑哪些检查、Overview 统计什么；并在“编写与评审：具体做法”之后说明这些工作在屏幕上的顺序。
- 两幅图——工件图与附录的线框图——是按原图重绘的画板（`figures/HempArtifactDiagram.excalidraw`、 `figures/GroupMilestoneWireframe1.excalidraw`），旁边各放一张 SVG，由各章展示；线框图同时是示例组件为它的纲要画的布局草图。
- 第 5 章说明如何根据屏幕纲要在画板上画布局草图，以及如何把故事放到画板上做设计评审；第 1 章与第 8 章说明画板就在那里。
- 第 4 章说明重叠与差距如何记录在 Existing System 中：故事的分析文件、它指向活动与上游屏幕、服务的链接、为每项活动推导出的状态，以及各项检查与 Overview 显示的内容。
- 第 5 章说明用户界面在 User Interface Design 中如何设计：带小节、元素与字段及其链接的纲要文件；Create screen 的原型，即带屏幕内标签的功能线框图；Finish；附加的图片；由纲要绘出的屏幕流图；各项检查；以及 Overview 的线框图与屏幕卡片。
- 第 6 章在每件工件的小节之后，说明它在 Dev AIDE 的 Technical Design 屏幕中怎么做：按故事流与按数据概念的数据陈述、Add to data model 与上游实体的扩展、纲要或接口字段上的数据映射及其按实体的视图、流程纲要与系统接口，以及指向已建成之物、并在代码中带标签的链接。
- 第 1、2、3、8 章用现在时说明 Dev AIDE 如今做的事：由纲要绘出的屏幕流、技术设计的各个屏幕、每项活动在其故事行上的状态、References 与 Designed by 双向显示 HEMP 链接、命令行上的追踪、标签及其检查，以及作为功能线框图的原型。
- 第 7 章说明测试场景的步骤怎样显示其测试文件的最近结果；这些结果不改变任何活动的状态。
- 第 7 章的质量保证有三个概念图上点出、2013 年正文未展开的小节：实现评审、高层测试场景与低层（任务）测试场景，各自说明在 Dev AIDE 的 Review 屏幕中怎么做：评审文件的轮次、标记与验收，以及它们赋予每项活动的状态；Create scenario 与带标签的 Save as spec；以及组件的 spec；第 2 章的 Review 段落点名了它们。
- 第 2 至 7 章在某个步骤属于 Dev Assist 能完成或起草的那一类时，说明由它的哪个 skill 来做：访谈、分析、屏幕纲要、数据陈述与实现评审，以及从设计出发的几套配方。
- 每章旁边有中文译本（`<章节>.zh.md`），Book 屏幕按段把它排在英文之下（`lang` 可选 `en`、`zh` 或 `both`）；译法约定与术语表见 `TRANSLATION.md`。

## 目录

- [前言](Preface.zh.md)：读者对象、关于作者、关于本书
- [1. 每晚同样的那件事](The-Same-Thing-Every-Night.zh.md)：需求与设计的区别、何必非要需求、为失败与变更做规划、复杂度随规模增长、敏捷方法论、图
- [2. HEMP 的故事](The-Story-of-HEMP.zh.md)：作为一个流程故事的过程
- [3. 收集需求](Gathering-Requirements.zh.md)：业务流程故事、需求陈述与待纳入想法、参与者定义与体验故事、业务案例、编写与评审
- [4. 在既有系统之上构建](Building-on-Existing-Systems.zh.md)：重叠描述、差距描述
- [5. 用户界面设计](User-Interface-Design.zh.md)：屏幕纲要、线框图与原型、屏幕流与菜单结构、图形设计、设计评审与测试
- [6. 技术设计](Technical-Design.zh.md)：数据映射与建模、数据陈述、数据模型、数据映射、初始数据与测试数据、自动化流程纲要、系统接口设计
- [7. 实现](Implementation.zh.md)：软件开发、质量保证（实现评审、高层测试场景、低层（任务）测试场景）、业务实施、套装软件与市场推广、持续开发
- [8. 工具与系统](Tools-and-Systems.zh.md)：一个工具应当提供什么
- [9. 案例研究](Case-Studies.zh.md)：四个项目及其教训
- [附录：示例](Examples.zh.md)：一个业务流程故事、参与者定义、一个体验故事、数据陈述、一个数据模型、一个屏幕纲要、一张线框图、一份屏幕数据映射

## 工件

![The HEMP artifacts, by group, with the roles that produce them and which feeds which](figures/HempArtifactDiagram.svg)

每件工件、书中讲它的小节，以及它在 Dev AIDE 中的屏幕，位于其所属阶段的菜单项之下。

| 工件 | 在书中 | Dev AIDE 屏幕 | |
| --- | --- | --- | --- |
| 流程及其工件 | [2. HEMP 的故事](The-Story-of-HEMP.zh.md) | [Overview](/qapps/dev/Overview) | |
| 业务案例 | [业务案例](Gathering-Requirements.zh.md#业务案例) | [Requirements](/qapps/dev/Requirements) › [Business Case](/qapps/dev/Requirements/BusinessCase) | |
| 需求陈述、待纳入想法 | [需求陈述与待纳入想法](Gathering-Requirements.zh.md#需求陈述与待纳入想法) | [Requirements](/qapps/dev/Requirements) › [Requirement Statement](/qapps/dev/Requirements/Statements) | |
| 流程故事 | [业务流程故事](Gathering-Requirements.zh.md#业务流程故事)、[编写与评审：具体做法](Gathering-Requirements.zh.md#编写与评审-具体做法) | [Requirements](/qapps/dev/Requirements) › [Process Story](/qapps/dev/Requirements/Stories) | |
| 参与者定义 | [参与者定义与体验故事](Gathering-Requirements.zh.md#参与者定义与体验故事) | [Requirements](/qapps/dev/Requirements) › [Actor Definition](/qapps/dev/Requirements/Actors) | |
| 体验故事 | [参与者定义与体验故事](Gathering-Requirements.zh.md#参与者定义与体验故事) | [Requirements](/qapps/dev/Requirements) › [Experience Story](/qapps/dev/Requirements/Experience) | |
| 重叠描述 | [重叠描述](Building-on-Existing-Systems.zh.md#重叠描述) | [Existing System](/qapps/dev/ExistingSystem) › [Overlaps and Gaps](/qapps/dev/ExistingSystem/Analysis) | |
| 差距描述 | [差距描述](Building-on-Existing-Systems.zh.md#差距描述) | [Existing System](/qapps/dev/ExistingSystem) › [Overlaps and Gaps](/qapps/dev/ExistingSystem/Analysis) | |
| 屏幕纲要 | [屏幕纲要](User-Interface-Design.zh.md#屏幕纲要) | [User Interface Design](/qapps/dev/UiDesign) › [Screen Outline](/qapps/dev/UiDesign/Outlines) | |
| 功能线框图 | [线框图与原型](User-Interface-Design.zh.md#线框图与原型) | [User Interface Design](/qapps/dev/UiDesign) › [Screen Outline](/qapps/dev/UiDesign/Outlines) | |
| 屏幕流图 | [屏幕流与菜单结构](User-Interface-Design.zh.md#屏幕流与菜单结构) | [User Interface Design](/qapps/dev/UiDesign) › [Screen Flow Diagram](/qapps/dev/UiDesign/Flow) | |
| 图形设计 | [图形设计](User-Interface-Design.zh.md#图形设计) | [User Interface Design](/qapps/dev/UiDesign) › [Graphic Design](/qapps/dev/UiDesign/GraphicDesign) | |
| 数据陈述 | [数据陈述](Technical-Design.zh.md#数据陈述) | [Technical Design](/qapps/dev/TechnicalDesign) › [Data Statement](/qapps/dev/TechnicalDesign/DataStatements) | |
| 数据模型 | [数据模型](Technical-Design.zh.md#数据模型) | [Technical Design](/qapps/dev/TechnicalDesign) › [Data Model](/qapps/dev/TechnicalDesign/DataModel) | |
| 数据映射 | [数据映射](Technical-Design.zh.md#数据映射) | [Technical Design](/qapps/dev/TechnicalDesign) › [Data Mapping](/qapps/dev/TechnicalDesign/DataMapping) | |
| 初始数据 | [初始数据与测试数据](Technical-Design.zh.md#初始数据与测试数据) | [Technical Design](/qapps/dev/TechnicalDesign) › [Initial Data](/qapps/dev/TechnicalDesign/InitialData) | |
| 流程纲要 | [自动化流程纲要](Technical-Design.zh.md#自动化流程纲要) | [Technical Design](/qapps/dev/TechnicalDesign) › [Process Outline](/qapps/dev/TechnicalDesign/ProcessOutlines) | |
| 系统接口 | [系统接口设计](Technical-Design.zh.md#系统接口设计) | [Technical Design](/qapps/dev/TechnicalDesign) › [System Interface](/qapps/dev/TechnicalDesign/SystemInterfaces) | |
| 屏幕 | [软件开发](Implementation.zh.md#软件开发) | [Implementation](/qapps/dev/Implementation) › [Screen](/qapps/dev/Implementation/Screens) | |
| 服务与 API | [软件开发](Implementation.zh.md#软件开发) | [Implementation](/qapps/dev/Implementation) › [Service & API](/qapps/dev/Implementation/Services) | |
| 高层测试场景 | [高层测试场景](Implementation.zh.md#高层测试场景) | [Review](/qapps/dev/Review) › [Test Scenario](/qapps/dev/Review/TestScenarios) | |
| 低层（任务）测试场景 | [低层（任务）测试场景](Implementation.zh.md#低层-任务-测试场景) | [Review](/qapps/dev/Review) › [Test Scenario](/qapps/dev/Review/TestScenarios?at=specs) | |
| 实现评审（Dev AIDE 的：第六项活动的记录） | [实现评审](Implementation.zh.md#实现评审)、[2. HEMP 的故事](The-Story-of-HEMP.zh.md) | [Review](/qapps/dev/Review) › [Implementation Review](/qapps/dev/Review/Implementation) | |
| 最终用户文档 | [业务实施](Implementation.zh.md#业务实施) | [Implementation](/qapps/dev/Implementation) › [End User Documentation](/qapps/dev/Implementation/Documentation) | |
| 部署与迁移计划 | [业务实施](Implementation.zh.md#业务实施) | [Implementation](/qapps/dev/Implementation) › [Deployment and Migration Plan](/qapps/dev/Implementation/Deployment) | |
| 画板（Dev AIDE 的：与设计一起保存的图）、布局草图 | [线框图与原型](User-Interface-Design.zh.md#线框图与原型) | [Boards](/qapps/dev/Boards) › [Boards](/qapps/dev/Boards/List) | |
| 工具 | [8. 工具与系统](Tools-and-Systems.zh.md) | [Workspace](/qapps/dev/Workspace)、[Repositories](/qapps/dev/Repositories)、[Artifacts](/qapps/dev/Artifacts)、[Tasks](/qapps/dev/Tasks)、[Settings](/qapps/dev/Settings) | |
