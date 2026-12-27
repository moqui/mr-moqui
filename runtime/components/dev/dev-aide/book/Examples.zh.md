# 附录：示例

本章给出一些简单的示例，演示 HEMP 所用工件中最重要的一些。在真实的系统和项目里，实际工件会复杂得多、数量也多得多，但它们的总体性质和结构是一样的。

这里的业务流程故事来自 HiveMind PM 开源项目。它与 HEMP 的故事有关，但在工作规划与管理的背景下使用了更通用的参与者和活动。

这些工件集中放在一节里，而不是散落在全书各处，是为了便于在相关工件的上下文中查看和理解它们。

在这一版里，每个示例后面都跟着它在 Dev AIDE 中保存的同一个示例：一套 HEMP 文件，位于示例组件（`runtime/components/dev/example`）的 `hemp/` 目录。展示时省略了每个文件开头的许可证注释。

## 业务流程故事

**Group Manager 审查小组任务。** Group Manager 审查分配给其所管理小组的任务，包括任务名称、任务类型、描述、优先级、预计工作时间、实际工作时间（到目前为止的工作时间）、状态和截止日期等信息。Group Manager 把任务分配给小组中的某个成员，或者把任务委派给另一个小组。

Group Manager 审查分配给其小组所有成员的任务。Group Manager 可以把分配给小组成员中某个 Contributor 的任务，改派给小组中的另一个 Contributor，或者把它委派给另一个小组。

Group Manager 和 Contributor 审查未与里程碑关联的未完成任务，以及接下来两个里程碑所关联的任务，连同所有未完成任务的总预计时间（暂缓，不纳入设计）和小组在每个里程碑工作期内的可用工作时间（暂缓，不纳入设计）。Group Manager 在里程碑之间以及未关联的集合之间移动任务，为下一个里程碑规划工作。（见<u>*按里程碑查看小组任务屏幕*</u>）

分配到一个小组的所有 Group Manager 和 Contributor 审查一张任务计划图，图中显示每个 Contributor 最近做过的任务，并对下一个里程碑的将来任务做出预测（按优先级/依赖关系排序，优先级相同时按预计时间从短到长排序），任务的工作时间由为每个 Contributor 配置的可用日历决定。Group Manager 按需在 Contributor 之间重新分配任务，以平衡下一个里程碑的工作量。

当 Contributor 没有需要关注的任务分给自己，或者想知道还有什么别的工作要做时，Contributor 审查分配给其所在小组的任务。Contributor 接受分配给其所在小组的任务，使该任务成为分配给自己的任务。

**在 Dev AIDE 中。** 示例组件 `runtime/components/dev/example` 把这个故事分成两个故事放在它的 `hemp/` 目录里。概要故事 `story/WorkPlanningAndManagement.xml` 只有一项高层活动，它的 `detail` 点名讲述它的详细故事：

```xml
<process-story title="Work Planning and Management" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
        xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <description>The summary story of the HEMP book's appendix, from the HiveMind PM project: its high-level activity names
        the detailed story that tells it (dev-aide/book/Examples.md#business-process-story).</description>
    <activity id="adh4m" actors="GroupManager" detail="story/GroupManagerReviewsGroupTasks"><action>reviews group tasks</action></activity>
</process-story>
```

详细故事 `story/GroupManagerReviewsGroupTasks.xml` 把故事的每句话放在一个 `activity` 里：它的参与者用 `actors.xml` 里的 id 表示，此外是它的条件（如果有）和动作。一个 `break` 表示一个段落分隔。`documents` 链接写明告诉这个组的用户怎么做的页面。每项活动都有 id，由一个字母加四个随机字符组成，指向它的每条链接都用这个 id（`example:story/GroupManagerReviewsGroupTasks#agxzp`）：

