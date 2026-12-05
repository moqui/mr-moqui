# HEMP

(Holistic Enterprise Mechanization Process)

An agile approach to analysis and design

David E. Jones

© 2013 David E. Jones

All Rights Reserved

Revision 1.0

The opinions and views expressed herein belong solely to the author and do not necessarily represent the opinions or
views of any publisher or distributor of this book. Permission for the use of sources, graphics, and photos is solely
the responsibility of the author.

For permission to use any part of this work, please send an email to the author at:
[dej@dejc.com](mailto:dej@dejc.com?subject=)

ISBN-13: 978-1484184226

ISBN-10: 148418422X

**Useful web resources**

Author’s consulting web site:

[http://www.DEJC.com](http://www.dejc.com/)

Author’s LinkedIn profile:

[http://www.linkedin.com/in/jonesde](http://www.linkedin.com/in/jonesde)

Author’s original open source ERP project Apache OFBiz aka The Open For Business Project:

[http://ofbiz.apache.org](http://ofbiz.apache.org/)

Author’s new open source projects Moqui Framework and Mantle Business Artifacts:

[http://www.moqui.org](http://www.moqui.org/)

Author’s GitHub page:

[https://github.com/jonesde](https://github.com/jonesde)

The HiveMind PM application mentioned in the book:

[https://github.com/jonesde/HiveMind](https://github.com/jonesde/HiveMind)

# Preface

## Audience

HEMP is for people who create software, especially software used to automate and manage business operations and general
activities that involve multiple people and systems. This includes those who play the roles of expert user, business
analyst, user interface designer, system architect, software developer, and quality assurance technician.

Some principles and practices apply to building hardware and machines, but are really meant for effectively handling the
complex processes and activities that are the domain of modern enterprise software.

## About the Author

I started my career doing software development, soon getting into packaged and custom enterprise software. I founded The
Open For Business Project (now Apache OFBiz) in 2001. OFBiz is an open source business automation suite (eCommerce, ERP,
CRM, MRP, etc) designed for easy customization and used primarily for custom internal use systems and as a foundation
for commercial derivative works.

In 2010 I started a series of open source projects that are the next generation of the ideas and patterns introduced in
OFBiz. These projects include Moqui Framework and Mantle Business Artifacts which together are a foundation for a
variety of implicitly integrated open source and commercial enterprise automation software.

These free software projects are funded mostly through consulting work to customize and extend them. Along the way I
have consulted on around 120 projects, including involvement with around 20 from beginning to end and participating in
every step along the way. While I have a technical background, from the beginning of my career it was painfully
transparent how often technical solutions were requested and unsuccessfully attempted for solving business and
management problems.

My meanderings in the world of analysis and design were pushed along by various projects with a total lack of analysts
and designers involved, and by unclear, incorrect, and frequently changing designs that never did what the business
users needed and wanted. Sometimes even worse was a myopic vision of an organization constrained by an existing system,
making a separation of requirements and designs impossible.

The result of inadequate requirements and designs is predictable frustration for both business users and developers,
budget and schedule overruns, and even cancelled or abandoned projects. After participating in many such projects, when
I started to take the helm I knew something had to be done differently and that solutions from the traditional business
analysis and software design world were complex and feckless.

The principles and practices described in this book are based on my consulting work, including a number of projects
using HEMP itself. I originally put these ideas together and started using the term HEMP in 2007 while leading the
analysis group in an OFBiz-focused consulting firm. HEMP has now contributed to the success of a number of custom
software projects, and helped mitigate issues on others where it was applied either partially or late in the process.

## About the Book

This book presents specific practices and tools for gathering and organizing requirements, producing designs based on
requirements, developing software based on designs, and then making sure software implements the designs and the designs
satisfy the requirements.

This book is a rewrite with improvements to HEMP as originally presented in the <u>HEMP *light*</u>, <u>HEMP
Complete</u>, and <u>HEMP Best Practices</u> documents. While the general ideas are the same, recommendations about who
should do what and how are slightly different.

Compared to the original documents, this book focuses more on business process stories and eliminates the recommendation
to produce use case documents based on process stories (even on very large projects these have only limited utility).
This book is also development tool and existing system agnostic so it does not mention OFBiz-specific development
artifacts or practices as earlier works did.

> The term “artifact” is used in this book in its broadest sense as something created by a human as part of analysis,
> design, and implementation efforts. An artifact may be a document, diagram, or machine readable information such as
> code and data.

While there are various tools and artifacts presented in this book, the primary artifact is the **business process
story**. This artifact documents the actors and actions of every business activity and structures them around the
progression from one activity to the next. Business process stories are created primarily by business analysts working
with expert users, and are ultimately used by everyone involved with creating and using the software.

HEMP is about high quality results. So many software projects, especially in enterprise software, devolve into
mediocrity as the people involved struggle to respond to what seems like constantly changing suggestions and demands
from stakeholders.

With good engagement early in the process and efficient artifacts to facilitate effective communication this can be
avoided. More than that, the experience can be satisfying for all involved as the result takes shape through
collaboration in a quality form more comprehensive than the best and most complete anyone involved anticipated.

Whatever your role in a project, I recommend reading through the entire book and then refer to relevant chapters the
first few times you work on each artifact. If you get bogged down along the way read Chapter 9 (Case Studies) for a
little motivation and perspective.

The book is designed to be consumable in a couple of hours and to be easily referenced later on when you need a reminder
of how to do particular things and what to keep in mind as you do.

This edition is a re-release of revision 1.0 (2013) by its author, under the terms of the MR Moqui repository it is
kept in (CC0 1.0). It is released with MR Moqui, as part of Dev AIDE, and its release is MR Moqui's version. It is
corrected and improved as the work shows the need, and as Dev AIDE gains its HEMP screens each chapter will say how its
step is done there: the screen, the file under a component's `hemp/` directory and the links to write. The printed
edition remains as it was; what has changed since is listed in the [README](README.md).
