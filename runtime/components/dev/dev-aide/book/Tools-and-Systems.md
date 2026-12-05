# 8. Tools and Systems

We have covered the various requirement and design artifacts, the roles involved with producing and consuming them, and
the process for doing so. A question looms: where should all of this information go?

> Another benefit of the goal of keeping things simple is that the tools and systems required for managing HEMP
> artifacts can be simple as well.

There is no need for the common requirement and design software that has become so complex and expensive over decades of
new methodologies with innumerable diagrams. These software packages often cost thousands of dollars per user and
ultimately serve to increase complexity without material returns in efficiency or effectiveness.

The most useful tool for storage and organization of HEMP artifacts is a simple shared document repository like a wiki.
To be effective there are a few features needed in such a document repository:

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

Simple web servers with HTML documents support the most important of these features, but there are many wiki systems
that do a better job and are easier to use:

- Confluence from Atlassian is a good example of an effective commercial enterprise wiki
- Apache Bloodhound (based on Trac) is a good open source alternative that also includes project management
- HiveMind PM based on the Moqui Framework and Mantle Business Artifacts (these are open source projects that I am
  involved with) is another open source option with wiki, project management, request tracking, invoicing, etc

While HEMP minimizes the use of diagrams, some diagrams are still useful including wireframes, which are a specialized
type of diagram. There are hosted or desktop tools such as Balsamiq and Gliffy that are sufficient for these, and
desktop applications like OmniGraffle and Visio are useful as well. The choice for an application depends on team
preferences and experience, especially for UI designers who will be the primary users of these tools.

Finally it is helpful to have some sort of project management system for tasks and requests. This software should also
be an online system easily accessible by everyone involved with the project. This is very important for the actual
software development, but also useful for managing the requirement gathering and design efforts.

Along with Confluence as an enterprise wiki, Atlassian offers a tool called Jira that can meet this need. The Apache
Bloodhound and HiveMind PM applications are combined wiki and project manager applications designed just for these sorts
of projects. There are dozens of other good open source and commercial options as well.

Other development tools such as a development environment (IDE) and code repository are critical for software projects.
A single hosted code repository is vital, even if developers involved are spread across multiple internal and external
organizations. Development tools are a little more flexible and will vary based on technologies used in the system
architecture and developer preferences.

The code repository you decide on will also depend on developer preferences and experience. Subversion is a solid and
flexible tool but lacks features for easy vender and other branch management that alternatives such as Git and Mercurial
are designed to handle. This is especially important if you are extending an existing system, have source available for
that system, and will be making changes to it as part of your project.

If the existing software is available on GitHub it is inexpensive to use a GitHub account to host your own code and
“forks” of the existing software, and make them available to the teams working on the project.

While it is true that most developers are capable of deploying and managing these tools and applications it is a big
distraction from the higher priority work they should be doing, so this is best handled as a separate role or outsourced
altogether.

These are just some general recommendations and things to keep in mind when selecting tools for your project. There are
so many good tools available, be they open source or commercial, and available as a hosted service or deployed and
managed by your own IT personnel.
