# 1. The Same Thing Every Night

The title of this chapter is from a comedy sketch by Bill Cosby about recurring patterns in family life around bedtime
with a handful of children. Whether little or big, people come across familiar situations and tend to behave in
consistent ways when we do. With good practices beatings can be avoided, at least if there is no one on the project who
is “always poppings peoples” (this joke has more meaning after watching this Bill Cosby sketch, available on YouTube and
elsewhere).

When building software systems, especially large and complex ones, it might seem like an evening of parents persuading
their children to peacefully settle in for the night. Amidst the chaos some things are the same every time.

## Requirements versus designs

This is the most important principle of HEMP. Making a clear distinction between business requirements and system
designs will make the biggest difference of anything you might do to improve success of software and other development
projects.

- Business requirements in their most basic form are business activities that fit into a process.
- A business activity is an actor performing an action. It is described by specifying **who** the actor is and **what**
  the actor does to perform an action.
- The position of a business activity within a process shows **when** the action is done.
- Designs communicate ***how*** a user representing the actor will perform the action and ***where*** in the system it
  will be done.
- Neither requirements nor designs should try to answer the “why” question.

> **Requirements** specify the **who**, **what**, and **when** whereas ***designs*** specify the ***how*** and
> ***where***.

When writing requirements it is common to discuss business strategy and the costs and benefits of a variety of
approaches to achieve business objectives. Ultimately these discussions need to end with a decision on <u>what</u> will
be done, and that decision is all that needs to be documented for building a system.

Others involved may want to document the rationale behind these decisions, but that should be kept separate from
requirement documentation. Including the why in requirements makes them very large, difficult to create and maintain,
and is distracting or even confusing to designers and developers who will be working from these documents. If you want
to document the *why* use a separate *business case* document to keep your requirements and designs as simple and clear
as possible.

It might seem difficult to distinguish a business requirement from a system design, especially if you are mostly
familiar with system designs labeled as requirements and have never seen a pure business requirement that is system
agnostic (i.e. does not bias the design of the system).

> Business requirements are about the business, not about the system. Designs are about the system.

When writing business requirements it is well worth the effort to use whatever verbal acrobatics might be required to
avoid describing the system to be built.

For example, instead of writing:

“*When Customer submits order System sends Confirmation Email to Customer.*”

write:

“*When Customer submits order Company automatically notifies Customer.*”

Writing “*Company automatically*” keeps the focus on what is done, and leaves the how to the design. Note that the
second sentence also leaves out the detail of how Company will notify Customer. This avoids biasing the design, but if
all involved are sure that email will be the only way this is done that detail may be included without really crossing
the line into design.

Another example of a common business activity that is tempting to express in system terms is when a user enters data or
views data from the system. We know this will be done with a computer system, but in business requirements it is helpful
to describe the activity in a way that could lead to a pen and paper design just as well as a screen in an application.

Instead of writing:

“*CSR types in Customer name, phone number, and address, and then submits the form.*”

simply write:

“*CSR records Customer name, phone number, and address.*”

The principle to keep in mind is that business requirements should be limited to the business domain to make them an
effective basis for design. The requirement information will then be flexible enough to facilitate creative and
efficient design constrained only by actual needs of the organization.

## Why bother with requirements?

The act of gathering and documenting business requirements in business terms helps engage users and sponsors of a
project, and provides a clear direction to drive design and implementation efforts.

Engaging users and sponsors throughout the process improves alignment of the eventual system to the organization that
will use it and sets the stage for satisfied acceptance, deployment, and long-term use of the new or improved system.

When working on designs without discussed and documented requirements different people are often thinking of different
aspects of the business, sometimes different business activities altogether, and often a different understanding of who
should be doing what and when.

> The typical experience of creating designs without requirements involves a number of people collaborating on design
> details with uncommunicated requirements in their heads.

The resulting designs are often poorly aligned with what the business needs. Getting to this false destination still
involves long, frustrating discussions about details that seem irrelevant or nonsensical to others involved.

For business users driving the system design it is also easy to think a bad design is a good idea without considering
who will be using it and what they will be trying to do.

> Designing software is difficult and trying to design “cold” (without requirements) is a setup for failure.

Even end-users who are very familiar with business activities often fail in cold-design efforts. Without a discussion of
requirements that set the context and clarify the details needed for design, it is difficult to remember everything and
easy to get hung up on design elements that won’t be used and may be expensive to build.

> An initial focus on the business and documentation of business activities helps everyone involved to understand the
> business. Action-oriented business process stories provide a perspective on the business that is usually missed or
> glossed over in business plans and operating policy.

