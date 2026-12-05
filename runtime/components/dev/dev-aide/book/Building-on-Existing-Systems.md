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