```xml
<process-story title="Group Manager reviews group tasks" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
        xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <description>The business process story of the HEMP book's appendix, a sentence an activity and a paragraph between
        breaks (dev-aide/book/Examples.md#business-process-story). The Group Tasks by Milestone Screen designs the third
        paragraph.</description>
    <link type="documents" file="docs/Group-Tasks.md"/>
    <activity id="amn0l" actors="GroupManager"><action>reviews tasks assigned to a group they manage including information
        such as task name, task type, description, priority, estimated work time, actual work time (work time so far),
        status, and due date</action></activity>
    <activity id="ax09q" actors="GroupManager"><action>assigns tasks to a member of their group, or delegates the task to
        another group</action></activity>
    <break/>
    <activity id="a286g" actors="GroupManager"><action>reviews tasks assigned to all members of their group</action></activity>
    <activity id="avesn" actors="GroupManager"><action>may assign a task assigned to a Contributor in their group to another
        Contributor in their group, or delegate it to another group</action></activity>
    <break/>
    <activity id="a3wcn" actors="GroupManager Contributor"><action>review outstanding tasks not associated with a milestone
        and the tasks associated with the next two milestones along with a total estimated time for all open tasks
        (deferred, omitted from design) and the working time available for the group in each milestone work period
        (deferred, omitted from design)</action></activity>
    <activity id="agxzp" actors="GroupManager"><action>moves tasks between milestones and the unassociated set to plan work
        for the next milestone</action></activity>
    <break/>
    <activity id="afw62" actors="GroupManager Contributor"><action>review a task plan chart that shows for each Contributor
        the recent tasks worked on and projects future tasks for the next milestone (sorted by priority/dependency, then
        by estimated time shortest first for equal priorities), with task working time determined by available calendar
        configured for each Contributor</action></activity>
    <activity id="ag6qc" actors="GroupManager"><action>reassigns tasks to Contributors as needed to balance the work load
        for the coming milestone</action></activity>
    <break/>
    <activity id="ao6g9" actors="Contributor">
        <condition>When Contributor has no tasks assigned to them needing attention or when wondering about other work to be
            done</condition>
        <action>reviews tasks assigned to a group they are a member of</action>
    </activity>
    <activity id="amwzl" actors="Contributor"><action>accepts task assigned to a group they are in, making the task assigned
        to them</action></activity>
</process-story>
```

## 参与者定义

**Contributor**——任何做客户（Client）所请求的工作的人；可以担任任务承接人、请求处理人和小组成员

**Group Manager**——管理一组 Contributor 的人，也可以同时是 Contributor

**在 Dev AIDE 中。** 参与者放在 `hemp/actors.xml`。参与者的 id 是它去掉空格的名字（`GroupManager`），故事的 `actors` 就是这样点名它的：

```xml
<actors xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <description>The actor definitions of the HEMP book's appendix (dev-aide/book/Examples.md#actor-definition).</description>
    <actor name="Contributor">
        <description>anyone who does work requested by a Client; may act as task assignee, request handler, and group member</description>
    </actor>
    <actor name="Group Manager">
        <description>person who manages a group of Contributors, may also be a Contributor</description>
    </actor>
</actors>
```

## 用户体验故事

Group Manager 审查分配给小组的请求和任务，按需记录评论，并把它们分配给小组中的某个 Contributor；如果小组里没有所需的专长或工作时间，则委派给另一个小组。

如果使用里程碑（冲刺等），Group Manager 与组员一起规划接下来的工作，把任务关联到里程碑、在里程碑之间移动任务，或者把暂缓的任务解除关联。Group Manager 审查接下来的排期，并在组员之间重新分配请求和任务，以平衡工作量。

Group Manager 支持组员把问题弄清楚、管理预期、调整排期和需求等等。Group Manager 与其他 Group Manager 协作，在更大的项目范围内协调。

Group Manager 与客户经理（Account Manager）和客户代表（Client Representative）一起审查进来的请求，汇报请求和任务的状态与估算，确定优先级等等。

**在 Dev AIDE 中。** 一个参与者一个体验故事文件，`hemp/experience/GroupManager.xml`。每一段链到它所讲述的活动；最后两段讲的是流程故事里没有对应活动的工作，分析师会就此提问：