Writing process stories often involves uncovering details and prompting decisions that managers and executives have not
addressed. The simple act of writing the story can tighten and clarify business operations, and involves a level of
engagement and mutual understanding between those who run a business and those building software for it that is critical
to the success and acceptance of the project.

In nonbusiness situations a similar pattern applies. Even consumer oriented software has sponsors and experts that drive
the design.

Distinction between requirements and designs, and initial focus on business requirements is about building the right
software and keeping everyone responsible engaged throughout the process.

What about “**analysis paralysis**” (endless cycles of analysis never leading to design or implementation) and
“**failure to launch**” (project dies during analysis or design due to lack of confidence)? Effectively gathering,
documenting, and organizing business requirements is the best way to get early traction in a project.

> Quality requirements are immediately actionable for design efforts. Quality designs are immediately actionable for
> implementation.

If a project stalls during requirements gathering or design it means the practices for gathering and artifacts for
documenting them are poorly matched to the task at hand.

This is a common problem because so many analysts are trained on dozens of diagrams and document structures that require
significant effort but have minimal utility. By using HEMP and a focus on business process stories you’ll have the
opposite experience: active engagement and actionable results.

What about business users and sponsors who refuse to engage or aren’t capable of discussing the details needed to build
a system? These are other symptoms of ineffective requirements gathering and documenting, or of skipping requirements
and diving straight into designs. Business users and sponsors are often alienated early on by poor communication and a
focus on details that have nothing to do with their day-to-day activities. The focus on business process stories keeps
the early discussions in a domain they are comfortable with, and allows them to provide actionable details.

The greatest resistance to HEMP usually comes from:

- business analysts trained in other tools and practices
- developers who have had bad experiences with ineffective and frequently changing designs

Business users and sponsors who have been through failed projects may have light initial resistance, but quickly
appreciate the early engagement and effective communication facilitated by business process story writing.

Starting with requirements consisting of business activities is a way to begin with the end in mind and produce a system
that will meet the needs of the organization.

> Eventually a system needs to be delivered. When it is delivered it will be subjected to the ultimate test of alignment
> with business activities: actual use.

## Planning for failure and change

Software design and development are creative human efforts that stem from human strengths and are sensitive to human
weaknesses. Some weaknesses are part of natural human tendencies, others are cultural, and others are learned as a side
effect of education and other life experience. Unavoidable human weaknesses lead to failures during analysis, design,
and implementation efforts.

The more complex a project the more human weaknesses make things difficult. It is difficult for users to express what
they need, and even remember and articulate everything they do. The leap between what they do (business activities) and
what software might look like to help them do it is difficult, but at least manageable as long as what they do is
effectively documented.

Because it is easy to forget activities and not realize nuanced dependencies between activities, let alone create
effective designs for those activities, changes are guaranteed during analysis, design, and development processes. Any
methodology for these activities must be sufficiently adaptable to accommodate and minimize the impact of change.

On top of human weakness, business environments and goals change over time and it is critical that the software systems
an organization uses be able to support changes within the organization and externally from partners, suppliers, and
customers.

HEMP is a set of practices and artifacts for analysis and design that help keep changes earlier in the process where
they require less effort to accommodate. This requires artifacts that are sufficient for capturing important details but
simple enough for frequent change with minimal effort. The goal is the minimum effective set of artifacts, similar to
the minimum effective dose principle in medicine. Beyond the minimum effective point come diminishing or negative
returns.

This is the reason for the focus on simple artifacts like business process stories for documenting requirements, and
avoiding artifacts like diagrams that are laborious to change during conversations and require supplementary
documentation to be interpreted consistently by both business analysts and expert users who must create them and
understand them to ensure they are correct and consistent.

**In Dev AIDE.** The artifacts are text files in the component's `hemp/` directory, kept in git with the code they
describe, so a change made during a conversation is an edit of a sentence, and git keeps every version and shows what
changed between two of them. The menu is the process itself, phase by phase, so a change is made where its artifact
belongs (see [The Story of HEMP](The-Story-of-HEMP.md)).

## Scaling complexity

Humans are not good at scaling complexity. We can only fit so much in our mental models of the world. As complexity
increases the dependencies and interactions increase non-linearly, but even more significantly the human effort required
to understand and automate the complexity goes up dramatically. The curve seems to be an approximation of x<sup>2</sup>
so double complexity requires in four times the effort.

Necessary complexity can be managed by:

- refining and organizing requirements
- thorough design so implementation scales more linearly as complexity scales

Constraining complexity is easier to do during requirement analysis, especially when requirements are documented and
organized according to business process.

Communication about business needs using requirements in the form of business activities makes it easier for expert
users and other stakeholders to identify those that are more frequent and critical, and warrant more investment in
automation. Communication about business needs using system designs makes it difficult for stakeholders to look at them
in the context of the organization and evaluate their importance.

