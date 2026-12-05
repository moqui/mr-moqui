# 9. Case Studies

Now that you’ve slogged through all the details of HEMP you can enjoy some story time. Some of these case studies are
failures that inspired HEMP, and others are examples of real world use.

## Requirement and design distinction

The most spectacular failure I’ve seen to identify and distinguish requirements and designs was a multi-million-dollar
project where a complex configurator driving both user interfaces and logic became a requirement. From the very
beginning it was clear that this was a case of over-parameterization, but the parameterized (data-driven) architecture
was specified as a “requirement”.

I consulted on this project at the beginning of its 2 year life, then again around the middle, and again to do an
evaluation closer to the end during renegotiation of the failed contract.

The real requirement was to build the system in such a way that it could be inexpensively maintained during its deployed
life. Options presented to customers and associated pricing, dependencies, and so on would change as new products were
introduced and offerings for products were changed over time.

The design was to fill this requirement by creating a data-driven configurator that drove nearly every aspect of the
system. This was never evaluated as one of many possible designs to address the business requirement because it was
presented from the beginning as THE big requirement for the system.

There are many ways to fail to distinguish between business requirements and system designs, but calling a system design
a business requirement and not identifying the real requirements and then looking at alternative design options is by
far the most potentially harmful.

How did the story end? If you have ever worked with such a system you’ll have a good guess. The project went over budget
and hit the end date without completing all functionality. The contract was renegotiated, lawsuits filed were settled,
scope was reduced, delivery time was extended, and the initially simpler system was deployed and used in production.

About 5 years later a new team had taken over the system and was wondering how they could reduce the expense and effort
of maintenance and change requests. It turned out this design was not only bad for the initial implementation but it
also made ongoing maintenance and support for new products and offerings unreasonably expensive. This was so much the
case that a new team was brought on to fix this issue, only to find out that doing so would require a nearly complete
redesign and rewrite.

Even more interesting was a separate pilot project to build a similar system for the same company, but do so in a
different way. This project was for a smaller division, but one that had similar requirements to the larger one. Instead
of building a huge data-driven behemoth we designed to requirements and built to designs and did it fast enough to prove
that the approach was not just measurably faster, but well over 10 times faster for maintenance and changes in offerings
while requiring nearly zero upfront effort compared to the hundred-man-year behemoth that preceded it.

> It is difficult to predict the future and try to support it in advance. The expense is high and success rate low.

Stick with the requirements you’ve got and use agile architecture and development methods. Keep requirements and designs
separated so that both the business and all others involved with the project know what the business needs and why the
software is designed the way it is. With requirements and designs separated, question any outlandish or expensive
designs where simpler ones may meet the requirements.

## Analysis hysteria

One larger project included over 6 months of analysis efforts by a dozen analysts. The business itself was siloed enough
that no one knew what all departments did and many used separate systems that did not communicate. The project was to
consolidate dozens of systems into one that would supplement the core ERP system.

This is a difficult sort of project no matter how it is managed. To make it more difficult the analysis team included
analysts with different levels of experience and familiarity with different artifacts and practices. There was no
coordination to decide on a uniform set of artifacts or practices so it became an established practice for analysts to
use whatever sort of artifact was desired to document requirements and designs.

The issue of requirements versus designs persisted throughout the project, but the most serious problem was the
innumerable variety of diagrams and document structures. Analysts could not understand each others work, so knowledge
only existed in the mind of each analyst, giving the benefit of the doubt that it was even clear to each analyst and
they only failed to communicate it effectively.

Many experienced analysts have awareness of, or experience with, hundreds of different sorts of diagrams and other
artifacts, and on top of that new diagram conventions are sometimes invented on the fly with no existing one meeting a
certain need.

There are many business analysis books that discuss so many types of diagrams and documents that it is difficult to keep
them straight, adding analysis complexity to business complexity. Very experienced analysts might be able to stick with
standard diagrams and documents, and other experienced analysts might even understand their intended meaning. This
doesn’t help less experienced analysts, and leaves expert users, other business stakeholders, architects, and developers
in the dark.

The result was an impressive pile of analysis artifacts that were unceremoniously thrown out in favor of designs based
on discussion instead of on documented business requirements.

The lesson is to stick with a simple set of analysis and design artifacts that all involved agree on in advance and
stick to in their work.

> Requirement and design artifacts should stand alone and not require assistance from another person to interpret.

Expert users, general stakeholders, and developers need to be able to understand them with minimal training. Artifacts
that don’t meet these objectives are doomed to be ignored or thrown out, defeating their intended purpose.

## Dive into design

It’s always tempting to skip requirements and dive into design. In many projects people don’t understand the difference
between requirements and designs so the business details gathered are a random mix of the two. In other projects there
is push back on gathering requirements and a desire to skip to creating wireframes to get to software development
quickly.

In one project the initial resistance to gathering requirements was based on existing documents from a failed project to
address the same business needs. The documents were assumed to be adequate in spite of the failure of the previous
project.

The existing documents were a confusing mix of requirements and designs. They were also found to be incomplete and
incorrect so many times that they were eventually abandoned, but only after wasting hundreds of hours of work.

At this point the scope of the project was assumed to be known and well covered by the requirements gathered so far in
spite of the inadequate documents. The decision was made to not start fresh with gathering pure requirements that
designs could be based on, and to ensure that we really understood the full scope of business activities the system
needed to support.

The result was a project that dragged on and on, blowing through round after round of estimates as new requirements were
discovered every time designs were reviewed with the business. When initial acceptance testing of the implementation
began the pace of requirement discovery increased substantially.

