# 7. Implementation

## Software development

The main artifacts developers use in implementation are designs, but it is helpful for developers to understand the
business context for those designs and the business process story is the best for that. The short amount of time it
takes to read through process stories provides developers with information about what the organization does to operate
and saves immeasurable time in questions and misunderstanding throughout the development and QA processes.

One generally unacknowledged aspect of design and implementation is that all details must be decided on eventually. If
they are not decided and detailed before a developer begins work it is implied that the developer should fill in the
gaps in the implementation and wait for comments on the decisions. A goal of HEMP is to do sufficient requirements
gathering and design to minimize this.

When building to detailed designs developers should not be free to make changes independently. The first review of the
software will be done against the system design, and later on against the business requirements.

If a developer finds an issue with the design or requirements they should discuss it with the whoever worked on that
artifact, such as the UI designer, system architect, or business analyst, and let the changes trickle through the
process. When the design is changed then the developer can make corresponding changes to the implementation.

Implementation is where all the magic comes together. Depending on the tools used developers with different skill sets
will be involved to produce quality software. If the requirements are correct and comprehensive, and the design is good
and accurately based on the requirements, then an implementation based on the design will satisfy the needs of the
organization to manage and automate its activities.

**In Dev AIDE.** Dev Assist's recipes, such as adding a field and showing it, can start from a design, a data
statement and an outline element, and before changing an artifact the agent asks for its trace, so the change is made
for the activity and the design it serves; what it builds from a design gets the design's link and its tag in one change
set, and a field's data mapping gets its `maps` link, which has no tag.

## Quality assurance

Whichever tools and methods you use for testing, the basis of the tests is the same requirement and design artifacts
that guide development.

High level and end-to-end test scripts, whether for manual or automated tests, are primarily based on business process
stories. Details will come from design artifacts but the overall flow incorporates multiple actors and their actions and
a process story is the best source for the flow.

Lower level tests such as unit and more granular integration tests are based on smaller parts of the system detailed in
user interface designs, automated process outlines, system interface designs, and their corresponding data mappings.

Writing tests in advance is a good way to clarify and formalize specifications, but isn’t as valuable when good
requirements and designs are in place because the tests themselves would simply be based on them. For test-first
development (writing tests before functional code), be they low-level or high-level tests, the ideas above apply.

**In Dev AIDE.** Review is the menu item of this work ([Review](/qapps/dev/Review)): its page quotes the sixth
high-level activity of chapter 2, and its two screens hold the record of the review and the tests: [Implementation
Review](/qapps/dev/Review/Implementation) and [Test Scenario](/qapps/dev/Review/TestScenarios), where the high level
test scenarios are, with the component's specs below them. Each is a file of the component's `hemp/` set, in git with
the code it reviews and tests. Dev Assist's `hemp-review` skill drafts each role's comparison of what was built with the
artifact it came from, found by the trace, and lists the scenario steps whose feature is not written yet; the marks stay
the reviewer's.

### Implementation review

Each role reviews the implementation against the artifacts it made (chapter 2): System Architect against the data
mapping and the technical designs, UI Designer against the outlines and wireframes, and Business Analyst by performing
the activities of the business process story. Business Analyst hands off each activity that is functionally supported
to Expert User, who reviews everything from a user perspective and accepts the delivery. The record of that last part,
activity by activity, is the implementation review.

