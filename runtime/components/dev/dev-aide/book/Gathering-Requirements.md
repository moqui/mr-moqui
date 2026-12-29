# 3. Gathering Requirements

Gathering requirements is the primary place where the business, or more generally the future users of the system,
influence what the software needs to do and make sure that it supports all activities that are needed for the
organization to operate.

Designs are always based on business activities, even if they are not articulated as requirements. This makes the leap
to design without requirements difficult and error prone because different people involved may have different
understandings of what the business does to operate, and may not realize it because discussions of designs are a poor
way to communicate about business activities.

The first step for building a system to help an organization operate is gathering and documenting details about what the
organization does to operate. These are the business activities documented in a business process story.

Other related artifacts that represent different perspectives of this big picture can be used to make sure that the
process story is correct and complete. These include actor definitions, user experience stories, and a business case
document.

In rare cases there are requirements that don’t fit well into the context of business activities, and these can be
documented as requirement statements and used along with the business process story as the basis for the design of the
system.

The requirements part of the process is the most important aspect of HEMP, and because of the nature of business
activities and the people involved it is the least predictable and deterministic.

There are many different approaches and structures of documents and standards for diagrams that are used to try to do
this. Having a large number of diagrams and documents in different forms makes the requirements gathering process
difficult and often contributes to its failure or long-term stall in the all too common “analysis paralysis.”

The artifacts used to do this in HEMP are the minimum effective set based on years of experience trying different
artifacts and methodologies for gathering and documenting requirements. They include:

- business process story
- requirement statement
- idea to incorporate
- actor definition
- user experience story
- business case

These artifacts address all common concerns and perspectives that arise in analysis efforts and provide a place for
everything along with structure to keep them organized.

With that context in mind, let’s get started with the most important requirements document, and the primary one used to
drive design efforts: the business process story.

**In Dev AIDE.** These artifacts are the screens under [Requirements](/qapps/dev/Requirements):
[Business Case](/qapps/dev/Requirements/BusinessCase), [Process Story](/qapps/dev/Requirements/Stories),
[Actor Definition](/qapps/dev/Requirements/Actors), [Requirement Statement](/qapps/dev/Requirements/Statements) (with
the ideas to incorporate) and [Experience Story](/qapps/dev/Requirements/Experience). Each is a file of the component's
`hemp/` directory, kept in git with the code it is for, so a change to a requirement is a commit with who made it and
its difference, reviewed as code is. Each screen has the component picker at its top, the site component first, and
shows the file it edits with **Text**, which opens it in the Workspace. The site component is the one of your own that
the work goes into: [Repositories](/qapps/dev/Repositories) › **Create site component** makes it and names it in
Settings, and a restart of the server loads it. A component the site builds on (an upstream
one) is read only there unless the user may edit upstream components, and the screen says why. Every item a link can
name has an id of its own, a letter for its kind and four random characters (`a7k2x` for an activity), so two people
who add activities on two branches merge with no clash. A deleted item is kept, marked deleted, with its content: a
link to it still resolves, and Restore brings it back. The help link of each screen ("About Process Stories")
opens its section of this chapter.

## Business process story

A business process story describes what an organization does to operate. It is written from the perspective of the
organization and not of any individual actor, like a user experience story is.

It is natural that business processes transition from actor to actor. Managing hand-off between actors is an important
aspect of what enterprise automation systems do. This is critical information to represent in business requirements.
Including all actors in one flow is the easiest way to do this. Business process stories naturally handle the flow
between actors by naming the actor in each activity.

> Each sentence in a business process story represents a business activity.

Each sentence should be structured as an active verb phrase with an action and the actor who performs the action. The
opposite of an active verb phrases is a passive one where the actor is not identified. All passive sentences in a story
should be changed to clearly identify the actor.

An example of a passive sentence with the actor omitted is:

“*The picklist barcode is scanned.*”

To rephrase that in an active voice and specify the actor use:

“*Packer scans the picklist barcode.*”

