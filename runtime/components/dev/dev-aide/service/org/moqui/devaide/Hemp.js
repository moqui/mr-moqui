/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The HEMP process as Dev AIDE's menu (plans/archive/Dev-HEMP.md §4, §6): its phases in the book's order, each with the
// high-level activity chapter 2 gives it, who does it (in words, and the roles the Overview's phase panels badge), its
// chapter of the book and its artifacts; and the Overview's groups, the artifact diagram's in the process's order, with
// the map's counts (overview); and the help link of an artifact's screen (help). An artifact's path is its screen under
// /qapps/dev; an artifact the diagram does not draw is left off the Overview. It holds no state and writes nothing.

const DEV = "/qapps/dev/"
const BOOK = DEV + "Book/"

// An artifact is [name, role that makes it, what it is, its path under /qapps/dev, whether the Overview lists it].
const PHASES = [
    {
        key: "Requirements",
        title: "Requirements",
        activity: "Business Analyst and Expert User gather and document requirements.",
        who:
            "Business Analyst, with Expert User describing the business activities; users representing an actor for " +
            "experience stories, and Expert User or other stakeholders for the business case.",
        roles: ["Business Analyst", "Expert User"],
        book: "Gathering-Requirements.md",
        artifacts: [
            [
                "Process Story",
                "Business Analyst",
                "The activities of a business process, each a sentence naming its actor and action, in the order they happen; a summary story links its high-level activities to detailed stories.",
                "Requirements/Stories",
                true
            ],
            [
                "Actor Definition",
                "Business Analyst",
                "The nature of an actor (a person, an organization, a system) with its primary roles and responsibilities.",
                "Requirements/Actors",
                true
            ],
            [
                "Requirement Statement",
                "Business Analyst",
                "A business rule or objective that is not an activity and cannot be carried by the activities of the story.",
                "Requirements/Statements",
                true
            ],
            [
                "Idea to Incorporate",
                "Business Analyst",
                "A high-level idea held until each activity it concerns carries it.",
                "Requirements/Statements",
                false
            ],
            [
                "Experience Story",
                "Business Analyst",
                "A narrative of the process from one actor's view, written with users who act as that actor.",
                "Requirements/Experience",
                true
            ],
            [
                "Business Case",
                "Expert User",
                "The organization's objectives and their effect on revenue and expenses, which the story's activities are reviewed against.",
                "Requirements/BusinessCase",
                true
            ]
        ]
    },
    {
        key: "ExistingSystem",
        title: "Existing System",
        activity: "Business Analyst documents overlaps and gaps with an existing system.",
        who: "Business Analyst. Here the existing system is the upstream components the site component extends.",
        roles: ["Business Analyst"],
        book: "Building-on-Existing-Systems.md",
        artifacts: [
            [
                "Overlap Description",
                "Business Analyst",
                "How an activity of the story is done in the existing system: its screens and services.",
                "ExistingSystem/Analysis",
                true
            ],
            [
                "Gap Description",
                "Business Analyst",
                "An activity the existing system does not support, with what it covers in part, for design and implementation.",
                "ExistingSystem/Analysis",
                true
            ]
        ]
    },
    {
        key: "UiDesign",
        title: "User Interface Design",
        activity: "UI Designer designs screens and reports.",
        who: "UI Designer; Business Analyst reviews the designs, and both walk through them with Expert User by role playing.",
        roles: ["UI Designer"],
        book: "User-Interface-Design.md",
        artifacts: [
            [
                "Screen Outline",
                "UI Designer",
                "The contents of a screen or report in words, mirroring its visual structure, with the activities it supports.",
                "UiDesign/Outlines",
                true
            ],
            [
                "Functional Wireframe",
                "UI Designer",
                "The layout of a screen: a prototype screen with sample data made from its outline, or an image drawn elsewhere.",
                "UiDesign/Outlines",
                true
            ],
            [
                "Screen Flow Diagram",
                "UI Designer",
                "The transitions between the screens of an application, drawn from the outlines.",
                "UiDesign/Flow",
                true
            ],
            [
                "Graphic Design",
                "UI Designer",
                "The look of the screens: colours, type, images and the style they follow.",
                "UiDesign/GraphicDesign",
                true
            ]
        ]
    },
    {
        key: "TechnicalDesign",
        title: "Technical Design",
        activity: "System Architect models data and defines system interfaces.",
        who: "System Architect.",
        roles: ["System Architect"],
        book: "Technical-Design.md",
        artifacts: [
            [
                "Data Statement",
                "System Architect",
                "A sentence about data an activity records or reviews, the bridge from the requirements to the data model.",
                "TechnicalDesign/DataStatements",
                true
            ],
            [
                "Data Model",
                "System Architect",
                "The entities with their fields and relationships, and the site's extensions of upstream ones.",
                "TechnicalDesign/DataModel",
                true
            ],
            [
                "Data Mapping",
                "System Architect",
                "Each field of a screen outline or a system interface mapped to a field of the data model.",
                "TechnicalDesign/DataMapping",
                true
            ],
            [
                "Initial Data",
                "System Architect",
                "The data a system starts with, and test data that shows how the data is structured.",
                "TechnicalDesign/InitialData",
                true
            ],
            [
                "Process Outline",
                "System Architect",
                "An automated process in pseudo code, with what triggers it: a time or a user's action.",
                "TechnicalDesign/ProcessOutlines",
                true
            ],
            [
                "System Interface",
                "System Architect",
                "An interaction with another system (a web service, a file drop, an API call) with its fields mapped to the data model.",
                "TechnicalDesign/SystemInterfaces",
                true
            ]
        ]
    },
    {
        key: "Implementation",
        title: "Implementation",
        activity: "Software Developer implements user and system interface designs.",
        who: "Software Developer, who reads the process story for the context of what is built.",
        roles: ["Software Developer"],
        book: "Implementation.md#software-development",
        artifacts: [
            [
                "Screen",
                "Software Developer",
                "A screen built from its outline and wireframe, in the screen builder or as XML.",
                "Implementation/Screens",
                true
            ],
            [
                "Service & API",
                "Software Developer",
                "The services and REST API that process user input, prepare data and implement the system interfaces.",
                "Implementation/Services",
                true
            ],
            [
                "ECA Rule",
                "Software Developer",
                "A rule that runs when a service is called or an entity changes: Dev AIDE's, not the book's.",
                "Implementation/Rules",
                false
            ],
            [
                "Customization",
                "Software Developer",
                "What the site component extends of the upstream components, and whether each extension still applies.",
                "Implementation/Customizations",
                false
            ]
        ]
    },
    {
        key: "Review",
        title: "Review",
        activity: "System Architect, UI Designer, Business Analyst, and Expert User review implementation.",
        who:
            "System Architect against the data mapping and the technical designs, UI Designer against the outlines and " +
            "wireframes, Business Analyst by performing the story's activities, Expert User for acceptance, and QA " +
            "Technician when there is one.",
        roles: ["Business Analyst", "Expert User", "UI Designer", "System Architect", "QA Technician"],
        book: "Implementation.md#quality-assurance",
        artifacts: [
            [
                "Implementation Review",
                "Business Analyst",
                "The record of the review: for each activity whether it is functionally supported, and its acceptance.",
                "Review/Implementation",
                false
            ],
            [
                "High Level Test Scenario",
                "Business Analyst",
                "An end-to-end test that follows the process story through its actors and their actions.",
                "Review/TestScenarios",
                true
            ],
            [
                "Low Level (Task) Test Scenario",
                "System Architect",
                "A test of one task from its designs: a component's specs.",
                "Review/TestScenarios?at=specs",
                true
            ]
        ]
    }
]

