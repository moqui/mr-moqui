# Appendix: Examples

This chapter presents some simple examples to demonstrate the most important of the artifacts used in HEMP. For real
systems and projects the actual artifacts will be much more complex and there will be a lot more of them, but their
general nature and structure will be the same.

The business process story here is from the HiveMind PM open source project. It is related to the story of HEMP, but
uses more generic actors and activities for the context of work planning and management.

The artifacts are presented here in a single section instead of spread throughout the book to make them easier to see
and understand in the context of related artifacts.

## Business process story

**Group Manager reviews group tasks.** Group Manager reviews tasks assigned to a group they manage including information
such as task name, task type, description, priority, estimated work time, actual work time (work time so far), status,
and due date. Group Manager assigns tasks to a member of their group, or delegates the task to another group.

Group Manager reviews tasks assigned to all members of their group. Group Manager may assign a task assigned to a
Contributor in their group to another Contributor in their group, or delegate it to another group.

Group Manager and Contributors review outstanding tasks not associated with a milestone and the tasks associated with
the next two milestones along with a total estimated time for all open tasks (deferred, omitted from design) and the
working time available for the group in each milestone work period (deferred, omitted from design). Group Manager moves
tasks between milestones and the unassociated set to plan work for the next milestone. (see the <u>*Group Tasks by
Milestone Screen*</u>)

Group Manager and all Contributors assigned to a group review a task plan chart that shows for each Contributor the
recent tasks worked on and projects future tasks for the next milestone (sorted by priority/dependency, then by
estimated time shortest first for equal priorities), with task working time determined by available calendar configured
for each Contributor. Group Manager reassigns tasks to Contributors as needed to balance the work load for the coming
milestone.

When Contributor has no tasks assigned to them needing attention or when wondering about other work to be done,
Contributor reviews tasks assigned to a group they are a member of. Contributor accepts task assigned to a group they
are in, making the task assigned to them.

## Actor definition

**Contributor** - anyone who does work requested by a Client; may act as task assignee, request handler, and group
member

**Group Manager** - person who manages a group of Contributors, may also be a Contributor

## User experience story

Group Manager reviews requests and tasks assigned to the group, records comments as needed, and assigns them to a
Contributor in the group or if required expertise or working time is not available in the group then delegates to
another group.

If milestones (sprints, etc) are used Group Manager works with group members to plan upcoming work by associating tasks
with milestones, moving tasks between milestones or un-associating deferred tasks. Group Manager reviews upcoming
schedule and reassigns requests and tasks between group members to balance work load.

Group Manager supports group members to get questions answered, manage expectations, adjust schedule and requirements,
and so on. Group Manager works with other Group Managers to coordinate within the larger project.

Group Manager works with Account Manager and Client Representative to review incoming requests, report on status and
estimates of requests and tasks, establish priorities, and so on.

## Data statement

These data statements are examples based on the business process story. The data mappings are in parenthesis following
each statement.

Group Manager is a system user. (*UserAccount*)

Contributor is a system user. (*UserAccount*)

Group Manager manages a Contributor Group. (*PartyRelationship* with *relationshipTypeEnumId = Manager*)

Contributor Group has one or more Group Members. (*PartyRelationship* with *relationshipTypeEnumId = Member*)

Contributor Group is an Organization. (*Party* of type *Organization*)

Group Member is a Contributor. (No mapping needed)

Group Manager is a Person. (*Party* of type *Person*)

Contributor is a Person. (*Party* of type *Person*)

Task is a low-level work effort. (*WorkEffort* with *workEffortTypeEnumId = Task*)

Task can be assigned to Contributor Group. (*WorkEffortParty*)

Task can be assigned to Contributor. (*WorkEffortParty*)

Task has Contributor and Group assignment history. (*WorkEffortParty via fromDate and thruDate*)

Task can be associated with Milestone. (*WorkEffortAssoc* with *workEffortAssocTypeEnumId = Milestone*)

Project is a high-level work effort. (*WorkEffort* with *workEffortTypeEnumId = Project*)

Project has one or more Milestones. (*WorkEffortAssoc* with *workEffortAssocTypeEnumId = Milestone*)

Milestone is a work effort. (*WorkEffort* with *workEffortTypeEnumId = Milestone*)

Task has an estimated work time and actual work time. (*WorkEffort.estimatedWorkTime, WorkEffort.actualWorkTime*)

Task has a priority and due date. (*WorkEffort.priority*, *WorkEffort.estimatedCompletionDate*)

Task has a status. (*WorkEffort.statusId*)

Task has a name and description. (*WorkEffort.workEffortName*, *WorkEffort.description*)

Task has a type/purpose. (*WorkEffort.purposeEnumId*)

Task is part of a Project. (Task WorkEffort.rootWorkEffortId = Project workEffortId)

Task has one or more sub-tasks. (Sub-task WorkEffort.parentWorkEffortId = Task workEffortId)

## Data model

