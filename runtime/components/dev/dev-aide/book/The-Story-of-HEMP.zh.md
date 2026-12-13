# 2. HEMP 的故事

HEMP 的故事本身就是一个业务流程故事，与你用来收集和组织需求的故事一样。它用参与者与动作，描述构成 HEMP 的那些活动。这个故事会让你看到业务流程故事长什么样，并把 HEMP 所面向的业务情境介绍给你。

加粗的句子是高层活动，由随后更细的活动组成。在庞大的业务流程故事里，先写一个只含这些高层活动的摘要故事，再链接到各自展开它们的详细故事（放在单独文档里），是很有用的做法。

**在 Dev AIDE 中。** [Overview](/qapps/dev/Overview) 打开在 **Phases** 上。选一个组件，沿工件走到它工作发生的屏幕。在手机上，展开一个阶段就能看到它的工件。**Relationships** 把选中的工件放在它的输入与输出之间；选中一个邻居就沿一条连接走。**Full artifact diagram** 打开本章完整的工件图，带该组件的计数，以及终端所用分组列表的链接。**Coverage** 显示每个阶段推进到哪一步，并链接到每项度量背后的工作。对站点组件，计数包含从它的摘要故事到达的上游故事。没有 HEMP 集合的组件会给出一个开始写流程故事的链接。**In the book** 下的三个工件在这里打开它们的小节。

接着是本章每项高层活动对应的一个菜单项：Requirements、Existing System、User Interface Design、Technical Design、 Implementation 与 Review。每一个都打开一个简短页面，引用它的高层活动，说明由谁来做，列出它的工件，并链接到本书讲这件事的那一章。其后是 Boards、各工具（Workspace、Repositories、Artifacts、Tasks 与 Settings）以及本书。每件需求与设计工件都是组件 `hemp/` 目录下的一个文件，所以它与代码一起放在 git 里，被共享、评审、版本化；而数据模型、屏幕和服务本身就是组件的实体与代码。

**业务分析师与专家用户收集并记录需求。** 专家用户口头描述业务活动。业务分析师把活动记录进业务流程故事，需要时提问，以澄清或展开专家用户所描述的内容。

如果专家用户描述的是一个高层想法而不是某项具体的业务活动，业务分析师把它记为一条“待纳入想法”。如果这个想法无法纳入故事，业务分析师把它记为一条需求陈述。

流程故事的基本结构一旦成形，业务分析师与专家用户就评审待纳入想法、修改故事，逐一改动相关活动、按需增加活动，让这个想法在整个业务流程中都得到体现。

对关键的系统用户，业务分析师可选地与专家用户以及代表特定参与者的实际用户一起写用户体验故事。业务分析师评审用户体验故事，确保每项活动都被业务流程故事涵盖。

专家用户或其他利益相关者可选地写一份业务案例文档，描述总体业务目标及其财务影响。业务分析师与专家用户把业务流程故事对照业务案例的细节来评审，确保所记录的业务活动能够达成业务目标。

专家用户评审故事，指出措辞错误或不清晰之处、遗漏的相关细节，以及阅读时想到的任何其他内容。业务分析师修改业务流程故事，直到专家用户确信所有相关内容都已体现、业务分析师也确信故事可理解、可执行。

**在 Dev AIDE 中。** 这是 [Requirements](/qapps/dev/Requirements)：它的每件工件一个屏幕——[Business Case](/qapps/dev/Requirements/BusinessCase)、[Process Story](/qapps/dev/Requirements/Stories)（故事树、故事编辑器，以及按散文或按纲要阅读故事）、[Actor Definition](/qapps/dev/Requirements/Actors)、带待纳入想法的 [Requirement Statement](/qapps/dev/Requirements/Statements)，以及 [Experience Story](/qapps/dev/Requirements/Experience)——各自对应 `hemp/` 下的文件（`business-case.xml`、`story/`、`actors.xml`、`requirements.xml`、`experience/`）。第 3 章说明每件工件在那里怎么做。在 Assist 抽屉里，Dev Assist 的 `hemp-interview` skill 承担业务分析师的角色：把专家用户说的写成活动，搁置待纳入想法，并提出详细故事，每样都作为待接受的变更集。

