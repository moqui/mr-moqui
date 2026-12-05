# 5. User Interface Design

The primary purposes of user interface design are:

- show **how** activities from business process stories involving human actors will be done
- represent the UI in a way that expert users, other prospective users, and stakeholders can understand and validate it
- provide information to developers to build what is intended by designers and understood by users

The aspects of a user interface are the functional and the visual (graphic). Most of what is specified in each is
independent of the other, but eventually the functional and graphic designs must come together for the development of
the UI.

The most basic artifact describing a functional UI design is a screen outline. This simple document is organized by
areas of the screen and describes each label, form, image, etc and the user interactions and system responses applicable
to each.

To complement the screen outline a functional wireframe visually shows the layout of each screen. Details mainly live in
the screen outline as the descriptive text that the diagram is based on, but you can help communicate how the screen
should function with multiple wireframes showing different screen states and description bubbles on the wireframe.

If implementation tools used for the project include a rapid prototyping ability these can be used for partly functional
prototypes instead of wireframes.

As screens are designed it is helpful to document the flow between screens in the application using a screen flow
diagram. Where applicable also specify where they go in a menu structure outline.

The visual or graphic design can start out as a style guide independent of the functional design. As screen designs are
finalized all or selected screens can be worked up using the style guide to produce images that demonstrate the applied
graphic design.

Each part of the design should be reviewed and “tested” by expert users and as needed by other prospective users as
well, especially for screens designed for users such as customers that will use them infrequently and without training.

## Screen outline

The structure of a screen outline should verbally mirror the visual structure of a screen. Beginning with a text screen
outline makes it easier to brainstorm and move things around as the design takes shape.

Rough wireframes showing sections of the screen might be useful for more complicated screens, but avoid showing too much
detail, like actual form fields and such, until the outline is mostly complete. When you do get to the functional
wireframes or prototypes changes may be needed, but they should be fewer and simpler if the general idea of the screen
has been thought through in advance and documented in a screen outline.

Under the top level outline items (representing screen sections) you’ll have a list of what goes in each section. This
would include labels, images, links, buttons, forms, data tables, and so on.

Under each of these screen elements include details about what is displayed, the user interactions possible, and in
general terms what the system does when the user interacts with it (including changes to the screen or references to
another screen displayed after).

The screen outline should be primarily functional and leave out visual and graphic elements except to reference elements
defined in the style guide such as heading levels, logo variations, different classes of text, and so on. Actual fonts,
sizes, colors, and other visual aspects should be left to the style guide.

To avoid redundancy write separate outlines for shared sections of screens like headers, footers, menus, and side bars.
If the application is structured in a hierarchy, usually mirroring the **menu structure**, then outline that structure
separately and reference shared elements in it that are used at each level of the hierarchy. For example reference
headers at the top level, tab-set names above the tabs listed in the hierarchy, etc.

Just like in gap and overlap descriptions each element in screen outlines should link to the activities in the business
process story they are based on. Also add reverse links from the business process story to the screen outlines sections
for easier future reference and to make it easier to keep screens updated as stories change and stories updated if a
business activity is changed or clarified.

## Wireframe and prototype

A functional wireframe represents the layout of a screen in a way that is difficult with only text in a screen outline.
The two are complementary.

For screens with a simple layout a wireframe may not be necessary because the details in the screen outline are
sufficient. The opposite is not true, a wireframe without a screen outline doesn’t have enough information to be
understood alone; it needs the details in the screen outline.

Some people think more visually than verbally so wireframes are easier to understand. If you are having trouble with key
stakeholders or expert users not reading the screen outlines, similar details can be included in wireframes using
comment bubbles and various wireframes for the same screen showing how it looks as each activity in the corresponding
business process story is done.

Another purpose for wireframes is to use as a visual aid when role playing to review and “test” a user interface design.
For this reason you may want to create wireframes for all screens, even the screens with a simple layout. Also for this
reason you may need wireframes for screens in different states to match the activities in the business process story
that will be used to evaluate the design.

There are many tools for creating wireframes, and almost any will do. A whiteboard or paper can even work well, just
take a picture of them to create a digital copy that is easier to share and store along with other artifacts.

If the tools you are using to build the actual software provide a way to quickly create screens these work well as
wireframes and may give you a head start on development. One downside to this approach is that user interface designers
may have a hard time using the tools. It is common to go through multiple rounds of design and make many changes to
wireframes during the process, so the UI designer needs to be able to modify them easily.

**In Dev AIDE, a layout sketch.** While the layout of a screen is still open, a sketch on a board helps to work it out
and to show it to others. In [Boards](/qapps/dev/Boards/List), Draw sketch on a Screen Outline opens a board beside the
outline, `hemp/outline/<Screen>.excalidraw` (`<Screen>-2.excalidraw` for a second state), with a frame for each section
of the outline in its order and a shape from the wireframe library for each element, a button, field, form or table,
labelled with the element's label and linked to it. Draw on it freely; the first Save writes the file. Draw sketch on an outline that has a sketch never draws it again: Add what it lacks adds a shape for each
element no shape links to yet. Link to on any shape links it to an element, an activity or an entity, service or screen,
and selecting a linked shape shows what it names with Open. A sketch is a working drawing, not the functional
wireframe: once the general idea of the screen is settled, the prototype screen made from the outline is the wireframe
to review, and the sketch stays as the record of how the layout was worked out. The wireframe of the appendix, converted
from its original drawing, is the example component's sketch of its outline, each shape linked to its element.

## Screen flow and menu structure

