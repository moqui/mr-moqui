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

Dev AIDE shows it in its Book ([/qapps/dev/Book](/qapps/dev/Book) on a dev instance). As Dev AIDE gains a screen for
each HEMP artifact, the chapter about that artifact will say how its step is done there, so that the book is the guide
to those screens and the reference the dev agent's skills will cite.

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
- [7. Implementation](Implementation.md): software development, quality assurance, business implementation, packaged
  software and marketing, ongoing development
- [8. Tools and Systems](Tools-and-Systems.md): what a tool should offer
- [9. Case Studies](Case-Studies.md): four projects and their lessons
- [Appendix: Examples](Examples.md): a business process story, actor definitions, an experience story, data
  statements, a data model, a screen outline, a wireframe and a screen data mapping

## The artifacts

![The HEMP artifacts, by group, with the roles that produce them and which feeds which](figures/HempArtifactDiagram.svg)

Each artifact, the section of the book about it, and its screen in Dev AIDE. A screen marked planned is in
the repository's plan, `plans/Dev-HEMP.md` §4, and not built yet.

| Artifact | In the book | Dev AIDE screen | |
| --- | --- | --- | --- |
| The process and its artifacts | [2. The Story of HEMP](The-Story-of-HEMP.md) | [Overview](/qapps/dev/Overview) | planned |
| Business Case | [Business case](Gathering-Requirements.md#business-case) | [Requirements › Business Case](/qapps/dev/Requirements/BusinessCase) | planned |
| Requirement Statement, Idea to Incorporate | [Requirement statement and idea to incorporate](Gathering-Requirements.md#requirement-statement-and-idea-to-incorporate) | [Requirements › Requirement Statement](/qapps/dev/Requirements/Statements) | planned |
| Process Story | [Business process story](Gathering-Requirements.md#business-process-story), [Writing and reviewing: the how](Gathering-Requirements.md#writing-and-reviewing-the-how) | [Requirements › Process Story](/qapps/dev/Requirements/Stories) | planned |
| Actor Definition | [Actor definition and experience story](Gathering-Requirements.md#actor-definition-and-experience-story) | [Requirements › Actor Definition](/qapps/dev/Requirements/Actors) | planned |
| Experience Story | [Actor definition and experience story](Gathering-Requirements.md#actor-definition-and-experience-story) | [Requirements › Experience Story](/qapps/dev/Requirements/Experience) | planned |
| Overlap Description | [Overlap description](Building-on-Existing-Systems.md#overlap-description) | [Existing System](/qapps/dev/ExistingSystem) | planned |
| Gap Description | [Gap description](Building-on-Existing-Systems.md#gap-description) | [Existing System](/qapps/dev/ExistingSystem) | planned |
| Screen Outline | [Screen outline](User-Interface-Design.md#screen-outline) | [User Interface Design › Screen Outline](/qapps/dev/UiDesign/Outlines) | planned |
| Functional Wireframe | [Wireframe and prototype](User-Interface-Design.md#wireframe-and-prototype) | [User Interface Design › Screen Outline](/qapps/dev/UiDesign/Outlines) | planned |
| Screen Flow Diagram | [Screen flow and menu structure](User-Interface-Design.md#screen-flow-and-menu-structure) | [User Interface Design › Screen Flow Diagram](/qapps/dev/UiDesign/Flow) | planned |
| Graphic Design | [Graphic design](User-Interface-Design.md#graphic-design) | none | later |
| Data Statement | [Data statement](Technical-Design.md#data-statement) | [Technical Design › Data Statement](/qapps/dev/TechnicalDesign/DataStatements) | planned |
| Data Model | [Data model](Technical-Design.md#data-model) | [Technical Design › Data Model](/qapps/dev/TechnicalDesign/DataModel), today [Entities](/qapps/dev/Entities) | planned |
| Data Mapping | [Data mapping](Technical-Design.md#data-mapping) | [Technical Design › Data Mapping](/qapps/dev/TechnicalDesign/DataMapping) | planned |
| Initial Data | [Initial and test data](Technical-Design.md#initial-and-test-data) | [Technical Design › Initial Data](/qapps/dev/TechnicalDesign/InitialData), today [Data](/qapps/dev/Data) | planned |
| Process Outline | [Automated process outline](Technical-Design.md#automated-process-outline) | [Technical Design › Process Outline](/qapps/dev/TechnicalDesign/ProcessOutlines) | planned |
| System Interface | [System interface design](Technical-Design.md#system-interface-design) | [Technical Design › System Interface](/qapps/dev/TechnicalDesign/SystemInterfaces) | planned |
| Screen | [Software development](Implementation.md#software-development) | [Implementation › Screen](/qapps/dev/Implementation/Screens), today [Screens](/qapps/dev/Screens) | planned |
| Service & API | [Software development](Implementation.md#software-development) | [Implementation › Service & API](/qapps/dev/Implementation/Services), today [Services](/qapps/dev/Services) | planned |
| High Level Test Scenario | [Quality assurance](Implementation.md#quality-assurance) | [Review › Test Scenario](/qapps/dev/Review/TestScenarios) | planned |
| Low Level (Task) Test Scenario | [Quality assurance](Implementation.md#quality-assurance) | [Review › Test Scenario](/qapps/dev/Review/TestScenarios) | planned |
| Implementation Review | [2. The Story of HEMP](The-Story-of-HEMP.md), its sixth activity | [Review › Implementation Review](/qapps/dev/Review/Implementation) | planned |
| End User Documentation, Deployment and Migration Plan | [Business implementation](Implementation.md#business-implementation) | none | later |
| Board (Dev AIDE's: a drawing kept with the designs) | | [Boards](/qapps/dev/Boards) | planned |
| The tools | [8. Tools and Systems](Tools-and-Systems.md) | [Workspace](/qapps/dev/Workspace), [Artifacts](/qapps/dev/Artifacts), [Tasks](/qapps/dev/Tasks) | |