**业务分析师记录与既有系统的重叠和差距。** 如果有将被修改或扩展的既有系统，业务分析师评审业务流程故事中的每项活动，把它记录为既有系统中的一个重叠或一个差距。

对每个重叠，业务分析师记录该活动在既有系统中怎么做。对每个差距，业务分析师记录既有系统中只部分重叠的那些方面，并把它加入供设计与实现的差距清单。

**在 Dev AIDE 中。** 这是 [Existing System](/qapps/dev/ExistingSystem)。既有系统就是上游组件，即站点组件所扩展的那些组件。在它的 Overlaps and Gaps 中，重叠描述点出已经在做某项活动的屏幕与服务；差距则进入设计，在站点组件里作为扩展构建出来；每项活动的状态由它们推出（[第 4 章](Building-on-Existing-Systems.zh.md)）。Dev Assist 的 `hemp-analysis` skill 起草这些描述：对每项活动搜索上游组件，提出一个重叠或一个差距。

**UI 设计师设计屏幕与报表。** 依据业务流程故事中的活动（以及可用的差距描述），UI 设计师勾勒屏幕与报表的内容，为屏幕和报表纲要配上功能线框图，可选地画出屏幕流图，以展示每个应用内屏幕之间的切换。

业务分析师评审纲要与线框图，核对设计是否满足需求，需要时向 UI 设计师提问，也可以完全在与 UI 设计师的对话中完成评审。

UI 设计师与业务分析师用角色扮演的方式，和专家用户一起评审屏幕纲要与线框图。专家用户照着业务流程故事，说明自己作为各个参与者会怎么执行每个动作。UI 设计师扮演系统，说明系统对每个用户动作会如何响应，包括随屏幕切换从一张线框图跳到另一张。

UI 设计师依据业务分析师与专家用户的意见修改纲要和线框图。如果专家用户的意见要求改变业务流程，业务分析师修改相关故事， UI 设计师按更新后的需求修改设计。

**在 Dev AIDE 中。** 这是 [User Interface Design](/qapps/dev/UiDesign)。屏幕纲要在 [Screen Outline](/qapps/dev/UiDesign/Outlines) 中编辑，[Screen Flow Diagram](/qapps/dev/UiDesign/Flow) 由纲要生成，而不是画出来的。功能线框图就是一个原型：Create screen 依据它的纲要做出一个草稿屏幕，并在屏幕构建器（Implementation › [Screen](/qapps/dev/Implementation/Screens)）中打开，往里面加示例数据，角色扮演走的就是它。Dev Assist 的 `hemp-outline` skill 依据差距活动起草纲要，每个元素都链接到它的活动，布局草图则留给 Draw sketch。

**系统架构师为数据建模，并定义系统接口。** 系统架构师评审业务流程故事中的每项活动，依据参与者要记录或查阅的显式数据或隐含数据，写数据陈述。

系统架构师评审屏幕与报表纲要，把每个字段映射到既有数据模型中的字段。如果既有数据模型中没有合适的字段，系统架构师记录数据陈述，描述该字段及其与其他数据概念的关系。

系统架构师评审用户界面，依据预期的系统架构（尤其是移动端或桌面端上的客户端应用），设计用于处理用户输入、并为呈现准备更复杂数据的服务与/或 API。

系统架构师评审业务流程故事，找出所有系统与系统之间的交互（相对于用户与系统之间的交互），为每一处找出既有的系统接口，或者定义一个系统接口（Web 服务、文件投放、API 调用等）。系统架构师把系统接口中的每个字段映射到数据模型；对数据模型中没有对应字段的字段，记录数据陈述，描述该字段及其与其他数据概念的关系。