```xml
<experience-story actor="GroupManager" title="Group Manager" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
        xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <description>The user experience story of the HEMP book's appendix (dev-aide/book/Examples.md#user-experience-story).
        The last two paragraphs tell of work the story has no activity for.</description>
    <paragraph id="pkzk7">
        <text>Group Manager reviews requests and tasks assigned to the group, records comments as needed, and assigns them
            to a Contributor in the group or if required expertise or working time is not available in the group then
            delegates to another group.</text>
        <link type="experience" ref="story/GroupManagerReviewsGroupTasks#amn0l"/>
        <link type="experience" ref="story/GroupManagerReviewsGroupTasks#ax09q"/>
    </paragraph>
    <paragraph id="pmi6k">
        <text>If milestones (sprints, etc) are used Group Manager works with group members to plan upcoming work by
            associating tasks with milestones, moving tasks between milestones or un-associating deferred tasks. Group
            Manager reviews upcoming schedule and reassigns requests and tasks between group members to balance work
            load.</text>
        <link type="experience" ref="story/GroupManagerReviewsGroupTasks#a3wcn"/>
        <link type="experience" ref="story/GroupManagerReviewsGroupTasks#agxzp"/>
        <link type="experience" ref="story/GroupManagerReviewsGroupTasks#afw62"/>
        <link type="experience" ref="story/GroupManagerReviewsGroupTasks#ag6qc"/>
    </paragraph>
    <paragraph id="ptk0e">
        <text>Group Manager supports group members to get questions answered, manage expectations, adjust schedule and
            requirements, and so on. Group Manager works with other Group Managers to coordinate within the larger
            project.</text>
    </paragraph>
    <paragraph id="p3bwi">
        <text>Group Manager works with Account Manager and Client Representative to review incoming requests, report on
            status and estimates of requests and tasks, establish priorities, and so on.</text>
    </paragraph>
</experience-story>
```

## 数据陈述

这些数据陈述是依据业务流程故事写出的示例。每条陈述后面括号里是它的数据映射。

Group Manager 是系统用户。（*UserAccount*）

Contributor 是系统用户。（*UserAccount*）

Group Manager 管理一个 Contributor Group。（*PartyRelationship* with *relationshipTypeEnumId = Manager*）

Contributor Group 有一个或多个 Group Member。（*PartyRelationship* with *relationshipTypeEnumId = Member*）

Contributor Group 是一个 Organization。（*Party* of type *Organization*）

Group Member 是一名 Contributor。（无需映射）

Group Manager 是一个人。（*Party* of type *Person*）

Contributor 是一个人。（*Party* of type *Person*）

Task 是一项低层工作投入。（*WorkEffort* with *workEffortTypeEnumId = Task*）

Task 可以分配给 Contributor Group。（*WorkEffortParty*）

Task 可以分配给 Contributor。（*WorkEffortParty*）

Task 有 Contributor 与小组的分配历史。（*WorkEffortParty via fromDate and thruDate*）

Task 可以关联到 Milestone。（*WorkEffortAssoc* with *workEffortAssocTypeEnumId = Milestone*）

Project 是一项高层工作投入。（*WorkEffort* with *workEffortTypeEnumId = Project*）

Project 有一个或多个 Milestone。（*WorkEffortAssoc* with *workEffortAssocTypeEnumId = Milestone*）

Milestone 是一项工作投入。（*WorkEffort* with *workEffortTypeEnumId = Milestone*）

Task 有预计工作时间和实际工作时间。（*WorkEffort.estimatedWorkTime, WorkEffort.actualWorkTime*）

Task 有优先级和截止日期。（*WorkEffort.priority*, *WorkEffort.estimatedCompletionDate*）

Task 有状态。（*WorkEffort.statusId*）

Task 有名称和描述。（*WorkEffort.workEffortName*, *WorkEffort.description*）

Task 有类型/用途。（*WorkEffort.purposeEnumId*）

Task 属于一个 Project。（Task WorkEffort.rootWorkEffortId = Project workEffortId）

Task 有一个或多个子任务。（Sub-task WorkEffort.parentWorkEffortId = Task workEffortId）

**在 Dev AIDE 中。** 数据陈述按数据概念存放，`hemp/data-statement/` 下一个概念一个文件：`ContributorGroup.xml`、`Task.xml` 和 `Project.xml`。每条陈述链到它出自的活动。一旦有了数据模型，陈述还会点名在模型里为它做出的东西（一条 `implements` 链接）；这里点的是 Mantle 的实体，它们不是为哪条陈述做的，所以按书中写法把映射留在正文里。Project 与 Milestone 的陈述：

```xml
<data-concept title="Project" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
        xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <description>The data statements of the HEMP book's appendix about projects and their milestones
        (dev-aide/book/Examples.md#data-statement), each with its data mapping in parenthesis as the book writes it. The
        entities are Mantle's; nothing was made for these statements, so they have no implements links.</description>
    <statement id="dj43d">
        <text>Project is a high-level work effort. (WorkEffort with workEffortTypeEnumId = Project)</text>
        <link type="designs" ref="story/GroupManagerReviewsGroupTasks#a3wcn" pin="211aae95"/>
    </statement>
    <statement id="dsjkv">
        <text>Project has one or more Milestones. (WorkEffortAssoc with workEffortAssocTypeEnumId = Milestone)</text>
        <link type="designs" ref="story/GroupManagerReviewsGroupTasks#a3wcn" pin="211aae95"/>
    </statement>
    <statement id="dltqi">
        <text>Milestone is a work effort. (WorkEffort with workEffortTypeEnumId = Milestone)</text>
        <link type="designs" ref="story/GroupManagerReviewsGroupTasks#a3wcn" pin="211aae95"/>
    </statement>
</data-concept>
```

