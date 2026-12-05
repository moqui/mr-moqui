# 6. Technical Design

A good technical design is the first step to high quality and efficient implementation. It allows more senior system
architects and developers to guide the course of implementation without doing all the development work themselves.

After years of trying both I still believe that the ideal way to develop software is with a small group of expert
developers, but this approach is rarely chosen or feasible in the real world for a variety of real and imagined reasons.
The reality is that most development is outsourced and off-shored, and often to people who are adequately knowledgeable
and capable but with little experience relevant to the current project and, if applicable, existing systems. Splitting
work this way is also helpful for training and mentoring less experienced developers.

Dividing labor does cause some inefficiency because it takes time for the architect or senior developer to write up
technical designs with enough detail for the developer to understand, and it takes time for the developer to work
through those details (duplicating knowledge already in the architect’s head), and time for both to discuss details and
make sure they are communicated and understood correctly.

It is more difficult for architects and senior developers to work with technical details at this level and get
everything correct when they are not writing the actual code. The process of coding is where the rubber hits the road
and vagueness surfaces. Even the best architects and senior developers miss details when working at this level. This
isn’t ultimately an issue as developers writing code will run into problems and need to resolve them with the architect.
While it is more difficult and inefficient, it does get multiple people looking at the same details and that helps vet
and improve them.

The HEMP technical design artifacts include:

- data statement
- data model
- data mapping
- initial and test data
- automated process outline
- system interface design

The artifacts in this chapter are designed to represent the most important information for a consistent and high quality
implementation without excessive busywork or redundancy (which is the foundation of inconsistency).

## Data mapping and modeling

Whatever happens during the day at the end of the day all that matters is data and what that data means. On a larger
time scale systems and business processes change. On a smaller time scale transactions begin and end, only lasting a
short time. What remains between across all of this is data.

The structure and meaning of data, be it in a relational, object, or other model, determines much of the structure and
function of application code. Code and related implementation artifacts are in essence a representation of the meaning
of the data they work with.

If a data model is clean, and the meanings of model elements are used consistently, the entire system from user and
system interfaces to automated processes and reports will be cleaner, easier to write, and less costly to maintain.

If you are using a data model from an existing system your options are limited for improving it, and even if it is not
ideal it is better to reuse it as much as possible rather than creating redundant data structures.

If you are building a system from scratch the idea of a universal data model may be helpful. This idea has been around
for a while and a logical universal data model was developed by a few people and refined and published by Len Silverston
in his 3 volume series <u>The Data Model Resource Book, Revised Edition</u>. The physical data models in the open source
ERP projects I have worked on are based in this logical universal data model, and it is also used in a number of custom
systems in organizations small and large around the world.

When building or extending a data model these logical elements are useful. They are normalized for minimal redundancy
and map cleanly to real world business concepts. This makes them easy to map to the data elements described (or implied)
in business process stories and other requirements.

### Data statement

Data statements are an artifact to bridge the gap between abstract data concepts described or implied in requirements
and a physical data model.

