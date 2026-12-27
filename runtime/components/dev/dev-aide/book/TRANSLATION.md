# Translating the HEMP book

The English chapters are the book. Each chapter's Chinese text sits beside it, `<chapter>.zh.md`, and the Book screen
([/qapps/dev/Book](/qapps/dev/Book)) shows one language or both: English paragraph, then its Chinese, with `lang=en`,
`lang=zh` or `lang=both` (with none, both for a user whose locale is Chinese, else English). The English files are never edited for the translation, so the dev agent's skills,
which read them with `source`, read English only.

Below are the conventions the translation follows and its glossary. Change both files of a chapter together, add a new
term to the glossary with the sentence that needed it, and run `./moq test dev-aide --spec Book`, which checks that the
two files of a chapter have the same blocks, the same code, and links that open.

## 译法约定

- **一行一段，不折行**：中文段落写在一行里。Markdown 把换行渲染成空格，CJK 折行会在字与字之间留出空隙。
- **块序列与英文一一对应**：标题、段落、列表、表格、引用块、代码块、图片，类型与顺序都与英文相同，因为对照页按块把两种语言交替排列。列表的条目数可以不同（中文可能多一句），但整块仍是一块。
- **代码块原样复制**：XML、screen、service 的示例不译、不缩进、不改注释，与英文块逐字相同。
- **图片行原样复制**：`figures/` 的相对路径不变。
- **标题译成中文**：`## Business case` → `## 业务案例`。中文标题自己带锚点（`md-业务案例`），所以中文文件里的链接用中文锚点。
- **链接**：跨章写 `章节名.zh.md#中文锚点`，同文件写 `#中文锚点`，图片与 `/qapps/dev/...` 不变。链接文字译成中文。
- **标点**：中文用全角标点；中文与英文、数字之间不手工加空格；代码标识符、路径、命令用反引号。
- **术语**：按下面的表；每章首次出现时括注英文一次（`工件（artifact）`），同章后文只用中文。
- **语气**：作者是第一人称顾问，夹着玩笑和自嘲（Bill Cosby 的段子、拣货单条码的例子、"analysis paralysis"），译文保留这个语气，不改成说明书的腔调。
- **例句**：引号里的故事句译成中文，参与者名（Customer、CSR、Packer）保留英文，语态照原样——被动句仍写成“被”字句，
  读者一眼就能看出那句话的问题；对照页上英文原文就在上方。

## 术语表