**In Dev AIDE.** A story's review is the file `hemp/review/<Story>.xml`, named for the story, on [Implementation
Review](/qapps/dev/Review/Implementation). The review is done in rounds: **Start a round** adds a round with when it
started, who started it and the commit it reviews (the latest commit of the story's repository), and an item for each
activity of the story and of its detailed stories, each item linking its activity (`reviews`). Business Analyst marks
each item **functionally supported**, **not supported** or **not applicable**, with a note; Expert User then accepts an
activity marked supported or not applicable, or does not. Each mark records who made it and when. Not applicable is for
an activity whose condition was not met in the review, a mark taken from Coarchy's checklist ("Condition not met").
There are no roles in Dev AIDE: anyone who may change the component marks, and the file says who did. When the
implementation changes after a review, the next round is added to the same file, and its items are the ones marked; the
earlier rounds stay below it, so the file and its git history are the whole record. An item whose activity was reworded
after the round started says **Changed since**: read the two sentences, and confirm with **Still fits** or review the
activity again.

The review is what finishes an activity's state: on the story's rows, in Existing System and on the Overview, an
activity reads its newest review item first, so it is "accepted", "functionally supported", "not applicable" or "not
supported" once marked, and an activity not supported goes back to the earliest artifact the change affects. A new
round's unmarked item leaves the activity to its analysis and design until it is marked. The Overview has no card of its
own for the review, as the book's diagram has none: it shows as the states of the Process Story card. The links of a
review point back to the requirements, so nothing built carries a tag for it, and `moqui check --hemp` reports a review
item whose activity is gone. The commits that deliver an activity are listed on its story row, from the `Activity:`
lines of each commit's message that Publish offers; they never change a state.

### High level test scenario

High level and end-to-end tests, manual or automated, follow the business process story: its flow through several
actors and their actions is the flow of the test, and the details come from the design artifacts.

**In Dev AIDE.** A high level test scenario is the file `hemp/scenario/<Story>.xml`, named for its story, on [Test
Scenario](/qapps/dev/Review/TestScenarios). **Create scenario** makes it from a story, with a step for each of the
story's activities in order, each step's text the activity's sentence and its link to the activity (`tests`); steps are
then edited, added with the activity they test, moved, deleted (kept, marked deleted) and restored. **Save as spec**
makes the scenario an automated test: the spec `test/acceptance/<Story>.spec.js` of the component, with a feature for
each step named by its number and text. It is in the acceptance suite, with the other complete scenarios, run when they
are (`./moq accept <component> --spec <Story>`), not with the specs run at each change. A feature is marked ignored,
"not written yet", until its test is written, so the spec fails nothing before then: the developer writes each feature's `when` and `then` (or its
`expect`) and takes out the `ignore` line. The scenario names the spec (`spec`), and the spec carries a tag naming the
scenario above its `spec({})` and one naming each step above the feature made for it
(`// hemp: my-site:scenario/FulfilOrder#c5jx`), all written in one change, so `moqui refs` finds the spec from the story and the
story from the spec, and `moqui check --hemp` reports a spec link without its tag. Saved again, the spec gets a feature
for each step it has none of yet, and what was written stays. The Overview's High Level Test Scenario card counts the
scenarios and the stories with one.

Each step then shows what the last run of its feature came to: passed, failed with the first line of the failure,
ignored or not run, and when. A result is about the files that ran, so one of an earlier text of the spec says "older than
the spec", and one of an agent's own files "an agent's copy"; the guide of Dev AIDE has the rule for which of several
results shows. The implementation review shows the same steps beside the activity they test. A passed test is not a
review: it never changes the state of an activity, which stays with the marks that people make.

### Low level (task) test scenario

Lower level tests, unit and more granular integration tests, test the smaller parts of the system that the user
interface designs, the automated process outlines, the system interface designs and their data mappings detail, with
the initial and test data.

**In Dev AIDE.** The low level test scenarios are the component's regression specs, its `test/*.spec.js` files run by
`moqui test` at each change, listed below the scenarios on [Test Scenario](/qapps/dev/Review/TestScenarios) with the
component's other specs, each with its suite (the regression suite, the acceptance suite, where the high level test
scenarios' specs are, the security proofs) and the scenarios that name it. The Overview's Low Level (Task) Test Scenario
card counts the regression specs and opens the list.

## Business implementation

Engagement of expert users and other stakeholders early in the process helps with acceptance but there is still work to
be done to move an organization from one software system to another, or to get an organization going with its first
system.

One way or another users of the new system need to learn how to use it. Some plan is needed for end-user documentation
and/or training. Both of these can be based on business process stories where activities performed by actors within and
outside an organization are documented. Just as it is easiest to build a system based on requirements structured by
business process it is also easier for users to understand how to use the system when documentation is structured the
same way.