// The colour name of each derived activity state (src/hemp/state.rs, plans/archive/Dev-HEMP.md §3.6) by what it means
// (the style guide's status colours): Overlaps and Gaps' state chips and the Overview's state bars, so a state looks
// the same on both.
const STATE_COLORS = {
    unknown: "grey", "not-analysed": "grey", "overlap-broken": "negative", "not-supported": "negative", gap: "warning",
    "partial-overlap": "warning", designed: "info", implemented: "primary", overlap: "positive",
    "no-system-interaction": "positive", "not-applicable": "positive", supported: "positive", accepted: "positive"
}

// The diagram's Business Implementation group. No phase of the menu has its name: its screens are in the Implementation
// menu, and that phase's page and panel list its artifacts after the phase's own (phase).
const BUSINESS_IMPLEMENTATION = {
    key: "",
    title: "Business Implementation",
    book: "Implementation.md#business-implementation",
    artifacts: [
        ["End User Documentation", "UI Designer", "How the users of the system do their activities with it.", "Implementation/Documentation", true],
        [
            "Deployment and Migration Plan",
            "System Architect",
            "How the system goes into use: the deployment, and the data moved from the systems it replaces.",
            "Implementation/Deployment",
            true
        ]
    ]
}

// The book's section about each artifact, for its About (plans/archive/Dev-HEMP.md 9, "Help on the screens").
const ABOUT = {
    "Process Story": "Gathering-Requirements.md#business-process-story",
    "Actor Definition": "Gathering-Requirements.md#actor-definition-and-experience-story",
    "Requirement Statement": "Gathering-Requirements.md#requirement-statement-and-idea-to-incorporate",
    "Idea to Incorporate": "Gathering-Requirements.md#requirement-statement-and-idea-to-incorporate",
    "Experience Story": "Gathering-Requirements.md#actor-definition-and-experience-story",
    "Business Case": "Gathering-Requirements.md#business-case",
    "Overlap Description": "Building-on-Existing-Systems.md#overlap-description",
    "Gap Description": "Building-on-Existing-Systems.md#gap-description",
    // the help of the Overlaps and Gaps screen, which edits both: the whole chapter
    "Overlap and Gap Description": "Building-on-Existing-Systems.md",
    "Screen Outline": "User-Interface-Design.md#screen-outline",
    "Functional Wireframe": "User-Interface-Design.md#wireframe-and-prototype",
    "Screen Flow Diagram": "User-Interface-Design.md#screen-flow-and-menu-structure",
    "Graphic Design": "User-Interface-Design.md#graphic-design",
    "Data Statement": "Technical-Design.md#data-statement",
    "Data Model": "Technical-Design.md#data-model",
    "Data Mapping": "Technical-Design.md#data-mapping",
    "Initial Data": "Technical-Design.md#initial-and-test-data",
    "Process Outline": "Technical-Design.md#automated-process-outline",
    "System Interface": "Technical-Design.md#system-interface-design",
    Screen: "Implementation.md#software-development",
    "Service & API": "Implementation.md#software-development",
    "ECA Rule": "Implementation.md#software-development",
    Customization: "Building-on-Existing-Systems.md",
    "Implementation Review": "Implementation.md#implementation-review",
    "High Level Test Scenario": "Implementation.md#high-level-test-scenario",
    "Low Level (Task) Test Scenario": "Implementation.md#low-level-task-test-scenario",
    "End User Documentation": "Implementation.md#business-implementation",
    "Deployment and Migration Plan": "Implementation.md#business-implementation",
    Board: "User-Interface-Design.md#wireframe-and-prototype"
}

