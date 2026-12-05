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