The idea of a data statement comes from Object Role Modeling (the other ORM), a conceptual data modeling methodology by
Dr. Terry Halpin. For more information see [http://www.orm.net](http://www.orm.net/).

Each data statement is a sentence easily understandable by technical and nontechnical stakeholders. To be meaningful and
easily mappable to a physical data model, data statements need to follow a specific structure. ORM includes a way to
diagram data statements, but it is often easier to work with a large number of them in plain text form.

A data statement sentence always has a subject, verb, and object. Any verb can be used as long as it describes the
relationship between the subject and object. The subjects and objects are data concepts that could eventually be tables,
columns, classes, entities, fields, etc. When initially writing data statements don’t worry about that, just document
the data relationships and then decide on the physical representation based on them.

Some verbs you will use a lot include “has”, “uses”, “is”, and “consists of”, but again you can use any verb that
describes how the data concepts relate. Some examples of data statements include:

- Person is a Party.
- Organization is a Party.
- Party has zero to many Contact Mechanisms.
- Postal Address is a Contact Mechanism.
- Telecom Number is a Contact Mechanism.
- Postal Address has one or more address lines.
- Postal Address has a city.
- Postal Address optionally has a country.
- Postal Address has a postal code.

These data statements are a partial set of statements describing the Party and Contact Mechanism logical data models
from <u>The Data Model Resource Book</u> mentioned earlier.

The data concepts for data statements come from requirements, mostly the business process story. Any activity where an
actor records or reviews information is an explicit description of one or more data concepts. Many data concepts come
from things implied by activities and require a small mental leap to identify. The general idea is simple: write data
statements for every bit if information that needs to be recorded or reviewed as part of each activity.

Initially organize data statements by the flow of the business process story. Once that is done reorganize the data
statements to group them by data concepts, especially higher level concepts that will become tables, entities, or
classes.

With the statements organized by concept, map as many as possible to an existing data structure, but don’t force matches
where concepts don’t align. For example, a product is not a web page, even if they have a few data concepts in common
such as association, hierarchy, and content. For data statements that can’t be mapped to existing data structures,
create a new data model.

Using this approach you will produce a general data model. Additions to the data model are likely based on user
interface designs, automated process outlines, and system interface designs. All of these are based on the business
process stories and other requirements, so differences should be limited to minor details and not high level data
concepts. Either way, data mappings for each of these artifacts need to be done and all details will be fleshed out.

### Data model

The logical or conceptual aspects of a data model are best documented using data statements. The physical data model may
be relational, object-oriented, or even document-oriented for structured documents such as JSON and XML.

While diagrams and descriptive documents may be helpful for doing data modeling and for users of the data model, the
representation in data structure definitions (or other system usable artifacts) are usually sufficient. The creator has
a technical background as do others who need to understand it. Less technical stakeholders will normally work with
logical and conceptual data models represented by more easily understandable data statements.

The artifacts used to represent data models depend on the tools you will be using to implement the system. This may
include XML entity definitions, SQL create table statements (DDL), class or interface code, XML schemas, or whatever
your tools dictate.

### Data mapping

Data mapping is a simple field level mapping between a design artifact and a physical data model. Mappings should be
done for:

- user interfaces
- system interfaces
- automated processes

These are separate from the mappings done between data statements and the physical data model, which are an inherent
part of data statements and the process to create a physical data model from them.

While data mappings can be represented in different forms, a plain table with a column for the name of the field in the
design artifact and a column for the physical data element it maps to is simple and sufficient.

Many screens, reports, system interfaces, and so on involve more than one high level data structure (entity, table,
class, document, etc). In these cases a little more information is needed to make sure things are implemented as
desired. The relationship between the data structures needs to be defined in the mapping in terms of what you start with
for the artifact and how you get from there to each other data structure that a field maps to.

For example when using relational entities or database tables you may have a screen with one or more ID values used to
look up a record, or data for tabular output. Along with the actual field and the entity it is part of, describe the
joins or additional queries needed to get from the main entity to that entity, and the key mappings needed to get from
one entity to the next. When more complex queries are needed it is helpful to describe the query structure outside the
data mapping table instead of trying to fit it inline.

Data mapping details make efforts easier for everyone involved with implementation. Using data mapping details
developers know where to put data and where to get it from. QA engineers know where to look for data after it has been
submitted to the system to validate that the right data gets to the right place, and for output that the data displayed
matches what is persisted. System architects and senior developers, whether they worked on the data mapping, can review
code and the behavior of the system against it.

### Initial and test data

Initial data includes seed data that code relies on and is maintained with code, and configuration data that may change
over time but at least represents the initial state planned for test and production deployment.

Test data demonstrates how the data model is used and acts as a further specification beyond the meta data of the data
model. It is also useful for manual and automated tests written by developers and QA engineers.

The data should be maintained in files that can be easily loaded into the system in development, test, and (as
applicable) production environments. These files will be manually created and maintained, so should be in some format
that both humans and the system can work with such as XML, CSV, or SQL files.

The system will eventually run on migrated data, but during system design and implementation something is needed to
demonstrate the intended model and use for testing. The manually created initial and test data establishes patterns that
will be used for migrated data.

## Automated process outline

Automated processes are based on activities in the business process story that the organization needs to handle
automatically. The process may be triggered by a time-based event or by a user action, and the trigger should be
described along with the process outline.

The outline itself is simply pseudo code describing what the system does. Make it as elaborate as you want, keeping in
mind that if you go into too much detail you might as well write the code itself. Get the general idea and details
important to the business documented, and let the developer do the rest.

## System interface design

Just like user interfaces, interfaces to other systems need a design. If a specification is dictated by the other system
the architect’s job is limited to data mappings and mappings to internal APIs or services.

If the system interface is a new one to be offered by the system then the architect designs the format for data coming
into the system and going out of it, and communication protocols and such for how the data is transported.

The technical details of system interfaces vary widely and with them the best way to represent those details. If system
representations of the interface (XML Schema, etc) are applicable include those in the design along with a description
of document elements to accompany the mappings to internal system elements.

For new system interfaces this document will be used by developers working on this system and developers working on the
other system(s). Make it sufficiently detailed and clear that a developer can build to it with minimal support. This is
especially true if the system interface is offered to a number of partners or customers; more effort in documentation
now will save effort in support and issue resolution later.