// The help link of an artifact's screen, named for the artifact (plans/archive/Dev-HEMP.md 9, "Help on the screens"):
// its title ("About Process Stories"), the Book's url at its section, and the section's markdown for a dialog.
const HELP_TITLES = {
    "Process Story": "About Process Stories",
    "Actor Definition": "About Actor Definitions",
    "Requirement Statement": "About Requirement Statements",
    "Experience Story": "About Experience Stories",
    "Business Case": "About the Business Case",
    "Overlap and Gap Description": "About Overlap and Gap Descriptions",
    Board: "About Boards",
    "Screen Outline": "About Screen Outlines",
    "Screen Flow Diagram": "About the Screen Flow Diagram",
    "Graphic Design": "About Graphic Designs",
    "Data Statement": "About Data Statements",
    "Data Mapping": "About Data Mapping",
    "Process Outline": "About Process Outlines",
    "System Interface": "About System Interfaces",
    "Implementation Review": "About the Implementation Review",
    "High Level Test Scenario": "About Test Scenarios",
    "End User Documentation": "About End User Documentation",
    "Deployment and Migration Plan": "About Deployment and Migration Plans"
}
function help(name) {
    const about = ABOUT[name]
    if (!about) return null
    const cut = about.indexOf("#")
    const file = cut < 0 ? about : about.slice(0, cut)
    const anchor = cut < 0 ? "" : about.slice(cut + 1)
    const text = ec.resource.script("component://dev-aide/service/org/moqui/devaide/Book.js").section(file, anchor)
    return {title: HELP_TITLES[name] || "About " + name, url: BOOK + about, text: text || ""}
}

