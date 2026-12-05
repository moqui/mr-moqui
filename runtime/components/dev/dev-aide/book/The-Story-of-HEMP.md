# 2. The Story of HEMP

The Story of HEMP is a business process story just like the ones you will use to gather and organize requirements. It
describes activities that make up HEMP in terms of the actors and actions. This story will give you an idea of what
business process stories look like and introduce you to the business context that HEMP is designed for.

The bolded sentences are high-level activities made up of the more granular ones that follow. In large business process
stories it is useful to create a summary story with just these high-level activities and links to the detailed stories
that expand on them in separate documents.

**In Dev AIDE.** The menu follows this story. The [Overview](/qapps/dev/Overview), the first page, is the book's artifact
diagram drawn for one component, the site component unless another is picked: the same groups, cards and arrows, each
card in the colour of the role that makes the artifact, with how many of it the component has and one line on how far
the work on it has gone, such as the activities not analysed yet or the outlines with a finished screen. For the site
component the counts follow its summary story's high-level activities into the stories of the components it builds
on, and say how many are upstream. A card opens its screen, or this book's section on the artifact where Dev AIDE has
no screen for it yet; Graphic Design, End User Documentation and the Deployment and Migration Plan are shown dimmed,
as Dev AIDE has nothing for them yet. On a phone and in the terminal the Overview is a list of the same cards, a
heading per group. A component with no `hemp/` directory shows zeros and an invitation to start with a Process Story.
Then comes a menu item for each high-level activity of this story: Requirements, Existing System, User
Interface Design, Technical Design, Implementation and Review. Each opens on a short page that quotes its high-level
activity, says who does it, lists its artifacts and links the chapter of this book that tells how. After them come
Boards, the tools (the Workspace, Repositories, Artifacts, Tasks and Settings) and this book. Each requirement and
design artifact is a file in the component's `hemp/` directory, so it is shared, reviewed and versioned with the code
in git; the data model, the screens and the services are the component's entities and code themselves.

**Business Analyst and Expert User gather and document requirements.** Expert User verbally describes business
activities. Business Analyst documents activities in a business process story, asking questions as needed to clarify or
expand on what Expert User described.

If Expert User describes a high-level idea and not a specific business activity then Business Analyst records it as an
“Idea to Incorporate”. If the idea is one that cannot be incorporated into the story then Business Analyst records it as
a requirement statement.

Once the basic structure of the process story is in place, Business Analyst and Expert User review the ideas to
incorporate and make changes to the story, modifying each relevant activity and adding activities as needed to represent
the idea throughout the business process.

For critical system users Business Analyst optionally works with Expert User and actual users representing specific
actors to write user experience stories. Business Analyst reviews user experience stories to ensure each activity is
included in the business process story.

Expert User or other stakeholders optionally write a business case document describing general business objectives and
their financial impact. Business Analyst and Expert User review business process story against the business case details
to ensure business objectives are achieved by the documented business activities.

Expert User reviews the story and comments on incorrect or unclear wording, additional relevant details, and anything
else that comes to mind while reading the document. Business Analyst revises the business process story until Expert
User is satisfied that everything relevant is represented and Business Analyst is satisfied that the story is
understandable and actionable.

**In Dev AIDE.** This is [Requirements](/qapps/dev/Requirements): a screen for each of its artifacts, the
[Business Case](/qapps/dev/Requirements/BusinessCase), the [Process Story](/qapps/dev/Requirements/Stories) (the tree
of stories, the story editor and the story read as prose or as an outline), the
[Actor Definition](/qapps/dev/Requirements/Actors), the [Requirement Statement](/qapps/dev/Requirements/Statements)
with the ideas to incorporate, and the [Experience Story](/qapps/dev/Requirements/Experience), each over its file under
`hemp/` (`business-case.xml`, `story/`, `actors.xml`, `requirements.xml`, `experience/`). Chapter 3 says how each is
done there. In the Assist drawer, Dev Assist's `hemp-interview` skill takes the Business Analyst's part: it writes what
the Expert User tells as activities, parks the ideas to incorporate and proposes detailed stories, each as a change set
to accept.

**Business Analyst documents overlaps and gaps with an existing system.** If there is an existing system that will be
modified or extended, Business Analyst reviews each activity in the business process story and documents it as
representing an overlap or gap in the existing system.

For each overlap Business Analyst documents how that activity is done in the existing system. For each gap Business
Analyst documents any aspects of the existing system that are partial overlaps, and adds it to the list of gaps for
design and implementation.

**In Dev AIDE.** This is [Existing System](/qapps/dev/ExistingSystem). The existing system is the upstream components,
the ones the site component extends. In its Overlaps and Gaps an overlap description names the screens and services
that already do an activity, and a gap goes on to design and is built as an extension in the site component; each
activity's state follows from them ([chapter 4](Building-on-Existing-Systems.md)). Dev Assist's `hemp-analysis` skill
drafts the descriptions: for each activity it searches the upstream components and proposes an overlap or a gap.

**UI Designer designs screens and reports.** Considering activities from the business process story and on gap
descriptions (if available) UI Designer outlines the contents of screens and reports. UI Designer creates functional
wireframes to accompany the screen and report outlines. UI Designer optionally creates screen flow diagram to show
transitions between screens in each application.

Business Analyst reviews outlines and wireframes to verify the designs against the requirements. Business Analyst asks
questions to UI Designer as needed, and may do the entire review in conversation with UI Designer.

