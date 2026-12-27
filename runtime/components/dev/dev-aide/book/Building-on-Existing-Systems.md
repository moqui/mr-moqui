# 4. Building on Existing Systems

Whether building a system from the data model up or extending a fully functional existing system good requirements are
necessary. From there paths diverge depending on the strategy for reuse.

If you are building from scratch the next step after gathering and documenting requirements is to create user and
technical level designs.

If you are extending or customizing an existing system and plan to reuse as much of it as possible, from the user
interface down, then do a gap/overlap analysis between the business process story and the surface functionality of the
system to provide documentation for existing functionality (overlaps) and identification of functionality that needs to
be built (gaps).

If you are customizing a system with the strategy of a completely custom user interface but reuse of lower-level parts
of the system such as logic and data structures then do a gap/overlap analysis between the business process story and
these lower-level parts of the system to produce technical documentation on artifacts that should be reused, and
identification of requirements that will require artifacts to be built. In this case there is an intentional 100% gap
for the user interface, so it will be a major part of the design effort.

A gap/overlap analysis effort is a simple process of going through each activity in the business process story,
researching existing functionality for that business activity, and then documenting the results. Some activities won’t
involve any system interaction and the result will be a simple statement why this is the case.

**In Dev AIDE.** The existing system is the upstream components: the ones the site component builds on, such as the
framework and Mantle, whose files are read only there. The analysis is done in [Existing System](/qapps/dev/ExistingSystem)
› [Overlaps and Gaps](/qapps/dev/ExistingSystem/Analysis): pick the component and one of its process stories, and its
activities are listed in order, each with the descriptions that name it and its state. Select the rows of an activity or
a run of activities and Describe the selected (in the row actions, the ⋮ at the head of the list): an overlap, a partial overlap, a gap, or no system interaction with the
reason. The descriptions of a story are one file, `hemp/analysis/<Story>.xml` beside `hemp/story/<Story>.xml`, made by
its first description and renamed with the story; each description has its own id (`n` and four characters) and a link
of the type `analysed` to each activity it covers, so the story does not have to be edited to point at it, and the
story's rows show the result anyway. A component built from scratch skips this step: while no analysis names any
activity of a component, every one of its activities counts as a gap. Dev Assist's `hemp-analysis` skill drafts the
analysis of a story: for each activity not analysed it searches the upstream components through the artifact index
and proposes an overlap naming the screens and services that do it, or a gap, as a change set to accept.

Each activity's state is worked out from the files, never typed in: not analysed, overlap, partial overlap, gap or no
system interaction from its descriptions; then designed, once a screen outline element, a process outline or a system
interface names a gap or a partial overlap (a data statement alone does not), and implemented once each of those names
what was built from it (a prototype screen does not count); then the review's marks. A high-level activity takes the
least advanced state of its detailed story. When one activity is named by several descriptions the partial overlap
counts first, then the gap, then the overlap, then no system interaction. The story editor
([Requirements](/qapps/dev/Requirements) › [Process Story](/qapps/dev/Requirements/Stories) › Edit) shows the state in
a column of its rows, and its State filter keeps the activities of one state; the [Overview](/qapps/dev/Overview) counts
the activities of each overlap and gap card, the ones not analysed yet, and all of the activities by state.

## Overlap description

For activities that appear to be fully supported by the existing system (a 100% overlap) write an overlap description.
An overlap description may cover a series of activities from the process, so references to the relevant activities from
the business process story is the first part of this document.

For each activity referenced in the overlap description add a reference (or link) from the business process story. Once
all activities have been reviewed for gaps and overlaps the business process story will be an overview of what is
supported in the existing system and what is not.

The rest of the document is a set of instructions describing how the activities are done using the system. This should
be detailed enough that an end-user could follow the instructions having never seen the system before. If it is helpful
include UI screenshots or API/service references in the relevant part of the instructions.

An overlap description can be the basis for end-user documentation, but the first use of it will be a thorough review
with expert users to validate that it is really an overlap. If the overlap is approved by expert users there is no need
for design and development work for the associated activities.

If issues are found with the overlap but those issues are satisfied by some other part of the existing system or some
other way of using it the issues may be addressed by modifying overlap description.

If issues are found that are really not supported by the existing system then change the overlap description to a
**partial overlap description**. At the point where a business activity cannot be done in the system describe the gap,
but leave the rest of the document as-is.

A partial overlap document should be used when activities are mostly supported and only minor changes need to be made.
If there is no functionality for the requirement or major changes will be needed the structure of a gap description will
be more useful.

**In Dev AIDE.** An overlap is an `<overlap>` of the analysis file, `extent="partial"` for a partial overlap. Its text
is the instructions, and its links of the type `existing` name the upstream screens and services that do the
activities: Upstream on the description's row picks them from the artifact index's search, by their exact ids
(`screen:component://...`, `service:...`), so a renamed or removed screen is found rather than silently kept; a site
component's screen or service is never offered or accepted, since it is what is built, not the existing system. They are
links of usage, written in the analysis file only: an upstream file is never tagged. `moqui check --hemp` reports one
that names nothing as `hemp.broken`, and the activity's state becomes "overlap, broken" until the description names
what does the activity now. A partial overlap goes on to design as a gap does, and is built as an extension in the site
component.

```xml
<analysis story="story/FulfilOrder">
    <overlap id="n4kq">
        <text>Open Shipments › Pick, choose the shipment and record the quantities picked.</text>
        <link type="analysed" ref="story/FulfilOrder#a2xp"/>
        <link type="existing" artifact="screen:component://upstream-shipping/screen/Shipments/Pick.xml"/>
    </overlap>
</analysis>
```

## Gap description

When customizing an existing system total gaps are usually limited to activities that are unique to a particular
industry or way of operating an organization and not likely to be supported by a more generic system. In this
circumstance a number of activities in a sequence may not be supported and should be combined in a single gap
description.

When an activity is not supported but some functionality or at least data model elements exist that are useful for the
activity there is a partial gap for that activity.

The overall structure of a gap description is a list of the business activities not supported in the system with an
optional sub-list of relevant artifacts in the existing system that should be considered in the design and
implementation.

Just as with the overlap description link to the gap description from the business process story for each activity
represented by the gap.

Once gaps and partial overlaps are identified and referenced in the business process story, design and development can
be focused on them.

**In Dev AIDE.** A gap is a `<gap>` of the analysis file, its text the list of what is missing and the existing
artifacts worth considering; `kind="no-system-interaction"` marks an activity that involves no system, its text saying
why. Edit on a description's row changes its kind, its text and the activities it covers (an overlap made a gap drops
its upstream screens and services, which a gap does not name); Delete leaves it in the file marked as deleted, so
Restore undoes it and a link to it still resolves. Each change is saved as one edit of the file, given the file as it
was read, so two people working on one story never overwrite each other's change; and the file is in git with the
code, so the history of the analysis is its commits. The gaps and partial overlaps are what [User Interface
Design](/qapps/dev/UiDesign) and [Technical Design](/qapps/dev/TechnicalDesign) design next: the Overview's Screen
Outline card counts how many of them an outline names.