Just as in traditional use cases an actor may be a person or a separate system. The system being built or customized
should not be mentioned to avoid biasing the design that will be based on these requirements. The goal of a business
process story is to be a pure requirement and not cross the line into design territory. Going back to the “Requirements
versus designs” section in chapter 1, this means describing what each actor does, but not how the actor does it. That is
part of the design.

When something needs to be triggered automatically one way to avoid mentioning the system to be built is to write
something like “Company automatically ...” instead of “System ....”

Another thing to avoid in a story is describing **why** a business activity is done. This is important information for
those specifying requirements, and is often a topic of conversation while writing stories and deciding what should be
done, but it should not be included in the business process story. An effective place for “why” ideas if you want to
record them is a separate business case document linked to from the relevant parts of a story. In a story they add bulk
that makes maintenance more difficult and irrelevant detail that makes it more difficult to pick out details important
during design and implementation.

One thing to include in a story is conditional statements and alternate flows. Business operations are complex by
nature, especially when business innovates to provide better offerings at lower prices, or to better serve stakeholders
and customers.

Alternate flows should stay close to the primary flow they branch from. The words that distinguish the alternative
should be at the beginning of the first sentence in the paragraph for the alternate flow. This makes it easier to
identify that a paragraph represents an alternate flow and not the next step in the primary flow. When going back to the
main flow it is helpful to start the paragraph with a phrase that refers to the last point in the primary flow or how to
make the decision to continue based on completion of one or more branches in the flow.

How much detail should be included in a business process story? The level of detail can extend to listing fields
recorded or reviewed by an actor. If the detail goes much beyond that it is best to put it in a **supporting document**
linked to from the story. Some common supporting documents include:

- specifications for communication with other systems (system actors in the story)
- example reports and printed documents
- existing paper or other forms
- lists of fields along with definitions and constraints

The result of story writing efforts is a document that describes what the business does in sufficient detail to provide
what a designer needs and in a structure that makes the information readily available while designing for each user or
system interaction. A business process story includes more detail than general requirements statements and inherently
structures those details to help ensure they are considered during design.