This is a brief outline of a physical data model for example purposes. The actual representation would be more
comprehensive and in whatever form is used for the development tools you are using (SQL DDL, XML entity definition, XSD,
etc).

The data model here is an excerpt from the Universal Data Model (UDM) in the Mantle Business Artifacts project. It
includes only the entities and fields relevant to this example.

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

## Screen outline

**Group Tasks by Milestone Screen**

- Top Section
  - Milestone and Group Form
    - Project drop-down
      - includes all projects associated with current user
      - order by project start date
      - defaults to first project in the list
    - Milestone drop-down
      - based on project selected shows all milestones in the project
      - defaults to the next milestone (earliest milestone start date in the future)
    - Group drop-down
      - includes all groups associated with the selected project
    - “Select” button
- Main Section
  - initially hidden, displays after Milestone and Group Form is submitted
  - Split into three columns
    - Left
      - “Unassociated” heading
      - List all tasks in current project not associated with any milestone, sorted by priority ascending (lowest number
        highest priority)
    - Middle
      - “Selected Milestone - ${selected milestone name}” heading
      - Milestone start and end dates
      - list all tasks in the current milestone, sorted by priority ascending
    - Right
      - “Next Milestone - ${next milestone name}” heading
      - Milestone start and end dates
      - list all tasks in the milestone after the current milestone (first start date after the start date of the
        selected milestone), sorted by priority ascending
  - For each task in each column
    - Task ID (with link to Task Detail page)
    - Task Name
    - Task Type
    - Priority
    - Due Date
    - Estimated Work Time
    - Actual Work Time (based on time entries)
    - Status
    - Assigned to drop-down
      - include all Contributor Groups assigned to project and Contributors assigned to the selected Group
      - default to the currently assigned Contributor or Contributor Group
      - submit automatically in background on change of selection
    - Move buttons
      - “Disassociate”, “${selected milestone name}”, and “${next milestone name}”
      - show the two buttons associated with the other two columns (ie don’t show button for current column)
      - when clicked associate the task with the corresponding column and update the screen (including expiring the
        association to put it in the left column if Disassociate button is clicked)

## Wireframe

**Group Tasks by Milestone Screen**

![Group Tasks by Milestone Screen](figures/GroupMilestoneWireframe1.svg)

## Screen data mapping

**Group Tasks by Milestone Screen**

| Milestone and Group Form |  |
| --- | --- |
| Project drop-down options | join of WorkEffort and WorkEffortParty on workEffortId where WorkEffort. workEffortTypeEnumId = Project AND WorkEffortParty.partyId is UserAccount.partyId of logged in user<br><br>show WorkEffort. workEffortName |
| Milestone drop-down options | WorkEffort where rootWorkEffortId = project workEffortId AND workEffortTypeEnumId = Milestone |
| Group drop-down options | join of WorkEffortParty and Organization on partyId where WEP. workEffortId = project workEffortId (inner join so will only get Organizations back)<br><br>show Organization. organizationName |
| **Main Columns** |  |
| Left columns tasks | WorkEffort where rootWorkEffortId = project workEffortId AND no WorkEffortAssoc records exist with workEffortAssocTypeEnumId = Milestone AND active fromDate/thruDate |
| Middle and right column tasks | based on workEffortId of selected milestone for middle column, and of the next milestone by estimatedStartDate for the right column:<br><br>join of WorkEffortAssoc and WorkEffort on WEA.toWorkEffortId = WE.workEffortId where WEA.workEffort = milestone workEffortId AND WEA. workEffortAssocTypeEnumId = Milestone<br><br>WE is the task WorkEffort |
| Middle and right column milestone names | WorkEffort.workEffortName for milestone workEffortId |
| Middle and right column start and end dates | WorkEffort.estimatedStartDate and WorkEffort. estimatedCompletionDate for milestone workEffortId |
| **Task Detail** | Look up WorkEffort record using task workEffortId |
| Task ID | WorkEffort.workEffortId |
| Task Name | WorkEffort.workEffortName |
| Task Type | Enumeration.description where enumId = WorkEffort.purposeEnumId |
| Priority | WorkEffort.priority |
| Due Date | WorkEffort. estimatedCompletionDate |
| Estimated Work Time | WorkEffort.estimatedWorkTime |
| Actual Work Time | WorkEffort.actualWorkTime |
| Status | StatusItem.description where statusId = WorkEffort.statusId |
| Assigned to drop-down options | <u>Groups</u>: join of WorkEffortParty and Organization on partyId where WEP.workEffortId = project workEffortId (inner join so will only get Organizations back)<br><br>show ORG.organizationName, key on ORG.partyId<br><br><u>Contributors</u>: join of PartyRelationship and Person on PR.toPartyId = PER.partyId where PR.partyId = selected group partyId AND PR. relationshipTypeEnumId = Member<br><br>show PER.firstName and PER.lastName, key on PER.partyId |
| Assigned to drop-down current | WorkEffortParty where workEffortId is task workEffortId AND filter by fromDate/thruDate, use partyId for selected key |