## 数据模型

下面是一份供示例用的物理数据模型简要提纲。实际的表示会更全面，形式取决于你所用的开发工具（SQL DDL、XML 实体定义、XSD 等等）。

这里的数据模型摘自 Mantle Business Artifacts 项目中的通用数据模型（Universal Data Model，UDM）。它只包含与本示例相关的实体和字段。

- UserAccount
  - userAccountId (pk)
  - username
  - password
  - partyId (fk)
- Party
  - partyId (pk)
  - partyTypeEnumId (fk)
    - Person
    - Organization
- Person
  - partyId (pk)
  - firstName
  - lastName
- Organization
  - partyId (pk)
  - organizationName
- PartyRelationship
  - partyId (pk, fk)
  - toPartyId (pk, fk)
  - relationshipTypeEnumId (pk, fk)
    - Manager
    - Member
- WorkEffort
  - workEffortId (pk)
  - workEffortTypeEnumId (fk)
    - Project
    - Milestone
    - Task
  - purposeEnumId
    - For Task type
      - New Feature
      - Improvement
      - Bug
  - parentWorkEffortId (fk)
  - rootWorkEffortId (fk)
  - workEffortName
  - description
  - estimatedWorkTime
  - actualWorkTime
  - statusId
    - In Planning
    - Approved
    - In Progress
    - Complete
    - Closed
    - On Hold
    - Cancelled
  - priority
  - estimatedStartDate
  - estimatedCompletionDate
- WorkEffortParty
  - workEffortId (pk, fk)
  - partyId (pk, fk)
  - fromDate (pk)
  - thruDate
- WorkEffortAssoc
  - workEffortId (pk, fk)
  - toWorkEffortId (pk, fk)
  - workEffortAssocTypeEnumId (pk, fk)
    - Milestone
  - fromDate (pk)
  - thruDate

**在 Dev AIDE 中。** 数据模型不是 HEMP 文件：它就是实体本身，这里指 Mantle 的那些（`mantle.party.Party`、`mantle.work.effort.WorkEffort` 以及上面其余实体）和框架的 `moqui.security.UserAccount`，显示在 Technical Design › [Data Model](/qapps/dev/TechnicalDesign/DataModel) 上。

## 屏幕纲要

**按里程碑查看小组任务屏幕**

- 顶部区域
  - 里程碑与小组表单
    - 项目下拉框
      - 包含与当前用户关联的所有项目
      - 按项目开始日期排序
      - 默认为列表中的第一个项目
    - 里程碑下拉框
      - 根据所选项目显示该项目中的所有里程碑
      - 默认为下一个里程碑（将来最早开始的里程碑）
    - 小组下拉框
      - 包含与所选项目关联的所有小组
    - “Select”按钮
- 主区域
  - 初始隐藏，在里程碑与小组表单提交后显示
  - 分为三栏
    - 左栏
      - “Unassociated”标题
      - 列出当前项目中未关联任何里程碑的所有任务，按优先级升序排列（数字最小优先级最高）
    - 中栏
      - “Selected Milestone - ${selected milestone name}”标题
      - 里程碑的开始与结束日期
      - 列出当前里程碑中的所有任务，按优先级升序排列
    - 右栏
      - “Next Milestone - ${next milestone name}”标题
      - 里程碑的开始与结束日期
      - 列出当前里程碑之后那个里程碑（所选里程碑开始日期之后的第一个开始日期）中的所有任务，按优先级升序排列
  - 每栏中的每个任务
    - 任务 ID（链接到任务详情页）
    - 任务名称
    - 任务类型
    - 优先级
    - 截止日期
    - 预计工作时间
    - 实际工作时间（基于工时记录）
    - 状态
    - 分配给下拉框
      - 包含分配给该项目的所有 Contributor Group，以及分配给所选小组的 Contributor
      - 默认为当前分配的 Contributor 或 Contributor Group
      - 选项改变时在后台自动提交
    - 移动按钮
      - “Disassociate”、“${selected milestone name}”和“${next milestone name}”
      - 只显示与另外两栏对应的两个按钮（即不显示当前栏的按钮）
      - 点击时把任务关联到对应的栏并更新屏幕（如果点的是 Disassociate 按钮，则让关联失效，把任务放回左栏）