If a gap/overlap analysis is done overlap descriptions make a good starting point for end-user documentation for
business activities covered by an existing system. For business activities that led to design and implementation the UI
designs and mappings to them from business process stories are a good basis for end-user documentation.

On the more technical side of things, production deployment of the system involves its own sort of design and execution.
System performance and storage capacity can be planned for based on testing including data scale and user scale testing,
but only fairly late in the development process. An infrastructure strategy can be laid out in advance but the exact
hardware scale generally needs to wait for adequate scale testing. This is something a system architect and internal or
outsourced IT would collaborate on.

Another major element of moving from one system to another is data migration. As mentioned before, data is a critical
asset and resource for any organization: its information and meaning being all that matters after each activity is done.

The data model and mappings document the structure, meaning, and use of data in the new system, but specifications for
the old system may be harder to come by. Support from people familiar with the old system may be necessary. The mapping
of data between systems is another sort of data mapping, just like mappings between the data model and screens, system
interfaces, and so on that are discussed in the technical design chapter. The same approach to documenting the mappings
can be used.

Data migration for a comprehensive enterprise system is like writing hundreds of reports and requires significant effort
for both data transformation scripts and testing of the completeness and correctness of the data in the new system. The
migration effort should start when data mapping and modeling is completed so that once software development is complete
the migrated data will be ready for testing and deployment with the software.

A large system requires significant effort to get all the pieces in place, but an experienced team will find the process
much easier with the details available in the business requirement and system design artifacts used in HEMP.

**In Dev AIDE, the end user documentation.** [End User Documentation](/qapps/dev/Implementation/Documentation) lists the
Markdown pages in the component's `docs/` with the stories, outlines and activities each one documents, and below them
the stories and outlines with no page. Add page on one of those makes its page with the headings only: a story's
activities in their order, or an outline's sections, so the page has the structure of the business process before a
word of it is written. A page that is there already can be linked instead. The story or outline names its page
(`documents`), and the page names it in a tag below its title, so whoever changes the story finds the page to change.

**In Dev AIDE, the deployment and migration plan.** On [Deployment and Migration
Plan](/qapps/dev/Implementation/Deployment) a plan is the file `hemp/deployment/<Name>.xml`, one for each time something
goes into use. It has the environments and what each is for; the migration items, each with what it comes from, how it
is moved, how it is checked, the entities and fields it goes to (`maps`, as in a [data
mapping](Technical-Design.md#data-mapping)) and the service or data file that moves it (`implements`); and the
cut-over steps in the order of the day, each with who does it and, where there is one, the activity it serves
(`serves`). A plan is kept in git and many people read it, so it says where a password or a key is kept and never what it
is. Dev AIDE warns when a text looks like one.

## Packaged Software and Marketing

One challenge with packaged software is communicating to prospective and current users what a system does and how things
are done with it.

Business process stories are a useful tool to communicate what a system does in terms of the business activities it is
designed to support. This helps prospective users understand what it was designed for in business terms they can
understand. While the stories used as requirements for the software can be used as-is it is best to clean them up and
test them with actual and prospective users before publishing them more widely.

For software that will be customized a story representing what is supported in the out-of-the-box system can be used as
a starting point for requirements for a particular user organization and may be useful in early gap and overlap analysis
to get an idea of how well a system might work for an organization.

Design artifacts can be used in similar ways to communicate how things are done. This is useful for prospective users to
more quickly evaluate the system, and as mentioned elsewhere for current users to learn about the system.

## Ongoing Development

Implementation and releasing a system into the world end the cycle started with analysis and design. The lifetime of a
system can be very long and ongoing improvements may be done with many iterations of this cycle. The HEMP artifacts will
be useful through every iteration and should by updated and leveraged to drive improvements over time.

During an initial development cycle there may be a large number of interrelated artifacts and the volume will only grow
as the system progresses. The HEMP artifacts will also become more important for new expert users, analysts, designers,
developers, testers, and others who get involved in later cycles.

Along with creating clear and well organized artifacts, it is helpful to have a good place to put them and keep them for
as long as they are needed.