Acceptance testing is the point where you find out how good your requirements were. If they are known to be questionable
the scope of the project is sure to mushroom when more business users start reviewing it. In this project that is
exactly what happened.

Near the end the project team and corporate officers tried to cut off the flow of new requirements so the system could
be deployed. Even this proved difficult and ultimately untenable because the business needed a certain set of
functionality before it could migrate to the new system without changing business processes and operations.

The development side of the project went well, even though developers were spread across different consulting
organizations and around the world. Part of the reason for this was good UI and technical designs following the patterns
in HEMP. The analysis side of HEMP was proposed and used partly for one part of the business, but there was too much
push back on analysis to use it in the rest.

The lesson is to make sure you have good requirements early in the process. If you get down the road a ways and find the
flow of new requirements increasing instead of tapering off it means requirements are a problem.

It may be possible to complete the project with the same approach of increasing scope as needed based on iterations of
business feedback. The risk is that the actual scope of the project is unknown and in a complex operation new
requirements may continue to surface after it’s too late to do anything about them without compromising the entire
project.

Even if the system is deployed in production for use within the organization and replaces existing systems, confidence
within the business and the project team will be low as long as issues and requirements continue to surface.

This can be solved by having part of the team or a new team do a fresh requirements gathering effort. This involves
starting with no assumptions, reviewing all business activities, and documenting them as business process stories. Once
that is done do a gap/overlap analysis with what has been built so far in the project (treating it as an existing system
to follow the recommendations in Chapter 4, “Building on Existing Systems”).

Once that is done you will have a better handle on the actual scope of the overall project and how much of it remains. A
project plan can be established and tracked. An estimated delivery date can be more confidently set. An estimated budget
can be set. If this is done well the flow of new requirements and issues surfacing should decrease dramatically and the
confidence of all involved will improve.

## HEMP ignited

No complex software project is perfect, but this one came pretty darn close.

The company was a funded startup with an innovative business model that required much automated customer interaction and
integration with dozens of systems in other companies. An existing system was in place and working reasonably, but new
feature development velocity was lower than desired and certain outsourced operations were to be brought in house and
needed to be handled by the system.

The project started with a plan to use the HEMP process and artifacts, along with a proven open source ERP framework.
The project team was a combination of internal development teams with some experience and outsourced teams that
specialize in the existing system to be extended.

My personal involvement was in gathering and documenting all requirements, working with designers who did the actual UI
designs, writing up technical designs and working with other experts on technical design, and then tasking out
development work based on the designs and supporting around 20 developers.

The project was completed and deployed to replace existing systems and manage in-house operations in around 5 months.
The new feature velocity after launch allowed the business to pursue new partnerships and offerings that had not been
possible before.

The only wrinkle with such a tight timeline and with the majority of the team so focused on a frantic pace of
development was inadequate time and resources planned for data migration. The result was a painful few days around the
time of launch, a short delay in the planned launch schedule, and some data issues that had to be resolved after launch.

The new system involved business process changes, new security measures, operations changes to in-house major
operations, two complex ecommerce sites, custom inventory and warehouse management for a specialized product, customer
service changes and expansion, migration of a large amount of existing code and corresponding agreements for working
with dozens of partners and service providers, and communication with hundreds of related businesses.

Part of the approach for handling the large scope and tight timeline was to identify business activities that were
better known so that requirements and designs could be done quickly and development started, in this case within a
couple of weeks of the start of the project. The requirements gathering and design for other parts of the project
continued for around 4 months, until very close to the end. The project schedule made it necessary to run analysis,
design, and implementation in parallel like this.

An initial business process story was written early on, but there were many changes to be made in the business and it
took a long time to work through the complexities of these. This was a major concern throughout the project because the
complete business activities were not finalized until close to the end of the project.

Following the HEMP process and using HEMP artifacts made it possible to handle the changes late in the project quickly
and effectively. This included various long conversations on complex topics to establish the details of business
activities. Once business process stories were updated the changes flowed quickly through to design and implementation.
This allowed the organization to leverage the agility of the process and the underlying software during the initial
development project as well as after it was deployed.

## Important Lessons

Here is a summary of the lessons learned from these case studies. They are presented together here for easy reference
and to make it easier to see how they are all interrelated.

**Requirement and design distinction**

- Clearly distinguish business requirements and system designs. Keep requirements about the business and designs about
  the system.
- Review requirements before designing the system to simplify and streamline wherever possible.
- Question any outlandish or expensive designs where simpler ones may meet the requirements.
- It is difficult to predict the future and try to support it in advance. The expense is high and success rate low.
  Stick with the requirements you’ve got and use agile architecture and development methods.

**Analysis hysteria**

- Stick with a simple set of analysis and design artifacts that all involved agree on in advance and stick to in their
  work.
- Requirement and design artifacts should stand alone and not require assistance from another person to interpret.

**Dive into design**

- Make sure you have good requirements early in the process. If you get down the road a ways and find the flow of new
  requirements increasing instead of tapering off it means requirements are a problem.
- If design and implementation are done without adequate business requirements they can be done later and the previous
  work can be evaluated with a gap/overlap analysis just like with any existing system.

**HEMP ignited**

- On large projects with short time frames you can do an initial pass on requirements for the entire business and then
  do detailed analysis, design, and implementation for various parts of the business in parallel and with different
  timelines.
- Following the HEMP process and using HEMP artifacts makes it possible to handle changes quickly and effectively, even
  late in a project.