**In Dev AIDE.** A story is `hemp/story/<Name>.xml`: its file's name is the story's identity and its title is what is
shown, so a title may change freely, and Rename (in the story editor's More) changes the name and rewrites every link
and tag that names the story, keeping the old name as an alias. Requirements › Process Story has three tabs:

- **Find** is the tree of the component's stories: each summary story, and under it the detailed stories its high-level
  activities name, to any depth and in any component, an upstream one's read only. A story that is not there, one in a
  component that is not loaded, and a detailed story that leads back to a story above it are marked. **New story**
  makes a story or a time flow.
- **Edit** is the story editor. Each sentence is a row: its actors, picked from the
  [actor definitions](#actor-definition-and-experience-story), an optional condition, the action and an optional phase
  (now, next, later, or a name of the team's) for trimming scope. A row is changed in place and saved with **Save**,
  and a new activity is written in the last row. **Move up** and **Move down** move a row, its alternate flow with it, and
  in the tree view of the rows a row is dragged to its place, into a period or an alternate flow too;
  a row's **More** adds an activity below it, a paragraph break or the clipboard, an activity to the alternate flow
  after it, and its detailed story and objectives. Rows selected are cut or copied to the clipboard and pasted below a
  row of this or another story, copied or moved to another story of any component, made a detailed story, or
  deleted. A moved activity keeps its id, and every link and tag to it is rewritten; a copy has a new id and no links.
  The filters show the activities of one actor or with a text. The
  lanes view shows the same rows as steps in a lane for each actor, with the arrows that follow from their order; a step
  dragged to another lane is then done by that actor, which changes what the activity says, so what was made from it is
  marked Changed since. A time flow's rows are under their periods, daily,
  weekly, monthly, quarterly and yearly in that order and any period of the team's own where it is put. Each write
  is given the story as the editor read it: when someone saved a change to it first, the write is refused, and
  the change is made again on the story as it is now.
- **View** reads the story as prose, the condition in italics, the actors in bold and each high-level activity in bold
  linking its detailed story, with the detailed stories below it; or as a numbered outline, a detailed story's
  activities numbered under their high-level activity (2.1, 2.1.3); or as lanes, one for each actor. **Print** gives the
  first two as a page to print.

The file holds the links of this section: each activity names its actors (`actors="Packer"`, `other-component:Clerk`
for another component's), a high-level activity its detailed story (`detail="story/PackShipment"`), and a story its
supporting documents (`<supporting file="supporting/PackSlip.pdf"/>`, a file under `hemp/supporting/`, written in the
Workspace). A save of a story is checked, and the problems show in the screen and in the Workspace's Problems: an
activity with no actor (`hemp.story.no-actor`), "System" as an actor (`hemp.story.system-actor`), an action that
starts with submit, enter or display (`hemp.story.verb`, see [Writing and reviewing](#writing-and-reviewing-the-how)),
an actor that `actors.xml` does not define, and a detailed story that is not there (`hemp.broken`). A detailed story
that would make a loop is refused, with the loop named. The Overview's Process Story card counts the stories and their
activities, and the activities without an actor definition; for the site component it follows the detailed stories
into the other components and says how many are theirs. The state of each activity, whether it is analysed, designed
and implemented (chapters 4 to 7), shows on its row and filters the rows; and the commits that deliver an activity,
those whose message names it in an `Activity:` line, are listed on its row.

Stories change after designs were made from them. Each link from a design, an analysis, a test, a review or a cut-over step
to an activity remembers what the activity said (its `pin`), so when an activity is reworded its row says **Changed since** with how many
links were made from the earlier words. The mark opens the sentence as it was with the sentence as it is, and the links.
Read both. **Still fits** confirms a link as the activity reads now; where the design no longer fits, open it and change it
first. The mark also shows on the design itself, on a test scenario's step, on a review's item and on the Overview's
cards. It never changes an activity's state. An actor renamed or an activity moved in Dev AIDE marks nothing, since what
the activity says is the same. An actor renamed in another repository or on another branch does mark the links to its
activities once you pull or merge it, since the names in the sentences are not the ones the links remember. They are
confirmed together with `moqui check --hemp --repin <component>:actors#<Actor>`, which leaves an activity that says
something else too.

## Requirement statement and idea to incorporate

When writing stories it is common for ideas to come up that don’t easily fit in the story, but need to be represented
somehow.

These ideas are usually business rules or objectives that don’t represent an activity. Most are crosscutting concerns
that influence a number of activities and can be represented in the business process story by making sure they are
covered in each relevant activity. In other words they are high-level ideas that need to be broken down and detailed in
the context of each relevant business activity to make the requirements more useful for design and implementation.

An example of such a business rule is:

“*All user-entered postal addresses will be validated by an online service and the user allowed to select the corrected
or originally entered address.*”

This should be broken down to describe the particular steps involved, and those steps should be mentioned with all
relevant activities, in this case all activities that involve recording a postal address. One story section might look
like:

“*Customer creates new profile. Customer enters postal address information including: address line, optional unit
number, city, state and postal code. Company automatically sends address to USPS online address validation service. USPS
returns a corrected address or error message if no matching valid address is found. Company presents corrected address
or error message to Customer. If there is no error Customer reviews corrected and original addresses and records which
one to use. If there is an error Customer may edit the address (going back to the address entry activity) or use the
entered postal address as-is.*”

When an idea can be broken down in this way and covered in all relevant activities it is an **idea to incorporate** into
the business process story. These may come up while writing stories and interrupt the flow of thought and conversation.
It is best to make a note about the idea in an “Ideas to Incorporate” section (or separate document) and then move the
conversation back to the story flow. Go back later and incorporate each idea into the story by breaking it down in the
activities affected by it.

People are good at thinking of activities as a sequence of events. Capturing this flow of thought in story form is a
good way to leverage this strength. When thinking in a flow people remember more and leave out less than they would
discussing general ideas without context and process.

This is one reason for the focus on process stories and not on requirement statements. The other main reason is that
when designing a system having details in order of sequence of activities is far more useful than activities or general
statements structured in any other way.

However, some ideas are not crosscutting concerns that can be incorporated into a process story and need to be tracked
separately, or are most easily documented separately.

> One common type of idea to document separately is a system design constraint that needs to be documented but shouldn’t
> be part of a business process story.

Business rules are a useful tool for expressing general requirements, and there is much good literature about gathering
requirements as business rules. To be more easily actionable business rules should be broken down across relevant
business activities and then designs based on those. Just like general ideas described above some business rules are
best broken down and incorporated into process stories this way, and others are cumbersome to break down and should be
listed along with general requirement statements. If a set of rules applies to a single activity record it in a
supporting document linked to from that activity in the story.

Localization in a specific set of languages is an example of this when any actor may interact with the system in any of
the languages. If only certain actors or only certain activities will involve use of a specific language then it is best
tracked as part of actor descriptions or as a constraint within the business process story.

Another example of a crosscutting concern is storing credit card numbers in a separate system. There are a variety of
activities involving both human and independent system actors that need to be added to different points in the business
process story to cover this idea. In this example those would include a customer or CSR recording credit card
information, the company requesting payment authorization from the payment gateway, and so on.

**In Dev AIDE.** Both are kept in `hemp/requirements.xml` and edited in Requirements ›
[Requirement Statement](/qapps/dev/Requirements/Statements): **New statement or idea** adds one, each is changed in its
row, and an idea's status is open until the activities it concerns carry it, then incorporated. An item's
**Activities** links it to the activities of any story, searched by their sentences: a statement to the activities
that meet it (`<link type="requires" ref="story/FulfilOrder#a7k2x"/>`), an idea to those that incorporate it
(`type="incorporates"`). An idea marked incorporated that names no activity is a warning of its save (`hemp.idea`). The
screen says how many ideas are not incorporated yet, and so does the Overview's Requirement Statement card, which counts
the statements.

## Actor definition and experience story

An actor definition describes the nature of the actor (person, system, etc) and its primary roles and responsibilities.
The description should include overlaps and distinctions between this and other actors.

An actor definition may summarize high-level activities or processes the actor is responsible for but should not try to
include all activities for the actor. For critical actors, or specific processes that are most significant for the
actor, you may want a narrative from the perspective of that actor and that is done with a user experience story.

A user experience story is a sort of “day in the life of” narration. The purpose is to make sure that actor’s activities
and concerns are represented in a way that is easiest to review by someone who plays the role of that actor or is
familiar with the system representing the actor. By focusing on a single actor it is easier to make sure that everything
the actor does is documented.

This story is less formal than the business process story and because it is about what a single actor does there is no
need to identify the actor for every activity. It is also more permissible to include some design elements in user
experience stories with ideas about the system eventually being built. This should still be minimized as the purpose is
to gather requirements and not to design the system.

A user experience story can be used to clarify requirements, but should not be the basis of a design. All activities and
relevant details from a user experience story should be incorporated into the business process story.

In a way the user experience story is a crosscutting concern like the idea to incorporate concept described in the
previous section. It is a focus on a certain aspect of the business that is easier to work with, but should be
incorporated into the main business process stories to put the actor’s activities in context and make effective design
easier.

Some processes may seem to involve only a single actor, but it is rarely really the case. For example a customer placing
an order on an eCommerce web site is just the customer actor interacting with the system to be built. Even in this case
the organization automatically does various things and there are other actors such as payment processing, tax
calculation, and shipping charge estimation systems that are involved in the process.

An even better way to write the story of a customer placing an order is to write it more generally and not cross the
line into design at all. In other words, you wouldn’t write the story of a customer placing an order on an eCommerce web
site, you just write the story of a customer placing an order.

An eCommerce web site is one design to accommodate this business process, but there may be others such as placing an
order over the phone with a customer service rep or by mail with a paper form. If these are very different processes
they should be different stories, but if they are similar in the organization a single story will do, with alternate
flows for the customer communication with a CSR and so on.

Writing a user experience story for the customer is a great way to start this process, and you’ll have multiple user
experience stories for a customer placing an order through different means. Once these are written you can more easily
decide how to organize them before you start incorporating the user stories into the business process story.

This way of writing and using user experience stories is different from user stories and use cases that describe what
the user does and how the system works in literal terms so that it can be used directly for software development
efforts.

The reason using them that way is not recommended in HEMP is that it does not separate business requirements and system
designs. For all the reasons why this is important see the “Requirements versus designs” section in chapter 1.

In HEMP the screen outline is similar in purpose to these user stories and use cases, though different in that screen
outlines are designs based on requirements found in the business process story so descriptions of activities and context
for them are separate.

**In Dev AIDE.** The actor definitions are `hemp/actors.xml`, edited in Requirements › [Actor
Definition](/qapps/dev/Requirements/Actors): each actor's name, its nature (a person, an organization or another system,
never the system being built) and its description, with the number of activities that name it. An actor's id is its name
without spaces (`ShippingClerk`), which a story's `actors` attribute names. **Rename** changes the name everywhere:
every activity, link and tag that names the actor, and its experience story's file, keeping the old id as an alias,
which is how actors are renamed as the stories settle. A name that another actor has, also when only capitals and spaces
differ, is refused, and so is "System": to merge two actors, choose the one that stays in each activity of the other
(the story editor's Actor filter shows them), then delete the other. **Delete** is refused while an activity names the
actor, with the stories named. **Read as a glossary** shows the actors, then each actor's activities in every story,
each linking its story. The story editor adds an actor too (**New actor** in its More).

An experience story is `hemp/experience/<Actor>.xml`, one for each actor that has one, named for the actor and renamed
with it, and is written in Requirements › [Experience Story](/qapps/dev/Requirements/Experience): paragraphs of prose,
each changed in its row, with a new one written in the last row or below a paragraph. A paragraph's **Activities**
links it to the activities it tells of (`type="experience"`), which is how a reviewer checks that each is in the process
story, and in the same order. **Read** shows the story as prose, each paragraph with its activities. The Overview counts
the actors and the experience stories.

## Business case

A business case includes details about organizational objectives and their impact on revenue and expenses. The purpose
of the document is to explain rationale behind decisions about activities in business process stories and help
prioritize activities based on objectives and financial impact (if applicable).

The document should be structured around general objectives of the organization with more detailed objectives broken
down under each. This is a different structure than the business process story because it has a different purpose and
the information in it has a different natural structure. Links in each document to relevant sections in the other should
be used to correlate between them.

In some organizations documents like this will already exist. They can be used as a starting point for the business case
document, or if they are sufficiently close to what is described here they may be usable as-is. Whether existing
documents are used or a new document is written it should be done in collaboration with executives of the organization
and reviewed and approved by them.

> The information in this document should not include sensitive data such as budgets and expected ROI for the project.
> Everyone involved with the project will see this document.

This document can be based on a business case used for funding, but with confidential details removed. It is similar in
content but different in purpose.

**In Dev AIDE.** The business case is `hemp/business-case.xml`, edited in Requirements ›
[Business Case](/qapps/dev/Requirements/BusinessCase). Its narratives are sections of prose, in Markdown, each with a
title: an Origin Story, the Mission and the Vision are the usual ones, and any other title will do. Its objectives are
general ones with detailed ones under them (**Add a detailed objective** in an objective's More), each with a priority
of its own (high, medium, low, or a number), which is not the order. The links between the two documents are written
once, from the objective to the activity (`<link type="objective" ref="story/FulfilOrder#a7k2x"/>`), and shown both
ways: an objective's **Activities** in the business case, and an activity's **Objectives** in the story editor, which
checks the objectives it serves. **Read** shows the case as prose, each objective with the activities that serve it. The
Overview's Business Case card counts the objectives and how many of the activities are linked to one.

## Writing and reviewing: the how

The focus of this chapter so far has been what these artifacts are meant for and guidelines for how to structure them
and constraints to make sure they stay close to their purpose. The major missing piece is how you go about gathering the
information and documenting it using these artifacts.

The highest level artifact is the business case document. This document is not necessary, but if it will be used it
should be written first, or at least started immediately as progress begins on other artifacts. In order for
organizational objectives and priorities to be most effectively represented the business process story and other
artifacts need to be written with them in mind. The process story can be modified with some level of effectiveness to
accommodate these objectives and priorities after they are written, but the result is better if they are understood and
considered all along the way.

In theory an expert user, or a group of expert users, can write a business process story for an analyst to review before
handing it over for design. In practice this doesn’t work very well. Some people take to process story writing quickly
and effectively, but most people have a hard time with it.

Writing a business process story is best done by someone with experience doing it, and someone who understands the
business domain and relevant business systems well enough to understand the difference between what is done and how it
is done, and focus on what is done.

For these reasons it works best if the expert user, or group of expert users, describes what the business does to
operate and a business analyst records this as actor and action descriptions in a business process story. This approach
also allows the business analyst to feedback what they understand in a form that is easy for all to understand, helping
everyone involved to better communicate and have more confidence that the communication is successful.

Writing the process story for an organization is easiest to do by starting with a single high-level story that covers
the entire scope of operations. If there is a single person who understands most of what the business does they can
provide the information for this story. In most larger organizations this will require a team of people that are
responsible for different parts of the business.

Once a high-level story is in place a business analyst can work with one or more representatives from each group in the
organization to flesh out the details for the parts of the process they are responsible for or work with most.

To separate parts of the process into other documents as the story grows: write a single sentence representing a
high-level activity, put that sentence in the high-level story, create a new story document with that sentence as its
title, and add details to that new story document. Here are some examples of high-level activity sentences:

- *Warehouse fulfills sales order.*
- *Business Analyst and Expert User gather and document business requirements.*
- *Inventory Manager places purchase order.*
- *Project team plans upcoming sprint.*

The level of detail needed in each detailed process story before design begins should enough that user and system
interfaces can be designed from them. This means that information to be recorded or reviewed should be enumerated and
the activities should be granular enough that they can be the basis of specific interactions with the system.

Enumerating information in most cases means literally listing fields that the actor will record or review (i.e. fields
that the system will take as inputs and return as outputs). To avoid biasing design use verbs like “record” and “review”
instead of verbs like “submit”, “enter”, and “display”, that are system-specific terms.

If there is much field, rule or other detail for a certain activity or set of activities instead of cluttering the story
with it put it in a separate **supporting document** and link to it from the story.

Getting to this level of detail will require the analyst to think of eventually building a system, even if that system
and how the actor performs each action should not be included in the process story.

The high-level story will provide structure for most activities within an organization where the completion of one
activity naturally leads to the next, but there are many that don’t happen as part of a single high-level flow. The main
category of these is activities that are triggered on periods of time. Instead of incorporating these into the main
process flow it is easier to organize and maintain time-based events in a time flow structured around fiscal and/or
calendar time periods (years, months, weeks, quarters, seasons, etc).

When writing the process story the business analyst will need to ask various questions to **get sufficient detail** and
to **explore possible alternatives** for activities that achieve a business goal. This is where a good business analyst
adds value and why it is important for the business analyst to understand both the business domain being documented and
how systems in that domain usually work.

If a base system to customize has already been chosen it is helpful if the business analyst is familiar with that
system, or if someone familiar with it is present when writing the process stories. While the process stories should not
include system and design details, a person familiar with the capabilities of the existing system can comment on whether
each activity is supported in the system and recommend alternatives that would be at least partially supported to save
effort later on.

Throughout the story writing process ideas will come up that are important but don’t fit into the current process flow
being discussed, or that are relevant to the flow but apply to many other parts of the stories as well. These are the
“ideas to incorporate” mentioned above. To avoid interrupting the natural flow of the discussion: record these in a
separate section of the document, write about any activities that apply to the current story section you are working on,
and then go back to these ideas to incorporate them later on.

In many cases one reason to do this is that other expert users and stakeholders need to be involved with the discussion
so scheduling a separate meeting would be necessary. Either way, they often change the context of the discussion and
more time and effort is required to get back into the flow, with increased chances that something is missed as people
switch back and forth.

If an idea comes up that does not fit naturally in a business activity, or is time based instead of fitting into the
current flow, briefly add those to the documents they belong in and move back to the current process flow. The business
analyst may be able to do this without interrupting or derailing the discussion.

Once a first draft of a business process story is complete you can review and refine it with a different perspective by
defining each actor mentioned in the process story, and optionally write user experience stories for actors with more
complex or important involvement with the organization.

This is often a good idea for customers and other actors external to the organization because they use the system
infrequently and their interactions are sensitive and critical to meeting organizational objectives. Other types of
actors to consider are heavy users of the system and those that have complex responsibilities spread across different
parts of the overall business process.

Defining actors mentioned in the process story is a useful exercise in identifying similarities and distinctions between
them. A result of this effort is often redefining, merging, and splitting actors. As this is done make sure to update
all the process stories for each actor change. While doing this also review the process stories to make sure actors are
consistently referred to by the same name.

As user experience stories are completed review each business activity mentioned in them and make sure it is represented
completely in the business process story. Also make sure that the sequence of activities is consistent between the user
experience story and the business process story. Other refinements to the business process story may come from this
effort, but these two are the main objective for it.

If a business case document is used it should be considered throughout the effort of writing both user experience and
business process stories. At this point it is also a good idea to review the planned activities in the business process
story against the business case to make sure that objectives are addressed and that priorities are identified (usually
as comments inline within the story).

Once the stories are in a final draft review them with other stakeholders including organization executives, general
system users, UI designers, system architects, and developers. A business analyst should make changes to the stories
based on comments from these other stakeholders. Changes based on feedback are not the only reason to do this. It is
also critical for early business engagement, eventual acceptance, and successful deployment and use of the system.

If a formal approval of requirements is desired by the organization before design begins that should be done at this
point by the person or people with this responsibility. Then it’s time for design to begin... almost.

**In Dev AIDE.** The steps above are Dev AIDE's own requirements: its Process Story `story/GatherRequirements` tells
them, and the screens of Requirements are designed from its activities. The order of the work is the screens': the
[Business Case](/qapps/dev/Requirements/BusinessCase) first when there is one; the high-level story in the story
editor, written as the expert users talk, with a part that grows split into a detailed story (select its activities,
then **Make a detailed story** in the row actions, the ⋮ at the head of the list, which leaves the high-level activity in its place); notes drawn on a board in the
interview made activities with **Make activity** in [Boards](/qapps/dev/Boards/List), each linked to its activity; ideas parked as they come up in
[Requirement Statement](/qapps/dev/Requirements/Statements) and incorporated later; the time flow made in
[Process Story › Find](/qapps/dev/Requirements/Stories) with **New story**; then the
[actor definitions](/qapps/dev/Requirements/Actors), renaming and merging actors as they settle, and the
[experience stories](/qapps/dev/Requirements/Experience). The verbs of the stories are checked as they are saved
(`hemp.story.verb` for submit, enter and display). For a review, Process Story › View prints the stories as prose or as
an outline; a reviewer's comments are made where the team keeps them, and the business analyst's changes are commits,
so who changed what, and when, is the story's history in git. The approval of the requirements is a commit or a merge
of them, by whoever approves. In the Assist drawer, Dev Assist's `hemp-interview` skill does the business analyst's
writing as the expert user talks: it writes the activities by this chapter's rules, parks the ideas to incorporate,
proposes the splits into detailed stories and asks what is missing, and on a story it is given it finds what the save's
checks cannot, a passive sentence, a why or a design idea, each fix a change set to accept.