UI Designer and Business Analyst review screen outlines and wireframes with Expert User by role playing. Expert User
follows the business process story describing what they would do as each of the actors to perform each action. UI
Designer plays the role of the system and describes how the system would respond to each user action, including changing
from one wireframe to another as screens change.

UI Designer updates outlines and wireframes based on comments from Business Analyst and Expert User. If comments from
Expert User require business process changes Business Analyst updates relevant stories, and UI Designer updates design
according to updated requirements.

**In Dev AIDE.** This is [User Interface Design](/qapps/dev/UiDesign). Screen outlines are edited in [Screen
Outline](/qapps/dev/UiDesign/Outlines), and the [Screen Flow Diagram](/qapps/dev/UiDesign/Flow) is made from them rather
than drawn. A functional wireframe is a prototype: a draft screen that Create screen makes from its outline and opens in
the screen builder (Implementation › [Screen](/qapps/dev/Implementation/Screens)), where sample data is added to it,
which is what the role playing walks through. Dev Assist's `hemp-outline` skill drafts the outlines from the gap
activities, each element linked to its activities, and leaves the layout sketch to Draw sketch.

**System Architect models data and defines system interfaces.** System Architect reviews each activity in business
process stories and write data statements based on explicit or implied data to be recorded or reviewed by actors.

System Architect reviews screen and report outlines and maps each field to a field in the existing data model. If there
is no adequate field in the existing data model, System Architect records data statements describing the field and its
relationship to other data concepts.

System Architect reviews user interfaces and based on anticipated system architecture (especially for client
applications on mobile or desktop devices) designs services and/or API for processing user input and preparing more
complex data for presentation.

System Architect reviews business process story to identify all system-system interactions (as opposed to user-system
interactions) and identifies an existing system interface for each, or defines a system interface (web service, file
drop, API call, etc). System Architect maps each field in system interfaces to the data model. For fields without an
existing field in the data model, System Architect records data statements describing the field and its relationship to
other data concepts.

System Architect organizes data statements by data concept to group them for easier modeling and to remove redundant
statements. System Architect maps each data statement to the data model and as needed extends data model based on data
statements. System Architect updates user and system interface data mappings for relevant fields.

System Architect defines initial and test data to demonstrate how data is structured and to use for testing.

**In Dev AIDE.** This is [Technical Design](/qapps/dev/TechnicalDesign). Its
[Data Model](/qapps/dev/TechnicalDesign/DataModel) is the entity modeler, where an upstream entity is extended in the
site component, and its [Initial Data](/qapps/dev/TechnicalDesign/InitialData) is the data files with their loads and
checks. Beside them are the screens of the designs: [Data Statement](/qapps/dev/TechnicalDesign/DataStatements),
[Data Mapping](/qapps/dev/TechnicalDesign/DataMapping), [Process Outline](/qapps/dev/TechnicalDesign/ProcessOutlines)
and [System Interface](/qapps/dev/TechnicalDesign/SystemInterfaces). Dev Assist's `hemp-data` skill writes data
statements from the activities and the outlines' fields, and proposes their mapping and the data model's extensions.

**Software Developer implements user and system interface designs.** Software Developer reviews business process story
to understand the context of what needs to be built. Software Developer implements software described in user interface
designs and technical designs.

**In Dev AIDE.** This is [Implementation](/qapps/dev/Implementation): the screen builder
([Screen](/qapps/dev/Implementation/Screens)), the service writer ([Service & API](/qapps/dev/Implementation/Services)),
the ECA rules ([ECA Rule](/qapps/dev/Implementation/Rules)) and what the site component extends of the upstream ones
([Customization](/qapps/dev/Implementation/Customizations)). The [Workspace](/qapps/dev/Workspace) is the full editor
over the same files, with git. Dev Assist's recipes start from a design, and before changing an artifact it asks for
its trace, so it knows the activity and the design the change is for.

**System Architect, UI Designer, Business Analyst, and Expert User review implementation.** System Architect reviews
implementation to ensure that data comes from and goes to the fields described in data mapping. System Architect reviews
service and/or API implementations and other system interfaces for consistency with the technical designs.

UI Designer reviews user interfaces and tests interactions against descriptions in the screen and report outlines, and
layout against the wireframes.

Business Analyst reviews implementation by performing business activities described in the business process story.
Business Analyst hands off each activity that is functionally supported to the Expert User for final review and testing.

If QA Technician is involved, QA Technician performs a comprehensive test of implementation against individual designs
and end-to-end test based on the requirements in the business process story. QA Technician identifies and tests possible
uses of the implementation that are not part of the business process story, and not an explicit part of the user and
system interface designs.

With comprehensive testing done by QA Technician, other roles can reduce their efforts to spot review and testing,
except for the Expert User who should review everything from a user perspective for acceptance of delivery.

**In Dev AIDE.** This is [Review](/qapps/dev/Review). The [Implementation Review](/qapps/dev/Review/Implementation)
records, round by round, whether each activity of a story is functionally supported and whether Expert User accepts it,
each mark with who and when, and the activity's state follows it. The high level test scenarios are on [Test
Scenario](/qapps/dev/Review/TestScenarios), each saved as a spec to write the tests in, with the component's specs, the
low level ones, below them ([7. Implementation](Implementation.md#quality-assurance)).

Each role's comparison of what was built with the artifact it made is drafted by Dev Assist's `hemp-review` skill: it
finds one from the other by the trace and lists the differences, and the marks stay the reviewer's.

This completes the story of HEMP. The activities described here tell you what to do (the requirements of HEMP), now
we’ll go over how to do them (the design of HEMP).
