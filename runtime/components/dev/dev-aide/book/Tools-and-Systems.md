# 8. Tools and Systems

We have covered the various requirement and design artifacts, the roles involved with producing and consuming them, and
the process for doing so. A question looms: where should all of this information go?

> Another benefit of the goal of keeping things simple is that the tools and systems required for managing HEMP
> artifacts can be simple as well.

There is no need for the common requirement and design software that has become so complex and expensive over decades of
new methodologies with innumerable diagrams. These software packages often cost thousands of dollars per user and
ultimately serve to increase complexity without material returns in efficiency or effectiveness.

The most useful tool for storage and organization of HEMP artifacts is a simple shared document repository. To be
effective there are a few features needed in such a document repository:

- hierarchy of documents
- sections within documents based on multiple levels of headings
- links within documents to sections or anchors in other documents
- attachments to documents for images and other supporting documents
- document revision management
  - history of changes and who made the change
  - view difference between any 2 revisions
  - unique revision number for each set of changes
- threaded comments on each document
- email notification for document updates
- easy online editing and immediate availability to others involved in the project
- support for multiple client platforms and operating systems, especially when outsourced teams are involved; a
  web-based solution is generally best

When this book was first written these features came from a wiki, kept apart from the code. With MR Moqui they come from
the code repository itself. A component's HEMP artifacts are files in its `hemp/` directory, in the same git repository
as the screens, services and entities built from them, and Dev AIDE (`/qapps/dev` on a dev instance) is the tool over
them:

- **A hierarchy of documents** is the `hemp/` directory: a process story per file in `story/`, the actors in
  `actors.xml`, the requirement statements and ideas to incorporate in `requirements.xml`, an experience story per
  actor, the overlaps and gaps of a story, a screen outline per screen, the data statements of each data concept,
  process outlines, system interfaces, test scenarios and implementation reviews. A summary story's high-level
  activities name the detailed stories they summarize, to any depth.
- **Sections and links to them.** Every part of an artifact that a link can name (an activity, an element of a screen
  outline, a data statement) has an id in its file, so a link names it exactly and keeps naming it when the text around
  it changes: `my-site:story/FulfilOrder#a7k2` is an activity of the story `FulfilOrder` of the component `my-site`. A
  link is written in the artifact it comes from: a screen outline's element names the activities it is based on, a data
  statement names the entity made for it.
- **Attachments**: supporting documents such as forms and example reports are kept in `hemp/supporting/` and named from
  the story; an image of a wireframe is kept beside its screen outline.
- **Document revision management** is git: the history of every change and who made it, the difference between any two
  revisions, and a commit id for each set of changes. The [Workspace](/qapps/dev/Workspace) shows a file's changes,
  history and blame, and commits and publishes changes; [Repositories](/qapps/dev/Repositories) lists every
  repository with its branch and what is ahead and behind.
- **Threaded comments and notification** come from a group server, the instance a team's dev instances share. It hosts
  the repositories, and its merge requests carry review threads on the lines of the changed files, requirements and
  designs as well as code, with their notifications ([Settings](/qapps/dev/Settings) connects one).
- **Easy online editing and immediate availability**: the files are edited in the Workspace's editor, and in the
  screens Dev AIDE has for the artifacts of each phase; each save is checked at once. A push makes
  them available to everyone working from the repository, and a team on one shared dev server sees each save as it is
  made.
- **Multiple client platforms**: Dev AIDE runs in a browser, and its screens also run in a terminal.

The links are to be shown both ways. A link is written once, in the artifact it is from, and the artifact index answers
the other direction: [References](/qapps/dev/Artifacts/Refs) shows the HEMP links to an artifact as well as what it
links to, and the entity, service and screen editors list the designs that name what they edit (Designed by). The trace
follows the links along the process in one direction: from a screen, service or entity back through the designs it was
built from to the activities and requirements it serves, or from an activity forward through its overlaps, gaps and
designs to what was built. It is on the command line with no server running, `moqui refs <artifact or file> --hemp`,
and the dev agent's `artifact` tool asks it; the [Artifact Browser](/qapps/dev/Artifacts/Browse) draws it, an activity
or a design in the center with what it came from on one side and what it led to on the other, grouped by the direction
of the process, and its Trace lists every step both ways. A story row and an outline element open it with Trace. Whatever is built from a design also carries a tag naming the design, a comment such
as `<!-- hemp: my-site:outline/Pack -->`, so a file read with no tool at hand still says what it was built for, and
`moqui check --hemp` reports a link or a tag to something that is gone, a link without its tag and a tag without its
link.

While HEMP minimizes the use of diagrams, some diagrams are still useful including wireframes, which are a specialized
type of diagram. In Dev AIDE a functional wireframe is a prototype: a draft screen made from its screen outline in
the screen builder, with sample data, walked through before it is finished. A layout still being worked out, or the
notes of an interview, is drawn on a board in [Boards](/qapps/dev/Boards/List): a drawing kept in `hemp/` with its
shapes linked to what they show, saved and committed like any file, and one person's at a time, so a Save after someone
else's is refused rather than written over it. A wireframe drawn with another tool is kept as an image beside its
outline.

Finally it is helpful to have some sort of project management system for tasks and requests. This software should also
be an online system easily accessible by everyone involved with the project. This is very important for the actual
software development, but also useful for managing the requirement gathering and design efforts. Dev AIDE's
[Tasks](/qapps/dev/Tasks) lists your open tasks from a task source, this instance's own or another server's such as a
group server's, and opens each in its task app. A commit names the activities it delivers in `Activity:` lines, which
Publish offers from what changed, so that a story's activities list the commits that delivered them, whoever made them
and wherever the task was tracked.

Other development tools such as a development environment (IDE) and code repository are critical for software projects.
A single hosted code repository is vital, even if developers involved are spread across multiple internal and external
organizations. With the requirements and designs in that repository beside the code, a change to a design and the
change to what was built from it are reviewed and merged together, and the history of one is the history of the other.

When you are extending an existing system, its components are the existing system: they are loaded beside your own
component and locked, and what your project changes is written in your own component as extensions of them. Git keeps
your component and each of theirs in its own repository, so you take their updates as they come. Their own HEMP
artifacts, where they have them, will be shown and searched as yours are, and a story of yours may link to their
activities.

While it is true that most developers are capable of deploying and managing these tools and applications it is a big
distraction from the higher priority work they should be doing, so this is best handled as a separate role or outsourced
altogether. Dev AIDE is part of every MR Moqui dev instance, and a group server is an MR Moqui instance of its own, so
what is left to manage is the group server or the git host your team already uses.

These are just some general recommendations and things to keep in mind when selecting tools for your project. There are
so many good tools available, be they open source or commercial, and available as a hosted service or deployed and
managed by your own IT personnel.