As the number of screens in an application and system grows it is difficult to keep track of how they all fit together
without a little help.

A screen flow diagram shows how the user moves from one screen to another as they interact with each. Each screen is a
node in the diagram and lines going out of the screen represent transitions triggered by links, buttons, form
submissions, and so on.

A transition represents a move from one screen to another and may also represent logic executed along the way. When the
target screen is selected based on the results of that logic add a decision node along the transition line with the
various targets splitting from it.

Each screen node should have the name of the screen, and each transition between nodes a short name based on either what
the user did to trigger the transition or on what is done when that transition is followed.

All the information in the screen flow diagram comes from the screen outlines but is somewhat buried in the text making
it more difficult to see how the user moves between screens, all the ways a user can get to a screen, and all the
possible targets when transitioning out of a screen.

For larger systems split the diagram into one per application. Transitions between screens that cross applications can
go to a simple label representing an external reference to the target screen instead of trying to directly include all
diagrams in a large one.

## Graphic design

Graphic design can add flavor, comfort, and even excitement to a software application. Good graphic design gives users a
feeling that they are working with quality software, regardless of whether true.

It is similar to signals of quality in automobiles like low noise and perceptible vibration, and recognizable quality
materials in trim and finish. Low noise and vibration don’t necessarily mean the underlying frame and engine components
are high quality, and are engineered separately and implemented with additional hardware. Still, the user perception is
the same and very important for the vehicle to be perceived as high quality.

Graphic design also communicates to users what they should expect from an application and what sort of organization it
represents. This is true for internal users but most important for external ones.

As important as graphic design is, it should not be mistaken for functional design and good graphic design paired with
poor functional design will come across transparently shallow. Don’t have graphic design headline the show, even if the
organization is in a fashionable vertical. Also don’t have artists or graphic design focused firms work on functional
design. It is important that experts in each realm work together to produce the necessary complementary aspects of a
high quality result.

The most basic part of the graphic design is a style guide. If an organization already has one it can be used. If one
does not yet exist at least a basic one should be created to document colors, font faces and sizes, logos and other
images, and so on.

Along with the normal elements of a style guide for building software include other information such as white space
guidelines, shapes and colors for borders, look of buttons and links and form fields, and other common elements of
screens.

Once these general graphic design elements are in place and at least some early functional wireframes are available the
application of the style guide can be demonstrated with mockups based on both. Mockups show the applied graphic design
and should be reviewed along with the general style guide to make sure relevant stakeholders understand just how things
will look once the user interface is implemented.

## Design review and testing

Creative genius for both functional and graphic designers is necessary for a good design, but not sufficient. Expert
users and others who participate in requirements and designs naturally review them as part of the process, and important
stakeholders should be explicitly included in this. In addition it is helpful to have prospective end users review and
“test” the designs.

When reviewing and testing designs keep the intended use in mind. Will each application be used by people trained to use
it and who use it frequently? If so don’t focus on first impressions, dig in a little more and focus on how efficiently
they can perform business activities. Will each application be used by people who are not trained and will use it
infrequently? If so first impressions and cold use are important and should be thoroughly tested.

The most common form of user testing is done when applications, or at least functional prototypes of them, are complete
and usable. Tools such as eye tracking and video recording of both user and screen offer a good understanding of how
people understand and respond to user interfaces. These are mostly useful for evaluating first impressions and cold
(untrained) use and are important for public-facing applications and web sites. While these can be done in-house hiring
one of the many good specialized firms is a good idea as they not only offer equipment and experience but also a fresh
point of view.

The downsides to this form of user testing are that it is only really possible late in the design and development
process, and it leads to unhelpful and even counterproductive feedback for applications where users are trained and will
use them frequently.

To get some design feedback early on use role playing with visual aids such as wireframes or semi-functional prototypes.
A UI designer plays the role of the system and holds the wireframe or controls the prototype. A user, starting with an
expert user and later moving to other prospective users, plays their role and a verbal interchange ensues. It is good to
have a third party observe and take notes as the people playing roles will be focused on other things.

The user describes what they do (without prompting) to use the UI design to accomplish business activities documented in
business process stories. The UI designer playing the role of the system responds verbally with how the system responds
to the user action. Both refer to wireframes and other visual aids as needed to make the communication easier and more
clear.

**In Dev AIDE.** Open a story as a board, in [Boards](/qapps/dev/Boards/List), draws a business process story as a flow
on a board, a lane for each actor and each activity a shape linked to it, for the review to mark up. It is a copy for
discussion, saved under `hemp/board/`: the story is still edited in its rows, and Regenerate draws the flow again from
the story after it changes, leaving the marks made outside it.

If the application being tested is one where training and frequent use is expected, the UI designer should begin with a
summary of how the system is intended to be used. If end-user documentation has been written or if overlap descriptions
are available use them as applicable. After training go through a few rounds of role playing before asking the user for
comments or having a third party write an evaluation of the application.

During review and testing of the design changes to the design are likely and should be done across all design artifacts
being used (screen outline, wireframes, screen flow and menus, and graphical design).

Some issues may come up involving inadequate or incorrect requirements. In these cases begin by updating requirements in
business process stories and if applicable user experience stories, actor definitions, and requirement statements. Once
those are updated make corresponding changes to the UI design artifacts.

Whatever the nature of the change don’t just discuss it and move on, be sure to go back through the review and testing
process again for changed screens and related screens as needed.

Once designs are completed the work of the UI designer is done and the work transitions to architects and developers,
starting with technical design.