With requirements represented as business activities it is easy for stakeholders to understand the complexity they are
requesting and give them a chance to simplify the business process or split activities into different phases to help
prioritize and focus derivative efforts.

Trimming scope early (during requirements gathering) avoids unnecessary design and development effort which are
expensive and time-consuming.

To effectively handle complexity in your project:

- write comprehensive and inclusive business process stories
- **review the stories and find ways to simplify and streamline business activities**
- make sure business process stories are easy to understand and well organized
- produce thorough, clear, and well organized system designs so they can be implemented literally
- review designs to make them as small and simple as possible while still meeting business requirements

## Agile methodologies

Agile methodologies focus on development and rely on an external source for designs that drive the software development.
A comprehensive agile approach including management, practices and tools adapts well to changing requirements and
designs.

Agile methodologies prioritize frequent customer interaction and presenting results early and often. The biggest
disconnect in the process is between requirements and design with a mix of both being presented to developers as a basis
for their work. The customer is left on their own to make sure what they request of development is complete and will
adequately satisfy organizational needs. The result is more difficulty for both customer and developer as they iterate
toward what is hopefully a good result.

The solution is to help the customer by communication with expert users in language they are comfortable with, and that
contains the details needed for design and development. With a focus on requirements the communication remains clear and
to the point, providing a strong and flexible foundation for design and implementation.

The business process story and other HEMP artifacts can be used to drive a project that needs more predictive elements
but the focus, as described in the last section, is on adaptability and works well feeding designs to a development team
using agile methods.

This is especially true for larger projects (such as ERP projects) where a minimum set of business activities must be
supported before the software is of use to an organization. The temptation with agile development methods is to neglect
analysis and design, even analysis as simple as documenting the business activities that need to be supported. The
result is difficulty predicting the overall size of the project.

**In Dev AIDE.** The tools of an agile team are in the same menu as the HEMP phases: the
[Workspace](/qapps/dev/Workspace) with git and merge requests, and [Tasks](/qapps/dev/Tasks), the tasks of a task
source. The [Overview](/qapps/dev/Overview) shows the artifacts of the process so that what is still to be analysed
and designed is in sight beside what is being built, and counts them, so the size of what remains can be read from it:
the activities not analysed, the gap activities no screen outline names yet, the outlines with no finished screen.

> HEMP shifts the focus toward analysis and design while remaining adaptive.

To put HEMP in context it is similar to feature-driven development (FDD) with a focus on business activities and uses
simplified artifacts to increase agility over the more complex and development oriented FDD. HEMP does not rely on
object-oriented design and development and can be applied to a variety of architectures in existing systems and
application development frameworks.

HEMP makes the most difference in automation of enterprise operations in any sort of organization where the business
process involves interactions and hand-offs among a number of actors. Agile methods are best for projects involving
incremental improvements but for these using HEMP will improve design and implementation system by basing them on
requirements representing business activities and needs.

## Diagrams

Humans have a natural instinct for language and even the verbally weakest of us can express and understand a wide
variety of subtle ideas using language. Even so, it can be ambiguous and requires care in writing and review, with
discussion among multiple people to be sufficiently clear and disambiguate subtle ideas. It also requires domain
knowledge to anticipate common alternatives that people might consider and explicate which of them is desired.

Diagrams attempt to present a visual representation of ideas and disambiguate common ones with a variety of symbols.
These symbol libraries are sometimes adequate for ideas of software structure and algorithms, but are rarely adequate
for business ideas and the flow among the wide variety of activities necessary to operate organizations.

Diagrams are a sort of subset of language designed to represent specific ideas. They are low-resolution and without
supporting text are often misunderstood.

Diagrams are cumbersome to maintain and keep consistent with supporting text and related artifacts, including other
diagrams meant to represent different aspects of an idea or process.

The result is that diagrams are often not maintained during the high-paced changes that are natural when gathering
requirements. On many projects where diagrams are used early on they are eventually abandoned while business process
stories and other HEMP artifacts remain useful from analysis and design all the way through implementation and quality
assurance.

**In Dev AIDE.** The one diagram kept for the whole process is the book's artifact diagram, and the
[Overview](/qapps/dev/Overview) is that diagram, drawn from the component's files with each artifact's count and how
far the work on it has gone, so it needs no upkeep of its own; each card opens the screen where the artifact is made.
The [screen flow diagram](/qapps/dev/UiDesign/Flow) is made from the screen outlines rather
than drawn. A drawing that helps a conversation, such as a layout still being worked out or the notes of an interview,
goes on a board in `hemp/`, its shapes linked to the artifacts they show, so the text stays the record and a broken
link says when the drawing has fallen behind it.