| English | 中文 | 说明 |
| --- | --- | --- |
| artifact | 工件 | 书中泛指分析、设计、实现的产出物；产品名 Mantle Business Artifacts 不译 |
| requirement / design | 需求 / 设计 | 全书的核心对立：需求讲做什么，设计讲怎么做 |
| business requirement | 业务需求 | 与系统无关的需求 |
| business process story | 业务流程故事 | 本书的中心工件 |
| business activity | 业务活动 | 一句话一个活动：参与者 + 动作 |
| actor | 参与者 | 与 role（角色）区分；actor 是做事的那个角色 |
| role | 角色 | HEMP 的参与者与系统里的角色 |
| actor definition | 参与者定义 | |
| experience story / user experience story | 体验故事 / 用户体验故事 | |
| requirement statement | 需求陈述 | 装不进流程故事的需求 |
| idea to incorporate | 待纳入想法 | 尚未进故事的想法 |
| business case | 业务案例 | 记录"为什么"的地方 |
| overlap description / gap description | 重叠描述 / 差距描述 | 与既有系统的关系 |
| screen outline | 屏幕纲要 | 界面的骨架：区域、元素、字段 |
| wireframe / functional wireframe | 线框图 / 功能线框图 | |
| prototype | 原型 | 可走通的界面 |
| archetype | 页面原型 | 风格指南里的列表页、详情页、任务页模板 |
| screen flow / menu structure | 屏幕流 / 菜单结构 | |
| screen flow diagram | 屏幕流图 | 节点是屏幕，线是转场 |
| transition | 转场 | 由链接、按钮、表单提交触发的一次屏幕跳转 |
| decision node | 判定节点 | 屏幕流图里按逻辑分叉 |
| lane | 泳道 | 画板上的流程为每个参与者分一道 |
| graphic design | 图形设计 | 配色、字体、版式；书中的 visual design 也指它 |
| style guide | 风格指南 | 颜色、字体、标志等的规定 |
| style rule | 风格规则 | 图形设计里的一条规定及其理由 |
| mockup | 效果图 | 风格指南落到界面上的样张 |
| design review | 设计评审 | |
| data statement | 数据陈述 | 用业务语言说数据 |
| data model | 数据模型 | |
| data mapping | 数据映射 | 字段落到实体的属性上 |
| initial data / test data | 初始数据 / 测试数据 | |
| process outline | 流程纲要 | 自动化流程的骨架 |
| system interface | 系统接口 | |
| implementation / implementation review | 实现 / 实现评审 | |
| quality assurance | 质量保证 | |
| test scenario | 测试场景 | 高层（high level）与低层（task）两级 |
| feature (of a spec) | 特性 | 测试文件里的一项测试 |
| business implementation | 业务实施 | 上线、培训、迁移 |
| packaged software | 套装软件 | 对外销售的产品形态 |
| ongoing development | 持续开发 | |
| deployment and migration plan | 部署与迁移计划 | |
| environment / migration item / cut-over step | 环境 / 迁移项 / 切换步骤 | 部署与迁移计划的三个部分 |
| end user documentation | 最终用户文档 | |
| reword | 改写 | 界面标签 Changed since 与 Still fits 不译 |
| trace / tag | 追踪 / 标签 | Dev AIDE 的 `hemp:` 标签把代码连回设计 |
| board / layout sketch | 画板 / 布局草图 | |
| note (on a board) | 便签 | Make activity 把它做成活动 |
| workspace / component / upstream | 工作区 / 组件 / 上游 | 上游即站点组件所基于的组件 |
| worktree / commit / branch | 工作树 / 提交 / 分支 | |
| stakeholder | 利益相关者 | |
| agile | 敏捷 | |
| analysis paralysis | 分析瘫痪 | |
| use case | 用例 | |
| passive voice / active voice | 被动句 / 主动句 | 业务流程故事里不许出现被动句 |
| picklist | 拣货单 | 仓库拣货的单据 |
| high-level activity | 高层活动 | 流程故事里加粗的那句 |
| supporting document | 支撑文档 | 故事里放不下的细节 |
| role playing | 角色扮演 | 评审时用户照着原型走一遍 |

## 不译的词

- 产品与人名：HEMP、Dev AIDE、Moqui、OFBiz、Mantle、HiveMind PM、Apache、Bill Cosby、David E. Jones。
- 技术与工具：git、GitHub、Markdown、XML、ERP、CRM、MRP、ISBN、CC0。
- Dev AIDE 的界面标签：Overview、Requirements、Business Case、Process Story、Actor Definition、Requirement Statement、Experience Story、Existing System、Overlaps and Gaps、User Interface Design、Screen Outline、Screen Flow Diagram、Graphic Design、Technical Design、Data Statement、Data Model、Data Mapping、Initial Data、Process Outline、System Interface、Implementation、End User Documentation、Deployment and Migration Plan、Review、Implementation Review、Test Scenario、Boards、Workspace、Repositories、Artifacts、Tasks、Settings、Book。正文里首次出现写成"业务案例（Business Case）"这样，之后只用中文；表格的"Dev AIDE 屏幕"一列直接保留英文标签，因为那就是菜单上的名字。

## 改稿流程

1. 改一章的英文，就同改它的 `.zh.md`，块序列保持一一对应；只改一边会让对照页错位，`Book` spec 的同构检查也会失败。
2. 新出现的术语先进上面的表，再在译文里用。
3. 跑 `./moq test dev-aide --spec Book`：它校验两份文件的块序列与代码块、中文文件里的每个相对链接、以及对照视图的一次渲染。