系统架构师按数据概念组织数据陈述，把它们分组以便建模，并去除重复的陈述。系统架构师把每条数据陈述映射到数据模型，按需依据数据陈述扩展数据模型，并为相关字段更新用户界面与系统接口的数据映射。

系统架构师定义初始数据与测试数据，用来展示数据的结构，并供测试使用。

**在 Dev AIDE 中。** 这是 [Technical Design](/qapps/dev/TechnicalDesign)。它的 [Data Model](/qapps/dev/TechnicalDesign/DataModel) 就是实体建模器，上游实体在那里于站点组件中被扩展；它的 [Initial Data](/qapps/dev/TechnicalDesign/InitialData) 就是带加载与检查的数据文件。旁边是各项设计的屏幕：[Data Statement](/qapps/dev/TechnicalDesign/DataStatements)、[Data Mapping](/qapps/dev/TechnicalDesign/DataMapping)、 [Process Outline](/qapps/dev/TechnicalDesign/ProcessOutlines) 与 [System Interface](/qapps/dev/TechnicalDesign/SystemInterfaces)。Dev Assist 的 `hemp-data` skill 依据活动与纲要的字段写数据陈述，并提出它们的映射与数据模型的扩展。

**软件开发人员实现用户界面与系统接口的设计。** 软件开发人员评审业务流程故事，理解要做的东西处在什么上下文中，然后实现用户界面设计与技术设计所描述的软件。

**在 Dev AIDE 中。** 这是 [Implementation](/qapps/dev/Implementation)：屏幕构建器（[Screen](/qapps/dev/Implementation/Screens)）、服务编写器（[Service & API](/qapps/dev/Implementation/Services)）、 ECA 规则（[ECA Rule](/qapps/dev/Implementation/Rules)），以及站点组件对上游组件所做的扩展（[Customization](/qapps/dev/Implementation/Customizations)）。[Workspace](/qapps/dev/Workspace) 是同一批文件上的完整编辑器，带 git。Dev Assist 的配方从一份设计出发，改动工件之前先问它的追踪，于是它知道这处改动是为什么活动、什么设计做的。

**系统架构师、UI 设计师、业务分析师与专家用户评审实现。** 系统架构师评审实现，确保数据来自并写入数据映射所描述的字段。系统架构师评审服务与/或 API 的实现及其他系统接口，核对与技术设计是否一致。

UI 设计师评审用户界面，对照屏幕与报表纲要中的描述测试交互，对照线框图检查布局。

业务分析师通过执行业务流程故事中描述的业务活动来评审实现。业务分析师把每一项在功能上已获支持的活动交给专家用户做最终评审与测试。

如果有质量保证技术员参与，质量保证技术员会对照各项设计对实现做全面测试，并基于业务流程故事中的需求做端到端测试。质量保证技术员还会找出并测试实现中那些不属于业务流程故事、也不明确属于用户界面与系统接口设计的可能用法。

有了质量保证技术员的全面测试，其他角色可以把力气减少到抽查评审与测试，只有专家用户例外——他应当从用户视角评审一切，为交付做验收。

**在 Dev AIDE 中。** 这是 [Review](/qapps/dev/Review)。[Implementation Review](/qapps/dev/Review/Implementation) 一轮一轮地记录：故事的每项活动在功能上是否已获支持、专家用户是否接受，每个标记都带人和时间，活动的状态随之而定。高层测试场景在 [Test Scenario](/qapps/dev/Review/TestScenarios) 上，每个都另存为一份 spec，用来写其中的测试；组件自己的 spec（即低层的那批）列在它们下面（[7. 实现](Implementation.zh.md#质量保证)）。

各角色把建成之物与自己所做工件的比对，由 Dev Assist 的 `hemp-review` skill 起草：它靠追踪从一方找到另一方，列出差异，标记仍由评审者来打。

HEMP 的故事到此讲完。这里描述的活动告诉你要做什么（HEMP 的需求），下面我们就来讲怎么做（HEMP 的设计）。