// An artifact as a row: its screen's url and its About.
function rowOf([name, role, text, path]) {
    return {name, role, text, url: DEV + path, bookUrl: BOOK + ABOUT[name]}
}

// Artifact rows with each one's counts from get#HempOverview (src/overview.rs), its cards by the artifact's name: a row
// gains count, countText, coverageText, changedText (its links that are changed since, "" for none), splitText (the count by
// component, for a site), and its screen's url carries the component counted, so the screen opens on it. An artifact the
// answer has no card for keeps empty counts; an Idea to Incorporate has none of its own, and its count is the Requirement
// Statement's line of ideas not yet incorporated.
function withCounts(rows, hemp) {
    const cards = {}
    for (const card of (hemp && hemp.cards) || []) cards[card.name] = card
    const component = (hemp && hemp.component) || ""
    return rows.map(row => {
        const card = cards[row.name] || {}
        const statements = cards["Requirement Statement"] || {}
        const ideas = row.name === "Idea to Incorporate" ? statements.coverageText || "" : ""
        return Object.assign({}, row, {
            url: componentUrl(row.url, component),
            count: card.count == null ? "" : String(card.count),
            countText: card.countText || ideas,
            coverageText: card.coverageText || "",
            changedText: card.changedText || "",
            splitText: card.splitText || ""
        })
    })
}

// url with the component as its component parameter; url as it is when either is empty.
function componentUrl(url, component) {
    if (!url || !component) return url
    return url + (url.includes("?") ? "&" : "?") + "component=" + encodeURIComponent(component)
}

// A phase by its key (Requirements, ExistingSystem, ...), with its artifacts as rows and its links; null for another key.
// Given get#HempOverview's answer, each artifact has its counts (plans/archive/Dev-HEMP.md 4: "its artifacts with
// counts").
function phase(key, hemp) {
    const found = PHASES.find(item => item.key === key)
    if (!found) return null
    const artifacts = key === "Implementation" ? found.artifacts.concat(BUSINESS_IMPLEMENTATION.artifacts) : found.artifacts
    return {
        key: found.key,
        title: found.title,
        activity: found.activity,
        who: found.who,
        roles: found.roles,
        book: found.book,
        bookUrl: BOOK + found.book,
        url: DEV + found.key,
        artifacts: withCounts(artifacts.map(rowOf), hemp)
    }
}

// The Overview's groups in the process's order, each with the artifacts the diagram draws, titled as the diagram's
// boxes: the Review phase's artifacts the diagram draws are the test scenarios, its Test Definition group, which keeps
// the link to the Review page.
function groups() {
    return PHASES.concat([BUSINESS_IMPLEMENTATION]).map(group => ({
        key: group.key,
        title: group.key === "Review" ? "Test Definition" : group.title,
        url: group.key ? DEV + group.key : "",
        bookUrl: BOOK + group.book,
        artifacts: group.artifacts.filter(artifact => artifact[4]).map(rowOf)
    }))
}

// The Overview's groups with each artifact's counts from get#HempOverview (withCounts).
function overview(hemp) {
    return groups().map(group => Object.assign({}, group, {artifacts: withCounts(group.artifacts, hemp)}))
}

;({PHASES, BUSINESS_IMPLEMENTATION, ABOUT, STATE_COLORS, HELP_TITLES, phase, groups, overview, help})
