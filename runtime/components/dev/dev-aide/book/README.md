# HEMP

**Holistic Enterprise Mechanization Process: an agile approach to analysis and design**

David E. Jones

This is a re-release of "HEMP: An agile approach to analysis and design", revision 1.0, 2013 (ISBN-13
978-1484184226, ISBN-10 148418422X). The author releases these files under the terms of this repository, CC0 1.0 with
its Grant of Patent License (`LICENSE.md` at the repository's root). The printed edition remains as it was, the
original of this one.

The book is released with MR Moqui and has no revision number of its own: its release is the repository's version
(`version` in `[workspace.package]` of the repository's `Cargo.toml`, 0.1.0 now), which the Book screen of Dev AIDE
shows. What changed between releases is the git history of this directory. The first commit of it is revision 1.0 as
published; every change since is a commit of its own.

Dev AIDE shows it in its Book ([/qapps/dev/Book](/qapps/dev/Book) on a dev instance). The chapter about each HEMP
artifact Dev AIDE has a screen for says how its step is done there, so that the book is the guide to those screens and
the reference the dev agent's skills cite (`skill/hemp-*.md` of Dev AIDE, which read its sections as they need them).

## Changed since revision 1.0

- The book's website address is out of the front matter: the site is no longer online.
- The front matter's "All Rights Reserved" and its request to ask the author for permission are replaced by the
  release of this edition under CC0 1.0.
- The table of contents of the printed book is the Contents below.
- The Preface's "About the Book" says what this edition is.
- Chapter 8 is rewritten for Dev AIDE over a component in git: the features a tool should offer stay; the wikis,
  project managers and code hosts of 2013 are replaced by the `hemp/` files, the Workspace, the Artifact Browser, Tasks
  and the group server, with what Dev AIDE will add to them for HEMP.
- The appendix shows each example also as the files of a HEMP set, which the example component keeps in its `hemp/`
  directory.
- Chapter 1 says where Dev AIDE keeps the artifacts and the tools, and how the Overview takes the place of a diagram.
- Chapter 2 says, after each high-level activity, which menu item of Dev AIDE it is and how its step is done there;
  its introduction describes the menu and the Overview.
- Chapter 3 says, after each artifact's section, how it is done in Dev AIDE's Requirements screens: the screen, the file
  under `hemp/`, the links to write, the checks a save runs and what the Overview counts; and, after "Writing and
  reviewing: the how", the order of that work on the screens.
- The two figures, the artifact diagram and the wireframe of the appendix, are boards redrawn from the original
  drawings (`figures/HempArtifactDiagram.excalidraw`, `figures/GroupMilestoneWireframe1.excalidraw`), with the SVG of
  each beside it, which the chapters show; the wireframe is also the example component's layout sketch of its outline.
- Chapter 5 says how a layout sketch is drawn on a board from a screen outline, and how a story is put on a board for a
  design review; chapters 1 and 8 say that boards are there.
- Chapter 4 says how the overlaps and gaps are recorded in Existing System: the analysis file of a story, its links to
  the activities and to the upstream screens and services, the state derived for each activity, and what the checks and
  the Overview show.
- Chapter 5 says how the user interface is designed in User Interface Design: the outline file with its sections,
  elements and fields and their links, Create screen's prototype as the functional wireframe with its tag in the screen,
  Finish, attached images, the screen flow diagram drawn from the outlines, the checks, and the Overview's wireframe and
  screen cards.
- Chapter 6 says, after each artifact's section, how it is done in Dev AIDE's Technical Design screens: the data
  statements by story flow and by data concept, Add to data model and the extension of an upstream entity, the data
  mapping on an outline's or an interface's fields and the view of it by entity, the process outlines and system
  interfaces, and the link to what was built with its tag in the code.
- Chapters 1, 2, 3 and 8 say in the present tense what Dev AIDE now does: the screen flow drawn from the outlines, the
  screens of the technical designs, each activity's state on its story row, References and Designed by showing the
  HEMP links both ways, the trace on the command line, the tags and their check, and the prototype as the functional
  wireframe.
- Chapter 7 says how a test scenario's steps show the last results of their specs, which change no activity's state.
- Chapter 7's quality assurance has three sections the diagram named and the 2013 text did not write out: the
  implementation review, the high level test scenario and the low level (task) test scenario, each with how it is done
  in Dev AIDE's Review screens: the review file's rounds, marks and acceptance and the state they give each activity,
  Create scenario and Save as spec with its tags, and the component's specs; chapter 2's Review paragraph names them.
- Chapters 2 to 7 say, where a step is one Dev Assist can do or draft, which of its skills does it: the interview, the
  analysis, the screen outlines, the data statements and the review of an implementation, and the recipes that start
  from a design.
- Each chapter has a Chinese translation beside it, `<chapter>.zh.md`, which the Book screen shows a paragraph at a time
  under the English (`lang` en, zh or both; both by default for a Chinese locale, else English); the English files are the ones the dev agent's skills read. The
  conventions and the glossary are in `TRANSLATION.md`.

## Contents

- [Preface](Preface.md): audience, about the author, about the book
- [1. The Same Thing Every Night](The-Same-Thing-Every-Night.md): requirements versus designs, why bother with
  requirements, planning for failure and change, scaling complexity, agile methodologies, diagrams
- [2. The Story of HEMP](The-Story-of-HEMP.md): the process as a process story
- [3. Gathering Requirements](Gathering-Requirements.md): business process story, requirement statement and idea to
  incorporate, actor definition and experience story, business case, writing and reviewing
- [4. Building on Existing Systems](Building-on-Existing-Systems.md): overlap description, gap description
- [5. User Interface Design](User-Interface-Design.md): screen outline, wireframe and prototype, screen flow and menu
  structure, graphic design, design review and testing
- [6. Technical Design](Technical-Design.md): data mapping and modeling, data statement, data model, data mapping,
  initial and test data, automated process outline, system interface design
- [7. Implementation](Implementation.md): software development, quality assurance (implementation review, high level
  test scenario, low level (task) test scenario), business implementation, packaged software and marketing, ongoing
  development
- [8. Tools and Systems](Tools-and-Systems.md): what a tool should offer
- [9. Case Studies](Case-Studies.md): four projects and their lessons
- [Appendix: Examples](Examples.md): a business process story, actor definitions, an experience story, data
  statements, a data model, a screen outline, a wireframe and a screen data mapping

## The artifacts

![The HEMP artifacts, by group, with the roles that produce them and which feeds which](figures/HempArtifactDiagram.svg)

Each artifact, the section of the book about it, and its screen in Dev AIDE, under the menu item of its phase.

| Artifact | In the book | Dev AIDE screen | |
| --- | --- | --- | --- |
| The process and its artifacts | [2. The Story of HEMP](The-Story-of-HEMP.md) | [Overview](/qapps/dev/Overview) | |
| Business Case | [Business case](Gathering-Requirements.md#business-case) | [Requirements](/qapps/dev/Requirements) › [Business Case](/qapps/dev/Requirements/BusinessCase) | |
| Requirement Statement, Idea to Incorporate | [Requirement statement and idea to incorporate](Gathering-Requirements.md#requirement-statement-and-idea-to-incorporate) | [Requirements](/qapps/dev/Requirements) › [Requirement Statement](/qapps/dev/Requirements/Statements) | |
| Process Story | [Business process story](Gathering-Requirements.md#business-process-story), [Writing and reviewing: the how](Gathering-Requirements.md#writing-and-reviewing-the-how) | [Requirements](/qapps/dev/Requirements) › [Process Story](/qapps/dev/Requirements/Stories) | |
| Actor Definition | [Actor definition and experience story](Gathering-Requirements.md#actor-definition-and-experience-story) | [Requirements](/qapps/dev/Requirements) › [Actor Definition](/qapps/dev/Requirements/Actors) | |
| Experience Story | [Actor definition and experience story](Gathering-Requirements.md#actor-definition-and-experience-story) | [Requirements](/qapps/dev/Requirements) › [Experience Story](/qapps/dev/Requirements/Experience) | |
| Overlap Description | [Overlap description](Building-on-Existing-Systems.md#overlap-description) | [Existing System](/qapps/dev/ExistingSystem) › [Overlaps and Gaps](/qapps/dev/ExistingSystem/Analysis) | |
| Gap Description | [Gap description](Building-on-Existing-Systems.md#gap-description) | [Existing System](/qapps/dev/ExistingSystem) › [Overlaps and Gaps](/qapps/dev/ExistingSystem/Analysis) | |
| Screen Outline | [Screen outline](User-Interface-Design.md#screen-outline) | [User Interface Design](/qapps/dev/UiDesign) › [Screen Outline](/qapps/dev/UiDesign/Outlines) | |
| Functional Wireframe | [Wireframe and prototype](User-Interface-Design.md#wireframe-and-prototype) | [User Interface Design](/qapps/dev/UiDesign) › [Screen Outline](/qapps/dev/UiDesign/Outlines) | |
| Screen Flow Diagram | [Screen flow and menu structure](User-Interface-Design.md#screen-flow-and-menu-structure) | [User Interface Design](/qapps/dev/UiDesign) › [Screen Flow Diagram](/qapps/dev/UiDesign/Flow) | |
| Graphic Design | [Graphic design](User-Interface-Design.md#graphic-design) | [User Interface Design](/qapps/dev/UiDesign) › [Graphic Design](/qapps/dev/UiDesign/GraphicDesign) | |
| Data Statement | [Data statement](Technical-Design.md#data-statement) | [Technical Design](/qapps/dev/TechnicalDesign) › [Data Statement](/qapps/dev/TechnicalDesign/DataStatements) | |
| Data Model | [Data model](Technical-Design.md#data-model) | [Technical Design](/qapps/dev/TechnicalDesign) › [Data Model](/qapps/dev/TechnicalDesign/DataModel) | |
| Data Mapping | [Data mapping](Technical-Design.md#data-mapping) | [Technical Design](/qapps/dev/TechnicalDesign) › [Data Mapping](/qapps/dev/TechnicalDesign/DataMapping) | |
| Initial Data | [Initial and test data](Technical-Design.md#initial-and-test-data) | [Technical Design](/qapps/dev/TechnicalDesign) › [Initial Data](/qapps/dev/TechnicalDesign/InitialData) | |
| Process Outline | [Automated process outline](Technical-Design.md#automated-process-outline) | [Technical Design](/qapps/dev/TechnicalDesign) › [Process Outline](/qapps/dev/TechnicalDesign/ProcessOutlines) | |
| System Interface | [System interface design](Technical-Design.md#system-interface-design) | [Technical Design](/qapps/dev/TechnicalDesign) › [System Interface](/qapps/dev/TechnicalDesign/SystemInterfaces) | |
| Screen | [Software development](Implementation.md#software-development) | [Implementation](/qapps/dev/Implementation) › [Screen](/qapps/dev/Implementation/Screens) | |
| Service & API | [Software development](Implementation.md#software-development) | [Implementation](/qapps/dev/Implementation) › [Service & API](/qapps/dev/Implementation/Services) | |
| High Level Test Scenario | [High level test scenario](Implementation.md#high-level-test-scenario) | [Review](/qapps/dev/Review) › [Test Scenario](/qapps/dev/Review/TestScenarios) | |
| Low Level (Task) Test Scenario | [Low level (task) test scenario](Implementation.md#low-level-task-test-scenario) | [Review](/qapps/dev/Review) › [Test Scenario](/qapps/dev/Review/TestScenarios?at=specs) | |
| Implementation Review (Dev AIDE's: the record of the sixth activity) | [Implementation review](Implementation.md#implementation-review), [2. The Story of HEMP](The-Story-of-HEMP.md) | [Review](/qapps/dev/Review) › [Implementation Review](/qapps/dev/Review/Implementation) | |
| End User Documentation | [Business implementation](Implementation.md#business-implementation) | [Implementation](/qapps/dev/Implementation) › [End User Documentation](/qapps/dev/Implementation/Documentation) | |
| Deployment and Migration Plan | [Business implementation](Implementation.md#business-implementation) | [Implementation](/qapps/dev/Implementation) › [Deployment and Migration Plan](/qapps/dev/Implementation/Deployment) | |
| Board (Dev AIDE's: a drawing kept with the designs), layout sketch | [Wireframe and prototype](User-Interface-Design.md#wireframe-and-prototype) | [Boards](/qapps/dev/Boards) › [Boards](/qapps/dev/Boards/List) | |
| The tools | [8. Tools and Systems](Tools-and-Systems.md) | [Workspace](/qapps/dev/Workspace), [Repositories](/qapps/dev/Repositories), [Artifacts](/qapps/dev/Artifacts), [Tasks](/qapps/dev/Tasks), [Settings](/qapps/dev/Settings) | |