**在 Dev AIDE 中。** 纲要就是 `hemp/outline/GroupTasksByMilestone.xml`：它的各节，以及每节里的元素，带着每个元素显示什么、交互和响应。每个元素链到它所依据的活动（`designs`），元素里的每个字段则承载下面屏幕数据映射里的那一行。顶部区域：

```xml
<section id="s96zc" title="Top Section">
    <element id="e14wi" kind="form" label="Milestone and Group Form">
        <link type="designs" ref="story/GroupManagerReviewsGroupTasks#a3wcn" pin="211aae95"/>
        <field id="f7m3k" label="Project drop-down">
            <description>includes all projects associated with current user; order by project start date; defaults to
                first project in the list. Options: join of WorkEffort and WorkEffortParty on workEffortId where
                WorkEffort.workEffortTypeEnumId = Project AND WorkEffortParty.partyId is UserAccount.partyId of logged
                in user; show WorkEffort.workEffortName</description>
            <link type="maps" artifact="field:mantle.work.effort.WorkEffort.workEffortName"/>
        </field>
        <field id="ffn53" label="Milestone drop-down">
            <description>based on project selected shows all milestones in the project; defaults to the next milestone
                (earliest milestone start date in the future). Options: WorkEffort where rootWorkEffortId = project
                workEffortId AND workEffortTypeEnumId = Milestone</description>
        </field>
        <field id="fy0zc" label="Group drop-down">
            <description>includes all groups associated with the selected project. Options: join of WorkEffortParty and
                Organization on partyId where WEP.workEffortId = project workEffortId (inner join so will only get
                Organizations back); show Organization.organizationName</description>
            <link type="maps" artifact="field:mantle.party.Organization.organizationName"/>
        </field>
    </element>
    <element id="e73by" kind="button" label="Select">
        <interaction>submits the Milestone and Group Form</interaction>
        <response>the Main Section displays</response>
        <link type="designs" ref="story/GroupManagerReviewsGroupTasks#a3wcn" pin="211aae95"/>
    </element>
</section>
```

一旦由纲要做出了屏幕，纲要就点名它：先是作为它的原型（功能线框图），然后作为它最终成为的屏幕；屏幕则带上一个点名纲要的标签（`<!-- hemp: example:outline/GroupTasksByMilestone -->`）。示例组件里有这个原型，`screen/Gallery/GroupTasksByMilestone.xml`：纲要用 `<link type="prototype" artifact="screen:component://example/screen/Gallery/GroupTasksByMilestone.xml"/>` 点名它，它的任务列表由每个任务各字段所在的那个元素点名（一条可选的 `implements` 链接），带自己的标签，而 `moqui refs component://example/screen/Gallery/GroupTasksByMilestone.xml --hemp` 把它追踪到它的活动。

## 线框图

**按里程碑查看小组任务屏幕**

![Group Tasks by Milestone Screen](figures/GroupMilestoneWireframe1.svg)

**在 Dev AIDE 中。** 用别的工具画的线框图，作为图片保存在它的纲要旁边、以它命名：`hemp/outline/GroupTasksByMilestone.svg` 就是这一张。同一张图同时也是一块画板，即纲要的布局草图 `hemp/outline/GroupTasksByMilestone.excalidraw`，每个形状链到它所呈现的纲要元素，在 [Boards](/qapps/dev/Boards/List) 里打开就可以修改。

## 屏幕数据映射

**按里程碑查看小组任务屏幕**

| 里程碑与小组表单 |  |
| --- | --- |
| 项目下拉框的选项 | WorkEffort 与 WorkEffortParty 按 workEffortId 连接，条件为 WorkEffort.workEffortTypeEnumId = Project，且 WorkEffortParty.partyId 为登录用户的 UserAccount.partyId<br><br>显示 WorkEffort.workEffortName |
| 里程碑下拉框的选项 | WorkEffort，条件为 rootWorkEffortId = 项目的 workEffortId，且 workEffortTypeEnumId = Milestone |
| 小组下拉框的选项 | WorkEffortParty 与 Organization 按 partyId 连接，条件为 WEP.workEffortId = 项目的 workEffortId（内连接，所以只会取回 Organization）<br><br>显示 Organization.organizationName |
| **主栏** |  |
| 左栏的任务 | WorkEffort，条件为 rootWorkEffortId = 项目的 workEffortId，且不存在 workEffortAssocTypeEnumId = Milestone 且 fromDate/thruDate 有效的 WorkEffortAssoc 记录 |
| 中栏与右栏的任务 | 中栏按所选里程碑的 workEffortId，右栏按 estimatedStartDate 在后的下一个里程碑的 workEffortId：<br><br>WorkEffortAssoc 与 WorkEffort 按 WEA.toWorkEffortId = WE.workEffortId 连接，条件为 WEA.workEffort = 里程碑的 workEffortId，且 WEA.workEffortAssocTypeEnumId = Milestone<br><br>WE 就是任务的 WorkEffort |
| 中栏与右栏的里程碑名称 | 里程碑 workEffortId 对应的 WorkEffort.workEffortName |
| 中栏与右栏的开始与结束日期 | 里程碑 workEffortId 对应的 WorkEffort.estimatedStartDate 和 WorkEffort.estimatedCompletionDate |
| **任务详情** | 用任务的 workEffortId 查找 WorkEffort 记录 |
| 任务 ID | WorkEffort.workEffortId |
| 任务名称 | WorkEffort.workEffortName |
| 任务类型 | Enumeration.description，条件为 enumId = WorkEffort.purposeEnumId |
| 优先级 | WorkEffort.priority |
| 截止日期 | WorkEffort.estimatedCompletionDate |
| 预计工作时间 | WorkEffort.estimatedWorkTime |
| 实际工作时间 | WorkEffort.actualWorkTime |
| 状态 | StatusItem.description，条件为 statusId = WorkEffort.statusId |
| 分配给下拉框的选项 | <u>Groups</u>：WorkEffortParty 与 Organization 按 partyId 连接，条件为 WEP.workEffortId = 项目的 workEffortId（内连接，所以只会取回 Organization）<br><br>显示 ORG.organizationName，键为 ORG.partyId<br><br><u>Contributors</u>：PartyRelationship 与 Person 按 PR.toPartyId = PER.partyId 连接，条件为 PR.partyId = 所选小组的 partyId，且 PR.relationshipTypeEnumId = Member<br><br>显示 PER.firstName 和 PER.lastName，键为 PER.partyId |
| 分配给下拉框的当前值 | WorkEffortParty，条件为 workEffortId = 任务的 workEffortId，并按 fromDate/thruDate 过滤，用 partyId 作为选中项的键 |

**在 Dev AIDE 中。** 映射的每一行是纲要元素的字段，映射就是它的描述；它显示的每个实体字段对应一条 `maps` 链接，按字段的工件 id 点名它，于是该字段的引用里会列出显示它的纲要。只作为查询条件的一行（左栏的任务）没有字段可点名。分配给下拉框：

```xml
<element id="erw02" kind="field" label="Assigned to drop-down">
    <shows>include all Contributor Groups assigned to project and Contributors assigned to the selected Group;
        default to the currently assigned Contributor or Contributor Group</shows>
    <interaction>change of selection</interaction>
    <response>submit automatically in background</response>
    <link type="designs" ref="story/GroupManagerReviewsGroupTasks#ax09q" pin="8687fca3"/>
    <link type="designs" ref="story/GroupManagerReviewsGroupTasks#avesn" pin="e97df25e"/>
    <link type="designs" ref="story/GroupManagerReviewsGroupTasks#ag6qc" pin="bae18fd1"/>
    <field id="ftt5o" label="Assigned to drop-down options">
        <description>Groups: join of WorkEffortParty and Organization on partyId where WEP.workEffortId = project
            workEffortId (inner join so will only get Organizations back); show ORG.organizationName, key on
            ORG.partyId. Contributors: join of PartyRelationship and Person on PR.toPartyId = PER.partyId where
            PR.partyId = selected group partyId AND PR.relationshipTypeEnumId = Member; show PER.firstName and
            PER.lastName, key on PER.partyId</description>
        <link type="maps" artifact="field:mantle.party.Organization.organizationName"/>
        <link type="maps" artifact="field:mantle.party.Person.firstName"/>
        <link type="maps" artifact="field:mantle.party.Person.lastName"/>
    </field>
    <field id="fn9w2" label="Assigned to drop-down current">
        <description>WorkEffortParty where workEffortId is task workEffortId AND filter by fromDate/thruDate, use
            partyId for selected key</description>
        <link type="maps" artifact="field:mantle.work.effort.WorkEffortParty.partyId"/>
    </field>
</element>
```
